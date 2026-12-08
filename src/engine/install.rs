use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Path, PathBuf},
};

use reqwest::Url;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::ZipArchive;

use super::{Archive, Backend, Build};
use crate::{
    catalog::portable_component,
    download::{self, DownloadError, DownloadProgress, ensure_directory, file_length, is_link},
};

const SERVER: &str = "llama-server.exe";
const MARKER: &str = ".ez-installed";
const MAX_EXPANDED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("the bundled engines are for Windows x64")]
    UnsupportedPlatform,
    #[error("another engine installation is in progress")]
    Busy,
    #[error("engine download or path error: {0}")]
    Download(#[from] DownloadError),
    #[error("local engine file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("engine archive did not match its published size and SHA-256: {0}")]
    UnverifiedArchive(&'static str),
    #[error("invalid engine bundle: {0}")]
    InvalidBundle(&'static str),
    #[error("invalid engine ZIP: {0}")]
    Zip(#[from] zip::result::ZipError),
}

/// An install handle created only by the engine manager. The portable root is
/// assumed to be a private local directory, not modified by untrusted users.
#[derive(Debug)]
pub struct InstalledEngine {
    pub(super) directory: PathBuf,
    pub(super) root: PathBuf,
    pub(super) build: Build,
    pub(super) backend: Backend,
}

impl InstalledEngine {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn build(&self) -> Build {
        self.build
    }
    pub fn backend(&self) -> Backend {
        self.backend
    }
    pub(super) fn executable(&self) -> PathBuf {
        self.directory.join(SERVER)
    }
}

/// Manages only pinned official packages under the caller's portable root.
#[derive(Debug)]
pub struct EngineManager {
    root: PathBuf,
    engines: PathBuf,
}

impl EngineManager {
    pub fn new(root: &Path) -> Result<Self, EngineError> {
        let root = root.canonicalize()?;
        let engines = root.join("engines");
        ensure_directory(&engines)?;
        Ok(Self { root, engines })
    }

    pub fn installed(
        &self,
        build: Build,
        backend: Backend,
    ) -> Result<Option<InstalledEngine>, EngineError> {
        let version = self.engines.join(build.tag());
        let directory = version.join(backend.folder());
        if !plain_directory(&self.engines)?
            || !plain_directory(&version)?
            || !plain_directory(&directory)?
        {
            return Ok(None);
        }
        let engine = InstalledEngine {
            directory,
            root: self.root.clone(),
            build,
            backend,
        };
        if file_length(&engine.directory.join(MARKER))? != Some(0)
            || file_length(&engine.executable())?.is_none_or(|n| n == 0)
        {
            return Err(EngineError::InvalidBundle(
                "incomplete installation; move the engine directory aside and reinstall",
            ));
        }
        Ok(Some(engine))
    }

    /// Download and install on a blocking worker. Retry resumes ZIP downloads.
    /// The callback reports progress for each individual archive.
    pub fn install(
        &self,
        build: Build,
        backend: Backend,
        mut progress: impl FnMut(Archive, DownloadProgress),
    ) -> Result<InstalledEngine, EngineError> {
        require_windows_x64()?;
        self.assemble(build, backend, build.archives(backend), |asset| {
            let cache = self.engines.join("downloads");
            ensure_directory(&cache)?;
            let cache = cache.join(build.tag());
            ensure_directory(&cache)?;
            let archive = cache.join(asset.filename());
            let client = download::download_client(allowed_source)?;
            download::transfer(
                &client,
                &asset.url(),
                &archive,
                asset.size_bytes(),
                asset.sha256(),
                &mut |p| progress(asset, p),
            )?;
            Ok(File::open(archive)?)
        })
    }

    /// Install without a connection from a directory containing the unmodified
    /// official ZIPs for the requested build and backend. No arbitrary ZIPs run.
    pub fn import(
        &self,
        build: Build,
        backend: Backend,
        archives_directory: &Path,
    ) -> Result<InstalledEngine, EngineError> {
        require_windows_x64()?;
        self.assemble(build, backend, build.archives(backend), |asset| {
            let path = archives_directory.join(asset.filename());
            file_length(&path)?;
            Ok(File::open(path)?)
        })
    }

    fn assemble<R: Read + Seek>(
        &self,
        build: Build,
        backend: Backend,
        archives: &[Archive],
        mut open: impl FnMut(Archive) -> Result<R, EngineError>,
    ) -> Result<InstalledEngine, EngineError> {
        ensure_directory(&self.engines)?;
        let lock_path = self.engines.join(".install.lock");
        file_length(&lock_path)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(EngineError::Busy),
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
        if let Some(engine) = self.installed(build, backend)? {
            return Ok(engine);
        }
        let version = self.engines.join(build.tag());
        ensure_directory(&version)?;
        let work = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(&version)?;
        let mut names = HashSet::new();
        let mut remaining = MAX_EXPANDED_BYTES;
        for &asset in archives {
            let input = verify_archive(open(asset)?, asset)?;
            extract(input, work.path(), &mut names, &mut remaining)?;
        }
        if file_length(&work.path().join(SERVER))?.is_none_or(|n| n == 0) {
            return Err(EngineError::InvalidBundle("llama-server.exe is missing"));
        }
        File::create_new(work.path().join(MARKER))?.sync_all()?;
        fs::rename(work.path(), version.join(backend.folder()))?;
        self.installed(build, backend)?
            .ok_or(EngineError::InvalidBundle("installation was not published"))
    }
}

impl Backend {
    fn folder(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vulkan => "vulkan",
            Self::Cuda => "cuda-13.5",
        }
    }
}

pub(super) fn require_windows_x64() -> Result<(), EngineError> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Ok(())
    } else {
        Err(EngineError::UnsupportedPlatform)
    }
}

fn plain_directory(path: &Path) -> Result<bool, EngineError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => Ok(true),
        Ok(_) => Err(DownloadError::UnsafePath(path.to_owned()).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn allowed_source(url: &Url) -> bool {
    download::clean_https_url(url)
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

fn verify_archive<R: Read + Seek>(mut input: R, asset: Archive) -> Result<R, EngineError> {
    let mut hash = Sha256::new();
    let read = io::copy(&mut (&mut input).take(asset.size_bytes() + 1), &mut hash)?;
    if read != asset.size_bytes() || format!("{:x}", hash.finalize()) != asset.sha256() {
        return Err(EngineError::UnverifiedArchive(asset.filename()));
    }
    input.rewind()?;
    Ok(input)
}

fn extract<R: Read + Seek>(
    archive: R,
    destination: &Path,
    names: &mut HashSet<String>,
    remaining: &mut u64,
) -> Result<(), EngineError> {
    let mut zip = ZipArchive::new(archive)?;
    if zip.len() > 1024 {
        return Err(EngineError::InvalidBundle("too many ZIP entries"));
    }
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name();
        let valid_type = entry
            .unix_mode()
            .is_none_or(|mode| matches!(mode & 0o170000, 0 | 0o100000));
        if !entry.is_file()
            || !valid_type
            || !portable_component(name)
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(EngineError::InvalidBundle(
                "unexpected or repeated ZIP entry",
            ));
        }
        let declared = entry.size();
        *remaining = remaining
            .checked_sub(declared)
            .ok_or(EngineError::InvalidBundle(
                "expanded ZIP exceeds size limit",
            ))?;
        let mut output = File::create_new(destination.join(name))?;
        if io::copy(&mut (&mut entry).take(declared + 1), &mut output)? != declared {
            return Err(EngineError::InvalidBundle("expanded file size mismatch"));
        }
        output.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

//! Streaming downloader for catalog model files.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header, redirect,
};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::catalog::Catalog;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPhase {
    Checking,
    Transferring,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub phase: DownloadPhase,
    pub written_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadOutcome {
    Downloaded,
    AlreadyPresent,
}

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("HTTP request failed: {0}")]
    Request(#[source] reqwest::Error),
    #[error("unexpected HTTP status {0}")]
    Status(StatusCode),
    #[error("unexpected HTTP response: {0}")]
    Response(&'static str),
    #[error("reading the HTTP response failed: {0}")]
    ReadResponse(#[source] io::Error),
    #[error("local file operation failed: {0}")]
    LocalFile(#[from] io::Error),
    #[error("SHA-256 did not match the catalog")]
    ChecksumMismatch,
    #[error("another download is using this destination")]
    Busy,
    #[error("expected an ordinary local file or directory: {0}")]
    UnsafePath(PathBuf),
    #[error("the selected model, variant or file was not found in the catalog")]
    UnknownFile,
    #[error("catalog downloads require a pinned commit and a content SHA-256")]
    UnverifiedSource,
}

/// Downloads one file at a time. Construct and call on a blocking worker, not the UI thread.
pub struct ModelDownloader {
    client: Client,
}

impl ModelDownloader {
    pub fn new() -> Result<Self, DownloadError> {
        let client = download_client(allowed_source)?;
        Ok(Self { client })
    }

    /// Fetch a validated catalog file into `root/models/<model_id>/<file_path>`.
    /// The caller chooses an existing, private portable root and selects which
    /// files to download. Call again to resume a transfer that was interrupted.
    pub fn download_file(
        &self,
        root: &Path,
        catalog: &Catalog,
        model_id: &str,
        variant_id: &str,
        file_path: &str,
        mut progress: impl FnMut(DownloadProgress),
    ) -> Result<DownloadOutcome, DownloadError> {
        let (file, checksum) = verified_source(catalog, model_id, variant_id, file_path)?;
        let mut destination = root.canonicalize()?;
        if !destination.is_dir() {
            return Err(DownloadError::UnsafePath(destination));
        }
        // These components came from an immutable, successfully parsed catalog.
        let mut parts = file.path.split('/').peekable();
        for component in ["models", model_id] {
            destination.push(component);
            ensure_directory(&destination)?;
        }
        while let Some(part) = parts.next() {
            destination.push(part);
            if parts.peek().is_some() {
                ensure_directory(&destination)?;
            }
        }
        transfer(
            &self.client,
            &file.url,
            &destination,
            file.size_bytes,
            checksum,
            &mut progress,
        )
    }
}

fn verified_source<'a>(
    catalog: &'a Catalog,
    model_id: &str,
    variant_id: &str,
    file_path: &str,
) -> Result<(&'a crate::catalog::ModelFile, &'a str), DownloadError> {
    let model = catalog.model(model_id).ok_or(DownloadError::UnknownFile)?;
    let file = model
        .variant(variant_id)
        .and_then(|variant| variant.files.iter().find(|file| file.path == file_path))
        .ok_or(DownloadError::UnknownFile)?;
    let checksum = file
        .sha256
        .as_deref()
        .filter(|_| model.repo_revision.is_some())
        .ok_or(DownloadError::UnverifiedSource)?;
    Ok((file, checksum))
}

/// Recheck a published model file without creating directories or using the network.
pub fn verify_model_file(
    root: &Path,
    catalog: &Catalog,
    model_id: &str,
    variant_id: &str,
    file_path: &str,
) -> Result<bool, DownloadError> {
    let (file, checksum) = verified_source(catalog, model_id, variant_id, file_path)?;
    let mut path = root.canonicalize()?;
    let (dirs, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    for dir in ["models", model_id]
        .into_iter()
        .chain(dirs.split('/').filter(|dir| !dir.is_empty()))
    {
        path.push(dir);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => (),
            Ok(_) => return Err(DownloadError::UnsafePath(path)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        }
    }
    path.push(name);
    if file_length(&path)? != Some(file.size_bytes) {
        return Ok(false);
    }
    let mut buf = vec![0; 256 * 1024];
    Ok(hash_file(&path, file.size_bytes, &mut buf)?
        .is_some_and(|hash| matches_hash(hash, checksum)))
}

pub(crate) fn download_client(allowed: fn(&Url) -> bool) -> Result<Client, DownloadError> {
    Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        // The blocking client applies this to each read, not to the whole file.
        .timeout(Duration::from_secs(60))
        .referer(false)
        .redirect(redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 8 || !allowed(attempt.url()) {
                attempt.error("unexpected download redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| DownloadError::Request(error.without_url()))
}

pub(crate) fn clean_https_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
}

fn allowed_source(url: &Url) -> bool {
    clean_https_url(url)
        && url.host_str().is_some_and(|host| {
            host == "huggingface.co"
                || host.ends_with(".huggingface.co")
                || host.ends_with(".hf.co")
        })
}

pub(crate) fn ensure_directory(path: &Path) -> Result<(), DownloadError> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path)?;
            if meta.is_dir() && !is_link(&meta) {
                Ok(())
            } else {
                Err(DownloadError::UnsafePath(path.to_owned()))
            }
        }
        Err(err) => Err(err.into()),
    }
}

fn staging_path(destination: &Path, suffix: &str) -> PathBuf {
    let name = destination
        .file_name()
        .expect("validated destination filename");
    let key = Sha256::digest(name.to_string_lossy().to_ascii_lowercase().as_bytes());
    destination.with_file_name(format!(".ez-{key:x}.{suffix}"))
}

pub(crate) fn transfer(
    client: &Client,
    url: &str,
    destination: &Path,
    total: u64,
    checksum: &str,
    progress: &mut impl FnMut(DownloadProgress),
) -> Result<DownloadOutcome, DownloadError> {
    let mut emit = |phase, written_bytes| {
        progress(DownloadProgress {
            phase,
            written_bytes,
            total_bytes: total,
        })
    };
    let partial = staging_path(destination, "part");
    let lock_path = staging_path(destination, "lock");
    // If the path exists, require a regular file before opening it.
    file_length(&lock_path)?;
    // Never unlink a lock file: all concurrent processes must lock the same entry.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Err(DownloadError::Busy),
        Err(fs::TryLockError::Error(err)) => return Err(err.into()),
    }
    let mut buf = vec![0u8; 256 * 1024];
    if file_length(destination)? == Some(total) {
        emit(DownloadPhase::Checking, total);
        if hash_file(destination, total, &mut buf)?.is_some_and(|hash| matches_hash(hash, checksum))
        {
            emit(DownloadPhase::Complete, total);
            return Ok(DownloadOutcome::AlreadyPresent);
        }
    }
    let mut offset = file_length(&partial)?.unwrap_or(0);
    let mut prefix = Sha256::new();
    if offset > 0 && offset <= total {
        emit(DownloadPhase::Checking, offset);
        prefix = hash_file(&partial, offset, &mut buf)?.ok_or(DownloadError::Response(
            "partial file changed while checking",
        ))?;
    }
    if offset == total && matches_hash(prefix.clone(), checksum) {
        File::options().write(true).open(&partial)?.sync_all()?;
        fs::rename(partial, destination)?;
        emit(DownloadPhase::Complete, total);
        return Ok(DownloadOutcome::Downloaded);
    }
    if offset >= total {
        fs::remove_file(&partial)?;
        offset = 0;
    }

    loop {
        let mut request = client.get(url).header(header::ACCEPT_ENCODING, "identity");
        if offset > 0 {
            request = request.header(header::RANGE, format!("bytes={offset}-"));
        }
        let mut body = request
            .send()
            .map_err(|error| DownloadError::Request(error.without_url()))?;
        if offset > 0 && body.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            offset = 0;
            continue;
        }
        let start = response_start(&body, offset, total)?;
        let (mut file, mut hash) = if start > 0 {
            (
                OpenOptions::new().append(true).open(&partial)?,
                prefix.clone(),
            )
        } else {
            if file_length(&partial)?.is_some() {
                fs::remove_file(&partial)?;
            }
            (File::create_new(&partial)?, Sha256::new())
        };
        let mut written = start;
        emit(DownloadPhase::Transferring, written);
        loop {
            let n = body.read(&mut buf).map_err(DownloadError::ReadResponse)?;
            if n == 0 {
                break;
            }
            if n as u64 > total - written {
                drop(file);
                fs::remove_file(&partial)?;
                return Err(DownloadError::Response("body exceeded declared file size"));
            }
            file.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
            written += n as u64;
            emit(DownloadPhase::Transferring, written);
        }
        if written != total {
            return Err(DownloadError::Response(
                "body ended before declared file size",
            ));
        }
        if !matches_hash(hash, checksum) {
            drop(file);
            fs::remove_file(&partial)?;
            if start > 0 {
                offset = 0;
                continue;
            }
            return Err(DownloadError::ChecksumMismatch);
        }
        file.sync_all()?;
        drop(file);
        fs::rename(partial, destination)?;
        emit(DownloadPhase::Complete, total);
        return Ok(DownloadOutcome::Downloaded);
    }
}

fn response_start(body: &Response, offset: u64, total: u64) -> Result<u64, DownloadError> {
    let start = match body.status() {
        StatusCode::OK if !body.headers().contains_key(header::CONTENT_RANGE) => 0,
        StatusCode::PARTIAL_CONTENT if offset > 0 => {
            let expected = format!("bytes {offset}-{}/{total}", total - 1);
            let mut ranges = body.headers().get_all(header::CONTENT_RANGE).iter();
            if ranges.next().and_then(|value| value.to_str().ok()) != Some(expected.as_str())
                || ranges.next().is_some()
            {
                return Err(DownloadError::Response(
                    "Content-Range did not match the requested bytes",
                ));
            }
            offset
        }
        status => return Err(DownloadError::Status(status)),
    };
    if body
        .headers()
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(DownloadError::Response("expected uncompressed file bytes"));
    }
    if body
        .content_length()
        .is_some_and(|len| len != total - start)
    {
        return Err(DownloadError::Response("incorrect response length"));
    }
    Ok(start)
}

pub(crate) fn file_length(path: &Path) -> Result<Option<u64>, DownloadError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => Ok(Some(meta.len())),
        Ok(_) => Err(DownloadError::UnsafePath(path.to_owned())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers NTFS junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn hash_file(path: &Path, len: u64, buf: &mut [u8]) -> io::Result<Option<Sha256>> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut seen = 0;
    loop {
        let n = file.read(buf)?;
        if n == 0 {
            return Ok((seen == len).then_some(hash));
        }
        if n as u64 > len - seen {
            return Ok(None);
        }
        seen += n as u64;
        hash.update(&buf[..n]);
    }
}

fn matches_hash(hash: Sha256, checksum: &str) -> bool {
    format!("{:x}", hash.finalize()).eq_ignore_ascii_case(checksum)
}

#[cfg(test)]
mod tests;

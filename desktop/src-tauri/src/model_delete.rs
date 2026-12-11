//! Permanent deletion of exclusive, catalog-listed files for one quantization.
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use super::{Catalog, FileRole, Reply, fault};

// The caller holds the desktop worker and portable-folder locks. The catalog
// is immutable and parsed, so its model ID and slash-separated paths already
// passed portable component validation. Request arguments are only lookup keys.
pub(super) fn delete(
    root: &Path,
    catalog: &Catalog,
    model_id: &str,
    variant_id: &str,
    active: Option<(&str, &str)>,
) -> Reply<()> {
    let model = catalog
        .model(model_id)
        .ok_or_else(|| fault("selection", ""))?;
    let variant = model
        .variant(variant_id)
        .ok_or_else(|| fault("selection", ""))?;
    if active == Some((model.id.as_str(), variant.id.as_str())) {
        return Err(fault("delete_running", ""));
    }

    // Each model has a separate directory. Compare paths case-insensitively
    // within this model, regardless of the file's role or installation status.
    let shared: HashSet<_> = model
        .variants
        .iter()
        .filter(|other| other.id != variant.id)
        .flat_map(|other| &other.files)
        .map(|file| file.path.to_ascii_lowercase())
        .collect();
    let exclusive: Vec<_> = variant
        .files
        .iter()
        .filter(|file| !shared.contains(&file.path.to_ascii_lowercase()))
        .collect();
    if !exclusive.iter().any(|file| file.role == FileRole::Model) {
        return Err(fault("delete_shared", ""));
    }

    let mut dirs = HashMap::new();
    let models = root.join("models");
    let folder = models.join(&model.id);
    for dir in [root, &models, &folder] {
        if !checked_directory(&mut dirs, dir)? {
            return Ok(());
        }
    }

    // Preflight all paths before any file is deleted. On Windows, retain
    // no-follow handles throughout so checked ancestors cannot be moved and
    // removal uses the already checked file, not another path lookup.
    let mut pending = Vec::new();
    'file: for file in exclusive {
        let mut path = folder.clone();
        let mut parts = file.path.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() && !checked_directory(&mut dirs, &path)? {
                continue 'file;
            }
        }
        if let Some(entry) = checked_entry(&path, false)? {
            pending.push((path, entry));
        }
    }

    for (path, entry) in pending {
        // OS failures during this loop can leave a partial deletion; the UI
        // refreshes overview independently even when delete returns a fault.
        entry.remove(&path).map_err(|e| file_fault(&path, e))?;
    }
    Ok(())
}

fn checked_directory(dirs: &mut HashMap<PathBuf, Entry>, path: &Path) -> Reply<bool> {
    if dirs.contains_key(path) {
        return Ok(true);
    }
    let Some(entry) = checked_entry(path, true)? else {
        return Ok(false);
    };
    dirs.insert(path.to_path_buf(), entry);
    Ok(true)
}

fn checked_entry(path: &Path, directory: bool) -> Reply<Option<Entry>> {
    match Entry::open(path, directory) {
        Ok(entry) => Ok(Some(entry)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_fault(path, e)),
    }
}

fn file_fault(path: &Path, error: io::Error) -> super::Fault {
    fault("delete_failed", format!("{}: {error}", path.display()))
}

struct Entry {
    #[cfg(windows)]
    handle: fs::File,
}

impl Entry {
    #[cfg(windows)]
    fn open(path: &Path, directory: bool) -> io::Result<Self> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

        const DELETE: u32 = 0x0001_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        const FILE_SHARE_READ_WRITE: u32 = 3; // Without FILE_SHARE_DELETE.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

        let handle = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | if directory { 0 } else { DELETE })
            .share_mode(FILE_SHARE_READ_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let meta = handle.metadata()?;
        let reparse = meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        check_kind(&meta, directory, reparse)?;
        Ok(Self { handle })
    }

    #[cfg(not(windows))]
    fn open(path: &Path, directory: bool) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        check_kind(&meta, directory, meta.is_symlink())?;
        Ok(Self {})
    }

    #[cfg(windows)]
    fn remove(self, _path: &Path) -> io::Result<()> {
        use std::{ffi::c_void, os::windows::io::AsRawHandle};

        // Equivalent of FileDispositionInfo from Win32 Storage FileSystem,
        // kept local so the desktop manifest needs no added Windows features.
        const FILE_DISPOSITION_INFO_CLASS: i32 = 4;
        #[repr(C)]
        struct FileDispositionInfo {
            delete_file: u8,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetFileInformationByHandle(
                handle: *mut c_void,
                class: i32,
                info: *const c_void,
                size: u32,
            ) -> i32;
        }
        let info = FileDispositionInfo { delete_file: 1 };
        // The valid DELETE-access file handle and correctly sized BOOLEAN
        // disposition buffer live for the entire synchronous call.
        let result = unsafe {
            SetFileInformationByHandle(
                self.handle.as_raw_handle(),
                FILE_DISPOSITION_INFO_CLASS,
                (&raw const info).cast(),
                size_of::<FileDispositionInfo>() as u32,
            )
        };
        if result == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(not(windows))]
    fn remove(self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

fn check_kind(meta: &fs::Metadata, directory: bool, reparse: bool) -> io::Result<()> {
    if reparse
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(io::Error::other("not a regular portable file or directory"));
    }
    if !directory && meta.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is read-only",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "model_delete_tests.rs"]
mod tests;

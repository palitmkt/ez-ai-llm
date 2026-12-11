use std::{io, path::Path};

#[cfg(windows)]
const FILE_NAME: &str = "local-api-key.dpapi";
#[cfg(windows)]
const MAX_BLOB: u64 = 16 * 1024;

#[cfg(windows)]
pub(super) fn load(root: &Path) -> io::Result<String> {
    use std::{fs::File, io::Read};
    let path = root.join(FILE_NAME);
    if !setting_exists(&path)? {
        return Ok(String::new());
    }
    let mut encrypted = Vec::new();
    File::open(path)?
        .take(MAX_BLOB + 1)
        .read_to_end(&mut encrypted)?;
    if encrypted.is_empty() || encrypted.len() as u64 > MAX_BLOB {
        return Err(io::ErrorKind::InvalidData.into());
    }
    String::from_utf8(transform(&encrypted, false)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

#[cfg(windows)]
pub(super) fn save(root: &Path, value: Option<&str>) -> io::Result<()> {
    use std::{fs, io::Write};
    let path = root.join(FILE_NAME);
    let exists = setting_exists(&path)?;
    let Some(value) = value else {
        return if exists {
            fs::remove_file(path)
        } else {
            Ok(())
        };
    };
    let encrypted = transform(value.as_bytes(), true)?;
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(&encrypted)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(windows)]
fn setting_exists(path: &Path) -> io::Result<bool> {
    match super::plain_metadata(path, false) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn transform(bytes: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| io::ErrorKind::InvalidInput)?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: DPAPI borrows the input, writes an owned blob, and all optional arguments are null.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), flags, &mut output)
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                flags,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful DPAPI output is readable for cbData bytes and freed via LocalFree.
    let result = unsafe {
        let result = if output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        LocalFree(output.pbData.cast());
        result
    };
    Ok(result)
}

#[cfg(not(windows))]
pub(super) fn load(_root: &Path) -> io::Result<String> {
    Ok(String::new())
}

#[cfg(not(windows))]
pub(super) fn save(_root: &Path, _value: Option<&str>) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn remembers_one_encrypted_setting_and_can_clear_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(load(root).unwrap().is_empty());
        let sample = "local-fixture-ForStorage";
        save(root, Some(sample)).unwrap();
        let disk = fs::read(root.join("local-api-key.dpapi")).unwrap();
        assert!(
            !disk
                .windows(sample.len())
                .any(|bytes| bytes == sample.as_bytes())
        );
        assert_eq!(load(root).unwrap(), sample);
        save(root, Some("other-fixture")).unwrap();
        assert_eq!(load(root).unwrap(), "other-fixture");
        save(root, None).unwrap();
        assert!(load(root).unwrap().is_empty());
        assert!(!root.join("local-api-key.dpapi").exists());
        save(root, None).unwrap();
    }

    #[test]
    fn reports_corruption_instead_of_treating_it_as_an_empty_preference() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("local-api-key.dpapi"), b"invalid blob").unwrap();
        assert!(load(dir.path()).is_err());
    }
}

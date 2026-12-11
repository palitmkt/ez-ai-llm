//! Fetches the curated catalog and persists it only when the caller confirms.

use std::{
    error::Error,
    fs,
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};

use ez_ai_llm_core::catalog::Catalog;
use reqwest::{StatusCode, blocking::Client, header, redirect};
use tempfile::NamedTempFile;

use super::plain_path;

const CANONICAL_URL: &str =
    "https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models.json";
const FALLBACK_URL: &str =
    "https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models-qwen4-35b.json";
const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(20);

fn read_response(
    status: StatusCode,
    length: Option<u64>,
    body: impl Read,
) -> Result<(String, Catalog), Box<dyn Error>> {
    if status != StatusCode::OK {
        return Err(format!("unexpected HTTP status {status}").into());
    }
    if let Some(length) = length {
        check_size(length)?;
    }
    let mut bytes = Vec::new();
    // Read one extra byte to distinguish an exact fit from an oversized body.
    body.take(MAX_CATALOG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    check_size(bytes.len() as u64)?;
    let data = String::from_utf8(bytes)?;
    let catalog = Catalog::parse(&data)?;
    Ok((data, catalog))
}

fn check_size(bytes: u64) -> io::Result<()> {
    if bytes > MAX_CATALOG_BYTES as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "models.json exceeds 4 MiB",
        ));
    }
    Ok(())
}

/// Run on a blocking worker. Fetching does not modify the portable root.
pub(super) fn fetch() -> Result<(String, Catalog), Box<dyn Error>> {
    fetch_with(fetch_http)
}

fn fetch_with<R: Read>(
    mut request: impl FnMut(&str) -> Result<(StatusCode, Option<u64>, R), Box<dyn Error>>,
) -> Result<(String, Catalog), Box<dyn Error>> {
    let (status, length, body) = request(CANONICAL_URL)?;
    if status == StatusCode::NOT_FOUND {
        let (status, length, body) = request(FALLBACK_URL)?;
        return read_response(status, length, body);
    }
    read_response(status, length, body)
}

fn fetch_http(
    url: &str,
) -> Result<(StatusCode, Option<u64>, reqwest::blocking::Response), Box<dyn Error>> {
    let client = Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()?;
    let response = client
        .get(url)
        .header(header::ACCEPT_ENCODING, "identity")
        // A request timeout covers the whole body, unlike the blocking client's
        // per-operation default timeout.
        .timeout(TOTAL_TIMEOUT)
        .send()?;
    Ok((response.status(), response.content_length(), response))
}

/// Replace the portable cache atomically; never touch the manual catalog.
pub(super) fn save(root: &Path, data: &str) -> Result<(), Box<dyn Error>> {
    check_size(data.len() as u64)?;
    Catalog::parse(data)?;

    plain_path(root, true)?;
    let cache = root.join("cache");
    match fs::create_dir(&cache) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    plain_path(&cache, true)?;
    let destination = cache.join("models.json");
    match plain_path(&destination, false) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }

    let mut staged = NamedTempFile::new_in(&cache)?;
    staged.write_all(data.as_bytes())?;
    staged.as_file().sync_all()?;
    // Same-directory replacement; no unlink-and-retry if Windows denies it.
    // Drop the temporary file on failure instead of returning it in the error.
    staged.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = include_str!("../../../config/models-qwen4-35b.json");

    #[test]
    fn reads_valid_catalog_without_content_length() {
        let (data, catalog) = read_response(StatusCode::OK, None, VALID.as_bytes()).unwrap();
        assert_eq!(data, VALID);
        assert!(!catalog.models().is_empty());
    }

    #[test]
    fn rejects_non_200_before_reading_body() {
        for status in [
            StatusCode::NO_CONTENT,
            StatusCode::PARTIAL_CONTENT,
            StatusCode::FOUND,
            StatusCode::NOT_FOUND,
        ] {
            let error = read_response(status, None, Unreadable).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("unexpected HTTP status {status}")
            );
        }
    }

    #[test]
    fn rejects_large_content_length_before_reading_body() {
        let error = read_response(
            StatusCode::OK,
            Some(MAX_CATALOG_BYTES as u64 + 1),
            Unreadable,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "models.json exceeds 4 MiB");
    }

    #[test]
    fn caps_body_even_if_length_is_missing_or_small() {
        for length in [None, Some(1)] {
            let mut body = io::repeat(b' ');
            let mut counted = (&mut body).take(MAX_CATALOG_BYTES as u64 + 8);
            let error = read_response(StatusCode::OK, length, &mut counted).unwrap_err();
            assert_eq!(error.to_string(), "models.json exceeds 4 MiB");
            assert_eq!(counted.limit(), 7);
        }
    }

    #[test]
    fn accepts_exactly_four_mib() {
        let mut body = VALID.as_bytes().to_vec();
        body.resize(MAX_CATALOG_BYTES, b' ');
        let (data, _) = read_response(StatusCode::OK, None, body.as_slice()).unwrap();
        assert_eq!(data.as_bytes(), body);
    }

    #[test]
    fn rejects_non_utf8_and_invalid_catalogs() {
        for body in [
            b"\xff".as_slice(),
            b"{}",
            br#"{"schema_version":2,"models":[]}"#,
        ] {
            assert!(read_response(StatusCode::OK, None, body).is_err());
        }
    }

    #[test]
    fn creates_and_replaces_only_the_cached_catalog() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        fs::create_dir(&config).unwrap();
        let manual = config.join("models.json");
        fs::write(&manual, "manual override").unwrap();
        let cached = root.path().join("cache/models.json");

        save(root.path(), VALID).unwrap();
        assert_eq!(fs::read_to_string(&cached).unwrap(), VALID);
        let replacement = format!("{VALID}\n");
        save(root.path(), &replacement).unwrap();
        assert_eq!(fs::read_to_string(&cached).unwrap(), replacement);
        assert_eq!(fs::read_to_string(manual).unwrap(), "manual override");
        assert_eq!(fs::read_dir(cached.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn keeps_working_cache_when_save_input_is_invalid() {
        let root = tempfile::tempdir().unwrap();
        assert!(save(root.path(), "{}").is_err());
        assert!(!root.path().join("cache").exists());
        save(root.path(), VALID).unwrap();

        let mut oversized = VALID.as_bytes().to_vec();
        oversized.resize(MAX_CATALOG_BYTES + 1, b' ');
        let oversized = String::from_utf8(oversized).unwrap();
        for invalid in ["{}", oversized.as_str()] {
            assert!(save(root.path(), invalid).is_err());
            assert_eq!(
                fs::read_to_string(root.path().join("cache/models.json")).unwrap(),
                VALID
            );
        }
    }

    #[test]
    fn rejects_non_directory_cache_and_non_file_destination() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        fs::write(&cache, "keep").unwrap();
        assert!(save(root.path(), VALID).is_err());
        assert_eq!(fs::read_to_string(&cache).unwrap(), "keep");

        fs::remove_file(&cache).unwrap();
        let destination = cache.join("models.json");
        fs::create_dir_all(&destination).unwrap();
        assert!(save(root.path(), VALID).is_err());
        assert!(destination.is_dir());
        assert_eq!(fs::read_dir(cache).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn keeps_working_cache_if_windows_denies_replacement() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = tempfile::tempdir().unwrap();
        save(root.path(), VALID).unwrap();
        let cache = root.path().join("cache");
        let destination = cache.join("models.json");
        // FILE_SHARE_READ only: permit reads but deny deletion or replacement.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&destination)
            .unwrap();
        assert!(save(root.path(), &format!("{VALID}\n")).is_err());
        drop(lock);
        assert_eq!(fs::read_to_string(&destination).unwrap(), VALID);
        assert_eq!(fs::read_dir(cache).unwrap().count(), 1);
    }

    struct Unreadable;

    impl Read for Unreadable {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("response body must not be read")
        }
    }

    #[test]
    fn falls_back_only_when_canonical_url_is_missing() {
        let mut urls = Vec::new();
        let (data, _) = fetch_with(|url| {
            urls.push(url.to_owned());
            if urls.len() == 1 {
                Ok((StatusCode::NOT_FOUND, None, b"not found".as_slice()))
            } else {
                Ok((StatusCode::OK, None, VALID.as_bytes()))
            }
        })
        .unwrap();
        assert_eq!(data, VALID);
        assert_eq!(
            urls,
            [
                "https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models.json",
                "https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models-qwen4-35b.json",
            ]
        );
    }

    #[test]
    fn uses_canonical_catalog_when_available() {
        let (data, _) = fetch_with(|url| {
            assert_eq!(url, CANONICAL_URL);
            Ok((StatusCode::OK, None, VALID.as_bytes()))
        })
        .unwrap();
        assert_eq!(data, VALID);
    }

    #[test]
    fn never_falls_back_on_other_statuses_or_validation_failure() {
        for status in [
            StatusCode::OK,
            StatusCode::FOUND,
            StatusCode::INTERNAL_SERVER_ERROR,
        ] {
            let result = fetch_with(|url| {
                assert_eq!(url, CANONICAL_URL);
                Ok((status, None, b"{}".as_slice()))
            });
            assert!(result.is_err());
        }
    }
}

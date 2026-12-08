use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::*;

const BYTES: &[u8] = b"tiny model data for end-to-end testing";

fn server(responses: Vec<Vec<u8>>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
    let task = thread::spawn(move || {
        let mut requests = Vec::new();
        for response in responses {
            let start = Instant::now();
            let mut conn = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("fixture accept: {err}"),
                }
            };
            // Accepted sockets can inherit non-blocking mode on Windows.
            conn.set_nonblocking(false).unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
            conn.set_write_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut request = String::new();
            let mut buf = BufReader::new(&conn);
            loop {
                let mut line = String::new();
                assert_ne!(buf.read_line(&mut line).unwrap(), 0, "incomplete request");
                if line == "\r\n" {
                    break;
                }
                request.push_str(&line);
            }
            requests.push(request.to_ascii_lowercase());
            conn.write_all(&response).unwrap();
        }
        requests
    });
    (url, task)
}

fn ok(bytes: &[u8]) -> Vec<u8> {
    response("200 OK", bytes.len(), "", bytes)
}

fn response(status: &str, content_length: usize, headers: &str, bytes: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {content_length}\r\nConnection: close\r\n{headers}\r\n"
    ).into_bytes();
    response.extend_from_slice(bytes);
    response
}

fn fixture_client() -> Client {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()
        .unwrap()
}

#[test]
fn streams_and_promotes_a_verified_download_with_progress() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    let (url, task) = server(vec![ok(BYTES)]);
    let mut progress = Vec::new();
    let result = transfer(
        &fixture_client(),
        &url,
        &dest,
        BYTES.len() as u64,
        &format!("{:x}", Sha256::digest(BYTES)),
        &mut |event| progress.push(event),
    )
    .unwrap();

    assert_eq!(result, DownloadOutcome::Downloaded);
    assert_eq!(fs::read(&dest).unwrap(), BYTES);
    assert!(!staging_path(&dest, "part").exists());
    assert_eq!(progress.first().map(|p| p.written_bytes), Some(0));
    assert_eq!(
        progress.last().map(|p| p.phase),
        Some(DownloadPhase::Complete)
    );
    assert_eq!(
        progress.last().map(|p| p.written_bytes),
        Some(BYTES.len() as u64)
    );
    assert!(task.join().unwrap()[0].contains("accept-encoding: identity"));
}

fn receive(url: &str, dest: &Path) -> Result<DownloadOutcome, DownloadError> {
    transfer(
        &fixture_client(),
        url,
        dest,
        BYTES.len() as u64,
        &format!("{:x}", Sha256::digest(BYTES)),
        &mut |_| {},
    )
}

fn range_response(start: usize) -> Vec<u8> {
    response(
        "206 Partial Content",
        BYTES.len() - start,
        &format!(
            "Content-Range: bytes {start}-{}/{}\r\n",
            BYTES.len() - 1,
            BYTES.len()
        ),
        &BYTES[start..],
    )
}

#[test]
fn resumes_a_transfer_after_the_connection_closes_early() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    let (url, task) = server(vec![
        response("200 OK", BYTES.len(), "", &BYTES[..9]),
        range_response(9),
    ]);
    assert!(receive(&url, &dest).is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read(staging_path(&dest, "part")).unwrap(), &BYTES[..9]);
    receive(&url, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), BYTES);
    let requests = task.join().unwrap();
    assert!(!requests[0].contains("\r\nrange:"));
    assert!(requests[1].contains("\r\nrange: bytes=9-"));
}

#[test]
fn ignored_range_restarts_from_zero() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    fs::write(staging_path(&dest, "part"), &BYTES[..9]).unwrap();
    let (url, task) = server(vec![ok(BYTES)]);
    receive(&url, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), BYTES);
    assert!(task.join().unwrap()[0].contains("\r\nrange: bytes=9-"));
}

#[test]
fn incorrect_content_range_leaves_the_prefix_untouched() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    let partial = staging_path(&dest, "part");
    fs::write(&partial, &BYTES[..9]).unwrap();
    let (url, task) = server(vec![range_response(8)]);
    assert!(matches!(
        receive(&url, &dest),
        Err(DownloadError::Response(_))
    ));
    assert_eq!(fs::read(&partial).unwrap(), &BYTES[..9]);
    assert!(!dest.exists());
    task.join().unwrap();
}

#[test]
fn corrupt_prefix_is_discarded_and_retried_from_zero() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    fs::write(staging_path(&dest, "part"), [0; 9]).unwrap();
    let (url, task) = server(vec![range_response(9), ok(BYTES)]);
    receive(&url, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), BYTES);
    let requests = task.join().unwrap();
    assert!(requests[0].contains("\r\nrange: bytes=9-"));
    assert!(!requests[1].contains("\r\nrange:"));
}

#[test]
fn same_size_wrong_checksum_does_not_replace_an_existing_file() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    fs::write(&dest, b"keep until we have a verified replacement").unwrap();
    let (url, task) = server(vec![ok(&vec![0; BYTES.len()])]);
    assert!(matches!(
        receive(&url, &dest),
        Err(DownloadError::ChecksumMismatch)
    ));
    assert_eq!(
        fs::read(&dest).unwrap(),
        b"keep until we have a verified replacement"
    );
    assert!(!staging_path(&dest, "part").exists());
    task.join().unwrap();
}

const MODEL: &str = "stories-260k";

#[test]
fn rejects_a_second_writer_before_sending_a_request() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    let holder = File::create(staging_path(&dest, "lock")).unwrap();
    holder.try_lock().unwrap();
    assert!(matches!(
        receive("http://127.0.0.1:0", &dest),
        Err(DownloadError::Busy)
    ));
    assert!(!staging_path(&dest, "part").exists());
}

#[test]
fn rejected_range_retries_with_a_fresh_request() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    fs::write(staging_path(&dest, "part"), &BYTES[..9]).unwrap();
    let (url, task) = server(vec![
        response("416 Range Not Satisfiable", 0, "", b""),
        ok(BYTES),
    ]);
    receive(&url, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), BYTES);
    let requests = task.join().unwrap();
    assert!(requests[0].contains("\r\nrange: bytes=9-"));
    assert!(!requests[1].contains("\r\nrange:"));
}

#[test]
fn replaces_a_corrupt_same_size_file_only_after_downloading_valid_bytes() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join("model.gguf");
    fs::write(&dest, vec![0; BYTES.len()]).unwrap();
    let (url, task) = server(vec![ok(BYTES)]);
    assert_eq!(receive(&url, &dest).unwrap(), DownloadOutcome::Downloaded);
    assert_eq!(fs::read(dest).unwrap(), BYTES);
    task.join().unwrap();
}

const GGUF: &str = "stories260K-f32.gguf";
const REAL_LEN: u64 = 1_185_376;
const REAL_SHA: &str = "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d";
const REV: &str = "479896ec924af6d40fd419ab8f4d1eb2101de00d";

fn sample_catalog(size: u64, checksum: Option<&str>, revision: Option<&str>) -> Catalog {
    let repo = "ggml-org/test-model-stories260K";
    let tag = revision.unwrap_or("main");
    let mut entry = serde_json::json!({
        "id": MODEL, "display_name": "Stories 260K", "repo": repo,
        "capabilities": {"chat": true},
        "variants": [{"id": "F32", "name": "F32", "quantization": "F32", "total_size_bytes": size,
            "files": [{"path": GGUF, "url": format!("https://huggingface.co/{repo}/resolve/{tag}/{GGUF}"),
                "size_bytes": size, "sha256": checksum, "role": "model"}]}]
    });
    if let Some(rev) = revision {
        entry["repo_revision"] = serde_json::json!(rev);
    }
    Catalog::parse(&serde_json::json!({"schema_version": 1, "models": [entry]}).to_string())
        .unwrap()
}

#[test]
fn downloads_require_pinned_revision_and_content_digest() {
    let root = tempfile::tempdir().unwrap();
    let downloader = ModelDownloader::new().unwrap();
    for (sha, rev) in [(None, Some(REV)), (Some(REAL_SHA), None)] {
        let catalog = sample_catalog(REAL_LEN, sha, rev);
        assert!(matches!(
            downloader.download_file(root.path(), &catalog, MODEL, "F32", GGUF, |_| {}),
            Err(DownloadError::UnverifiedSource)
        ));
    }
    assert!(!root.path().join("models").exists());
}

#[test]
fn reuses_a_verified_catalog_file_without_accessing_the_network() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("models").join(MODEL);
    fs::create_dir_all(&parent).unwrap();
    fs::write(parent.join(GGUF), BYTES).unwrap();
    let digest = format!("{:x}", Sha256::digest(BYTES));
    let catalog = sample_catalog(BYTES.len() as u64, Some(&digest), Some(REV));
    // This domain is not contacted: the local file has already been verified.
    let downloader = ModelDownloader {
        client: fixture_client(),
    };
    assert_eq!(
        downloader
            .download_file(root.path(), &catalog, MODEL, "F32", GGUF, |_| {})
            .unwrap(),
        DownloadOutcome::AlreadyPresent
    );
}

#[test]
#[ignore = "requires internet access; downloads one 1.2 MB public test GGUF"]
fn downloads_and_resumes_a_pinned_hugging_face_file() {
    let root = tempfile::tempdir().unwrap();
    let catalog = sample_catalog(REAL_LEN, Some(REAL_SHA), Some(REV));
    let downloader = ModelDownloader::new().unwrap();
    let target = root.path().join("models").join(MODEL).join(GGUF);
    assert_eq!(
        downloader
            .download_file(root.path(), &catalog, MODEL, "F32", GGUF, |_| {})
            .unwrap(),
        DownloadOutcome::Downloaded
    );
    let verified_bytes = fs::read(&target).unwrap();
    assert_eq!(&verified_bytes[..4], b"GGUF");
    fs::rename(&target, staging_path(&target, "part")).unwrap();
    let offset = 131_072;
    File::options()
        .write(true)
        .open(staging_path(&target, "part"))
        .unwrap()
        .set_len(offset)
        .unwrap();
    let mut first_byte = None;
    assert_eq!(
        downloader
            .download_file(root.path(), &catalog, MODEL, "F32", GGUF, |p| {
                if p.phase == DownloadPhase::Transferring {
                    first_byte.get_or_insert(p.written_bytes);
                }
            })
            .unwrap(),
        DownloadOutcome::Downloaded
    );
    assert_eq!(
        first_byte,
        Some(offset),
        "the CDN must honor the requested range"
    );
    assert_eq!(fs::read(target).unwrap(), verified_bytes);
}

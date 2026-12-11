use super::{Catalog, delete};
use std::{fs, path::Path};

const CATALOG: &str = r#"{"schema_version":1,"models":[{
  "id":"test-model","display_name":"Test","repo":"test/test-model",
  "capabilities":{"chat":true},"variants":[
    {"id":"Q4","name":"Version","quantization":"Q4","total_size_bytes":16,"files":[
      {"role":"model","path":"Q4/model-00001-of-00002.gguf","url":"https://huggingface.co/test/test-model/resolve/main/Q4/model-00001-of-00002.gguf","size_bytes":4},
      {"role":"model","path":"Q4/model-00002-of-00002.gguf","url":"https://huggingface.co/test/test-model/resolve/main/Q4/model-00002-of-00002.gguf","size_bytes":4},
      {"role":"mmproj","path":"projector.gguf","url":"https://huggingface.co/test/test-model/resolve/main/projector.gguf","size_bytes":4},
      {"role":"mtp","path":"draft.gguf","url":"https://huggingface.co/test/test-model/resolve/main/draft.gguf","size_bytes":4}]},
    {"id":"Q8","name":"Version","quantization":"Q8","total_size_bytes":8,"files":[
      {"role":"model","path":"q8.gguf","url":"https://huggingface.co/test/test-model/resolve/main/q8.gguf","size_bytes":4},
      {"role":"mmproj","path":"PROJECTOR.GGUF","url":"https://huggingface.co/test/test-model/resolve/main/PROJECTOR.GGUF","size_bytes":4}]},
    {"id":"Alias","name":"Version","quantization":"Q8","total_size_bytes":4,"files":[
      {"role":"model","path":"q8.gguf","url":"https://huggingface.co/test/test-model/resolve/main/q8.gguf","size_bytes":4}]}]
}] }"#;

const SHARD_1: &str = "Q4/model-00001-of-00002.gguf";
const SHARD_2: &str = "Q4/model-00002-of-00002.gguf";

fn fixture() -> tempfile::TempDir {
    if let Some(path) = std::env::var_os("TMPDIR") {
        tempfile::tempdir_in(path).unwrap()
    } else {
        tempfile::tempdir().unwrap()
    }
}

fn write(root: &Path, relative: &str) {
    let path = root.join("models/test-model").join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"data").unwrap();
}

fn remove(root: &Path, variant: &str, active: Option<(&str, &str)>) -> super::Reply<()> {
    delete(
        root,
        &Catalog::parse(CATALOG).unwrap(),
        "test-model",
        variant,
        active,
    )
}

#[test]
fn removes_only_exclusive_catalog_files_even_if_another_version_is_running() {
    let root = fixture();
    let folder = root.path().join("models/test-model");
    let kept = [
        "q8.gguf",
        "projector.gguf",
        "Q4/extra.gguf",
        "Q4/.ez-example.part",
    ];
    for file in [SHARD_1, SHARD_2, "draft.gguf"].into_iter().chain(kept) {
        write(root.path(), file);
    }
    // The other version has the same display name, but a different ID.
    remove(root.path(), "Q4", Some(("test-model", "Q8"))).unwrap();
    for file in [SHARD_1, SHARD_2, "draft.gguf"] {
        assert!(!folder.join(file).exists(), "not removed: {file}");
    }
    for file in kept {
        assert_eq!(fs::read(folder.join(file)).unwrap(), b"data");
    }
}

#[test]
fn blocks_running_selection_by_id() {
    let root = fixture();
    write(root.path(), SHARD_1);
    assert_eq!(
        remove(root.path(), "Q4", Some(("test-model", "Q4")))
            .unwrap_err()
            .code,
        "delete_running"
    );
    assert!(
        root.path()
            .join("models/test-model")
            .join(SHARD_1)
            .is_file()
    );
}

#[test]
fn refuses_variant_whose_weights_are_all_shared() {
    let root = fixture();
    write(root.path(), "q8.gguf");
    assert_eq!(
        remove(root.path(), "Q8", None).unwrap_err().code,
        "delete_shared"
    );
    assert!(root.path().join("models/test-model/q8.gguf").is_file());
}

#[test]
fn rejects_unknown_ids_without_using_them_as_paths() {
    let root = fixture();
    assert_eq!(
        remove(root.path(), "../Q4", None).unwrap_err().code,
        "selection"
    );
    assert_eq!(
        delete(
            root.path(),
            &Catalog::parse(CATALOG).unwrap(),
            "../test-model",
            "Q4",
            None
        )
        .unwrap_err()
        .code,
        "selection"
    );
}

#[test]
fn handles_missing_files_and_directories_idempotently() {
    let root = fixture();
    remove(root.path(), "Q4", None).unwrap();
    write(root.path(), SHARD_2);
    remove(root.path(), "Q4", None).unwrap();
    remove(root.path(), "Q4", None).unwrap();
    assert!(!root.path().join("models/test-model").join(SHARD_2).exists());
}

#[test]
fn preflight_rejects_directory_at_a_file_path_without_deleting_other_shards() {
    let root = fixture();
    write(root.path(), SHARD_1);
    let dir = root.path().join("models/test-model");
    let wrong_type = dir.join(SHARD_2).join("keep.txt");
    fs::create_dir(wrong_type.parent().unwrap()).unwrap();
    fs::write(&wrong_type, b"keep").unwrap();
    assert_eq!(
        remove(root.path(), "Q4", None).unwrap_err().code,
        "delete_failed"
    );
    assert_eq!(fs::read(dir.join(SHARD_1)).unwrap(), b"data");
    assert_eq!(fs::read(&wrong_type).unwrap(), b"keep");
}

#[cfg(windows)]
#[test]
fn refuses_nested_junction_to_a_folder_with_matching_shards() {
    use std::{os::windows::process::CommandExt, process::Command};

    let root = fixture();
    let dir = root.path().join("models/test-model");
    fs::create_dir_all(dir.join("outside")).unwrap();
    let target = dir.join("outside/model-00001-of-00002.gguf");
    fs::write(&target, b"keep").unwrap();
    // mklink /J doesn't require symlink privileges; both paths are in the fixture.
    let output = Command::new("cmd.exe")
        .current_dir(&dir)
        .raw_arg("/D /C mklink /J Q4 outside")
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink: {output:?}");
    assert_eq!(fs::read(dir.join(SHARD_1)).unwrap(), b"keep");
    let result = remove(root.path(), "Q4", None);
    fs::remove_dir(dir.join("Q4")).unwrap();
    assert_eq!(result.unwrap_err().code, "delete_failed");
    assert_eq!(fs::read(target).unwrap(), b"keep");
}

#[cfg(windows)]
#[test]
fn locked_shard_returns_fault_without_deleting_its_siblings() {
    use std::os::windows::fs::OpenOptionsExt;

    let root = fixture();
    for path in [SHARD_1, SHARD_2] {
        write(root.path(), path);
    }
    let dir = root.path().join("models/test-model");
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.join(SHARD_2))
        .unwrap();
    assert_eq!(
        remove(root.path(), "Q4", None).unwrap_err().code,
        "delete_failed"
    );
    drop(lock);
    assert_eq!(fs::read(dir.join(SHARD_1)).unwrap(), b"data");
    assert_eq!(fs::read(dir.join(SHARD_2)).unwrap(), b"data");
}

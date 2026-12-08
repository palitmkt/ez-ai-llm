use super::*;

#[test]
fn only_existing_regular_gguf_files_under_models_are_accepted() {
    let root = tempfile::tempdir().unwrap();
    let models = root.path().join("models");
    fs::create_dir_all(models.join("stories")).unwrap();
    fs::write(models.join("stories/model.gguf"), b"test").unwrap();
    assert_eq!(
        local_model(root.path(), "stories/model.gguf").unwrap(),
        models.join("stories/model.gguf")
    );
    for bad in [
        "../model.gguf",
        "stories/not-present.gguf",
        "stories\\model.gguf",
        "stories/file.exe",
        "stories//model.gguf",
    ] {
        assert!(local_model(root.path(), bad).is_err(), "{bad}");
    }
}

#[test]
fn generated_keys_are_nonempty_distinct_and_header_safe() {
    let first = api_key().unwrap();
    let second = api_key().unwrap();
    assert_ne!(first, second);
    assert_eq!(first.len(), 64);
    assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

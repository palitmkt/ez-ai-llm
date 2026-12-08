use ez_ai_llm_core::{catalog::Catalog, download::verify_model_file};
use serde_json::json;
use std::fs;

#[test]
fn checks_model_file_offline_and_rejects_equal_size_corruption() {
    let revision = "1111111111111111111111111111111111111111";
    let catalog = Catalog::parse(&json!({"schema_version": 1, "models": [{
        "id": "test", "display_name": "Test", "repo": "sample/test", "repo_revision": revision,
        "capabilities": {"chat": true}, "variants": [{"id": "f32", "name": "F32",
        "quantization": "F32", "total_size_bytes": 3, "files": [{"path": "toy.gguf",
        "role": "model", "url": format!("https://huggingface.co/sample/test/resolve/{revision}/toy.gguf"),
        "size_bytes": 3, "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]}]
    }]}).to_string()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let check = || verify_model_file(dir.path(), &catalog, "test", "f32", "toy.gguf");
    assert!(!check().unwrap());
    fs::create_dir_all(dir.path().join("models/test")).unwrap();
    let file = dir.path().join("models/test/toy.gguf");
    fs::write(&file, b"abc").unwrap();
    assert!(check().unwrap());
    fs::write(&file, b"xyz").unwrap();
    assert!(!check().unwrap());
}

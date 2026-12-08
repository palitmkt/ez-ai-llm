use ez_ai_llm_core::catalog::{Catalog, CatalogError, FileRole};
use serde_json::{Value, json};

const EXAMPLE: &str = include_str!("../config/models-qwen4-35b.json");

#[test]
fn loads_qwen4_example_and_looks_up_a_quantization() {
    let catalog = Catalog::parse(EXAMPLE).expect("the example should parse as catalog data");
    assert_eq!(catalog.schema_version(), 1);
    assert_eq!(catalog.models().len(), 1);

    let model = catalog.model("qwen4-35b-a3b").unwrap();
    assert_eq!(model.variants.len(), 23);
    assert!(model.description.as_ref().unwrap().contains_key("zh-TW"));
    let variant = model.variant("UD-Q4_K_M").unwrap();
    assert_eq!(
        variant
            .files
            .iter()
            .filter(|f| f.role == FileRole::Model)
            .count(),
        2
    );
    assert!(variant.files.iter().any(|f| f.role == FileRole::Mmproj));
    assert!(catalog.model("nonexistent").is_none());
    assert!(model.variant("nonexistent").is_none());
}

fn example_value() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

#[test]
fn rejects_a_schema_type_mismatch_with_its_field_path() {
    let mut example = example_value();
    example["models"][0]["variants"][0]["files"][0]["size_bytes"] = json!("9 GB");
    assert!(matches!(Catalog::parse(&example.to_string()),
        Err(CatalogError::Schema { path, .. }) if path == "/models/0/variants/0/files/0/size_bytes"
    ));
}

#[test]
fn rejects_an_unsupported_schema_before_interpreting_its_fields() {
    assert!(matches!(
        Catalog::parse(r#"{"schema_version":2}"#),
        Err(CatalogError::UnsupportedSchemaVersion(2))
    ));
}

#[test]
fn rejects_repeated_model_ids() {
    let mut example = example_value();
    let models = example["models"].as_array_mut().unwrap();
    models.push(models[0].clone());
    let error = Catalog::parse(&example.to_string()).unwrap_err();
    assert!(error.to_string().contains("/models/1/id"));
}

#[test]
fn rejects_repeated_variant_ids_even_if_case_differs() {
    let mut example = example_value();
    let variants = example["models"][0]["variants"].as_array_mut().unwrap();
    let mut copy = variants[0].clone();
    copy["id"] = json!(copy["id"].as_str().unwrap().to_ascii_lowercase());
    variants.push(copy);
    let error = Catalog::parse(&example.to_string()).unwrap_err();
    assert!(error.to_string().contains("/models/0/variants/23/id"));
}

#[test]
fn rejects_a_bundle_size_that_does_not_match_its_files() {
    let mut example = example_value();
    example["models"][0]["variants"][0]["total_size_bytes"] = json!(1);
    let error = Catalog::parse(&example.to_string()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("/models/0/variants/0/total_size_bytes")
    );
}

#[test]
fn rejects_file_paths_outside_the_model_folder_or_reserved_on_windows() {
    for path in [
        "../model.gguf",
        "folder\\model.gguf",
        "NUL.gguf",
        "C:/model.gguf",
    ] {
        let mut example = example_value();
        example["models"][0]["variants"][0]["files"][0]["path"] = json!(path);
        let error = Catalog::parse(&example.to_string()).expect_err("path should be rejected");
        assert!(error.to_string().contains("/files/0/path"));
    }
}

#[test]
fn rejects_a_url_not_matching_the_declared_hugging_face_file() {
    let mut example = example_value();
    example["models"][0]["variants"][0]["files"][0]["url"] =
        json!("https://example.org/model.gguf");
    let error = Catalog::parse(&example.to_string()).expect_err("URL should be rejected");
    assert!(error.to_string().contains("/files/0/url"));
}

#[test]
fn rejects_a_missing_gguf_shard_even_if_sizes_add_up() {
    let mut example = example_value();
    let variant = &mut example["models"][0]["variants"][0];
    let files = variant["files"].as_array_mut().unwrap();
    files.remove(1);
    let bytes: u64 = files
        .iter()
        .map(|f| f["size_bytes"].as_u64().unwrap())
        .sum();
    variant["total_size_bytes"] = json!(bytes);
    let error = Catalog::parse(&example.to_string()).expect_err("missing shard should be rejected");
    assert!(error.to_string().contains("/variants/0/files"));
}

#[test]
fn rejects_a_malformed_digest() {
    let mut example = example_value();
    example["models"][0]["variants"][0]["files"][0]["sha256"] = json!("not-a-digest");
    let error =
        Catalog::parse(&example.to_string()).expect_err("malformed digest should be rejected");
    assert!(error.to_string().contains("/files/0/sha256"));
}

#[test]
fn requires_download_urls_to_use_the_catalog_commit_when_present() {
    let mut example = example_value();
    let file = &mut example["models"][0]["variants"][0]["files"][0];
    file["url"] = json!(format!(
        "https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/main/{}",
        file["path"].as_str().unwrap()
    ));
    let error = Catalog::parse(&example.to_string()).expect_err("expected pinned URL");
    assert!(
        error
            .to_string()
            .contains("/models/0/variants/0/files/0/url")
    );
}

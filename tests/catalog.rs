use ez_ai_llm_core::catalog::{Catalog, CatalogError, FileRole, LaunchParams};
use serde_json::{Value, json};

const EXAMPLE: &str = include_str!("../config/models-qwen4-35b.json");
const CANONICAL: &str = include_str!("../config/models.json");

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

#[test]
fn defaults_embedded_mtp_to_false_for_the_bundled_legacy_catalog() {
    let catalog = Catalog::parse(EXAMPLE).unwrap();
    let model = catalog.model("qwen4-35b-a3b").unwrap();
    assert!(model.variants.iter().all(|variant| !variant.mtp_embedded));
    assert!(
        model
            .variant("UD-Q4_K_M")
            .unwrap()
            .files
            .iter()
            .any(|f| f.role == FileRole::Mtp)
    );
}

#[test]
fn parses_a_custom_text_only_catalog_without_companions_or_pinning() {
    let input = json!({
        "schema_version": 1,
        "models": [{
            "id": "custom-model", "display_name": "Custom", "repo": "example/custom",
            "capabilities": { "chat": true },
            "variants": [{
                "id": "Q4", "name": "Q4", "quantization": "Q4", "total_size_bytes": 1,
                "files": [{ "path": "model.gguf", "size_bytes": 1, "role": "model",
                            "url": "https://huggingface.co/example/custom/resolve/main/model.gguf" }]
            }]
        }]
    });
    let catalog = Catalog::parse(&input.to_string()).unwrap();
    assert!(!catalog.models()[0].variants[0].mtp_embedded);
}

#[test]
fn rejects_non_boolean_embedded_mtp_metadata() {
    for value in [json!("true"), Value::Null] {
        let mut example = example_value();
        example["models"][0]["variants"][0]["mtp_embedded"] = value;
        assert!(matches!(Catalog::parse(&example.to_string()),
            Err(CatalogError::Schema { path, .. }) if path == "/models/0/variants/0/mtp_embedded"
        ));
    }
}

#[test]
fn rejects_duplicate_companion_roles_even_at_distinct_paths() {
    for role in ["mmproj", "mtp"] {
        let mut example = example_value();
        let model = &mut example["models"][0];
        let base = format!(
            "https://huggingface.co/{}/resolve/{}",
            model["repo"].as_str().unwrap(),
            model["repo_revision"].as_str().unwrap()
        );
        let variant = &mut model["variants"][12]; // Includes both companion roles.
        let files = variant["files"].as_array_mut().unwrap();
        assert!(files.iter().any(|f| f["role"] == role));
        let index = files.len();
        files.push(json!({
            "role": role, "path": "another.gguf", "size_bytes": 1,
            "url": format!("{base}/another.gguf"),
        }));
        let size: u64 = files
            .iter()
            .map(|file| file["size_bytes"].as_u64().unwrap())
            .sum();
        variant["total_size_bytes"] = json!(size);
        assert!(
            matches!(Catalog::parse(&example.to_string()),
                Err(CatalogError::Invalid { path, .. }) if path == format!("/models/0/variants/12/files/{index}/role")
            ),
            "expected the second {role} to be rejected"
        );
    }
}

#[test]
fn rejects_external_mtp_only_when_the_embedded_flag_is_true() {
    let mut example = example_value();
    let variant = &mut example["models"][0]["variants"][12];
    assert!(
        variant["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["role"] == "mtp")
    );
    variant["mtp_embedded"] = json!(false);
    assert!(Catalog::parse(&example.to_string()).is_ok());
    example["models"][0]["variants"][12]["mtp_embedded"] = json!(true);
    assert!(matches!(Catalog::parse(&example.to_string()),
        Err(CatalogError::Invalid { path, .. }) if path == "/models/0/variants/12/mtp_embedded"
    ));
}

#[test]
fn canonical_catalog_preserves_pinned_shards_and_adds_only_the_projector() {
    let legacy = Catalog::parse(EXAMPLE).unwrap();
    let catalog = Catalog::parse(CANONICAL).unwrap();
    assert_eq!(catalog.models().len(), 1);
    let model = catalog.model("qwen4-35b-a3b").unwrap();
    let old_model = legacy.model(&model.id).unwrap();
    assert_eq!(model.repo, old_model.repo);
    assert_eq!(model.repo_revision, old_model.repo_revision);
    assert_eq!(model.variants.len(), old_model.variants.len());
    assert!(model.capabilities.vision);

    let mut shard_count = 0;
    for (variant, old) in model.variants.iter().zip(&old_model.variants) {
        assert_eq!(variant.id, old.id);
        assert!(variant.mtp_embedded);
        let (projector, shards) = variant.files.split_last().unwrap();
        assert_eq!(projector.role, FileRole::Mmproj);
        assert_eq!(projector.path, "mmproj-BF16.gguf");
        assert_eq!(projector.size_bytes, 902_822_144);
        assert_eq!(
            projector.sha256.as_deref(),
            Some("db3ccef727493272bd338ca87a3e186caaf5fe442118de1c561f7e07ac15a70e")
        );
        let old_shards: Vec<_> = old
            .files
            .iter()
            .filter(|file| file.role == FileRole::Model)
            .collect();
        assert_eq!(shards.len(), old_shards.len());
        for (shard, old_shard) in shards.iter().zip(old_shards) {
            assert_eq!(shard.role, FileRole::Model);
            assert_eq!(shard.path, old_shard.path);
            assert_eq!(shard.url, old_shard.url);
            assert_eq!(shard.size_bytes, old_shard.size_bytes);
            assert_eq!(shard.sha256, old_shard.sha256);
            assert!(shard.sha256.is_some());
        }
        shard_count += shards.len();
    }
    assert_eq!(shard_count, 47);
}

fn preset_fixture() -> Value {
    json!({
        "vram_gb": 24, "variant_id": "UD-Q4_K_M", "min_ram_gb": 32,
        "backends": ["cuda", "vulkan"],
        "params": { "ctx_size": 32768, "spec_draft_n_max": 2 }
    })
}

fn parse_presets(presets: Value) -> Result<Catalog, CatalogError> {
    let mut example = example_value();
    example["models"][0]["vram_presets"] = presets;
    Catalog::parse(&example.to_string())
}

#[test]
fn looks_up_a_preset_by_exact_vram_tier() {
    let legacy = Catalog::parse(EXAMPLE).unwrap();
    assert!(legacy.models()[0].vram_presets.is_empty());
    let mut second = preset_fixture();
    second["vram_gb"] = json!(32);
    second["params"]["ctx_size"] = json!(65536);
    let catalog = parse_presets(json!([preset_fixture(), second])).unwrap();
    assert_eq!(catalog.schema_version(), 1);
    let model = &catalog.models()[0];
    let preset = model.vram_preset(24).expect("tier 24 preset");
    assert_eq!(preset.variant_id, "UD-Q4_K_M");
    assert_eq!(preset.min_ram_gb, 32);
    assert_eq!(preset.backends, ["cuda", "vulkan"]);
    assert_eq!(preset.params.ctx_size, 32768);
    assert_eq!(preset.params.spec_draft_n_max, Some(2));
    assert_eq!(model.vram_preset(32).unwrap().params.ctx_size, 65536);
    assert!(
        model.vram_preset(16).is_none(),
        "tiers are not interpolated"
    );
}

#[test]
fn preset_params_round_trip_with_absent_fields_omitted() {
    let params = LaunchParams {
        ctx_size: 8192,
        gpu_layers: None,
        fit_target_mib: None,
        spec_draft_n_max: Some(2),
        image_min_tokens: Some(64),
    };
    let value = serde_json::to_value(params).unwrap();
    assert_eq!(
        value,
        json!({ "ctx_size": 8192, "spec_draft_n_max": 2, "image_min_tokens": 64 })
    );
    assert_eq!(
        serde_json::from_value::<LaunchParams>(value).unwrap(),
        params
    );
}

#[test]
fn launch_params_validate_numeric_ranges_and_auto_offload_rules() {
    for (field, min, max) in [
        ("gpu_layers", 1, 1024),
        ("fit_target_mib", 512, 16384),
        ("spec_draft_n_max", 1, 16),
        ("image_min_tokens", 1, 4096),
    ] {
        for (value, valid) in [(min - 1, false), (min, true), (max, true), (max + 1, false)] {
            let mut input = json!({ "ctx_size": 8192 });
            input[field] = json!(value);
            let params: LaunchParams = serde_json::from_value(input.clone()).unwrap();
            assert_eq!(params.validate(), valid, "{input}");
            let mut preset = preset_fixture();
            preset["params"] = input;
            assert_eq!(
                parse_presets(json!([preset])).is_ok(),
                valid,
                "{field}={value}"
            );
        }
    }
    for (input, valid) in [
        (json!({ "ctx_size": 0 }), false),
        (json!({ "ctx_size": 1 }), true),
        (
            json!({ "ctx_size": 8192, "gpu_layers": 48, "fit_target_mib": 512 }),
            false,
        ),
    ] {
        let params: LaunchParams = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(params.validate(), valid, "{input}");
        let mut preset = preset_fixture();
        preset["params"] = input;
        assert_eq!(parse_presets(json!([preset])).is_ok(), valid);
    }
}

#[test]
fn rejects_invalid_preset_shapes() {
    for (field, value) in [
        ("vram_gb", json!(20)),
        ("min_ram_gb", json!(-1)),
        ("min_ram_gb", json!(4_294_967_296u64)),
        ("backends", json!([])),
        ("backends", json!(["cuda", "cuda"])),
        ("backends", json!(["cpu"])),
        ("backends", json!(["CUDA"])),
        ("params", json!({})),
        ("params", json!({ "ctx_size": 4096, "gpu_layers": null })),
        (
            "params",
            json!({ "ctx_size": 4096, "args": ["--host", "0.0.0.0"] }),
        ),
    ] {
        let mut preset = preset_fixture();
        preset[field] = value;
        assert!(
            matches!(
                parse_presets(json!([preset.clone()])),
                Err(CatalogError::Schema { .. })
            ),
            "{preset}"
        );
    }
    assert!(matches!(
        parse_presets(Value::Null),
        Err(CatalogError::Schema { .. })
    ));
}

#[test]
fn preset_requires_an_existing_variant_with_the_exact_id() {
    for id in ["ud-q4_k_m", "missing"] {
        let mut preset = preset_fixture();
        preset["variant_id"] = json!(id);
        assert!(matches!(parse_presets(json!([preset])),
            Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/0/variant_id"
        ));
    }
}

#[test]
fn only_one_preset_per_vram_tier() {
    let mut duplicate = preset_fixture();
    duplicate["params"]["ctx_size"] = json!(4096);
    assert!(
        matches!(parse_presets(json!([preset_fixture(), duplicate])),
            Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/1/vram_gb"
        )
    );
}

#[test]
fn preset_draft_depth_requires_embedded_or_external_mtp() {
    let mut preset = preset_fixture();
    assert!(parse_presets(json!([preset])).is_ok()); // External MTP companion.
    preset["variant_id"] = json!("UD-IQ1_S"); // No MTP companion.
    assert!(matches!(parse_presets(json!([preset])),
        Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/0/params/spec_draft_n_max"
    ));
    let mut example = example_value();
    example["models"][0]["variants"][0]["mtp_embedded"] = json!(true);
    example["models"][0]["vram_presets"] = json!([preset]);
    assert!(Catalog::parse(&example.to_string()).is_ok());
}

#[test]
fn image_min_tokens_requires_a_vision_model() {
    let mut preset = preset_fixture();
    preset["params"]["image_min_tokens"] = json!(64);
    assert!(parse_presets(json!([preset])).is_ok());
    let mut example = example_value();
    example["models"][0]["capabilities"]["vision"] = json!(false);
    example["models"][0]["vram_presets"] = json!([preset]);
    assert!(matches!(Catalog::parse(&example.to_string()),
        Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/0/params/image_min_tokens"
    ));
}

#[test]
fn a_multimodal_preset_requires_the_selected_variant_to_ship_a_projector() {
    let mut example = example_value();
    let variant = &mut example["models"][0]["variants"][0];
    let files = variant["files"].as_array_mut().unwrap();
    files.retain(|file| file["role"] != "mmproj");
    let bytes: u64 = files
        .iter()
        .map(|file| file["size_bytes"].as_u64().unwrap())
        .sum();
    variant["total_size_bytes"] = json!(bytes);
    assert!(
        Catalog::parse(&example.to_string()).is_ok(),
        "legacy catalog stays valid"
    );
    let mut preset = preset_fixture();
    preset["variant_id"] = example["models"][0]["variants"][0]["id"].clone();
    preset["params"] = json!({ "ctx_size": 8192 });
    example["models"][0]["vram_presets"] = json!([preset]);
    assert!(matches!(Catalog::parse(&example.to_string()),
        Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/0/variant_id"
    ));
}

#[test]
fn preset_context_cannot_exceed_the_model_maximum() {
    let mut preset = preset_fixture();
    let max = example_value()["models"][0]["max_context"]
        .as_u64()
        .unwrap();
    preset["params"]["ctx_size"] = json!(max);
    assert!(parse_presets(json!([preset])).is_ok());
    preset["params"]["ctx_size"] = json!(max + 1);
    assert!(matches!(parse_presets(json!([preset])),
        Err(CatalogError::Invalid { path, .. }) if path == "/models/0/vram_presets/0/params/ctx_size"
    ));
}

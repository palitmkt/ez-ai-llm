//! Offline reader for the curated model catalog. Parsing does not verify model weights.

use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

const SCHEMA_VERSION: u32 = 1;
static VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema = serde_json::from_str(include_str!("../config/schema.json"))
        .expect("embedded catalog schema must be valid JSON");
    jsonschema::draft7::options()
        .should_validate_formats(true)
        .build(&schema)
        .expect("embedded catalog schema must compile")
});

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("invalid catalog JSON or field encoding: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported catalog schema version {0}")]
    UnsupportedSchemaVersion(u32),
    #[error("catalog schema validation failed at {path}: {message}")]
    Schema { path: String, message: String },
    #[error("invalid catalog data at {path}: {message}")]
    Invalid { path: String, message: &'static str },
}

#[derive(Debug)]
pub struct Catalog {
    schema_version: u32,
    models: Vec<Model>,
    pub changelog: Vec<ChangelogEntry>,
}

#[derive(Deserialize)]
struct CatalogData {
    schema_version: u32,
    models: Vec<Model>,
    #[serde(default)]
    changelog: Vec<ChangelogEntry>,
}

impl Catalog {
    pub fn parse(input: &str) -> Result<Self, CatalogError> {
        let value: serde_json::Value = serde_json::from_str(input)?;
        if let Some(version) = value["schema_version"].as_u64()
            && let Ok(version) = u32::try_from(version)
            && version != SCHEMA_VERSION
        {
            return Err(CatalogError::UnsupportedSchemaVersion(version));
        }
        VALIDATOR
            .validate(&value)
            .map_err(|error| CatalogError::Schema {
                path: if error.instance_path.as_str().is_empty() {
                    "/".to_owned()
                } else {
                    error.instance_path.to_string()
                },
                message: error.to_string(),
            })?;
        // Deserialize the original input too, so duplicate known JSON fields
        // are rejected instead of being silently collapsed by Value.
        let data: CatalogData = serde_json::from_str(input)?;
        validate_models(&data.models)?;
        Ok(Self {
            schema_version: data.schema_version,
            models: data.models,
            changelog: data.changelog,
        })
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn models(&self) -> &[Model] {
        &self.models
    }

    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.id == id)
    }
}

fn invalid(path: String, message: &'static str) -> CatalogError {
    CatalogError::Invalid { path, message }
}

fn validate_models(models: &[Model]) -> Result<(), CatalogError> {
    let mut ids = HashSet::new();
    for (i, model) in models.iter().enumerate() {
        let path = format!("/models/{i}");
        if !portable_component(&model.id)
            || !model.id.split('-').all(|word| {
                !word.is_empty()
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
        {
            return Err(invalid(
                format!("{path}/id"),
                "expected a portable kebab-case model ID",
            ));
        }
        if !ids.insert(&model.id) {
            return Err(invalid(format!("{path}/id"), "duplicate model ID"));
        }
        if !model
            .repo
            .split_once('/')
            .is_some_and(|(owner, name)| portable_component(owner) && portable_component(name))
        {
            return Err(invalid(
                format!("{path}/repo"),
                "expected a Hugging Face owner/model repository",
            ));
        }
        if model
            .repo_revision
            .as_ref()
            .is_some_and(|rev| !hex_string(rev, 40))
        {
            return Err(invalid(
                format!("{path}/repo_revision"),
                "expected a 40-digit commit SHA",
            ));
        }
        let mut variant_ids = HashSet::new();
        for (j, variant) in model.variants.iter().enumerate() {
            let variant_path = format!("{path}/variants/{j}");
            if !portable_component(&variant.id) {
                return Err(invalid(
                    format!("{variant_path}/id"),
                    "expected a portable variant ID",
                ));
            }
            if !variant_ids.insert(variant.id.to_ascii_lowercase()) {
                return Err(invalid(
                    format!("{variant_path}/id"),
                    "duplicate variant ID",
                ));
            }
            if variant.mtp_embedded && variant.files.iter().any(|file| file.role == FileRole::Mtp) {
                return Err(invalid(
                    format!("{variant_path}/mtp_embedded"),
                    "an embedded MTP layer cannot ship alongside an external MTP file",
                ));
            }
            let size = variant
                .files
                .iter()
                .try_fold(0u64, |sum, f| sum.checked_add(f.size_bytes));
            if size != Some(variant.total_size_bytes) {
                return Err(invalid(
                    format!("{variant_path}/total_size_bytes"),
                    "does not match the sum of file sizes",
                ));
            }
            validate_files(model, variant, &format!("{variant_path}/files"))?;
        }
        validate_presets(model, &path)?;
    }
    Ok(())
}

fn validate_presets(model: &Model, path: &str) -> Result<(), CatalogError> {
    let mut tiers = HashSet::new();
    for (i, preset) in model.vram_presets.iter().enumerate() {
        let at = format!("{path}/vram_presets/{i}");
        if !tiers.insert(preset.vram_gb) {
            return Err(invalid(format!("{at}/vram_gb"), "duplicate VRAM tier"));
        }
        let variant = model.variant(&preset.variant_id).ok_or_else(|| {
            invalid(
                format!("{at}/variant_id"),
                "expected an exact variant ID from this model",
            )
        })?;
        if !preset.params.validate() {
            return Err(invalid(format!("{at}/params"), "invalid launch parameters"));
        }
        if model
            .max_context
            .is_some_and(|max| preset.params.ctx_size > max)
        {
            return Err(invalid(
                format!("{at}/params/ctx_size"),
                "exceeds model max_context",
            ));
        }
        if preset.params.spec_draft_n_max.is_some()
            && !variant.mtp_embedded
            && !variant.files.iter().any(|file| file.role == FileRole::Mtp)
        {
            return Err(invalid(
                format!("{at}/params/spec_draft_n_max"),
                "requires an MTP-capable variant",
            ));
        }
        let has_mmproj = variant
            .files
            .iter()
            .any(|file| file.role == FileRole::Mmproj);
        if preset.params.image_min_tokens.is_some() && !(model.capabilities.vision && has_mmproj) {
            return Err(invalid(
                format!("{at}/params/image_min_tokens"),
                "requires a vision model and a projector",
            ));
        }
        if (model.capabilities.vision || model.capabilities.audio) && !has_mmproj {
            return Err(invalid(
                format!("{at}/variant_id"),
                "preset for a multimodal model requires a projector",
            ));
        }
    }
    Ok(())
}

pub(crate) fn portable_component(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 255
        || value.starts_with('.')
        || value.ends_with('.')
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return false;
    }
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

fn hex_string(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_files(model: &Model, variant: &Variant, path: &str) -> Result<(), CatalogError> {
    let mut file_paths = HashSet::new();
    let mut companion_roles = HashSet::new();
    let repo_prefix = format!("https://huggingface.co/{}/resolve/", model.repo);
    let expected_revision = model.repo_revision.as_deref().unwrap_or("main");
    for (i, file) in variant.files.iter().enumerate() {
        let at = format!("{path}/{i}");
        let key = file.path.to_ascii_lowercase();

        if !key.ends_with(".gguf") || !file.path.split('/').all(portable_component) {
            return Err(invalid(
                format!("{at}/path"),
                "expected a portable relative GGUF path",
            ));
        }
        if !file_paths.insert(key) {
            return Err(invalid(format!("{at}/path"), "duplicate file path"));
        }
        if file.role != FileRole::Model && !companion_roles.insert(&file.role) {
            return Err(invalid(
                format!("{at}/role"),
                "duplicate companion file role",
            ));
        }
        if file.size_bytes == 0 {
            return Err(invalid(
                format!("{at}/size_bytes"),
                "expected a nonempty file",
            ));
        }
        if file
            .sha256
            .as_ref()
            .is_some_and(|digest| !hex_string(digest, 64))
        {
            return Err(invalid(
                format!("{at}/sha256"),
                "expected 64 hexadecimal digits",
            ));
        }
        if !file
            .url
            .strip_prefix(&repo_prefix)
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(rev, remote_path)| remote_path == file.path && rev == expected_revision)
        {
            return Err(invalid(
                format!("{at}/url"),
                "URL does not match the Hugging Face repository, revision and file",
            ));
        }
    }
    if file_paths.iter().any(|file| {
        file.match_indices('/')
            .any(|(i, _)| file_paths.contains(&file[..i]))
    }) {
        return Err(invalid(
            path.to_owned(),
            "a file path is also used as a directory",
        ));
    }
    if !complete_shards(&variant.files) {
        return Err(invalid(
            path.to_owned(),
            "expected a standalone model GGUF or a complete set of numbered shards",
        ));
    }
    Ok(())
}

fn complete_shards(files: &[ModelFile]) -> bool {
    let mut main = files.iter().filter(|file| file.role == FileRole::Model);
    let Some(first) = main.next() else {
        return false;
    };
    let Some((stem, _, count)) = shard_parts(&first.path) else {
        return main.next().is_none();
    };
    let mut indices = HashSet::new();
    std::iter::once(first).chain(main).all(|file| {
        shard_parts(&file.path).is_some_and(|(prefix, index, total)| {
            prefix == stem
                && total == count
                && (1..=count).contains(&index)
                && indices.insert(index)
        })
    }) && indices.len() == count
}

fn shard_parts(path: &str) -> Option<(&str, usize, usize)> {
    let path = path.get(..path.len().checked_sub(5)?)?; // validated .gguf extension
    let (prefix_index, count) = path.rsplit_once("-of-")?;
    let (prefix, index) = prefix_index.rsplit_once('-')?;
    if ![index, count]
        .iter()
        .all(|n| n.len() == 5 && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((prefix, index.parse().ok()?, count.parse().ok()?))
}

pub type LocalizedText = BTreeMap<String, String>;

#[derive(Debug, Deserialize)]
pub struct ChangelogEntry {
    pub version: String,
    pub date: String,
    pub summary: String,
    #[serde(default)]
    pub changes: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Model {
    pub id: String,
    pub display_name: String,
    pub family: Option<String>,
    pub description: Option<LocalizedText>,
    pub repo: String,
    pub repo_revision: Option<String>,
    pub license: Option<String>,
    pub capabilities: Capabilities,
    pub engine_requirement: Option<EngineRequirement>,
    pub default_context: Option<u32>,
    pub max_context: Option<u32>,
    pub context_note: Option<String>,
    pub sampling: Option<Sampling>,
    pub variants: Vec<Variant>,
    #[serde(default)]
    pub vram_presets: Vec<VramPreset>,
}

impl Model {
    pub fn variant(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|variant| variant.id == id)
    }

    /// Looks up the exact VRAM tier; there is no implicit fallback.
    pub fn vram_preset(&self, vram_gb: u32) -> Option<&VramPreset> {
        self.vram_presets
            .iter()
            .find(|preset| preset.vram_gb == vram_gb)
    }
}

#[derive(Debug, Deserialize)]
pub struct VramPreset {
    pub vram_gb: u32,
    pub variant_id: String,
    /// Minimum available system RAM, in GiB.
    pub min_ram_gb: u32,
    pub backends: Vec<String>,
    pub params: LaunchParams,
}

/// Typed launch settings, without paths, authentication or free-form arguments.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchParams {
    pub ctx_size: u32,
    /// `None` lets the engine choose the GPU layer count automatically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_layers: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit_target_mib: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_draft_n_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_min_tokens: Option<u32>,
}

impl LaunchParams {
    /// Checks numeric bounds and that a fit target is used only with auto offload.
    /// Model and companion compatibility are checked separately.
    pub fn validate(&self) -> bool {
        self.ctx_size > 0
            && self.gpu_layers.is_none_or(|n| (1..=1024).contains(&n))
            && self
                .fit_target_mib
                .is_none_or(|n| self.gpu_layers.is_none() && (512..=16384).contains(&n))
            && self.spec_draft_n_max.is_none_or(|n| (1..=16).contains(&n))
            && self
                .image_min_tokens
                .is_none_or(|n| (1..=4096).contains(&n))
    }
}

#[derive(Debug, Deserialize)]
pub struct Capabilities {
    pub chat: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub thinking: bool,
    #[serde(default)]
    pub agent: bool,
    #[serde(default)]
    pub audio: bool,
}

#[derive(Debug, Deserialize)]
pub struct EngineRequirement {
    pub engine: Option<String>,
    pub min_version: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Sampling {
    pub thinking: Option<SamplingParams>,
    pub non_thinking: Option<SamplingParams>,
    #[serde(default)]
    pub reasoning_effort_options: Vec<String>,
    pub default_reasoning_effort: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SamplingParams {
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<i32>,
    pub min_p: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub repetition_penalty: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct Variant {
    pub id: String,
    pub name: String,
    pub description: Option<LocalizedText>,
    pub quantization: String,
    /// The model weights include an MTP layer; this does not enable it at runtime.
    /// Omitted in legacy catalogs, where it defaults to false.
    #[serde(default)]
    pub mtp_embedded: bool,
    pub total_size_bytes: u64,
    pub vram_recommendation_gb: Option<u32>,
    pub requires_engine_min: Option<String>,
    pub files: Vec<ModelFile>,
}

#[derive(Debug, Deserialize)]
pub struct ModelFile {
    pub path: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub role: FileRole,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Model,
    Mmproj,
    Mtp,
}

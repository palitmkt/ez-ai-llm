use ez_ai_llm_core::{
    catalog::{Catalog, FileRole, LaunchParams, LocalizedText, Model, ModelFile, Variant},
    download::{DownloadPhase, DownloadProgress, ModelDownloader, verify_model_file},
    engine::{
        Backend, Build, EngineManager, ModelLaunch, MtpLaunch, Port, RunningServer, ServerError,
        ServiceTelemetry,
    },
    hardware::{Fit, FitReason, FitTarget, GpuMemory, Hardware, TextModel, telemetry},
};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent, ipc::Channel};

#[path = "api_key_store.rs"]
mod api_key_store;
#[path = "catalog_update.rs"]
mod catalog_update;
#[cfg(windows)]
#[path = "hermes_install.rs"]
mod hermes_install;
#[cfg(windows)]
#[path = "hermes_route.rs"]
mod hermes_route;
#[path = "login_start.rs"]
mod login_start;
#[path = "model_delete.rs"]
mod model_delete;
#[path = "model_params.rs"]
mod model_params;

const BUILD: Build = Build::SUPPORTED[0];
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const BUNDLED: &str = include_str!("../../../config/models.json");
const MAX_CATALOG_BYTES: u64 = 4 * 1024 * 1024;

type Shared = Arc<Mutex<Desktop>>;
type Reply<T> = Result<T, Fault>;

#[derive(Debug, Serialize)]
struct Fault {
    code: &'static str,
    detail: String,
}
fn fault(code: &'static str, detail: impl ToString) -> Fault {
    Fault {
        code,
        detail: detail.to_string(),
    }
}

struct Desktop {
    root: PathBuf,
    catalog: Catalog,
    catalog_source: CatalogSource,
    running: Option<(RunningServer, Active)>,
    login_pending: bool,
    _lock: File,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CatalogSource {
    Bundled,
    Cached,
    Manual,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Choice {
    Auto,
    Cuda,
    Vulkan,
    Cpu,
}
impl From<Backend> for Choice {
    fn from(value: Backend) -> Self {
        match value {
            Backend::Cuda => Self::Cuda,
            Backend::Vulkan => Self::Vulkan,
            Backend::Cpu => Self::Cpu,
        }
    }
}

#[derive(Deserialize)]
struct Selection {
    model: String,
    variant: String,
    vram_gb: Option<u32>,
    backend: Choice,
    context: u32,
    api_key: Option<String>,
    #[serde(default)]
    login_start: bool,
}

#[derive(Clone, Serialize)]
struct Active {
    model: String,
    variant: String,
    model_id: String,
    variant_id: String,
    backend: Choice,
    context: u32,
    pid: u32,
    endpoint: String,
    key_enabled: bool,
    key_saved: bool,
    context_save_failed: bool,
    login_save_failed: bool,
}

#[derive(Serialize)]
struct Overview {
    root: String,
    catalog_source: CatalogSource,
    build: &'static str,
    backend: Choice,
    candidates: Vec<Choice>,
    ram_total: Option<u64>,
    ram_available: Option<u64>,
    gpus: Vec<GpuRow>,
    models: Vec<ModelRow>,
    active: Option<Active>,
}
#[derive(Serialize)]
struct GpuRow {
    name: String,
    memory: &'static str,
    capacity: Option<u64>,
}

fn memory_label(memory: GpuMemory) -> &'static str {
    match memory {
        GpuMemory::Dedicated => "dedicated",
        GpuMemory::Unified => "unified",
        GpuMemory::Unknown => "unknown",
    }
}

#[derive(Serialize)]
struct HardwareMonitor {
    ram_total: Option<u64>,
    ram_available: Option<u64>,
    gpus: Vec<GpuMonitor>,
}

#[derive(Serialize)]
struct GpuMonitor {
    #[serde(flatten)]
    adapter: GpuRow,
    used: Option<u64>,
    utilization: Option<u32>,
    temperature: Option<u32>,
}

#[derive(Serialize)]
struct ServiceMonitor {
    endpoint: String,
    #[serde(flatten)]
    telemetry: ServiceTelemetry,
}
#[derive(Serialize)]
struct ModelRow {
    id: String,
    name: String,
    description: Option<LocalizedText>,
    license: Option<String>,
    variants: Vec<VariantRow>,
    presets: Vec<model_params::PresetRow>,
}
#[derive(Serialize)]
struct VariantRow {
    id: String,
    name: String,
    bytes: u64,
    fit: &'static str,
    reason: &'static str,
    context: u32,
    max_context: u32,
    last_context: Option<u32>,
    supported: bool,
    downloadable: bool,
    weights_present: bool,
    installed: bool,
    files: Vec<String>,
}
#[derive(Serialize)]
struct Progress {
    file: String,
    phase: &'static str,
    written: u64,
    total: u64,
}

fn read_catalog(root: &Path) -> Result<(Catalog, CatalogSource), Box<dyn std::error::Error>> {
    if let Some(manual) = read_catalog_file(&root.join("config"))? {
        return Ok((manual, CatalogSource::Manual));
    }
    if let Ok(Some(cached)) = read_catalog_file(&root.join("cache"))
        && !obsolete_qwen4_snapshot(&cached)
    {
        return Ok((cached, CatalogSource::Cached));
    }
    Ok((Catalog::parse(BUNDLED)?, CatalogSource::Bundled))
}

// The old launcher ignored projector and draft files. Supersede these two
// known snapshots with the corrected bundled one, never user-supplied config.
fn obsolete_qwen4_snapshot(catalog: &Catalog) -> bool {
    matches!(catalog.models(), [model]
        if model.id == "qwen4-35b-a3b"
            && model.repo == "unsloth/Qwen4-35B-A3B-GGUF"
            && model.repo_revision.as_deref() == Some("252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c")
            && model.variants.iter().all(|v| !v.mtp_embedded))
        && catalog
            .changelog
            .first()
            .is_some_and(|entry| matches!(entry.version.as_str(), "1.0.0" | "1.1.0"))
}

fn read_catalog_file(folder: &Path) -> Result<Option<Catalog>, Box<dyn std::error::Error>> {
    let path = folder.join("models.json");
    for (part, directory) in [(folder, true), (path.as_path(), false)] {
        match plain_metadata(part, directory) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let mut data = String::new();
    File::open(path)?
        .take(MAX_CATALOG_BYTES + 1)
        .read_to_string(&mut data)?;
    if data.len() as u64 > MAX_CATALOG_BYTES {
        return Err("models.json exceeds 4 MiB".into());
    }
    Ok(Some(Catalog::parse(&data)?))
}

fn plain_path(path: &Path, directory: bool) -> io::Result<()> {
    plain_metadata(path, directory).map(|_| ())
}

fn plain_metadata(path: &Path, directory: bool) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = meta.is_symlink();
    if reparse
        || (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        })
    {
        return Err(io::Error::other(format!(
            "not a regular portable path: {}",
            path.display()
        )));
    }
    Ok(meta)
}

fn weight_files(files: &[ModelFile]) -> impl Iterator<Item = &ModelFile> {
    files.iter().filter(|file| file.role == FileRole::Model)
}

// Listing checks metadata only. Starting a model still verifies its SHA-256.
fn model_present<'a>(
    root: &Path,
    model: &str,
    files: impl IntoIterator<Item = &'a ModelFile>,
) -> bool {
    let mut files = files.into_iter().peekable();
    let models = root.join("models");
    let folder = models.join(model);
    files.peek().is_some()
        && plain_path(&models, true).is_ok()
        && plain_path(&folder, true).is_ok()
        && files.all(|file| {
            let mut path = folder.clone();
            let mut parts = file.path.split('/').peekable();
            while let Some(part) = parts.next() {
                path.push(part);
                if parts.peek().is_some() && plain_path(&path, true).is_err() {
                    return false;
                }
            }
            plain_metadata(&path, false).is_ok_and(|meta| meta.len() == file.size_bytes)
        })
}

fn context_limit(model: &Model) -> u32 {
    // llama.cpp parses --ctx-size as a signed integer. Use the catalog cap
    // when known; the recommended starter context is not a model limit.
    const ENGINE_MAX: u32 = i32::MAX as u32;
    model
        .max_context
        .filter(|&n| n > 0)
        .unwrap_or(ENGINE_MAX)
        .min(ENGINE_MAX)
}

fn supports_variant(model: &Model, variant: &Variant) -> bool {
    engine_accepts(model, variant.requires_engine_min.as_deref())
        && model.repo_revision.is_some()
        && variant.files.iter().all(|file| file.sha256.is_some())
}

fn downloadable(model: &Model, variant: &Variant) -> bool {
    (model.capabilities.vision || model.capabilities.audio)
        && variant
            .files
            .iter()
            .any(|file| file.role == FileRole::Mmproj)
        && supports_variant(model, variant)
}

fn can_download(source: CatalogSource, model: &Model, variant: &Variant) -> bool {
    if !model.vram_presets.is_empty() {
        return supports_variant(model, variant)
            && model
                .vram_presets
                .iter()
                .any(|p| p.variant_id == variant.id);
    }
    if matches!(source, CatalogSource::Manual) {
        return supports_variant(model, variant);
    }
    downloadable(model, variant)
}

fn same_file(old: &ModelFile, new: &ModelFile) -> bool {
    old.role == new.role
        && old.path == new.path
        && old.size_bytes == new.size_bytes
        && old.sha256 == new.sha256
}

fn preserves_installed(root: &Path, current: &Catalog, next: &Catalog) -> bool {
    current.models().iter().all(|model| {
        model.variants.iter().all(|variant| {
            if !model_present(root, &model.id, weight_files(&variant.files)) {
                return true;
            }
            let Some(next_model) = next.model(&model.id) else {
                return false;
            };
            let Some(replacement) = next_model.variant(&variant.id) else {
                return false;
            };
            (!supports_variant(model, variant) || supports_variant(next_model, replacement))
                && model
                    .vram_presets
                    .iter()
                    .filter(|p| p.variant_id == variant.id)
                    .all(|old| {
                        next_model.vram_preset(old.vram_gb).is_some_and(|new| {
                            new.variant_id == old.variant_id
                                && old
                                    .backends
                                    .iter()
                                    .all(|backend| new.backends.contains(backend))
                        })
                    })
                && weight_files(&variant.files).count() == weight_files(&replacement.files).count()
                && weight_files(&variant.files)
                    .all(|old| weight_files(&replacement.files).any(|new| same_file(old, new)))
                && (!model_present(root, &model.id, &variant.files)
                    || variant
                        .files
                        .iter()
                        .filter(|f| f.role != FileRole::Model)
                        .all(|old| replacement.files.iter().any(|new| same_file(old, new))))
                && (!variant.mtp_embedded
                    || replacement.mtp_embedded
                    || replacement.files.iter().any(|f| f.role == FileRole::Mtp))
        })
    })
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use model_params::tests::FIXTURE;

    #[test]
    fn offline_cached_download_persists_the_default_and_delete_keeps_ini() {
        let root = tempfile::tempdir().unwrap();
        let mut desktop = Desktop::open(root.path().to_owned()).unwrap();
        desktop.catalog = Catalog::parse(FIXTURE).unwrap();
        let folder = root.path().join("models/fixture");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("weight.gguf"), b"test").unwrap();
        let selection = |tier| Selection {
            model: "fixture".into(),
            variant: "Q4".into(),
            vram_gb: Some(tier),
            context: 0,
            backend: Choice::Cpu,
            api_key: None,
            login_start: false,
        };
        let progress = Channel::new(|_| Ok(()));
        assert_eq!(
            desktop
                .act(selection(24), true, &progress)
                .err()
                .unwrap()
                .code,
            "selection"
        );
        // CPU does not qualify for this preset, but the pinned GGUF is verified
        // from cache and a manual download needs no CPU engine or network here.
        assert!(
            desktop
                .act(selection(12), true, &progress)
                .unwrap()
                .is_none()
        );
        assert!(
            desktop
                .act(selection(16), true, &progress)
                .unwrap()
                .is_none()
        );
        let preset_dir = folder.join(".ez-presets/Q4");
        assert_eq!(
            fs::read_to_string(preset_dir.join("default-tier")).unwrap(),
            "12\n"
        );
        let edited = "# keep this edit\nctx-size=4096\n";
        fs::write(preset_dir.join("12gb/params.ini"), edited).unwrap();
        desktop.delete_model("fixture", "Q4").unwrap();
        assert!(!folder.join("weight.gguf").exists());
        assert_eq!(
            fs::read_to_string(preset_dir.join("12gb/params.ini")).unwrap(),
            edited
        );
        assert!(preset_dir.join("16gb/params.ini").is_file());
    }

    #[test]
    fn refresh_preserves_presets_of_installed_variants() {
        let root = tempfile::tempdir().unwrap();
        let current = Catalog::parse(FIXTURE).unwrap();
        let next =
            Catalog::parse(&FIXTURE.replacen("\"vram_gb\":12", "\"vram_gb\":24", 1)).unwrap();
        assert!(preserves_installed(root.path(), &current, &next));
        let folder = root.path().join("models/fixture");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("weight.gguf"), b"test").unwrap();
        assert!(!preserves_installed(root.path(), &current, &next));
        assert!(preserves_installed(root.path(), &current, &current));
    }

    #[test]
    fn curated_models_offer_only_paired_variants_but_manual_legacy_can_offer_text() {
        let catalog = Catalog::parse(FIXTURE).unwrap();
        let model = catalog.model("fixture").unwrap();
        assert!(can_download(
            CatalogSource::Bundled,
            model,
            model.variant("Q4").unwrap()
        ));
        assert!(!can_download(
            CatalogSource::Bundled,
            model,
            model.variant("Q8").unwrap()
        ));
        let legacy = FIXTURE.split_once(",\"vram_presets\"").unwrap().0;
        let catalog = Catalog::parse(&format!("{legacy}}}]}}")).unwrap();
        let model = catalog.model("fixture").unwrap();
        assert!(model_params::rows(Path::new("never-read"), model, None, None).is_empty());
        let variant = model.variant("Q8").unwrap();
        assert!(can_download(CatalogSource::Manual, model, variant));
        assert!(!can_download(CatalogSource::Bundled, model, variant));
    }

    #[test]
    fn distinguishes_complete_weights_from_complete_multimodal_packages() {
        let root = tempfile::tempdir().unwrap();
        let file = |path: &str, role| ModelFile {
            path: path.to_owned(),
            url: String::new(),
            size_bytes: 4,
            sha256: None,
            role,
        };
        let files = [
            file("shards/a.gguf", FileRole::Model),
            file("shards/b.gguf", FileRole::Model),
            file("projector.gguf", FileRole::Mmproj),
        ];
        let folder = root.path().join("models/test/shards");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.gguf"), b"0000").unwrap();
        assert!(!model_present(root.path(), "test", &files));
        fs::write(folder.join("b.gguf"), b"00").unwrap();
        assert!(!model_present(root.path(), "test", &files));
        fs::write(folder.join("b.gguf"), b"0000").unwrap();
        assert!(!model_present(root.path(), "test", &files));
        assert!(model_present(root.path(), "test", &files[..2]));
        fs::write(folder.join("../projector.gguf"), b"0000").unwrap();
        assert!(model_present(root.path(), "test", &files));
    }

    #[test]
    fn loads_cached_list_offline_without_overriding_manual_config() {
        let root = tempfile::tempdir().unwrap();
        // Only change the display name, not the file paths or pinned URLs.
        let original = Catalog::parse(BUNDLED).unwrap();
        let old_name = &original.models()[0].display_name;
        let manual = root.path().join("config");
        let cache = root.path().join("cache");
        fs::create_dir(&manual).unwrap();
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("models.json"), "{}").unwrap();
        assert!(matches!(
            read_catalog(root.path()).unwrap().1,
            CatalogSource::Bundled
        ));
        let cached = BUNDLED.replacen(
            &format!("\"display_name\": \"{old_name}\""),
            "\"display_name\": \"Cached list\"",
            1,
        );
        fs::write(cache.join("models.json"), cached).unwrap();
        let (catalog, source) = read_catalog(root.path()).unwrap();
        assert!(matches!(source, CatalogSource::Cached));
        assert_eq!(catalog.models()[0].display_name, "Cached list");
        fs::write(manual.join("models.json"), BUNDLED).unwrap();
        let (catalog, source) = read_catalog(root.path()).unwrap();
        assert!(matches!(source, CatalogSource::Manual));
        assert_eq!(&catalog.models()[0].display_name, old_name);
    }

    #[test]
    fn obsolete_qwen_cache_does_not_override_bundle_or_manual_config() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        let legacy = include_str!("../../../config/models-qwen4-35b.json");
        assert!(obsolete_qwen4_snapshot(&Catalog::parse(legacy).unwrap()));
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("models.json"), legacy).unwrap();
        let (catalog, source) = read_catalog(root.path()).unwrap();
        assert!(matches!(source, CatalogSource::Bundled));
        assert!(!obsolete_qwen4_snapshot(&catalog));
        let manual = root.path().join("config");
        fs::create_dir(&manual).unwrap();
        fs::write(manual.join("models.json"), legacy).unwrap();
        assert!(matches!(
            read_catalog(root.path()).unwrap().1,
            CatalogSource::Manual
        ));
    }

    #[test]
    fn downloads_require_multimodal_assets_and_pinned_hashes() {
        let catalog = Catalog::parse(BUNDLED).unwrap();
        let model = &catalog.models()[0];
        assert!(!model.variants.is_empty());
        assert!(
            model
                .variants
                .iter()
                .all(|v| downloadable(model, v) && v.mtp_embedded)
        );
        let without_vision = BUNDLED.replacen("\"vision\": true", "\"vision\": false", 1);
        let catalog = Catalog::parse(&without_vision).unwrap();
        let model = &catalog.models()[0];
        assert!(
            model
                .variants
                .iter()
                .all(|v| supports_variant(model, v) && !downloadable(model, v))
        );
    }

    #[test]
    fn refuses_an_update_that_would_hide_a_downloaded_version() {
        let root = tempfile::tempdir().unwrap();
        let contents = r#"{"schema_version":1,"models":[{
            "id":"test-model","display_name":"Test","repo":"test/test-model",
            "capabilities":{"chat":true},"variants":[{
            "id":"F32","name":"F32","quantization":"F32","total_size_bytes":4,"files":[{
            "role":"model","path":"test.gguf","url":"https://huggingface.co/test/test-model/resolve/main/test.gguf","size_bytes":4
            }]}]}]}"#;
        let original = Catalog::parse(contents).unwrap();
        let replacement = Catalog::parse(BUNDLED).unwrap();
        assert!(preserves_installed(root.path(), &original, &replacement));
        let folder = root.path().join("models/test-model");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("test.gguf"), b"0000").unwrap();
        assert!(!preserves_installed(root.path(), &original, &replacement));
        assert!(preserves_installed(root.path(), &original, &original));
    }
}

fn engine_accepts(model: &Model, min: Option<&str>) -> bool {
    let req = model.engine_requirement.as_ref();
    let build_number = |tag: &str| tag.strip_prefix('b')?.parse::<u32>().ok();
    model.capabilities.chat
        && req
            .and_then(|r| r.engine.as_deref())
            .is_none_or(|engine| engine == "llama.cpp")
        && [min, req.and_then(|r| r.min_version.as_deref())]
            .into_iter()
            .flatten()
            .all(|tag| build_number(tag).is_some_and(|n| Some(n) <= build_number(BUILD.tag())))
}

fn backend_for(candidates: &[Backend], choice: Choice) -> Reply<Backend> {
    candidates
        .iter()
        .copied()
        .find(|&backend| choice == Choice::Auto || Choice::from(backend) == choice)
        .ok_or_else(|| fault("backend_unavailable", ""))
}

fn estimate(
    model: TextModel,
    hw: Option<&Hardware>,
    backend: Backend,
) -> (&'static str, &'static str, u32) {
    let default = model.starter_context;
    let Some(hw) = hw else {
        return ("caution", "unknown_hardware", default);
    };
    let target = match backend {
        Backend::Cpu => FitTarget::Cpu,
        _ => {
            let mut gpus = hw.gpus.iter().filter(|gpu| match backend {
                Backend::Cuda => gpu.support.cuda,
                _ => gpu.support.vulkan,
            });
            let Some(gpu) = gpus.next() else {
                return ("caution", "unknown_hardware", default);
            };
            if gpus.next().is_some() {
                return ("caution", "multiple_gpus", default);
            }
            FitTarget::Gpu(gpu)
        }
    };
    let estimate = model.estimate(hw.ram, target);
    (
        match estimate.fit {
            Fit::Likely => "likely",
            Fit::Caution => "caution",
            Fit::Insufficient => "insufficient",
        },
        match estimate.reason {
            FitReason::FitsStarter => "fits",
            FitReason::LowerContext => "shorter",
            FitReason::PartialOffloadUnverified => "partial",
            FitReason::MissingProfile => "unknown_profile",
            FitReason::MissingGpuBudget | FitReason::UnsupportedGpu => "unknown_hardware",
            FitReason::OverBudget => "over_budget",
        },
        estimate.suggested_context.unwrap_or(default),
    )
}

impl Desktop {
    fn open(root: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        let lock_path = root.join(".ez-ai-llm.lock");
        match plain_path(&lock_path, false) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.try_lock()?;
        let (catalog, catalog_source) = read_catalog(&root)?;
        Ok(Self {
            root,
            catalog,
            catalog_source,
            running: None,
            login_pending: login_start::requested(),
            _lock: lock,
        })
    }

    fn active(&mut self) -> Reply<Option<Active>> {
        if let Some((server, active)) = &mut self.running {
            if server.is_running().map_err(|e| fault("engine", e))? {
                return Ok(Some(active.clone()));
            }
            self.running = None;
        }
        Ok(None)
    }

    fn overview(&mut self, choice: Choice) -> Reply<Overview> {
        let active = self.active()?;
        let hw = Hardware::detect().ok();
        let candidates = hw
            .as_ref()
            .map_or_else(|| vec![Backend::Cpu], |hw| hw.gpu_support().backends());
        let selected_backend = backend_for(&candidates, choice).ok();
        let backend = selected_backend.unwrap_or(candidates[0]);
        let models = self
            .catalog
            .models()
            .iter()
            .map(|model| ModelRow {
                id: model.id.clone(),
                name: model.display_name.clone(),
                description: model.description.clone(),
                license: model.license.clone(),
                presets: model_params::rows(&self.root, model, hw.as_ref(), selected_backend),
                variants: model
                    .variants
                    .iter()
                    .filter_map(|v| {
                        let text = TextModel::from_catalog(model, &v.id, None)?;
                        // Attachment disk bytes count in the package; there is no
                        // audited full-runtime memory profile for this setup yet.
                        let (fit, reason, context) = if v.mtp_embedded
                            || v.files.iter().any(|file| file.role != FileRole::Model)
                        {
                            ("caution", "unknown_profile", text.starter_context)
                        } else {
                            estimate(text, hw.as_ref(), backend)
                        };
                        Some(VariantRow {
                            id: v.id.clone(),
                            name: v.name.clone(),
                            bytes: v.total_size_bytes,
                            fit,
                            reason,
                            context,
                            max_context: context_limit(model),
                            last_context: model_params::last_context(&self.root, model, v, None),
                            supported: supports_variant(model, v),
                            downloadable: can_download(self.catalog_source, model, v),
                            weights_present: model_present(
                                &self.root,
                                &model.id,
                                weight_files(&v.files),
                            ),
                            installed: model_present(&self.root, &model.id, &v.files),
                            files: v.files.iter().map(|f| f.path.clone()).collect(),
                        })
                    })
                    .collect(),
            })
            .collect();
        Ok(Overview {
            root: self.root.display().to_string(),
            catalog_source: self.catalog_source,
            build: BUILD.tag(),
            backend: backend.into(),
            candidates: candidates.into_iter().map(Choice::from).collect(),
            ram_total: hw.as_ref().map(|hw| hw.ram.total_bytes),
            ram_available: hw.as_ref().map(|hw| hw.ram.available_bytes),
            gpus: hw
                .into_iter()
                .flat_map(|hw| hw.gpus)
                .map(|gpu| GpuRow {
                    name: gpu.name,
                    memory: memory_label(gpu.memory),
                    capacity: match gpu.memory {
                        GpuMemory::Dedicated => (gpu.dedicated_capacity_bytes > 0)
                            .then_some(gpu.dedicated_capacity_bytes),
                        GpuMemory::Unified => gpu.shared_capacity_bytes,
                        GpuMemory::Unknown => None,
                    },
                })
                .collect(),
            models,
            active,
        })
    }

    fn update_catalog(&mut self, choice: Choice) -> Reply<Overview> {
        if matches!(self.catalog_source, CatalogSource::Manual) {
            return Err(fault("catalog_manual_hint", ""));
        }
        let (data, next) =
            catalog_update::fetch().map_err(|e| fault("catalog_update_failed", e))?;
        if obsolete_qwen4_snapshot(&next) {
            return Err(fault("catalog_update_failed", ""));
        }
        if !preserves_installed(&self.root, &self.catalog, &next) {
            return Err(fault("catalog_update_conflict", ""));
        }
        catalog_update::save(&self.root, &data).map_err(|e| fault("catalog_update_failed", e))?;
        self.catalog = next;
        self.catalog_source = CatalogSource::Cached;
        self.overview(choice)
    }

    fn act(
        &mut self,
        select: Selection,
        download: bool,
        progress: &Channel<Progress>,
    ) -> Reply<Option<Active>> {
        if self.active()?.is_some() {
            return Err(fault("running", ""));
        }
        let model = self
            .catalog
            .model(&select.model)
            .ok_or_else(|| fault("selection", ""))?;
        let variant = model
            .variant(&select.variant)
            .ok_or_else(|| fault("selection", ""))?;
        if !supports_variant(model, variant) {
            return Err(fault("selection", ""));
        }
        let preset = model_params::choose(&self.root, model, variant, select.vram_gb, download)?;
        if download && !can_download(self.catalog_source, model, variant) {
            return Err(fault("selection", ""));
        }
        let files = &variant.files;
        let candidates = Hardware::detect()
            .map_or_else(|_| vec![Backend::Cpu], |hw| hw.gpu_support().backends());
        let selected = backend_for(&candidates, select.backend);
        let backend = match preset {
            None => Some(selected?),
            // Manual packages may be downloaded for another machine. Don't
            // install or silently switch to an engine not declared by the preset.
            Some(p) => selected
                .ok()
                .filter(|&b| model_params::allows_backend(p, b)),
        };
        if !download && backend.is_none() {
            return Err(fault("backend_unavailable", ""));
        }
        if let Some(p) = preset.filter(|_| download) {
            model_params::prepare_download(&self.root, model, variant, p)?;
        }
        let manager = EngineManager::new(&self.root).map_err(|e| fault("engine", e))?;
        let engine = backend
            .map(|b| manager.installed(BUILD, b))
            .transpose()
            .map_err(|e| fault("engine", e))?
            .flatten();
        if download {
            let downloader = ModelDownloader::new().map_err(|e| fault("download_failed", e))?;
            for file in files {
                let mut emit = reporter(progress, &file.path);
                downloader
                    .download_file(
                        &self.root,
                        &self.catalog,
                        &model.id,
                        &variant.id,
                        &file.path,
                        &mut emit,
                    )
                    .map_err(|e| fault("download_failed", format!("{}: {e}", file.path)))?;
            }
            if let Some(p) = preset {
                model_params::remember_download(&self.root, model, variant, p)?;
            }
            if let Some(backend) = backend.filter(|_| engine.is_none()) {
                let mut update = None;
                manager
                    .install(BUILD, backend, |asset, status| {
                        let name = asset.filename();
                        if update.as_ref().is_none_or(|(prev, _)| *prev != name) {
                            update = Some((name, reporter(progress, name)));
                        }
                        if let Some((_, emit)) = update.as_mut() {
                            emit(status);
                        }
                    })
                    .map_err(|e| fault("engine_download", e))?;
            }
            return Ok(None);
        }
        let context = select.context;
        if !(1..=context_limit(model)).contains(&context) {
            return Err(fault("context_invalid", ""));
        }
        let mut params = model_params::launch_params(&self.root, model, variant, preset)?;
        if let Some(params) = &mut params {
            params.ctx_size = context;
        }
        let engine = engine.ok_or_else(|| fault("not_ready", ""))?;
        for file in files {
            let _ = progress.send(Progress {
                file: file.path.clone(),
                phase: "verifying",
                written: 0,
                total: file.size_bytes,
            });
            if !verify_model_file(
                &self.root,
                &self.catalog,
                &model.id,
                &variant.id,
                &file.path,
            )
            .map_err(|e| fault("verify", e))?
            {
                return Err(fault("not_ready", &file.path));
            }
            let _ = progress.send(Progress {
                file: file.path.clone(),
                phase: "complete",
                written: file.size_bytes,
                total: file.size_bytes,
            });
        }
        // Validated split names are padded and the complete shard set is present.
        let entry = weight_files(files)
            .map(|f| f.path.as_str())
            .min()
            .ok_or_else(|| fault("selection", ""))?;
        let _ = progress.send(Progress {
            file: entry.to_owned(),
            phase: "loading",
            written: 0,
            total: 0,
        });
        let path_for = |role| {
            files
                .iter()
                .find(|f| f.role == role)
                .map(|f| format!("{}/{}", model.id, f.path))
        };
        let mmproj = path_for(FileRole::Mmproj);
        let draft = path_for(FileRole::Mtp);
        let mtp = if variant.mtp_embedded {
            MtpLaunch::Embedded
        } else {
            draft
                .as_deref()
                .map_or(MtpLaunch::Disabled, MtpLaunch::External)
        };
        let launch = ModelLaunch {
            model: &format!("{}/{entry}", model.id),
            mmproj: mmproj.as_deref(),
            mtp,
        };
        let timeout = Duration::from_secs(180);
        let key = select.api_key.filter(|key| !key.is_empty());
        let params = params.unwrap_or(LaunchParams {
            ctx_size: context,
            gpu_layers: None,
            fit_target_mib: None,
            spec_draft_n_max: None,
            image_min_tokens: None,
        });
        let server = engine
            .start_model_with_params_on_port(&launch, &params, timeout, key, Port::DESKTOP)
            .map_err(|e| match e {
                ServerError::InvalidApiKey => fault("api_key_invalid", ""),
                ServerError::PortInUse(_) => fault("model_port_busy", ""),
                _ => fault("start_failed", e),
            })?;
        let key_saved = api_key_store::save(&self.root, server.api_key()).is_ok();
        let tier = preset.map(|p| p.vram_gb);
        let context_save_failed =
            model_params::remember_context(&self.root, model, variant, tier, context).is_err();
        let backend = backend
            .expect("a started engine has a selected backend")
            .into();
        let login_save_failed = select.login_start
            && (!key_saved
                || login_start::enable(
                    &self.root,
                    &login_start::Profile {
                        model: model.id.clone(),
                        variant: variant.id.clone(),
                        vram_gb: tier,
                        backend,
                        context,
                        key_required: server.api_key().is_some(),
                    },
                )
                .is_err());
        let entry_bytes = files
            .iter()
            .find(|file| file.path == entry)
            .map_or(0, |file| file.size_bytes);
        let _ = progress.send(Progress {
            file: entry.to_owned(),
            phase: "complete",
            written: entry_bytes,
            total: entry_bytes,
        });
        let active = Active {
            model: model.display_name.clone(),
            variant: variant.name.clone(),
            model_id: model.id.clone(),
            variant_id: variant.id.clone(),
            backend,
            context,
            pid: server.pid(),
            endpoint: server.base_url().to_owned(),
            key_enabled: server.api_key().is_some(),
            key_saved,
            context_save_failed,
            login_save_failed,
        };
        self.running = Some((server, active.clone()));
        Ok(Some(active))
    }

    fn restore_login_model(&mut self) -> Reply<Option<Active>> {
        if !std::mem::take(&mut self.login_pending)
            || !login_start::enabled().map_err(|_| fault("login_settings_failed", ""))?
        {
            return Ok(None);
        }
        let profile = login_start::load(&self.root)
            .ok()
            .flatten()
            .ok_or_else(|| fault("login_profile_failed", ""))?;
        let mut selection = profile
            .into_selection(&self.root)
            .map_err(|_| fault("login_key_failed", ""))?;
        if let Some(model) = self.catalog.model(&selection.model)
            && let Some(variant) = model.variant(&selection.variant)
        {
            let tier = model_params::choose(&self.root, model, variant, selection.vram_gb, false)?
                .map(|p| p.vram_gb);
            if let Some(context) = model_params::last_context(&self.root, model, variant, tier)
                .filter(|&n| n <= context_limit(model))
            {
                selection.context = context;
            }
        }
        self.act(selection, false, &Channel::new(|_| Ok(())))
    }

    fn stop(&mut self) -> Reply<()> {
        if let Some((server, _)) = &mut self.running {
            server.stop().map_err(|e| fault("engine", e))?;
        }
        self.running = None;
        Ok(())
    }

    fn delete_model(&mut self, model: &str, variant: &str) -> Reply<()> {
        let active = self.active()?;
        let running = active
            .as_ref()
            .map(|a| (a.model_id.as_str(), a.variant_id.as_str()));
        // Delete only catalog-managed GGUFs; preserve editable INIs and the
        // variant's default tier so a reinstall can reuse the user's settings.
        model_delete::delete(&self.root, &self.catalog, model, variant, running)
    }

    fn service_monitor(&mut self) -> Reply<Option<ServiceMonitor>> {
        let Some((server, active)) = self.running.as_mut() else {
            return Ok(None);
        };
        let telemetry = server.telemetry().map_err(|e| fault("engine", e))?;
        if !telemetry.running {
            self.running = None;
            return Ok(None);
        }
        Ok(Some(ServiceMonitor {
            endpoint: active.endpoint.clone(),
            telemetry,
        }))
    }

    fn running_server(&mut self) -> Reply<&RunningServer> {
        if let Some((server, _)) = &mut self.running
            && server.is_running().map_err(|e| fault("engine", e))?
        {
            return Ok(server);
        }
        Err(fault("webui_not_running", ""))
    }
}

fn reporter<'a>(
    channel: &'a Channel<Progress>,
    file: &'a str,
) -> impl FnMut(DownloadProgress) + 'a {
    let mut last: Option<(Instant, DownloadPhase, u64)> = None;
    move |p| {
        let now = Instant::now();
        if p.phase == DownloadPhase::Transferring
            && last.is_some_and(|(time, phase, written)| {
                phase == p.phase
                    && written <= p.written_bytes
                    && now.duration_since(time) < Duration::from_millis(150)
            })
        {
            return;
        }
        last = Some((now, p.phase, p.written_bytes));
        let _ = channel.send(Progress {
            file: file.to_owned(),
            phase: match p.phase {
                DownloadPhase::Checking => "verifying",
                DownloadPhase::Transferring => "transferring",
                DownloadPhase::Complete => "complete",
            },
            written: p.written_bytes,
            total: p.total_bytes,
        });
    }
}

async fn worker<T: Send + 'static>(
    state: State<'_, Shared>,
    task: impl FnOnce(&mut Desktop) -> Reply<T> + Send + 'static,
) -> Reply<T> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let mut desktop = state.try_lock().map_err(|_| fault("busy", ""))?;
        task(&mut desktop)
    })
    .await
    .map_err(|e| fault("internal", e))?
}

fn display_version(version: &str) -> &str {
    if version.contains(['-', '+']) {
        version
    } else {
        version.strip_suffix(".0").unwrap_or(version)
    }
}

#[tauri::command]
fn app_version() -> &'static str {
    display_version(APP_VERSION)
}

#[cfg(test)]
mod version_tests {
    use super::display_version;

    #[test]
    fn omits_zero_patch_only_for_plain_release_versions() {
        assert_eq!(display_version("1.0.0"), "1.0");
        assert_eq!(display_version("1.0.1"), "1.0.1");
        assert_eq!(display_version("1.0.0-rc.0"), "1.0.0-rc.0");
        assert_eq!(display_version("1.0.0+build.0"), "1.0.0+build.0");
    }
}

#[tauri::command]
async fn overview(state: State<'_, Shared>, backend: Choice) -> Reply<Overview> {
    worker(state, move |desktop| desktop.overview(backend)).await
}
#[tauri::command]
async fn update_catalog(state: State<'_, Shared>, backend: Choice) -> Reply<Overview> {
    worker(state, move |desktop| desktop.update_catalog(backend)).await
}
#[tauri::command]
async fn perform(
    state: State<'_, Shared>,
    selection: Selection,
    download: bool,
    progress: Channel<Progress>,
) -> Reply<Option<Active>> {
    worker(state, move |desktop| {
        desktop.act(selection, download, &progress)
    })
    .await
}
#[tauri::command]
async fn active(state: State<'_, Shared>) -> Reply<Option<Active>> {
    worker(state, Desktop::active).await
}

#[tauri::command]
async fn service_monitor(state: State<'_, Shared>) -> Reply<Option<ServiceMonitor>> {
    worker(state, Desktop::service_monitor).await
}

#[tauri::command]
async fn hardware_monitor() -> Reply<HardwareMonitor> {
    tauri::async_runtime::spawn_blocking(|| {
        let sample = telemetry::sample();
        HardwareMonitor {
            ram_total: sample.ram_total,
            ram_available: sample.ram_available,
            gpus: sample
                .gpus
                .into_iter()
                .map(|gpu| GpuMonitor {
                    adapter: GpuRow {
                        name: gpu.name,
                        memory: memory_label(gpu.memory),
                        capacity: gpu.capacity,
                    },
                    used: gpu.used,
                    utilization: gpu.utilization,
                    temperature: gpu.temperature,
                })
                .collect(),
        }
    })
    .await
    .map_err(|e| fault("internal", e))
}
#[tauri::command]
async fn stop(state: State<'_, Shared>) -> Reply<()> {
    worker(state, Desktop::stop).await
}
#[tauri::command]
async fn delete_model(state: State<'_, Shared>, model: String, variant: String) -> Reply<()> {
    worker(state, move |desktop| desktop.delete_model(&model, &variant)).await
}
#[tauri::command]
async fn open_webui(state: State<'_, Shared>) -> Reply<()> {
    worker(state, |desktop| {
        // Never accept a URL or credential from the frontend for this action.
        open_browser(desktop.running_server()?.base_url())
    })
    .await
}

#[tauri::command]
async fn saved_api_key(state: State<'_, Shared>) -> Reply<String> {
    worker(state, |desktop| {
        api_key_store::load(&desktop.root).map_err(|_| fault("api_key_load_failed", ""))
    })
    .await
}

#[tauri::command]
async fn restore_login_model(state: State<'_, Shared>) -> Reply<Option<Active>> {
    worker(state, Desktop::restore_login_model).await
}

#[tauri::command]
async fn login_start_status(state: State<'_, Shared>) -> Reply<LoginStartStatus> {
    worker(state, |desktop| {
        let configured = login_start::enabled().map_err(|_| fault("login_settings_failed", ""))?;
        Ok(LoginStartStatus {
            configured,
            pending: desktop.login_pending && configured,
        })
    })
    .await
}

#[derive(Serialize)]
struct LoginStartStatus {
    configured: bool,
    pending: bool,
}

#[tauri::command]
async fn disable_login_start(state: State<'_, Shared>) -> Reply<()> {
    worker(state, |_| {
        login_start::disable().map_err(|_| fault("login_disable_failed", ""))
    })
    .await
}

#[tauri::command]
async fn webui_key(state: State<'_, Shared>) -> Reply<String> {
    worker(state, |desktop| {
        desktop
            .running_server()?
            .api_key()
            .map(str::to_owned)
            .ok_or_else(|| fault("webui_key_failed", ""))
    })
    .await
}

#[derive(Serialize)]
struct HermesConnection {
    base_url: String,
    model: String,
    context_per_slot: Option<u32>,
    key_required: bool,
}

#[tauri::command]
async fn hermes_connection(state: State<'_, Shared>, pid: u32) -> Reply<HermesConnection> {
    worker(state, move |desktop| read_hermes_connection(desktop, pid)).await
}

fn read_hermes_connection(desktop: &mut Desktop, pid: u32) -> Reply<HermesConnection> {
    let unavailable = || fault("hermes_model_unavailable", "");
    let (server, _) = desktop.running.as_mut().ok_or_else(unavailable)?;
    if server.pid() != pid {
        return Err(unavailable());
    }
    let (model, context_per_slot) = server
        .model_details()
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    Ok(HermesConnection {
        base_url: format!("{}/v1", server.base_url()),
        model,
        context_per_slot,
        key_required: server.api_key().is_some(),
    })
}

#[derive(Serialize)]
struct HermesStatus {
    desktop: bool,
    cli: bool,
}

#[cfg(windows)]
// A one-use onboarding hint for a verified fresh install in this launcher run.
// Losing it on restart is intentional: do not guess whether setup has begun.
static HERMES_ACTION: Mutex<Option<PathBuf>> = Mutex::new(None);

#[tauri::command]
async fn hermes_status() -> Reply<HermesStatus> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(|| {
            let installed = hermes_install::detect().map_err(|code| fault(code, ""))?;
            let cli = if installed.desktop {
                hermes_install::config_cli(&installed).map_err(|code| fault(code, ""))?
            } else {
                installed.cli
            };
            Ok(HermesStatus {
                desktop: installed.desktop,
                cli: cli.is_some(),
            })
        })
        .await
        .map_err(|_| fault("hermes_status_failed", ""))?
    }
    #[cfg(not(windows))]
    Err(fault("hermes_status_failed", ""))
}

#[derive(Serialize)]
struct HermesInstalled {
    shortcut_failed: bool,
}

#[tauri::command]
async fn hermes_install(progress: Channel<&'static str>) -> Reply<HermesInstalled> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let mut fresh = HERMES_ACTION.try_lock().map_err(|_| fault("busy", ""))?;
            let outcome = hermes_install::install(|phase| {
                let _ = progress.send(phase);
            })
            .map_err(|code| fault(code, ""))?;
            if outcome.fresh {
                *fresh = hermes_install::detect()
                    .ok()
                    .filter(|installed| installed.desktop)
                    .and_then(|installed| hermes_install::config_cli(&installed).ok().flatten());
            }
            Ok(HermesInstalled {
                shortcut_failed: outcome.shortcut_failed,
            })
        })
        .await
        .map_err(|_| fault("hermes_install_failed", ""))?
    }
    #[cfg(not(windows))]
    {
        let _ = progress;
        Err(fault("hermes_install_failed", ""))
    }
}

#[derive(Serialize)]
struct HermesConnected {
    opened: bool,
    onboarding_failed: bool,
}

#[tauri::command]
async fn hermes_connect(state: State<'_, Shared>, pid: u32) -> Reply<HermesConnected> {
    #[cfg(windows)]
    {
        worker(state, move |desktop| {
            let mut fresh = HERMES_ACTION.try_lock().map_err(|_| fault("busy", ""))?;
            let connection = read_hermes_connection(desktop, pid)?;
            if connection.key_required {
                return Err(fault("hermes_requires_no_key", ""));
            }
            let installed = hermes_install::detect().map_err(|code| fault(code, ""))?;
            let cli = hermes_install::config_cli(&installed)
                .map_err(|code| fault(code, ""))?
                .ok_or_else(|| fault("hermes_cli_unavailable", ""))?;
            hermes_route::connect(
                &cli,
                &desktop.root,
                &connection.base_url,
                &connection.model,
                connection.context_per_slot,
            )
            .map_err(|code| fault(code, ""))?;
            let onboarding_failed = fresh.take().as_ref() == Some(&cli)
                && hermes_route::skip_fresh_onboarding(&cli).is_err();
            Ok(HermesConnected {
                opened: hermes_install::open(&installed).is_ok(),
                onboarding_failed,
            })
        })
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (state, pid);
        Err(fault("hermes_cli_unavailable", ""))
    }
}

#[cfg(windows)]
fn open_browser(url: &str) -> Reply<()> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let open = windows_sys::w!("open");
    // Callers supply an owned loopback URL or a fixed destination, never argv.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            open,
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > 32 {
        Ok(())
    } else {
        Err(fault("webui_open_failed", ""))
    }
}

#[cfg(not(windows))]
fn open_browser(_url: &str) -> Reply<()> {
    Err(fault("webui_open_failed", ""))
}

pub fn run() {
    let result = tauri::Builder::default()
        .setup(|app| {
            let executable = env::current_exe()?;
            let root = executable
                .parent()
                .ok_or("missing executable directory")?
                .to_path_buf();
            let desktop = match Desktop::open(root.clone()) {
                Err(error)
                    if login_start::requested()
                        && matches!(
                            error.downcast_ref::<std::fs::TryLockError>(),
                            Some(std::fs::TryLockError::WouldBlock)
                        ) =>
                {
                    app.handle().exit(0);
                    return Ok(());
                }
                result => result?,
            };
            let data = root.join("webview");
            match fs::create_dir(&data) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => plain_path(&data, true)?,
                Err(e) => return Err(e.into()),
            }
            app.manage(Arc::new(Mutex::new(desktop)));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title(format!("ez-ai-llm v{}", app_version()))
                .inner_size(1080.0, 780.0)
                .min_inner_size(560.0, 540.0)
                .data_directory(data)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<Shared>();
                if !state
                    .try_lock()
                    .is_ok_and(|mut desktop| desktop.stop().is_ok())
                {
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_version,
            overview,
            update_catalog,
            perform,
            active,
            service_monitor,
            hardware_monitor,
            stop,
            delete_model,
            open_webui,
            saved_api_key,
            restore_login_model,
            login_start_status,
            disable_login_start,
            webui_key,
            hermes_connection,
            hermes_status,
            hermes_install,
            hermes_connect
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        let detail = format!(
            "無法開啟 ez-ai-llm。請使用可寫入的專用資料夾，確認沒有其他實例正在使用。\n\nCould not open ez-ai-llm. Use a private writable folder and close any other copy in that folder.\n\n{error}"
        );
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            let message: Vec<u16> = detail.encode_utf16().chain([0]).collect();
            let title: Vec<u16> = "ez-ai-llm".encode_utf16().chain([0]).collect();
            // Both NUL-terminated buffers live for the entire synchronous call.
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONERROR,
                )
            };
        }
        eprintln!("{detail}");
        std::process::exit(1);
    }
}

use ez_ai_llm_core::{
    catalog::{Catalog, FileRole, LocalizedText, Model, ModelFile},
    download::{DownloadPhase, DownloadProgress, ModelDownloader, verify_model_file},
    engine::{Backend, Build, EngineManager, RunningServer},
    hardware::{Fit, FitReason, FitTarget, GpuMemory, Hardware, TextModel},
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

const BUILD: Build = Build::SUPPORTED[0];
const BUNDLED: &str = include_str!("../../../config/models-qwen4-35b.json");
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
    local_catalog: bool,
    running: Option<(RunningServer, Active)>,
    _lock: File,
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
    backend: Choice,
    context: u32,
}

#[derive(Clone, Serialize)]
struct Active {
    model: String,
    variant: String,
    backend: Choice,
    context: u32,
    endpoint: String,
}

#[derive(Serialize)]
struct Overview {
    root: String,
    local_catalog: bool,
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
    available: Option<u64>,
}
#[derive(Serialize)]
struct ModelRow {
    id: String,
    name: String,
    description: Option<LocalizedText>,
    license: Option<String>,
    variants: Vec<VariantRow>,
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
    supported: bool,
    files: Vec<String>,
}
#[derive(Serialize)]
struct Progress {
    file: String,
    phase: &'static str,
    written: u64,
    total: u64,
}

fn read_catalog(root: &Path) -> Result<(Catalog, bool), Box<dyn std::error::Error>> {
    let folder = root.join("config");
    if let Err(e) = fs::symlink_metadata(&folder) {
        if e.kind() == io::ErrorKind::NotFound {
            return Ok((Catalog::parse(BUNDLED)?, false));
        }
        return Err(e.into());
    }
    plain_path(&folder, true)?;
    let path = folder.join("models.json");
    match plain_path(&path, false) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((Catalog::parse(BUNDLED)?, false));
        }
        Err(e) => return Err(e.into()),
    }
    let mut data = String::new();
    File::open(path)?
        .take(MAX_CATALOG_BYTES + 1)
        .read_to_string(&mut data)?;
    if data.len() as u64 > MAX_CATALOG_BYTES {
        return Err("models.json exceeds 4 MiB".into());
    }
    Ok((Catalog::parse(&data)?, true))
}

fn plain_path(path: &Path, directory: bool) -> io::Result<()> {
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
    Ok(())
}

fn text_files(files: &[ModelFile]) -> impl Iterator<Item = &ModelFile> {
    files.iter().filter(|file| file.role == FileRole::Model)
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
        let (catalog, local_catalog) = read_catalog(&root)?;
        Ok(Self {
            root,
            catalog,
            local_catalog,
            running: None,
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
        let backend = backend_for(&candidates, choice).unwrap_or(candidates[0]);
        let models = self
            .catalog
            .models()
            .iter()
            .map(|model| ModelRow {
                id: model.id.clone(),
                name: model.display_name.clone(),
                description: model.description.clone(),
                license: model.license.clone(),
                variants: model
                    .variants
                    .iter()
                    .filter_map(|v| {
                        let text = TextModel::from_catalog(model, &v.id, None)?;
                        let (fit, reason, context) = estimate(text, hw.as_ref(), backend);
                        Some(VariantRow {
                            id: v.id.clone(),
                            name: v.name.clone(),
                            bytes: text.weights_bytes,
                            fit,
                            reason,
                            context,
                            max_context: model
                                .max_context
                                .filter(|&n| n > 0)
                                .unwrap_or(text.starter_context),
                            supported: engine_accepts(model, v.requires_engine_min.as_deref())
                                && model.repo_revision.is_some()
                                && text_files(&v.files).all(|file| file.sha256.is_some()),
                            files: text_files(&v.files).map(|f| f.path.clone()).collect(),
                        })
                    })
                    .collect(),
            })
            .collect();
        Ok(Overview {
            root: self.root.display().to_string(),
            local_catalog: self.local_catalog,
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
                    memory: match gpu.memory {
                        GpuMemory::Dedicated => "dedicated",
                        GpuMemory::Unified => "unified",
                        GpuMemory::Unknown => "unknown",
                    },
                    available: gpu.local_available_bytes,
                })
                .collect(),
            models,
            active,
        })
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
        let text = TextModel::from_catalog(model, &variant.id, None)
            .ok_or_else(|| fault("selection", ""))?;
        let max = model
            .max_context
            .filter(|&n| n > 0)
            .unwrap_or(text.starter_context);
        if !engine_accepts(model, variant.requires_engine_min.as_deref())
            || (!download && (select.context == 0 || select.context > max))
        {
            return Err(fault("selection", ""));
        }
        let files: Vec<_> = text_files(&variant.files).collect();
        if model.repo_revision.is_none() || files.iter().any(|file| file.sha256.is_none()) {
            return Err(fault("selection", ""));
        }
        let candidates = Hardware::detect()
            .map_or_else(|_| vec![Backend::Cpu], |hw| hw.gpu_support().backends());
        let backend = backend_for(&candidates, select.backend)?;
        let manager = EngineManager::new(&self.root).map_err(|e| fault("engine", e))?;
        let engine = manager
            .installed(BUILD, backend)
            .map_err(|e| fault("engine", e))?;
        if download {
            let downloader = ModelDownloader::new().map_err(|e| fault("download_failed", e))?;
            for file in &files {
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
            if engine.is_none() {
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
        let engine = engine.ok_or_else(|| fault("not_ready", ""))?;
        for file in &files {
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
        let entry = files
            .iter()
            .map(|f| f.path.as_str())
            .min()
            .ok_or_else(|| fault("selection", ""))?;
        let _ = progress.send(Progress {
            file: entry.to_owned(),
            phase: "loading",
            written: 0,
            total: 0,
        });
        let server = engine
            .start(
                &format!("{}/{entry}", model.id),
                select.context,
                Duration::from_secs(180),
            )
            .map_err(|e| fault("start_failed", e))?;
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
            backend: backend.into(),
            context: select.context,
            endpoint: server.base_url().to_owned(),
        };
        self.running = Some((server, active.clone()));
        Ok(Some(active))
    }

    fn stop(&mut self) -> Reply<()> {
        if let Some((server, _)) = &mut self.running {
            server.stop().map_err(|e| fault("engine", e))?;
        }
        self.running = None;
        Ok(())
    }
}

fn reporter<'a>(
    channel: &'a Channel<Progress>,
    file: &'a str,
) -> impl FnMut(DownloadProgress) + 'a {
    let mut last = None;
    move |p| {
        let now = Instant::now();
        if p.phase == DownloadPhase::Transferring
            && last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(150))
        {
            return;
        }
        last = Some(now);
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

#[tauri::command]
async fn overview(state: State<'_, Shared>, backend: Choice) -> Reply<Overview> {
    worker(state, move |desktop| desktop.overview(backend)).await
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
async fn stop(state: State<'_, Shared>) -> Reply<()> {
    worker(state, Desktop::stop).await
}

pub fn run() {
    let result = tauri::Builder::default()
        .setup(|app| {
            let executable = env::current_exe()?;
            let root = executable
                .parent()
                .ok_or("missing executable directory")?
                .to_path_buf();
            let desktop = Desktop::open(root.clone())?;
            let data = root.join("webview");
            match fs::create_dir(&data) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => plain_path(&data, true)?,
                Err(e) => return Err(e.into()),
            }
            app.manage(Arc::new(Mutex::new(desktop)));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("ez-ai-llm")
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
        .invoke_handler(tauri::generate_handler![overview, perform, active, stop])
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

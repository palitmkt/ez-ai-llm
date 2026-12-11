use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(test)]
use serde::Deserialize;
use thiserror::Error;

use super::{Backend, EngineError, EngineManager, InstalledEngine, install::require_windows_x64};
use crate::{
    catalog::{LaunchParams, portable_component},
    download::{ensure_directory, is_link},
};

#[derive(Debug, Error)]
pub enum ServerError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("could not start or stop the local llama-server: {0}")]
    Process(#[from] io::Error),
    #[error("could not create the local HTTP client: {0}")]
    Http(#[source] reqwest::Error),
    #[error("could not generate a local API key")]
    Random,
    #[error("the API key must be one ASCII token (1–256 characters)")]
    InvalidApiKey,
    #[error("select an existing GGUF under the portable models folder: {0}")]
    InvalidModel(String),
    #[error("invalid launch parameters or startup timeout")]
    InvalidOptions,
    #[error(
        "port {0} on 127.0.0.1 is already in use; close the other program or pick another port"
    )]
    PortInUse(u16),
    #[error("llama-server exited before the model was ready: {0}")]
    Exited(ExitStatus),
    #[error("llama-server did not become ready before the startup deadline")]
    NotReady,
}

/// Which TCP port on 127.0.0.1 the managed llama-server child binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    /// Let the OS pick a free port. Used by telemetry fixtures and tests.
    Ephemeral,
    /// Bind this exact port. If it is busy the launch fails with
    /// [`ServerError::PortInUse`]; nothing else on the machine is probed,
    /// connected to or killed.
    Fixed(u16),
}

impl Port {
    /// The user-approved fixed port for the desktop app.
    pub const DESKTOP: Self = Self::Fixed(16888);
}

mod telemetry;
pub use telemetry::ServiceTelemetry;
use telemetry::{Endpoint, LOCAL_TIMEOUT, get_local};

/// Owns only the child process created by `start`. Keep this handle alive while
/// serving requests; dropping it also stops the process on normal app shutdown.
pub struct RunningServer {
    child: Child,
    base_url: String,
    api_key: Option<String>,
    port: u16,
}

/// How speculative MTP decoding is launched. `Embedded` uses the MTP layer
/// already inside the main model; `External` adds a separate draft GGUF via
/// `--spec-draft-model`. Neither is verified by the HTTP health check: the
/// server reports readiness once it loads, and only acceptance statistics
/// during real inference prove that MTP decoding is actually engaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MtpLaunch<'a> {
    Disabled,
    Embedded,
    External(&'a str),
}

/// One model launch: a GGUF under `root/models` plus optional multimodal
/// projector and MTP options. All paths are slash-separated, relative to
/// `root/models`, validated like `model` before the server is started.
#[derive(Debug, Clone, Copy)]
pub struct ModelLaunch<'a> {
    pub model: &'a str,
    pub mmproj: Option<&'a str>,
    pub mtp: MtpLaunch<'a>,
}

impl InstalledEngine {
    /// Start an already downloaded GGUF on a blocking worker. `model` is a
    /// slash-separated path relative to `root/models`, using the first shard
    /// for a split model. This starts a single text model, not a model router.
    pub fn start(
        &self,
        model: &str,
        context_size: u32,
        startup_timeout: Duration,
    ) -> Result<RunningServer, ServerError> {
        self.start_with_key(model, context_size, startup_timeout, Some(api_key()?))
    }

    /// Like `start`, using the supplied key. `None` disables authentication on
    /// the loopback server; other applications on this machine can then access it.
    pub fn start_with_key(
        &self,
        model: &str,
        context_size: u32,
        startup_timeout: Duration,
        key: Option<String>,
    ) -> Result<RunningServer, ServerError> {
        self.start_model_with_key(
            &ModelLaunch {
                model,
                mmproj: None,
                mtp: MtpLaunch::Disabled,
            },
            context_size,
            startup_timeout,
            key,
        )
    }

    /// Like `start_with_key`, additionally selecting a multimodal projector
    /// and/or MTP speculative decoding for the launched model. Every supplied
    /// path is validated against local, non-link GGUF files under
    /// `root/models` before the server process is created.
    pub fn start_model_with_key(
        &self,
        launch: &ModelLaunch<'_>,
        context_size: u32,
        startup_timeout: Duration,
        key: Option<String>,
    ) -> Result<RunningServer, ServerError> {
        self.start_model_with_params(
            launch,
            &LaunchParams {
                ctx_size: context_size,
                gpu_layers: None,
                fit_target_mib: None,
                spec_draft_n_max: None,
                image_min_tokens: None,
            },
            startup_timeout,
            key,
        )
    }

    /// Starts a local model with typed arguments. Draft depth overrides the
    /// default of two only for an MTP launch, and image tokens require a
    /// projector. The CPU build ignores GPU tuning for QA.
    pub fn start_model_with_params(
        &self,
        launch: &ModelLaunch<'_>,
        params: &LaunchParams,
        startup_timeout: Duration,
        key: Option<String>,
    ) -> Result<RunningServer, ServerError> {
        self.start_model_with_params_on_port(launch, params, startup_timeout, key, Port::Ephemeral)
    }

    /// Like `start_model_with_params`, binding the child to an explicit
    /// [`Port`] on 127.0.0.1. `Port::DESKTOP` is the user-approved fixed
    /// 127.0.0.1:16888; a busy port fails with [`ServerError::PortInUse`]
    /// without probing or stopping any other process.
    pub fn start_model_with_params_on_port(
        &self,
        launch: &ModelLaunch<'_>,
        params: &LaunchParams,
        startup_timeout: Duration,
        key: Option<String>,
        port: Port,
    ) -> Result<RunningServer, ServerError> {
        require_windows_x64()?;
        validate_api_key(key.as_deref())?;
        if startup_timeout.is_zero() {
            return Err(ServerError::InvalidOptions);
        }
        let mut command = Command::new(self.executable());
        build_launch_command(&self.root, self.backend, launch, params, &mut command)?;
        let manager = EngineManager::new(&self.root)?;
        let engine =
            manager
                .installed(self.build, self.backend)?
                .ok_or(EngineError::InvalidBundle(
                    "the engine is no longer installed",
                ))?;

        // Reserve the requested port while preparing the child. For a fixed
        // port a busy listener fails here instead of racing the bind; for an
        // ephemeral reservation, if something takes the port before bind, the
        // child will fail to start.
        let reservation = reserve_port(port)?;
        let port = reservation.local_addr()?.port();
        let cache = self.root.join("cache");
        ensure_directory(&cache).map_err(EngineError::from)?;
        let cache = cache.join("llama.cpp");
        ensure_directory(&cache).map_err(EngineError::from)?;
        command
            .current_dir(engine.directory())
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--offline",
                "--ui",
                "--cors-origins",
                "localhost",
                "--no-ui-mcp-proxy",
                "--no-slots",
                "--metrics",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (name, _) in env::vars_os() {
            let upper = name.to_string_lossy().to_ascii_uppercase();
            if ["LLAMA_", "GGML_", "MTMD_", "HF_", "CPPHTTPLIB_"]
                .iter()
                .any(|prefix| upper.starts_with(prefix))
            {
                command.env_remove(name);
            }
        }
        command
            .env_remove("LLAMA_ARG_STATIC_PATH")
            .env_remove("LLAMA_API_KEY")
            .env("LLAMA_CACHE", &cache)
            .env("HF_HUB_CACHE", &cache)
            .env("CUDA_CACHE_PATH", &cache);
        if let Some(key) = &key {
            command.env("LLAMA_API_KEY", key);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        drop(reservation);
        let mut server = RunningServer {
            child: command.spawn()?,
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: key,
            port,
        };
        server.wait_ready(startup_timeout)?;
        Ok(server)
    }
}

/// Binds the reservation for `port` on 127.0.0.1 and returns the port the
/// child must bind. A fixed port that is already taken fails with
/// [`ServerError::PortInUse`]; the foreign listener is never probed,
/// connected to or killed. The caller keeps the listener alive until the
/// child has been spawned, then drops it.
fn reserve_port(port: Port) -> Result<TcpListener, ServerError> {
    let (address, fixed) = match port {
        Port::Ephemeral => ((Ipv4Addr::LOCALHOST, 0), None),
        Port::Fixed(value) => ((Ipv4Addr::LOCALHOST, value), Some(value)),
    };
    match TcpListener::bind(address) {
        Ok(reservation) => Ok(reservation),
        Err(error)
            if fixed.is_some()
                && matches!(
                    error.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) =>
        {
            Err(ServerError::PortInUse(fixed.unwrap()))
        }
        Err(error) => Err(error.into()),
    }
}

/// The short OpenAI model ID for a GGUF file name: the file stem with the
/// quantization kept. A trailing `-NNNNN-of-NNNNN` split index is stripped
/// only when the remainder is still a safe portable name, so the result is
/// always one comma-free token usable as a single llama.cpp `--alias`.
pub fn short_model_id(gguf_name: &str) -> Result<String, ServerError> {
    let invalid = || ServerError::InvalidModel(gguf_name.to_owned());
    let Some(stem) = gguf_name
        .strip_suffix(".gguf")
        .filter(|stem| !stem.is_empty() && portable_component(stem))
    else {
        return Err(invalid());
    };
    // llama.cpp split convention: <stem>-<zero-padded index>-of-<total>.
    // Strip the index only when the remainder is still a safe portable name.
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let stripped = match stem.rsplit_once("-of-") {
        Some((head, total)) if digits(total) => match head.rsplit_once('-') {
            Some((prefix, index))
                if digits(index)
                    && index.len() >= 2
                    && index.starts_with('0')
                    && portable_component(prefix) =>
            {
                prefix
            }
            _ => stem,
        },
        _ => stem,
    };
    Ok(stripped.to_owned())
}

impl RunningServer {
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Send as a bearer token to the local llama-server only. Do not log it.
    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    /// OS process ID of the spawned child. Use `is_running` for liveness.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Reports whether the managed child process is still alive.
    pub fn is_running(&mut self) -> Result<bool, ServerError> {
        Ok(self.child.try_wait()?.is_none())
    }

    pub fn stop(&mut self) -> Result<(), ServerError> {
        if self.child.try_wait()?.is_none() {
            if let Err(error) = self.child.kill()
                && self.child.try_wait()?.is_none()
            {
                return Err(error.into());
            }
            self.child.wait()?;
        }
        Ok(())
    }

    fn wait_ready(&mut self, timeout: Duration) -> Result<(), ServerError> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Err(ServerError::Exited(status));
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(ServerError::NotReady);
            }
            let deadline = Instant::now() + remaining.min(LOCAL_TIMEOUT);
            let status = |key| {
                get_local(self.port, self.pid(), Endpoint::Models, key, deadline).map(|r| r.status)
            };
            let ready = match self.api_key() {
                None => status(None) == Some(200),
                Some(key) => status(None) == Some(401) && status(Some(key)) == Some(200),
            };
            if ready {
                if let Some(status) = self.child.try_wait()? {
                    return Err(ServerError::Exited(status));
                }
                return Ok(());
            }
            thread::sleep(
                timeout
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(100)),
            );
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn local_model(root: &Path, relative: &str) -> Result<PathBuf, ServerError> {
    let invalid = || ServerError::InvalidModel(relative.to_owned());
    if !relative.to_ascii_lowercase().ends_with(".gguf")
        || !relative.split('/').all(portable_component)
    {
        return Err(invalid());
    }
    let mut path = root.to_path_buf();
    let mut components = std::iter::once("models")
        .chain(relative.split('/'))
        .peekable();
    while let Some(component) = components.next() {
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(invalid()),
            Err(err) => return Err(err.into()),
        };
        if is_link(&meta)
            || if components.peek().is_some() {
                !meta.is_dir()
            } else {
                !meta.is_file() || meta.len() == 0
            }
        {
            return Err(invalid());
        }
    }
    Ok(path)
}

/// Validates every parameter and model path before adding any arguments.
fn build_launch_command(
    root: &Path,
    backend: Backend,
    launch: &ModelLaunch<'_>,
    params: &LaunchParams,
    command: &mut Command,
) -> Result<(), ServerError> {
    // b13070 parses --ctx-size with std::stoi, unlike the catalog's u32.
    if !params.validate()
        || i32::try_from(params.ctx_size).is_err()
        || (params.spec_draft_n_max.is_some() && launch.mtp == MtpLaunch::Disabled)
        || (params.image_min_tokens.is_some() && launch.mmproj.is_none())
    {
        return Err(ServerError::InvalidOptions);
    }
    let model = local_model(root, launch.model)?;
    let mmproj = launch
        .mmproj
        .map(|path| local_model(root, path))
        .transpose()?;
    let draft = match launch.mtp {
        MtpLaunch::Disabled | MtpLaunch::Embedded => None,
        MtpLaunch::External(path) => Some(local_model(root, path)?),
    };

    // b13070 consumes a separate argv token for each option value.
    command
        // One foreground request at a time, independent of model and tier.
        .args(["--parallel", "1"])
        .args(["--ctx-size", &params.ctx_size.to_string(), "--model"])
        .arg(&model)
        .arg("--gpu-layers");
    if backend == Backend::Cpu {
        command.arg("0");
    } else if let Some(layers) = params.gpu_layers {
        command.arg(layers.to_string());
    } else {
        command.arg("auto");
        if let Some(target) = params.fit_target_mib {
            command.arg("--fit-target").arg(target.to_string());
        }
    }
    // Report a short, comma-free OpenAI model ID instead of the full GGUF
    // path. One alias token avoids the comma-separated alias syntax.
    let name = model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if let Ok(alias) = short_model_id(name) {
        command.args(["--alias", &alias]);
    }
    if let Some(mmproj) = mmproj {
        command.arg("--mmproj").arg(mmproj);
    }
    if let Some(tokens) = params.image_min_tokens {
        command.arg("--image-min-tokens").arg(tokens.to_string());
    }
    if !matches!(launch.mtp, MtpLaunch::Disabled) {
        command.args(["--spec-type", "draft-mtp"]);
        let depth = params.spec_draft_n_max.unwrap_or(2);
        command.arg("--spec-draft-n-max").arg(depth.to_string());
        if let Some(draft) = draft {
            command.arg("--spec-draft-model").arg(draft);
        }
    }
    Ok(())
}

/// Whether the `/v1/models` response reports a loaded multimodal projector.
/// In the pinned b13070 build, the `multimodal` capability is emitted exactly
/// when the mtmd context loaded (`has_mtmd`), which `/props`
/// modalities.vision does not prove: that flag reflects GGUF metadata alone.
/// Not wired into polling yet: adding it would create a new monitored claim
/// that needs its own fixture verification before release.
#[cfg(test)]
fn multimodal_ready(body: &[u8]) -> bool {
    serde_json::from_slice::<ModelsResponse>(body).is_ok_and(|response| {
        response.models.iter().flatten().any(|model| {
            model
                .capabilities
                .iter()
                .flatten()
                .any(|cap| cap == "multimodal")
        })
    })
}

#[cfg(test)]
#[derive(Deserialize)]
struct ModelsResponse {
    models: Vec<Option<ModelCapabilities>>,
}

#[cfg(test)]
#[derive(Deserialize)]
struct ModelCapabilities {
    capabilities: Vec<Option<String>>,
}

fn validate_api_key(key: Option<&str>) -> Result<(), ServerError> {
    if let Some(key) = key {
        let token = key.trim_end_matches('=');
        if token.is_empty()
            || key.len() > 256
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
        {
            return Err(ServerError::InvalidApiKey);
        }
    }
    Ok(())
}

fn api_key() -> Result<String, ServerError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| ServerError::Random)?;
    use std::fmt::Write;
    let mut key = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(key, "{byte:02x}");
    }
    Ok(key)
}

#[cfg(test)]
mod tests;

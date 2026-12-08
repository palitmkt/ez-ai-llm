use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use reqwest::{StatusCode, blocking::Client, redirect::Policy};
use thiserror::Error;

use super::{Backend, EngineError, EngineManager, InstalledEngine, install::require_windows_x64};
use crate::{
    catalog::portable_component,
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
    #[error("select an existing GGUF under the portable models folder: {0}")]
    InvalidModel(String),
    #[error("context length and startup timeout must be nonzero")]
    InvalidOptions,
    #[error("llama-server exited before the model was ready: {0}")]
    Exited(ExitStatus),
    #[error("llama-server did not become ready before the startup deadline")]
    NotReady,
}

/// Owns only the child process created by `start`. Keep this handle alive while
/// serving requests; dropping it also stops the process on normal app shutdown.
pub struct RunningServer {
    child: Child,
    base_url: String,
    api_key: String,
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
        require_windows_x64()?;
        if context_size == 0 || startup_timeout.is_zero() {
            return Err(ServerError::InvalidOptions);
        }
        let path = local_model(&self.root, model)?;
        let manager = EngineManager::new(&self.root)?;
        let engine =
            manager
                .installed(self.build, self.backend)?
                .ok_or(EngineError::InvalidBundle(
                    "the engine is no longer installed",
                ))?;
        let key = api_key()?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_millis(400))
            .build()
            .map_err(ServerError::Http)?;
        // Reserve an ephemeral port while preparing the child. If something
        // takes it before bind, the authenticated readiness check fails closed.
        let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = reservation.local_addr()?.port();
        let cache = self.root.join("cache");
        ensure_directory(&cache).map_err(EngineError::from)?;
        let cache = cache.join("llama.cpp");
        ensure_directory(&cache).map_err(EngineError::from)?;
        let mut command = Command::new(engine.executable());
        command
            .current_dir(engine.directory())
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--ctx-size",
                &context_size.to_string(),
                "--offline",
                "--no-webui",
                "--no-slots",
                "--model",
            ])
            .arg(path)
            .args([
                "--gpu-layers",
                if self.backend == Backend::Cpu {
                    "0"
                } else {
                    "auto"
                },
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
            .env("LLAMA_API_KEY", &key)
            .env("LLAMA_CACHE", &cache)
            .env("HF_HUB_CACHE", &cache)
            .env("CUDA_CACHE_PATH", &cache);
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
        };
        server.wait_ready(&client, startup_timeout)?;
        Ok(server)
    }
}

impl RunningServer {
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Send as a bearer token to the local llama-server only. Do not log it.
    pub fn api_key(&self) -> &str {
        &self.api_key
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

    fn wait_ready(&mut self, client: &Client, timeout: Duration) -> Result<(), ServerError> {
        let models = format!("{}/v1/models", self.base_url);
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Err(ServerError::Exited(status));
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(ServerError::NotReady);
            }
            let request_timeout = remaining.min(Duration::from_millis(400));
            if client
                .get(&models)
                .timeout(request_timeout)
                .send()
                .is_ok_and(|r| r.status() == StatusCode::UNAUTHORIZED)
                && client
                    .get(&models)
                    .timeout(request_timeout)
                    .bearer_auth(&self.api_key)
                    .send()
                    .is_ok_and(|r| r.status() == StatusCode::OK)
            {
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

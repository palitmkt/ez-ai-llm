use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{RunningServer, ServerError};

pub(super) const LOCAL_TIMEOUT: Duration = Duration::from_millis(400);
const MAX_HEADERS: usize = 8 * 1024;
const MAX_BODY: usize = 128 * 1024;

/// Snapshot of the managed child. No credentials, raw responses or model paths.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ServiceTelemetry {
    pub pid: u32,
    pub running: bool,
    /// `/props` responded successfully or rejected authentication.
    pub reachable: bool,
    pub auth_enabled: bool,
    /// A configured key was accepted on this poll, not a cached result.
    pub verified: bool,
    /// Number of slots actively processing a request. `None` is not idle.
    pub busy_slots: Option<u32>,
    pub total_slots: Option<u32>,
    /// Effective per-slot limit in tokens, not the launch argument.
    pub context_per_slot: Option<u32>,
    /// The actual shared KV pool capacity, if available. The pinned read paths
    /// do not report this, and summing slot limits would overstate it.
    pub context_total: Option<u32>,
    pub vision: Option<bool>,
    /// Not reported: `reasoning_format` is not a default thinking setting.
    pub reasoning: Option<String>,
    /// Server default for the native generation endpoint; clients can override it.
    pub temperature: Option<f64>,
}

#[derive(Deserialize)]
struct Props {
    total_slots: Option<u32>,
    default_generation_settings: Option<Defaults>,
    modalities: Option<Modalities>,
}

#[derive(Deserialize)]
struct Defaults {
    n_ctx: Option<u32>,
    params: Option<Sampling>,
}

#[derive(Deserialize)]
struct Sampling {
    temperature: Option<f64>,
}

#[derive(Deserialize)]
struct Modalities {
    vision: Option<bool>,
}

impl RunningServer {
    /// Read the OpenAI model ID and effective per-slot context from this child.
    /// Never export its credential or trust data from a replacement listener.
    pub fn model_details(&mut self) -> Result<Option<(String, Option<u32>)>, ServerError> {
        if !self.is_running()? {
            return Ok(None);
        }
        let deadline = Instant::now() + LOCAL_TIMEOUT;
        let get = |endpoint| {
            get_local(self.port, self.pid(), endpoint, self.api_key(), deadline)
                .filter(|response| response.status == 200)
        };
        let Some(id) = get(Endpoint::ModelDetails).and_then(|r| model_id(&r.body)) else {
            return Ok(None);
        };
        let context = get(Endpoint::Props)
            .and_then(|r| serde_json::from_slice::<Props>(&r.body).ok())
            .and_then(|p| p.default_generation_settings?.n_ctx)
            .filter(|&n| n > 0);
        Ok(self.is_running()?.then_some((id, context)))
    }

    /// Poll the owned child on a blocking worker. A single 400 ms budget
    /// covers both read-only requests. Missing data is never treated as idle.
    pub fn telemetry(&mut self) -> Result<ServiceTelemetry, ServerError> {
        let mut sample = ServiceTelemetry {
            pid: self.pid(),
            auth_enabled: self.api_key().is_some(),
            ..ServiceTelemetry::default()
        };
        if !self.is_running()? {
            return Ok(sample);
        }
        sample.running = true;
        let deadline = Instant::now() + LOCAL_TIMEOUT;
        let get = |endpoint| get_local(self.port, sample.pid, endpoint, self.api_key(), deadline);
        if let Some(response) = get(Endpoint::Props) {
            sample.reachable = matches!(response.status, 200 | 401);
            sample.verified = sample.auth_enabled && response.status == 200;
            if response.status == 200 {
                if let Ok(props) = serde_json::from_slice::<Props>(&response.body) {
                    sample.total_slots = props.total_slots.filter(|&n| n > 0);
                    sample.vision = props.modalities.and_then(|m| m.vision);
                    if let Some(defaults) = props.default_generation_settings {
                        sample.context_per_slot = defaults.n_ctx.filter(|&n| n > 0);
                        sample.temperature = defaults.params.and_then(|p| p.temperature);
                    }
                }
                if let Some(metrics) = get(Endpoint::Metrics).filter(|r| r.status == 200) {
                    sample.busy_slots = processing_slots(&metrics.body)
                        .filter(|&n| sample.total_slots.is_none_or(|total| n <= total));
                }
            }
        }
        if !self.is_running()? {
            return Ok(ServiceTelemetry {
                pid: sample.pid,
                auth_enabled: sample.auth_enabled,
                ..ServiceTelemetry::default()
            });
        }
        Ok(sample)
    }
}

pub(super) fn processing_slots(body: &[u8]) -> Option<u32> {
    // The pinned exporter emits an unlabeled integer gauge. Do not use the
    // cumulative or average busy-slot metrics as an instantaneous count.
    let mut samples = std::str::from_utf8(body).ok()?.lines().filter_map(|line| {
        let (name, value) = line.split_once(' ')?;
        (name == "llamacpp:requests_processing").then_some(value)
    });
    let count = samples.next()?.trim();
    if !count.bytes().all(|b| b.is_ascii_digit()) || samples.next().is_some() {
        return None;
    }
    count.parse().ok()
}

#[derive(Clone, Copy)]
pub(super) enum Endpoint {
    Models,
    ModelDetails,
    Props,
    Metrics,
}

fn model_id(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct ModelList {
        data: [ModelEntry; 1],
    }
    #[derive(Deserialize)]
    struct ModelEntry {
        id: String,
    }
    let ModelList {
        data: [ModelEntry { id }],
    } = serde_json::from_slice(body).ok()?;
    (!id.trim().is_empty() && id.len() <= 4096 && !id.chars().any(char::is_control)).then_some(id)
}

#[cfg(test)]
#[test]
fn selects_only_a_single_usable_openai_model_id() {
    assert_eq!(
        model_id(br#"{"data":[{"id":"fixture.gguf"}]}"#).as_deref(),
        Some("fixture.gguf")
    );
    for body in [
        &br#"{"data":[]}"#[..],
        br#"{"data":[{"id":"a"},{"id":"b"}]}"#,
        br#"{"data":[{"id":"a\nb"}]}"#,
        br#"{"data":[{"id":" "}]}"#,
        br#"{"models":[{"name":"a"}]}"#,
    ] {
        assert!(model_id(body).is_none());
    }
}

pub(super) struct Response {
    pub(super) status: u16,
    body: Vec<u8>,
}

pub(super) fn get_local(
    port: u16,
    pid: u32,
    endpoint: Endpoint,
    key: Option<&str>,
    deadline: Instant,
) -> Option<Response> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let mut socket = TcpStream::connect_timeout(&address.into(), remaining(deadline).ok()?).ok()?;
    let SocketAddr::V4(local) = socket.local_addr().ok()? else {
        return None;
    };
    // Check the server half of this established connection, not just the
    // listener port. A replacement listener cannot receive bytes on it.
    if !peer::is_owned(address, local, pid) {
        return None;
    }
    let path = match endpoint {
        Endpoint::Models | Endpoint::ModelDetails => "/v1/models",
        Endpoint::Props => "/props",
        Endpoint::Metrics => "/metrics",
    };
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n");
    if let Some(key) = key {
        request.push_str("Authorization: Bearer ");
        request.push_str(key);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    let mut data = request.as_bytes();
    while !data.is_empty() {
        socket
            .set_write_timeout(Some(remaining(deadline).ok()?))
            .ok()?;
        let sent = socket.write(data).ok()?;
        if sent == 0 {
            return None;
        }
        data = &data[sent..];
    }
    read_response(&mut socket, deadline, !matches!(endpoint, Endpoint::Models))
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(duration)
}

// Deliberately only supports the pinned server's fixed-length responses.
// No redirect, proxy, DNS, alternate framing or compression support.
fn read_response(socket: &mut TcpStream, deadline: Instant, read_body: bool) -> Option<Response> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let mut read = |bytes: &mut Vec<u8>, limit: usize| {
        let size = (limit - bytes.len()).min(buffer.len());
        if size == 0 {
            return None;
        }
        socket
            .set_read_timeout(Some(remaining(deadline).ok()?))
            .ok()?;
        let len = socket.read(&mut buffer[..size]).ok()?;
        if len == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..len]);
        Some(())
    };
    let split = loop {
        if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        read(&mut bytes, MAX_HEADERS)?;
    };
    let mut lines = std::str::from_utf8(&bytes[..split]).ok()?.split("\r\n");
    let mut status_line = lines.next()?.split_ascii_whitespace();
    if !matches!(status_line.next()?, "HTTP/1.1" | "HTTP/1.0") {
        return None;
    }
    let status = status_line.next()?.parse().ok()?;
    if status != 200 || !read_body {
        return Some(Response {
            status,
            body: Vec::new(),
        });
    }
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("transfer-encoding")
            || name.eq_ignore_ascii_case("content-encoding")
        {
            return None;
        }
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return None;
            }
            length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    let length = length.filter(|&n| n <= MAX_BODY)?;
    let start = split + 4;
    let end = start + length;
    while bytes.len() < end {
        read(&mut bytes, end)?;
    }
    Some(Response {
        status,
        body: bytes[start..end].to_vec(),
    })
}

#[cfg(windows)]
mod peer;

#[cfg(not(windows))]
mod peer {
    use super::SocketAddrV4;

    pub(super) fn is_owned(_: SocketAddrV4, _: SocketAddrV4, _: u32) -> bool {
        false // Only installed Windows x64 engines can start.
    }
}

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const NAME: &str = "ez-ai-llm";
const CONFIG_ERROR: &str = "hermes_config_failed";
const DEFAULT_ERROR: &str = "hermes_default_failed";
const ONBOARDING_ERROR: &str = "hermes_onboarding_failed";
const MAX_OUTPUT: u64 = 64 * 1024;
const CONFIG_TIMEOUT: Duration = Duration::from_secs(15);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn endpoint(base_url: &str, model: &str, context: Option<u32>) -> Value {
    let model_details = match context {
        Some(tokens) => json!({"context_length": tokens}),
        None => json!({}),
    };
    json!({
        "name": NAME,
        "api": base_url,
        "transport": "chat_completions",
        "default_model": model,
        "models": { (model): model_details },
    })
}

fn saved_entry(
    key: &str,
    exit: Option<i32>,
    out: &[u8],
    err: &[u8],
) -> Result<Option<Value>, &'static str> {
    if exit == Some(0) {
        return serde_json::from_slice::<Value>(out)
            .ok()
            .map(Some)
            .ok_or(CONFIG_ERROR);
    }
    if exit == Some(1)
        && out.is_empty()
        && std::str::from_utf8(err)
            .is_ok_and(|err| err.trim() == format!("Config key not set: {key}"))
    {
        return Ok(None);
    }
    Err(CONFIG_ERROR)
}

fn is_managed(value: &Value) -> bool {
    let Some(url) = value["api"].as_str() else {
        return false;
    };
    let Some(port) = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.strip_suffix("/v1"))
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return false;
    };
    let Some(model) = value["default_model"].as_str() else {
        return false;
    };
    // Match the entire launcher schema so a user's customized route is never replaced.
    let context = value["models"][model]["context_length"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok());
    port > 0 && !model.is_empty() && *value == endpoint(url, model, context)
}

fn read_setting(cli: &Path, key: &str) -> Result<Option<Value>, &'static str> {
    let (status, out, err) = config_command(cli, &["get", key, "--json"], true)?;
    saved_entry(key, status, &out, &err)
}

// `config get` is not a raw YAML round-trip. Refuse unfamiliar settings and
// endpoint credentials rather than copying effective values into argv or
// overwriting a customized block. Carry forward only known safe preferences.
fn default_model(
    existing: Option<&Value>,
    provider: &str,
    base_url: &str,
    model: &str,
    context: Option<u32>,
) -> Result<Value, &'static str> {
    let mut target = json!({
        "default": model,
        "provider": provider,
        "base_url": base_url,
        "api_mode": "chat_completions",
    });
    if let Some(tokens) = context {
        target["context_length"] = json!(tokens);
    }
    let blank = |value: &Value| value.is_null() || value.as_str() == Some("");
    match existing {
        None | Some(Value::Null | Value::String(_)) => {}
        Some(Value::Object(fields)) => {
            for (key, value) in fields {
                match key.as_str() {
                    "default" | "model" | "provider" | "api_mode"
                        if value.is_null() || value.is_string() => {}
                    "base_url"
                        if blank(value)
                            || value.as_str().is_some_and(|url| {
                                reqwest::Url::parse(url).is_ok_and(|url| {
                                    matches!(url.scheme(), "http" | "https")
                                        && url.username().is_empty()
                                        && url.password().is_none()
                                        && url.query().is_none()
                                        && url.fragment().is_none()
                                })
                            }) => {}
                    "context_length" if value.is_null() || value.is_u64() => {}
                    "api_key" | "api" | "key_env" | "api_key_env" if blank(value) => {}
                    "persist_switch_by_default" if value.is_boolean() => {
                        target[key] = value.clone();
                    }
                    "aliases" if value.as_object().is_some_and(|entry| entry.is_empty()) => {
                        target[key] = value.clone();
                    }
                    _ => return Err(DEFAULT_ERROR),
                }
            }
        }
        Some(_) => return Err(DEFAULT_ERROR),
    }
    Ok(target)
}

pub(super) fn connect(
    cli: &Path,
    root: &Path,
    base_url: &str,
    model: &str,
    context: Option<u32>,
) -> Result<(), &'static str> {
    let path = root.to_str().ok_or(CONFIG_ERROR)?.to_lowercase();
    let hash = format!("{:x}", Sha256::digest(path.as_bytes()));
    // A separate entry for each portable copy, without revealing its path in the provider id.
    let id = format!("ez-ai-llm-{}", &hash[..20]);
    let key = format!("providers.{id}");
    let provider = format!("custom:{id}");
    let desired = endpoint(base_url, model, context);
    if !is_managed(&desired) {
        return Err(CONFIG_ERROR);
    }
    let previous = read_setting(cli, &key)?;
    if previous.as_ref().is_some_and(|value| !is_managed(value)) {
        return Err("hermes_endpoint_conflict");
    }
    let read_default = || read_setting(cli, "model").map_err(|_| DEFAULT_ERROR);
    let previous_default = read_default()?;
    let desired_default = default_model(
        previous_default.as_ref(),
        &provider,
        base_url,
        model,
        context,
    )?;
    if previous_default.as_ref() != Some(&desired_default) {
        // Publish the provider and model together within the `model` block.
        // Sequential model.provider/default writes can select a mixed route.
        if read_default()? != previous_default {
            return Err(DEFAULT_ERROR);
        }
    }
    if previous.as_ref() != Some(&desired) {
        let value = desired.to_string();
        let (status, _, _) = config_command(cli, &["set", &key, &value], false)?;
        if status != Some(0) || read_setting(cli, &key)?.as_ref() != Some(&desired) {
            return Err(CONFIG_ERROR);
        }
    }
    if previous_default.as_ref() != Some(&desired_default) {
        if read_default()? != previous_default {
            return Err(DEFAULT_ERROR);
        }
        let value = desired_default.to_string();
        let (status, _, _) = config_command(cli, &["set", "--force", "model", &value], false)
            .map_err(|_| DEFAULT_ERROR)?;
        if status != Some(0) || read_default()?.as_ref() != Some(&desired_default) {
            return Err(DEFAULT_ERROR);
        }
    }
    Ok(())
}

pub(super) fn skip_fresh_onboarding(cli: &Path) -> Result<(), &'static str> {
    let read = |key| read_setting(cli, key).map_err(|_| ONBOARDING_ERROR);
    // Honor an explicit decision or an already-started first run, even if the
    // launcher installed the CLI earlier in the same process.
    match read("onboarding.run")? {
        Some(Value::Bool(_)) => return Ok(()),
        None | Some(Value::Null) => {}
        _ => return Err(ONBOARDING_ERROR),
    }
    if !matches!(read("onboarding.step")?, None | Some(Value::Null)) {
        return Ok(());
    }
    let (status, _, _) = config_command(cli, &["set", "onboarding.run", "false"], false)
        .map_err(|_| ONBOARDING_ERROR)?;
    if status != Some(0) || read("onboarding.run")? != Some(Value::Bool(false)) {
        return Err(ONBOARDING_ERROR);
    }
    Ok(())
}

type ConfigOutput = (Option<i32>, Vec<u8>, Vec<u8>);

fn config_command(cli: &Path, args: &[&str], capture: bool) -> Result<ConfigOutput, &'static str> {
    // Do not source a shell, run a wizard, or let a sticky profile redirect the write.
    let mut command = Command::new(cli);
    command
        .current_dir(cli.parent().ok_or(CONFIG_ERROR)?)
        .args(["--profile", "default", "config"])
        .args(args)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let scratch = env::temp_dir();
    let mut files = None;
    if capture {
        let out = tempfile::tempfile_in(&scratch).map_err(|_| CONFIG_ERROR)?;
        let err = tempfile::tempfile_in(&scratch).map_err(|_| CONFIG_ERROR)?;
        command
            .stdout(out.try_clone().map_err(|_| CONFIG_ERROR)?)
            .stderr(err.try_clone().map_err(|_| CONFIG_ERROR)?);
        files = Some((out, err));
    } else {
        command.stdout(Stdio::null()).stderr(Stdio::null());
    }
    let mut child = command.spawn().map_err(|_| CONFIG_ERROR)?;
    let start = Instant::now();
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if start.elapsed() < CONFIG_TIMEOUT => {
                thread::sleep(Duration::from_millis(30))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CONFIG_ERROR);
            }
        }
    };
    if let Some((mut out, mut err)) = files {
        Ok((exit, bounded_output(&mut out)?, bounded_output(&mut err)?))
    } else {
        Ok((exit, Vec::new(), Vec::new()))
    }
}

fn bounded_output(file: &mut std::fs::File) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0)).map_err(|_| CONFIG_ERROR)?;
    file.take(MAX_OUTPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CONFIG_ERROR)?;
    if bytes.len() as u64 > MAX_OUTPUT {
        Err(CONFIG_ERROR)
    } else {
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_cli_roundtrip_reuses_one_entry_and_preserves_conflicts() {
        let folder = tempfile::Builder::new()
            .prefix("Hermes 模型 QA ")
            .tempdir()
            .unwrap();
        let root = folder.path();
        let cli = root.join("fixture.exe");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hermes_cli.rs");
        assert!(
            Command::new("rustc")
                .arg(source)
                .args(["--edition", "2024", "-o"])
                .arg(&cli)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(root.join("fixture-marker"), "synthetic").unwrap();
        let key = format!(
            "providers.ez-ai-llm-{}",
            &format!(
                "{:x}",
                Sha256::digest(root.to_str().unwrap().to_lowercase().as_bytes())
            )[..20]
        );
        let saved = root.join(&key);
        let model = r#"D:\AI & 模型\test_%folder%.gguf"#;
        let first = "http://127.0.0.1:1234/v1";
        let second = "http://127.0.0.1:1235/v1";
        let previous = json!({"default":"cloud-old", "provider":"openrouter", "persist_switch_by_default":false, "context_length":16384});
        std::fs::write(root.join("model"), previous.to_string()).unwrap();
        std::fs::write(root.join("other.conversation"), "original-session-model").unwrap();
        std::fs::write(root.join("providers.my-cloud"), "unchanged").unwrap();
        connect(&cli, root, first, model, Some(4096)).unwrap();
        connect(&cli, root, second, model, Some(2048)).unwrap();
        let actual_default: Value =
            serde_json::from_slice(&std::fs::read(root.join("model")).unwrap()).unwrap();
        assert_eq!(
            actual_default,
            json!({
                "default": model, "provider": format!("custom:{}", key.strip_prefix("providers.").unwrap()),
                "base_url": second, "api_mode":"chat_completions", "context_length":2048,
                "persist_switch_by_default":false,
            })
        );
        assert_eq!(
            std::fs::read_to_string(root.join("other.conversation")).unwrap(),
            "original-session-model"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("providers.my-cloud")).unwrap(),
            "unchanged"
        );
        let current: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
        assert_eq!(current, endpoint(second, model, Some(2048)));
        let routes = std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("providers.ez-ai-llm-"))
            })
            .collect::<Vec<_>>();
        assert_eq!(routes.as_slice(), std::slice::from_ref(&saved));
        let unrelated = br#"{"api":"http://127.0.0.1:5555/v1","name":"custom"}"#;
        std::fs::write(&saved, unrelated).unwrap();
        assert_eq!(
            connect(&cli, root, second, model, None),
            Err("hermes_endpoint_conflict")
        );
        assert_eq!(std::fs::read(&saved).unwrap(), unrelated);
        std::fs::write(&saved, current.to_string()).unwrap();
        let guarded =
            json!({"default":"existing", "provider":"custom:old", "api_key":"synthetic-only"});
        std::fs::write(root.join("model"), guarded.to_string()).unwrap();
        assert_eq!(
            connect(&cli, root, second, model, None),
            Err("hermes_default_failed")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("model")).unwrap(),
            guarded.to_string()
        );
        std::fs::write(root.join("onboarding.run"), "true").unwrap();
        skip_fresh_onboarding(&cli).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("onboarding.run")).unwrap(),
            "true"
        );
        std::fs::write(root.join("onboarding.run"), "null").unwrap();
        skip_fresh_onboarding(&cli).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("onboarding.run")).unwrap(),
            "false"
        );
    }

    #[test]
    fn builds_one_local_chat_completions_route_without_credentials() {
        let model = r#"D:\Test Folder\模型.gguf"#;
        let value = endpoint("http://127.0.0.1:1234/v1", model, Some(4096));
        assert_eq!(value["api"], "http://127.0.0.1:1234/v1");
        assert_eq!(value["transport"], "chat_completions");
        assert_eq!(value["default_model"], model);
        assert_eq!(value["models"][model]["context_length"], 4096);
        assert!(value.get("api_key").is_none());
    }

    #[test]
    fn updates_only_a_route_with_the_launchers_exact_shape() {
        let owned = endpoint("http://127.0.0.1:4023/v1", "actual-id", None);
        assert!(is_managed(&owned));
        for (key, value) in [
            ("api", json!("https://some-provider.invalid/v1")),
            ("api", json!("http://127.0.0.1:1/elsewhere")),
            ("headers", json!({})),
            ("name", json!("User's own provider")),
            ("models", json!({"unrelated": {}})),
        ] {
            let mut modified = owned.clone();
            modified[key] = value;
            assert!(!is_managed(&modified), "accepted mismatched field {key}");
        }
    }

    #[test]
    fn missing_is_not_confused_with_a_failed_or_incompatible_config_read() {
        let key = "providers.ez-ai-llm-a1";
        let absent = format!("Config key not set: {key}\r\n");
        assert_eq!(saved_entry(key, Some(1), b"", absent.as_bytes()), Ok(None));
        assert_eq!(
            saved_entry(key, Some(0), b"{\"api\":\"existing\"}\r\n", b""),
            Ok(Some(json!({"api": "existing"})))
        );
        assert_eq!(
            saved_entry(key, Some(0), b"null", b""),
            Ok(Some(Value::Null))
        );
        for (exit, out, err) in [
            (Some(1), b"".as_slice(), b"config get: error".as_slice()),
            (Some(0), b"not json".as_slice(), b"".as_slice()),
            (Some(2), b"".as_slice(), absent.as_bytes()),
        ] {
            assert_eq!(saved_entry(key, exit, out, err), Err(CONFIG_ERROR));
        }
    }
}

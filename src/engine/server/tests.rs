use super::*;

const BASE_PARAMS: LaunchParams = LaunchParams {
    ctx_size: 128,
    gpu_layers: None,
    fit_target_mib: None,
    spec_draft_n_max: None,
    image_min_tokens: None,
};

#[test]
fn only_existing_regular_gguf_files_under_models_are_accepted() {
    let root = tempfile::tempdir().unwrap();
    let models = root.path().join("models");
    fs::create_dir_all(models.join("stories")).unwrap();
    fs::write(models.join("stories/model.gguf"), b"test").unwrap();
    assert_eq!(
        local_model(root.path(), "stories/model.gguf").unwrap(),
        models.join("stories/model.gguf")
    );
    for bad in [
        "../model.gguf",
        "stories/not-present.gguf",
        "stories\\model.gguf",
        "stories/file.exe",
        "stories//model.gguf",
    ] {
        assert!(local_model(root.path(), bad).is_err(), "{bad}");
    }
}

// Windows may hand back 8.3 short names under the temp dir, and
// `canonicalize` fails on paths already in `\\?\` verbatim form. Compare on
// the long form: verbatim paths are already long, everything else resolves.
fn same_file(left: &Path, right: &Path) -> bool {
    let long = |path: &Path| -> Option<PathBuf> {
        let text = path.to_string_lossy();
        if text.starts_with(r"\\?\") {
            return Some(path.to_path_buf());
        }
        path.canonicalize().ok()
    };
    match (long(left), long(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}

#[test]
fn launch_variants_add_only_their_own_flags_to_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("models/mm")).unwrap();
    fs::write(root.join("models/model.gguf"), b"test").unwrap();
    fs::write(root.join("models/mm/projector.gguf"), b"test").unwrap();
    fs::write(root.join("models/draft.gguf"), b"test").unwrap();
    let projector = root.join("models/mm/projector.gguf");
    let draft = root.join("models/draft.gguf");

    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: None,
        mtp: MtpLaunch::Disabled,
    };
    let mut plain = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut plain).unwrap();
    let plain = plain
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(
        !plain
            .iter()
            .any(|arg| arg.contains("mmproj") || arg.contains("spec-")),
        "disabled launch leaked flags: {plain:?}"
    );

    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: Some("mm/projector.gguf"),
        mtp: MtpLaunch::Embedded,
    };
    let mut embedded = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut embedded).unwrap();
    let embedded = embedded
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(
        embedded
            .windows(2)
            .any(|pair| pair[0] == "--mmproj" && same_file(Path::new(&pair[1]), &projector)),
        "{embedded:?}"
    );
    assert!(
        embedded
            .windows(2)
            .any(|pair| pair == ["--spec-type", "draft-mtp"])
            && embedded
                .windows(2)
                .any(|pair| pair == ["--spec-draft-n-max", "2"]),
        "{embedded:?}"
    );
    assert!(
        !embedded
            .iter()
            .any(|arg| arg == "--spec-draft-model" || arg.contains("--spec-draft-model=")),
        "{embedded:?}"
    );

    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: Some("mm/projector.gguf"),
        mtp: MtpLaunch::External("draft.gguf"),
    };
    let mut external = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut external).unwrap();
    let external = external
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(
        external
            .windows(2)
            .any(|pair| pair == ["--spec-type", "draft-mtp"])
            && external
                .windows(2)
                .any(|pair| pair == ["--spec-draft-n-max", "2"]),
        "{external:?}"
    );
    assert!(
        external
            .windows(2)
            .any(|pair| pair[0] == "--spec-draft-model" && same_file(Path::new(&pair[1]), &draft)),
        "{external:?}"
    );
}

#[test]
fn preset_launch_overrides_context_offload_fit_and_draft_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("models")).unwrap();
    fs::write(root.join("models/model.gguf"), b"test").unwrap();
    fs::write(root.join("models/projector.gguf"), b"test").unwrap();

    let params = LaunchParams {
        ctx_size: 65536,
        gpu_layers: Some(48),
        spec_draft_n_max: Some(3),
        ..BASE_PARAMS
    };

    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: None,
        mtp: MtpLaunch::Embedded,
    };
    let mut gpu = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &params, &mut gpu).unwrap();
    let args = args_of(&gpu);
    assert_eq!(value_after(&args, "--ctx-size"), Some("65536"));
    assert_eq!(value_after(&args, "--gpu-layers"), Some("48"));
    assert!(
        args.windows(4)
            .any(|args| args == ["--spec-type", "draft-mtp", "--spec-draft-n-max", "3"])
    );
    assert_eq!(
        args.iter()
            .filter(|arg| *arg == "--spec-draft-n-max")
            .count(),
        1
    );
    assert!(!args.iter().any(|arg| arg.contains("fit-target")));

    // The CPU build ignores GPU tuning but keeps CPU-only QA usable.
    let mut cpu = Command::new("engine.exe");
    build_launch_command(root, Backend::Cpu, &launch, &params, &mut cpu).unwrap();
    let args = args_of(&cpu);
    assert_eq!(value_after(&args, "--ctx-size"), Some("65536"));
    assert_eq!(value_after(&args, "--gpu-layers"), Some("0"));
    assert!(
        !args.iter().any(|arg| arg.contains("fit-target")),
        "{args:?}"
    );

    // Auto offload with an explicit fit margin; no manual layer count.
    let auto = LaunchParams {
        ctx_size: 32768,
        fit_target_mib: Some(1024),
        image_min_tokens: Some(64),
        ..BASE_PARAMS
    };
    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: Some("projector.gguf"),
        mtp: MtpLaunch::Disabled,
    };
    let mut vulkan = Command::new("engine.exe");
    build_launch_command(root, Backend::Vulkan, &launch, &auto, &mut vulkan).unwrap();
    let args = args_of(&vulkan);
    assert_eq!(value_after(&args, "--gpu-layers"), Some("auto"));
    assert_eq!(value_after(&args, "--fit-target"), Some("1024"));
    assert_eq!(value_after(&args, "--image-min-tokens"), Some("64"));
    assert!(!args.iter().any(|arg| arg.contains("spec-")), "{args:?}");

    let mut cpu = Command::new("engine.exe");
    build_launch_command(root, Backend::Cpu, &launch, &auto, &mut cpu).unwrap();
    let args = args_of(&cpu);
    assert_eq!(value_after(&args, "--gpu-layers"), Some("0"));
    assert_eq!(value_after(&args, "--fit-target"), None);
    assert_eq!(value_after(&args, "--image-min-tokens"), Some("64"));
}

#[test]
fn parameter_launch_rejects_invalid_combinations_before_spawning() {
    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: None,
        mtp: MtpLaunch::Disabled,
    };
    let rejected = [
        LaunchParams {
            spec_draft_n_max: Some(2),
            ..BASE_PARAMS
        },
        LaunchParams {
            gpu_layers: Some(8),
            fit_target_mib: Some(1024),
            ..BASE_PARAMS
        },
        LaunchParams {
            image_min_tokens: Some(64),
            ..BASE_PARAMS
        },
        LaunchParams {
            ctx_size: 0,
            ..BASE_PARAMS
        },
        LaunchParams {
            ctx_size: u32::MAX,
            ..BASE_PARAMS
        },
    ];
    let root = tempfile::tempdir().unwrap();
    for params in rejected {
        let mut command = Command::new("engine.exe");
        let error =
            build_launch_command(root.path(), Backend::Cuda, &launch, &params, &mut command)
                .expect_err("expected rejection");
        assert!(matches!(error, ServerError::InvalidOptions), "{error:?}");
        assert!(command.get_args().next().is_none(), "command was mutated");
    }
}

/// Collects `--flag value` pairs from a built command for assertions.
fn args_of(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|at| args.get(at + 1))
        .map(String::as_str)
}

#[test]
fn launch_rejects_missing_or_unsafe_projector_and_draft_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("models")).unwrap();
    fs::write(root.join("models/model.gguf"), b"test").unwrap();

    let base = |mmproj, mtp| ModelLaunch {
        model: "model.gguf",
        mmproj,
        mtp,
    };
    for launch in [
        base(Some("missing.gguf"), MtpLaunch::Disabled),
        base(Some("../evil.gguf"), MtpLaunch::Disabled),
        base(Some("model.txt"), MtpLaunch::Disabled),
        base(None, MtpLaunch::External("missing-draft.gguf")),
        base(Some("model.gguf"), MtpLaunch::External("../evil.gguf")),
        base(Some("missing.gguf"), MtpLaunch::Embedded),
    ] {
        let mut command = Command::new("engine.exe");
        let error = build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut command)
            .expect_err("expected rejection");
        assert!(
            matches!(error, ServerError::InvalidModel(_)),
            "unexpected error: {error:?}"
        );
        assert!(command.get_args().next().is_none(), "command was mutated");
    }
}

#[test]
fn only_the_models_route_reports_that_a_multimodal_projector_loaded() {
    use super::multimodal_ready;

    // /props modalities.vision comes from GGUF metadata and model arch even
    // without a projector, so it must never count as multimodal readiness.
    assert!(!multimodal_ready(
        b"{\"modalities\":{\"vision\":true,\"video\":false,\"audio\":false}}"
    ));
    assert!(multimodal_ready(
        br#"{"models":[{"capabilities":["completion","multimodal"]}]}"#
    ));
    assert!(!multimodal_ready(
        br#"{"models":[{"capabilities":["completion"]}]}"#
    ));
    assert!(!multimodal_ready(b"not json"));
}

#[test]
fn generated_keys_are_nonempty_distinct_and_header_safe() {
    let first = api_key().unwrap();
    let second = api_key().unwrap();
    assert_ne!(first, second);
    assert_eq!(first.len(), 64);
    assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

#[test]
fn a_custom_key_is_one_header_safe_token_or_explicitly_absent() {
    assert!(validate_api_key(None).is_ok());
    assert!(validate_api_key(Some("value_1-2")).is_ok());
    for invalid in ["", " ", "x y", "one,two", "\"x\"", "x\r\ny", "金鑰"] {
        assert!(matches!(
            validate_api_key(Some(invalid)),
            Err(ServerError::InvalidApiKey)
        ));
    }
    assert!(validate_api_key(Some(&"a".repeat(257))).is_err());
}

#[test]
fn aggregate_slots_accept_only_a_single_unlabeled_integer_gauge() {
    use super::telemetry::processing_slots;

    assert_eq!(processing_slots(b"# TYPE llamacpp:requests_processing gauge\nllamacpp:requests_processing 2\nllamacpp:requests_deferred 3\n"), Some(2));
    assert_eq!(
        processing_slots(b"llamacpp:requests_processing 0\n"),
        Some(0)
    );
    for unusable in [
        "llamacpp:n_busy_slots_per_decode 1",
        "llamacpp:requests_processing{slot=\"0\"} 1",
        "llamacpp:requests_processing 1\nllamacpp:requests_processing 2",
        "llamacpp:requests_processing 2.5",
        "llamacpp:requests_processing -1",
        "llamacpp:requests_processing +1",
        "llamacpp:requests_processing 4294967296",
    ] {
        assert_eq!(processing_slots(unusable.as_bytes()), None, "{unusable}");
    }
}

#[test]
fn short_model_id_is_the_file_stem_with_quantization_and_no_commas() {
    assert_eq!(
        short_model_id("stories260K-f32.gguf").unwrap(),
        "stories260K-f32"
    );
    assert_eq!(
        short_model_id("qwen3-30b-a3b.Q4_K_M.gguf").unwrap(),
        "qwen3-30b-a3b.Q4_K_M"
    );
    for invalid in [
        "model.txt",
        "",
        ".hidden.gguf",
        "a,b.gguf",
        "COM1.gguf",
        "dir/.gguf",
    ] {
        assert!(short_model_id(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn short_model_id_strips_split_parts_only_when_the_remainder_is_safe() {
    assert_eq!(
        short_model_id("model-00001-of-00003.gguf").unwrap(),
        "model"
    );
    assert_eq!(
        short_model_id("model-00002-of-00003.gguf").unwrap(),
        "model"
    );
    assert_eq!(short_model_id("m-00001-of-00009.gguf").unwrap(), "m");
    // Split index but the stripped remainder is a reserved Windows name:
    // keep the full stem, which is still safe as an alias token.
    assert_eq!(
        short_model_id("NUL-00001-of-00003.gguf").unwrap(),
        "NUL-00001-of-00003"
    );
    // Comma aliases in llama.cpp are split on commas; a stem carrying one
    // must never reach --alias as a single token.
    assert!(short_model_id("a,b.gguf").is_err());
    assert_eq!(
        short_model_id("mod-el-00001-of-00002.gguf").unwrap(),
        "mod-el"
    );
}

#[test]
fn launch_command_aliases_the_model_with_one_comma_free_short_id() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("models")).unwrap();
    fs::write(root.join("models/model-Q4_K_M.gguf"), b"test").unwrap();
    fs::write(root.join("models/split-00001-of-00002.gguf"), b"test").unwrap();

    let launch = ModelLaunch {
        model: "model-Q4_K_M.gguf",
        mmproj: None,
        mtp: MtpLaunch::Disabled,
    };
    let mut command = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut command).unwrap();
    let args = args_of(&command);
    assert_eq!(value_after(&args, "--alias"), Some("model-Q4_K_M"));
    assert_eq!(args.iter().filter(|arg| *arg == "--alias").count(), 1);
    assert!(!value_after(&args, "--alias").unwrap().contains(','));

    let launch = ModelLaunch {
        model: "split-00001-of-00002.gguf",
        mmproj: None,
        mtp: MtpLaunch::Disabled,
    };
    let mut command = Command::new("engine.exe");
    build_launch_command(root, Backend::Cuda, &launch, &BASE_PARAMS, &mut command).unwrap();
    assert_eq!(value_after(&args_of(&command), "--alias"), Some("split"));
}

#[test]
fn all_model_launches_request_one_inference_slot() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("models")).unwrap();
    fs::write(dir.path().join("models/model.gguf"), b"fixture").unwrap();
    let launch = ModelLaunch {
        model: "model.gguf",
        mmproj: None,
        mtp: MtpLaunch::Disabled,
    };
    for backend in [Backend::Cuda, Backend::Vulkan, Backend::Cpu] {
        let mut command = Command::new("engine.exe");
        build_launch_command(dir.path(), backend, &launch, &BASE_PARAMS, &mut command).unwrap();
        let args = args_of(&command);
        assert_eq!(value_after(&args, "--parallel"), Some("1"));
        assert_eq!(args.iter().filter(|arg| *arg == "--parallel").count(), 1);
    }
}

#[test]
fn the_desktop_selects_the_approved_fixed_port() {
    assert_eq!(Port::DESKTOP, Port::Fixed(16888));
}

#[test]
fn a_fixed_port_that_is_taken_fails_clearly_without_touching_it() {
    // An ephemeral port stands in for a foreign listener; the real fixed
    // port is never bound by tests.
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = busy.local_addr().unwrap().port();
    assert!(matches!(
        reserve_port(Port::Fixed(port)),
        Err(ServerError::PortInUse(taken)) if taken == port
    ));
    // The other listener is untouched and still usable.
    assert!(busy.local_addr().is_ok());
    // An ephemeral reservation still succeeds while the fixed port is busy.
    assert!(matches!(
        reserve_port(Port::Ephemeral),
        Ok(reserved) if reserved.local_addr().unwrap().port() != 0
    ));
}

#[cfg(windows)]
#[test]
fn telemetry_does_not_write_to_a_connection_owned_by_another_pid() {
    use std::io::Read;

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || {
        let (mut incoming, _) = listener.accept().unwrap();
        incoming
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        // A successful TCP handshake alone must not cause any HTTP bytes,
        // including the Authorization header, to be sent to the listener.
        assert_eq!(incoming.read(&mut [0; 1]).unwrap(), 0);
    });
    assert!(
        get_local(
            port,
            0,
            Endpoint::Props,
            Some("only-a-test-token"),
            Instant::now() + LOCAL_TIMEOUT
        )
        .is_none()
    );
    worker.join().unwrap();
}

#[cfg(windows)]
#[test]
fn telemetry_transport_rejects_oversized_responses_without_waiting_for_a_body() {
    use std::io::{BufRead, BufReader, Read, Write};

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut request = BufReader::new(&socket);
        let mut line = String::new();
        request.read_line(&mut line).unwrap();
        assert_eq!(line, "GET /props HTTP/1.1\r\n");
        while line != "\r\n" {
            line.clear();
            assert_ne!(request.read_line(&mut line).unwrap(), 0);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\n\r\n")
            .unwrap();
        assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
    });
    assert!(
        get_local(
            port,
            std::process::id(),
            Endpoint::Props,
            None,
            Instant::now() + Duration::from_secs(2)
        )
        .is_none()
    );
    worker.join().unwrap();
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
#[ignore = "set EZ_LLAMA_TELEMETRY_FIXTURE to an isolated copy of the b13070 CPU fixture"]
fn offline_b13070_live_telemetry() {
    use crate::engine::Build;
    use reqwest::{StatusCode, blocking::Client, redirect::Policy};

    let root = PathBuf::from(env::var_os("EZ_LLAMA_TELEMETRY_FIXTURE").unwrap());
    let engine = EngineManager::new(&root)
        .unwrap()
        .installed(Build::B13070, Backend::Cpu)
        .unwrap()
        .unwrap();
    let model = "stories260K-f32.gguf";
    let wait = Duration::from_secs(15);
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let servers = [
        engine.start(model, 129, wait).unwrap(),
        engine.start_with_key(model, 129, wait, None).unwrap(),
    ];
    for (index, mut server) in servers.into_iter().enumerate() {
        let auth = index == 0;
        let status = |path: &str, key: Option<&str>| {
            let request = client.get(format!("{}{path}", server.base_url()));
            match key {
                Some(key) => request.bearer_auth(key),
                None => request,
            }
            .send()
            .unwrap()
            .status()
        };
        let key = server.api_key();
        for path in ["/metrics", "/props", "/v1/models"] {
            let unauthenticated = if auth {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::OK
            };
            assert_eq!(status(path, None), unauthenticated);
            assert_eq!(
                status(path, Some("incorrect-fixture-token")),
                unauthenticated
            );
            assert_eq!(status(path, key), StatusCode::OK);
        }
        assert_eq!(status("/slots", key), StatusCode::NOT_IMPLEMENTED);
        let request = client
            .get(format!("{}/metrics", server.base_url()))
            .header("Origin", "https://not-local.invalid");
        let request = match key {
            Some(key) => request.bearer_auth(key),
            None => request,
        };
        assert!(
            !request
                .send()
                .unwrap()
                .headers()
                .contains_key("access-control-allow-origin")
        );

        let sample = server.telemetry().unwrap();
        assert!(sample.running);
        assert_eq!(sample.pid, server.pid());
        assert!(sample.reachable);
        assert_eq!(sample.auth_enabled, auth);
        assert_eq!(sample.verified, auth);
        assert_eq!(sample.busy_slots, Some(0));
        assert_eq!(sample.total_slots, Some(4));
        assert_eq!(sample.context_per_slot, Some(256));
        assert_eq!(sample.context_total, None, "four slots share the KV pool");
        assert_eq!(sample.vision, Some(false));
        assert!((sample.temperature.unwrap() - 0.8).abs() < 0.00001);

        if auth {
            server.api_key = Some("incorrect-fixture-token".into());
            let sample = server.telemetry().unwrap();
            assert!(sample.reachable);
            assert!(!sample.verified);
            assert_eq!(sample.busy_slots, None);
            assert_eq!(sample.context_per_slot, None);
        }
        server.stop().unwrap();
        let sample = server.telemetry().unwrap();
        assert!(!sample.running);
        assert!(!sample.reachable);
        assert!(!sample.verified);
        assert_eq!(sample.busy_slots, None);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
#[ignore = "set EZ_LLAMA_TELEMETRY_FIXTURE to an isolated copy of the b13070 CPU fixture"]
fn offline_b13070_live_busy_slot() {
    use crate::engine::Build;
    use reqwest::{blocking::Client, redirect::Policy};

    let root = PathBuf::from(env::var_os("EZ_LLAMA_TELEMETRY_FIXTURE").unwrap());
    let engine = EngineManager::new(&root)
        .unwrap()
        .installed(Build::B13070, Backend::Cpu)
        .unwrap()
        .unwrap();
    let mut server = engine
        .start("stories260K-f32.gguf", 2048, Duration::from_secs(15))
        .unwrap();
    assert_eq!(server.telemetry().unwrap().busy_slots, Some(0));
    // Test-only traffic from an independent API client; the monitor never
    // starts inference. Use a synthetic prompt and discard the response.
    let request = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
        .post(format!("{}/completion", server.base_url()))
        .bearer_auth(server.api_key().unwrap())
        .header("Content-Type", "application/json")
        .body(r#"{"prompt":"Once upon a time","n_predict":4096,"ignore_eos":true}"#);
    let worker = thread::spawn(move || request.send().unwrap().error_for_status().unwrap());
    let deadline = Instant::now() + Duration::from_secs(3);
    let observed = loop {
        if server.telemetry().unwrap().busy_slots == Some(1) {
            break true;
        }
        if worker.is_finished() || Instant::now() >= deadline {
            break false;
        }
        thread::sleep(Duration::from_millis(5));
    };
    worker.join().unwrap();
    assert!(
        observed,
        "the aggregate gauge did not report the test request"
    );
    assert_eq!(server.telemetry().unwrap().busy_slots, Some(0));
}

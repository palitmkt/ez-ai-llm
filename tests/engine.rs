use ez_ai_llm_core::engine::{Backend, Build, GpuSupport};

#[cfg(all(windows, target_arch = "x86_64"))]
mod live {
    use super::*;
    use ez_ai_llm_core::{catalog::Catalog, download::ModelDownloader, engine::EngineManager};
    use reqwest::blocking::Client;
    use serde_json::{Value, json};
    use std::{path::PathBuf, process::Command, time::Duration};

    #[test]
    #[ignore = "requires internet; downloads a 26 MB official engine and a 1.2 MB GGUF"]
    fn official_cpu_engine_download_start_infer_and_stop() {
        smoke(Backend::Cpu, None);
    }

    #[test]
    #[ignore = "requires Windows GPU drivers and EZ_LLAMA_SMOKE_ARCHIVES with the pinned ZIPs"]
    fn official_gpu_engines_import_start_infer_and_stop() {
        let directory = PathBuf::from(
            std::env::var_os("EZ_LLAMA_SMOKE_ARCHIVES")
                .expect("set EZ_LLAMA_SMOKE_ARCHIVES to the directory with the official ZIPs"),
        );
        for backend in [Backend::Vulkan, Backend::Cuda] {
            smoke(backend, Some(&directory));
        }
    }

    fn smoke(backend: Backend, import: Option<&std::path::Path>) {
        let root = tempfile::tempdir().unwrap();
        let manager = EngineManager::new(root.path()).unwrap();
        let build = Build::SUPPORTED[0];
        let engine = if let Some(directory) = import {
            manager.import(build, backend, directory).unwrap()
        } else {
            manager.install(build, backend, |_, _| {}).unwrap()
        };
        assert_eq!(engine.backend(), backend);
        if backend != Backend::Cpu {
            let result = Command::new(engine.directory().join("llama-server.exe"))
                .current_dir(engine.directory())
                .arg("--list-devices")
                .output()
                .unwrap();
            let lines = format!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            let prefix = if backend == Backend::Vulkan {
                "Vulkan"
            } else {
                "CUDA"
            };
            assert!(
                result.status.success()
                    && lines
                        .lines()
                        .any(|line| line.trim_start().starts_with(&format!("{prefix}0:"))),
                "{lines}"
            );
            println!("{backend:?}: {lines}");
        }
        let repo = "ggml-org/test-model-stories260K";
        let revision = "479896ec924af6d40fd419ab8f4d1eb2101de00d";
        let file = "stories260K-f32.gguf";
        let size = 1_185_376;
        let catalog = Catalog::parse(&json!({"schema_version": 1, "models": [{
            "id": "stories-260k", "display_name": "Stories 260K", "repo": repo, "repo_revision": revision,
            "capabilities": {"chat": true},
            "variants": [{"id": "F32", "name": "F32", "quantization": "F32", "total_size_bytes": size,
                "files": [{"path": file, "url": format!("https://huggingface.co/{repo}/resolve/{revision}/{file}"),
                    "size_bytes": size, "sha256": "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d", "role": "model"}]}]
        }]}).to_string()).unwrap();
        ModelDownloader::new()
            .unwrap()
            .download_file(root.path(), &catalog, "stories-260k", "F32", file, |_| {})
            .unwrap();
        let model = format!("stories-260k/{file}");
        let mut server = engine.start(&model, 128, Duration::from_secs(45)).unwrap();
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        let health = format!("{}/health", server.base_url());
        let page = client
            .get(server.base_url())
            .header(reqwest::header::ACCEPT_ENCODING, "gzip")
            .send()
            .unwrap();
        assert_eq!(page.status(), reqwest::StatusCode::OK);
        assert!(
            page.headers()[reqwest::header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert!(page.bytes().unwrap().len() > 100);
        let models = format!("{}/v1/models", server.base_url());
        assert_eq!(
            client.get(&models).send().unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(&models)
                .bearer_auth(server.api_key().unwrap())
                .send()
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        let completion = format!("{}/completion", server.base_url());
        let result: Value = serde_json::from_reader(
            client
                .post(completion)
                .bearer_auth(server.api_key().unwrap())
                .header("Content-Type", "application/json")
                .body(
                    json!({"prompt": "Once upon a time", "n_predict": 8, "temperature": 0.0})
                        .to_string(),
                )
                .send()
                .unwrap()
                .error_for_status()
                .unwrap(),
        )
        .unwrap();
        assert!(
            result["tokens_predicted"].as_u64().unwrap_or(0) > 0,
            "{result}"
        );
        server.stop().unwrap();
        server.stop().unwrap();
        assert!(client.get(health).send().is_err());
        let corrupt = root.path().join("models/stories-260k/corrupt.gguf");
        std::fs::write(corrupt, b"not a gguf").unwrap();
        assert!(
            engine
                .start("stories-260k/corrupt.gguf", 128, Duration::from_secs(10))
                .is_err()
        );
    }
}

#[test]
fn ranks_compatible_backends_and_keeps_cpu_as_fallback() {
    assert_eq!(GpuSupport::default().backends(), [Backend::Cpu]);
    assert_eq!(
        GpuSupport {
            cuda: false,
            vulkan: true
        }
        .backends(),
        [Backend::Vulkan, Backend::Cpu]
    );
    assert_eq!(
        GpuSupport {
            cuda: true,
            vulkan: true
        }
        .backends(),
        [Backend::Cuda, Backend::Vulkan, Backend::Cpu]
    );
}

#[test]
fn ships_two_pinned_builds_with_cuda_runtime_as_a_separate_archive() {
    assert_eq!(Build::SUPPORTED.map(Build::tag), ["b13070", "b13069"]);
    for build in Build::SUPPORTED {
        for (backend, count) in [(Backend::Cpu, 1), (Backend::Vulkan, 1), (Backend::Cuda, 2)] {
            let packages = build.archives(backend);
            assert_eq!(packages.len(), count);
            for asset in packages {
                assert!(asset.url().starts_with(&format!(
                    "https://github.com/ggml-org/llama.cpp/releases/download/{}/",
                    build.tag()
                )));
                assert!(asset.size_bytes() > 0);
                assert_eq!(asset.sha256().len(), 64);
            }
        }
        assert!(
            build.archives(Backend::Cuda)[1]
                .filename()
                .starts_with("cudart-")
        );
    }
}

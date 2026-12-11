# Windows x64 引擎管理

目前核心支援 llama.cpp 官方夜間版 [b13070](https://github.com/ggml-org/llama.cpp/releases/tag/b13070) 與 [b13069](https://github.com/ggml-org/llama.cpp/releases/tag/b13069)。兩版可並存；目前不會自動查新版本或刪除已安裝版本。穩定版標籤 `v1.1.1` 是指標，Windows ZIP 在實際的 `b…` 版本下。更換版本時，從 GitHub Release API 核對當版各資產的檔名、大小和 `digest`，並執行下方的實測。

- `Hardware::detect()?.gpu_support().backends()` 依本機驅動和裝置回傳 CUDA 13.5、Vulkan、CPU 的候選順序。Vulkan 不要求獨立顯示記憶體。候選順序不保證特定模型能載入；實際 GPU 裝置切換尚未接入。見[硬體偵測](HARDWARE.md)。
- `EngineManager` 把下載檔和可續傳的暫存檔放在 `engines/downloads/<版本>/`。`import()` 可離線使用指定目錄裡的原始官方 ZIP。CUDA 要同時有引擎 ZIP 和同版 CUDA runtime ZIP。兩種安裝方式都驗證檔案大小和 SHA-256；完成解壓後才將暫存目錄轉為 `engines/<版本>/<後端>/`，不覆寫已安裝的舊版。請使用個人專用的攜帶資料夾，不要讓其他人寫入該目錄。
- `InstalledEngine::start()` 啟動已放在 `models/` 的單一文字 GGUF（分卷傳入第一片），不在線上找模型，並產生當次 API 金鑰。桌面介面改用 `start_with_key()`：指定金鑰，或停用驗證。兩者都只綁定 `127.0.0.1`。`RunningServer::stop()` 或正常釋放控制物件會停止該行程。引擎快取位於 `cache/llama.cpp/`。這一步不含系統開機自啟、圖片、MTP 或 Qwen4 相容性認證。

## 實機驗證

模型啟動時一律傳入 `--parallel 1`，不依 GGUF 或 VRAM 級距調整。這代表本機伺服器一次處理一個推理請求，不是只能建一個對話。可從目前運行的伺服器 `GET /props` 查驗 `total_slots`。

更新引擎版本時，請確認 `--ui` 能啟用該版內建的 Llama Chat（以瀏覽器或帶 `Accept-Encoding: gzip` 的客戶端開啟 `/`，應收到 HTML），且 `/v1/models` 無金鑰時回傳 `401`，帶正確金鑰且模型可用時回傳 `200`。啟動器以 API 的這兩個回應確認服務已就緒。

```sh
cargo test --locked --test engine official_cpu_engine_download_start_infer_and_stop -- --ignored
```

CPU 測試會從 GitHub 下載約 26 MB 的官方引擎，並從 Hugging Face 下載約 1.2 MB 的固定版本 GGUF，再向本機 API 送出提示詞、驗證生成結果及行程是否停止。GPU 測試需要相容的 Vulkan 和 CUDA 13.5 驅動：先準備 b13070 的 Vulkan、CUDA 13.5、CUDA runtime 三個官方 ZIP，將 `EZ_LLAMA_SMOKE_ARCHIVES` 設為它們所在的目錄，然後執行：

```sh
cargo test --locked --test engine official_gpu_engines_import_start_infer_and_stop -- --ignored --nocapture
```

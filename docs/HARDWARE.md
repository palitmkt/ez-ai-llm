# Windows x64 硬體偵測與記憶體估算

`Hardware::detect()` 不下載或啟動推理引擎。它讀取目前可用的實體 RAM、CPU 指令集、顯卡與驅動提供的本地記憶體預算。Windows 的 D3D12 `UMA` 欄位用來區分獨立與共用記憶體；DXGI 預算是當下分配給**偵測行程**的額度，不是 `llama-server` 的保證容量，也不是已保留的記憶體。[Microsoft：UMA](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_architecture1) · [Microsoft：DXGI 預算](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo)

CUDA 13.5 候選需要驅動回報足夠的 CUDA 版本，且 GPU 算力版本至少 7.5；Vulkan 候選需要 Vulkan 1.2、可用的運算佇列及可識別的實體顯卡。CUDA 和 Vulkan 用 Windows 的裝置識別碼對應顯卡，不用名稱猜配，也不把 CPU 軟體渲染器當顯卡。這些只是前置篩選，仍需實際啟動確認。偵測不到選用後端仍保留 CPU。檢查時會初始化本機 CUDA 驅動，但不會載入模型。[NVIDIA Driver API](https://docs.nvidia.com/cuda/cuda-driver-api/cuda_driver_api/group__CUDA__DEVICE.html) · [llama.cpp CUDA 建置條件](https://github.com/ggml-org/llama.cpp/blob/b13070/ggml/src/ggml-cuda/CMakeLists.txt) · [llama.cpp Vulkan 版本檢查](https://github.com/ggml-org/llama.cpp/blob/b13070/ggml/src/ggml-vulkan/ggml-vulkan.cpp)

## 估算方式

- **CPU**：模型權重、KV 快取和執行開銷都從可用 RAM 計算。
- **獨立顯卡**：GPU 預算負擔模型權重、KV 快取和 GPU 執行開銷；系統 RAM 另外負擔主機開銷。若兩池理論上才夠，最多標黃，須讓引擎實測部分卸載，不能當作整個模型可放進顯卡。
- **共用記憶體**：同一筆 RAM 不會算兩次。GPU 預算若高於 [DXGI 回報的共享系統記憶體上限](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_adapter_desc1)，先取較小值。再與扣掉主機開銷後的可用 RAM 取較小值，支付 GPU 開銷、權重和 KV 快取。桌面版顯示的是 Windows 共用上限，不是當下可用量，也不是 BIOS 預留記憶體。

預設保留量是本專案的保守估算政策，不是廠商規格：RAM 額外保留總量 10% 或 2 GiB（取較大值），GPU 額外保留其剩餘預算 10% 或 512 MiB（取較大值）。KV 按**所選設定實際會配置的**每 token 位元組數 × 對齊到 256 的 context 算；若各注意力層同寬且採 FP16，每 token 位元組數為 `實際使用 KV 的層數 × (K 寬度 + V 寬度) × 2`。混合層、特殊 KV 格式或循環狀態要用已確認的資料，不能拿總層數套算。呼叫方提供相符的 `MemoryProfile`，其中固定執行開銷要涵蓋該後端的暫存、計算緩衝和循環狀態；目前未從 GGUF 自動產生。估算只含文字權重，不包含視覺或 MTP。

| 顏色 | 含義 |
| --- | --- |
| 🟢 綠 | 在已知估算條件下，預設 context 可放入選定目標，不保證生成速度。 |
| 🟡 黃 | 要降低 context、可能需要部分卸載，或硬體／模型資料不足。 |
| 🔴 紅 | 此目標下連權重或較小 context 的需求都超過扣除預留量後的預算；不代表其他後端一定不能跑。 |

`TextModel::from_catalog()` 只加總主模型分卷。目前 Qwen4 範例沒有經過實測的記憶體規格，因此不會用舊的 VRAM 建議值判定綠燈。每張 GPU 獨立估算，未估算多卡合併。記憶體頻寬、儲存裝置類型、macOS 硬體偵測、GPU 裝置切換尚未實作。桌面介面已能顯示硬體快照，並選擇推理後端。

```sh
cargo test --locked --test hardware -- --nocapture
cargo test --locked --test memory_fit
```

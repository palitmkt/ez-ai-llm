# ez-ai-llm

> 給沒有基礎的電腦使用者：下載、點幾下、就能在自己電腦上跑本地 AI 模型。

**ez-ai-llm** 是一個全携带型（portable）的本地 LLM 部署工具：程式、推理引擎、模型、設定全部裝在你指定的資料夾裡，解除安裝＝刪資料夾，不碰系統任何東西。

## 核心概念

- **全携带型**：一顆程式＋一個資料夾，拔碟就能帶走
- **資料驅動**：模型清單、下載來源、啟動參數全部由 `config/models.json` 決定，程式本身不改版就能支援新模型
- **離線可用**：模型下載完成後，推理、對話完全不需要網際網路
- **在地優先**：提示詞、對話記錄、生成的內容全部留在你的電腦

## 目前狀態

已完成模型清單解析器與單檔下載器。下載器只接受清單中具有固定版本與 SHA-256 的 Hugging Face 檔案，將檔案存到指定資料夾的 `models/<模型 ID>/`，並保留原始分卷檔名。下載中會回報進度；中斷後可用暫存檔續傳。檔案大小與 SHA-256 都符合清單才會轉成正式檔案。

Windows x64 引擎管理核心也已完成：可依硬體相容性結果排序 CUDA 13.5 → Vulkan → CPU，從 GitHub 下載或離線匯入已校驗的官方 ZIP，並啟停只在本機開放的 `llama-server`。見[引擎管理](docs/ENGINE.md)。

執行 `cargo test --locked` 可驗證核心功能。第一次執行可能需要下載 Rust 套件；預設測試只用本機測試伺服器，不下載模型。也可手動執行 `cargo test --locked downloads_and_resumes_a_pinned_hugging_face_file -- --ignored`，用 [Stories 260K 測試模型](https://huggingface.co/ggml-org/test-model-stories260K) 驗證實際下載與續傳（單檔約 1.2 MB）。

Windows x64 [硬體偵測與記憶體估算](docs/HARDWARE.md) 已能區分獨立顯卡和共用 RAM 的內顯、提供引擎候選順序，並依文字模型權重、KV 快取和執行開銷估算適配。缺少資料時不標綠，也不會猜測生成速度。

[Windows x64 桌面試用版](docs/DESKTOP.md)可查看硬體、按記憶體估算排序模型版本、下載文字模型與引擎，以及離線啟停。聊天、手動指定單張 GPU、開機自動執行、完整下載佇列與磁碟空間預檢尚未實作。Qwen4-35B-A3B 範例已核對清單中的來源資訊，但尚未下載完整模型或驗證引擎相容性、MTP 配對及硬體需求。

## 設定檔更新路徑

預定的正式設定檔發布位置（尚未啟用）：

```
https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models.json
```

## 文件

| 文件 | 內容 |
|---|---|
| [docs/DECISIONS.md](docs/DECISIONS.md) | 44 個產品/技術決策的完整記錄（开发蓝图） |
| [docs/MODEL-CATALOG-SOP.md](docs/MODEL-CATALOG-SOP.md) | 模型目錄維護 SOP：AI 研究新模型 → 人工审核 → 产出设定档片段 |
| [docs/ENGINE.md](docs/ENGINE.md) | Windows x64 引擎版本、安裝方式與實機測試 |
| [docs/HARDWARE.md](docs/HARDWARE.md) | 硬體偵測、共用記憶體與三色估算規則 |
| [config/models-qwen4-35b.json](config/models-qwen4-35b.json) | Qwen4-35B-A3B 模型清單範例（23 個量化版本，尚未驗證為可下載的正式清單） |

## 授权

[MIT License](LICENSE) — 程式本体开源。模型各有其原始授权（如 Apache-2.0），使用前请自行确认。
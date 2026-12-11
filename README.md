# ez-ai-llm

> 給沒有基礎的電腦使用者：下載、點幾下、就能在自己電腦上跑本地 AI 模型。

**ez-ai-llm** 是給 Windows x64 用的本機 AI 啟動器，不用安裝。程式、推理引擎、模型和設定放在你選的資料夾。登入自啟及 Hermes 整合都要由你主動開啟。

## 下載 v1.0

到 [GitHub Releases](https://github.com/palitmkt/ez-ai-llm/releases/tag/v1.0.0) 下載 `ez-ai-llm-v1.0-win-x64.zip`，解壓到有寫入權限的專用資料夾，再開啟 `ez-ai-llm.exe`。ZIP 不含模型、推理引擎或 Hermes。第一次下載需要網路；模型和引擎都就緒後，可在瀏覽器用 llama.cpp 內建的 Llama Chat 離線聊天。

已有試用版的話，可先正常關閉舊程式，再將新 EXE 放進原攜帶資料夾覆蓋舊 EXE，保留模型及設定。不想覆蓋也可以解壓到新資料夾。詳細步驟見 [Windows 使用指南](docs/DESKTOP.md)。

## 核心概念

- **攜帶版**：把啟動器、模型和引擎放在同一個資料夾，搬移時不用重新下載
- **資料驅動**：`config/models.json` 記錄模型、下載來源及所需資產；相容於現有引擎與啟動方式的新模型可只更新清單
- **離線可用**：模型下載完成後，推理、對話完全不需要網際網路
- **本機推理**：Llama Chat 與本機模型在同一台電腦通訊。若另用 Hermes，其其他工具、模型或備援服務不一定離線

## 功能

已完成模型清單解析器與單檔下載器。下載器只接受清單中具有固定版本與 SHA-256 的 Hugging Face 檔案，將檔案存到指定資料夾的 `models/<模型 ID>/`，並保留原始分卷檔名。下載中會回報進度；中斷後可用暫存檔續傳。檔案大小與 SHA-256 都符合清單才會轉成正式檔案。

Windows x64 引擎管理核心也已完成：可依硬體相容性結果排序 CUDA 13.5 → Vulkan → CPU，從 GitHub 下載或離線匯入已校驗的官方 ZIP，並啟停只在本機開放的 `llama-server`。見[引擎管理](docs/ENGINE.md)。

執行 `cargo test --locked` 可驗證核心功能。第一次執行可能需要下載 Rust 套件；預設測試只用本機測試伺服器，不下載模型。也可手動執行 `cargo test --locked downloads_and_resumes_a_pinned_hugging_face_file -- --ignored`，用 [Stories 260K 測試模型](https://huggingface.co/ggml-org/test-model-stories260K) 驗證實際下載與續傳（單檔約 1.2 MB）。

Windows x64 [硬體偵測與記憶體估算](docs/HARDWARE.md) 已能區分獨立顯卡和共用 RAM 的內顯、提供引擎候選順序，並依文字模型權重、KV 快取和執行開銷估算適配。缺少資料時不標綠，也不會猜測生成速度。

[Windows x64 桌面版](docs/DESKTOP.md)可查看硬體和自己啟動的 llama.cpp、下載多模態模型、調整上下文長度，並選擇在登入 Windows 後自動啟動模型。支援 MTP 的清單版本會在啟動時設定 MTP。也可選用 Hermes Desktop，讓新對話使用同一個運行中的本機模型，不另開引擎或下載權重。手動指定單張 GPU、下載佇列與磁碟空間預檢尚未實作。[Qwen4-35B-A3B 審核](docs/QWEN4-35B-CATALOG-REVIEW.md)分開記錄上游證據、實測和待驗證的硬體需求。

## 設定檔更新路徑

桌面版的「更新列表」會查詢這個正式路徑；如果路徑尚未發布而回傳 404，則讀取同一專案已發布的 `config/models-qwen4-35b.json`：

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
| [config/models.json](config/models.json) | 多模態模型清單，包含 Qwen4-35B-A3B 的投影檔與內建 MTP 設定 |

## 授權

[MIT License](LICENSE)：程式本體開源。模型依各自的原始授權（例如 Apache-2.0）提供，使用前請確認相關條款。
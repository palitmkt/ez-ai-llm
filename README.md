# ez-ai-llm

> 給沒有基礎的電腦使用者：下載、點幾下、就能在自己電腦上跑本地 AI 模型。

**ez-ai-llm** 是一個全携带型（portable）的本地 LLM 部署工具：程式、推理引擎、模型、設定全部裝在你指定的資料夾裡，解除安裝＝刪資料夾，不碰系統任何東西。

## 核心概念

- **全携带型**：一顆程式＋一個資料夾，拔碟就能帶走
- **資料驅動**：模型清單、下載來源、啟動參數全部由 `config/models.json` 決定，程式本身不改版就能支援新模型
- **離線可用**：模型下載完成後，推理、對話完全不需要網際網路
- **在地優先**：提示詞、對話記錄、生成的內容全部留在你的電腦

## 目前狀態

已完成第一個 Rust 模組：模型清單解析器。它會離線對照 JSON Schema，並檢查模型與量化版本 ID、檔案路徑、下載來源、分卷及大小加總。下載、引擎管理與桌面介面尚未實作。

在專案根目錄執行 `cargo test --locked` 可驗證解析器。第一次執行可能需要下載 Rust 套件，但測試不會下載模型。Qwen4-35B-A3B 範例的網址和 SHA-256 已對照同一個 Hugging Face commit 的檔案清單；實際下載校驗、引擎相容性、MTP 配對和硬體需求尚未測試。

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
| [config/models-qwen4-35b.json](config/models-qwen4-35b.json) | Qwen4-35B-A3B 模型清單範例（23 個量化版本，尚未驗證為可下載的正式清單） |

## 授权

[MIT License](LICENSE) — 程式本体开源。模型各有其原始授权（如 Apache-2.0），使用前请自行确认。
# ez-ai-llm

> 給沒有基礎的電腦使用者：下載、點幾下、就能在自己電腦上跑本地 AI 模型。

**ez-ai-llm** 是一個全携带型（portable）的本地 LLM 部署工具：程式、推理引擎、模型、設定全部裝在你指定的資料夾裡，解除安裝＝刪資料夾，不碰系統任何東西。

## 核心概念

- **全携带型**：一顆程式＋一個資料夾，拔碟就能帶走
- **資料驅動**：模型清單、下載來源、啟動參數全部由 `config/models.json` 決定，程式本身不改版就能支援新模型
- **離線可用**：模型下載完成後，推理、對話完全不需要網際網路
- **在地優先**：提示詞、對話記錄、生成的內容全部留在你的電腦

## 目前狀態

🚧 **开发中** — 目前完成的是：

- ✅ 完整產品决策记录（[docs/DECISIONS.md](docs/DECISIONS.md)）
- ✅ 模型設定檔格式與 Qwen4-35B-A3B 範例（[config/](config/)）
- ✅ 模型目錄维护 SOP（[docs/MODEL-CATALOG-SOP.md](docs/MODEL-CATALOG-SOP.md)）
- ⏳ 程式本体（Tauri + llama.cpp 包装） development 中

## 設定檔更新路徑

正式設定檔發布位置（程式會自動檢查更新）：

```
https://raw.githubusercontent.com/palitmkt/ez-ai-llm/main/config/models.json
```

## 文件

| 文件 | 內容 |
|---|---|
| [docs/DECISIONS.md](docs/DECISIONS.md) | 44 個產品/技術決策的完整記錄（开发蓝图） |
| [docs/MODEL-CATALOG-SOP.md](docs/MODEL-CATALOG-SOP.md) | 模型目錄維護 SOP：AI 研究新模型 → 人工审核 → 产出设定档片段 |
| [config/models-qwen4-35b.json](config/models-qwen4-35b.json) | Qwen4-35B-A3B 模型设定档范例（23 个量化版本，含 SHA256） |

## 授权

[MIT License](LICENSE) — 程式本体开源。模型各有其原始授权（如 Apache-2.0），使用前请自行确认。
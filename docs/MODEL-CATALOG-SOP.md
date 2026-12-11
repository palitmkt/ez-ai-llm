# 模型目录维护 SOP

> **用途**：给任何 AI（或人类编辑）的作业规范——输入一个 HuggingFace GGUF 仓库 URL，产出符合 ez-ai-llm 设定档格式的模型条目。
> **原则**：AI 做研究，人工审核判断性内容，格式由模板锁死。

---

## 0. 输入

- HuggingFace GGUF 仓库 URL（例：`https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF`）
- （可选）编辑者已验证的启动参数、引擎版本需求

## 1. 研究阶段（AI 执行）

### 1.1 盘点仓库

- [ ] **先固定 commit**：從 `https://huggingface.co/api/models/<repo>` 取得 commit SHA，填入 `repo_revision`。
- [ ] 用 `https://huggingface.co/api/models/<repo>/tree/<commit>?recursive=true` 列出同一版本的所有檔案（若有分頁，須逐頁讀完）；下載網址也使用 `resolve/<commit>/<path>`，而非 `resolve/main/<path>`。
- [ ] 读 README：官方建议的采样参数、思考模式用法、引擎版本需求、特殊档案（mmproj/MTP/engram）说明

### 1.2 档案分类（关键判断）

| 类型 | 判断依据 | 处理 |
|---|---|---|
| 模型主档（分卷） | `-0000N-of-0000M.gguf` 命名 | 整组分下载，`role: "model"` |
| 多模態投影 | 從上游文件確認與該量化版本相容 | `role: "mmproj"`，一併下載及載入；沒有可用的多模態資產，不列入下載清單 |
| MTP 加速 | 核對發布者及固定引擎版本的啟動方式 | 已內建填 `mtp_embedded: true`，不用重抓加速頭；必須外接才列 `role: "mtp"`，由啟動器一併下載、驗證並開啟 |
| 校準／替換用嵌入表 | `imatrix*`、另存的 `engram/*.gguf_file` | 不放入標準下載清單；若 Engram 是原配分卷之一，仍須保留整組分卷 |
| 其他 | 无法归类 | 报告给编辑者，**不要猜** |

⚠️ **铁律**：
- **不可**靠档名自动配对 MTP 头（`mtp-*-Q4_K.gguf` 对应 Q4_K_M 还是 Q4_K_S？这是猜的，配错会出怪结果）——只有编辑者验证过才写
- 若有多種精度的投影檔，依發布者的相容性說明與實測證據選擇，不按檔案大小猜測。投影和外接 MTP 均計入整包下載量；引擎啟動成功不表示推測解碼確實有產生草稿。

### 1.3 收集校验资讯

- [ ] 取固定版本樹狀 API 的 `lfs.oid` 作為檔案內容的 **SHA-256**。不可把 `xetHash`、CDN 的 `ETag` 或最外層 Git `oid` 當作檔案內容雜湊。
- [ ] 記錄每個檔案的精確位元組大小。若無可靠雜湊來源，標註 `sha256: null` 並暫不列入要做完整性驗證的正式清單。

### 1.4 硬件建议（需标注假设）

- 分离三种数字：**下载大小**（档案总和）、**所需磁盘空间**（下载大小＋缓冲）、**记忆体需求**（权重＋KV 快取估算）
- 逐一審查 **8、12、16、24、32、64、128 GB** 專屬顯存級距。每個模型家族在每個級距最多一個量化。可選全部放在顯卡或顯存＋系統 RAM；混合配置須分別記錄顯存與啟動當下所需的可用 RAM。統一記憶體不套用這七個專屬顯存級距。
- 註明實測或估算所用的引擎與後端、上下文、權重及快取放置、投影檔與 MTP 的額外開銷。保守估算及來源留在維護資料；找不到可支持的組合就留空，不靠磁碟大小填表。原有量化的檔案資料要保留，避免「本地模型」裡已下載的版本消失。第一份審核資料見 [Qwen4-35B-A3B](QWEN4-35B-CATALOG-REVIEW.md)。

## 2. 产出阶段（AI 按模板填写）

輸出格式見 [config/schema.json](../config/schema.json) 及現行範例 [config/models.json](../config/models.json)。

每个模型条目必填：

```json
{
  "id": "kebab-case-unique",
  "display_name": "显示名称",
  "repo": "publisher/model",
  "repo_revision": "<commit SHA>",
  "license": "Apache-2.0",
  "capabilities": { "chat": true, "vision": true, "thinking": false, "agent": false },
  "engine_requirement": { "engine": "llama.cpp", "min_version": "bXXXX" },
  "default_context": 32768,
  "max_context": 1048576,
  "sampling": { "thinking": {...}, "non_thinking": {...} },
  "variants": [ { "id": "...", "files": [...], "total_size_bytes": N, "mtp_embedded": false } ],
  "description": { "zh-TW": "...", "zh-CN": "...", "en": "...", "ja": "...", "ko": "..." }
}
```

### 2.1 顯存級距與啟動設定

把已審查的級距放在模型的 `vram_presets`。每筆包含 `vram_gb`（級距）、`variant_id`（現有量化 ID）、`min_ram_gb`（啟動時所需可用 RAM，以 GiB 記錄）及 `backends`（有依據的 GPU 後端）。`params` 記錄 `ctx_size`，並按需加上 `gpu_layers`、`fit_target_mib`、`spec_draft_n_max` 或 `image_min_tokens`；引擎不支援的參數不放入。不得放入任意命令列、模型路徑或認證資訊。

若兩個級距使用同一量化，兩筆都指向同一個 `variant_id`，各自保留 `params`。檔案、固定下載網址、大小與 SHA-256 只在量化資料中定義一次。使用者選擇下載時，啟動器用該級距資料產生本機 `params.ini`，不用重新推算硬體設定。

## 3. 审核阶段（人工执行）

编辑者必须确认：

- [ ] 档案分类正确（尤其 MTP 配对、mmproj 版本选择）
- [ ] `engine_requirement.min_version` 正确（旧引擎会拒绝载入新架构）
- [ ] 采样参数来自官方文件，非 AI 杜撰
- [ ] 每個顯存級距最多一筆，檔案引用正確；上下文、顯存＋RAM 分配與啟動參數有可查的依據，證據不足的級距留空。
- [ ] 五语描述品质（繁中/简中/英/日/韩各看一次）
- [ ] SHA-256 來源可靠（固定版本的 `lfs.oid` 或官方校驗檔）。

## 4. 发布

1. 将新条目合并进 `config/models.json`
2. 相容的新增選填欄位不變更 `schema_version`；發布前也用現行公開版的載入器核對，避免舊版的「更新列表」失效。
3. 在变更日志（`changelog` 栏位或 commit message）写明：新增/修改了哪些模型、验证了什么
4. 獲准發布後只提交核對過的清單；程式透過 main 分支的 raw URL 取得。不要把啟動器改動與清單一起發布。

## 5. 常见坑清单

| 坑 | 后果 | 预防 |
|---|---|---|
| 漏抓 mmproj | 多模态模型无法看图 | 分类时显式检查 `mmproj-*` |
| MTP 档名猜配对 | 输出怪结果或崩溃 | 铁律：人工验证才写 |
| 誤用 CDN ETag 或 Xet 雜湊 | 正常檔案也會校驗失敗 | 使用固定版本的 `lfs.oid` |
| 引擎版本猜错 | 模型拒绝载入 | 查 llama.cpp release notes 确认架构支援版本 |
| 分卷只下一半 | 模型无法载入 | 分卷整组下载＋完整性检查 |
| 简体字混入繁中描述 | 使用者观感差 | 五语描述各自独立审核 |
| 仓库更新后 URL 失效 | 下载 404 | 钉住 `repo_revision` commit |
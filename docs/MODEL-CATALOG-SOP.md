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
| 多模态投影 | 档名 `mmproj-*.gguf` | `role: "mmproj"`，启动时加 `--mmproj` |
| 推測解码头 | 档名 `mtp-*.gguf` | `role: "mtp"`，**只在人工验证配对后**才写入设定档 |
| 校准/嵌入表 | `imatrix*`、`engram*` | 不下载，清单中标注即可 |
| 其他 | 无法归类 | 报告给编辑者，**不要猜** |

⚠️ **铁律**：
- **不可**靠档名自动配对 MTP 头（`mtp-*-Q4_K.gguf` 对应 Q4_K_M 还是 Q4_K_S？这是猜的，配错会出怪结果）——只有编辑者验证过才写
- 同一仓库有重复精度档（如 `mmproj-F16` 与 `mmproj-F32`）时，预设选较小者并在说明中注明

### 1.3 收集校验资讯

- [ ] 取固定版本樹狀 API 的 `lfs.oid` 作為檔案內容的 **SHA-256**。不可把 `xetHash`、CDN 的 `ETag` 或最外層 Git `oid` 當作檔案內容雜湊。
- [ ] 記錄每個檔案的精確位元組大小。若無可靠雜湊來源，標註 `sha256: null` 並暫不列入要做完整性驗證的正式清單。

### 1.4 硬件建议（需标注假设）

- 分离三种数字：**下载大小**（档案总和）、**所需磁盘空间**（下载大小＋缓冲）、**记忆体需求**（权重＋KV 快取估算）
- VRAM 建议值必须标注假设：后端（CUDA/Vulkan/CPU）、上下文长度、offload 策略
- 不确定时**留空**，不要编造阈值

## 2. 产出阶段（AI 按模板填写）

输出格式见 [config/schema.json](../config/schema.json) 与范例 [config/models-qwen4-35b.json](../config/models-qwen4-35b.json)。

每个模型条目必填：

```json
{
  "id": "kebab-case-unique",
  "display_name": "显示名称",
  "repo": "publisher/model",
  "repo_revision": "<commit SHA>",
  "license": "Apache-2.0",
  "capabilities": { "chat": true, "vision": false, "thinking": false, "agent": false },
  "engine_requirement": { "engine": "llama.cpp", "min_version": "bXXXX" },
  "default_context": 32768,
  "max_context": 1048576,
  "sampling": { "thinking": {...}, "non_thinking": {...} },
  "variants": [ { "id": "...", "files": [...], "total_size_bytes": N, "vram_recommendation_gb": N } ],
  "description": { "zh-TW": "...", "zh-CN": "...", "en": "...", "ja": "...", "ko": "..." }
}
```

## 3. 审核阶段（人工执行）

编辑者必须确认：

- [ ] 档案分类正确（尤其 MTP 配对、mmproj 版本选择）
- [ ] `engine_requirement.min_version` 正确（旧引擎会拒绝载入新架构）
- [ ] 采样参数来自官方文件，非 AI 杜撰
- [ ] VRAM 建议值的假设已注明或留空
- [ ] 五语描述品质（繁中/简中/英/日/韩各看一次）
- [ ] SHA-256 來源可靠（固定版本的 `lfs.oid` 或官方校驗檔）。

## 4. 发布

1. 将新条目合并进 `config/models.json`
2. 一般模型更新不變更 `schema_version`；只有格式變更時，才和支援該格式的解析器一起調整。
3. 在变更日志（`changelog` 栏位或 commit message）写明：新增/修改了哪些模型、验证了什么
4. push 到 main branch → 程式端透过 raw URL 自动取得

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
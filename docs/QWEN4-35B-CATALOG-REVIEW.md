# Qwen4-35B-A3B 清單審核資料

本頁供目錄維護者使用。正式清單 `config/models.json` 新增 `1.3.0` 變更紀錄，結構版本仍為 `1`。新增級距不變更原有量化及其檔案指紋；舊 `config/models-qwen4-35b.json` 原樣保留。[GitHub 提交 `bbc1f23`](https://github.com/palitmkt/ez-ai-llm/commit/bbc1f23cbad548bfd1b2262a79e9769d436dcc45) 僅包含模型清單。

## 已核對

- 保留 23 個版本及其識別碼。逐筆比對了 47 個模型分卷及共用投影檔（48 個不同路徑，清單共 70 筆檔案記錄）的固定下載網址、精確位元組數與 Git LFS `lfs.oid`（內容 SHA-256），也重新加總所有版本的 `total_size_bytes`。分卷與既有清單完全相同。來源固定為 Unsloth `252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c`；僅核對發布者中繼資料與部分 GGUF 標頭，未下載完整檔案或重新計算內容雜湊。[1][25]
- **最後一個原配分卷不能省略。** 它包含 Engram（模型讀取的 n-gram 嵌入表）。沒有另指定相容的替代表時，llama.cpp 需要原配分卷；`engram/*.gguf_file` 是換表選項，不是本清單下載項目。[5]
- Unsloth 明載該 GGUF 倉庫的每個量化皆內建 MTP，因此一律標記 `mtp_embedded: true`；不另列外接 MTP，也不納入替代 Engram 或量化校準檔。[1][2][6] 此欄位是權重中繼資料，不等於執行時已啟用。省略時預設為 `false`；每個版本最多一個 `mmproj`、一個外接 `mtp`，並拒絕同時宣告內建和外接 MTP。舊清單無此欄位且沒有重複的伴隨檔角色；沒有伴隨檔的自訂文字清單也仍可解析。
- 清單以 `b13070` 為基準。`b13069` 和 `b13070` 均包含 Qwen4 架構實作；另核對 `b13070` 原始碼，確認伺服器有 `--mmproj`、`--spec-type draft-mtp` 和 `--spec-draft-n-max` 參數。[7][8][9][11][12] 這不是上游最早相容版本的判定；Qwen4 本身尚未在本機完成推理或硬體適用性測試。
- 清單保留 `32,768` 作為起始上下文、`1,048,576` 為上游原生上限。思考與非思考採樣欄位記錄上游通用建議，不會取代目前 launcher 的啟動參數；Unsloth 另對 `UD-IQ1_S`、`UD-IQ1_M`、`UD-IQ2_XXS` 提醒可調整採樣以減少重複，尚未套成啟動預設。[2][3][4]

## 視覺投影檔與已測範圍

Unsloth 的手動下載範例使用 `UD-Q4_K_XL` 搭配 `mmproj-BF16.gguf`。清單為 23 個版本納入同一投影檔，大小為 **902,822,144 位元組**，Git LFS SHA-256 為 `db3ccef727493272bd338ca87a3e186caaf5fe442118de1c561f7e07ac15a70e`。[1][4]

Unsloth 公布的視覺測試（A100 80 GB、關閉思考、貪婪解碼、300 題）只列 `UD-Q4_K_M`、`UD-Q4_K_XL`、`UD-Q5_K_S`、`UD-Q5_K_M`、`UD-Q5_K_XL`、`UD-Q6_K`、`UD-Q6_K_XL` 與 `UD-Q8_K_XL`。[4] 其餘 15 個版本未列於該測試表，沒有因此排除低位元量化，也不把未列出的版本視為已通過測試。`capabilities.vision` 標記上游的模型能力，不表示各量化均已在 Windows 驗證。[3]

## 逐量化下載容量

下表的 GB 欄為十進位近似值。「模型分卷 GB」不含投影檔；「完整下載位元組」是各版本的精確值，含投影檔，不含引擎、暫存及覆寫舊檔所需空間。「其餘分卷」只是扣除原配 Engram 後的磁碟大小，不是所需 VRAM；完整下載大小也不是執行所需的總記憶體。[1][5]

| 量化 | 分卷數 | 模型分卷 GB | 原配 Engram GB | 其餘分卷 GB | 完整下載位元組 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `UD-IQ1_S` | 2 | 21.27 | 11.52 | 9.75 | 22,175,156,768 |
| `UD-IQ1_M` | 2 | 22.35 | 11.52 | 10.83 | 23,248,898,592 |
| `UD-IQ2_XXS` | 2 | 23.40 | 11.52 | 11.88 | 24,299,604,512 |
| `UD-IQ2_XS` | 2 | 24.47 | 11.52 | 12.95 | 25,377,188,384 |
| `UD-IQ2_S` | 2 | 25.54 | 11.52 | 14.02 | 26,443,156,000 |
| `UD-IQ2_M` | 2 | 26.61 | 11.52 | 15.09 | 27,515,816,480 |
| `UD-Q2_K_XL` | 2 | 27.68 | 11.52 | 16.16 | 28,584,618,528 |
| `UD-IQ3_XXS` | 2 | 28.74 | 11.52 | 17.21 | 29,638,044,192 |
| `UD-IQ3_S` | 2 | 29.81 | 11.52 | 18.29 | 30,712,015,392 |
| `UD-Q3_K_XL` | 2 | 30.88 | 11.52 | 19.36 | 31,783,823,904 |
| `UD-IQ4_XS` | 2 | 32.04 | 11.52 | 20.52 | 32,939,362,848 |
| `UD-IQ4_NL` | 2 | 33.10 | 11.52 | 21.58 | 34,004,847,136 |
| `UD-Q4_K_S` | 2 | 34.18 | 11.52 | 22.66 | 35,078,588,960 |
| `UD-Q4_K_M` | 2 | 35.18 | 11.52 | 23.66 | 36,087,409,184 |
| `UD-Q4_K_XL` | 2 | 36.24 | 11.52 | 24.72 | 37,142,186,528 |
| `UD-Q5_K_S` | 2 | 41.26 | 15.36 | 25.90 | 42,161,372,192 |
| `UD-Q5_K_M` | 2 | 42.38 | 15.36 | 27.02 | 43,280,989,216 |
| `UD-Q5_K_XL` | 2 | 43.20 | 15.36 | 27.84 | 44,101,803,040 |
| `UD-Q6_K` | 2 | 50.95 | 21.76 | 29.19 | 51,850,291,744 |
| `UD-Q6_K_XL` | 2 | 52.21 | 21.76 | 30.45 | 53,114,309,152 |
| `Q8_0` | 2 | 59.99 | 21.76 | 38.23 | 60,896,053,536 |
| `UD-Q8_K_XL` | 2 | 62.29 | 21.76 | 40.53 | 63,193,479,712 |
| `BF16` | 3 | 112.81 | 40.96 | 71.85 | 113,713,810,144 |

## 1.3.0：專屬顯存預設（保守估算，非實測）

基準為 Windows x64、單張獨立 NVIDIA GPU、官方 `b13070` CUDA 13.5 路線。GitHub tag API 回傳的精確 commit 是 `b40e0def70e260e59b1e065c9877db04197a2b08`。[13] 級距是顯卡標稱容量，以每級有相應 GiB 的專屬顯存做預算，不是 CUDA 當下的可配置額度；不要把共用顯存、其他卡的容量或磁碟容量加進來。RAM 欄是**啟動前的可用實體 RAM（GiB）**，不是安裝容量。估算以單一使用者文字聊天與圖片輸入、引擎預設 batch/ubatch 及 FP16 KV 為基準；不適用於多人高併發、影片、自訂批次、更大的影像上限或停用 Flash Attention。[11][14][15]

| 顯卡級距 (GB) | 量化 | 可用 RAM (GiB) | 上下文 | `gpu_layers` | GPU 文字權重 (GiB) | CPU 文字權重，不含 Engram (GiB) | 主機 Engram 預算 (GiB) | GPU 總預算 (GiB) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | `UD-IQ2_XXS` | 36 | 8,192 | 4 | 1.36 | 9.69 | 10.73 | 7.08 |
| 12 | `UD-IQ2_S` | 34 | 8,192 | 16 | 5.23 | 7.82 | 10.73 | 11.20 |
| 16 | `UD-IQ3_XXS` | 32 | 16,384 | 22 | 8.91 | 7.12 | 10.73 | 15.25 |
| 24 | `UD-Q4_K_M` | 32 | 16,384 | 30 | 15.80 | 6.23 | 10.73 | 22.64 |
| 32 | `UD-Q4_K_XL` | 26 | 32,768 | 42 | 22.74 | 0.27 | 10.73 | 31.09 |
| 64 | `UD-Q8_K_XL` | 36 | 32,768 | 42 | 37.23 | 0.50 | 20.27 | 47.07 |
| 128 | `BF16` | 54 | 32,768 | 42 | 65.96 | 0.95 | 38.15 | 79.80 |

- **量化選擇。** 8–16 GB 取較小權重以保留投影、上下文與驅動空間；8 GB 只把末端兩個主模型區塊、MTP 與輸出移到 CUDA，可能偏慢，並非為一般 16 GB RAM 立下可用承諾。24 GB 選上游有公布視覺測試的 `UD-Q4_K_M`，32 GB 用發布者手動視覺範例的 `UD-Q4_K_XL`；64 / 128 GB 以較高精度為優先。8/12/16 GB 及 BF16 沒有列在發布者的該份視覺表；不足以證明看圖不相容，也不算已測。發布者的 12–32 GB 指引有不同的 Engram／MoE 設定，不直接當成此處的門檻。[2][4][5]
- **固定卸載。** GGUF 標頭是 40 主區塊加 1 個 NextN。`b13070` 從 `max(41 + 1 − n_gpu_layers, 0)` 起把尾端區塊與輸出分派到 GPU，輸入仍由 CPU 管理，個別不支援的 tensor 可落回主機。表中 GPU 權重按固定分卷的 GGUF tensor 目錄計算：把 `blk.N.*` 依該分界切開，輸出計入 GPU，`token_embd.weight` 計入 CPU；每筆大小用相鄰 tensor 偏移量（最後一筆以檔尾），含原始對齊。MTP 區塊已計入，`42` 是所有可卸載區塊加輸出，不代表整包皆在 VRAM。[1][10][16][17]
- **Engram 放置。** 原配末卷確為單一 `per_layer_token_embd.weight`。此模型將它標為 `TENSOR_READ_LAZY`，亦屬輸入 tensor。CUDA 獨顯允許 mmap；此版本預設 `lazy-mode=auto`，對大於 4 GiB 的這張表啟用按需映射讀取，不會隨 `gpu_layers` 搬去 GPU。若 lazy 不可用，按 CPU 放置；主機預算仍完整計入它，避免把頁面快取一定可即時回收或 SSD 讀取效能視為保證。不使用 `--ple`、tensor override 或以替代表少抓一卷；Windows 啟動的 mmap 預讀也是可回收檔案頁，不等於第二份固定配置。[5][10][14][16][17][18]
- **KV 與 MTP。** 主模型 10 層 QSA；另加 MTP 的 1 層 QSA。每層每 token 的 FP16 K/V 為 `(2 × 256 + 2 × 256) × 2` 位元組，索引器另存 `2 × 128` 個 FP16 key 元素（原始與 pooled，無 V），合計 `28,160 B/token`，8K／16K／32K 分別約 `220／440／880 MiB`。30 層 Gated DeltaNet 的 FP32 循環狀態，以預設可達 4 slots 和草稿深度 2 的最多 3 份狀態列保守抓約 `754 MiB`（含 PLE 卷積歷史；replay 實配可能更少）。再向上預留對齊／額外狀態，三段共用預算分別抓 `1.125／1.25／1.75 GiB`，GPU 預算照全額計、主機開銷亦留快取空間。內建 MTP 共用模型權重、另建草稿 context；資產決定啟用 `draft-mtp`，`spec_draft_n_max: 2` 依 Unsloth 建議，不能把少草稿解讀為關閉 MTP 或把發布者速度套到本表。[6][10][12][14][19][20]
- **GPU 預算。** 每列 GPU 文字權重另加 `902,822,144 B` 投影權重、上述 KV／循環預算、計算暫存與驅動空間。該投影為 `qwen3vl_merger`，16 heads、寬 1152（head dim 72），來源的 CUDA Flash Attention 有 72 維路徑；預設影像上限為 `46²` 合併後 tokens，最多 `4 × 46²` 個視覺 patch。以 Flash Attention 路徑估算：最大影像的 FP32 Q/K/V 約 112 MiB、單份 FFN 中間值約 139 MiB，重用各層暫存；文字單份 `512 × 248320` FP32 logits 約 485 MiB，另有 MTP、QSA、排程與 CUDA kernel workspace。文字、投影與 MTP 的計算暫存合計預留 `2.50／2.75／3.25 GiB`（依 8K／16K／32K），是供審核的估算餘量、非實測上界；各級驅動、桌面背景及分配餘量另留 `1.25／1.5／1.5／2／2.5／4／8 GiB`。未指定 `image_min_tokens`：它是最小值，不是可降低尖峰的上限。如果 CUDA 未選用相符 Flash Attention、實際顯存預算不足或同卡有其他工作，尤其不能把低級距當成保證。[11][15][21][22]
- **主機預算。** 按 `CPU 文字權重 + 完整 Engram + 8 GiB 預設 prompt cache + 6 GiB 主機餘量` 向上取整。6 GiB 另外預留 CPU 的 KV／循環與計算、prompt checkpoint 暫存、CUDA pinned 工作區、投影讀取／解碼與服務／OS 餘量；避免用 GPU 的剩餘容量抵掉主機成本。此為單一使用者預設工作負載，不保證多個長序列與 checkpoint 的尖峰。[14][16][18][23]
- **為何不使用 auto fit。** `--fit-target` 在本基準存在，單值是按裝置從回報的可用顯存扣除的 MiB。伺服器會先估算投影權重與計算空間並加進 margin；fitter 嘗試加上 MTP context 記憶體，再依情況移動區塊或 MoE 專家，可能因變動的可用額度採用不同分配，也能在估算失敗後繼續。顯式正值 `--ctx-size` 不會被縮小，顯式 `--gpu-layers` 不會由 fitter 重新改派。這版用固定分派做可複核 RAM 預算，因此不填 `fit_target_mib`。後端只列 CUDA；尚無對應 `b13070` Vulkan 專屬顯存的運行預算，亦未驗證 UMA 或多 GPU。[11][15][23][24]

## 1.3.0 核對與待測

- 固定 Hugging Face tree 的 `lfs.oid` 與 `size` 逐筆比對 70 筆資產、48 個路徑；48 個固定 `/resolve/` 原站 HEAD 均核對 `X-Repo-Commit`、`X-Linked-Size`、`X-Linked-ETag`，並以 tree 的 LFS SHA-256 為準，不使用 CDN/Xet ETag。以 HTTP `206` 每檔只讀前 12 MiB，20 檔合計 240 MiB，驗證所選模型的 tensor 目錄及投影標頭；未下載完整權重、未重算二進位 SHA-256。[25]
- `cargo test --locked --offline --test catalog`：27 項通過。另逐欄比對修改前後的 23 個版本，所有版本資料相同，並重新依標頭計算本頁各列記憶體估算。當時全套 `cargo test --locked --offline` 在既有 `src/engine/server/tests.rs` 因找不到 `build_launch_command` 而未能編譯，不列為已通過。
- 新欄位只引用既有 `variant_id`，不參與已安裝版本的資產指紋。舊版 Serde `Model` 未禁止未知欄位，因此仍可解析原本的欄位，但不會套用級距；支援級距的 launcher 須把 `ctx_size`、`gpu_layers` 及 MTP 草稿深度確實傳到 `b13070`，不能只看設定檔有這些欄位就當作已驗證。
- 尚未以這批 Qwen4 權重和 b13070 Windows CUDA 做啟動、文字、看圖或 MTP 驗證。建議人工審核後先測 8 / 24 / 32 GB 的有效顯存、CPU／GPU 權重分布、投影與兩個 context 的計算緩衝，再用同一程序測兩張對照圖與文字草擬／接受 token；特別確認最低級距無分頁抖動。效能與個別 WDDM 預算仍未驗證。

## 1.2.0 歷史測試（非本次級距測試）

- `cargo test --offline --test catalog`：17 項通過，包括舊清單、文字版自訂清單、伴隨檔角色衝突及新舊分卷比對。
- `cargo test --locked --offline`：57 項通過，6 項依原設定忽略；已驗證啟動選項依清單選擇投影及內建／外接 MTP，不把產生命令列當作推理實測。
- Windows v0.1.5 端對端測試：以 `b13070` CPU 版與 Qwen3.5-0.8B Q4_K_M（內建 MTP）驗證。下載頁排除純文字對照版本；本機預置的暫存權重與投影檔均通過 SHA-256 校驗後，進度到達 100%。此測試未走網路傳輸。同一個啟動器管理的程序能分辨紅、藍兩張圖片；文字請求草擬並接受 42 個 token，兩筆圖片請求各草擬 2 個、接受 0 個。這證實兩項功能能在此次測試中同時載入，未證明圖片推理有加速，也不代表 Qwen4 或 GPU 後端已驗證。

## Sources

[1] https://huggingface.co/api/models/unsloth/Qwen4-35B-A3B-GGUF/tree/252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c?recursive=true — Unsloth：固定版本檔案目錄
[2] https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/raw/252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c/README.md — Unsloth：固定版本模型卡
[3] https://huggingface.co/Qwen/Qwen4-35B-A3B/raw/c93e56b88723044caa5fb44d752795e41f7a0cc8/README.md — Qwen：上游模型卡
[4] https://unsloth.ai/docs/models/qwen4#vision-benchmarks — Unsloth：Qwen4 指南（含手動下載範例和可展開的視覺測試表）
[5] https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/raw/252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c/engram/README.md — Unsloth：內附 Engram 分卷
[6] https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/raw/252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c/MTP/README.md — Unsloth：內建與外接 MTP
[7] https://github.com/ggml-org/llama.cpp/pull/33626 — llama.cpp：Qwen4 架構支援
[8] https://api.github.com/repos/ggml-org/llama.cpp/compare/74e7f44650e264c311e777cd894e24f9847dc050...b13069?per_page=1 — llama.cpp：b13069 含 Qwen4 實作
[9] https://api.github.com/repos/ggml-org/llama.cpp/compare/74e7f44650e264c311e777cd894e24f9847dc050...b40e0def70e260e59b1e065c9877db04197a2b08?per_page=1 — llama.cpp：b13070 含 Qwen4 實作
[10] https://raw.githubusercontent.com/ggml-org/llama.cpp/b13070/src/models/qwen4exp.cpp — llama.cpp b13070：Qwen4 實作
[11] https://github.com/ggml-org/llama.cpp/blob/b13070/common/arg.cpp — llama.cpp b13070：投影檔及推測解碼參數
[12] https://github.com/ggml-org/llama.cpp/blob/b13070/common/speculative.cpp — llama.cpp b13070：`draft-mtp` 類型與共用權重
[13] https://api.github.com/repos/ggml-org/llama.cpp/git/ref/tags/b13070 — b13070 標籤對應的 commit
[14] https://github.com/ggml-org/llama.cpp/blob/b13070/common/common.h — batch、KV、lazy、循環回滾及 RAM cache 預設
[15] https://github.com/ggml-org/llama.cpp/blob/b13070/tools/server/server-context.cpp#L1281-L1432 — 伺服器為 mmproj 估算權重／計算並加入 fit margin，初始化 MTP 與投影
[16] https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-model.cpp#L1865-L1974 — mmap、自動 lazy 及輸入／尾段／輸出分派
[17] https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-model-loader.cpp — 依 TENSOR_READ_LAZY 與輸入 tensor 選擇緩衝區；自動 lazy 的 4 GiB 分界
[18] https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-mmap.cpp#L817-L860 — Windows mmap 與 lazy 範圍排除預讀
[19] https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-memory-hybrid-idx.cpp#L49-L72 — QSA 索引器的 cache 寬度與 K-only 配置
[20] https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-memory-recurrent.cpp#L106-L150 — 循環狀態、rollbacks、PLE 卷積配置；[尺寸公式](https://github.com/ggml-org/llama.cpp/blob/b13070/src/llama-hparams.cpp#L208-L273)
[21] https://github.com/ggml-org/llama.cpp/blob/b13070/tools/mtmd/mtmd-model.cpp#L661-L689 — Qwen3-VL 預設影像上下限；[投影運算圖](https://github.com/ggml-org/llama.cpp/blob/b13070/tools/mtmd/models/qwen3vl.cpp)
[22] https://github.com/ggml-org/llama.cpp/blob/b13070/ggml/src/ggml-cuda/fattn.cu — CUDA 72 維 Flash Attention 能力與選擇條件；[顯存偵測與 mmap 能力](https://github.com/ggml-org/llama.cpp/blob/b13070/ggml/src/ggml-cuda/ggml-cuda.cu#L4088-L4162)
[23] https://github.com/ggml-org/llama.cpp/blob/b13070/common/common.cpp#L1239-L1275 — fitter 同時預估內建 MTP context；[伺服器 slot 預設](https://github.com/ggml-org/llama.cpp/blob/b13070/tools/server/server.cpp#L141-L157)及[prompt cache 序列化](https://github.com/ggml-org/llama.cpp/blob/b13070/tools/server/server-context.cpp#L355-L388)
[24] https://github.com/ggml-org/llama.cpp/blob/b13070/common/fit.cpp — 固定上下文／固定卸載限制、fallback 與 MoE 的自動分配
[25] https://huggingface.co/api/models/unsloth/Qwen4-35B-A3B-GGUF/tree/252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c?recursive=true&expand=false — 固定版檔案樹與 Git LFS 中繼資料

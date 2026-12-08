# Windows x64 桌面試用版

桌面介面用 Tauri 2、Vue 3、Vite 與 pnpm。內嵌介面不需要開瀏覽器或另外啟動網頁伺服器；Windows 需有 Microsoft Edge WebView2 Runtime。這是功能試用版，不是正式安裝程式。

## 建置與啟動

準備 Windows x64、Rust MSVC 工具鏈、Visual Studio C++ Build Tools、Node.js 及 pnpm，然後在專案目錄執行：

```sh
cd desktop
pnpm install --frozen-lockfile
pnpm tauri build --no-bundle --ci -- --locked
```

將 `desktop/src-tauri/target/release/ez-ai-llm.exe` 複製到你選的**可寫、由你管理的專用資料夾**再執行。執行檔所在位置就是攜帶版資料夾，語言偏好與 WebView 資料在 `webview/`、權重在 `models/`、引擎在 `engines/`，推理快取在 `cache/`。同一個資料夾只能開一個實例。搬移前請先關閉程式；這一版不設定開機自動執行。

## 操作

1. 看硬體摘要，或按「重新偵測」。內顯的驅動額度是快照，**不能加到系統 RAM 上**。
2. 選執行方式與模型版本；版本按綠、黃、紅排序，同色較小的在前，不隱藏大版本。內建的 Qwen4 範例缺少實測記憶體規格，因此不會標綠。黃色可能表示資料不足，不代表一定跑不動。
3. 按「下載或繼續」。程式只下載文字分卷和所需的官方引擎。不選圖片或 MTP；也不會在背景下載別的模型。中斷後可重按以續傳，工作進行中請保持視窗開啟。
4. 按「啟動已下載模型」。這個按鈕**不會下載**，先在本機驗證分卷，再啟動一次只跑一個模型的 `llama-server`。API 僅綁 `127.0.0.1`，仍要求 API key；目前畫面不提供聊天或對外發放 API key。按「停止模型」或正常關閉視窗可停止推理服務。

預設讀取內建清單。不重編程式即可在攜帶版資料夾放入通過 [schema](../config/schema.json) 驗證的 `config/models.json` 作為本機清單，重啟後生效。使用自己信任並審核過的清單；清單驗證失敗不會改用其他來源。從 GitHub 檢查與確認更新的介面尚未接入。

待辦：磁碟空間預檢、下載佇列與暫停／取消、單張 GPU 選擇、對話介面、開機自動執行。內建 Qwen4-35B-A3B 的大檔仍未做完整下載與推理驗證。

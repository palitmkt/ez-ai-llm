const keys = 'home home_intro installed_intro downloads_intro monitor_refresh monitor_unknown monitor_last monitor_failed monitor_read_only monitor_no_service monitor_exited monitor_unresponsive monitor_idle monitor_working ram_used ram_free ram_total gpu_load gpu_memory_used gpu_temperature slot_context busy_slots api_endpoint api_auth api_verified api_unverified api_unauthenticated service_details vision_input vision_available vision_unavailable reasoning_default temperature_default download_progress weights_progress delete_model delete_confirm delete_size delete_warning cancel delete_permanent deleting deleted delete_running delete_failed delete_shared'.split(' ');

const copy = {
  'zh-TW': [
    '首頁', '查看這台電腦的硬體與本機 llama.cpp 狀態。', '啟動、停止或刪除已下載的模型。', '選擇要下載的版本，並查看下載進度。', '立即更新', '無法取得', '最後更新', '暫時無法更新硬體資訊', '每 5 秒更新，只讀取狀態，不送出推理請求。', '從「本地模型」啟動後，這裡會顯示服務狀態。', '意外停止', 'API 未回應', '運作正常 · 閒置', '運作正常 · 處理中',
    '系統 RAM 已用', '系統 RAM 可用', '系統 RAM 總量', '使用率', '顯示記憶體（已用／總量）', '溫度', '每槽上下文', '忙碌／總槽位', 'API 網址', 'API 驗證', '金鑰驗證成功', '尚未確認金鑰驗證', '無需金鑰', '詳細資訊', '圖片輸入', '支援', '未啟用', '預設思考', '生成溫度',
    '下載進度', '模型檔案進度', '刪除版本', '永久刪除這個版本？', '模型檔案大小', '檔案不會放進資源回收筒。其他版本仍需要的檔案會保留。', '取消', '永久刪除', '正在刪除模型檔案…', '模型版本已刪除。', '請先停止這個版本，再刪除。', '無法完整刪除模型版本。請檢查檔案是否仍在使用。', '這個版本的模型檔案都與其他版本共用，不能單獨刪除。',
  ],
  'zh-CN': [
    '首页', '查看这台电脑的硬件与本机 llama.cpp 状态。', '启动、停止或删除已下载的模型。', '选择要下载的版本，并查看下载进度。', '立即更新', '无法获取', '最后更新', '暂时无法更新硬件信息', '每 5 秒更新，只读取状态，不发送推理请求。', '从“本地模型”启动后，这里会显示服务状态。', '意外停止', 'API 无响应', '运行正常 · 空闲', '运行正常 · 处理中',
    '系统 RAM 已用', '系统 RAM 可用', '系统 RAM 总量', '使用率', '显存（已用／总量）', '温度', '每槽上下文', '忙碌／总槽位', 'API 地址', 'API 验证', '密钥验证成功', '尚未确认密钥验证', '无需密钥', '详细信息', '图片输入', '支持', '未启用', '默认思考', '生成温度',
    '下载进度', '模型文件进度', '删除版本', '永久删除此版本？', '模型文件大小', '文件不会移到回收站。其他版本仍需要的文件会保留。', '取消', '永久删除', '正在删除模型文件…', '模型版本已删除。', '请先停止此版本，再删除。', '无法完整删除模型版本。请检查文件是否正在使用。', '此版本的模型文件都与其他版本共享，无法单独删除。',
  ],
  en: [
    'Home', 'See your hardware and the status of your local llama.cpp server.', 'Start, stop, or delete downloaded models.', 'Choose a version to download and track its progress.', 'Refresh now', 'Unavailable', 'Last updated', 'Hardware readings could not be refreshed', 'Refreshes every 5 seconds. Checks status only; makes no inference requests.', 'Start a model from Local models to see its server status here.', 'Stopped unexpectedly', 'API not responding', 'Healthy · Idle', 'Healthy · Processing',
    'System RAM used', 'System RAM available', 'System RAM total', 'Utilization', 'GPU memory (used / total)', 'Temperature', 'Context per slot', 'Busy / total slots', 'API address', 'API authentication', 'Key verified', 'Key not yet verified', 'No key required', 'Server details', 'Image input', 'Supported', 'Not enabled', 'Default reasoning', 'Sampling temperature',
    'Download progress', 'Model file progress', 'Delete version', 'Permanently delete this version?', 'Model file size', 'Files will not go to the Recycle Bin. Files needed by other versions will be kept.', 'Cancel', 'Delete permanently', 'Deleting model files…', 'Model version deleted.', 'Stop this version before deleting it.', 'Could not fully delete this version. Check whether its files are in use.', 'All model files for this version are shared with other versions, so it cannot be deleted on its own.',
  ],
  ja: [
    'ホーム', 'この PC のハードウェアと llama.cpp の状態を確認できます。', 'ダウンロード済みモデルを起動、停止、削除できます。', 'ダウンロードするバージョンを選び、進行状況を確認できます。', '今すぐ更新', '取得できません', '最終更新', 'ハードウェア情報を更新できませんでした', '5 秒ごとに更新します。状態の確認のみで、推論は実行しません。', 'ローカルモデルから起動すると、ここにサーバーの状態が表示されます。', '予期せず停止', 'API の応答なし', '正常 · 待機中', '正常 · 処理中',
    'システム RAM 使用中', 'システム RAM 使用可能', 'システム RAM 合計', '使用率', 'GPU メモリ（使用中 / 合計）', '温度', 'スロットごとのコンテキスト', '使用中 / 全スロット', 'API アドレス', 'API 認証', 'キー認証済み', 'キー認証は未確認', 'キー不要', 'サーバー詳細', '画像入力', '対応', '無効', '既定の思考設定', '生成時の温度',
    'ダウンロードの進行状況', 'モデルファイルの進行状況', 'バージョンを削除', 'このバージョンを完全に削除しますか？', 'モデルファイルのサイズ', 'ファイルはごみ箱に移動されません。他のバージョンに必要なファイルは残ります。', 'キャンセル', '完全に削除', 'モデルファイルを削除しています…', 'モデルバージョンを削除しました。', 'このバージョンを停止してから削除してください。', 'バージョンを完全に削除できませんでした。ファイルが使用中でないか確認してください。', 'すべてのモデルファイルが他のバージョンと共用されているため、単独では削除できません。',
  ],
  ko: [
    '홈', '이 PC의 하드웨어와 로컬 llama.cpp 상태를 확인합니다.', '다운로드한 모델을 실행, 중지, 삭제합니다.', '다운로드할 버전을 선택하고 진행 상태를 확인합니다.', '지금 새로 고침', '확인할 수 없음', '마지막 업데이트', '하드웨어 정보를 업데이트하지 못했습니다', '5초마다 상태만 확인하며 추론 요청을 보내지 않습니다.', '로컬 모델에서 실행하면 여기에 서버 상태가 표시됩니다.', '예기치 않게 중지됨', 'API 응답 없음', '정상 · 대기 중', '정상 · 처리 중',
    '시스템 RAM 사용 중', '시스템 RAM 사용 가능', '시스템 RAM 총량', '사용률', 'GPU 메모리(사용 중 / 전체)', '온도', '슬롯당 컨텍스트', '사용 중 / 전체 슬롯', 'API 주소', 'API 인증', '키 인증 완료', '키 인증 미확인', '키 필요 없음', '서버 세부 정보', '이미지 입력', '지원', '사용 안 함', '기본 추론 설정', '생성 온도',
    '다운로드 진행률', '모델 파일 진행률', '버전 삭제', '이 버전을 영구 삭제할까요?', '모델 파일 크기', '파일은 휴지통으로 이동하지 않습니다. 다른 버전에 필요한 파일은 유지됩니다.', '취소', '영구 삭제', '모델 파일을 삭제하는 중…', '모델 버전을 삭제했습니다.', '이 버전을 중지한 뒤 삭제하세요.', '버전을 완전히 삭제하지 못했습니다. 파일이 사용 중인지 확인하세요.', '모든 모델 파일을 다른 버전과 공유하므로 이 버전만 삭제할 수 없습니다.',
  ],
};

export const dashboardMessages = Object.fromEntries(Object.entries(copy).map(([locale, entries]) => [locale, Object.fromEntries(keys.map((key, i) => [key, entries[i]]))]));

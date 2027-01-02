# 檔案總管 FM（自製）1.8.0：給 IT 的說明

給公司 IT／資安看的。只寫查證過的事；還不知道的列在最後。只有一個版本，有安裝檔與免安裝版兩種。

## 1. 這是什麼

Windows 10、11（x64）的檔案總管替代品，Rust 寫的，有安裝檔（MSI）與免安裝版。介面有繁體中文和英文。四個執行檔：

| 檔案 | 做什麼 | 什麼時候跑 |
|---|---|---|
| `fm.exe` | 畫面與本機檔案操作 | 使用者開程式時 |
| `fm-dl.exe` | 下載引擎 | `fm.exe` 在使用下載功能時啟動 |
| `fm-net.exe` | 遠端連線引擎（SFTP、FTPS、FTP） | `fm.exe` 在使用遠端連線時啟動 |
| `fm-ai.exe` | 讓使用者的 AI 工具查看與處理檔案（命令列與 MCP） | 使用者自己的 AI 工具啟動；要先在程式裡開啟「AI 連線」（預設關閉） |

另外有使用者看的幾份（`docs\` 子資料夾：`使用說明.html`、英文版 `user-guide.html`、`THIRD-PARTY-LICENSES.html`），和給 AI 工具看的說明文件（`agent\` 子資料夾，英文版在 `agent\en\`）。這份說明也有英文版 `IT-notes-en.md`，放在發佈頁（免安裝版的 `docs\` 裡也有）。

`fm.exe` 有時會再開一個自己，做容易當掉或卡住的事。工作管理員裡會看到不只一個 `fm.exe`：

| 啟動參數 | 做什麼 | 什麼時候結束 |
|---|---|---|
| `--archive-worker` | 看壓縮檔內容、解壓縮、壓縮。壓縮檔是外來資料，所以跟畫面分開 | 每次操作啟動一個，做完就結束（紀錄上會看到短暫的起停）。主程式不在了或取消後沒停下來，最多再 20 秒強制結束 |
| `--preview-worker` | 預覽 PDF、Office、網頁。檔案是外來資料，所以跟畫面分開 | 每次預覽啟動一個，畫完就結束；換檔、關掉預覽或超過 10 秒就連同它開的行程一起結束（紀錄上會看到很多短暫的起停） |
| `--search-worker` | 搜尋檔案內容時解析 Word、Excel、PowerPoint、PDF。檔案是外來資料，所以跟畫面分開，有記憶體上限 | 最多同時兩個；一個檔案超過 10 秒（PDF 30 秒）就結束換新的，做 200 個也換新的；搜尋停掉就結束 |
| `--shell-menu-worker` | 右鍵「顯示其他選項」：載入**其他程式**公開的右鍵擴充 | 閒置 60 秒；執行過某一項時，至少再留 30 秒，對方開的視窗關掉才結束 |
| `--new-window` | 使用者按「開新視窗」或 `Ctrl+N` | 使用者關視窗時 |

### `--preview-worker` 要注意的地方

- PDF 與 Office 由程式裡的 Rust 套件解析，不啟動 Office、不執行巨集，電腦不用裝 Office。
- 網頁（html）用 Windows 內建的 WebView2 在看不見的視窗裡畫成圖，所以會看到 `msedgewebview2.exe` 被啟動。指令碼關閉；網頁要的資源只給同一個資料夾和子資料夾裡的圖片、樣式、字型（不讀上層、不跟隨連結、不下載只在雲端的檔案）；瀏覽器參數把代理指向不通的本機位址並讓主機名稱查不到，不連網路。沒有 WebView2 時顯示原始碼。
- 放在 Job Object 裡，整個 Job 有記憶體上限。

### `--shell-menu-worker` 要注意的地方

- 使用者把滑鼠移到「顯示其他選項」才啟動，一般右鍵不會。
- 用 Windows 公開的 Shell 介面（`IContextMenu`、`IExplorerCommand`）取得項目，跟 Windows 檔案總管用的是同一套。
- 這個行程裡會載入電腦上已安裝程式的 DLL（壓縮軟體、雲端硬碟、防毒等），端點防護可能看到不熟悉的模組載入。
- 程式本身不注入任何行程、不寫登錄檔、不連網路。載入進來的擴充與它們開的程式做什麼，由那些軟體決定。
- 放在 Job Object 裡，主程式結束它就跟著結束。

## 2. 裝在哪裡、安裝與移除

- 裝給目前使用者，**不需要系統管理員**：`%LOCALAPPDATA%\Programs\FileManagerFm\`。開始功能表與桌面各一個捷徑。
- 沒有自訂動作、不裝服務、不開機自動啟動。安裝包只寫 `HKCU\Software\FileManagerFm` 的三個安裝識別值（`Installed`、`AgentInstalled`、`DocsInstalled`）和介面語言 `Language`（`zh` 或 `en`），移除時一起刪，Windows Installer 自己的安裝紀錄除外。
- 因為裝在使用者的資料夾，使用者自己改得到這些檔案。佈署工具要以**使用者身分**執行安裝。

| 要做的事 | 指令（在使用者自己的工作階段） |
|---|---|
| 靜默安裝或升級 | `msiexec /i file-manager-fm-<版本>-x64.msi /qn` |
| 靜默移除 | `msiexec /x file-manager-fm-<版本>-x64.msi /qn` |
| 只解開看內容 | `msiexec /a file-manager-fm-<版本>-x64.msi TARGETDIR=C:\暫存 /qn` |

中文檔名的安裝檔把檔名換掉就好。

**介面語言**：靜默安裝可以加安裝參數 `FMLANG`，例如 `msiexec /i file-manager-fm-<版本>-x64.msi /qn FMLANG=en`（`zh` 繁體中文、`en` 英文）。沒給的話沿用以前選過的；沒選過就照 Windows 的顯示語言（任何中文是繁體中文，其他是英文）。互動安裝第一次會在第一個畫面問。使用者之後可以在程式的「說明 → 設定（Language）」改。

- 升級直接裝新版，不用先移除；裝舊版會被擋。
- 1.3.0 起程式開著也能升級：安裝時先把舊的執行檔移開再複製新的，不關使用者開著的程式，也不會自動重開機（`MSIRESTARTMANAGERCONTROL=DisableShutdown`、`REBOOT=ReallySuppress`）。安裝完成就到位，不用重開機。舊視窗全部關掉再開才用到新版；在那之前舊視窗可能顯示「請重新開啟檔案總管」。
- 1.1.1 升到 1.2.0 設定會留著。在 1.2.0 用過「精簡」檢視並存了設定後，改裝回 1.1.1 會讀不了設定檔：程式改用預設值，原檔改名保留（`settings.broken-….json`）。
- 移除只刪自己裝的檔與捷徑；`%LOCALAPPDATA%\FileManagerFm\`（設定、操作紀錄、檔名清單、「最近」清單）與認證管理員裡記住的密碼會留著。
- 1.1.0 以前另外發過裝在 `C:\Program Files\FileManagerFm\` 的安裝包，它的升級代碼不同，**裝這一版不會把它移除**；裝過的電腦要先移除舊的。

## 3. 會連到哪裡

| 程式 | 連線 |
|---|---|
| `fm.exe`（含三個工作行程，與預覽用的 WebView2） | 自己不連網際網路，預覽不連網路。使用者輸入、釘選、在路徑列打字自動完成、或在裡面做「含子資料夾」搜尋的 `\\伺服器\共用` 走 Windows 內建的 SMB |
| `fm-dl.exe` | 只連使用者貼上、拖進來、按提示帶入，或經使用者確認的 AI 要求的下載網址（http／https，含網站的轉址），用 Windows 的 WinHTTP，代理伺服器照 Windows 的設定。代理回 407、要求 Negotiate／NTLM 時，用目前登入的 Windows 身分回答**代理**（`WinHttpSetCredentials`，目標限定代理；網站回 401 不送任何身分）。要另外打帳號密碼的代理不支援。使用者可以替下載貼 Cookie 與其他標頭，只送給網址裡的那一台，只留在記憶體、不寫進檔案 |
| `fm-net.exe` | 只連使用者在「遠端連線」設定的主機。類型選「自動」且埠沒填時，會依序試該主機的 22、21、990；這一步不送帳號、密碼、金鑰。FTP／FTPS 是被動模式，另外連伺服器指定的資料埠。不在本機開任何埠等人連 |
| `fm-ai.exe` | 不連網路，只透過本機具名管道跟 `fm.exe` 講話。它回給 AI 工具的檔名（比對檔案時還有差異內容）與遠端連線的設定（名稱、類型、主機、埠、帳號名稱、登入方式、起始資料夾、有沒有連上；不含密碼與金鑰），那個 AI 工具通常會再送到它背後的模型服務 |

程式不自動更新、不回傳任何使用資料。1.7.0 沒有新增任何對外連線；使用者自訂指令啟動的程式做什麼，由那些程式決定。驗證 FTPS 憑證用 Windows 的憑證機制（`crypt32`）；Windows 不信任、但使用者看過指紋按「信任並連線」的憑證，之後改成比對那一張的指紋。右鍵「其他程式的項目」會不會連網，看那個程式。

## 4. 它會做的其他事

| 行為 | 說明 |
|---|---|
| 自訂右鍵指令 | 使用者自己在「設定」填的程式或腳本（`.exe`、`.com`、`.bat`、`.cmd`、`.ps1`），只在使用者從右鍵按下時啟動，一般權限（程式本身以系統管理員身分執行時也降回一般權限）。檔名只當參數。`.bat`、`.cmd` 經由 `cmd.exe`（參數照 Rust 標準函式庫的批次檔跳脫）；`.ps1` 有裝 PowerShell 7（`%ProgramFiles%\PowerShell\7\pwsh.exe`）就用它，沒有就用內建的 `powershell.exe`，都是 `-NoProfile -File`；不改、不繞過執行原則，被原則擋下時會顯示原因。預設沒有任何指令；AI 介面看不到、不能新增也不能執行批次檔放在網路分享上時，`cmd.exe` 的目前資料夾會是 Windows 目錄（跟檔案總管雙擊一樣）；傳給它的檔案是完整路徑。 |
| 讀資料夾、檔案、圖示、縮圖 | 使用者點到哪讀到哪，用使用者自己的權限。程式檔（exe）與捷徑顯示自己的圖示 |
| 指到別台電腦的圖示 | 瀏覽資料夾時，捷徑（`.lnk`）、`.url`、自訂資料夾圖示（`desktop.ini`）的圖示或目標在別台電腦時，不去讀，顯示一般圖示。捷徑檔本身放在同一台伺服器、用磁碟機代號掛的網路磁碟、側欄「網路位置」裡目前連著的伺服器照常讀。使用者自己按開啟時不變 |
| 丟資源回收筒 | 一批最多 50 個交給 Windows，一批丟完才寫操作紀錄；程式中途當掉時，紀錄最多可能少記 50 個（檔案在回收筒找得到） |
| 複製、搬移、改名、丟資源回收筒 | 只在使用者按下時做（或使用者開了「AI 連線」後，AI 做下面那幾類）。本機按刪除一律進資源回收筒；只有使用者在程式的「資源回收筒」那一頁按「永久刪除」或「清空」（或在那一頁按 Delete、Shift+Delete），或在側欄的「資源回收筒」按右鍵選「清空資源回收筒」，才會永久刪除本機的東西（先問）。遠端主機上的刪除救不回來，會先確認 |
| 資源回收筒 | 使用者點側欄的「資源回收筒」時，讀每顆本機硬碟、可移除磁碟與 RAM 磁碟上**目前使用者自己的** `$Recycle.Bin\<SID>` 裡的紀錄。還原是把項目改名放回原位置；永久刪除只處理使用者在這一頁選取的項目。清空（這一頁的按鈕與右鍵，或側欄右鍵的「清空資源回收筒」）會先重新讀一次回收筒，確認視窗寫的是重讀到的數量與大小，按確定後只刪這一次讀到的，包括被過濾或隱藏而沒顯示的；讀不到的磁碟不包含在內，視窗會說明。兩者都要使用者確認後才做。`fm-ai.exe` 拿不到這一頁的內容，也沒有這些動作 |
| 側欄資料夾樹 | 使用者展開磁碟、釘選或網路位置時才列下一層（只看資料夾），展開著的時候監看變動，收起就停 |
| 掃描本機磁碟的檔名 | **第一次用「整台電腦」搜尋，或 AI 工具第一次搜尋檔名（要使用者先開「AI 連線」）才開始**，讀所有本機固定磁碟（只有 NTFS、ReFS）的檔名、大小、日期（不讀內容）；先開始監看變動再掃描，之後持續監看。這是最容易被偵測規則注意到的行為 |
| 預覽檔案 | 使用者開著預覽窗格時，讀選到的那個檔案（圖片、文字、PDF、Office、網頁）。只在雲端的檔案不為了預覽下載 |
| 直接用正式名稱上傳 | 伺服器不准改名或刪除時（SFTP 自動判斷、FTP 改名被拒後記住、或使用者勾選），不寫暫存檔、直接寫目的檔；取代時直接蓋掉原檔，事前在視窗寫明 |
| 和別的程式互相拖檔案 | 用 Windows 的標準拖放（OLE）。拖出去：只有本機與網路位置資料夾、搜尋結果的項目，交出檔案路徑；建議的動作是複製，使用者按 Shift 且對方接受時是搬移，搬移由對方做（搜尋結果與「最近」只給複製）。拖進來或貼上：檔案清單，以及郵件附件這類「還不是檔案」的內容；後者（和放在暫存資料夾裡的來源）先寫進 `%TEMP%\.fm-extract-…` 再走一般複製流程。從暫存資料夾按 Shift 拖進來時，放到目的地並確認完整後，把原檔丟進資源回收筒（不永久刪除）；丟不掉的留在原處並在訊息裡說明。這個程式沒有關閉拖放的開關。還沒有用滑鼠實際與郵件軟體、瀏覽器互拖測過 |
| 含子資料夾搜尋、路徑自動完成 | 使用者操作時才列目錄（名稱、屬性、大小、日期），不讀檔案內容；含子資料夾搜尋不跟進 junction／symlink；不建立清單檔。只做本機與 `\\伺服器\共用` |
| 「最近」清單 | **預設開啟**：記最近開過的檔案與去過的資料夾各 50 筆（含網路位置與遠端資料夾的路徑）。存 `recent.dat`，用目前使用者的 DPAPI 加密（同一個使用者身分執行的其他程式理論上解得開）；`fm-ai.exe` 不回這一頁的內容。使用者可以在「最近」頁面關掉記錄、整個清除（清除前會再確認）；沒有公司層級的關閉設定 |
| 每個資料夾的檢視方式 | 只記使用者改過檢視、排序或分組的資料夾：路徑與設定值記在 `settings.json`（最多 500 筆，**沒有加密**）；改回預設或按「所有資料夾都用這個顯示方式」就拿掉；1.7.0 起也記勾選的欄位、順序與寬度。關掉或清除「最近」不影響這一份 |
| 連線網路磁碟機 | 使用者按側欄的「＋」時，叫出 Windows 自己的「連線網路磁碟機」視窗（`WNetConnectionDialog`）。磁碟代號、路徑、帳號密碼都在那個視窗裡，程式不經手、不記 |
| 中斷網路磁碟 | 使用者在側欄按「中斷連線」時做（`WNetCancelConnection2`） |
| 退出 USB 裝置與記憶卡 | 使用者按「退出」時做，不需要系統管理員。一般 USB 裝置請 Windows 移除那個裝置（`CM_Request_Device_EjectW`）；讀卡機裡的一張卡，開該磁碟區（`\\.\X:`）鎖住、卸下、退出媒體（`FSCTL_LOCK_VOLUME`、`FSCTL_DISMOUNT_VOLUME`、`IOCTL_STORAGE_EJECT_MEDIA`）。為了判斷能不能退出，會查磁碟代號背後是哪一顆裝置（`SetupDi…`、`IOCTL_STORAGE_QUERY_PROPERTY`、`IOCTL_STORAGE_GET_DEVICE_NUMBER`）。這條路徑沒有用實體裝置完整測過 |
| 磁碟資訊（1.7.1） | 打開「本機」時，用一般權限、只讀：查磁碟格式（`GetVolumeInformationW`）、磁碟代號在哪一顆實體硬碟（`\\.\X:` 與 `\\.\PhysicalDriveN` 以存取權 0 開啟，`IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`、`IOCTL_STORAGE_QUERY_PROPERTY`、`IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`）。預覽窗格開著並選到磁碟時，才用 WMI 讀 `ROOT\Microsoft\Windows\Storage` 的 `MSFT_PhysicalDisk` 健康狀態。不讀序號、不寫任何東西，網路磁碟不查硬體 |
| 讀捷徑指向哪裡 | 使用者開啟 `.lnk` 時，用 Windows 的 `IShellLink` 讀目標；目標不在原位時請 Windows 找一下（`Resolve`，不顯示畫面、不改寫捷徑），最多等幾秒。指向 `\\伺服器` 的捷徑會連到那台 |
| 「新增」選單的文件類型 | 第一次打開選單時，只讀登錄檔（`ShellNew`）得知這台電腦登記的類型；範本只讀本機路徑、64 MB 以內 |
| 開啟檔案 | 交給 Windows 用預設程式開（`ShellExecuteEx`） |
| 開終端機 | 使用者按「在終端機開啟」時啟動 Windows 終端機，沒有的話啟動 Windows PowerShell |
| 遠端終端機（1.7.2） | 使用者在 SFTP 分頁按「在終端機開啟」時，啟動 Windows 內建的 `%SystemRoot%\System32\OpenSSH\ssh.exe`（裝了 Windows 終端機就在它裡面）。參數只有埠、帳號、主機、金鑰檔路徑（用金鑰檔的連線）與「換到該資料夾」的指令；不帶密碼。主機身分由 `ssh` 自己確認、記在 `%USERPROFILE%\.ssh\known_hosts` |
| 遠端預覽（1.7.2） | 預覽窗格開著時，`fm-net.exe` 用遠端連線（閒置收掉的話用記住的密碼、金鑰或 ssh-agent 接回，不跳視窗詢問）讀選到的圖片（20 MB 以內，更大的要按按鈕，最多 256 MB）或文字檔開頭 256 KB，只放在記憶體、不寫檔；不連其他主機 |
| 遠端同機複製、子資料夾搜尋、資料夾大小（1.8.0） | 使用者按下時才做，由 `fm-net.exe` 透過已設定的遠端連線進行，不連其他主機。複製：先在目的資料夾寫 `名稱.<短雜湊>.fmpart`，大小核對過才改成正式名稱；主機支援 SFTP `copy-data` 就由主機自己複製，否則讀進這台的記憶體再寫回主機，不在本機硬碟留檔。搜尋與算大小只列目錄，不讀檔案內容 |
| 以系統管理員身分執行 | 使用者按下時才做，由 Windows 跳 UAC 詢問；`.bat`、`.cmd` 經由 `cmd.exe`。程式本身平常不提高權限（`asInvoker`） |
| 掛載 ISO | 用 Windows 內建的虛擬光碟功能，唯讀 |
| 解壓縮、壓縮 | 程式自己做。要壓成 RAR 時，呼叫使用者已安裝的 WinRAR（沒裝就沒有這個選項） |
| 設成桌布、建立捷徑、傳送到 | 使用者按下時做。設成桌布會改目前使用者的桌布 |
| 找重複、比較、圖片、編碼、分割合併 | 只處理使用者選的檔案；產生新檔，不改原檔 |
| Git 狀態 | 只讀 `.git`，不執行 git 與任何 hook |
| 讀寫剪貼簿 | 使用者按複製、剪下、貼上時（下載提示見下面）；貼上時剪貼簿裡是郵件附件這類內容，也照上面「互相拖檔案」的做法寫出來 |
| 記住密碼 | 只有遠端連線、使用者勾「記住密碼」才存進 Windows 認證管理員（名稱 `FileManagerFm:net:…`）。壓縮檔密碼不存 |
| 下載的來源標記 | 下載完成的檔案加 `Zone.Identifier` 資料流（只記到主機名稱）。目的磁碟存不了資料流（FAT32、exFAT）時照樣完成下載、不帶標記，該筆下載的說明會寫。1.5.2 起，遠端連線（SFTP、FTPS、FTP）下載的程式、指令檔、安裝檔與捷徑（依最後存成的副檔名）也加標記，1.7.1 起壓縮檔與光碟、磁碟映像（含分割檔）也加；只寫 `ZoneId=3`，不寫主機、帳號與路徑；文件、圖片等其他檔案與遠端檔案「編輯」的暫存副本不加；存不了資料流的磁碟照樣存檔、不另外提醒 |
| 安全提示（1.5.2） | 只提示，不擋不刪、沒有設定開關：名稱旁標出偽裝成文件的程式與捷徑、左右反轉字元；捷徑預覽列出目標與參數（只讀捷徑檔，不連線）；FTP 與匿名連線標「未加密」「匿名」；壓縮檔項目想寫到目的地外時多一句提醒；正在看的本機資料夾有大量檔名變成陌生副檔名時顯示一列提示（轉成常見格式不算；只比對清單上的檔名，不讀內容、不送出任何東西） |
| 讀 SSH 的檔案與 ssh-agent | `fm-net.exe` 唯讀 `%USERPROFILE%\.ssh\known_hosts`（只用來告訴使用者這把主機金鑰以前看過）；連線設定選金鑰檔時讀使用者指定的那個檔；選「ssh-agent」登入時連 Windows 的 `\\.\pipe\openssh-ssh-agent` |
| 列舉行程 | `fm-ai.exe` 連不到檔案總管的管道時，才列一次行程清單，找同一個使用者的 `fm.exe`，用來回答「沒開」還是「AI 連線沒打開」。只讀行程名稱與擁有者。1.6.0 起 `fm.exe` 另外為了找工作管理員 TM 列一次行程（見下一列） |
| 找工作管理員 TM（1.6.0） | 開視窗與視窗回到前面時在背景找一次，最多每 30 秒一次：列舉同一個使用者、同一個登入工作階段裡執行中的 `tm.exe`；沒有就看安裝資料夾 `%LOCALAPPDATA%\Programs\TaskManagerTm\tm.exe`。讀檔案的版本資訊，產品名稱是「工作管理員 TM」且版本 1.3.0 以上才算。不連網路、不寫登錄檔、不寫檔。找到了，「被占用」的訊息旁才有按鈕；按下去用參數 `--select-process <行程編號> <建立時間>` 啟動 `tm.exe`，由 TM 選好那個程式；`fm.exe` 不結束任何程式 |
| `fm.exe --select <完整路徑>`（1.6.0） | 給 TM 的「打開所在資料夾」用（任何本機程式也能呼叫）：開那個資料夾並**選取**項目，不開啟、不執行任何東西。格式不是磁碟機或網路共用開頭的完整路徑就丟掉。已經有開著的視窗（同一份設定資料夾）時用 Windows 視窗訊息（`WM_COPYDATA`）轉交給最近使用的那個，不開網路埠 |
| 讀登錄檔 | 只讀：Windows 版本、資源回收筒設定、WinRAR 裝在哪、套件式程式公開的右鍵項目、「新增」的文件類型 |
| 前景視窗 | 介面程式庫在把自己的視窗帶到前面時，會用 `SendInput` 模擬一次 Alt 鍵的按下與放開；右鍵「其他程式的項目」會用 `AllowSetForegroundWindow`／`SetForegroundWindow` 讓對方的視窗出得來 |
| AI 連線 | 預設關閉。開了以後，本機檔案：AI 工具在使用者允許的資料夾裡可以查看、解壓縮、壓縮、轉檔、分割合併、掛載 ISO；不能執行，改名、搬移、丟回收筒與下載網址只能「提議」，使用者在視窗按確定才做（這兩類預設關閉）。遠端伺服器：可以新增連線，用使用者存的遠端連線列出、下載、上傳新的檔案（直接做，工作列看得到、可取消）；改名、刪除、搬移、覆蓋每次跳視窗，使用者按確定才做。密碼不經過 AI，金鑰檔路徑與主機指紋不給 AI。「允許的資料夾」只管本機路徑：使用者存的遠端連線清單（名稱、主機、埠、帳號）AI 查得到，不受它限制。使用者可以分別開關六類（下表；前四類預設開，後兩類預設關）；每個連線另有「AI 可以用」與「AI 只能用這個資料夾底下」，沒開放的連線不列給 AI。1.6.0 起多 `space`、`overview`（只看允許資料夾裡的大小、類型、最大與最近改過的檔案；不讀內容）、`undo_list`／`undo`（只能復原 AI 自己做、還能復原的本機動作，使用者按確定才做）、`propose_plan`（最多 20 步的計畫，使用者在表上按確定才依序做，可取消個別步驟，失敗就停；遠端刪除與覆蓋不收，寫進「啟動」資料夾的步驟在同一張表寫明登入時自動執行與完整位置，按確定只允許列出的檔案；按確定之後狀況跟表上不同（檔案被改過、多了表上沒寫的同名、遠端已經有同名的）就停下來問，不自己覆蓋或改名；每一步自己的開關仍要開著）。1.5.2 起，AI 第一次用某個連線上傳，或 1 分鐘內上傳 20 個檔案以上（同一連線 10 分鐘內最多一次），下方顯示提醒，視窗不在前面時另發 Windows 通知；只是告知，不擋上傳。這些是使用者自己的設定，沒有公司層級的鎖定。AI 看不到資源回收筒那一頁，也不能永久刪除本機的東西。下面三項是 1.4.3 加的，再下面兩項是 1.5.0 加的；寫進「啟動」資料夾前先問也是 1.5.0 起 |
| AI 新增的連線 | AI 用 `remote_add` 新增的連線，第一次使用（連線之前）跳視窗顯示主機、埠、帳號與類型，使用者按「允許」才連；使用者自己新增的與以前就有的不受影響 |
| AI 不能寫進的位置 | 目前使用者與所有使用者的「啟動」資料夾：AI 要寫進去（含下面列的各種動作）時每次都跳視窗，列出檔案與完整位置並提醒會在登入時自動執行，使用者按「允許這一次」才寫（預設取消、0.8 秒防誤按、10 分鐘沒回應當沒同意），允許只限那一次列出的檔案，寫入前再比對一次真正位置；下載進去只用視窗上列的檔名，寫入時被占用就不寫；沒有系統管理員權限寫不進所有使用者那一個時回失敗，不提權；搬走或改名它、把裡面的東西搬出或丟掉、解壓縮到別處但項目會跑進去，一律拒絕。下面這些不管有沒有在允許的資料夾裡都不能寫進：程式實際使用的設定資料夾、`%LOCALAPPDATA%\Programs\` 與程式自己所在的資料夾（解析捷徑、junction、短檔名之後比對，壓縮檔裡的項目逐一比對）。讀取與使用者自己的操作不受影響 |
| AI 確認視窗防誤按 | 出現後 0.8 秒內的點擊與按鍵不算（視窗在前景才計時）；兩個視窗之間間隔 1 秒 |
| AI 提出改名、搬移、刪除與下載 | `propose_rename`、`propose_move`、`propose_trash`、`download_url`：不直接做，跳視窗列出每一項（下載寫網址、主機、檔名、位置），預設按鈕是取消，按確定才做；一次最多 500 項；十分鐘沒回答當作沒同意。刪除只到資源回收筒。下載網址不能帶帳號密碼 |
| AI 動作紀錄 | `ai-log.jsonl`，一行一筆：時間、工具、對象、結果、有沒有經使用者確認。不寫密碼、金鑰路徑、檔案內容、錯誤訊息；下載只寫主機、檔名與存放位置，不寫網址後面的參數。超過 1 MB 丟最舊的。使用者可在「AI 連線」視窗開啟或清除。1.6.0 起多五個欄位：`at_ms`（Unix 毫秒時間）、`task`（AI 給的共用編號，1～40 個英數字、`-`、`_`，只用來分組）、`undone`（復原的那一筆寫被復原那一筆的時間）、`undone_plan` 與 `undone_step`（只復原整個計畫的一步時：計畫那一行的時間與第幾步）。**工作管理員 TM 1.3.0 以上會唯讀讀取這個檔案**，列在它的時間軸（裡面有工具名、對象路徑或主機、結果、時間）；TM 不改、不清、不上傳這個檔案；TM 的出事存證會另抄那一刻前後 2 分鐘的項目。在 FM 按「清除紀錄」後 TM 時間軸看不到；已進存證的要在 TM 清除存證 |
| 清單的拍攝日期、圖片尺寸、影片長度（1.7.0） | 使用者勾了欄位或照它排序時，在 `fm.exe` 背景用 Windows 內建元件（WIC、屬性系統；屬性系統可能載入這台電腦裝的屬性處理常式）讀檔案的中繼資料，不解影像；沒下載的雲端檔案與遠端連線的檔案不讀；不寫檔 |
| 搜尋檔案內容 | 使用者把範圍選「檔案內容」時，讀目前資料夾和子資料夾裡的文字檔、Office 檔與 PDF（超過 64 MB 的文字檔、超過 256 MB 的 Office 檔與 PDF、二進位檔、沒下載的雲端檔案不讀），Office 與 PDF 在 `--search-worker` 工作行程裡解析，只取裡面的文字、不做文字辨識；不建索引、不寫檔 |
| 批次改名取拍攝時間 | 使用者用「拍攝時間」加日期時，讀所選照片的 EXIF |
| 暫存籃 | 只記位置，存 `shelf.dat`（加密方式同「最近」清單），程式全部關掉就不算 |
| 遠端檔案「編輯」 | 下載一份副本到設定資料夾的 `edit\`（只給目前使用者），用預設程式開（指令檔用記事本；程式檔不提供）；存檔後使用者按「上傳」才傳回去。沒改過的副本關程式時刪掉 |
| 下載定時、完成通知、不睡眠 | 有定時時要程式開著才會啟動；下載中用 `SetThreadExecutionState` 要求不自動睡眠（螢幕可關）；完成時用系統匣圖示發一則 Windows 通知（約 8 秒後拿掉圖示，尊重專注模式） |
| 下載剪貼簿提示 | 視窗在最前面時看剪貼簿是不是一個像檔案的網址，只提示一次，內容不記、不寫出去（可在下載設定關掉） |

**「AI 連線」的六個開關對應的工具**

| 視窗上的開關 | 工具 |
|---|---|
| 看本機檔案 | `state`（1.6.0 起也回各磁碟可用與總容量）、`list`、`search`、`open`、`archive_list`、`hash`、`compare`、`duplicates`、`git_status`、`who_locks`、`space`、`overview`、`undo_list` |
| 在本機新增檔案 | `extract`、`compress`、`image`、`encode`、`split`、`join`、`mount`、`unmount` |
| 從遠端下載 | `remote_list`、`remote_download`、`remote_sites` |
| 上傳與修改遠端 | `remote_upload`、`remote_rename`、`remote_delete`、`remote_move`、`remote_add`、`remote_sites` |
| 提出改名、搬移、刪除 | `propose_rename`、`propose_move`、`propose_trash`、`undo`、`propose_plan` |
| 要求下載網址 | `download_url` |

`remote_sites` 兩個遠端開關有一個開著就能用。`job` 看它查的那件工作是哪個工具開的；那一類關掉後，還沒做完的工作會停下來，也不給結果。

執行檔匯入的系統 DLL 只從 `System32` 載入（`DependentLoadFlags=0x800`）。1.5.2 起，四個執行檔啟動時另外呼叫 `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)`，之後用名稱載入的 DLL（含延後載入）只找 `System32`，以及載入的元件自己用 `AddDllDirectory` 指定的資料夾；程式自己的資料夾、目前資料夾和 `PATH` 都不找，放在程式旁邊的同名 DLL 不會被載入。四個執行檔自己不會加資料夾；帶完整路徑的載入（右鍵的其他程式元件、WebView2）不受影響。1.5.1 以前只有前一項，免安裝版旁邊的部分同名 DLL 仍可能被載入。

程式本身：不注入別的程式、不裝鍵盤掛鉤、不載入驅動、不直接讀磁碟磁區、不加殼、不混淆、不改檔案關聯。

**會啟動的子行程**

| 由誰啟動 | 啟動什麼 | 什麼時候 |
|---|---|---|
| `fm.exe` | `fm-dl.exe`、`fm-net.exe`（同一個資料夾，用標準輸入輸出溝通） | 用到下載、遠端連線時 |
| `fm.exe` | `fm.exe`（上面第 1 節的四種參數） | 同上表 |
| `fm.exe --preview-worker` | Windows 的 WebView2（`msedgewebview2.exe`） | 預覽網頁 |
| `fm.exe` | Windows 終端機 `wt.exe`，沒有的話 `powershell.exe -NoExit` | 使用者按「在終端機開啟」 |
| `fm.exe` | Windows 內建的 `%SystemRoot%\System32\OpenSSH\ssh.exe`（裝了 Windows 終端機就經由 `wt.exe`；沒有就經由 `cmd.exe`，連線失敗時視窗停住） | 使用者在 SFTP 分頁按「在終端機開啟」 |
| `fm.exe` | 使用者開的檔案與程式（`ShellExecuteEx`，含「以系統管理員身分執行」） | 使用者按下時 |
| `fm.exe --archive-worker` | 使用者電腦上的 `Rar.exe` | 使用者要壓成 RAR |
| `fm.exe --shell-menu-worker` | 其他程式的右鍵擴充自己啟動的東西 | 使用者執行那一項 |

`fm-dl.exe`、`fm-net.exe`、`fm-ai.exe` 不啟動別的程式。

**具名管道與具名鎖**

| 名稱 | 誰 | 做什麼 |
|---|---|---|
| `\\.\pipe\FileManager.AI.<使用者 SID>` | `fm.exe` 開、`fm-ai.exe` 連 | 「AI 連線」開著時才有；權限只給目前使用者、不收遠端連入，`fm-ai.exe` 連上後會核對服務端行程的擁有者 |
| `Global\FileManager.AI.<使用者 SID>`（mutex） | `fm.exe` | 分辨是不是另一個視窗已經在服務 |
| `Local\FM.Iso.…`（mutex） | `fm.exe` | 兩個視窗不同時掛載、退出同一個 ISO |
| `Local\fm-preview-web-0`～`7`（mutex） | `fm.exe` | 多個視窗分開使用、清理網頁預覽的 `webview2\<編號>\` 暫存資料夾 |
| `\\.\pipe\openssh-ssh-agent` | `fm-net.exe` 連 | 只有連線設定選 ssh-agent 登入時 |

`fm-dl.exe`、`fm-net.exe` 跟 `fm.exe` 之間用標準輸入輸出，不開管道。

**寫入的位置**

自己的資料都在 `%LOCALAPPDATA%\FileManagerFm\`：

| 檔案或資料夾 | 內容 |
|---|---|
| `settings.json`、`sites.json`、`settings.lock`、`sites.lock` | 設定（含視窗位置、每個資料夾的檢視方式與路徑）、遠端連線清單（存檔時有短暫的 `*.tmp`；讀不懂的舊檔另存成 `*.broken-….json`） |
| `recent.dat`、`recent.lock`（存檔時有短暫的 `recent.dat.<編號>.tmp`） | 「最近」清單，DPAPI 加密；按「清除」就刪掉 `recent.dat` |
| `shelf.dat`、`shelf.lock`、`shelf.alive` | 暫存籃（DPAPI 加密） |
| `edit\` | 遠端檔案「編輯」的副本與紀錄（沒有密碼） |
| `space\` | 1.7.0 起。AI 查空間的紀錄，一次一個檔：資料夾路徑、各子資料夾的大小與檔案數、時間（沒有檔名與內容，**沒有加密**），供下次比較。每個資料夾最多 5 筆、合計最多 50 MB；「AI 連線」視窗可以清除 |
| `ai-log.jsonl` | AI 動作紀錄（上限 1 MB）；工作管理員 TM 1.3.0 以上唯讀讀取 |
| `own-changes\` | 1.5.2 起。每個視窗一個小檔，寫它正在改、剛改完（約 65 秒內）哪些資料夾，讓其他視窗不把自己人的改名當成可疑改名。裡面有資料夾路徑；那個視窗沒有進行中、也沒有剛做完的動作時（最後一個動作做完約 1 分鐘後）就刪除；正常關閉程式時刪除；當掉或停電留下的，下次啟動、或其他視窗要讀取時清掉 |
| `journal\` | 檔案操作紀錄（清理沒做完的暫存項目用） |
| `net\journal\` | `fm-net.exe` 把舊檔丟回收筒時的操作紀錄 |
| `net-resume.json`、`net-resume.lock`、`net-resume.<編號>.new` | 遠端傳輸的續傳紀錄 |
| `net-busy\` | 傳輸中佔住目的地的小旗標檔，關閉就自動刪除 |
| `index\`（`names.fmi`、`names.tmp`、`writer.lock`） | 整台電腦搜尋的檔名清單 |
| `downloads.json`、`downloads.json.tmp`、`downloads.lock`、`downloads.bad<N>.json` | 下載清單（含未完成下載的網址；Cookie 與標頭不寫） |
| `webview2\<編號>\` | 預覽網頁時 WebView2 的暫存資料；用完就刪，沒清到的下次開程式時清 |

另外，按「說明 → 這一版更新了什麼」時，會在使用者的暫存資料夾（`%TEMP%`）寫一個 `fm-whats-new.html`，用來讓瀏覽器直接跳到手冊的那一段。接收從別的程式拖進來或貼上的郵件附件時，`%TEMP%` 底下會有 `.fm-extract-…` 資料夾，做完就刪；放到遠端資料夾上傳的，和中途當掉的，下次開程式時清。

使用者的資料夾裡，作業進行中會出現的暫存項目（做完就改名或刪掉；中斷時可能留下）：

| 名稱 | 哪個功能 |
|---|---|
| `.fm-extract-…` 資料夾（裡面有 `.fm-part-…`） | 解壓縮 |
| `.fm-compress-….tmp` | 壓縮 |
| `.fm-….tmp` | 圖片、編碼、分割合併 |
| `名稱.fmdl`、`名稱.fmdl.json` | 下載（下完就改名或刪掉） |
| `名稱.<短碼>.fmpart`（本機與遠端主機上）、`名稱.fmold<N>`（遠端主機上取代舊檔時） | 遠端傳輸 |

其他寫入都是使用者（或開了「AI 連線」的 AI 工具）要求的結果：複製、搬移、解壓縮、轉檔、下載、上傳、建立捷徑等。`fm-ai.exe` 自己不寫任何檔案。

**支援的壓縮格式**

| 動作 | 格式 |
|---|---|
| 看內容、解壓縮 | ZIP、7z、RAR、TAR、TAR.GZ（TGZ）、TAR.BZ2、TAR.XZ、TAR.ZST、GZ、BZ2、XZ、ZST、ISO（UDF 2.50 這類解不開，改用掛載） |
| 壓縮 | ZIP、7z、TAR.GZ；RAR 要電腦裝了 WinRAR |

**查匯入表時會看到的函式**（挑端點防護常看的；完整清單以執行檔的匯入表為準）：

| 函式 | 為什麼有 |
|---|---|
| `RegCreateKeyEx`、`RegSetValueEx`（`fm.exe`） | 介面程式庫的系統通知功能帶進來的；下載完成通知另外用 `Shell_NotifyIcon` |
| `SetThreadExecutionState`（`fm-dl.exe`） | 下載中要求不自動睡眠 |
| `Shell_NotifyIcon`（`fm.exe`） | 下載完成的 Windows 通知 |
| `RegGetValue`、`RegOpenKeyEx`、`RegEnumKeyEx` | 只讀，見上表「讀登錄檔」（`fm-net.exe` 裡的是回收筒設定） |
| `CreateProcess`（`fm.exe`） | 啟動旁邊的 `fm-dl.exe`、`fm-net.exe`、自己的工作行程、終端機 |
| `CreateProcess`、`CreateJobObject`（`fm-net.exe`） | 跟 `fm.exe` 共用的檔案操作程式碼帶進來的；`fm-net.exe` 不啟動別的程式 |
| `ShellExecute`（`fm.exe`） | 用預設程式開啟檔案、以系統管理員身分執行 |
| `CreateJobObject`、`AssignProcessToJobObject`、`TerminateJobObject`、`TerminateProcess` | 管自己開的工作行程（限制記憶體、跟著主程式結束）；`TerminateProcess` 也是執行階段程式庫帶的 |
| `CreateToolhelp32Snapshot`、`Process32First`、`Process32Next`（`fm-ai.exe`） | 見上表「列舉行程」 |
| `GetNamedPipeServerProcessId`、`WaitNamedPipe`、`ConnectNamedPipe` | AI 連線的本機管道 |
| `EnumProcesses`、`ProcessIdToSessionId`、`GetFileVersionInfo`、`VerQueryValue`（`fm.exe`） | 找工作管理員 TM，見上表 |
| `EnumWindows`、`GetProp`／`SetProp`、`SetWindowSubclass`、`SendMessageTimeout`（`fm.exe`） | `--select` 轉交給開著的視窗 |
| `CreateMutex` | 上面的具名鎖；另有執行階段程式庫帶的 |
| `RmStartSession`、`RmGetList`（`fm.exe`） | 「誰占用這個檔案」（Windows 重新啟動管理員，只查詢） |
| `DeviceIoControl` | 退出 ISO 前鎖住並卸下光碟區、退出記憶卡、讀磁碟資訊；`fm-dl.exe` 把多條連線下載的暫存檔設成稀疏檔（`FSCTL_SET_SPARSE`） |
| `CM_Request_Device_EjectW`、`CM_Get_Parent`、`SetupDi…`（`fm.exe`） | 退出 USB 裝置，見上表 |
| `GetFileInformationByHandleEx`（`fm-dl.exe`） | 看暫存檔實際占多少磁碟空間 |
| `ReadDirectoryChangesW`、`SHChangeNotifyRegister` | 監看資料夾變動與磁碟插拔 |
| `SetFileInformationByHandle` | 對已核對過身分的檔案改名、刪除自己的暫存檔 |
| `SendInput`、`GetKeyState`、`GetKeyboardState`、`SetForegroundWindow`、`AllowSetForegroundWindow` | 鍵盤輸入與視窗切換，見上表「前景視窗」。沒有 `SetWindowsHookEx`、`GetAsyncKeyState` |
| `GetClipboardData`、`SetClipboardData` | 複製、剪下、貼上 |
| `LoadLibrary`、`GetProcAddress`、`IsDebuggerPresent` | 介面與執行階段程式庫帶的一般用法 |
| `WinHttp…`（`fm-dl.exe`） | 下載；含回答代理驗證的 `WinHttpQueryAuthSchemes`、`WinHttpSetCredentials` |
| `MultiByteToWideChar`（`fm-dl.exe`） | 解伺服器給的非 UTF-8 檔名 |
| `Cert…`（`fm-net.exe`） | 驗證 FTPS 憑證 |
| `connect`、`bind`、`listen`、`accept`、`getaddrinfo`（`fm-net.exe`） | 網路程式庫帶的；這個程式只主動連出去 |
| `CredRead`、`CredWrite`、`CredDelete` | `fm-net.exe` 存取記住的密碼；`fm.exe` 裡的是介面程式庫帶進來的 |
| `NetShareEnum`、`WNet…` | 列出使用者自己開的網路磁碟與共用資料夾；查路徑是不是在網路磁碟上；`WNetConnectionDialog` 是「連線網路磁碟機」視窗 |
| `RegisterDragDrop`、`RevokeDragDrop`、`SHDoDragDrop`、`SHCreateDataObject`、`OleGetClipboard`、`StgCreateDocfile`（`fm.exe`） | 和別的程式互相拖檔案、貼上郵件附件 |
| `CryptProtectData`、`CryptUnprotectData`（`fm.exe`） | 只用來加密、解密自己的 `recent.dat`；不讀其他程式存的資料 |
| `CreateNamedPipe`、`OpenProcess`、`OpenProcessToken` | AI 連線的本機管道與對方身分檢查（`fm-ai.exe` 也用 `OpenProcess` 看行程擁有者） |
| `AttachVirtualDisk`、`DetachVirtualDisk` | 掛載與退出 ISO |

## 5. 核對雜湊

每次發佈附 `SHA256SUMS.txt`：安裝檔與免安裝版的 SHA-256。目前**沒有簽章**，Windows 可能顯示「不明的發行者」。收到檔案先核對：

`Get-FileHash -LiteralPath .\file-manager-fm-1.8.0-x64.msi | Format-List`

中文檔名的安裝檔改用 `Get-FileHash -LiteralPath .\檔案總管FM-1.8.0-x64.msi | Format-List`。

比對的依據是 GitHub 發佈頁的 `SHA256SUMS.txt`（裡面的檔名是 `file-manager-fm-<版本>-x64.msi`）；中文檔名的 `檔案總管FM-<版本>-x64.msi` 只是名字不同，比對同一串。

1.4.2 起，GitHub 發佈頁上的安裝檔與免安裝版是 GitHub 的機器從公開的原始碼編譯的，附有來源證明（build provenance attestation）。裝好 GitHub CLI 並登入後可以核對（四個執行檔也可以同樣核對）：

`gh attestation verify .\file-manager-fm-1.8.0-x64.msi --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners`

它證明檔案從哪裡來，不是數位簽章，也不代表程式沒有問題。

換版本雜湊就會變，要重新核對。清單放在 Releases 頁上那一版。

1.5.0 新增一個第三方套件 `regex`（批次改名的規則運算式；MIT／Apache-2.0）。原始碼與相依套件版本都鎖定，可以提供給 IT 看。第三方套件都是寬鬆授權（MIT、Apache-2.0、BSD、Zlib 等），另有一個小套件 `option-ext` 是 MPL-2.0，沒有修改它；沒有 GPL／AGPL。判斷舊壓縮檔檔名編碼用的字頻表，出處與授權在原始碼 `crates\fm-archive\src\data\NOTICE.md`（jieba：MIT；OpenCC：Apache-2.0）。

## 6. 被防毒或端點防護擋下時

1. 停用，回報版本、雜湊、偵測名稱、時間。不改名、不換位置、不換寫法去繞。
2. **試用期**要放行時：只對測試群組、只放行這一版的雜湊。不放行整個資料夾，不關閉偵測。
3. **穩定後**：用公司的程式碼簽章憑證簽，改成依憑證放行。

不能保證不會誤判。

## 7. 測試機要看的（一週）

- 一般瀏覽、複製、改名、復原。
- 第一次用「整台電腦」搜尋，看防護軟體有沒有反應。
- 右鍵「顯示其他選項」，看防護軟體有沒有反應。
- 解壓縮、壓縮、掛載 ISO 各一次。
- 開公司常用的網路磁碟；網路斷線時不會卡住。
- 從郵件軟體拖或貼一個附件進資料夾、把檔案拖到郵件軟體，看防護軟體與資料外洩防護有沒有反應。
- 下載、遠端連線、AI 連線各用一次（公司不允許的項目要另外用防火牆或政策擋，程式沒有公司統一關閉的開關）。
- 遠端桌面下的顯示與注音輸入。
- 過關：一週內沒有偵測紀錄。

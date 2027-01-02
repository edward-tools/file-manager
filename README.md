# 檔案總管 FM

[![ci](https://github.com/edward-tools/file-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/edward-tools/file-manager/actions/workflows/ci.yml)

自己做的 Windows 檔案總管，用 Rust 寫（畫面用 [GPUI](https://github.com/zed-industries/zed)）。

[English](README.en.md)

![主畫面](docs/images/main.png)

## 能做什麼

- **繁體中文和英文介面**：安裝時選，之後在「說明 → 設定（Language）」隨時可以換；免安裝版第一次打開會問。
- **分頁與雙欄**、拖放、復原、整台電腦檔名搜尋；直接打字就跳到那個檔名。關掉的分頁找得回來，Ctrl+P 快速前往，Ctrl+Shift+P 打字找功能。雙欄可以同步瀏覽。
- **清單欄位**：建立日期、拍攝日期、圖片尺寸、影片長度，可拖曳換順序；Ctrl＋滾輪換檢視大小。
- **自訂右鍵指令**：用自己的程式或腳本處理選到的檔案。
- **搜尋檔案內容**：文字檔、Word、Excel、PowerPoint 和 PDF 裡面寫的字（PDF 寫第幾頁；掃描成圖片的找不到）。
- **整理檔案**：批次改名（加日期、規則運算式、整批編輯、常用組合）、找最大的檔案、暫存籃。
- **複製與傳輸可暫停**，寫進同一顆磁碟的複製會排隊。
- **側欄資料夾樹**：磁碟、釘選、網路位置可以直接展開下一層。
- **磁碟一眼看完**：「本機」頁列出使用比例、可用與總共、格式、硬碟型號；選一顆按空白鍵，看接法與健康狀態。
- **資源回收筒**：在程式裡看、還原、永久刪除、清空（這兩個都會先問）。
- **滑鼠框選與分組**：四種檢視都能拉框；依名稱、日期、類型、大小分組；改過顯示方式的資料夾會記住。
- **跟別的程式互相拖檔案**，也能把郵件附件拖進來或貼上（還沒用滑鼠實際與郵件軟體、瀏覽器試過）。
- **找得快**：含子資料夾搜尋與篩選、打路徑自動完成、側欄「最近」（可清除、可關掉）。
- **連線網路磁碟機**：側欄一顆按鈕，用 Windows 自己的視窗。
- **退出隨身碟、外接硬碟、記憶卡**：側欄按右鍵。
- **預覽**：圖片、文字、Markdown、CSV、PDF、Word、Excel、PowerPoint（含舊的 .doc、.xls、.ppt）與網頁，不用裝 Office。
- **安全提示**：偽裝成文件的程式與捷徑、捷徑指到哪裡、未加密與匿名的連線、AI 大量上傳、資料夾被大量改名時提醒你。只提示，不擋也不鎖，不能代替防毒。
- **遠端連線**：SFTP、FTPS、FTP，類型可以自動判斷；斷線可以接著傳（不准改名的伺服器除外）；遠端檔案可以直接編輯，存檔後按「上傳」傳回去。遠端的圖片和文字直接預覽；SFTP 的資料夾可以直接開終端機。同一台主機裡可以直接複製，也能搜尋子資料夾、計算資料夾大小。
- **下載**：多條連線、暫停與接續、定時、下載完解壓、限速、一次多個網址、貼 Cookie 下載要登入的檔案。
- **壓縮與解壓**、掛載 ISO。
- **小工具**：找重複檔案、比較資料夾與文字、圖片轉檔、文字編碼、分割與合併、Git 狀態、誰占用檔案。
- **跟工作管理員 TM 互相跳轉**（TM 1.3.0 以上）：檔案被占用時直接到 TM 看是誰；TM 也能打開所在資料夾並選好檔案。
- **給 AI 工具用的本機介面**（命令列與 MCP）：預設關閉。看下面「[AI 可以做到哪些事](#ai-可以做到哪些事)」。能做哪幾類可以分開勾。打開後，本機檔案只能用你允許的資料夾；你存的遠端連線也能用，遠端的改名、刪除、搬移、覆蓋，每次都要你在視窗按確定；AI 新增的連線第一次使用也會先問。程式的設定與安裝位置，AI 不能寫入；要寫進 Windows 的「啟動」資料夾會先問你。

![雙欄與遠端連線](docs/images/remote-dual.png)

## 速度

在同一台電腦實測（Ryzen AI Max+ 395、NVMe 固態硬碟、Windows 11，C、D 槽共 234 萬個檔案和資料夾），數字會隨電腦不同。

**在 C、D 兩個槽找檔名有「報告」的檔案**

| | 時間 | 條件 |
|---|---|---|
| 檔案總管 FM | 0.0128 秒 | 清單已建立，多次的中位數 |
| Windows 內建的搜尋 | 1,540 秒（約 26 分鐘） | 只量一次，當時電腦同時在編譯程式 |

內建的那次用 `search-ms` 搜尋，索引是 Windows 預設的範圍：`C:\Users` 有索引，`AppData`、`C:\Windows` 和 D 槽沒有。電腦閒著時，或只搜有索引的資料夾，沒有另外量；兩邊找到的結果也沒有逐一比對。

**檔案總管 FM 的其他數字**

| | |
|---|---|
| 搜所有 PDF（`*.pdf`） | 約 0.03 秒 |
| 新增、改名、刪除後多久搜得到 | 約 1 秒 |
| 第一次建立清單 | 約 42 秒；之後開程式約 0.2 秒就能搜 |

隨機抽 200 個檔案核對，全部搜得到。清單約多用 200 MB 記憶體。只搜本機的固定磁碟（NTFS、ReFS），搜的是檔名；要找檔案裡的字，用資料夾裡的「檔案內容」搜尋。

**壓縮與解壓**（三次取中位數，對照 Windows 內建的 `tar.exe`）

| | 檔案總管 FM | `tar.exe` |
|---|---|---|
| 5 GB 大檔壓成 ZIP | 65 秒 | 131 秒 |
| 1 萬個小檔壓成 ZIP | 0.29 秒 | 1.0 秒 |
| 5 GB 的 ZIP 解開 | 11.3 秒 | 9.8 秒 |
| 1 萬個小檔的 ZIP 解開 | 2.8 秒 | 1.9 秒 |

壓縮比較快；這兩組解壓都比 `tar.exe` 慢。

程式不會自己連外：沒有更新檢查、沒有回報資料。會連線的只有你自己用的功能（下載、遠端連線、開網路位置）。

## AI 可以做到哪些事

`fm-ai.exe` 讓 Claude Code、Codex、Antigravity 這類 AI 工具，經由你正在用的檔案總管查看與處理檔案、操作遠端連線。預設關閉；在程式裡打開「AI 連線」才有，而且檔案總管要開著。本機檔案只看得到你允許的資料夾。

你可以直接這樣說：

- 「把我選的檔案壓成 zip」「幫我解壓縮這個」
- 「這兩個資料夾差在哪？」「這裡有沒有重複的檔案？」
- 「把這些圖片轉成 jpg、寬度縮到 1200」「這個文字檔是亂碼，幫我轉成 UTF-8」
- 「連到公司的 SFTP，把這個資料夾傳上去」「從 FTP 把昨天的報表抓下來」
- 「這個檔案為什麼刪不掉？」
- 「我的硬碟快滿了，什麼占最多？」
- 「把下載的照片收進新資料夾、壓縮、上傳到 NAS，先列計畫給我看」
- 「把剛剛整理的那些還原」

### MCP 工具

MCP 是讓 AI 直接呼叫程式功能的標準接法。

| 工具 | 做什麼 |
|---|---|
| `state`、`list`、`search`、`open` | 你目前開的資料夾與選取的檔案、列出資料夾、用檔名找檔案、切換到某個位置 |
| `archive_list`、`extract`、`compress` | 看壓縮檔內容、解壓縮、壓縮 |
| `mount`、`unmount` | 掛載、退出 ISO |
| `hash`、`compare`、`duplicates` | 算 SHA-256、比對兩個檔案或兩個資料夾、找重複檔案 |
| `image`、`encode` | 圖片轉檔、縮放、旋轉；文字編碼與換行轉換 |
| `split`、`join` | 分割、合併大檔 |
| `git_status`、`who_locks` | Git 分支與改動；哪些程式開著這個檔案 |
| `remote_sites`、`remote_add`、`remote_list` | 看、新增遠端連線（SFTP、FTPS、FTP）；列出遠端資料夾 |
| `remote_download`、`remote_upload` | 下載、上傳 |
| `remote_rename`、`remote_delete`、`remote_move` | 遠端改名、永久刪除、搬移 |
| `propose_rename`、`propose_move`、`propose_trash` | 提議本機改名、搬移、丟回收筒（你按確定才做，預設關） |
| `download_url` | 要求下載一個網址（你按確定才做，預設關） |
| `space`、`overview` | 什麼占掉空間；資料夾總覽 |
| `propose_plan` | 好幾步列成一張表，你按一次確定才依序做（預設關） |
| `undo_list`、`undo` | 列出並復原 AI 自己做的事（復原要你按確定，預設關） |
| `job` | 查或取消還沒做完的工作；可以等做完再回 |

- 遠端的改名、刪除、搬移、覆蓋，每次都會跳視窗，你按下去才做。列出資料夾、下載、上傳新檔不會另外問（第一次連線時還是可能問密碼，或請你確認主機身分）。
- 沒有允許任何資料夾時，AI 看不到本機檔案，但遠端連線還是能用；要完全停用就把「AI 連線」關掉。
- 本機檔案的改名、搬移、刪除只能「提議」，你在視窗按確定才做，刪除只到資源回收筒；解壓縮、壓縮要求取代時會直接取代，不跳視窗，舊檔丟進資源回收筒（回收筒快滿時會先問）。
- 密碼不經過 AI：需要時由檔案總管的視窗問你。
- AI 新增的連線，第一次使用（連線之前）會跳視窗讓你確認。
- AI 不能寫進檔案總管的設定資料夾、`%LOCALAPPDATA%\Programs\` 與程式所在的資料夾；要寫進 Windows 的「啟動」資料夾會先跳視窗問你。
- AI 的確認視窗出現後 0.8 秒內的點擊和按鍵不算，避免誤按。
- 「AI 連線」視窗裡可以分開開關六類：看本機檔案、在本機新增檔案、從遠端下載、上傳與修改遠端、提出改名搬移刪除、要求下載網址（後兩類預設關）。每個遠端連線還能設定給不給 AI 用、只能用哪個資料夾底下。對應的工具見 [agent/AGENT-GUIDE.md](agent/AGENT-GUIDE.md)。
- AI 看不到資源回收筒那一頁。
- AI 做過的事記在這台電腦（不記檔案內容、密碼、網址後面的參數），可在「AI 連線」視窗開啟或清除；裝了工作管理員 TM 1.3.0 以上時，它會唯讀讀取這份紀錄列在時間軸上。
- MCP 另有兩個現成問法：硬碟滿了、檔案刪不掉。

檔名、路徑（比對檔案時還有差異的內容）與遠端連線的主機和帳號名稱，會交給你接的 AI 工具，用雲端模型的話，可能會送到它的服務。只開放可以給它看的資料夾。

### 範例

回覆的說法依你用的 AI 而不同，檔名與數字只是示範。

**處理你正在看的東西**

> 你：把我選的檔案壓成 zip。
>
> AI：（`state` 看你選了什麼 → `compress`）壓好了，3 個檔案，在 D:\work\backup.zip。

**比對兩個資料夾**

> 你：D:\work\a 跟 D:\work\b 差在哪？
>
> AI：（`compare`）a 多一個 old.txt，其他 41 個的大小與修改時間都相符。要連內容一起比嗎？

**整理圖片**

> 你：把這個資料夾的照片轉成 jpg，寬度縮到 1200。
>
> AI：（`list` → `image`）12 張都轉好了，新檔放在原檔旁邊，原檔沒動。

**傳到伺服器**

> 你：把 D:\work\site 傳到「公司網站」的 /www。
>
> AI：（`remote_sites` → `remote_upload`）檔案總管在問密碼，請在那個視窗輸入。
>
> AI：（`job`）18 個檔案都傳好了，沒有略過或失敗的。

**刪掉遠端的舊檔**

> 你：把「公司網站」上的 /www/old 刪掉。
>
> AI：（`remote_delete`）檔案總管跳出確認視窗，列出 12 個檔案、2 個資料夾，永久刪除不能復原，請你確認。
>
> （你按「永久刪除」）
>
> AI：（`job`）已經刪除。

**新增一個連線**

> 你：幫我加一台 FTP，主機 ftp.example.com，帳號 amy。
>
> AI：（`remote_add`）加好了，類型設成自動判斷。第一次連線時檔案總管會問你密碼。

**沒有 MCP，用命令列**

```powershell
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$fm = "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe"
& $fm state
& $fm compress 'D:\work\backup.zip' 'D:\work\report-2026.txt' 'D:\work\quotes'
& $fm compare 'D:\work\a' 'D:\work\b'
& $fm remote-list 'NAS' '/home/amy'
```

回覆是一行 JSON；做不到時有 `error.code` 與中文說明（指令打錯則是印出用法）。沒有開放的會回 `not_allowed`，訊息會說是哪一項（資料夾、「AI 連線」的勾選，或那個遠端連線）、在哪裡打開。

### 接上去

先正常打開檔案總管（不要加 `--demo`），打開「AI 連線」，加入要開放的資料夾。

MCP（以 Claude Code 為例，在 PowerShell 執行）：

```powershell
claude mcp add --scope user fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp
```

上面是用安裝檔裝好的位置。免安裝版換成你解壓縮的位置；自己編譯的換成 `target\release\fm-ai.exe` 的完整路徑，用這一行查：`(Resolve-Path .\target\release\fm-ai.exe).Path`。`fm-ai` 沒有加進 `PATH`，都要用完整路徑。Codex、Antigravity 的做法在 [agent/安裝到AI工具.md](agent/安裝到AI工具.md)。

**技能檔（skill）** [agent/SKILL.md](agent/SKILL.md) 讓 AI 知道什麼時候該用、結果怎麼讀；沒有接 MCP 時，它也會教 AI 改用命令列，例如 `& $fm search '報表'`。每個工具的參數、輸出與錯誤代碼在 [agent/AGENT-GUIDE.md](agent/AGENT-GUIDE.md)。

## 安裝

1. 到 [Releases](https://github.com/edward-tools/file-manager/releases) 下載 `.msi`。
2. 用發佈頁上的 SHA-256 核對檔案，一樣才往下裝（想確認檔案是哪裡編出來的，看下面「[怎麼驗證安裝檔](#怎麼驗證安裝檔)」）（使用說明裡寫的中文檔名「檔案總管FM-…」是同一個檔案）：

   ```
   Get-FileHash -LiteralPath .\file-manager-fm-1.8.0-x64.msi
   ```

3. 點兩下安裝。支援 Windows 10、11（x64），只裝給目前的使用者，不需要系統管理員。

不想安裝就下載 `-portable.zip`，整個資料夾解壓縮後執行 `fm.exe`。請解壓縮到自己的一個資料夾裡（直接放在「下載」裡，AI 就不能存檔到整個「下載」）。設定一樣存在 `%LOCALAPPDATA%\FileManagerFm\`。

安裝檔**沒有數位簽章**，所以 Windows 可能顯示「已保護您的電腦」。

用法在[使用說明](docs/安裝與使用說明.html)（下載後用瀏覽器打開；裝好後在程式裡按 F1 也看得到）。給 IT 看的說明在 [docs/給IT的說明.md](docs/給IT的說明.md)（[英文版](docs/IT-notes-en.md)）。

## 怎麼驗證安裝檔

從 1.4.2 起，發佈頁上的 `.msi` 與 `-portable.zip` 是 GitHub 的機器從這裡的原始碼編譯的，並附有「來源證明」。裝好 [GitHub CLI](https://cli.github.com/)、用 `gh auth login` 登入後，在下載的資料夾開 PowerShell（把 `1.8.0` 換成你下載的版本）：

```powershell
gh attestation verify .\file-manager-fm-1.8.0-x64.msi --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners
```

顯示驗證成功，代表這個檔案是這個專案的發佈流程從標籤 `v1.8.0` 的原始碼編出來的，之後沒有被改過。失敗就不要安裝。

裝好（或解開）後的四個程式 `fm.exe`、`fm-ai.exe`、`fm-dl.exe`、`fm-net.exe` 也有來源證明，可以直接核對，例如：

```powershell
gh attestation verify "$env:LOCALAPPDATA\Programs\FileManagerFm\fm.exe" --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners
```

它證明的是「檔案從哪裡來」，不代表程式沒有問題，也不是 Windows 的數位簽章，所以安裝時仍可能顯示「已保護您的電腦」。

不想裝 GitHub CLI，可以只核對 SHA-256（跟同一頁的 `SHA256SUMS.txt` 比對，只能確認下載過程沒有壞掉，不能證明檔案從哪裡來）：

```powershell
Get-FileHash .\file-manager-fm-1.8.0-x64.msi
```

## How to verify a download

Starting with 1.4.2, the `.msi` and `-portable.zip` on the Releases page are built from the source in this repository on GitHub's own machines, and come with a build provenance attestation. Install the [GitHub CLI](https://cli.github.com/), sign in with `gh auth login`, then run this in PowerShell from your download folder (replace `1.8.0` with the version you downloaded):

```powershell
gh attestation verify .\file-manager-fm-1.8.0-x64.msi --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners
```

A successful check means this project's release workflow built that exact file from the source at tag `v1.8.0`, and it has not been changed since. If the check fails, do not install it.

The four programs inside (`fm.exe`, `fm-ai.exe`, `fm-dl.exe`, `fm-net.exe`) are attested too, so you can also check an installed or unzipped copy, for example:

```powershell
gh attestation verify "$env:LOCALAPPDATA\Programs\FileManagerFm\fm.exe" --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners
```

It proves where the file came from. It does not prove the program is free of problems, and it is not a Windows code signature, so Windows may still warn you when you run the installer.

Without the GitHub CLI you can compare the SHA-256 with `SHA256SUMS.txt` on the same page (this only shows that the download is not damaged, not where the file came from):

```powershell
Get-FileHash .\file-manager-fm-1.8.0-x64.msi
```

## 自己編譯

需要 Windows x64、Rust（`x86_64-pc-windows-msvc`）與 Visual Studio Build Tools 的 C++ 工具。

```
cargo build --release --locked
target\release\fm.exe --demo
```

`--demo` 用示範資料（含示範的遠端連線），不讀寫真的檔案與主機。

| crate | 是什麼 |
|---|---|
| `fm-core` | 規則與狀態，不呼叫 Windows |
| `fm-win` | Windows 層；會改檔案的呼叫只在 `src/ops` |
| `fm-app` | 畫面，產出 `fm.exe` |
| `fm-index` | 整台電腦檔名清單的資料結構與查詢 |
| `fm-dl` | 下載引擎 `fm-dl.exe` |
| `fm-net` | 遠端連線引擎 `fm-net.exe` |
| `fm-archive` | 壓縮與解壓，跑在獨立的行程 |
| `fm-preview` | PDF 與 Office 預覽，跑在獨立的行程 |
| `fm-tools` | 找重複、比較、圖片、編碼、分割合併、Git 狀態 |
| `fm-ai` | 給 AI 工具的介面 `fm-ai.exe`（命令列與 MCP） |

測試：

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

標 `#[ignore]` 的測試要另外準備環境。連真伺服器的那幾組需要 Docker，在 Git Bash 跑（容器只綁本機，帳密每次新建、放在 `target\`）：

```
bash crates/fm-net/tests/docker/up.sh
cargo test -p fm-net --release --test sftp_real -- --ignored --test-threads=1
bash crates/fm-net/tests/docker/down.sh
```

打包：

```
powershell -File tools\build-release.ps1
```

輸出在 `target\release-out\`。MSI 由 `tools\mkmsi\` 產生，不需要另外裝打包工具。打包要在至少有一筆提交的 git 專案裡跑。套件授權頁用 `pwsh tools\licenses.ps1` 重產（需要 Python），手冊用 `tools\manual-shots.ps1` 與 `tools\manual-build.py`（需要 Python 與 Pillow）。

## 更新內容

每一版改了什麼在 [CHANGELOG.md](CHANGELOG.md)。

## 授權

[MIT](LICENSE)。用到的開放原始碼套件與授權全文在 [docs/THIRD-PARTY-LICENSES.html](docs/THIRD-PARTY-LICENSES.html)。測試資料與字頻資料的來源寫在各自資料夾的 `來源.md`、`NOTICE.md`。

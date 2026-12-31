# 把檔案總管接到 AI 工具

AI 工具接上之後，本機檔案：可以知道你目前開的資料夾與選取的檔案、在你允許的資料夾裡找檔名、讓檔案總管切到某個位置、看壓縮檔內容、解壓縮、壓縮、掛載與退出 ISO、算 SHA-256、比對兩個檔案或兩個資料夾、找重複檔案、圖片轉檔縮放旋轉、文字編碼轉換、分割與合併、看 Git 狀態、查誰占用檔案；改名、搬移、丟資源回收筒只能「提議」，下載網址也是「要求」，復原 AI 做過的事與整個計畫也一樣，你在檔案總管按「確定」才做（這兩類預設關閉）；不能執行程式。遠端伺服器（你的 SFTP、FTP 連線）：可以新增連線、列出資料夾、下載到允許的資料夾、上傳（伺服器不准改名或刪除時，可以設成直接用正式名稱上傳）；要改名、刪除、搬移或覆蓋時，檔案總管每一次都會跳視窗問你，按「改名」「永久刪除」「搬移」「覆蓋」才做。它做的事會列在檔案總管的工作列（標著「AI 要求」），你可以取消。要密碼、確認新主機時是檔案總管問你，密碼不會交給 AI。

注意：檔名（比對檔案時還有差異的內容），以及遠端連線的設定（名稱、類型、主機、埠、帳號名稱、登入方式、起始資料夾、有沒有連上；不含密碼與金鑰），會送進 AI 工具，它通常會再送到背後的模型服務。只開放可以給它看的資料夾。

## 先在檔案總管打開

1. 切到要開放的資料夾（「本機」不是資料夾，不能加）。
2. 按工具列的「AI 連線」按鈕。
3. 「讓 AI 連線」選「開啟」。
4. 按「加入目前資料夾」，資料夾出現在清單裡才算加好。清單是空的，AI 看不到任何本機檔案；遠端連線還是能用。要完全停用，請選「關閉」。

用 AI 工具時檔案總管要開著。

本說明另有英文版：`agent\install-for-ai-tools.md`（英文的技能檔與 Agent 說明在 `agent\en\`）。

打開以後還可以分別開關下面六類（前四類預設開，後兩類預設關）：

| 視窗上的開關 | 工具 |
|---|---|
| 看本機檔案 | `state`、`list`、`search`、`open`、`archive_list`、`hash`、`compare`、`duplicates`、`git_status`、`who_locks`、`space`、`overview`、`undo_list` |
| 在本機新增檔案 | `extract`、`compress`、`image`、`encode`、`split`、`join`、`mount`、`unmount` |
| 從遠端下載 | `remote_list`、`remote_download`、`remote_sites` |
| 上傳與修改遠端 | `remote_upload`、`remote_rename`、`remote_delete`、`remote_move`、`remote_add`、`remote_sites` |
| 提出改名、搬移、刪除 | `propose_rename`、`propose_move`、`propose_trash`、`undo`、`propose_plan` |
| 要求下載網址 | `download_url` |

`remote_sites` 兩個遠端開關有一個開著就能用。`job` 看它查的那件工作是哪個工具開的；那一類關掉後，還沒做完的工作會停下來，也不給結果。

每個遠端連線的編輯視窗另有「AI 可以用」與「AI 只能用這個資料夾底下」（留空＝不限）。

## 兩種接法

- **MCP**：建議。AI 直接看到全部工具。
- **技能檔**（`SKILL.md`）：讓 AI 知道什麼時候該用，沒有接 MCP 時改跑命令列。可以跟 MCP 一起裝。

技能檔同一份放兩個地方就夠：`%USERPROFILE%\.claude\skills\`（Claude Code）與 `%USERPROFILE%\.agents\skills\`（Codex、Antigravity）。下面的設定檔都由你自己改，檔案總管與 `fm-ai` 不會替你改。

安裝位置是 `%LOCALAPPDATA%\Programs\FileManagerFm\`，附的說明在它底下的 `agent\`。下面的指令都在 PowerShell 執行；PowerShell 會先把 `$env:LOCALAPPDATA` 換成完整路徑，工具存下來的就是完整路徑。免安裝版把路徑換成你解壓縮的資料夾裡的 `fm-ai.exe`（`agent\` 也在那個資料夾裡）。

如果要自己編輯設定檔，**不要寫 `%LOCALAPPDATA%` 或 `$env:`**，要填完整路徑。用這一行查：

```powershell
(Get-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe").FullName
```

（Claude Code 的 `.mcp.json` 支援 `${LOCALAPPDATA}` 這種寫法；Codex 與 Antigravity 的官方文件沒有說會展開，所以一律填完整路徑。）

## Claude Code

接上（在任何資料夾都能用）：

```powershell
claude mcp add --scope user fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp
```

拿掉：`claude mcp remove fm --scope user`

技能檔放在 `%USERPROFILE%\.claude\skills\file-manager-fm\SKILL.md`：

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.claude\skills\file-manager-fm"
Copy-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\agent\SKILL.md" "$env:USERPROFILE\.claude\skills\file-manager-fm\"
```

拿掉就刪掉 `file-manager-fm` 資料夾。

## Codex

接上：

```powershell
codex mcp add fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp
```

拿掉：`codex mcp remove fm`

手動設定是在 `%USERPROFILE%\.codex\config.toml` 加上（路徑用單引號，反斜線才不用重寫）：

```toml
[mcp_servers.fm]
command = '完整路徑\fm-ai.exe'
args = ["mcp"]
```

技能檔放在 `%USERPROFILE%\.agents\skills\file-manager-fm\SKILL.md`：

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.agents\skills\file-manager-fm"
Copy-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\agent\SKILL.md" "$env:USERPROFILE\.agents\skills\file-manager-fm\"
```

Codex CLI 0.176.0 起，技能清單預設只給模型名稱、不給說明。要讓它依說明自動使用，在 `%USERPROFILE%\.codex\config.toml` 加上這段後重新啟動 Codex（已經有 `[features]` 就只加那一行）：

```toml
[features]
omit_skill_descriptions = false
```

不改也可以，直接跟它說「用 file-manager-fm 技能」。

Codex 的沙盒可能讓命令列連不到檔案總管（回 `not_running`），請用 MCP。

## Antigravity（agy）

接上：

```powershell
agy mcp add fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp
```

拿掉：`agy mcp remove fm`

手動設定是在 `%USERPROFILE%\.gemini\config\mcp_config.json` 的 `mcpServers` 裡加上（JSON 的反斜線要寫兩個）：

```json
{
  "mcpServers": {
    "fm": {
      "command": "C:\\完整路徑\\fm-ai.exe",
      "args": ["mcp"]
    }
  }
}
```

技能檔跟 Codex 同一個位置（`%USERPROFILE%\.agents\skills\file-manager-fm\`），上面複製過就不用再做。

不想每次按同意，或要用 `agy -p` 這種不能互動的跑法，在 `%USERPROFILE%\.gemini\antigravity-cli\settings.json` 的 `permissions.allow` 加上 `mcp(fm/*)`（`fm` 是上面接的時候取的名稱）：

```json
{
  "permissions": {
    "allow": ["mcp(fm/*)"]
  }
}
```

之後 AI 新增連線、下載、上傳新檔不會再問；改名、刪除、搬移、覆蓋、提議的改名搬移刪除與下載網址、復原、整個計畫仍會跳視窗，AI 新增的連線第一次使用、第一次連線要密碼或確認主機時也會。

檔案裡已經有別的內容時，只加這一條。不能互動時，需要同意的動作會被拒絕而結束代碼仍是 0，要看回覆內容與錯誤輸出。

## 其他支援 MCP 的工具

加一個用標準輸入輸出（stdio）的 MCP 伺服器：

- 名稱：`fm`
- 指令：`fm-ai.exe` 的完整路徑
- 參數：`mcp`

不支援 MCP、但能跑指令的工具：把下面這行（PowerShell）印出的說明給它。

```powershell
[Console]::OutputEncoding = [Text.Encoding]::UTF8; & "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" guide
```

## 全部關掉

在檔案總管的「AI 連線」選「關閉」，任何 AI 工具就都連不到了。

## 依據

上面的寫法依照各家官方文件（2026-12）：

- MCP 規格：`modelcontextprotocol.io/specification/2026-07-28`（較舊的用戶端用 `2025-11-25`、`2025-06-18` 也可以）
- Claude Code：`code.claude.com/docs/en/mcp`、`code.claude.com/docs/en/skills`
- Codex：`learn.chatgpt.com/docs/extend/mcp`、`learn.chatgpt.com/docs/build-skills`
- Antigravity：`antigravity.google/docs/mcp`、`antigravity.google/docs/skills`、`antigravity.google/docs/permissions`

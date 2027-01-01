# 安裝與使用說明（docs）用的截圖：示範資料，只截 fm.exe 自己的視窗（PrintWindow），截完就關。
# 用法：pwsh tools/manual-shots.ps1 [-Lang zh|en] [名稱 ...]；步驟在 manual-shots.json。
# 原始 PNG 不進版本控制：中文在 target/manual-shots，英文在 target/manual-shots/en。
# 英文：示範資料的路徑、連線名稱與打的字照下面的對照表換掉；步驟裡的 "en" 物件蓋掉同名欄位（座標不同的圖）。
[CmdletBinding(PositionalBinding = $false)]
param([ValidateSet('zh', 'en')][string]$Lang = 'zh', [Parameter(ValueFromRemainingArguments)][string[]]$Only)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\fm.exe'
$en = $Lang -eq 'en'
$out = Join-Path $root $(if ($en) { 'target\manual-shots\en' } else { 'target\manual-shots' })
# 中文 → 英文（示範模式的名字照 crates/fm-app/src/demo/words.rs）。長的排前面。
$words = [ordered]@{
    '示範文件' = 'Sample documents'; '驗證碼主機' = 'Code server'; '憑證主機' = 'Cert server'; '連不上的主機' = 'Silent server'
    '備份機（FTPS）' = 'Backup box (FTPS)'; '辦公室主機' = 'Office server'; '家裡 NAS' = 'Home NAS'; '新主機' = 'New server'
    '舊主機' = 'Old server'; '報表上傳' = 'Report upload'; '舊系統匯出' = 'Legacy export'
    '預算 2027.xlsx' = 'Budget 2027.xlsx'; 'M1-唯讀版規格.md' = 'M1 read-only spec.md'; '密碼abc' = 'passwordabc'
    '動作測試' = 'Action tests'; '目的地' = 'Destination'; '工具示範' = 'Tools demo'; '左邊' = 'Left'; '右邊' = 'Right'
    '壓縮示範' = 'Archive demo'; '安全示範' = 'Safety demo'; '專案' = 'Projects'; '網站' = 'Storefront'; '相片' = 'Photos'
    '縮小圖片' = 'Resize pictures'; '整理這個資料夾' = 'Tidy this folder'; '簡報' = 'Slides'; '提案' = 'Deck'; '報告' = 'report'
}
function T([string]$text) {
    if ($en) { foreach ($key in $words.Keys) { $text = $text.Replace($key, $words[$key]) } }
    $text
}
New-Item -ItemType Directory -Force $out | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class Shot {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll", EntryPoint="PostMessageW")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint type);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
  [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
"@
[void][Shot]::SetProcessDpiAwarenessContext([IntPtr](-4))
. (Join-Path $PSScriptRoot 'shot-dpi.ps1')
# 視窗開起來不拿焦點，不蓋到使用者正在看的畫面。
$env:FM_QUIET_WINDOW = '1'

function Send-Key($window, [int]$vk, [bool]$extended) {
    $scan = [Shot]::MapVirtualKey($vk, 0)
    [long]$down = 1 -bor ([long]$scan -shl 16)
    if ($extended) { $down = $down -bor (1L -shl 24) }
    [void][Shot]::PostMessage($window, 0x100, [IntPtr]$vk, [IntPtr]$down)
    [void][Shot]::PostMessage($window, 0x101, [IntPtr]$vk, [IntPtr]($down -bor 0xC0000000L))
    Start-Sleep -Milliseconds 60
}

# Ctrl 組合鍵：只改自己和那個視窗共用的鍵盤狀態，不送系統層的按鍵。
function Send-Ctrl($window, [int]$vk) {
    $processId = 0
    $target = [Shot]::GetWindowThreadProcessId($window, [ref]$processId)
    $mine = [Shot]::GetCurrentThreadId()
    [void][Shot]::AttachThreadInput($mine, $target, $true)
    $before = New-Object byte[] 256
    [void][Shot]::GetKeyboardState($before)
    $held = $before.Clone(); $held[0x11] = 0x80; $held[0xA2] = 0x80
    [void][Shot]::SetKeyboardState($held)
    Send-Key $window $vk $false
    Start-Sleep -Milliseconds 300
    [void][Shot]::SetKeyboardState($before)
    [void][Shot]::AttachThreadInput($mine, $target, $false)
}

# 座標是邏輯像素（視窗內容的左上角起算）。
function Send-Click($window, [double]$x, [double]$y, [switch]$Right) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    [long]$at = ([int]($x * $scale)) -bor ([long][int]($y * $scale) -shl 16)
    $down, $up, $button = if ($Right) { 0x204, 0x205, 2 } else { 0x201, 0x202, 1 }
    [void][Shot]::PostMessage($window, 0x200, [IntPtr]0, [IntPtr]$at)
    Start-Sleep -Milliseconds 120
    [void][Shot]::PostMessage($window, $down, [IntPtr]$button, [IntPtr]$at)
    [void][Shot]::PostMessage($window, $up, [IntPtr]0, [IntPtr]$at)
    Start-Sleep -Milliseconds 400
}

function Send-Text($window, [string]$text) {
    foreach ($c in $text.ToCharArray()) { [void][Shot]::PostMessage($window, 0x102, [IntPtr][int]$c, [IntPtr]1) }
    Start-Sleep -Milliseconds 300
}

function Send-CtrlShift($window, [int]$vk) {
    $processId = 0
    $target = [Shot]::GetWindowThreadProcessId($window, [ref]$processId)
    $mine = [Shot]::GetCurrentThreadId()
    [void][Shot]::AttachThreadInput($mine, $target, $true)
    $before = New-Object byte[] 256
    [void][Shot]::GetKeyboardState($before)
    $held = $before.Clone(); foreach ($k in 0x11, 0xA2, 0x10, 0xA0) { $held[$k] = 0x80 }
    [void][Shot]::SetKeyboardState($held)
    Send-Key $window $vk $false
    Start-Sleep -Milliseconds 300
    [void][Shot]::SetKeyboardState($before)
    [void][Shot]::AttachThreadInput($mine, $target, $false)
}

function Get-At($window, [double]$x, [double]$y) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    [IntPtr]([long]([int]($x * $scale)) -bor ([long][int]($y * $scale) -shl 16))
}

function Send-Hover($window, [double]$x, [double]$y) {
    [void][Shot]::PostMessage($window, 0x200, [IntPtr]0, (Get-At $window $x $y))
    Start-Sleep -Milliseconds 400
}

# 按住左鍵拖過去、不放開（截游標旁那句話）。
function Send-Drag($window, [double]$x1, [double]$y1, [double]$x2, [double]$y2) {
    Send-Hover $window $x1 $y1
    [void][Shot]::PostMessage($window, 0x201, [IntPtr]1, (Get-At $window $x1 $y1))
    Start-Sleep -Milliseconds 150
    foreach ($step in 1..4) {
        [void][Shot]::PostMessage($window, 0x200, [IntPtr]1, (Get-At $window ($x1 + ($x2 - $x1) * $step / 4) ($y1 + ($y2 - $y1) * $step / 4)))
        Start-Sleep -Milliseconds 150
    }
}

# 放開拖著的東西。
function Send-Drop($window, [double]$x, [double]$y) {
    [void][Shot]::PostMessage($window, 0x202, [IntPtr]0, (Get-At $window $x $y))
    Start-Sleep -Milliseconds 500
}

function Save-Window($window, [string]$name, $crop = $null) {
    $r = New-Object Shot+R
    [void][Shot]::GetWindowRect($window, [ref]$r)
    $bitmap = New-Object System.Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    $printed = [Shot]::PrintWindow($window, $dc, 2)
    $graphics.ReleaseHdc($dc)
    if ($crop) {
        # 只存指定的範圍（邏輯像素：左、上、寬、高），整個視窗不落地。
        $scale = [Shot]::GetDpiForWindow($window) / 96.0
        $x = [int]($crop[0] * $scale); $y = [int]($crop[1] * $scale)
        $w = [Math]::Min([int]($crop[2] * $scale), $bitmap.Width - $x)
        $h = [Math]::Min([int]($crop[3] * $scale), $bitmap.Height - $y)
        $part = $bitmap.Clone((New-Object System.Drawing.Rectangle $x, $y, $w, $h), $bitmap.PixelFormat)
        $part = Resize-Shot $part $window
        $part.Save((Join-Path $out "$name.png"))
        $part.Dispose()
    } else {
        $bitmap = Resize-Shot $bitmap $window
        $bitmap.Save((Join-Path $out "$name.png"))
    }
    $graphics.Dispose(); $bitmap.Dispose()
    "${name}: print=$printed size=$($r.Rt - $r.L)x$($r.B - $r.T) dpi=$([Shot]::GetDpiForWindow($window))"
}

Add-Type @"
using System; using System.Runtime.InteropServices;
[ComImport, Guid("56FDF342-FD6D-11d0-958A-006097C9A090"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface ITaskbarList { void HrInit(); void AddTab(IntPtr h); void DeleteTab(IntPtr h); }
[ComImport, Guid("56FDF344-FD6D-11d0-958A-006097C9A090")] class TaskbarCom { }
public static class Taskbar {
  public static void Hide(IntPtr h) { var t = (ITaskbarList)new TaskbarCom(); t.HrInit(); t.DeleteTab(h); }
}
"@

# 視窗一出現就移到所有螢幕外（不改大小、不啟用、壓在最下面），使用者看不到；PrintWindow 照樣拍得到。
function Get-Window($process, $name) {
    foreach ($i in 1..3000) {
        Start-Sleep -Milliseconds 5
        $process.Refresh()
        if ($process.MainWindowHandle -ne 0) {
            [void][Shot]::SetWindowPos($process.MainWindowHandle, [IntPtr]1, -32000, -32000, 0, 0, 0x11)
            return $process.MainWindowHandle
        }
    }
    Stop-Process -Id $process.Id
    throw "沒有開出視窗：$name"
}

function New-Pane($path, $view = 'Details') {
    # 字串是本機資料夾；物件（遠端位置）原樣寫進去。
    $location = if ($path -is [string]) { @{ Folder = $path } } elseif ($path) { $path } else { 'ThisPc' }
    @{ location = $location; sort = @{ column = 'Name'; descending = $false }; view = $view; thumb = 'Medium' }
}

# 示範的遠端連線：主機名稱開頭決定會遇到什麼（`demo\servers.rs`）。側欄第 n 筆的 y 是 524 + 25.8n（示範網路位置有三筆時）。
function New-Site($id, $name, $remoteHost, $protocol = 'sftp', $login = 'agent') {
    @{ id = $id; name = (T $name); protocol = $protocol; host = $remoteHost; port = @{ sftp = 22; ftps_explicit = 21 }[$protocol]; user = 'demo'
        login = $login; start = ''; remember = $false; encoding = 'utf8'; tls = 'auto'; trusted = $null; plain_accepted = $false }
}
$sites = @(
    (New-Site 'a' '家裡 NAS' 'nas.example')
    (New-Site 'b' '辦公室主機' 'pass.example' 'sftp' 'password')
    (New-Site 'c' '新主機' 'new.example')
    (New-Site 'd' '舊主機' 'changed.example')
    (New-Site 'e' '備份機（FTPS）' 'cert.example' 'ftps_explicit')
)

function New-Config($name, $left, $right, $dual, $view, $shot) {
    $folder = Join-Path $out "config\$name"
    if ($shot.neutral) { $folder = Join-Path $neutral "config\$name" }
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
    New-Item -ItemType Directory -Force $folder | Out-Null
    $tab = @{ panes = @((New-Pane $left $view), (New-Pane $right)); dual = $dual; active = 0 }
    $second = @{ panes = @((New-Pane 'C:\Users\demo\Downloads'), (New-Pane $null)); dual = $false; active = 0 }
    $settings = @{
        pins = @(@{ Folder = (T 'D:\專案\網站') }, @{ Folder = (T 'D:\相片') })
        columns = @{ modified = 132; kind = 112; size = 84 }
        window = @{ width = 1100; height = 700; maximized = $false }
        sites = $sites
        tabs = @($tab, $second)
        active_tab = 0
        show_hidden = $false
    }
    # 示範模式一直假裝剪貼簿裡有下載網址；只有 "hint": true 的圖留著那一列。
    if (-not $shot.hint) { $settings.downloads = @{ no_clipboard = $true } }
    if ($shot.real) { $settings.pins = @(); $settings.sites = @(); $settings.tabs = @($tab); $settings.window.height = 760 }
    if ($shot.preview) { $settings.preview_width = $shot.preview }
    if ($shot.width) { $settings.window.width = $shot.width }
    if ($shot.height) { $settings.window.height = $shot.height }
    # "ai": true：打開 AI 連線，顯示可用的權限。
    if ($shot.ai) { $settings.remote = @{ enabled = $true; folders = @() } }
    # "aiFirst": true：清單多一筆 AI 新增、還沒用過的連線，示範模式會跳第一次使用的視窗。
    if ($shot.aiFirst) { $settings.sites = @($settings.sites) + ((New-Site 'ai-first' '報表上傳' 'upload.example') + @{ ai_added = $true }) }
    # "direct": true：第一筆連線記成「直接用正式名稱上傳」（確認視窗才會寫這件事）。
    if ($shot.direct) { $settings.sites = @($settings.sites | ForEach-Object { $c = $_.Clone(); if ($c.id -eq 'a') { $c.direct = $true }; $c }) }
    # "group"：左欄那個資料夾照什麼分組（Name、Modified、Kind、Size）。
    if ($shot.group) {
        $settings.folders = @(@{ location = @{ Folder = $left }; prefs = @{ sort = @{ column = 'Name'; descending = $false }; view = $view; thumb = 'Medium'; group = $shot.group } })
        $settings.tabs[0].panes[0].group = $shot.group
    }
    # "recent": true：先放幾筆虛構的「最近」。示範模式的「加密」是每個位元組 XOR 0x5A（`demo\under.rs`）。
    if ($shot.recent) {
        $hour = 0
        $items = foreach ($entry in @(
            @('D:\專案\網站\spec\M1-唯讀版規格.md', $true), @('D:\相片', $false), @('C:\Users\demo\Documents\預算 2027.xlsx', $true),
            @('D:\專案\網站', $false), @('D:\專案\網站\README.md', $true), @('\\nas\backup', $false))) {
            $hour += 3
            @{ at = @{ Folder = (T $entry[0]) }; file = $entry[1]; opened = [DateTimeOffset]::Now.AddHours(-$hour).ToUnixTimeSeconds() }
        }
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ items = @($items) } | ConvertTo-Json -Depth 6 -Compress))
        [IO.File]::WriteAllBytes((Join-Path $folder 'recent.dat'), [byte[]]($bytes | ForEach-Object { $_ -bxor 0x5A }))
    }
    # "columns"：左欄看哪些欄位（名稱, 寬度；0 是預設寬）。
    if ($shot.columns) { $settings.tabs[0].panes[0].columns = @($shot.columns) }
    # "custom": true：兩個虛構的自訂指令。
    if ($shot.custom) {
        $settings.custom_commands = @(
            @{ id = 1; name = (T '縮小圖片'); program = 'C:\Users\demo\Tools\resize.ps1'; args = @('-Width', '1200', '{files}'); extensions = 'jpg png' }
            @{ id = 2; name = (T '整理這個資料夾'); program = 'C:\Users\demo\Tools\tidy.bat'; args = @('{folder}'); extensions = '' }
        )
    }
    # "space": true：在 AI 連線視窗顯示三筆示範紀錄與已允許的資料夾。
    if ($shot.space) {
        $settings.remote.folders = @($left)
        $records = Join-Path $folder 'space'
        New-Item -ItemType Directory -Force $records | Out-Null
        foreach ($n in 1..3) {
            @{ folder = $left; at = 1798000000 + $n; files = 120 * $n; size = 48000000 * $n; folders = @() } |
                ConvertTo-Json -Depth 4 | Set-Content (Join-Path $records "00000000000000$n-1-demo.json") -Encoding utf8NoBOM
        }
    }
    $settings | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $folder 'settings.json') -Encoding utf8NoBOM
    $folder
}

# 步驟：["key",vk,extended] ["ctrl",vk] ["ctrlshift",vk] ["click",x,y] ["right",x,y] ["hover",x,y] ["drag",x1,y1,x2,y2] ["drop",x,y]
#       ["text",字] ["sleep",秒] ["shot",名稱]
# 座標是邏輯像素。「說明」最後一項是設定，往上一項是關於；編輯指令按第一列右側的「編輯…」。
# "source"：沿用 shots.ps1 的拍法，輸出時改用這份清單的名稱。
$shots = (T (Get-Content -Raw (Join-Path $PSScriptRoot 'manual-shots.json'))) | ConvertFrom-Json
if ($en) {
    foreach ($shot in $shots) {
        foreach ($field in @(if ($shot.en) { $shot.en.PSObject.Properties })) { $shot | Add-Member -NotePropertyName $field.Name -NotePropertyValue $field.Value -Force }
    }
}


# "real": true 的圖不用示範模式：看的是 target\manual-samples 裡的虛構檔案（示範模式的預覽是假的）。
# 這種圖一定要有 crop，側欄（真的磁碟與資料夾）不可以進圖。
# 英文的樣本檔由 manual-samples-en.py 產生（舊格式 .doc、.xls、.ppt 沒有英文樣本，英文手冊沒有那三張）。
$samples = Join-Path $root (T 'target\manual-samples\示範文件')
$needSamples = @($shots | Where-Object { $_.real -and -not $_.noLang -and (-not $Only -or $_.name -in $Only) -and (-not $en -or -not $_.zhOnly) })
# 英文樣本是從中文那一組換出來的。
if ($needSamples -and -not (Test-Path (Join-Path $root 'target\manual-samples\示範文件'))) {
    Push-Location $root
    try {
        & (Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe') test -p fm-app --test manual_samples -- --ignored
        if ($LASTEXITCODE -ne 0) { throw 'sample files were not written' }
    } finally { Pop-Location }
}
if ($en -and $needSamples -and -not (Test-Path $samples)) {
    python (Join-Path $PSScriptRoot 'manual-samples-en.py')
    if ($LASTEXITCODE -ne 0) { throw 'English sample files were not written' }
}

# 每次用自己的中性資料夾，關於、AI 安裝指令與預覽裡才不會出現開發路徑或登入名稱。
$neutral = Join-Path ([IO.Path]::GetFullPath($env:PUBLIC)) "FileManagerFm-demo-$PID"
$neutralCreated = $false

foreach ($shot in $shots) {
    if ($Only -and $shot.name -notin $Only) { continue }
    if (($en -and $shot.zhOnly) -or $shot.source) { continue }
    if (($shot.real -or $shot.neutral) -and -not $neutralCreated) {
        New-Item -ItemType Directory -Path $neutral | Out-Null
        $neutralCreated = $true
    }
    if ($shot.real -and -not $shot.crop) { throw "$($shot.name): real 的圖一定要有 crop" }
    $view = if ($shot.view) { $shot.view } else { 'Details' }
    $left = $shot.left
    if ($shot.real) {
        if ($shot.noLang) {
            # 第一次問語言只需要一個空資料夾。
            $left = Join-Path $neutral 'Welcome'
            New-Item -ItemType Directory -Path $left | Out-Null
        } elseif ($shot.samplePdf) {
            # 搜尋結果把摘錄接在檔名後面；單獨用短檔名的副本。
            $left = Join-Path $neutral 'PDF'
            New-Item -ItemType Directory -Path $left | Out-Null
            Copy-Item -LiteralPath (Join-Path $samples $shot.samplePdf) -Destination (Join-Path $left 'Q2.pdf')
        } else {
            # 預覽窗格會寫出位置，把虛構的樣本放在中性路徑。
            $left = Join-Path $neutral (T '示範文件')
            if (-not (Test-Path -LiteralPath $left)) {
                Copy-Item -Recurse -LiteralPath $samples -Destination $left
            }
        }
    }
    $config = New-Config $shot.name $left $shot.right ([bool]$shot.dual) $view $shot
    $theme = if ($shot.dark) { '--dark' } else { '--light' }
    # "noLang": true：不指定語言（拍第一次開啟問語言的視窗，要從不像安裝位置的資料夾開）。
    $mode = @($theme, '--config-dir', "`"$config`"")
    if (-not $shot.noLang) { $mode = @('--lang', $Lang) + $mode }
    if (-not $shot.real) { $mode = @('--demo') + $mode }
    # "neutral": true：畫面上會寫出程式與設定的位置，從一個不含任何人名、開發路徑的資料夾開。
    $program = $exe
    if ($shot.neutral) {
        $program = Join-Path $neutral 'fm.exe'
        if (-not (Test-Path $program)) { Copy-Item $exe $program }
    }
    # "ask"：示範模式假裝 AI 提出要求，要用 manual-patched-exe.py 編的那一個。
    if ($shot.ask) {
        $program = Join-Path $root 'target\manual-shots\fm-shot.exe'
        if (-not (Test-Path $program)) { throw 'run: python tools/manual-patched-exe.py' }
        $env:FM_SHOT_AI = $shot.ask
    }
    $process = Start-Process $program -ArgumentList $mode -PassThru
    $env:FM_SHOT_AI = $null
    try {
        $window = Get-Window $process $shot.name
        try { [Taskbar]::Hide($window) } catch { }  # 隱藏桌面沒有工作列
        Start-Sleep -Seconds 2
        try { [Taskbar]::Hide($window) } catch { }  # 隱藏桌面沒有工作列
        $size = (Get-Content -Raw (Join-Path $config 'settings.json') | ConvertFrom-Json).window
        "$($shot.name): client $([ShotSize]::Set($window, $size.width, $size.height))"
        Start-Sleep -Seconds 1
        foreach ($step in $shot.steps) {
            switch ($step[0]) {
                'key' { Send-Key $window ([int]$step[1]) ([bool]$step[2]) }
                'ctrl' { Send-Ctrl $window ([int]$step[1]) }
                'click' { Send-Click $window $step[1] $step[2] }
                'right' { Send-Click $window $step[1] $step[2] -Right }
                'ctrlshift' { Send-CtrlShift $window ([int]$step[1]) }
                'hover' { Send-Hover $window $step[1] $step[2] }
                'drag' { Send-Drag $window $step[1] $step[2] $step[3] $step[4] }
                'drop' { Send-Drop $window $step[1] $step[2] }
                'text' { Send-Text $window ([string]$step[1]) }
                'sleep' { Start-Sleep -Seconds $step[1] }
                'shot' { Start-Sleep -Milliseconds 800; Save-Window $window $step[1] $shot.crop }
                default { throw "$($shot.name)：未知的拍圖步驟 $($step[0])" }
            }
        }
        Start-Sleep -Seconds 1
        Save-Window $window $shot.name $shot.crop
    } finally {
        [void]$process.CloseMainWindow()
        # 只關自己開的這個行程；被詢問視窗擋住時用確切的 PID 結束。
        if (-not $process.WaitForExit(3000)) { Stop-Process -Id $process.Id; [void]$process.WaitForExit(5000); "$($shot.name): stopped pid $($process.Id)" }
    }
}

# 只清本次新建的中性資料夾。
if ($neutralCreated) { Remove-Item -LiteralPath $neutral -Recurse -Force }

# 其他的圖沿用 shots.ps1 的步驟與座標（新外觀只在那裡維護一份），截完照說明裡的名稱搬過來。
# 左邊是說明裡的名稱，右邊是 shots.ps1 的名稱。
$borrowed = [ordered]@{}
foreach ($shot in $shots) {
    if ($shot.source -and (-not $en -or -not $shot.zhOnly)) { $borrowed[$shot.name] = $shot.source }
}
foreach ($pair in @(
    'thumbs=light-thumbs', 'preview-csv=light-preview-csv', 'preview-image-dark=dark-preview-image',
    'offline=light-unreachable', 'dark-main=dark-single',
    'remote-new=light-remote-new', 'remote-ftp=light-remote-ftp', 'remote-hostkey=light-remote-hostkey',
    'remote-cert=light-remote-cert', 'remote-changed=light-remote-changed', 'remote-password=light-remote-password',
    'remote-menu=light-remote-menu', 'remote-progress=light-remote-progress', 'remote-report=light-remote-report',
    'remote-conflict=light-remote-conflict', 'remote-delete=light-remote-delete')) {
    $name, $source = $pair -split '='
    $borrowed[$name] = $source
}
# 兩份清單同名。
foreach ($name in 'archive-light-password', 'archive-light-conflict',
    'archive-light-report', 'archive-light-where', 'archive-light-pack', 'archive-light-browse', 'archive-light-mounted',
    'tools-light-duplicates', 'tools-light-diff', 'tools-light-images',
    'tools-light-encode', 'tools-light-split', 'tools-light-join', 'tools-light-git') {
    $borrowed[$name] = $name
}
# 安全提示的圖（1.5.2）：shots.ps1 裡中英各一份。
foreach ($name in 'list', 'shortcut', 'marks', 'ai-upload', 'renamed') { $borrowed["safety-$name"] = "safety-$Lang-$name" }
$wanted = @($borrowed.Keys | Where-Object { -not $Only -or $_ -in $Only })
if ($wanted) {
    $list = ($wanted | ForEach-Object { "'$($borrowed[$_])'" }) -join ','
    $script = Join-Path $PSScriptRoot 'shots.ps1'
    $shotsOut = Join-Path $root 'target\shots'
    # shots.ps1 不改：改好的一份放在 target\ 裡跑。
    $text = T (Get-Content -Raw $script)
    $changes = @(
        @('$root = Split-Path $PSScriptRoot -Parent', "`$root = '$root'"),
        # 示範模式一直假裝剪貼簿裡有下載網址，別的圖不要那一列。
        @('show_hidden = $false', 'show_hidden = $false; downloads = @{ no_clipboard = $true }'))
    $dpiTool = Join-Path $PSScriptRoot 'shot-dpi.ps1'
    $changes += @(
        @('$window = Get-Window $process $shot.name', "`$window = Get-Window `$process `$shot.name; . '$dpiTool'; Start-Sleep -Seconds 2; [void][ShotSize]::Set(`$window, (`$shot.width ?? 1100), (`$shot.height ?? 760))"),
        @('$bitmap.Save((Join-Path $out "$($shot.name).png"))', '$bitmap = Resize-Shot $bitmap $window; $bitmap.Save((Join-Path $out "$($shot.name).png"))'))
    if ($en) {
        $shotsOut = Join-Path $root 'target\shots\en'
        $changes += @(
            @("Join-Path `$root 'target\shots'", "Join-Path `$root 'target\shots\en'"),
            @('else { @() }', "else { '--lang', 'en' }"),
            # 英文的第 9 列是可回收的 Will be replaced.txt，第 8 列是 Uncertain.dat。
            @("name = 'light-toast'; theme = '--light'; left = `$actions; right = `$dest; dual = `$true; steps = { param(`$w) Send-Click `$w `$rowX (Row-Y 6)",
              "name = 'light-toast'; theme = '--light'; left = `$actions; right = `$dest; dual = `$true; steps = { param(`$w) Send-Click `$w `$rowX (Row-Y 8)"),
            @('Start-Sleep -Milliseconds 800; Send-Click $w $rowX (Row-Y 2); Send-Key $w 0x2E $true',
              'Start-Sleep -Milliseconds 800; Send-Click $w $rowX (Row-Y 7); Send-Key $w 0x2E $true'),
            # 壓縮與工具兩個示範資料夾照名稱排序，英文名的順序不一樣，列號要跟著換。
            @('Arc-Menu $w 11; Menu-Keys', 'Arc-Menu $w 16; Menu-Keys'),
            @('& $fold $w; Arc-Menu $w 9 }', '& $fold $w; Arc-Menu $w 7 }'),
            @('Arc-First $w 3; Send-Text', 'Arc-First $w 13; Send-Text'),
            @('Arc-Sub $w 10 0', 'Arc-Sub $w 17 0'),
            @('Arc-First $w 11; Start-Sleep -Seconds 4; Arc-First $w 12', 'Arc-First $w 16; Start-Sleep -Seconds 4; Arc-First $w 17'),
            @('Arc-Sub $w 11 2', 'Arc-Sub $w 16 2'),
            @('Arc-Menu $w 12; Menu-Keys $w $up', 'Arc-Menu $w 10; Menu-Keys $w $up'),
            @('Arc-Sub $w 11 3', 'Arc-Sub $w 16 3'),
            @('Arc-First $w 9; Start-Sleep', 'Arc-First $w 7; Start-Sleep'),
            @('Send-Click $w $rowX (Tool-Row 16); Send-Shift-Down $w 1; Send-Click $w $rowX (Tool-Row 16) -Right', 'Send-Click $w $rowX (Tool-Row 12); Send-Shift-Down $w 1; Send-Click $w $rowX (Tool-Row 12) -Right'),
            @('On-Rows $w 2 11 0', 'On-Rows $w 2 15 0'),
            @('On-Rows $w 16 2 0', 'On-Rows $w 12 2 0'),
            @('On-Row $w 17 2 }', 'On-Row $w 7 2 }'),
            @('On-Row $w 13 2', 'On-Row $w 17 2'),
            # 遠端主機：報告那一列與大影片那一列。
            @('Send-Click $w 300 (Far-Y 6) -Right', 'Send-Click $w 300 (Far-Y 8) -Right'),
            @('Pick-Far $w 6; Send-Key $w 0x2E', 'Pick-Far $w 8; Send-Key $w 0x2E'),
            @('Fetch-Now $w 6 }', 'Fetch-Now $w 8 }'),
            @('Fetch-Now $w 7; Start-Sleep -Seconds 2', 'Fetch-Now $w 10; Start-Sleep -Seconds 2'),
            @('Fetch-Now $w 7; Send-Click', 'Fetch-Now $w 10; Send-Click'),
            @("name = 'light-preview-csv'; theme = '--light'; left = `$project; downs = 11", "name = 'light-preview-csv'; theme = '--light'; left = `$project; downs = 14"))
    }
    foreach ($change in $changes) {
        if (-not $text.Contains($change[0])) { throw "shots.ps1 changed: $($change[0])" }
        $text = $text.Replace($change[0], $change[1])
    }
    $script = Join-Path $root "target\manual-shots\shots-$Lang.ps1"
    New-Item -ItemType Directory -Force (Split-Path $script) | Out-Null
    Set-Content $script $text -Encoding utf8BOM
    pwsh -NoProfile -Command "& '$script' -Only $list"
    if ($LASTEXITCODE -ne 0) { throw "共用拍圖步驟失敗：$Lang" }
    foreach ($name in $wanted) { Copy-Item (Join-Path $shotsOut "$($borrowed[$name]).png") (Join-Path $out "$name.png") -Force }
}

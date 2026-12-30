# 安裝與使用說明（docs）用的截圖：示範資料，只截 fm.exe 自己的視窗（PrintWindow），截完就關。
# 用法：pwsh tools/manual-shots.ps1 [名稱 ...]；步驟在 manual-shots.json，原始 PNG 在 target/manual-shots（不進版本控制）。
param([string[]]$Only)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\fm.exe'
$out = Join-Path $root 'target\manual-shots'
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
        $part.Save((Join-Path $out "$name.png"))
        $part.Dispose()
    } else {
        $bitmap.Save((Join-Path $out "$name.png"))
    }
    $graphics.Dispose(); $bitmap.Dispose()
    "${name}: print=$printed size=$($r.Rt - $r.L)x$($r.B - $r.T) dpi=$([Shot]::GetDpiForWindow($window))"
}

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
    @{ id = $id; name = $name; protocol = $protocol; host = $remoteHost; port = @{ sftp = 22; ftps_explicit = 21 }[$protocol]; user = 'demo'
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
        pins = @(@{ Folder = 'D:\專案\網站' }, @{ Folder = 'D:\相片' })
        columns = @{ modified = 132; kind = 112; size = 84 }
        window = @{ width = 1100; height = 700; maximized = $false }
        sites = $sites
        tabs = @($tab, $second)
        active_tab = 0
        show_hidden = $false
    }
    if ($shot.real) { $settings.pins = @(); $settings.sites = @(); $settings.tabs = @($tab); $settings.window.height = 760 }
    if ($shot.preview) { $settings.preview_width = $shot.preview }
    if ($shot.width) { $settings.window.width = $shot.width }
    if ($shot.height) { $settings.window.height = $shot.height }
    # "ai": true：AI 連線是開著的（四個勾選才看得到）。
    if ($shot.ai) { $settings.remote = @{ enabled = $true; folders = @() } }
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
            @{ at = @{ Folder = $entry[0] }; file = $entry[1]; opened = [DateTimeOffset]::Now.AddHours(-$hour).ToUnixTimeSeconds() }
        }
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ items = @($items) } | ConvertTo-Json -Depth 6 -Compress))
        [IO.File]::WriteAllBytes((Join-Path $folder 'recent.dat'), [byte[]]($bytes | ForEach-Object { $_ -bxor 0x5A }))
    }
    $settings | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $folder 'settings.json') -Encoding utf8NoBOM
    $folder
}

# 步驟：["key",vk,extended] ["ctrl",vk] ["ctrlshift",vk] ["click",x,y] ["right",x,y] ["hover",x,y] ["drag",x1,y1,x2,y2]
#       ["text",字] ["sleep",秒] ["shot",名稱]
# 座標是邏輯像素。
$shots = Get-Content -Raw (Join-Path $PSScriptRoot 'manual-shots.json') | ConvertFrom-Json


# "real": true 的圖不用示範模式：看的是 target\manual-samples 裡的虛構檔案（示範模式的預覽是假的）。
# 這種圖一定要有 crop，側欄（真的磁碟與資料夾）不可以進圖。
$samples = Join-Path $root 'target\manual-samples\示範文件'
if (-not (Test-Path $samples) -and @($shots | Where-Object { $_.real -and (-not $Only -or $_.name -in $Only) })) {
    Push-Location $root
    try {
        & (Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe') test -p fm-app --test manual_samples -- --ignored
        if ($LASTEXITCODE -ne 0) { throw 'sample files were not written' }
    } finally { Pop-Location }
}

$neutral = Join-Path $env:PUBLIC 'FileManagerFm'
$neutralExisted = Test-Path $neutral

foreach ($shot in $shots) {
    if ($Only -and $shot.name -notin $Only) { continue }
    if ($shot.real -and -not $shot.crop) { throw "$($shot.name): real 的圖一定要有 crop" }
    $view = if ($shot.view) { $shot.view } else { 'Details' }
    $left = $shot.left
    if ($shot.real) {
        # 預覽窗格會寫出檔案的位置：把示範文件搬到同一個中性的資料夾再開。
        $left = Join-Path $neutral '示範文件'
        if (-not (Test-Path $left)) {
            New-Item -ItemType Directory -Force $neutral | Out-Null
            Copy-Item -Recurse $samples $left
        }
    }
    $config = New-Config $shot.name $left $shot.right ([bool]$shot.dual) $view $shot
    $theme = if ($shot.dark) { '--dark' } else { '--light' }
    $mode = @($theme, '--config-dir', "`"$config`"")
    if (-not $shot.real) { $mode = @('--demo') + $mode }
    # "neutral": true：畫面上會寫出程式與設定的位置，從一個不含任何人名、開發路徑的資料夾開。
    $program = $exe
    if ($shot.neutral) {
        New-Item -ItemType Directory -Force $neutral | Out-Null
        $program = Join-Path $neutral 'fm.exe'
        if (-not (Test-Path $program)) { Copy-Item $exe $program }
    }
    $process = Start-Process $program -ArgumentList $mode -PassThru
    try {
        $window = Get-Window $process $shot.name
        Start-Sleep -Seconds 2
        foreach ($step in $shot.steps) {
            switch ($step[0]) {
                'key' { Send-Key $window ([int]$step[1]) ([bool]$step[2]) }
                'ctrl' { Send-Ctrl $window ([int]$step[1]) }
                'click' { Send-Click $window $step[1] $step[2] }
                'right' { Send-Click $window $step[1] $step[2] -Right }
                'ctrlshift' { Send-CtrlShift $window ([int]$step[1]) }
                'hover' { Send-Hover $window $step[1] $step[2] }
                'drag' { Send-Drag $window $step[1] $step[2] $step[3] $step[4] }
                'text' { Send-Text $window ([string]$step[1]) }
                'sleep' { Start-Sleep -Seconds $step[1] }
                'shot' { Start-Sleep -Milliseconds 800; Save-Window $window $step[1] $shot.crop }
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

# 只清自己建的資料夾；原本就有的話不動。
if (-not $neutralExisted -and (Test-Path $neutral)) { Remove-Item -Recurse -Force $neutral }

# 其他的圖沿用 shots.ps1 的步驟與座標（新外觀只在那裡維護一份），截完照說明裡的名稱搬過來。
# 左邊是說明裡的名稱，右邊是 shots.ps1 的名稱。
$borrowed = [ordered]@{}
foreach ($pair in @(
    'dual=light-dual', 'thumbs=light-thumbs', 'preview-csv=light-preview-csv', 'preview-image-dark=dark-preview-image',
    'menu=light-menu', 'conflict=light-conflict', 'rename=light-rename', 'toast=light-toast', 'report=light-report',
    'blocked=light-blocked', 'offline=light-unreachable', 'dark-main=dark-single',
    'remote-new=light-remote-new', 'remote-ftp=light-remote-ftp', 'remote-hostkey=light-remote-hostkey',
    'remote-cert=light-remote-cert', 'remote-changed=light-remote-changed', 'remote-password=light-remote-password',
    'remote-dual=light-remote-dual', 'remote-menu=light-remote-menu', 'remote-drag=light-remote-drag',
    'remote-progress=light-remote-progress', 'remote-report=light-remote-report',
    'remote-conflict=light-remote-conflict', 'remote-delete=light-remote-delete')) {
    $name, $source = $pair -split '='
    $borrowed[$name] = $source
}
# 1.2 新功能的圖：兩邊同名。
foreach ($name in 'archive-light-menu', 'archive-light-menu-iso', 'archive-light-password', 'archive-light-conflict',
    'archive-light-report', 'archive-light-where', 'archive-light-pack', 'archive-light-browse', 'archive-light-mounted',
    'tools-light-menu', 'tools-light-duplicates', 'tools-light-compare', 'tools-light-diff', 'tools-light-images',
    'tools-light-encode', 'tools-light-split', 'tools-light-join', 'tools-light-git', 'others-light-menu') {
    $borrowed[$name] = $name
}
$wanted = @($borrowed.Keys | Where-Object { -not $Only -or $_ -in $Only })
if ($wanted) {
    $list = ($wanted | ForEach-Object { "'$($borrowed[$_])'" }) -join ','
    pwsh -NoProfile -Command "& '$PSScriptRoot\shots.ps1' -Only $list"
    foreach ($name in $wanted) { Copy-Item (Join-Path $root "target\shots\$($borrowed[$name]).png") (Join-Path $out "$name.png") -Force }
}

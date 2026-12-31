# 用示範資料開 fm.exe，只截它自己的視窗（PrintWindow），截完就關。
# 用法：pwsh tools\shots.ps1 [名稱 ...]；不給名稱就全部截。輸出在 target\shots\。
param([string[]]$Only)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\fm.exe'
$out = Join-Path $root 'target\shots'
New-Item -ItemType Directory -Force $out | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class Shot {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint type);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
  [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
"@
[void][Shot]::SetProcessDpiAwarenessContext([IntPtr](-4))
# 視窗開起來不拿焦點（`FM_LOOK=opaque|contrast` 可另外驗不透明與高對比）。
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

# Ctrl+Shift 組合鍵，做法同上。
function Send-Ctrl-Shift($window, [int]$vk) {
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

# 「動作測試」資料夾第幾列的中心；雙欄時多一條欄位置。
# 雙欄、精簡檢視：標題列 44、工具列 50、欄位置 36、欄名 32，一列 24。
function Row-Y([int]$row) { 44 + 50 + 36 + 32 + 24 * $row + 12 }
# 單欄、精簡檢視沒有欄位置那一條。
function One-Y([int]$row) { 44 + 50 + 32 + 24 * $row + 12 }
$rowX = 300
$continueY = 425
$expandX = 820
# 選單從按下的地方展開；這是各項相對於上緣的位置。
$menuCopyOther = 140
# 全選之後少一列「用其他程式開啟」。
$menuCopyOtherMany = 154
$menuRecycle = 226

# 示範的遠端連線：主機名稱開頭決定會遇到什麼（`demo\servers.rs`）。
function New-Site($id, $name, $remoteHost, $protocol = 'sftp', $login = 'agent', $tls = 'auto') {
    @{ id = $id; name = $name; protocol = $protocol; host = $remoteHost; port = @{ sftp = 22; ftp = 21; ftps_explicit = 21; ftps_implicit = 990 }[$protocol]; user = 'demo'
        login = $login; start = ''; remember = $false; encoding = 'utf8'; tls = $tls
        trusted = $null; plain_accepted = ($protocol -eq 'ftp') }
}
$sites = @(
    (New-Site 'a' '家裡 NAS' 'nas.example')
    (New-Site 'b' '辦公室主機' 'pass.example' 'sftp' 'password')
    (New-Site 'c' '新主機' 'new.example')
    (New-Site 'd' '舊主機' 'changed.example')
    (New-Site 'e' '驗證碼主機' 'otp.example' 'sftp' 'password')
    (New-Site 'f' '憑證主機' 'cert.example' 'ftps_explicit' 'agent' 'only12')
    (New-Site 'g' '連不上的主機' 'offline.example')
)
function Remote($id, $path = '/home/demo') { @{ Remote = @{ site = $id; path = $path } } }

function New-Pane($path, $view = 'Compact') {
    $location = if ($path -is [hashtable]) { $path } elseif ($path) { @{ Folder = $path } } else { 'ThisPc' }
    @{ location = $location; sort = @{ column = 'Name'; descending = $false }; view = $view; thumb = 'Medium' }
}

function New-Config($name, $left, $right, $dual, $view = 'Details', $width = 1100, $height = 760) {
    $folder = Join-Path $out "config\$name"
    # 上一次留下的 sites.json 會記得「AI 傳過了」，提醒就不出來。
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
    New-Item -ItemType Directory -Force $folder | Out-Null
    $tab = @{ panes = @((New-Pane $left $view), (New-Pane $right $view)); dual = $dual; active = 0 }
    $second = @{ panes = @((New-Pane 'C:\Users\demo\Downloads'), (New-Pane $null)); dual = $false; active = 0 }
    @{
        pins = @(@{ Folder = 'D:\專案\網站' }, @{ Folder = 'D:\相片' })
        columns = @{ modified = 132; kind = 112; size = 84 }
        window = @{ width = $width; height = $height; maximized = $false }
        sites = $sites
        tabs = @($tab, $second)
        active_tab = 0
        show_hidden = $false
    } | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $folder 'settings.json') -Encoding utf8NoBOM
    $folder
}

$project = 'D:\專案\網站'
$actions = 'D:\動作測試'
$dest = 'D:\動作測試\目的地'
$down = 0x28
$shots = @(
    @{ name = 'light-compact'; theme = '--light'; left = $project; downs = 7 }
    @{ name = 'dark-compact'; theme = '--dark'; left = $project; downs = 7 }
    @{ name = 'light-single'; view = 'Details'; theme = '--light'; left = $project; downs = 7 }
    @{ name = 'dark-single'; view = 'Details'; theme = '--dark'; left = $project; downs = 7 }
    @{ name = 'light-dual'; view = 'Details'; theme = '--light'; left = 'D:\工具示範'; right = 'C:\Users\demo\Downloads'; dual = $true; downs = 3 }
    @{ name = 'dark-dual'; view = 'Details'; theme = '--dark'; left = 'D:\工具示範'; right = 'C:\Users\demo\Downloads'; dual = $true; downs = 3 }
    @{ name = 'light-thumbs'; theme = '--light'; left = 'D:\相片'; view = 'Thumbnails'; downs = 2; wait = 3 }
    @{ name = 'dark-thumbs'; theme = '--dark'; left = 'D:\相片'; view = 'Thumbnails'; downs = 2; wait = 3 }
    @{ name = 'light-preview-md'; theme = '--light'; left = $project; downs = 9; space = $true }
    @{ name = 'dark-preview-image'; theme = '--dark'; left = 'D:\相片'; view = 'Thumbnails'; downs = 2; space = $true; wait = 3 }
    @{ name = 'light-preview-csv'; theme = '--light'; left = $project; downs = 11; space = $true }
    @{ name = 'dark-preview-code'; theme = '--dark'; left = $project; downs = 8; space = $true }
    @{ name = 'light-waiting'; theme = '--light'; left = '\\offline'; wait = 2 }
    @{ name = 'light-unreachable'; theme = '--light'; left = '\\offline'; wait = 5 }
    @{ name = 'dark-unreachable'; theme = '--dark'; left = '\\offline'; wait = 5 }
    @{ name = 'light-menu'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6) -Right } }
    @{ name = 'light-rename'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 500 } }
    @{ name = 'light-rename-error'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 500; Send-Text $w 'a?b'; Send-Key $w 0x0D $false } }
    @{ name = 'light-blocked'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Ctrl $w 0x41; Send-Click $w $rowX (Row-Y 6) -Right; Send-Click $w ($rowX + 60) ((Row-Y 6) + $menuCopyOtherMany) } }
    @{ name = 'light-conflict'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Ctrl $w 0x41; Send-Click $w $rowX (Row-Y 6) -Right; Send-Click $w ($rowX + 60) ((Row-Y 6) + $menuCopyOtherMany); Send-Click $w 757 $continueY } }
    @{ name = 'light-progress'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 5) -Right; Send-Click $w ($rowX + 60) ((Row-Y 5) + $menuCopyOther); Send-Click $w $rowX (Row-Y 3) -Right; Send-Click $w ($rowX + 60) ((Row-Y 3) + $menuCopyOther); Start-Sleep -Seconds 2; Send-Click $w $expandX 732 } }
    @{ name = 'light-report'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 3); Send-Key $w 0x2E $true; Start-Sleep -Milliseconds 800; Send-Click $w $rowX (Row-Y 2); Send-Key $w 0x2E $true } }
    @{ name = 'light-toast'; theme = '--light'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x2E $true } }
    @{ name = 'dark-menu'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6) -Right } }
    @{ name = 'dark-rename'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 500 } }
    @{ name = 'dark-rename-error'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 500; Send-Text $w 'a?b'; Send-Key $w 0x0D $false } }
    @{ name = 'dark-blocked'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Ctrl $w 0x41; Send-Click $w $rowX (Row-Y 6) -Right; Send-Click $w ($rowX + 60) ((Row-Y 6) + $menuCopyOtherMany) } }
    @{ name = 'dark-conflict'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Ctrl $w 0x41; Send-Click $w $rowX (Row-Y 6) -Right; Send-Click $w ($rowX + 60) ((Row-Y 6) + $menuCopyOtherMany); Send-Click $w 757 $continueY } }
    @{ name = 'dark-progress'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 5) -Right; Send-Click $w ($rowX + 60) ((Row-Y 5) + $menuCopyOther); Send-Click $w $rowX (Row-Y 3) -Right; Send-Click $w ($rowX + 60) ((Row-Y 3) + $menuCopyOther); Start-Sleep -Seconds 2; Send-Click $w $expandX 732 } }
    @{ name = 'dark-report'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 3); Send-Key $w 0x2E $true; Start-Sleep -Milliseconds 800; Send-Click $w $rowX (Row-Y 2); Send-Key $w 0x2E $true } }
    @{ name = 'dark-toast'; theme = '--dark'; left = $actions; right = $dest; dual = $true; steps = { param($w) Send-Click $w $rowX (Row-Y 6); Send-Key $w 0x2E $true } }
)

# 遠端連線。示範資料開著下載面板，先收起來；`Site-Y` 是側欄第幾筆連線。
# 遠端連線在側欄最下面：收起下載面板後把側欄捲到底，位置就固定了。
$addY = 736
function Site-Y([int]$index) { $addY - 33 * (7 - $index) }
function Scroll-Side($window) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    $r = New-Object Shot+R
    [void][Shot]::GetWindowRect($window, [ref]$r)
    # 滾輪訊息帶的是螢幕座標。
    [long]$at = (($r.L + [int](100 * $scale)) -band 0xFFFF) -bor ([long](($r.T + [int](500 * $scale)) -band 0xFFFF) -shl 16)
    foreach ($i in 1..8) { [void][Shot]::PostMessage($window, 0x20A, [IntPtr](-120L * 65536), [IntPtr]$at); Start-Sleep -Milliseconds 40 }
    Start-Sleep -Milliseconds 300
}
# 收起示範的下載面板，清單才露得出來。
$fold = { param($w) Send-Click $w 1057 483 }
function Scroll-Side($window) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    $r = New-Object Shot+R
    [void][Shot]::GetWindowRect($window, [ref]$r)
    [long]$at = (($r.L + [int](100 * $scale)) -band 0xFFFF) -bor ([long](($r.T + [int](500 * $scale)) -band 0xFFFF) -shl 16)
    foreach ($i in 1..8) { [void][Shot]::PostMessage($window, 0x20A, [IntPtr](-120L * 65536), [IntPtr]$at); Start-Sleep -Milliseconds 40 }
    Start-Sleep -Milliseconds 300
}
function Move-Away($window) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    [long]$at = ([int](500 * $scale)) -bor ([long][int](300 * $scale) -shl 16)
    [void][Shot]::PostMessage($window, 0x200, [IntPtr]0, [IntPtr]$at)
    Start-Sleep -Milliseconds 800
}
$foldTall = { param($w) Send-Click $w 1057 483; Scroll-Side $w }
function Open-Site($w, [int]$index) { & $foldTall $w; Send-Click $w 60 (Site-Y $index); Start-Sleep -Milliseconds 500 }
function Hover($window, [double]$x, [double]$y) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    [long]$at = ([int]($x * $scale)) -bor ([long][int]($y * $scale) -shl 16)
    [void][Shot]::PostMessage($window, 0x200, [IntPtr]0, [IntPtr]$at)
    Start-Sleep -Milliseconds 400
}
# 按住左鍵拖過去，不放開（截游標旁那句話）。
function Send-Drag($window, [double]$x1, [double]$y1, [double]$x2, [double]$y2) {
    $scale = [Shot]::GetDpiForWindow($window) / 96.0
    $at = { param($x, $y) [IntPtr]([long]([int]($x * $scale)) -bor ([long][int]($y * $scale) -shl 16)) }
    [void][Shot]::PostMessage($window, 0x200, [IntPtr]0, (& $at $x1 $y1))
    Start-Sleep -Milliseconds 150
    [void][Shot]::PostMessage($window, 0x201, [IntPtr]1, (& $at $x1 $y1))
    Start-Sleep -Milliseconds 150
    foreach ($step in 1..4) {
        [void][Shot]::PostMessage($window, 0x200, [IntPtr]1, (& $at ($x1 + ($x2 - $x1) * $step / 4) ($y1 + ($y2 - $y1) * $step / 4)))
        Start-Sleep -Milliseconds 150
    }
}
# 連上「家裡 NAS」之後清單第幾列的中心。
function Far-Y([int]$row) { One-Y $row }
function Pick-Far($w, [int]$row) { Open-Site $w 0; Send-Click $w 300 (Far-Y $row) }
function Enter-Key($w) { Send-Key $w 0x0D $false; Start-Sleep -Milliseconds 700 }
function Fetch-Now($w, [int]$row) { Pick-Far $w $row; Enter-Key $w; Send-Click $w 757 439; Start-Sleep -Milliseconds 500 }
foreach ($look in 'light', 'dark') {
    $remote = @(
        @{ name = 'restored'; left = (Remote 'a'); steps = { param($w) & $foldTall $w } }
        @{ name = 'list'; left = $project; steps = { param($w) Open-Site $w 0 } }
        @{ name = 'hover'; left = $project; steps = { param($w) & $foldTall $w; Hover $w 60 (Site-Y 0) } }
        @{ name = 'new'; left = $project; steps = { param($w) & $foldTall $w; Send-Click $w 60 $addY } }
        @{ name = 'password'; left = $project; steps = { param($w) Open-Site $w 1 } }
        @{ name = 'hostkey'; left = $project; steps = { param($w) Open-Site $w 2 } }
        @{ name = 'changed'; left = $project; steps = { param($w) Open-Site $w 3 } }
        @{ name = 'cert'; left = $project; steps = { param($w) Open-Site $w 5 } }
        @{ name = 'offline'; left = $project; steps = { param($w) Open-Site $w 6 } }
        @{ name = 'ftp'; left = $project; steps = { param($w) & $foldTall $w; Send-Click $w 60 $addY; Send-Click $w 677 284 } }
        @{ name = 'tls'; left = $project; steps = { param($w) & $foldTall $w; Hover $w 60 (Site-Y 5); Send-Click $w 123 (Site-Y 5) } }
        @{ name = 'remove'; left = $project; steps = { param($w) & $foldTall $w; Hover $w 60 (Site-Y 0); Send-Click $w 202 (Site-Y 0) } }
        @{ name = 'otp'; left = $project; steps = { param($w) Open-Site $w 4; Send-Text $w 'demo'; Enter-Key $w } }
        @{ name = 'menu'; left = $project; steps = { param($w) Open-Site $w 0; Send-Click $w 300 (Far-Y 6) -Right } }
        @{ name = 'delete'; left = $project; steps = { param($w) Pick-Far $w 6; Send-Key $w 0x2E $false } }
        @{ name = 'mkdir'; left = $project; steps = { param($w) Open-Site $w 0; Send-Ctrl-Shift $w 0x4E } }
        @{ name = 'rename'; left = $project; steps = { param($w) Pick-Far $w 6; Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 500 } }
        @{ name = 'fetch'; left = $project; steps = { param($w) Pick-Far $w 7; Enter-Key $w } }
        @{ name = 'progress'; left = $project; steps = { param($w) Fetch-Now $w 7; Start-Sleep -Seconds 2 } }
        @{ name = 'closing'; left = $project; steps = { param($w) Fetch-Now $w 7; [void][Shot]::PostMessage($w, 0x10, [IntPtr]0, [IntPtr]0); Start-Sleep -Milliseconds 700 } }
        @{ name = 'report'; left = $project; steps = { param($w) Fetch-Now $w 7; Send-Click $w 1049 669; Start-Sleep -Seconds 1 } }
        @{ name = 'conflict'; left = $project; steps = { param($w) Fetch-Now $w 6 } }
        @{ name = 'deletefolder'; left = $project; steps = { param($w) Pick-Far $w 2; Send-Key $w 0x2E $false; Start-Sleep -Milliseconds 700 } }
        @{ name = 'dual'; left = 'D:\工具示範'; right = (Remote 'a'); dual = $true; steps = { param($w) & $foldTall $w; Send-Click $w 870 300; Send-Click $w 60 (Site-Y 0); Start-Sleep -Seconds 1 } }
        @{ name = 'drag'; left = 'D:\工具示範'; right = (Remote 'a'); dual = $true; steps = { param($w) & $foldTall $w; Send-Click $w 870 300; Send-Click $w 60 (Site-Y 0); Start-Sleep -Seconds 2; Send-Click $w 300 120; Start-Sleep -Milliseconds 700; Send-Drag $w 250 326 870 560 } }
        @{ name = 'narrow'; left = $project; width = 720; steps = { param($w) Send-Click $w 664 489; Scroll-Side $w; Send-Click $w 60 (Site-Y 0) } }
    )
    foreach ($entry in $remote) { $entry.name = "$look-remote-$($entry.name)"; $entry.theme = "--$look"; $shots += $entry }
}

# 壓縮、解壓、ISO。示範資料夾 `D:\壓縮示範` 的第幾列右鍵，選單用鍵盤走。
function Arc-Menu($w, [int]$row) { Send-Click $w $rowX (One-Y $row) -Right }
function Menu-Keys($w, [int[]]$keys) { foreach ($k in $keys) { Send-Key $w $k $true; Start-Sleep -Milliseconds 150 }; Start-Sleep -Milliseconds 500 }
$up = 0x26; $right = 0x27; $enter = 0x0D; $tab = 9
function Arc-First($w, [int]$row) { Arc-Menu $w $row; Menu-Keys $w $down, $enter }
function Arc-Sub($w, [int]$row, [int]$item) { Arc-Menu $w $row; Menu-Keys $w (@($down, $down, $right) + @($down) * $item + @($enter)) }
function Arc-Pack($w) { Arc-Menu $w 12; Menu-Keys $w $up, $up, $up, $up, $up, $up, $enter }
foreach ($look in 'light', 'dark') {
    $archive = @(
        @{ name = 'menu'; steps = { param($w) & $fold $w; Arc-Menu $w 11; Menu-Keys $w $down, $down, $right } }
        @{ name = 'menu-iso'; steps = { param($w) & $fold $w; Arc-Menu $w 9 } }
        @{ name = 'menu-file'; steps = { param($w) & $fold $w; Arc-Menu $w 12 } }
        @{ name = 'password'; steps = { param($w) & $fold $w; Arc-First $w 3; Send-Text $w '9999'; Send-Key $w $enter $false; Start-Sleep -Seconds 1 } }
        @{ name = 'large'; steps = { param($w) & $fold $w; Arc-First $w 15 } }
        @{ name = 'ask'; steps = { param($w) & $fold $w; Arc-First $w 16; Start-Sleep -Seconds 3 } }
        @{ name = 'refused'; steps = { param($w) & $fold $w; Arc-First $w 17 } }
        @{ name = 'report'; steps = { param($w) & $fold $w; Arc-Sub $w 10 0; Start-Sleep -Seconds 4 } }
        @{ name = 'conflict'; steps = { param($w) & $fold $w; Arc-First $w 11; Start-Sleep -Seconds 4; Arc-First $w 12 } }
        @{ name = 'where'; steps = { param($w) & $fold $w; Arc-Sub $w 11 2 } }
        @{ name = 'pack'; steps = { param($w) & $fold $w; Arc-Pack $w } }
        @{ name = 'pack-hints'; steps = { param($w) & $fold $w; Arc-Pack $w; Send-Click $w 600 395; Send-Text $w '密碼abc' } }
        @{ name = 'browse'; steps = { param($w) & $fold $w; Arc-Sub $w 11 3 } }
        @{ name = 'browse-encoding'; steps = { param($w) & $fold $w; Arc-Sub $w 14 3 } }
        @{ name = 'browse-many'; steps = { param($w) & $fold $w; Arc-Sub $w 8 3; Start-Sleep -Seconds 2 } }
        @{ name = 'mounted'; steps = { param($w) & $fold $w; Arc-First $w 9; Start-Sleep -Seconds 1 } }
        @{ name = 'progress'; steps = { param($w) & $fold $w; Arc-First $w 8; Start-Sleep -Milliseconds 1500 } }
    )
    foreach ($entry in $archive) { $entry.name = "archive-$look-$($entry.name)"; $entry.theme = "--$look"; $entry.left = 'D:\壓縮示範'; $shots += $entry }
}

# 「工具 ▸」的各個視窗。示範資料夾 `D:\工具示範` 照列號挑項目，選單用鍵盤走。
# 列號：2 備份.iso.001、6 大影片.mp4、13 直拍照片.jpg、14 缺片.bin.001、16 舊版.txt、17 舊系統匯出-big5.txt。
function Send-Shift-Down($window, [int]$times) {
    $processId = 0
    $target = [Shot]::GetWindowThreadProcessId($window, [ref]$processId)
    $mine = [Shot]::GetCurrentThreadId()
    [void][Shot]::AttachThreadInput($mine, $target, $true)
    $before = New-Object byte[] 256
    [void][Shot]::GetKeyboardState($before)
    $held = $before.Clone(); $held[0x10] = 0x80; $held[0xA0] = 0x80
    [void][Shot]::SetKeyboardState($held)
    for ($i = 0; $i -lt $times; $i++) { Send-Key $window $down $true; Start-Sleep -Milliseconds 80 }
    Start-Sleep -Milliseconds 300
    [void][Shot]::SetKeyboardState($before)
    [void][Shot]::AttachThreadInput($mine, $target, $false)
}
# 右鍵、走到「工具 ▸」、子選單往下第幾項。
function Use-Tool($w, [int]$x, [int]$y, [int]$item) {
    Send-Click $w $x $y -Right
    Menu-Keys $w (@($up, $up, $up, $up, $up, $right) + @($down) * $item + @($enter))
    Start-Sleep -Milliseconds 700
}
function Tool-Row([int]$row) { One-Y $row }
function On-Row($w, [int]$row, [int]$item) { & $fold $w; Use-Tool $w $rowX (Tool-Row $row) $item }
function On-Rows($w, [int]$from, [int]$count, [int]$item) {
    & $fold $w; Send-Click $w $rowX (Tool-Row $from); Send-Shift-Down $w ($count - 1); Use-Tool $w $rowX (Tool-Row $from) $item
}
$toolFolder = 'D:\工具示範'
foreach ($look in 'light', 'dark') {
    $toolShots = @(
        @{ name = 'menu'; steps = { param($w) & $fold $w; Send-Click $w $rowX (Tool-Row 16); Send-Shift-Down $w 1; Send-Click $w $rowX (Tool-Row 16) -Right; Menu-Keys $w $up, $up, $up, $up, $up, $right } }
        @{ name = 'duplicates'; steps = { param($w) On-Rows $w 2 11 0 } }
        @{ name = 'batch'; steps = { param($w) & $fold $w; Send-Click $w $rowX (Tool-Row 2); Send-Shift-Down $w 6; Send-Key $w 0x71 $false; Start-Sleep -Milliseconds 700 } }
        @{ name = 'compare'; left = "$toolFolder\左邊"; right = "$toolFolder\右邊"; dual = $true; steps = { param($w) & $fold $w; Send-Click $w $rowX 600 -Right; Menu-Keys $w $up, $up, $up, $up, $right, $enter; Start-Sleep -Milliseconds 700 } }
        @{ name = 'diff'; steps = { param($w) On-Rows $w 16 2 0 } }
        @{ name = 'images'; steps = { param($w) On-Row $w 13 2 } }
        @{ name = 'encode'; steps = { param($w) On-Row $w 17 2 } }
        @{ name = 'split'; steps = { param($w) On-Row $w 6 2 } }
        @{ name = 'join'; steps = { param($w) On-Row $w 2 2 } }
        @{ name = 'join-missing'; steps = { param($w) On-Row $w 14 2 } }
        @{ name = 'git'; left = $project; wait = 3 }
    )
    foreach ($entry in $toolShots) { $entry.name = "tools-$look-$($entry.name)"; $entry.theme = "--$look"; if (-not $entry.left) { $entry.left = $toolFolder }; $shots += $entry }
}

# 「顯示其他選項」（示範的假項目）：右鍵、鍵盤往上三列是它、往右打開、再走到第三、四層。
function Others-Menu($w, [int[]]$more) {
    Send-Click $w $rowX (Row-Y 6) -Right
    Menu-Keys $w (@($up, $up, $up, $right) + $more)
}
foreach ($look in 'light', 'dark') {
    $othersShots = @(
        @{ name = 'menu'; steps = { param($w) Others-Menu $w @() } }
        @{ name = 'nested'; steps = { param($w) Others-Menu $w @($down, $right, $down, $down, $right) } }
    )
    foreach ($entry in $othersShots) { $entry.name = "others-$look-$($entry.name)"; $entry.theme = "--$look"; $entry.left = $actions; $shots += $entry }
}

# 窄視窗（狀態列與工具列）與高對比。`ai` 是開著 AI 連線。
foreach ($look in 'light', 'dark') {
    foreach ($width in 560, 640, 699) {
        $shots += @{ name = "narrow-$look-$width"; theme = "--$look"; left = $project; view = 'Thumbnails'; width = $width; ai = $true; wait = 3 }
    }
    $shots += @{ name = "narrow-$look-560-dual"; theme = "--$look"; left = $project; right = 'C:\Users\demo\Downloads'; dual = $true; view = 'Details'; width = 560; ai = $true; wait = 3 }
}
foreach ($look in 'light', 'dark') {
    foreach ($forced in '', 'contrast') {
        $suffix = if ($forced) { "-$forced" } else { '' }
        $shots += @{ name = "look-$look$suffix-main"; theme = "--$look"; left = $project; view = 'Thumbnails'; ai = $true; wait = 3; look = $forced }
        # 遠端的右鍵選單：不能用的項目照樣列出（停用）。
        $shots += @{ name = "look-$look$suffix-menu"; theme = "--$look"; left = $project; look = $forced; steps = { param($w) Open-Site $w 0; Send-Click $w 300 (Far-Y 6) -Right } }
    }
}

# 安全提示：名稱小標、捷徑預覽的注意、壓縮檔結果的那一句。中英各一份。
$safe = 'D:\安全示範'
foreach ($lang in 'zh', 'en') {
    # 可疑捷徑在清單第幾列、部分損壞的壓縮檔在第幾列（中英排序不同）。
    $odd, $bad = if ($lang -eq 'zh') { 2, 17 } else { 2, 12 }
    $safety = @(
        @{ name = 'list'; left = $safe; view = 'Details'; steps = { param($w) & $fold $w } }
        @{ name = 'list-compact'; left = $safe; steps = { param($w) & $fold $w } }
        @{ name = 'columns'; left = $safe; view = 'List'; steps = { param($w) & $fold $w } }
        @{ name = 'thumbs'; left = $safe; view = 'Thumbnails'; wait = 3; steps = { param($w) & $fold $w } }
        @{ name = 'shortcut'; left = $safe; steps = [scriptblock]::Create("param(`$w) & `$fold `$w; Send-Click `$w `$rowX (One-Y $odd); Send-Key `$w 0x20 `$false") }
        @{ name = 'archive'; left = 'D:\壓縮示範'; steps = [scriptblock]::Create("param(`$w) & `$fold `$w; Arc-Sub `$w $bad 0; Start-Sleep -Seconds 2; Send-Click `$w 748 419; Start-Sleep -Seconds 4") }
    )
    foreach ($entry in $safety) { $entry.name = "safety-$lang-$($entry.name)"; $entry.theme = '--light'; $entry.lang = $lang; $shots += $entry }
}

# 安全提示（二）：遠端連線的「未加密」「匿名」、AI 上傳提醒、大量改名提示。
# 連線只給這幾張用，不影響別張的側欄。
foreach ($lang in 'zh', 'en') {
    $names, $folder = if ($lang -eq 'zh') {
        @('家裡 NAS', '舊印表機', '公開下載站', '備份主機'), 'D:\專案\網站'
    } else {
        @('Home NAS', 'Old printer', 'Public mirror', 'Backup server'), 'D:\Projects\Storefront'
    }
    $marked = @(
        (New-Site 'a' $names[0] 'nas.example')
        (New-Site 'p' $names[1] 'ftp.example' 'ftp')
        (New-Site 'n' $names[2] 'pub.example' 'ftp')
        (New-Site 'ai-upload' $names[3] 'backup.example')
    )
    $marked[2].user = ''
    $safety = @(
        # 展開側欄、捲到底、點第三筆（匿名的 FTP），再把滑鼠移開。
        @{ name = 'marks'; left = $folder; steps = { param($w) & $fold $w; Scroll-Side $w; Send-Click $w 60 670; Start-Sleep -Seconds 1; Move-Away $w } }
        @{ name = 'ai-upload'; left = $folder; ai = $true; wait = 6; steps = { param($w) Send-Click $w 1058 423; Move-Away $w } }
        # 示範模式 4 秒後把 24 個檔案改名。兩張都先把示範的下載清單收起來。
        @{ name = 'renamed'; left = $folder; view = 'Details'; locked = $folder; wait = 7; steps = { param($w) Send-Click $w 1058 485; Move-Away $w } }
    )
    foreach ($entry in $safety) { $entry.name = "safety-$lang-$($entry.name)"; $entry.theme = '--light'; $entry.lang = $lang; $entry.sites = $marked; $shots += $entry }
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

foreach ($shot in $shots) {
    if ($Only -and $shot.name -notin $Only) { continue }
    $usual = $sites
    if ($shot.sites) { $sites = $shot.sites }
    $config = New-Config $shot.name $shot.left $shot.right ([bool]$shot.dual) ($shot.view ?? 'Compact') ($shot.width ?? 1100) ($shot.height ?? 760)
    if ($shot.ai) {
        $file = Join-Path $config 'settings.json'
        $settings = Get-Content $file -Raw | ConvertFrom-Json
        $settings | Add-Member remote @{ enabled = $true; folders = @() }
        $settings | ConvertTo-Json -Depth 8 | Set-Content $file -Encoding utf8NoBOM
    }
    $sites = $usual
    $env:FM_LOOK = $shot.look
    $env:FM_DEMO_LOCKED = $shot.locked
    $language = if ($shot.lang) { '--lang', $shot.lang } else { @() }
    $process = Start-Process $exe -ArgumentList (@('--demo', $shot.theme) + $language + @('--config-dir', "`"$config`"")) -PassThru
    $window = Get-Window $process $shot.name
    Start-Sleep -Seconds ($shot.wait ?? 2)
    if ([Shot]::GetForegroundWindow() -eq $window) { Write-Warning "$($shot.name)：視窗拿到了焦點" }
    for ($i = 0; $i -lt $shot.downs; $i++) { Send-Key $window $down $true }
    if ($shot.space) { Send-Key $window 0x20 $false }
    if ($shot.steps) { & $shot.steps $window }
    if ($shot.downs -or $shot.space -or $shot.steps) { Start-Sleep -Seconds 1 }
    $r = New-Object Shot+R
    [void][Shot]::GetWindowRect($window, [ref]$r)
    $bitmap = New-Object System.Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    $printed = [Shot]::PrintWindow($window, $dc, 2)
    $graphics.ReleaseHdc($dc)
    $bitmap.Save((Join-Path $out "$($shot.name).png"))
    $graphics.Dispose(); $bitmap.Dispose()
    [void]$process.CloseMainWindow()
    $closed = $process.WaitForExit(5000)
    if (-not $closed) { Stop-Process -Id $process.Id }
    "$($shot.name): print=$printed closed=$closed exit=$($process.ExitCode) size=$($r.Rt - $r.L)x$($r.B - $r.T)"
}

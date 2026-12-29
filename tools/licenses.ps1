# Writes docs\THIRD-PARTY-LICENSES.html: every package compiled into the Windows programs,
# with version and full licence text. ASCII only (Windows PowerShell 5.1).
#
#   tools\licenses.ps1          -> regenerate (run after third-party packages change, then commit)
#   tools\licenses.ps1 -Check   -> fail if the file is missing, was edited, or the third-party
#                                  packages in the programs are not the ones it was made from
#                                  (our own version number and test-only packages do not count)
#
# Generating needs python, and cargo-about inside this work tree (nothing is installed globally):
#   $env:CARGO_TARGET_DIR = 'target\tools\build'
#   cargo install cargo-about --version 0.9.3 --locked --features cli --root target\tools
param([switch]$Check)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'docs\THIRD-PARTY-LICENSES.html'

function Get-Hash([string]$text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) | ForEach-Object { $_.ToString('x2') })
}

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (Test-Path $cargoBin) { $env:PATH = "$cargoBin;$env:PATH" }

# The third-party packages compiled into the programs (no dev or build dependencies; our own
# crates and local stubs have a folder path and are skipped), plus the word-list notice.
# Line endings must not matter: hashes are taken without CR.
function Get-PackagesHash {
    $lines = & cargo tree --manifest-path (Join-Path $root 'Cargo.toml') --locked --workspace `
        --target x86_64-pc-windows-msvc -e normal --prefix none -f '{p}'
    if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed' }
    $packages = $lines | ForEach-Object { $_ -replace ' \(\*\)$', '' -replace ' \(proc-macro\)', '' } |
        Where-Object { $_ -and $_ -notmatch ' \(([A-Za-z]:\\|/)' } | Sort-Object -Unique
    $notice = [IO.File]::ReadAllText((Join-Path $root 'crates\fm-archive\src\data\NOTICE.md')).Replace("`r", '')
    Get-Hash (($packages -join "`n") + "`n" + $notice)
}

$markerPattern = '<!-- packages sha256: ([0-9a-f]{64}); page sha256: ([0-9a-f]{64}) -->'
$blank = '<!-- marker -->'

if ($Check) {
    if (-not (Test-Path -LiteralPath $out)) { throw "missing $out : run tools\licenses.ps1" }
    $page = [IO.File]::ReadAllText($out).Replace("`r", '')
    $found = [regex]::Matches($page, $markerPattern)
    if ($found.Count -ne 1) { throw "$out has no checksum line : run tools\licenses.ps1" }
    if ((Get-Hash $page.Replace($found[0].Value, $blank)) -ne $found[0].Groups[2].Value) {
        throw "$out was edited by hand : run tools\licenses.ps1 and commit the result"
    }
    if ((Get-PackagesHash) -ne $found[0].Groups[1].Value) {
        throw "third-party packages changed : run tools\licenses.ps1 and commit the result"
    }
    return
}

$about = Join-Path $root 'target\tools\bin\cargo-about.exe'
if (-not (Test-Path $about)) { throw "missing $about (see the top of this script)" }

Push-Location $root
try {
    $json = Join-Path $root 'target\licenses.json'
    $temp = Join-Path $root 'target\licenses.html'
    & $about generate --workspace --locked --offline --fail -c 'tools\licenses\about.toml' `
        --format json -o $json
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed (exit $LASTEXITCODE)" }
    & python (Join-Path $PSScriptRoot 'licenses.py') $json $temp
    if ($LASTEXITCODE -ne 0) { throw 'licenses.py failed' }

    $html = [IO.File]::ReadAllText($temp, [Text.Encoding]::UTF8)
    $html = $html.Replace("`r", '')
    $html = $html.Replace($blank, "<!-- packages sha256: $(Get-PackagesHash); page sha256: $(Get-Hash $html) -->")
    New-Item -ItemType Directory -Force (Split-Path -Parent $out) | Out-Null
    [IO.File]::WriteAllText($out, $html, (New-Object Text.UTF8Encoding($false)))
    Write-Host "Wrote $out"
}
finally {
    Pop-Location
}

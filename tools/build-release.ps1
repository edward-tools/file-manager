# Builds the release executables and the MSI package. ASCII only (Windows PowerShell 5.1).
#
#   tools\build-release.ps1                          -> target\release-out
#   tools\build-release.ps1 -OutDir X:\somewhere
#   tools\build-release.ps1 -MsiVersion 1.0.1        -> test package for upgrade testing
#                                                       (MSI version only, sources untouched)
#
# Signing hook: set FM_SIGN_COMMAND to a program (exe, cmd or ps1) that signs the one file
# given as its argument and returns a non-zero exit code on failure. Executables are signed
# before packing, the MSI file after. No certificate or password belongs in this repository.
# Without FM_SIGN_COMMAND nothing is signed.
param(
    [string]$OutDir,
    [string]$MsiVersion,
    [int]$Jobs = 6
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path $cargo)) { $cargo = (Get-Command cargo).Source }

function Invoke-Checked([string]$program, [string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "failed (exit $LASTEXITCODE): $program $arguments" }
}

function Invoke-Sign([string]$file) {
    if (-not $env:FM_SIGN_COMMAND) { return }
    $global:LASTEXITCODE = 0
    & $env:FM_SIGN_COMMAND $file
    if (-not $? -or $LASTEXITCODE -ne 0) { throw "signing failed: $file" }
}

# The exe must carry /DEPENDENTLOADFLAG:0x800: its imported DLLs then come from System32 only.
# Reads DependentLoadFlags from the PE load configuration directory (64-bit images).
function Assert-SystemDllsOnly([string]$file) {
    $b = [IO.File]::ReadAllBytes($file)
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    $optional = $pe + 24
    if ([BitConverter]::ToUInt16($b, $optional) -ne 0x20B) { throw "not a 64-bit executable: $file" }
    $rva = [BitConverter]::ToUInt32($b, $optional + 112 + 8 * 10)
    $section = $optional + [BitConverter]::ToUInt16($b, $pe + 20)
    $flags = 0
    for ($i = 0; $i -lt [BitConverter]::ToUInt16($b, $pe + 6); $i++) {
        $at = $section + 40 * $i
        $start = [BitConverter]::ToUInt32($b, $at + 12)
        $size = [BitConverter]::ToUInt32($b, $at + 8)
        if ($rva -ge $start -and $rva -lt $start + $size) {
            $config = [BitConverter]::ToUInt32($b, $at + 20) + $rva - $start
            if ([BitConverter]::ToUInt32($b, $config) -ge 80) { $flags = [BitConverter]::ToUInt16($b, $config + 78) }
        }
    }
    if ($flags -ne 0x800) { throw "DependentLoadFlags is $flags, expected 0x800: $file" }
}

$manifest = Get-Content -Raw (Join-Path $root 'Cargo.toml')
if ($manifest -notmatch '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    throw 'workspace.package version not found in Cargo.toml'
}
$sourceVersion = $Matches[1]
if (-not $MsiVersion) { $MsiVersion = $sourceVersion }
$isTest = $MsiVersion -ne $sourceVersion
if (-not $OutDir) {
    $name = 'target\release-out'
    if ($isTest) { $name = "target\release-out-$MsiVersion" }
    $OutDir = Join-Path $root $name
}
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)

# The third-party licence page must be the one made from this Cargo.lock (fails before building).
& (Join-Path $PSScriptRoot 'licenses.ps1') -Check

Push-Location $root
try {
    $commit = (& git rev-parse HEAD)
    if ($LASTEXITCODE -ne 0) { throw 'git rev-parse failed' }
    $dirty = [bool](& git status --porcelain)

    # Keep the build machine's home and source folders out of the executables. This variable
    # replaces the rustflags in .cargo/config.toml, so the static CRT flag is repeated here.
    $env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static',
        "--remap-path-prefix=$env:USERPROFILE=home", "--remap-path-prefix=$root=fm") -join [char]0x1f
    # The same for the C code in aws-lc-sys (__FILE__ in its error messages).
    $env:CFLAGS = "/d1trimfile:$env:USERPROFILE\"
    $env:CXXFLAGS = $env:CFLAGS

    Write-Host '[1/4] cargo build --release' -ForegroundColor Cyan
    Invoke-Checked $cargo @('build', '--release', '--locked', '-j', "$Jobs")
    Invoke-Checked $cargo @('build', '--release', '--locked', '-j', "$Jobs",
        '--manifest-path', 'tools\mkmsi\Cargo.toml')
    $mkmsi = Join-Path $root 'tools\mkmsi\target\release\mkmsi.exe'

    Write-Host '[2/4] stage and sign executables' -ForegroundColor Cyan
    # Sign copies, so cargo's own output stays as it was built.
    $stage = Join-Path $root 'target\package-stage'
    New-Item -ItemType Directory -Force $stage | Out-Null
    foreach ($exe in 'fm.exe', 'fm-ai.exe', 'fm-dl.exe', 'fm-net.exe') {
        Copy-Item -Force (Join-Path $root "target\release\$exe") (Join-Path $stage $exe)
        Assert-SystemDllsOnly (Join-Path $stage $exe)
        Invoke-Sign (Join-Path $stage $exe)
    }
    # AI tool notes. Read by name from the source folder; mkmsi holds
    # the list, so the Chinese file name never appears in this ASCII script.
    $agent = Join-Path $root 'agent'
    # User documents, installed to docs\. The manual has a Chinese file name, so it is
    # found by pattern; mkmsi gives it its installed name.
    $manual = Get-ChildItem -LiteralPath (Join-Path $root 'docs') -Filter '*.html' |
        Where-Object Name -notin 'THIRD-PARTY-LICENSES.html', 'user-guide.html'
    if (@($manual).Count -ne 1) { throw 'expected exactly one user manual in docs\' }
    $licenses = Join-Path $root 'docs\THIRD-PARTY-LICENSES.html'
    $documents = @('--manual', $manual.FullName, '--licenses', $licenses)
    $manualEn = Join-Path $root 'docs\user-guide.html'
    if (Test-Path -LiteralPath $manualEn) { $documents += '--manual-en', $manualEn }

    Write-Host '[3/4] build MSI package' -ForegroundColor Cyan
    New-Item -ItemType Directory -Force $OutDir | Out-Null
    Invoke-Checked $mkmsi (@('build', '--version', $MsiVersion, '--exe-dir', $stage,
        '--agent-dir', $agent, '--icon', (Join-Path $root 'assets\fm.ico'), '--out', $OutDir
        ) + $documents)
    foreach ($msi in Get-ChildItem -LiteralPath $OutDir -Filter "*FM-*$MsiVersion-x64.msi") {
        Invoke-Sign $msi.FullName
    }

    Write-Host '[4/4] release list' -ForegroundColor Cyan
    $listArguments = @('list', '--version', $MsiVersion, '--exe-dir', $stage,
        '--agent-dir', $agent, '--out', $OutDir, '--commit', $commit) + $documents
    if ($dirty) { $listArguments += '--dirty' }
    if ($env:FM_SIGN_COMMAND) { $listArguments += '--signed' }
    if ($isTest) { $listArguments += '--test' }
    Invoke-Checked $mkmsi $listArguments

    if (-not $env:FM_SIGN_COMMAND) {
        Write-Host 'NOT SIGNED (FM_SIGN_COMMAND is not set).' -ForegroundColor Yellow
    }
    if ($dirty) {
        Write-Host 'Working tree has uncommitted changes; the list says so.' -ForegroundColor Yellow
    }
    Write-Host "Output: $OutDir"
}
finally {
    Pop-Location
}

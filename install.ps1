param(
    [Parameter(Mandatory=$true)][string]$GameDir,
    [string]$FontFamily = "Microsoft YaHei",
    [switch]$DebugLog
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$ExePath = Join-Path $GameDir "Cat Goes Fishing.exe"
$DataWin = Join-Path $GameDir "data.win"

if (-not (Test-Path -LiteralPath $ExePath) -or -not (Test-Path -LiteralPath $DataWin)) {
    throw "Game files not found in: $GameDir"
}

$ExpectedExeHash = "394517449A62D87B1E1038F9F1501B39F3847C9201DFA03D1A83EC783B623F15"
$ActualHash = (Get-FileHash -LiteralPath $ExePath -Algorithm SHA256).Hash
if ($ActualHash -ne $ExpectedExeHash) {
    Write-Warning "Cat Goes Fishing.exe SHA256 ($ActualHash) differs from tested Build 15262279 ($ExpectedExeHash)."
    Write-Warning "The loader will perform prologue signature checks and safely skip hooks if incompatible."
}

# Build version.dll if not already present (or if cargo is available)
$DllPath = Join-Path $RepoRoot "loader\target\release\version.dll"
$ReleaseDll = Join-Path $RepoRoot "version.dll"
if (Test-Path -LiteralPath $ReleaseDll) {
    $SrcDll = $ReleaseDll
} elseif (Get-Command cargo -ErrorAction SilentlyContinue) {
    Write-Host "Building version.dll (Rust release)..."
    Push-Location (Join-Path $RepoRoot "loader")
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally {
        Pop-Location
    }
    $SrcDll = $DllPath
} elseif (Test-Path -LiteralPath $DllPath) {
    $SrcDll = $DllPath
} else {
    throw "Prebuilt version.dll not found and cargo is not installed."
}

# Merge modular lang files and build local zhCN/data.win
Write-Host "Merging translation files..."
python (Join-Path $RepoRoot "tools\merge_lang.py")
if ($LASTEXITCODE -ne 0) { throw "merge_lang.py failed" }

$LangJson = Join-Path $RepoRoot "lang\zh-CN.json"
$OutZhDir = Join-Path $GameDir "zhCN"
New-Item -ItemType Directory -Force -Path $OutZhDir | Out-Null

Write-Host "Generating localized font atlas & zhCN\data.win (font: $FontFamily)..."
python (Join-Path $RepoRoot "tools\patch_datawin.py") `
    --input $DataWin `
    --lang $LangJson `
    --output (Join-Path $OutZhDir "data.win") `
    --font $FontFamily
if ($LASTEXITCODE -ne 0) { throw "patch_datawin.py failed" }

Copy-Item -LiteralPath $SrcDll -Destination (Join-Path $GameDir "version.dll") -Force
Copy-Item -LiteralPath $LangJson -Destination (Join-Path $OutZhDir "zh-CN.json") -Force

$DebugFlag = Join-Path $OutZhDir "debug.flag"
if ($DebugLog) {
    New-Item -ItemType File -Force -Path $DebugFlag | Out-Null
} elseif (Test-Path -LiteralPath $DebugFlag) {
    Remove-Item -LiteralPath $DebugFlag -Force
}

Write-Host ""
Write-Host "Installation complete! Original Cat Goes Fishing.exe and data.win were NOT modified." -ForegroundColor Green
Write-Host "Launch the game from Steam normally. Run uninstall.ps1 to revert anytime."

param(
    [Parameter(Mandatory=$true)][string]$GameDir
)

$ErrorActionPreference = "Stop"
$Dll = Join-Path $GameDir "version.dll"
$ZhDir = Join-Path $GameDir "zhCN"

if (Test-Path -LiteralPath $Dll) {
    Remove-Item -LiteralPath $Dll -Force
    Write-Host "Removed $Dll"
} else {
    Write-Host "version.dll not found (already uninstalled)."
}

if (Test-Path -LiteralPath $ZhDir) {
    Remove-Item -LiteralPath $ZhDir -Recurse -Force
    Write-Host "Removed $ZhDir"
}

Write-Host "Uninstall complete. Game restored to original English state." -ForegroundColor Green

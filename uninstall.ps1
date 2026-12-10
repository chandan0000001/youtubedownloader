$ErrorActionPreference = "Stop"

Write-Host "=== ProTube Windows Uninstaller ===" -ForegroundColor Cyan
$BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
if (Test-Path $BinDir) {
    Remove-Item -Recurse -Force $BinDir
    Write-Host "Removed $BinDir"
}

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($UserPath) {
    $Cleaned = ($UserPath -split ";" | Where-Object { $_ -and $_ -ne $BinDir }) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $Cleaned, "User")
}

Write-Host "User data preserved in $env:LOCALAPPDATA\protube."

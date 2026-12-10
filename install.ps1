$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $RootDir

Write-Host "=== ProTube Windows Installer ===" -ForegroundColor Cyan

function Ensure-Command {
    param([string]$Cmd, [string]$WingetId)
    if (-not (Get-Command $Cmd -ErrorAction SilentlyContinue)) {
        if (Get-Command winget -ErrorAction SilentlyContinue) {
            Write-Host "Installing $Cmd via winget ($WingetId)..."
            winget install --id $WingetId --exact --accept-source-agreements --accept-package-agreements
        } else {
            Write-Error "Missing '$Cmd'. Please install $WingetId and re-run install.ps1."
        }
    }
}

Ensure-Command -Cmd "yt-dlp" -WingetId "yt-dlp.yt-dlp"
Ensure-Command -Cmd "ffmpeg" -WingetId "Gyan.FFmpeg"
Ensure-Command -Cmd "node" -WingetId "OpenJS.NodeJS.LTS"
Ensure-Command -Cmd "cargo" -WingetId "Rustlang.Rustup"

Write-Host "[1/3] Building frontend UI bundle..."
npm --prefix "$RootDir\ui" install
npm --prefix "$RootDir\ui" run build

Write-Host "[2/3] Compiling ProTube release binary..."
cargo build --release --manifest-path "$RootDir\Cargo.toml"

$BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
Copy-Item "$RootDir\target\release\protube.exe" (Join-Path $BinDir "protube.exe") -Force
Copy-Item "$RootDir\target\release\hermes.exe" (Join-Path $BinDir "hermes.exe") -Force

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not ($UserPath -split ";" | Where-Object { $_ -eq $BinDir })) {
    [Environment]::SetEnvironmentVariable("Path", "$UserPath;$BinDir", "User")
    Write-Host "Added $BinDir to User PATH. Restart your terminal to use 'protube'."
}

Write-Host "Done! Installed to $BinDir\protube.exe" -ForegroundColor Green
Write-Host "Run terminal mode:    protube"
Write-Host "Run browser mode:     protube --port 5050"
Write-Host "Run secure phone LAN: protube --port 5050 --lan"

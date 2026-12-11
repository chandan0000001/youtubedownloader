$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $RootDir

Write-Host "=== ProTube Windows Developer Build ===" -ForegroundColor Cyan

function Refresh-SessionPath {
    $MachinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $env:Path = "$MachinePath;$UserPath"
}

function Ensure-Command {
    param([string]$Cmd, [string]$WingetId, [string]$ExtraArgs = "")
    if (-not (Get-Command $Cmd -ErrorAction SilentlyContinue)) {
        if (Get-Command winget -ErrorAction SilentlyContinue) {
            Write-Host "Installing $Cmd via winget ($WingetId)..."
            if ($ExtraArgs) {
                winget install --id $WingetId --exact --accept-source-agreements --accept-package-agreements --override $ExtraArgs
            } else {
                winget install --id $WingetId --exact --accept-source-agreements --accept-package-agreements
            }
            Refresh-SessionPath
        } else {
            Write-Error "Missing '$Cmd'. Please install $WingetId and re-run install.ps1."
        }
    }
}

# 1. Check Visual Studio C++ Build Tools (required by Rust MSVC linker & bundled C crates)
$VsWhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$HasCppTools = $false
if (Get-Command cl.exe -ErrorAction SilentlyContinue) {
    $HasCppTools = $true
} elseif (Test-Path $VsWhere) {
    $VsInstall = & $VsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($VsInstall) { $HasCppTools = $true }
}

if (-not $HasCppTools) {
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        Write-Host "Installing Microsoft Visual Studio C++ Build Tools (required for Rust MSVC)..."
        winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --accept-source-agreements --accept-package-agreements --override "--wait --quiet --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
        Refresh-SessionPath
    } else {
        Write-Error "Missing Microsoft C++ Build Tools. Install Visual Studio Build Tools (Desktop development with C++) and re-run install.ps1."
    }
}

# 2. Ensure CMake, yt-dlp, FFmpeg, Node.js, and Rustup
Ensure-Command -Cmd "cmake" -WingetId "Kitware.CMake"
Ensure-Command -Cmd "yt-dlp" -WingetId "yt-dlp.yt-dlp"
Ensure-Command -Cmd "ffmpeg" -WingetId "Gyan.FFmpeg"
Ensure-Command -Cmd "node" -WingetId "OpenJS.NodeJS.LTS"
Ensure-Command -Cmd "cargo" -WingetId "Rustlang.Rustup"

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if (Test-Path $CargoBin) {
        $env:Path = "$CargoBin;$env:Path"
    }
}

Write-Host "[1/3] Building frontend UI bundle..."
npm --prefix "$RootDir\ui" ci
if ($LASTEXITCODE -ne 0) { throw "Frontend dependency installation failed." }
npm --prefix "$RootDir\ui" run build
if ($LASTEXITCODE -ne 0) { throw "Frontend build failed." }

Write-Host "[2/3] Compiling ProTube release binary..."
cargo build --release --locked --manifest-path "$RootDir\Cargo.toml"
if ($LASTEXITCODE -ne 0) { throw "Rust build failed." }

$BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
Copy-Item "$RootDir\target\release\protube.exe" (Join-Path $BinDir "protube.exe") -Force

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not ($UserPath -split ";" | Where-Object { $_ -eq $BinDir })) {
    [Environment]::SetEnvironmentVariable("Path", "$UserPath;$BinDir", "User")
    Write-Host "Added $BinDir to User PATH. Restart your terminal to use 'protube'."
}

Write-Host "Done! Installed to $BinDir\protube.exe" -ForegroundColor Green
Write-Host "Run terminal mode:    protube"
Write-Host "Run browser mode:     protube --port 5050"
Write-Host "Run secure phone LAN: protube --port 5050 --lan"

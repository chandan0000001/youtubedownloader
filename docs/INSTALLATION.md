# Installation, Dependencies & Configuration Guide

## 1. Prerequisites

`ProTube` uses two runtime media tools and three build-time components:

| Dependency | Purpose | When Needed |
| :--- | :--- | :--- |
| **`yt-dlp`** | Extracts YouTube, Playlist, YT Music, and fallback Instagram/X streams | Runtime only |
| **`ffmpeg`** | Remuxes 1080p/4K video+audio into MP4, encodes MP3/M4A/WAV, embeds cover art | Runtime only |
| **Rust (`cargo` / `rustc`)** | Compiles `crates/core` and `crates/protube` | Build from source only |
| **C/C++ Toolchain (`gcc` / VS C++ Build Tools) + `cmake`** | Links bundled SQLite (`libsqlite3-sys`) and TLS crypto (`aws-lc-sys`) | Build from source only |
| **Node.js + `npm`** | Installs React/Vite/Tailwind packages and builds `ui/dist` | Build from source only |

Once compiled, `ui/dist`, SQLite, and TLS crypto are embedded directly inside the single `protube` / `protube.exe` binary. Prebuilt GitHub Release binaries do **not** require Rust, Node.js, or a C++ compiler on the target machine.

---

## 2. Automated Install, Version Check & Uninstall

### Linux / macOS
```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
chmod +x install.sh
./install.sh
```
Verify installation and inspect the embedded commit SHA:
```bash
protube --version
protube --build-info
```
To uninstall cleanly (preserving your SQLite database, settings, and download history):
```bash
./uninstall.sh
```

### Windows (PowerShell)
```powershell
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
.\install.ps1
```
Verify installation:
```powershell
protube --version
protube --build-info
```
To uninstall cleanly (preserving `%LOCALAPPDATA%\protube` settings and history):
```powershell
.\uninstall.ps1
```

---

## 3. Manual Setup by OS

### Arch Linux
```bash
sudo pacman -S --needed base-devel cmake rust nodejs npm yt-dlp ffmpeg git
npm --prefix ui install && npm --prefix ui run build
cargo build --release --locked
cp target/release/protube ~/.local/bin/protube
```

### Fedora
```bash
sudo dnf install -y @development-tools cmake gcc gcc-c++ git nodejs npm yt-dlp ffmpeg
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
npm --prefix ui install && npm --prefix ui run build
cargo build --release --locked
cp target/release/protube ~/.local/bin/protube
```

### Ubuntu / Debian
```bash
sudo apt update
sudo apt install -y curl git ffmpeg nodejs npm python3-pip build-essential cmake pkg-config
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
python3 -m pip install --user -U yt-dlp
npm --prefix ui install && npm --prefix ui run build
cargo build --release --locked
cp target/release/protube ~/.local/bin/protube
```

### Windows (Manual)
```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --quiet --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install Kitware.CMake yt-dlp.yt-dlp Gyan.FFmpeg OpenJS.NodeJS.LTS Rustlang.Rustup
npm --prefix ui install
npm --prefix ui run build
cargo build --release --locked
```

---

## 4. Environment Variables (`PROTUBE_*`)

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `PROTUBE_DATA_DIR` | `~/.local/share/protube` (`%LOCALAPPDATA%\protube`) | SQLite database, cross-process lease state, and LAN TLS certificates |
| `PROTUBE_CONFIG_DIR` | `~/.config/protube` | Configuration directory |
| `PROTUBE_CACHE_DIR` | `~/.cache/protube` | Managed instance temporary/staging directory (`protube_inst_*`) |
| `PROTUBE_MAX_PENDING` | `32` | Maximum bounded pending-job queue depth |
| `PROTUBE_TEMP_TTL_SECS` | `1800` (30 min) | Retention period for interrupted/resumable temp files |
| `PROTUBE_SERVED_TTL_SECS` | `600` (10 min) | Post-delivery retention before eviction eligibility |
| `PROTUBE_TEMP_MAX_BYTES` | `4294967296` (4 GiB) | Cross-process temporary storage ceiling before rejecting/evicting |
| `PROTUBE_MIN_FREE_DISK_BYTES` | `1073741824` (1 GiB) | Minimum host filesystem reserve maintained during capacity checks |
| `PROTUBE_UNKNOWN_SIZE_RESERVATION_BYTES` | `268435456` (256 MiB) | Conservative reservation floor when stream size metadata is absent |
| `PROTUBE_MAX_METADATA_BYTES` | `8388608` (8 MiB) | Maximum streamed metadata payload size (`net_guard.rs`) |
| `PROTUBE_METADATA_TIMEOUT_SECS` | `45` | Timeout for `yt-dlp` metadata inspection |
| `PROTUBE_INACTIVITY_TIMEOUT_SECS` | `120` | Stall watchdog for active downloads (resets on byte progress) |
| `PROTUBE_DISABLE_YTDLP_PROXY` | unset (`0`) | Set `1` to bypass ProTube's SSRF proxy (compatibility opt-out; lowers isolation) |
| `PROTUBE_INSECURE_HTTP` | `0` | Opt-in to plain HTTP in `--lan` mode (`1` to enable) |
| `PROTUBE_BANNER_THEME` | `rgb_fade` | Override terminal banner gradient (`rgb_fade`, `aurora`, `classic_purple`, `monochrome`) |
| `PROTUBE_NO_UPDATE_CHECK` | unset | Set to skip interactive startup update check |
| `PROTUBE_UPDATE_TIMEOUT_SECS` | *(v0.1.4+, unreleased)* | HTTP request timeout for background update checks |
| `PROTUBE_UPDATE_CACHE_TTL_SECS` | *(v0.1.4+, unreleased)* | SQLite shared update-check cache TTL (default `300` seconds) |
| `NO_COLOR` | unset | Disable terminal ANSI color & OSC 8 hyperlink escapes (`no-color.org` standard) |

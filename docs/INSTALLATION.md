# Installation, Dependencies & Migration Guide

## 1. Prerequisites

`ProTube` uses two runtime media tools and two build-time toolchains:

| Dependency | Purpose | When Needed |
| :--- | :--- | :--- |
| **`yt-dlp`** | Extracts YouTube, Playlist, YT Music, and fallback Instagram/X streams | Runtime |
| **`ffmpeg`** | Remuxes 1080p/4K video+audio into MP4, encodes MP3/M4A/WAV, embeds cover art | Runtime |
| **Rust (`cargo` / `rustc`)** | Compiles `crates/core` and `crates/protube` | Build time |
| **Node.js + `npm`** | Installs React/Vite/Tailwind packages and builds `ui/dist` | Build time |

Once compiled, `ui/dist` is embedded directly inside the single `protube` binary via `rust-embed`.

---

## 2. Automated Install & Uninstall

### Linux / macOS
```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
chmod +x install.sh
./install.sh
```
To uninstall binaries (preserving your SQLite history/settings):
```bash
./uninstall.sh
```

### Windows (PowerShell)
```powershell
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
.\install.ps1
```
To uninstall binaries (preserving `%LOCALAPPDATA%\protube`):
```powershell
.\uninstall.ps1
```

---

## 3. Manual Setup by OS

### Arch Linux
```bash
sudo pacman -S --needed rust nodejs npm yt-dlp ffmpeg git
npm --prefix ui install && npm --prefix ui run build
cargo build --release
cp target/release/protube ~/.local/bin/protube
```

### Ubuntu / Debian
```bash
sudo apt update
sudo apt install -y curl git ffmpeg nodejs npm python3-pip build-essential pkg-config
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
python3 -m pip install --user -U yt-dlp
npm --prefix ui install && npm --prefix ui run build
cargo build --release
```

### Windows (Manual)
```powershell
winget install yt-dlp.yt-dlp Gyan.FFmpeg OpenJS.NodeJS.LTS Rustlang.Rustup
npm --prefix ui install
npm --prefix ui run build
cargo build --release
```

---

## 4. Environment Variables (`PROTUBE_*`)

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `PROTUBE_DATA_DIR` | `~/.local/share/protube` (`%LOCALAPPDATA%\protube`) | SQLite database and LAN TLS certificates |
| `PROTUBE_CONFIG_DIR` | `~/.config/protube` | Configuration directory |
| `PROTUBE_CACHE_DIR` | `~/.cache/protube` | Temporary `SendToDevice` staging files |
| `PROTUBE_MAX_PENDING` | `32` | Maximum bounded pending-job queue depth |
| `PROTUBE_TEMP_TTL_SECS` | `1800` (30 min) | Retention period for interrupted/resumable temp files |
| `PROTUBE_TEMP_MAX_BYTES` | `4294967296` (4 GiB) | Max total temporary cache storage before LRU eviction |
| `PROTUBE_METADATA_TIMEOUT_SECS` | `45` | Timeout for `yt-dlp` metadata inspection |
| `PROTUBE_INACTIVITY_TIMEOUT_SECS` | `120` | Stall watchdog for active downloads (resets on progress) |
| `PROTUBE_INSECURE_HTTP` | `0` | Opt-in to plain HTTP in `--lan` mode (`1` to enable) |

---

## 5. Legacy Migration (`hermes` / `ytDownloader` -> `ProTube`)

On startup, `protube-core` (`migration::migrate_default_if_needed`) checks whether `protube/db.sqlite` already exists:
1. If `protube/db.sqlite` does **not** exist and a legacy database (`hermes/db.sqlite` or `ytDownloader/db.sqlite`) is found, it atomically copies the database and any WAL/SHM sidecars into `protube/`.
2. If `protube/db.sqlite` **already exists** alongside a legacy DB, ProTube detects the conflict, keeps the existing ProTube database untouched, and logs a warning without overwriting any data.
3. A deprecated `hermes` executable alias is installed alongside `protube` during the transition period.

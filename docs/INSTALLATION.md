# Installation & Dependency Guide

## 1. Dependencies Overview

`HERMES // ytDownloader` has two runtime external tools and two build-time toolchains:

| Dependency | Purpose | When Needed |
| :--- | :--- | :--- |
| **`yt-dlp`** | Extracts YouTube, Playlist, YT Music, and fallback Instagram/X streams | Runtime |
| **`ffmpeg`** | Remuxes 1080p/4K video+audio into MP4, encodes MP3/M4A/WAV, embeds cover art | Runtime |
| **Rust (`cargo` / `rustc`)** | Compiles `crates/core` and `crates/ytDownloader` | Build time |
| **Node.js + `npm`** | Downloads React/Vite/Tailwind packages (`ui/node_modules`) and builds `ui/dist` | Build time |

> Note: Once compiled, `ui/dist` is embedded directly inside the single `ytDownloader` binary via `rust-embed`. At runtime you only need the `ytDownloader` binary + `yt-dlp` + `ffmpeg`.

---

## 2. Quick Install After `git clone`

```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
chmod +x install.sh
./install.sh
```

What `./install.sh` does:
1. Checks for `yt-dlp`, `ffmpeg`, `cargo`, and `npm` (installs missing packages automatically on Arch Linux via `sudo pacman -S --needed`).
2. Runs `npm --prefix ui install && npm --prefix ui run build` to download JS dependencies and bundle `ui/dist`.
3. Runs `cargo build --release` to download Rust crates from crates.io and compile `target/release/ytDownloader`.
4. Copies `target/release/ytDownloader` to `~/.local/bin/ytDownloader`.

---

## 3. Platform-Specific Prerequisites

### Arch Linux
```bash
sudo pacman -S --needed rust nodejs npm yt-dlp ffmpeg git
```

### Ubuntu / Debian
```bash
sudo apt update
sudo apt install -y curl git ffmpeg nodejs npm python3-pip build-essential pkg-config
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
python3 -m pip install --user -U yt-dlp
```

### Fedora
```bash
sudo dnf install -y rust cargo nodejs npm yt-dlp ffmpeg git
```

---

## 4. Running Tests & Development Mode

Run unit tests:
```bash
cargo test --workspace
```

Run frontend dev server with hot reload (paired with backend on port `5050`):
```bash
# Terminal 1
cargo run -p ytDownloader -- --port 5050 --no-open

# Terminal 2
npm --prefix ui run dev
```

---

## 5. Browser Cookies (Optional — Age-Gated / Private Content)

Open **Settings** in the Web UI (`ytDownloader --port 5050`) and select:
- **Chrome / Brave / Firefox / Chromium** (uses `--cookies-from-browser`), or
- **Custom `cookies.txt` File** (uses `--cookies <path>`).

Settings and download history are persisted locally in `~/.local/share/ytDownloader/db.sqlite`.

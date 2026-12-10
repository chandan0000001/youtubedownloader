# ProTube

> Single-binary **Rust + React** media & playlist downloader for **Terminal**, **Browser**, and **Mobile** — cross-platform for **Linux** (Arch, Ubuntu, Fedora), **macOS**, and **Windows**.

## Download studio

Run `protube` for the terminal or `protube --port 5050` for the browser. Both show download progress and share saved settings and download history, while each process manages its own live queue and isolated temporary folder.

![ProTube browser download studio with the Night shift artwork](assets/download-studio.webp)

Use the arrows below the browser artwork to switch between two illustrated loops and three ASCII characters. The pause control stops the current scene. The studio also respects the device’s reduced-motion setting.

## Key Features

| Category | Capabilities |
| :--- | :--- |
| **YouTube & Shorts** | `144p`–`2160p` (4K) MP4 (`Title [1080p].mp4` collision-safe non-clobbering filenames) |
| **Playlist Downloader** | Fast `--flat-playlist` inspection, **All / Range (`1-5,8`) / Checkbox** selection, concurrent batch queue into `~/Downloads/<Playlist Name>/` |
| **YouTube Music** | `music.youtube.com` links, `MP3` / `M4A` / `WAV` (`128k`, `192k`, `320k`) with embedded cover art |
| **Instagram & X (Twitter)** | Reels, posts, photos, GIFs, and multi-item carousels with SSRF-protected HTTP extraction + `yt-dlp` fallback |
| **Terminal Mode (`protube`)** | Pixel lettering, `[s]` Settings and `[h]` History shortcuts, animated cassette reels during downloads, live `Downloaded / Remaining / Total`, `Stage`, `Speed`, `ETA`, `Elapsed` |
| **Organized Storage (`ProDownloader`)** | Saves to `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X}` (auto-recreates deleted folders; toggleable in Settings) |
| **Secure LAN & Mobile (`--lan`)** | Mandatory 8-char cryptographic pairing codes, `HttpOnly; SameSite=Strict` session cookies, CSRF tokens, brute-force lockout, and auto-generated **LAN HTTPS** TLS certificates |
| **Resumable Delivery (RFC 9110)** | Full `Range`, `If-Range`, `HEAD`, suffix ranges, >4 GB streaming, and lifecycle-aware temp cleanup that protects active/resumed transfers |
| **Windows & Linux Native** | Process-group isolation on Unix (`SIGTERM` -> `SIGKILL`), Job Objects / tree kill on Windows, reserved-name path guards, and PowerShell/Bash installers |

---

## How It Works (Architecture)

![ProTube workflow](assets/workflow-motion.gif)

```mermaid
flowchart TD
    Input["Supported Media URL"] --> Guard["detector.rs + net_guard.rs: Strict Host, SSRF & DNS Pinning"]
    Guard -->|YouTube / YT Music| YT["youtube.rs: yt-dlp + FFmpeg"]
    Guard -->|Playlist ?list=| PL["playlist.rs: Flat Inspect + Batch Semaphore"]
    Guard -->|Instagram| IG["instagram.rs: Validated Embed/GraphQL -> yt-dlp"]
    Guard -->|X / Twitter| TW["twitter.rs: Validated vx/fxtwitter -> yt-dlp"]

    YT & PL & IG & TW --> Queue["queue.rs: Bounded Dynamic Scheduler + SlotGuard"]

    Queue -->|Terminal Mode| CLI["cli.rs: Cassette reels + transfer progress -> Downloads"]
    Queue -->|Web / Phone Mode| Web["web.rs (Axum + Auth/TLS): SSE + RFC 9110 Range -> Laptop or Phone"]
```

```mermaid
sequenceDiagram
    participant Client as Browser / Phone
    participant Auth as Auth Middleware + TLS
    participant Sched as Bounded Dynamic Scheduler
    participant Proc as Subprocess Tree (yt-dlp + FFmpeg)

    Client->>Auth: POST /api/auth/pair (8-char pairing code)
    Auth-->>Client: Set-Cookie protube_session (HttpOnly, Secure, SameSite=Strict) + CSRF token
    Client->>Auth: POST /api/jobs (Cookie + X-ProTube-Csrf + Same-Origin)
    Auth->>Sched: Validate URL/SSRF & approved output_dir (RequestOrigin::Remote)
    Sched->>Proc: Dispatch when active_count < max_concurrency (process group / Job Object)
    loop Real-time Progress
        Proc-->>Sched: DL_PROG bytes, total, speed, eta (inactivity watchdog reset)
        Sched-->>Client: SSE Event (Done MB / Left MB)
    end
    Client->>Auth: GET /api/jobs/:id/file (Range: bytes=...)
    Auth-->>Client: 206 Partial Content (TransferGuard protects file during stream)
```

---

## Installation (Clone & Auto-Download Dependencies)

> **Standalone Binary vs. Building From Source:**
> - **Running a compiled `protube` / `protube.exe` binary:** Self-contained (embedded UI + bundled SQLite + bundled TLS). Only `yt-dlp` and `ffmpeg` are needed at runtime — **no Rust, Node.js, or C++ compiler required**.
> - **Building from source (`git clone`):** Requires Rust, Node.js, and a C/C++ linker (`gcc` + `cmake` on Linux; **Visual Studio C++ Build Tools + CMake** on Windows). Both `install.sh` and `install.ps1` check and install missing prerequisites automatically.

### Linux & macOS (One-Command Install)

```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
chmod +x install.sh
./install.sh
```

### Windows (PowerShell)

```powershell
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
.\install.ps1
```

`install.sh` / `install.ps1` automatically checks/installs missing prerequisites (`yt-dlp`, `ffmpeg`, `rust`, `nodejs`/`npm`), builds the embedded frontend (`ui/dist`), compiles the release binary `protube`, and installs it to `~/.local/bin/` (Linux/macOS) or `%LOCALAPPDATA%\ProTube\bin\` (Windows).

See **[Installation & Configuration Guide](docs/INSTALLATION.md)** for manual steps and uninstall instructions (`./uninstall.sh` / `.\uninstall.ps1`).

---

## Usage

### 1. Terminal Mode (Default)
```bash
protube
```
- Prompts for a supported YouTube, Playlist, YouTube Music, Instagram, or X URL — or type `u` to update, `s` for Settings, `h` for History, `q` to quit (or launch settings directly via `protube --settings`).
- Saves organized files under `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X}` (automatically recreating folders if deleted).
- Automatically downloads each playlist video at the highest available resolution up to your chosen max tier (labeling actual `[2160p]` / `[1080p]` / `[360p]` in each file name) and blocks active livestreams or upcoming premieres until finished.
- Shows a moving cassette during downloads with downloaded, remaining, and total bytes, speed, ETA, and elapsed time.
- Direct invocation:
  ```bash
  protube "https://youtu.be/sRWcJrMTtMI"
  protube --playlist "https://www.youtube.com/playlist?list=..."
  ```

### 2. Local Browser Mode (`--port`)
```bash
protube --port 5050
```
- Binds strictly to `127.0.0.1:5050` (loopback only) and opens your browser automatically (pass `--no-open` to skip).

### 3. Secure Mobile / Wi-Fi LAN Mode (`--lan`)
```bash
protube --port 5050 --lan
```
- Automatically enables **HTTPS** with a locally generated ECDSA P-256 certificate (printing the SHA-256 fingerprint in your terminal) or loads custom certs via `--tls-cert` and `--tls-key`.
- Enforces **mandatory device pairing**: prints a short-lived 8-character cryptographic pairing code + QR code in the terminal. Press **Enter** anytime in the terminal to generate a fresh pairing code.
- Exchanges pairing codes for `HttpOnly; SameSite=Strict; Secure` session cookies and CSRF tokens (never placed in URL query strings).
- If plain HTTP is explicitly required for compatibility on trusted LANs, pass `--allow-insecure-http` (or `PROTUBE_INSECURE_HTTP=1`).

### 4. Updating ProTube to the Latest Version

> **CI/CD & Release Fallback Policy:** Automated release builds (`latest` and `v*`) run via **CircleCI** (`.circleci/config.yml` and `.circleci/continue_config.yml`). Automatic GitHub Actions triggers are disabled because GitHub Actions runner billing is not relied on (retained only as a manual `workflow_dispatch` reference). **If prebuilt releases or CI runners are ever unavailable, the guaranteed end fallback is cloning directly from GitHub (`git clone`) and building from source.**

#### Option A: Automatic Built-In Updater
```bash
# Show installed version and embedded build commit SHA
protube --version
protube --build-info

# Check if a newer compatible release is published on GitHub
protube --check-update

# Download, verify SHA-256, stage, and install the latest published release
protube update

# Safe managed source rebuild fallback (verifies repo origin, cleanliness, and confirms first)
protube update --manual
```
In interactive terminal mode (`protube`), startup checks published GitHub Releases and offers `[U] Update now`, `[S] Skip for now`, or `[M] Manual update` when a newer compatible build is ready. You can also customize terminal colors (`RGB Fade`, `Aurora`, `Classic Purple`, or `Monochrome`) in Settings (`[s]` or `protube --settings`).

#### Option B: End Fallback — `git clone` from GitHub (Always Works)
If prebuilt binaries or CI/GitHub Actions are unavailable, clone directly from GitHub and run the installer for your OS:

```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
```
* **Linux / macOS:** `./install.sh`
* **Windows (PowerShell):** `.\install.ps1`

*(If you already have an existing cloned `youtubedownloader` folder, run `git pull --ff-only origin main` inside it and re-run `./install.sh` or `.\install.ps1`.)*

#### Option C: Update Without Cloning Fresh (`git init`)
From any empty folder, initialize Git, fetch `main`, and install:

```bash
mkdir protube-update && cd protube-update
git init
git remote add origin https://github.com/chandan0000001/youtubedownloader.git
git fetch origin main
git checkout -f -B main origin/main
```
Then run `./install.sh` (Linux/macOS) or `.\install.ps1` (Windows PowerShell).

---

## Documentation Hub

- **[Installation, Dependencies & Configuration Guide](docs/INSTALLATION.md)**
- **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**

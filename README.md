# ProTube

> Single-binary **Rust + React** media & playlist downloader for **Terminal**, **Browser**, and **Mobile** — cross-platform for **Linux** (Arch, Ubuntu/Debian, Fedora), **macOS**, and **Windows**.
>
> **Release candidate / target version:** `v0.1.4` (`v0.1.3` on `main`)

## Download studio

Run `protube` for the interactive terminal studio or `protube --port 5050` for the local browser UI. Both share SQLite-backed settings, download history, and cross-process storage reservations, while each instance maintains its own live job queue and private temporary workspace (`0o700` on Unix).

![ProTube browser download studio with the Night shift artwork](assets/download-studio.webp)

Use the arrows below the browser artwork to switch between two illustrated loops and three ASCII characters. The pause control stops the current scene, and reduced-motion preferences are respected automatically.

## Key Features

| Category | Capabilities |
| :--- | :--- |
| **YouTube & Shorts** | `144p`–`2160p` (4K) MP4 (`Title [1080p].mp4` collision-safe non-clobbering filenames), blocks active livestreams/upcoming premieres while allowing ended VODs |
| **Playlist Downloader** | Fast `--flat-playlist` inspection, **All / Range (`1-5,8`) / Checkbox** selection, automatic highest-available quality fallback per track, concurrent batch queue |
| **YouTube Music** | `music.youtube.com` links, `MP3` / `M4A` / `WAV` (`128k`, `192k`, `320k`) with embedded cover art |
| **Instagram & X (Twitter)** | Reels, posts, photos, MP4 animations, and multi-item carousels preserving best available source quality with SSRF-protected HTTP extraction + `yt-dlp` fallback |
| **Parallel Inspection & Peak Estimation** | URL/metadata extraction runs alongside host disk inspection, calculating simultaneous peak bytes across video+audio, muxing, and ZIP packaging |
| **Cross-Process Storage Coordination** | Shared SQLite lease & atomic reservation ledger (`storage_coord.rs`) prevents concurrent ProTube processes from overcommitting the same disk space |
| **OS Subprocess Sandboxing** | Linux uses `CLONE_NEWUSER \| CLONE_NEWNET`, `Landlock`, and an `AF_UNIX` SSRF bridge proxy (`strict_os`); Windows uses Job Objects + SSRF proxy (`ProxyCompatibility`, clearly labeled in diagnostics) |
| **Terminal Mode (`protube`)** | RGB Fade/Aurora/Purple/Monochrome banner, live parallel preparation steps, `[s]` Settings, `[h]` History, `[d]` Diagnostics, `[c]` Contact (`@coder_chandan`), `[u]` Update, `[q]` Quit, and animated cassette HUD |
| **Organized Storage (`ProDownloader`)** | Saves to `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X}` (auto-recreates deleted folders; toggleable in Settings) |
| **Secure LAN & Mobile (`--lan`)** | Mandatory 8-char cryptographic pairing codes, `HttpOnly; SameSite=Strict; Secure` session cookies, CSRF tokens, brute-force lockout, and auto-generated **LAN HTTPS** TLS certificates |
| **Resumable Delivery (RFC 9110)** | Full `Range`, `If-Range`, `HEAD`, suffix ranges, >4 GB ZIP64 streaming, and lifecycle-aware temp cleanup protecting active transfers |

---

## How It Works (Architecture)

![ProTube workflow](assets/workflow-motion.gif)

```mermaid
flowchart TD
    Input["Supported Media URL"] --> Prep["Parallel Prepare: detector.rs + metadata + storage_coord.rs"]
    Prep --> Guard["estimator.rs + storage_coord.rs: Atomic Peak Reservation & Free-Disk Reserve"]
    Guard -->|YouTube / YT Music| YT["youtube.rs: Sandboxed yt-dlp + Airgapped FFmpeg"]
    Guard -->|Playlist ?list=| PL["playlist.rs: Flat Inspect + Contained Output + Semaphore"]
    Guard -->|Instagram| IG["instagram.rs: SSRF-Pinned Embed/GraphQL -> Sandboxed yt-dlp"]
    Guard -->|X / Twitter| TW["twitter.rs: SSRF-Pinned vx/fxtwitter -> Sandboxed yt-dlp"]

    YT & PL & IG & TW --> Stage["Private Staging (0o700) + 400ms Storage Watchdog"]
    Stage --> Queue["queue.rs: Single Dynamic Scheduler + path_guard.rs Atomic Publish"]

    Queue -->|Terminal Mode| CLI["cli.rs: Live Telemetry + Cassette HUD -> Downloads"]
    Queue -->|Web / Phone Mode| Web["web.rs (Axum + Auth/TLS): SSE + RFC 9110 Range -> Laptop or Phone"]
```

For deep module maps, sequence diagrams, Linux vs. Windows sandbox guarantees, and documented residual security limits, see **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**.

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

`install.sh` / `install.ps1` automatically checks/installs missing prerequisites (`yt-dlp`, `ffmpeg`, `rust`, `nodejs`/`npm`), builds `ui/dist`, compiles `protube`, and installs it to `~/.local/bin/` (Linux/macOS) or `%LOCALAPPDATA%\ProTube\bin\` (Windows).

See **[Installation, Dependencies & Configuration Guide](docs/INSTALLATION.md)** for manual Arch/Ubuntu/Fedora/Windows steps, environment variables (`PROTUBE_*`), and uninstall instructions (`./uninstall.sh` / `.\uninstall.ps1`).

---

## Usage

### 1. Terminal Mode (Default)
```bash
protube
```
- Prompts for a supported YouTube, Playlist, YouTube Music, Instagram, or X URL — or use shortcuts:
  - `s` — **Settings** (download directory, folder organization, max concurrency, isolation mode, RGB banner theme)
  - `h` — **History**
  - `d` — **Diagnostics** (active OS sandbox capabilities, instance ID, cross-process storage leases & budget)
  - `c` — **Contact Developer** (`@coder_chandan` on Telegram)
  - `u` — **Update** ProTube
  - `q` — **Quit**
- Saves organized files under `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X}` (automatically recreating folders if deleted).
- Automatically downloads each playlist video at the highest available resolution up to your chosen max tier (labeling actual `[2160p]` / `[1080p]` / `[360p]` in each file name) and blocks active livestreams or upcoming premieres until finished.
- Shows parallel preparation steps and peak storage estimation before admitting each download, followed by a moving cassette HUD during transfer.
- Direct invocation:
  ```bash
  protube "https://youtu.be/sRWcJrMTtMI"
  protube --playlist "https://www.youtube.com/playlist?list=..."
  protube --settings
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

> **CI/CD & Release Fallback Policy:** Automated release builds (`latest` and `v*`) run via **CircleCI** (`.circleci/config.yml` and `.circleci/continue_config.yml`). **If prebuilt releases or CI runners are ever unavailable, the guaranteed fallback is cloning directly from GitHub (`git clone`) and building from source.**

#### Option A: Built-In Updater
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
In interactive terminal mode (`protube`), background startup discovery checks published GitHub Releases without blocking URL entry (`PROTUBE_UPDATE_CACHE_TTL_SECS=300` SQLite cache) and displays `[U] Update now`, `[S] Skip for now`, or `[M] Manual update` at safe UI boundaries when a newer compatible build is ready.

> **Introduced in `v0.1.4`:** Background non-blocking startup update discovery with shared SQLite check caching, non-interrupting TTY notification scheduling, clickable OSC 8 terminal contact URLs (`https://t.me/coder_chandan`), and per-release changelog extraction in CI manifests.

#### Option B: End Fallback — `git clone` from GitHub
```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
```
* **Linux / macOS:** `./install.sh`
* **Windows (PowerShell):** `.\install.ps1`

*(Inside an existing checkout, run `git pull --ff-only origin main` and re-run `./install.sh` or `.\install.ps1`.)*

#### Option C: Update Without Cloning Fresh (`git init`)
```bash
mkdir protube-update && cd protube-update
git init
git remote add origin https://github.com/chandan0000001/youtubedownloader.git
git fetch origin main
git checkout -f -B main origin/main
```
Then run `./install.sh` (Linux/macOS) or `.\install.ps1` (Windows PowerShell).

---

## Known Security & Resource Limitations (`v0.1.4`)

- **Soft Storage Quotas:** Cross-process SQLite reservations and ~400 ms directory monitoring enforce bounded capacity at admission and abort over-limit transfers, rather than kernel block-level quotas (`cgroups`/`setrlimit`); rapid bursts may briefly overshoot before process termination.
- **Windows vs. Linux Isolation:** On Linux hosts with user namespaces and Landlock ABI support, `yt-dlp` and `ffmpeg` run inside strict OS network/filesystem sandboxes (`StrictOs`). On Windows (or Linux kernels disabling unprivileged user namespaces in compatibility mode), ProTube uses Job Object lifecycle management plus local proxy configuration (`ProxyCompatibility`), which is not equivalent to OS-enforced network namespace isolation.
- **Subprocess String Paths:** Rust verifies ancestors, handles, and staging directories before launching `yt-dlp`/`ffmpeg`, whereas the external media tools open passed path strings rather than inherited directory file descriptors.

---

## Documentation Hub

- **[Installation, Dependencies & Configuration Guide](docs/INSTALLATION.md)**
- **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**
- **[Changelog](CHANGELOG.md)**

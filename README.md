# ProTube

> Single-binary **Rust + React** media & playlist downloader for **Terminal**, **Browser**, and **Mobile** — cross-platform for **Linux** (Arch, Ubuntu, Fedora), **macOS**, and **Windows**.

```text
  ▄███▄   ▄█▄   ▄███▄    ProTube // Terminal · Browser · Mobile
   ▀█████▄███▄█████▀     YouTube · Playlists · YT Music · IG · X
     ▀███▀ █ ▀███▀       `protube` (CLI)  |  `protube --port 5050` (Web/Phone)
       ▀  ▄█▄  ▀         Encrypted LAN HTTPS · Pairing Auth · RFC 9110 Range
```

---

## Motion Graphics & Live Previews

### End-to-End Architecture Flow
![ProTube Workflow Motion Graphic](assets/workflow-motion.gif)

### Terminal Mode — Black `01` Binary ASCII + Byte Telemetry HUD
![Terminal Mode Demo](assets/terminal-demo.gif)

### Browser & Mobile Mode — Colored ASCII Glyph Stage (`Medusa`, `ProTube`, `Butterfly`, `Rocket`)
![Browser & Mobile Colored ASCII Demo](assets/browser-ascii.gif)

---

## Key Features

| Category | Capabilities |
| :--- | :--- |
| **YouTube & Shorts** | `144p`–`2160p` (4K) MP4 (`Title [1080p].mp4` collision-safe non-clobbering filenames) |
| **Playlist Downloader** | Fast `--flat-playlist` inspection, **All / Range (`1-5,8`) / Checkbox** selection, concurrent batch queue into `~/Downloads/<Playlist Name>/` |
| **YouTube Music & Search** | `music.youtube.com` links or plain-text song search (`ytsearch`), `MP3` / `M4A` / `WAV` (`128k`, `192k`, `320k`) with embedded cover art |
| **Instagram & X (Twitter)** | Reels, posts, photos, GIFs, and multi-item carousels with SSRF-protected HTTP extraction + `yt-dlp` fallback |
| **Terminal Mode (`protube`)** | Interactive prompts, black `01` animated ASCII field, live `Downloaded / Remaining / Total`, `Stage`, `Speed`, `ETA`, `Elapsed` |
| **Secure LAN & Mobile (`--lan`)** | Mandatory 8-char cryptographic pairing codes, `HttpOnly; SameSite=Strict` session cookies, CSRF tokens, brute-force lockout, and auto-generated **LAN HTTPS** TLS certificates |
| **Resumable Delivery (RFC 9110)** | Full `Range`, `If-Range`, `HEAD`, suffix ranges, >4 GB streaming, and lifecycle-aware temp cleanup that protects active/resumed transfers |
| **Windows & Linux Native** | Process-group isolation on Unix (`SIGTERM` -> `SIGKILL`), Job Objects / tree kill on Windows, reserved-name path guards, and PowerShell/Bash installers |

---

## How It Works (Architecture)

```mermaid
flowchart TD
    Input["URL or Song Search Query"] --> Guard["detector.rs + net_guard.rs: Strict Host, SSRF & DNS Pinning"]
    Guard -->|YouTube / YT Music| YT["youtube.rs: yt-dlp + FFmpeg"]
    Guard -->|Playlist ?list=| PL["playlist.rs: Flat Inspect + Batch Semaphore"]
    Guard -->|Song Query| SR["search.rs: ytsearch8"]
    Guard -->|Instagram| IG["instagram.rs: Validated Embed/GraphQL -> yt-dlp"]
    Guard -->|X / Twitter| TW["twitter.rs: Validated vx/fxtwitter -> yt-dlp"]

    YT & PL & SR & IG & TW --> Queue["queue.rs: Bounded Dynamic Scheduler + SlotGuard"]

    Queue -->|Terminal Mode| CLI["cli.rs: 01 Black ASCII + MB Done/Left HUD -> Downloads"]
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

`install.sh` / `install.ps1` automatically checks/installs missing prerequisites (`yt-dlp`, `ffmpeg`, `rust`, `nodejs`/`npm`), builds the embedded frontend (`ui/dist`), compiles the release binary `protube` (plus a deprecated `hermes` transition alias), and installs it to `~/.local/bin/` (Linux/macOS) or `%LOCALAPPDATA%\ProTube\bin\` (Windows).

See **[Installation & Migration Guide](docs/INSTALLATION.md)** for manual steps and uninstall instructions (`./uninstall.sh` / `.\uninstall.ps1`).

---

## Usage

### 1. Terminal Mode (Default)
```bash
protube
```
- Prompts for a YouTube, Playlist, YouTube Music, Instagram, X link, or song search query.
- Displays the animated black **`01`** ASCII glyph field + live **`Downloaded | Remaining | Total`** byte telemetry, speed, ETA, and elapsed time.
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
- Enforces **mandatory device pairing**: prints a short-lived 8-character cryptographic pairing code + QR code in the terminal.
- Exchanges pairing codes for `HttpOnly; SameSite=Strict; Secure` session cookies and CSRF tokens (never placed in URL query strings).
- If plain HTTP is explicitly required for compatibility on trusted LANs, pass `--allow-insecure-http` (or `PROTUBE_INSECURE_HTTP=1`).

---

## Legacy Hermes / ytDownloader Migration

Existing installations under `~/.local/share/hermes/` or `~/.local/share/ytDownloader/` (and `%LOCALAPPDATA%\hermes` / `ytDownloader` on Windows) are **automatically and idempotently migrated** to `protube` on first launch—preserving saved settings and download history without ever overwriting an existing ProTube database.

---

## Documentation Hub

- **[Installation, Dependencies & Migration Guide](docs/INSTALLATION.md)**
- **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**

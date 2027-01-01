# ProTube

> Single-binary **Rust + React** media & playlist downloader for **Terminal**, **Browser**, and **Mobile** — precompiled releases for **Linux (`x86_64`, `aarch64`)** and **Windows (`x86_64`)**, with developer source-build support on compatible Unix/macOS hosts.
>
> **Latest release:** `v0.1.10` ([GitHub Releases](https://github.com/chandan0000001/youtubedownloader/releases/tag/v0.1.10) · rolling [`latest`](https://github.com/chandan0000001/youtubedownloader/releases/tag/latest)) · [v0.1.10 release notes](docs/RELEASE_NOTES_v0.1.10.md)

> **Unified application lifecycle:** install, inspect, update and safely remove ProTube with its native manager. Lifecycle flags require v0.1.7 or later; upgrade older executables first.

## Download studio

Run `protube` for the interactive terminal studio or `protube --port 5050` for the local browser UI. Both share SQLite-backed settings, download history, and cross-process storage reservations, while each instance maintains its own live job queue and private staging workspace (`.protube_tmp`).

![ProTube browser download studio with the Night shift artwork](assets/download-studio.webp)

Use the arrows below the browser artwork to switch between two illustrated loops and three ASCII characters. The pause control stops the current scene, and reduced-motion preferences are respected automatically.

## Key Features

| Category | Capabilities |
| :--- | :--- |
| **YouTube & Shorts** | `144p`–`2160p` (4K) MP4 (`Title [1080p].mp4` collision-safe non-clobbering filenames), blocks active livestreams/upcoming premieres while allowing ended VODs |
| **Playlist Downloader** | Fast `--flat-playlist` inspection, **All / Range (`1-5,8`) / Checkbox** selection, automatic highest-available quality fallback per track, concurrent batch queue |
| **YouTube Music** | `music.youtube.com` links, `MP3` / `M4A` / `WAV` (`128k`, `192k`, `320k`) with FFmpeg conversion stages and embedded cover art |
| **Instagram, X & Reddit** | Instagram posts, Reels, `/tv/`, `/share/` canonical resolution, and full multi-item carousels (`native Polaris/embed -> sandboxed gallery-dl >= 1.32.20 -> yt-dlp`), partial retry, isolated Instagram Auth; X media preservation; native **Reddit Downloader** for images, videos, multi-image galleries, and `/s/` share URLs with clean non-media rejection |
| **Dependency Assistant (`protube setup`)** | Native OS/distro/package-manager assistant (`--auto`, `--manual`, `--doctor`, `--doctor --json`) + Browser Settings Dependency Manager checking `yt-dlp`, `ffmpeg`, `ffprobe`, `deno`, local `yt-dlp-ejs`, and `gallery-dl` (non-blocking for YouTube/X) |
| **Parallel Inspection & Peak Estimation** | Inspects media metadata concurrently with host disk capacity, cleanly separating **Est. media**, **Est. peak**, reserved space, available storage, and actual final size |
| **Cross-Process Storage Coordination** | Shared SQLite lease & atomic reservation ledger (`storage_coord.rs`) prevents concurrent ProTube processes from overcommitting the same disk space |
| **OS Subprocess Sandboxing** | Linux uses `CLONE_NEWUSER \| CLONE_NEWNET`, `Landlock`, and an `AF_UNIX` SSRF bridge proxy (`StrictOs`); Windows uses Job Objects + SSRF proxy (`ProxyCompatibility`, clearly labeled in diagnostics) |
| **Terminal Mode (`protube`)** | RGB Fade/Aurora/Purple/Monochrome banner, async background update notifications, `[s]` Settings, `[h]` History, `[d]` Diagnostics, `[c]` Contact (`https://t.me/coder_chandan` OSC 8 hyperlink), `setup`, `[u]` Update, `[q]` Quit, and animated cassette HUD |
| **Organized Storage (`ProDownloader`)** | Saves to `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X,Reddit}` (auto-recreates deleted folders; Windows displays friendly `C:\...` paths and sets `Hidden` on `.protube_tmp`) |
| **Secure LAN & Mobile (`--lan`)** | Mandatory 8-char cryptographic pairing codes, `HttpOnly; SameSite=Strict; Secure` session cookies, CSRF tokens, brute-force lockout, and auto-generated **LAN HTTPS** TLS certificates |
| **Resumable Delivery (RFC 9110)** | Full `Range`, `If-Range`, `HEAD`, suffix ranges, >4 GB ZIP64 streaming, and lifecycle-aware temp cleanup protecting active transfers |

---

## How It Works (Architecture)

![ProTube workflow](assets/workflow-motion.gif)

```mermaid
flowchart TD
    Input["Supported Media URL"] --> Prep["Parallel Prepare: engine/detector + dependencies + storage/coordinator"]
    Prep --> Guard["storage/estimator + storage/coordinator: Atomic Peak Reservation & Free-Disk Reserve"]
    Guard -->|YouTube / YT Music| YT["youtube/: Sandboxed yt-dlp + Airgapped FFmpeg"]
    Guard -->|Playlist ?list=| PL["youtube/playlist: Flat Inspect + Contained Output + Semaphore"]
    Guard -->|Instagram| IG["instagram/: Share Resolve -> Native Embed / Sandboxed gallery-dl / yt-dlp"]
    Guard -->|X / Twitter| TW["x/: SSRF-Pinned vx/fxtwitter -> Sandboxed yt-dlp"]
    Guard -->|Reddit| RD["reddit/: Share Resolve -> Embed/JSON + Sandboxed yt-dlp/Chunked"]

    YT & PL & IG & TW & RD --> Stage["Private Staging (.protube_tmp, Hidden on Windows) + 400ms Storage Watchdog"]
    Stage --> Queue["engine/queue/: Dynamic Scheduler + os/path_guard Atomic Publish"]

    Queue -->|Terminal Mode| CLI["cli/: Live Telemetry + Cassette HUD -> Friendly Output Paths"]
    Queue -->|Web / Phone Mode| Web["web/ (Axum + server/auth & tls): SSE + RFC 9110 Range -> Laptop or Phone"]
```

For full module maps, sequence diagrams, Linux vs. Windows sandbox matrices, and documented security boundaries, see **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**.

---

## Installation (Recommended: Precompiled Binary)

Normal users do **not** need Rust, Cargo, Node.js, CMake, or Visual Studio Build Tools. Published release packaging targets **Linux `x86_64`** and **Windows `x86_64`** (`protube-linux-x86_64`, `protube-windows-x86_64.exe`, `SHA256SUMS.txt`, `release-manifest.json`).

> **Verified Binary Releases:** Both `install.sh` and `install.ps1` verify the published release asset against `SHA256SUMS.txt`, `release-manifest.json`, and `protube --build-info`, and delegate dependency setup directly to staged `protube setup` (`v0.1.5+`). Checksums and manifests verify integrity and avoid mismatched downloads rather than acting as independent cryptographic publisher signatures.

### Linux (`x86_64`)

Download, inspect, and run the assistant as your normal user:

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.10/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.10
```

- Detects Linux OS/arch, distribution (`/etc/os-release`), and existing installation, then delegates interactive/auto dependency setup to staged `protube setup` (`pacman`, `apt-get`, `dnf`, `zypper`, plus `pipx` when needed for `gallery-dl`).
- Verifies SHA-256, `release-manifest.json`, and `--build-info`, then atomically installs to `~/.local/bin/protube`.

### Windows (`x86_64`, PowerShell)

Download, inspect, and run as your normal user:

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.10/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.10
```

- Verifies Windows `x86_64` compatibility, SHA-256, `release-manifest.json`, and `--build-info`, then launches `protube.exe setup` (`WinGet` for `yt-dlp.yt-dlp`, `Gyan.FFmpeg`, `DenoLand.Deno`, `mikf.gallery-dl`) with automatic Registry/session `PATH` refresh.
- Installs atomically into `%LOCALAPPDATA%\ProTube\bin\protube.exe` and adds that dedicated directory to User `PATH` once.

### v0.1.7 native installation and removal

From the verified v0.1.7 release executable, with its checksum and manifest files:

```bash
# Linux
chmod +x protube-linux-x86_64
./protube-linux-x86_64 --install
protube --install-info
protube --uninstall --dry-run
protube --uninstall
# Optional, explicitly confirmed managed-data deletion; never media/shared tools
protube --uninstall --purge
```

Windows uses `.\protube-windows-x86_64.exe --install`. The native manager registers **ProTube** in Windows Settings → Apps → Installed apps; the same `--uninstall` command handles removal. Portable/source executables are not automatically registered or recursively deleted. Runtime dependencies can be skipped without claiming feature readiness. Normal removal preserves history, settings, cookies, media and every shared system package. See the [complete platform/portable/source/migration guide](docs/INSTALLATION.md).

### Developer Source Builds & Legacy Uninstall

- **Source compilation (developers / macOS / unsupported binary archs):**
  - Linux / macOS: `git clone https://github.com/chandan0000001/youtubedownloader.git && cd youtubedownloader && bash build.sh`
  - Windows: `git clone https://github.com/chandan0000001/youtubedownloader.git; cd youtubedownloader; .\build.ps1`
- **Safe application-only uninstall:**
  - Linux / macOS: `bash uninstall.sh`
  - Windows: `.\uninstall.ps1`
  - Legacy scripts remove only the verified application copy and its owned integration. v0.1.7 uses a validated ownership manifest and confirmed native removal. All shared system tools (`yt-dlp`, `FFmpeg`, `FFprobe`, `Deno`, `gallery-dl`, `Python`, `Rust`, `Cargo`, `Node.js`, `npm`, `Git`, `CMake`, `VS Build Tools`) as well as your downloaded media, settings, history, and cookies remain untouched.

See the **[Installation, Dependencies & Configuration Guide](docs/INSTALLATION.md)** for minimum dependency versions, OS package commands, `.protube_tmp` details, and `PROTUBE_*` environment variables.

---

## Usage

### 1. Terminal Mode & Diagnostics
```bash
protube                 # Interactive terminal studio (runs first-launch/upgrade setup check if needed)
protube setup           # Interactive 5-option Installation & Dependency Assistant
protube setup --auto    # Consent-gated automatic install of missing dependencies
protube setup --manual  # Print OS/distro copyable commands without running package managers
protube --doctor        # Offline dependency & platform diagnostics
protube --doctor --json # Machine-readable dependency report
protube --version       # Application version
protube --build-info    # Version, embedded 12-char commit SHA & platform asset
```
- Interactive shortcuts: `[s]` Settings, `[h]` History, `[d]` Sandbox & Storage Diagnostics, `[c]` Contact Developer (`https://t.me/coder_chandan`), `setup` (Dependency Assistant), `[u]` Update, `[q]` Quit.
- Saves organized files under `~/Downloads/ProDownloader/{YouTube,Music,Instagram,X,Reddit}` (auto-recreates deleted folders).
- Direct invocation:
  ```bash
  protube "https://youtu.be/sRWcJrMTtMI"
  protube --playlist "https://www.youtube.com/playlist?list=..."
  protube --settings
  ```

### 2. Browser (`--port` / `--<port>`) & Secure LAN (`--lan`)
```bash
protube --port 5050        # Loopback-only 127.0.0.1:5050
protube --5050             # Numeric shorthand for --port 5050 (--5173, --8080, --9000, ...)
protube --port auto        # OS-assigned unrestricted open port
protube --port 5050 --lan  # LAN HTTPS + mandatory 8-char cryptographic pairing
```
- **Dynamic Port Validation & Allocation (`ports.rs`):** Supports `--port <1-65535|auto>` and shorthand `--<port>`, rejects malformed/conflicting/negative/zero/out-of-range values and WHATWG Fetch browser-restricted ports (such as `6000`), retains the bound TCP listener to avoid check-then-bind races, and on occupied ports suggests an open alternative (prompting interactively or returning an actionable error in non-interactive runs without killing other apps).
- **Port-Scoped Security & Session Isolation:** `Host` and `Origin` validation verify the actual bound server port alongside localhost/IP-literal pinning, and session cookies are scoped per bound port and server instance (`protube_session_<port>`) so multiple ProTube browser servers on different ports cannot cross-authenticate. Terminal output displays requested/bound ports, status, and clickable OSC 8 URLs (`Local URL` always; `Phone/LAN URL` and QR code only when `--lan` is set).
- `--lan` generates a persistent ECDSA P-256 certificate (regenerated when missing, invalid, or LAN IP changes), requires 8-char pairing (press **Enter** in the terminal to rotate anytime), and enforces `HttpOnly; SameSite=Strict; Secure` cookies + `X-ProTube-Csrf`. Pass `--allow-insecure-http` (or `PROTUBE_INSECURE_HTTP=1`) only if plain HTTP is explicitly required on a trusted LAN.

### 3. Updating ProTube
```bash
protube --check-update     # Check GitHub Releases without installing
protube update             # Verify SHA-256 & release manifest, then stage replacement
protube update --manual    # Explicit source rebuild from verified repo checkout
```
In interactive mode, ProTube runs non-blocking asynchronous update discovery in the background (`PROTUBE_UPDATE_CACHE_TTL_SECS=300` SQLite cache) and shows `[U] Update now`, `[S] Skip for now`, or `[M] Manual update` at clean prompt boundaries. CI/CD builds and GitHub Releases are automated via **CircleCI** (GitHub Actions runners are disabled due to billing restrictions). If CI runners or prebuilt releases are ever unavailable, clone directly from GitHub and run `bash build.sh` or `.\build.ps1` (or initialize with `git init && git remote add origin https://github.com/chandan0000001/youtubedownloader.git && git fetch origin main && git checkout -f -B main origin/main`).

---

## Known Security & Resource Limitations (`v0.1.7`; v0.1.6 engine preserved)

- **Soft Storage Quotas:** Cross-process SQLite leases and ~400 ms directory polling bound active storage consumption and abort over-limit transfers, rather than enforcing OS kernel block quotas (`cgroups`/`setrlimit`); fast bursts may briefly overshoot before process termination completes.
- **Windows vs. Linux Isolation:** On supported Linux hosts, `StrictOs` confines `yt-dlp` via `CLONE_NEWUSER | CLONE_NEWNET`, `Landlock`, and an `AF_UNIX` SSRF proxy bridge, while `ffmpeg` runs airgapped. On Windows (`ProxyCompatibility`), Job Objects manage process trees alongside proxy flags/env vars, which is not equivalent to OS-enforced network namespace isolation.
- **Subprocess String Paths:** Rust validates directories, reparse points, and symlinks before invoking `yt-dlp` and `ffmpeg`, while the external executables open path strings rather than inherited directory file descriptors.

---

After a v0.1.7 update, the running process still uses its original version until restart. The terminal offers restart or exit; the local browser shows a persistent notice and blocks restart while downloads are active. LAN users cannot restart/uninstall/install the host. Windows application icons do not establish Authenticode signing or SmartScreen reputation.

For gated Instagram posts: `protube` → **s / Settings** → **Instagram Auth** → choose an authorized browser source or **Import & Validate Netscape cookies.txt file** → **Check active Instagram session status** → retry. [Authentication guide](docs/INSTAGRAM_AUTHENTICATION.md). Stories, Highlights and profile-picture extraction remain planned, not supported.

## Documentation Hub

- **[Installation, Dependencies & Configuration Guide](docs/INSTALLATION.md)**
- **[Architecture, Security & API Reference](docs/ARCHITECTURE_AND_USAGE.md)**
- **[Changelog](CHANGELOG.md)**
- **Release Notes:** [v0.1.10](docs/RELEASE_NOTES_v0.1.10.md) · [v0.1.9](docs/RELEASE_NOTES_v0.1.9.md) · [v0.1.8](docs/RELEASE_NOTES_v0.1.8.md) · [v0.1.7](docs/RELEASE_NOTES_v0.1.7.md) · [v0.1.6](docs/RELEASE_NOTES_v0.1.6.md) · [v0.1.5](docs/RELEASE_NOTES_v0.1.5.md) · [v0.1.4](docs/RELEASE_NOTES_v0.1.4.md) · [v0.1.3](docs/RELEASE_NOTES_v0.1.3.md) · [v0.1.2](docs/RELEASE_NOTES_v0.1.2.md)

---

## Support ProTube

We need your support to keep building ProTube in the open, maintaining it and improving it for everyone. Contributions are optional and go directly to the developer.

- **UPI ID:** `chandanx86@fam`
- **Solana (SOL):** `AaBsnrCH31ScYcPbQnMtjy36eas2bjTheQDnPDzEWZq3` — use the Solana network.

Scan this QR code with your UPI app:

<img src="website/public/images/support-upi-f0c794b164a5.png" alt="UPI donation QR for chandanx86@fam" width="220" height="220" />

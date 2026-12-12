# ProTube Installation, Dependencies & Removal Guide

## 1. Binary Platforms & Support Matrix

Published CircleCI release packaging targets:

| Platform | Architecture | Precompiled Asset | Status |
| :--- | :--- | :--- | :--- |
| **Linux** | `x86_64` (`amd64`) | `protube-linux-x86_64` | Precompiled binary & installer supported (`install.sh`) |
| **Windows** | `x86_64` (`AMD64`, Windows 11 x64) | `protube-windows-x86_64.exe` | Precompiled binary & installer supported (`install.ps1`, CircleCI `build-windows` + `windows-compat` unit tests verified; interactive Windows 11 desktop QA pending) |
| **macOS** | Apple Silicon / Intel | None published | Source build via `build.sh` only (no precompiled binary; native macOS validation pending) |
| **ARM / Other Linux** | `aarch64`, etc. | None published | Source build via `build.sh` only |

The installers automatically detect your OS, CPU architecture, Linux package manager, and any existing ProTube binary on `PATH`, and refuse incompatible architectures cleanly without downloading mismatched executables.

---

## 2. Recommended: Precompiled Binary Installation

> **Release Integrity & Setup Handoff:** `install.sh` and `install.ps1` verify the published GitHub release asset (published [`v0.1.6`](https://github.com/chandan0000001/youtubedownloader/releases/tag/v0.1.6) or rolling [`latest`](https://github.com/chandan0000001/youtubedownloader/releases/tag/latest)) against `SHA256SUMS.txt`, `release-manifest.json`, and `protube --build-info`, and delegate dependency setup directly to staged `protube setup` (`v0.1.5+`).

Checksums (`SHA256SUMS.txt`) and `release-manifest.json` are served from the same GitHub Release and provide integrity/corruption verification rather than independent cryptographic publisher signatures.

### Linux (`x86_64`)

Run as your normal user (Python 3 is used only by the installer script for HTTPS, JSON, and SHA-256 verification; do **not** run the whole script as root):

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.6/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.6
```

- Pass `--auto` (`bash install.sh --auto --version v0.1.6`) to consent directly to installing missing requirements via `protube setup --auto`. Supported adapters: **Arch/derivatives (`pacman`), Fedora (`dnf`), Ubuntu/Debian (`apt-get`), openSUSE (`zypper`), and macOS `Homebrew` (source builds only)**; `sudo` is requested only for privileged system packages and skipped/denied cleanly in non-interactive sessions.
- Installs atomically into `~/.local/bin/protube` via a same-filesystem temporary file so any working binary stays intact if verification or replacement fails.
- If `~/.local/bin` is not already on `PATH`, the installer prints the exact `PATH` line to add to your shell profile.

### Windows (`x86_64`, PowerShell)

Run PowerShell as your normal user:

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.6/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.6
```

- Pass `-Auto` (`.\install.ps1 -Auto -Version v0.1.6`) to run `protube.exe setup --auto` via **WinGet** (`yt-dlp.yt-dlp`, `Gyan.FFmpeg`, `DenoLand.Deno`, `mikf.gallery-dl`; `Gyan.FFmpeg` supplies both `ffmpeg` and `ffprobe`, so it is requested once).
- **Windows PATH refresh:** After WinGet installs packages, `protube setup` reads `HKLM` and `HKCU` `Path` entries from the Windows Registry (plus `%LOCALAPPDATA%\Microsoft\WinGet\Links`, `%USERPROFILE%\.deno\bin`, and `%USERPROFILE%\.local\bin`) and refreshes the current process `PATH` automatically before rechecking dependencies—no terminal restart or reboot required.
- Installs atomically into `%LOCALAPPDATA%\ProTube\bin\protube.exe` and appends `%LOCALAPPDATA%\ProTube\bin` once to User `Path`. If a previous `protube.exe` process is running during an upgrade, the old binary is moved to `.protube-backup-*.old` until the process exits.

---

## 3. Runtime Requirements & Dependency Checking (`--doctor`)

Binary users do **not** need Rust, Cargo, Node.js, npm, CMake, or Visual Studio Build Tools.

| Requirement | Minimum Verified | Feature / Purpose | Package Examples |
| :--- | :--- | :--- | :--- |
| **`yt-dlp`** | `2025.11.12` | Core extraction & downloads | `yt-dlp` / `winget install --id yt-dlp.yt-dlp` |
| **`ffmpeg`** | `4.4` | Merging 720p+/4K streams, MP3/M4A/WAV encoding, cover-art tagging | `ffmpeg` / `winget install --id Gyan.FFmpeg` |
| **`ffprobe`** | `4.4` | Stream verification (bundled with `ffmpeg` on standard packages) | Included in `ffmpeg` / `Gyan.FFmpeg` |
| **`deno`** | `2.3.0` | Local JavaScript challenge solving for full YouTube extraction | `deno` / `winget install --id DenoLand.Deno` |
| **Local `yt-dlp-ejs`** | Detected in `yt-dlp --ignore-config --no-remote-components --verbose --simulate` | Challenge scripts for YouTube JS extraction | Bundled in official `yt-dlp` releases / distro `yt-dlp-ejs` |
| **`gallery-dl`** (`v0.1.6+`) | `1.32.20` | Full Instagram posts, `/share/` fallback & multi-item carousels (non-blocking for YouTube & X) | `pacman -S gallery-dl` / `pipx install gallery-dl` / `winget install --id mikf.gallery-dl` / `brew install gallery-dl` |

- ProTube checks actual executable launch capability and parsed versions—not merely package manager database records—with bounded 8-second local probes and **zero** network requests or unrestricted `--remote-components`.
- Installing Node.js alone does **not** satisfy ProTube's Deno/EJS YouTube JavaScript check. Consult the official [yt-dlp Dependencies](https://github.com/yt-dlp/yt-dlp#dependencies) and [yt-dlp EJS Guide](https://github.com/yt-dlp/yt-dlp/wiki/EJS) if your Linux distribution packages `yt-dlp` without `yt-dlp-ejs`.
- Compatible preinstalled dependencies are reused automatically.
- **Application startup & pre-download guard:** Run `protube --doctor` or `protube --doctor --json` anytime (and `/api/health` in Browser UI). Before starting a download, `dependencies::require_for_source` verifies required executables so jobs fail clearly upfront rather than halfway through; unrelated Settings, History, Diagnostics, and Help commands stay usable even when tools are missing.

### Integrated Setup Assistant (`protube setup`)

Run `protube setup` directly anytime (also invoked automatically on first launch or after `protube update` introduces new runtime requirements such as Deno `>= 2.3.0`):
- **`[1] Auto Setup`:** Shows the exact missing-only packages and structured subprocess commands, asks explicit confirmation, acquires `~/.local/share/protube/setup.lock` (`%LOCALAPPDATA%\protube\setup.lock`) to prevent concurrent setup runs, executes system installs, refreshes `PATH`, and rechecks all five dependencies.
- **`[2] Manual Setup`:** Prints copyable OS/distro-specific commands and official upstream release URLs without invoking package managers, then pauses cleanly for a **Recheck Dependencies** pass.
- **`[3] Recheck Dependencies`:** Refreshes `PATH` and reruns parallel 8-second local executable probes (`Installed`, `Missing`, `Incompatible`, `Inaccessible`, `Unverified`).
- **`[4] Skip for Now`:** Saves `(version, missing_fingerprint)` in SQLite so ProTube stops interrupting startup until you upgrade to a newer version or your installed dependency set changes.
- **`[5] Quit`:** Exits cleanly without altering your installation.

> **Note:** Missing or outdated `gallery-dl` disables Instagram `gallery-dl` fallback extraction while leaving YouTube, playlists, YouTube Music, and X (Twitter) completely operational (`require_for_source`). Never use unsafe `pip --break-system-packages` flags; ProTube uses OS packages or isolated `pipx` when auto-installing.

CLI quick commands (`--doctor` reports all ready without repair instructions when healthy):
```bash
protube --doctor
protube --doctor --json
protube setup
protube setup --auto
protube setup --manual
```
And in Browser UI Settings, the **Dependency Manager** card displays statuses, versions, paths, copyable commands, and **Recheck Dependencies** (`/api/dependencies/recheck`, while blocking remote LAN setup execution with `403`).

---

## 4. Developer Source Compilation (`build.sh` / `build.ps1`)

Compiling from source is separate from end-user binary installation and requires Rust (`cargo`), Node.js + `npm`, `cmake`, and a C/C++ toolchain (`gcc`/`base-devel` on Linux; Visual Studio C++ Build Tools on Windows):

### Linux / macOS (From Source Checkout)
```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
bash build.sh
```
*(Installers also support `--from-source` / `-FromSource`, which delegates to `build.sh` / `build.ps1` inside a source checkout.)*

### Windows (PowerShell, From Source Checkout)
```powershell
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
.\build.ps1
```

#### OS-Specific Manual Build Packages
- **Arch Linux:** `sudo pacman -S --needed base-devel cmake rust nodejs npm yt-dlp ffmpeg deno gallery-dl git`
- **Fedora:** `sudo dnf install -y @development-tools cmake gcc gcc-c++ git nodejs npm yt-dlp ffmpeg deno pipx && pipx install gallery-dl && curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`
- **Ubuntu / Debian:** `sudo apt update && sudo apt install -y curl git ffmpeg nodejs npm pipx build-essential cmake pkg-config`, install official `yt-dlp` (with EJS), `deno` (`>= 2.3.0`), `pipx install gallery-dl`, and Rust via `rustup`.
- **Windows Manual Toolchain:** `Microsoft.VisualStudio.2022.BuildTools` (C++ Desktop workload), `Kitware.CMake`, `OpenJS.NodeJS.LTS`, `Rustlang.Rustup`, plus `yt-dlp.yt-dlp`, `Gyan.FFmpeg`, `DenoLand.Deno`, `mikf.gallery-dl`.

---

## 5. Updating & Safe Uninstallation

### Updating ProTube
```bash
protube --version
protube --build-info
protube --check-update
protube update           # Verified release download + SHA-256 staging + rollback
protube update --manual  # Explicit source rebuild from clean official git checkout
```
From an existing git clone: `git pull --ff-only origin main` then re-run `bash build.sh` (or `.\build.ps1`).

### Safe Uninstallation (Application-Only)

- **Linux / macOS:** `bash uninstall.sh`
- **Windows:** `.\uninstall.ps1`

**What is removed vs. preserved:**
- Removes **only** `~/.local/bin/protube` (Linux/macOS) or `%LOCALAPPDATA%\ProTube\bin\protube.exe` plus its empty `ProTube\bin` folder & dedicated User `PATH` entry (Windows). Shared `~/.local/bin` is never deleted.
- **Explicitly preserves** every shared system dependency—including **`yt-dlp`, `FFmpeg`, `FFprobe`, `Deno`, `gallery-dl`, `Python`/`pipx`, `Rust`, `Cargo`, `Node.js`, `npm`, `Git`, `CMake`, and `Visual Studio Build Tools`**—even if originally installed via ProTube Auto Setup.
- **Explicitly preserves** all downloaded media (`~/Downloads/ProDownloader`), settings, download history, and cookies. If you ever choose to remove ProTube app data manually, inspect `~/.local/share/protube`, `~/.config/protube`, `~/.cache/protube` (Linux) or `%LOCALAPPDATA%\protube` (Windows).

---

## 6. Staging (`.protube_tmp`), Storage Numbers & Environment Variables

- **Purpose of `.protube_tmp`:** Created inside your destination root (with `0o700` on Unix and the `FILE_ATTRIBUTE_HIDDEN` attribute preserved alongside existing attributes on Windows) so multi-part streams and FFmpeg merges stay on the same filesystem for atomic final publication (`rename`). Successful jobs remove temporary job files immediately; failed/cancelled transfers are cleaned or deferred cleanly when Windows holds temporary locks, while preserving active sibling instances and lock/ownership markers. An empty `.protube_tmp` root or active lock marker is normal and not a leak.
- **Storage Estimates vs. Reservations:** ProTube intentionally displays **Est. media** (predicted final size), **Est. peak** (simultaneous temp + mux overhead before publication), **Reserved** (active cross-process SQLite leases), **Available** (excluding `PROTUBE_MIN_FREE_DISK_BYTES`), and actual final file sizes separately.

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `PROTUBE_DATA_DIR` | `~/.local/share/protube` (`%LOCALAPPDATA%\protube`) | SQLite database, cross-process lease state, and LAN TLS certificates |
| `PROTUBE_CONFIG_DIR` | `~/.config/protube` | Configuration directory |
| `PROTUBE_CACHE_DIR` | `~/.cache/protube` | Fallback instance temp/cache directory |
| `PROTUBE_MAX_PENDING` | `32` | Maximum bounded pending-job queue depth |
| `PROTUBE_TEMP_TTL_SECS` | `1800` (30 min) | Retention period for interrupted/resumable temp files |
| `PROTUBE_SERVED_TTL_SECS` | `600` (10 min) | Post-delivery retention before eviction eligibility |
| `PROTUBE_TEMP_MAX_BYTES` | `4294967296` (4 GiB) | Cross-process temporary storage ceiling |
| `PROTUBE_MIN_FREE_DISK_BYTES` | `1073741824` (1 GiB) | Minimum host free-disk reserve during admission checks |
| `PROTUBE_UNKNOWN_SIZE_RESERVATION_BYTES` | `268435456` (256 MiB) | Conservative floor when size metadata is unavailable |
| `PROTUBE_MAX_METADATA_BYTES` | `8388608` (8 MiB) | Max metadata payload size (`net_guard.rs`) |
| `PROTUBE_METADATA_TIMEOUT_SECS` | `45` | Metadata inspection timeout |
| `PROTUBE_INACTIVITY_TIMEOUT_SECS` | `120` | Active transfer inactivity stall timeout |
| `PROTUBE_DISABLE_YTDLP_PROXY` | unset (`0`) | Set `1` to bypass ProTube's SSRF proxy (compatibility opt-out; lowers isolation) |
| `PROTUBE_INSECURE_HTTP` | `0` | Opt-in to plain HTTP in `--lan` mode (`1` to enable) |
| `PROTUBE_BANNER_THEME` | `rgb_fade` | Override terminal banner gradient (`rgb_fade`, `aurora`, `classic_purple`, `monochrome`) |
| `PROTUBE_NO_UPDATE_CHECK` | unset | Set to disable startup background update checks |
| `PROTUBE_UPDATE_TIMEOUT_SECS` | `12` | Background HTTP request timeout for update discovery |
| `PROTUBE_UPDATE_CACHE_TTL_SECS` | `300` (5 min) | Shared SQLite update-check cache TTL |
| `NO_COLOR` | unset | Disable terminal ANSI color & OSC 8 hyperlink escapes (`no-color.org` standard) |
| `PROTUBE_API_ORIGIN` | `http://127.0.0.1:5050` | Vite frontend dev proxy target when running `ui` standalone against a custom server port |

### Dynamic Port Options (Browser / Mobile Mode)
- Pass `--port <1-65535|auto>` or numeric shorthand `--<PORT>` (e.g., `protube --5050`, `protube --5173`, `protube --8080`, `protube --9000`, `protube --port auto`). Plain `protube` launches interactive terminal mode; `5050` remains the default documented port.
- ProTube rejects browser-blocked ports per the WHATWG Fetch standard (e.g., `6000`, `22`, `5060`, `10080`), binds and retains the TCP listener atomically, suggests an open port when an explicit port is busy (interactive approval or clean non-interactive error), and never terminates other running processes.

---

## 7. Release Verification Status (`v0.1.6` published)

Published `v0.1.6` uses the exact validated commit `56ada504c761badd17d66706a63ac49bdd1be202e4728640c8d9b985a85e02f2`.
[Validation pipeline #53](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/53) passed before main was fast-forwarded to that commit.
[Production pipeline #54](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/54) passed tests, Linux and Windows builds, artifact verification and publishing.
[Tag promotion #56](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/56) reused the verified production artifacts without recompilation.

Linux `--version`, `--build-info` and `--help` smoke checks passed against the downloaded releases. The published v0.1.5 Linux executable discovered v0.1.6 through its live check-only updater using disposable configuration/data/cache directories. Both binary hashes match the production metadata, checksums and manifests.

Interactive Windows 11 installation, real Windows Instagram login and native macOS were not rerun during this release publication. Windows release CI passed; native macOS remains unverified and has no precompiled asset. Auth-gated Instagram content still requires a valid user-provided session as documented.

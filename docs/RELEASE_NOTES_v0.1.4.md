# ProTube v0.1.4 — Verified Binary Installer, Diagnostics, Progress UI & Async Updater

ProTube `v0.1.4` separates end-user binary installation from developer compilation, introduces offline dependency diagnostics (`--doctor`), fixes audio download/FFmpeg progress presentation, improves Windows path/staging ergonomics, and makes startup update checks non-blocking.

## Key Improvements

- **Audio Download & Conversion Progress UI (`ytdlp.rs`, `youtube.rs`, `process.rs`, `cli.rs`, `queue.rs`):** Forwards both stdout and stderr streams from `yt-dlp` with `--newline --progress --no-colors`, clears stale `99%` placeholder jumps into honest indeterminate stage indicators (`FFmpeg Merging`, `MP3 conversion`, `M4A conversion`, `WAV conversion`, `Embedding thumbnail`, `Writing metadata`, `Verifying and publishing final file`), and advances to `100%` only after verified final-file publication.
- **Friendly Windows Paths & Hidden Staging (`paths.rs`, `path_guard.rs`, `ui/src/utils/format.ts`):** Strips `\\?\` and formats `\\?\UNC\` paths cleanly for CLI/browser display while keeping canonical extended-length paths and reparse-point checks intact internally. Marks Windows `.protube_tmp` staging directories with `FILE_ATTRIBUTE_HIDDEN` without clearing existing attributes.
- **Clear Storage Breakdown (`cli.rs`, `QueuePanel.tsx`):** Separates estimated media size, estimated peak storage, reserved space, available storage, and actual final output size without reducing conservative capacity margins.
- **Precompiled Binary Installer & Runtime Diagnostics (`install.sh`, `install.ps1`, `build.sh`, `build.ps1`, `uninstall.sh`, `uninstall.ps1`, `dependencies.rs`, `protube --doctor`):**
  - End-user installers target Linux `x86_64` and Windows `x86_64` releases, verify HTTPS release manifests, commit identities (40-char SHA-1 and 64-char SHA-256), `SHA256SUMS.txt`, and `--build-info`, and run `--doctor --json` before swapping the user-local binary.
  - Supports consent-based **Auto Setup** (`pacman`, `apt-get`, `dnf`, `zypper`, `apk`, `winget` with WinGet session `PATH` refresh) and **Manual Setup** with dependency rechecking (`yt-dlp >= 2025.11.12`, `ffmpeg >= 4.4`, `ffprobe >= 4.4`, `deno >= 2.3.0`, and local `yt-dlp-ejs` with `--no-remote-components`).
  - Separates developer source builds into `build.sh` and `build.ps1`.
  - Safe uninstallation removes only ProTube's own binary (and empty dedicated Windows `ProTube\bin` PATH entry), preserving all shared dependencies, downloads, settings, history, and cookies.
- **Non-Blocking Async Updater & Shared Cache (`updater.rs`, `cli.rs`, `store.rs`):** Removes the fixed ~1.2 s startup deadline in favor of asynchronous background GitHub Release discovery (`PROTUBE_UPDATE_TIMEOUT_SECS=12`, exponential backoff retries, clean cancellation on exit), persistent 300-second SQLite caching (`PROTUBE_UPDATE_CACHE_TTL_SECS`), and safe UI boundary notification rendering (`supports_async_prompt_wake` on Unix; `FallbackToStandardPrompt` on Windows).
- **Clickable Developer Contact & Per-Release Changelog (`ascii_art.rs`, `verify_artifacts.py`):** Renders `https://t.me/coder_chandan` using OSC 8 hyperlinks in interactive terminals with plain-text fallback (`NO_COLOR`/`TERM=dumb`/non-TTY safe), and parses exact version sections from `CHANGELOG.md` during CI manifest generation.

## Remaining Validation & Documented Limitations

- **Pre-Release Native Windows 11 Verification:** CircleCI validates Windows compilation, installer script parsing, and automated Rust tests (`windows-compat` & `build-windows`); interactive Windows 11 desktop verification of audio/FFmpeg progress, File Explorer `Hidden` staging attributes, `install.ps1` PATH refresh, `.exe` lock handling, and Terminal OSC 8 links completes on Windows 11 x64 before production promotion.
- **Platform Security & Quotas:** Retains the documented Linux `StrictOs` vs. Windows `ProxyCompatibility`, soft SQLite/watchdog quota, and external tool string-path TOCTOU boundaries.

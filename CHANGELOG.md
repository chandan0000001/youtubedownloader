# Changelog

## [0.2.0] - 2027-01-01

- **Winter Snow Terminal UI:** Replaced the default rainbow RGB banner with a crisp icy **Winter Snow** theme featuring flowing snowflakes (`❄`, `❅`, `*`, `·`) and glacier-blue accents.
- **Download Speed Optimizations:** Replaced per-chunk temporary `.part` files and sequential post-merge copying with pre-allocated zero-copy positional offset writes (`write_at` on Unix / `seek_write` on Windows), tuned chunked transfer defaults (`24 MiB` threshold, `4 MiB` chunk size, `8` concurrent workers), and unified `--concurrent-fragments 8` + `--http-chunk-size 4M` across extractors.
- **Repository Governance & Licensing:** Added `LICENSE` (MIT), `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, and `license = "MIT"` workspace metadata.
- **Modularization:** Split `crates/core/src/instagram/extract.rs` (`extract.rs`, `native.rs`, `download.rs`), `crates/protube/src/lifecycle/mod.rs` (`mod.rs`, `ops.rs`, `replace.rs`), and `ui/src/App.tsx` (`PairingScreen.tsx`, `HistoryPanel.tsx`, `UpdateBanner.tsx`).
- **Multi-Platform Release Packaging & Website CI:** Added Linux `aarch64` (`aarch64-unknown-linux-gnu`) cross-compilation, packaged `.tar.gz`/`.zip` release archives (`protube-v0.2.0-x86_64-unknown-linux-gnu.tar.gz`, `protube-v0.2.0-aarch64-unknown-linux-gnu.tar.gz`, `protube-v0.2.0-x86_64-pc-windows-msvc.zip`) alongside updater-compatible binaries, `checksums.txt` / `SHA256SUMS` / `SHA256SUMS.txt`, and website test execution in CircleCI.

## [0.1.9] - 2026-12-30

- Add native **Reddit Downloader** (`crates/core/src/reddit/`) supporting Reddit images, videos (DASH/MP4 + audio via yt-dlp/chunked), multi-image galleries, and `/s/` share URLs with SSRF-validated domain-pinned resolution (`resolve_reddit_share_url`) and clean non-media post rejection.
- Reorganize `crates/core/src/` and `crates/protube/src/` into clean domain modules (`download/chunk/`, `engine/`, `instagram/`, `os/sandbox/`, `reddit/`, `security/`, `storage/{cleanup,coordinator}/`, `x/`, `youtube/`, `cli/`, `server/`, `setup/`, `updater/`, `web/`) and extract inline `#[cfg(test)]` suites into `crates/*/tests/`.
- Verified live downloads across YouTube Shorts (`1080p` video + `MP3` audio), Instagram (`/share/` + `/p/` video), X status video, and Reddit (image, video, gallery, text-only).

## [0.1.8] - 2026-12-23

- Raise bounded subprocess JSON metadata stdout cap (`MAX_STDOUT_BYTES`) from 8 MiB to 64 MiB (`process.rs`) so rich YouTube Shorts and multi-track `--dump-single-json` responses do not truncate and fail parsing.
- Fix YouTube portrait / Shorts video format selection (`youtube_video_selector` in `youtube.rs`) to match `width<=H` when `aspect_ratio<1` before landscape `height<=H`, ensuring selecting 1080p on vertical `1080x1920` Shorts downloads `1080p` instead of silently downgrading to `480p`.
- Verified live extraction and downloads for YouTube Shorts (`VFhSPletlHU` at 1080p), Instagram `/share/` multi-image carousels (`HP1NCprYC`, 13/13 items), and X status videos.

## [0.1.7] - 2026-12-13

- Centralize per-user application installation, manifest-based ownership, legacy migration and safe confirmed uninstall/purge in a native Rust lifecycle module; keep shell/PowerShell compatibility entry points.
- Register Windows Installed Apps with safe uninstall quoting and embed the shared RGB icon plus Product/File VERSIONINFO, without disabling SmartScreen or requiring signing services.
- Add explicit installed-versus-running update outcomes, verified restart handoff and persistent local browser restart notices with active-job and remote-LAN protection.
- Preserve the v0.1.6 downloader and all shared dependencies/media; document portable/source behavior, Instagram authentication and deferred features; synchronize standalone website lifecycle guides.

All notable changes to ProTube are documented in this file.

## [0.1.6] - 2026-12-12

- Hybrid Instagram extraction engine (`instagram.rs`, `gallerydl.rs`) supporting `/p/`, `/reel/`, `/reels/`, `/tv/`, `/<user>/{p,reel,reels,tv}/`, and SSRF-validated `/share/` canonical resolution (`Sec-Fetch-*` navigation headers, HTTPS/domain-pinned redirects, canonical meta parsing) with clear rejection for deferred Stories (`https://www.snapgram.io/instagram-story-downloader/` manual reference), Highlights, and Profiles.
- Evaluated and integrated external `gallery-dl` (`>= 1.32.20`, GPLv2) inside ProTube's OS sandbox (`CLONE_NEWUSER | CLONE_NEWNET` + `Landlock` + `AF_UNIX` SSRF proxy on Linux; Job Objects + loopback SSRF proxy on Windows) using `--config-ignore --dump-json`, paired with native embed sidecar validation and `yt-dlp` video fallback.
- Full Instagram carousel downloads (`ig_<SHORTCODE>_00001.<ext>`) preserving best available source quality without re-encoding or item-selection prompts, exact partial-failure summaries, and per-item **Retry Failed** support (`POST /api/jobs/{id}/retry`, CLI, and `QueuePanel.tsx`).
- Response-based isolated Instagram authentication (`instagram_cookie_source`, private `0600` Netscape `cookies.txt` validation with `sessionid`, browser cookie profiles, remote `--lan` `403` protection + path masking, zero secret logging, and 10 classified failure categories).
- Extended `protube setup`, `--doctor`, `install.sh`, `install.ps1`, `release-manifest.json`, and Browser UI Dependency Manager for `gallery-dl >= 1.32.20` while keeping YouTube and X non-blocked when `gallery-dl` is missing and preserving shared tools during uninstall.
- Dynamic port management (`ports.rs`): supports `--port <PORT|auto>` and shorthand `--<PORT>` (`--5050`, `--5173`, `--8080`, `--9000`), WHATWG browser-restricted port rejection (`6000`, `22`, etc.), atomic socket bind-and-retain allocation, interactive conflict prompt vs. non-interactive suggestion, port-aware `Host`/`Origin`/CSRF enforcement, and per-port isolated session cookies (`protube_session_<port>`).

## [0.1.5] - 2026-12-11

- Built unified native cross-platform dependency management and interactive `protube setup` (`--auto`, `--manual`, interactive 5-option assistant) with OS/distro/package-manager adapters for Windows WinGet, Arch/derivatives Pacman, Fedora DNF, Ubuntu/Debian APT, openSUSE Zypper, and macOS Homebrew source-build compatibility.
- Fixed `protube --doctor` bug so satisfied environments report all dependencies ready without displaying missing-requirement repair instructions, distinguishing `Installed`, `Missing`, `Incompatible`, `Inaccessible`, and `Unverified` local `yt-dlp-ejs` states.
- Integrated dependency checks across fresh `install.sh`/`install.ps1` runs, first launch, post-update binary inspection (`protube update`), and pre-download validation with Windows Registry/WinGet `PATH` refresh, SQLite skip persistence across upgrades, and exclusive `setup.lock` concurrency safety.
- Added Dependency Manager card inside Browser UI Settings with OS/package-manager visibility, copyable manual repair commands, local recheck endpoint (`/api/dependencies/recheck`), and strict `403` remote/LAN guard on `/api/dependencies/setup`.
- Extended `release-manifest.json` with backward-compatible `dependencies` metadata requirements (`yt_dlp`, `ffmpeg`, `ffprobe`, `deno`, `local_yt_dlp_ejs`).

## [0.1.4] - 2026-12-11

- Forward both subprocess output streams to progress parsing and force non-terminal download progress. Show conversion, tagging and publication stages without fabricated processing percentages.
- Present friendly Windows paths while retaining canonical filesystem paths internally. Mark private Windows staging directories Hidden without clearing existing attributes.
- Separate verified binary installation from developer builds. Add local dependency diagnostics (`protube --doctor` / `--doctor --json`), consent-based Auto Setup, Manual Setup and application-only uninstall.
- Add isolated installer regression checks and route installer changes through Windows compatibility validation.
- Non-blocking asynchronous background update checker (no 1.2s startup cutoff) with bounded HTTP timeouts, backoff retries, and persistent SQLite check cache.
- Safe terminal update prompt timing that avoids interrupting active typing or download progress bars, plus immediate cancellation on exit and Windows prompt fallback.
- Ctrl+Click OSC 8 clickable Telegram contact URL (`https://t.me/coder_chandan`) in interactive terminals with plain-text fallback.
- Version-specific release changelog parsing in CI release manifests so every release displays its own accurate notes.

## [0.1.3] - 2026-12-11

- Cross-process SQLite atomic storage reservations and free-disk reserve coordination across independent ProTube instances
- Strict Linux subprocess isolation (`CLONE_NEWUSER | CLONE_NEWNET`, `Landlock`, and `AF_UNIX` SSRF bridge proxy) with FD-hygienic teardown; honest `ProxyCompatibility` reporting on Windows
- Parallel URL/metadata and storage inspection with live preparation steps and peak simultaneous storage estimation
- Private staging directories (`0o700`), adaptive active-job storage watchdog, and resilient cleanup under disk-full or unwritable database states
- Social media quality preservation, Instagram Reel thumbnail-fallback rejection, FFmpeg M4A cover-art fix, and unified "Download now?" prompts

## [0.1.2] - 2026-12-10

- Hardened filesystem containment and handle/reparse-point checks for playlist output paths
- Strict URL/source server-side derivation, bounded metadata reads, and redirect credential stripping
- SSRF-validating loopback proxy for yt-dlp plus hardened chunk Content-Range and ETag verification
- Transfer-aware temp storage reservations, free-disk reserve checks, and safe startup cleanup
- Web UI stale inspect request cancellation (`AbortController`) and Telegram Contact (`@coder_chandan`)

## [0.1.1] - 2026-12-10

- RGB gradient terminal banner (RGB Fade, Aurora, Classic Purple, Monochrome) with 256-color and plain-text fallbacks
- Release-gated auto-updater checking GitHub release assets, `SHA256SUMS.txt`, and `release-manifest.json`
- Safe staged binary replacement with automatic rollback on failure and manual git source fallback
- Interactive browser and terminal update notifications with skip persistence

## [0.1.0] - 2026-12-09

- Initial ProTube release replacing legacy Hermes/ytDownloader with Rust + Tokio + Axum + React architecture
- Cross-platform CircleCI release pipeline for Linux x86_64 and Windows x86_64 with LAN pairing and HTTPS TLS support

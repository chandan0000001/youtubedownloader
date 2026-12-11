# ProTube v0.1.3 — Sandboxed Download Engine & Cross-Process Storage Coordination

ProTube `v0.1.3` introduces cross-process storage reservation leases, peak simultaneous storage estimation, strict Linux OS subprocess isolation, private staging directories, and hardened social media extraction.

## Key Improvements

- **Cross-Process Storage Coordination (`storage_coord.rs`):** Registers active ProTube instances via shared SQLite heartbeat leases and atomically deducts live reservations across concurrent CLI and browser processes alongside host free-disk reserves (`PROTUBE_MIN_FREE_DISK_BYTES`, 1 GiB default). Dead-instance cleanup checks both heartbeat expiration and process lock state while preserving unrelated directories.
- **Peak Simultaneous Storage Estimation (`estimator.rs`):** Computes expected peak staging requirements across split video+audio downloads, FFmpeg muxing coexistence, playlists, and `SendToDevice` ZIP packaging, distinguishing exact, estimated, and unknown-size streams (`PROTUBE_UNKNOWN_SIZE_RESERVATION_BYTES`, 256 MiB default).
- **Parallel URL & Storage Inspection HUD (`cli.rs`, `web.rs`, `ui/`):** Runs media inspection concurrently with disk availability checks and renders non-blocking preparation steps without fabricated percentages.
- **Strict Linux Subprocess Isolation (`sandbox.rs`, `ytdlp.rs`, `ffmpeg.rs`):** Confines `yt-dlp` inside unprivileged Linux user/network namespaces (`CLONE_NEWUSER | CLONE_NEWNET`) + Landlock write scopes communicating exclusively through an `AF_UNIX` SSRF proxy bridge, runs standalone FFmpeg inside airgapped namespaces, and enforces FD-hygienic process teardown.
- **Honest Capability Reporting (`IsolationTier`):** Reports `StrictOs` on supported Linux hosts, `ProxyCompatibility` on Windows (Job Objects + loopback proxy env/flags), and surfaces live host posture via `[d] Diagnostics` and `GET /api/diagnostics`.
- **Private Staging & Disk-Full Resilience (`cleanup.rs`):** Stores job staging inside per-instance `0o700` `.protube_tmp/instances/<id>/` folders, polls active usage every ~400 ms to abort runaway jobs, cleans only failed job staging on `ENOSPC`/`EDQUOT` even when SQLite is temporarily unwritable, and keeps completed sibling files intact.
- **Playlist, Social Media & Audio Fixes (`playlist.rs`, `instagram.rs`, `twitter.rs`, `youtube.rs`):** Preserves best available source quality for X/Instagram, blocks Reel thumbnail fallbacks on failed video extraction, resolves highest available resolution per playlist track up to the chosen ceiling, blocks active livestreams/upcoming premieres while allowing ended VODs, and fixes FFmpeg M4A cover-art embedding.

## Documented Limitations (`v0.1.3`)

- **Soft Storage Quotas:** Cross-process SQLite leases and ~400 ms directory polling bound typical storage usage but do not enforce kernel block quotas (`cgroups`/`setrlimit`); rapid bursts can briefly overshoot before subprocess termination completes.
- **Windows vs. Linux Isolation:** Strict OS network namespace isolation applies on supported Linux hosts (`StrictOs`); Windows (`ProxyCompatibility`) uses Job Object lifecycle management plus local proxy configuration, which external processes ignoring proxy settings can bypass.
- **Subprocess String Paths:** Rust validates directories, reparse points, and symlinks prior to launch, while `yt-dlp` and `ffmpeg` open path strings rather than inherited directory file descriptors.

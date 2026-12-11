# Changelog

All notable changes to ProTube are documented in this file.

## [0.1.4] - 2026-12-11

- Forward both subprocess output streams to progress parsing and force non-terminal download progress. Show conversion, tagging and publication stages without fabricated processing percentages.
- Present friendly Windows paths while retaining canonical filesystem paths internally. Mark private Windows staging directories Hidden without clearing existing attributes.
- Separate verified binary installation from developer builds. Add local dependency diagnostics, consent-based Auto Setup, Manual Setup and application-only uninstall.
- Add isolated installer regression checks and route installer changes through Windows compatibility validation.
- Production promotion remains gated on validation of this revision and native Windows runtime results.


- Non-blocking asynchronous background update checker (no 1.2s startup cutoff) with bounded HTTP timeouts, backoff retries, and persistent SQLite check cache
- Safe terminal update prompt timing that avoids interrupting active typing or download progress bars, plus immediate cancellation on exit
- Ctrl+Click OSC 8 clickable Telegram contact URL (`https://t.me/coder_chandan`) in interactive terminals with plain-text fallback
- Version-specific release changelog parsing in CI release manifests so every release displays its own accurate notes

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

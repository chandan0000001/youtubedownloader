# ProTube v0.1.2 — Security & Reliability Hardening Release Notes

ProTube `v0.1.2` strengthens filesystem safety, network request validation, temporary storage lifecycle management, chunked download integrity, and browser inspection reliability.

## Security & Reliability Improvements

- **Playlist Path Containment (`path_guard.rs`, `playlist.rs`):** Enforces strict approved-root containment, symlink and Windows reparse-point (`FILE_ATTRIBUTE_REPARSE_POINT`) rejection, and handle-verified directory checks (`O_NOFOLLOW` / `(dev, ino)` on Unix, handle checks on Windows).
- **Temporary Storage Accounting & Watchdog (`cleanup.rs`, `queue.rs`):** Replaces post-hoc size summation with atomic pre-admission reservations, unknown-size reserves, free-disk reserve checks (`statvfs` / `GetDiskFreeSpaceExW`), ~400ms live disk-usage monitoring with automatic job cancellation on limit overshoot, and pre-ZIP packaging budget checks.
- **Transfer Lifecycle & Startup Cleanup (`cleanup.rs`, `range.rs`, `web.rs`):** Separates `TransferGuard` acquisition from delivery completion (`TempJobState::SuccessfullyServed` is reached only after clean full-entity EOF on non-`HEAD` transfers, preserving resume state on `HEAD`, `416`, partial `206`, and interrupted streams); isolates managed temp runs into verified instance directories (`protube_inst_*` + `.protube-instance.json` + `.lock`); coordinates deletion via `deleting` / `deferred_delete` outside filesystem locks.
- **Subprocess & HTTP Network Hardening (`net_guard.rs`, `ytdlp.rs`):** Adds a loopback `SsrfConnectProxy` (`--proxy`, upper/lowercase proxy env overrides, `NO_PROXY`/`no_proxy` clearing) blocking private/loopback/metadata destinations for `yt-dlp`, enforces bounded streaming metadata reads (`PROTUBE_MAX_METADATA_BYTES`, 8 MiB default), and strips sensitive credentials (`Authorization`, `Proxy-Authorization`, `Cookie`, `Cookie2`, `X-Api-Key`, `X-Auth-Token`, plus `Referer` on HTTPS→HTTP downgrade) across cross-origin or downgraded redirects.
- **Chunked Stream Integrity (`chunked.rs`):** Strictly validates `Content-Range` offsets/totals (`parse_content_range_strict`), strong `ETag` / `Last-Modified` stability across workers, exact byte lengths without silent truncation, contiguous chunk assembly via staging files (`publish_staged_file`), and clean sequential fallback if upstream servers ignore `Range` with `200 OK`.
- **URL & Platform Source Enforcement (`detector.rs`, `queue.rs`):** Replaces substring matching with structured `url::Url` parsing, exact host/path/11-character YouTube ID validation, and server-derived platform routing rejecting spoofed client `source` values.
- **Web UI Inspection Ordering (`App.tsx`, `inspectController.ts`, `transport.ts`):** Uses monotonic request IDs and `AbortController` cancellation so stale responses never overwrite newer URL inputs.
- **Contact Developer (`@coder_chandan`):** Adds Telegram developer contact (`@coder_chandan` / `https://t.me/coder_chandan`) in CLI (`[c] Contact`) and Browser Settings.

## Documented Limitations

- **Temporary Storage Quotas:** Enforcement relies on atomic user-space reservations and ~400ms directory monitoring rather than OS kernel quotas; fast bursts between scans can temporarily overshoot before subprocess termination stops the download.
- **Subprocess Network Isolation:** `SsrfConnectProxy` validates HTTP/HTTPS traffic when `yt-dlp` respects `--proxy` / proxy environment variables; non-HTTP protocols (RTMP/UDP), custom proxy opt-outs (`PROTUBE_DISABLE_YTDLP_PROXY=1`), or independent helper subprocesses outside proxy settings are not kernel-confined. Standalone FFmpeg metadata tagging enforces `-protocol_whitelist file,pipe`.
- **External Path TOCTOU:** Rust verifies directories prior to launching `yt-dlp`/`ffmpeg`, though external tools open path strings rather than inherited file descriptors.

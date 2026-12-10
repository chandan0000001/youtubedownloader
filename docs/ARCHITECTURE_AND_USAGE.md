# ProTube Architecture, Security & Usage Guide

## 1. Workspace Structure

```text
youtubedownloader/
├── Cargo.toml                  # Cargo workspace (crates/core, crates/protube)
├── install.sh / uninstall.sh   # Linux & macOS installer/uninstaller
├── install.ps1 / uninstall.ps1 # Windows PowerShell installer/uninstaller
├── assets/                     # Studio screenshot and earlier workflow demos
├── crates/
│   ├── core/ (`protube-core`)
│   │   └── src/
│   │       ├── detector.rs     # Strict URL parsing, exact/bounded host matching, filename sanitization
│   │       ├── net_guard.rs    # SSRF IP/hostname checks and pinned reqwest redirect hops
│   │       ├── path_guard.rs   # Remote vs local output_dir isolation, symlink escape & reserved-name guards
│   │       ├── paths.rs        # ProTube data, config, and cache directory resolution
│   │       ├── process.rs      # Process-group (Unix) & Job Object (Windows) lifecycle + bounded stdio
│   │       ├── queue.rs        # Single authoritative dynamic scheduler + bounded pending queue
│   │       ├── cleanup.rs      # TransferGuard refcounted lifecycle cleanup + storage cap eviction
│   │       ├── youtube.rs      # Video (144p-4K) & Audio (MP3/M4A/WAV) + atomic collision-safe naming
│   │       ├── playlist.rs     # Flat playlist inspection & concurrent batch downloader
│   │       ├── instagram.rs    # Validated embed/GraphQL JSON + yt-dlp fallback
│   │       ├── twitter.rs      # Validated vxtwitter/fxtwitter JSON + yt-dlp fallback
│   │       ├── ytdlp.rs        # yt-dlp runner (--ignore-config, --no-exec, DL_PROG telemetry)
│   │       ├── ffmpeg.rs       # Bounded FFmpeg execution & cover-art tagging
│   │       └── store.rs        # SQLite settings & persistent history
│   └── protube/ (`protube`)
│       └── src/
│           ├── auth.rs         # Pairing codes, sessions, constant-time compare, brute-force & CSRF middleware
│           ├── tls.rs          # Local ECDSA P-256 LAN TLS generator/loader + SHA-256 fingerprint
│           ├── range.rs        # RFC 9110 Byte Range, Suffix, If-Range, HEAD & GuardedFileStream
│           ├── web.rs          # Axum HTTP/HTTPS router, SSE stream, and Range file delivery
│           ├── updater.rs      # Release-verified self-updater, SHA-256 staging/rollback & source fallback
│           ├── cli.rs          # Interactive terminal UI + MultiProgress byte telemetry HUD
│           └── ascii_art.rs    # RGB gradient pixel wordmark, studio cat, and cassette reel frames
└── ui/                         # React + TypeScript + Vite + Tailwind browser/mobile UI
```

### Studio artwork and type

The two illustrated scenes use four-frame WebP sprite sheets derived from *Vtuber Loading* by RIOT MUSIC and *Confused Think About It* by Pudgy Penguins. The remaining scenes are original text drawings. The browser loads the selected sheet, steps through its frames with CSS, and pauses motion when the stage is offscreen or the tab is hidden. The illustrations, text scenes and display font are served by the local ProTube binary.

Browser headings use a compact Latin subset of Bricolage Grotesque. The terminal draws its wordmark with block characters and uses the terminal’s configured typeface for prompts and paths. [Font license](../ui/public/fonts/Bricolage-OFL.txt)

---

## 2. Security Architecture

### LAN Authentication & Pairing (`auth.rs` + `tls.rs`)
- **Mandatory LAN auth:** Whenever `--lan` is active or a peer IP is non-loopback (determined from the TCP `PeerAddr` socket, never proxy headers), centralized `auth_middleware` protects all `/api/*` endpoints except `/api/health`, `/api/auth/status`, and `/api/auth/pair`.
- **Loopback convenience:** Default `protube --port 5050` binds strictly to `127.0.0.1` and operates seamlessly for localhost requests without pairing.
- **Short-lived pairing exchange:** `protube --port 5050 --lan` generates an 8-character cryptographic pairing code (5-minute TTL, single-use rotation) and exchanges it via `POST /api/auth/pair` for a 256-bit random session token (`HttpOnly; SameSite=Strict; Secure` cookie) + CSRF token (`X-ProTube-Csrf`).
- **Brute-force protection:** Constant-time comparison on SHA-256 digests (`subtle::ConstantTimeEq`) and per-IP failure window lockout (5 failures -> 5-minute lockout).
- **Zero credentials in URLs or logs:** URL query parameters carrying `pin`, `token`, `session`, `auth`, or `code` are explicitly rejected (`400 Bad Request`). SSE (`/api/events`) and file downloads (`/api/jobs/:id/file`) authenticate via the `HttpOnly` cookie.
- **Origin & CSRF validation:** API requests accept only `localhost` or IP-literal Host values; mutating authenticated requests require matching same-site `Origin` + `X-ProTube-Csrf` header.
- **LAN HTTPS by default:** `--lan` serves over `tokio-rustls` using a locally generated ECDSA P-256 certificate (or `--tls-cert` / `--tls-key`). Plain HTTP on LAN requires explicit `--allow-insecure-http`.

### URL Validation & SSRF Protection (`detector.rs` + `net_guard.rs`)
- Rejects non-`http`/`https` schemes, embedded URL credentials (`user:pass@`), lookalike hosts (`youtube.com.evil.com`), and unsupported domains.
- Requires a YouTube video/playlist ID, an Instagram post/reel path, or an X/Twitter `/status/{id}` path; platform homepages and profile pages are rejected before metadata extraction.
- Blocks loopback, RFC1918 private, link-local (`169.254.0.0/16`, `fe80::/10`), CGNAT (`100.64.0.0/10`), multicast, IPv4-mapped IPv6 (`::ffff:127.0.0.1`), and `.localhost`/`.local`/`.internal` hostnames.
- Pins resolved public IP addresses for direct reqwest requests with `ClientBuilder::resolve_to_addrs` and validates every redirect hop manually (`Policy::none()`, max 5 hops). yt-dlp performs its own network requests after URL preflight validation; those subprocess requests are not DNS-pinned by `net_guard.rs`.
- Runs yt-dlp with `--ignore-config` and `--no-exec`; the former `--proto` argument was not a supported yt-dlp option and has been removed.

### Output Directory Security (`path_guard.rs`)
- Remote clients cannot specify arbitrary absolute `output_dir` paths or change host paths via settings unless `--allow-remote-settings` is explicitly enabled.
- Canonicalizes ancestor paths, rejects `..` traversal and symlinks escaping the approved root, protects ProTube's own data/config/cache folders, sanitizes Windows reserved filenames (`CON`, `NUL`, etc.), and atomically reserves unique non-clobbering filenames (`reserve_unique_file_path`).

---

## 3. Scheduler, HTTP Range, Cleanup & Subprocess Management

### Dynamic Concurrency & Bounded Queue (`queue.rs`)
- Single shared `SchedulerState` with one authoritative `max_concurrency` limit, `active_count`, bounded `pending` queue (`PROTUBE_MAX_PENDING`, default `32`), and `Notify`-driven dispatcher (zero busy-wait polling, zero task-per-pending-job overhead).
- Reducing concurrency while jobs are running lets active jobs complete normally while preventing new jobs from starting until `active_count < max_concurrency`. Increasing concurrency immediately wakes queued jobs.
- RAII `SlotGuard` guarantees capacity release on completion, failure, cancellation, or panic.

### Lifecycle-Aware Temp Cleanup & RFC 9110 Range (`cleanup.rs` + `range.rs`)
- `GET` and `HEAD /api/jobs/:id/file` support standard `bytes=start-end`, open-ended `bytes=start-`, suffix `bytes=-N`, `If-Range`, `ETag`, `Last-Modified`, `416 Range Not Satisfiable`, and >4 GB streaming via 64 KB chunks.
- `GuardedFileStream` holds an RAII `TransferGuard` reference count on `CleanupManager`, refreshing `last_accessed` during transfers and preventing deletion while any client is actively downloading or resuming within the retention window (`PROTUBE_TEMP_TTL_SECS`).

### Subprocess Lifecycle (`process.rs`)
- **Unix:** Isolates children in their own process group (`process_group(0)`) and sends `SIGTERM` -> `SIGKILL` to `-pgid` on cancel or shutdown.
- **Windows:** Attaches children to a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Windows Job Object and runs `taskkill /PID <pid> /T /F` on cancel.
- Reads stdout and bounded stderr (64 KB tail cap) concurrently to eliminate pipe deadlocks, enforcing metadata timeouts (`45s`) and streaming inactivity watchdogs (`120s`).

---

## 4. Releases, Auto-Updater & Version Metadata (`v0.1.2`)
- **Single source of truth:** Workspace version lives in root `Cargo.toml` (`protube --version` outputs `protube 0.1.2`; `protube --build-info` prints version, embedded 12-char `PROTUBE_GIT_SHA`, and target asset).
- **Published release gating:** `updater.rs` verifies non-draft GitHub Releases containing compatible platform binaries, `SHA256SUMS.txt`, and (when present) `release-manifest.json`, preventing downgrade prompts and ignoring in-progress uncompiled commits.
- **LAN security isolation:** `/api/update/apply` and `/api/update/skip` reject all remote/LAN peers (`403 Forbidden`) and active downloads (`409 Conflict`).
- **Recoverable CircleCI publishing:** Rolling `latest` stages `__staging_<sha>_*` replacement assets while keeping last-known-good assets live, verifying uploaded sizes before swapping names; versioned `v*` releases fail before overwriting existing tags.

### Documented Security & Resource Limitations
- **Temporary Storage Quota (`cleanup.rs`, `queue.rs`):** Atomic admission reservations, host free-disk reserve checks (`statvfs` / `GetDiskFreeSpaceExW`), and ~400ms active directory polling terminate jobs that exceed storage limits, rather than enforcing kernel-level per-process block quotas (`setrlimit`/cgroups). Fast subprocess bursts can cause bounded overshoot between scan/termination intervals.
- **External Subprocess Network Controls (`net_guard.rs`, `ytdlp.rs`, `ffmpeg.rs`):** ProTube routes `yt-dlp` through a loopback `SsrfConnectProxy` (`--proxy`, overriding `HTTP_PROXY`/`http_proxy`/`HTTPS_PROXY`/`https_proxy`/`ALL_PROXY`/`all_proxy` and clearing `NO_PROXY`/`no_proxy`) and restricts standalone `ffmpeg` tagging via `-protocol_whitelist file,pipe`. Complete OS-level network namespace isolation is not claimed: non-HTTP protocols, explicit `PROTUBE_DISABLE_YTDLP_PROXY=1`, or external helper binaries ignoring proxy settings operate outside `SsrfConnectProxy`.
- **Filesystem TOCTOU (`path_guard.rs`):** Ancestors and targets are verified via handle/reparse checks in Rust before spawning tools, while external binaries (`yt-dlp`, `ffmpeg`) still open string paths rather than inherited directory file descriptors.

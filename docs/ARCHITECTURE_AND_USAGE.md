# ProTube Architecture, Security & Usage Guide

**Target Version:** `v0.1.4` · **License / Source:** <https://github.com/chandan0000001/youtubedownloader>

---

## 1. Workspace Structure

```text
youtubedownloader/
├── Cargo.toml                  # Cargo workspace (crates/core, crates/protube)
├── CHANGELOG.md                # Release history parsed by CI release packaging
├── install.sh / uninstall.sh   # Linux binary installer / Unix uninstaller
├── install.ps1 / uninstall.ps1 # Windows PowerShell installer/uninstaller
├── assets/                     # Studio artwork and workflow motion assets
├── crates/
│   ├── core/ (`protube-core`)
│   │   └── src/
│   │       ├── detector.rs     # Strict URL parsing, exact/bounded host matching, filename sanitization
│   │       ├── estimator.rs    # Concurrent preparation & peak simultaneous storage estimation
│   │       ├── storage_coord.rs# Shared SQLite cross-process instance leases & atomic capacity reservations
│   │       ├── sandbox.rs      # Linux user+netns+Landlock & AF_UNIX SSRF bridge; Windows capabilities probe
│   │       ├── net_guard.rs    # SSRF IP/hostname checks, SsrfConnectProxy & pinned reqwest redirects
│   │       ├── path_guard.rs   # Remote vs local output_dir isolation, symlink/reparse & reserved-name guards
│   │       ├── paths.rs        # ProTube data, config, and cache directory resolution
│   │       ├── process.rs      # Process-group (Unix) & Job Object (Windows) lifecycle + bounded stdio
│   │       ├── queue.rs        # Single authoritative dynamic scheduler, watchdog & SlotGuard
│   │       ├── cleanup.rs      # TransferGuard refcounted lifecycle cleanup, private staging & disk-full recovery
│   │       ├── youtube.rs      # Video (144p-4K) & Audio (MP3/M4A/WAV) + live/premiere VOD rules
│   │       ├── playlist.rs     # Flat playlist inspection, max-tier fallback & concurrent batch downloader
│   │       ├── instagram.rs    # Validated embed/GraphQL JSON + yt-dlp fallback (no thumbnail fallback on Reels)
│   │       ├── twitter.rs      # Validated vxtwitter/fxtwitter JSON + yt-dlp fallback
│   │       ├── ytdlp.rs        # Sandboxed yt-dlp runner (--ignore-config, --no-exec, DL_PROG telemetry)
│   │       ├── ffmpeg.rs       # Airgapped FFmpeg execution & M4A/MP3 cover-art tagging
│   │       └── store.rs        # SQLite settings, persistent history & shared update state
│   └── protube/ (`protube`)
│       └── src/
│           ├── auth.rs         # Pairing codes, sessions, constant-time compare, brute-force & CSRF middleware
│           ├── tls.rs          # Local ECDSA P-256 LAN TLS generator/loader + SHA-256 fingerprint
│           ├── range.rs        # RFC 9110 Byte Range, Suffix, If-Range, HEAD & GuardedFileStream
│           ├── web.rs          # Axum HTTP/HTTPS router (/api/*), SSE events & Range file delivery
│           ├── updater.rs      # Release-verified self-updater, SHA-256 staging/rollback & source fallback
│           ├── cli.rs          # Interactive terminal UI, live preparation HUD & cassette telemetry
│           └── ascii_art.rs    # RGB gradient pixel wordmark, studio cat, cassette frames & contact card
└── ui/                         # React + TypeScript + Vite + Tailwind browser/mobile UI
```

### Studio artwork and type

The two illustrated scenes use four-frame WebP sprite sheets derived from *Vtuber Loading* by RIOT MUSIC and *Confused Think About It* by Pudgy Penguins. The remaining scenes are original text drawings. The browser loads the selected sheet, steps through its frames with CSS, and pauses motion when the stage is offscreen or the tab is hidden. The illustrations, text scenes and display font are served by the local ProTube binary.

Browser headings use a compact Latin subset of Bricolage Grotesque. The terminal draws its wordmark with block characters and uses the terminal's configured typeface for prompts and paths. [Font license](../ui/public/fonts/Bricolage-OFL.txt)

---

## 2. Full Download Lifecycle

```mermaid
flowchart LR
    A["1. Parallel Prepare<br/>detector + yt-dlp inspect<br/>+ statvfs/GetDiskFreeSpaceExW"] --> B["2. Peak Estimator<br/>estimator.rs<br/>Split muxing + ZIP overlap"]
    B --> C["3. Atomic SQLite Lease<br/>storage_coord.rs<br/>Cross-process capacity check"]
    C --> D["4. Private Stage 0o700<br/>sandbox.rs + ytdlp/chunked<br/>AF_UNIX SSRF / Landlock"]
    D --> E["5. Watchdog + Postproc<br/>~400ms usage poll<br/>Airgapped FFmpeg mux/tag"]
    E --> F["6. Atomic Publish<br/>path_guard.rs -> Final file<br/>or ZIP64 + TransferGuard"]
    F --> G["7. Release & Evict<br/>Lease freed immediately<br/>Served TTL expiry"]
```

```mermaid
sequenceDiagram
    participant Client as Browser / Phone
    participant Auth as Auth Middleware + TLS
    participant Coord as storage_coord.rs (SQLite)
    participant Sched as Dynamic Scheduler + Watchdog
    participant Proc as Sandboxed yt-dlp / FFmpeg

    Client->>Auth: POST /api/auth/pair (8-char pairing code)
    Auth-->>Client: Set-Cookie protube_session (HttpOnly, Secure, SameSite=Strict) + CSRF token
    Client->>Auth: POST /api/inspect/prepare (Cookie + X-ProTube-Csrf)
    Auth-->>Client: Metadata + StorageAvailability + Peak Estimate
    Client->>Auth: POST /api/jobs (Cookie + X-ProTube-Csrf + Same-Origin)
    Auth->>Coord: Atomically reserve peak bytes against active OS instances & disk reserve
    Coord-->>Sched: Reservation lease granted (or HTTP error if over budget)
    Sched->>Proc: Spawn inside OS sandbox (Linux netns+Landlock / Windows Job Object)
    loop Real-time Telemetry & Watchdog
        Proc-->>Sched: DL_PROG bytes/speed/eta (~400ms disk scan checks budget overshoot)
        Sched-->>Client: SSE Event
    end
    Client->>Auth: GET /api/jobs/:id/file (Range: bytes=...)
    Auth-->>Client: 206 Partial Content (TransferGuard blocks cleanup during transfer)
```

---

## 3. Security & Sandbox Architecture

### LAN Authentication & Pairing (`auth.rs` + `tls.rs`)
- **Mandatory LAN auth:** Whenever `--lan` is active or a peer IP is non-loopback (determined from the TCP `PeerAddr` socket, never proxy headers), centralized `auth_middleware` protects all `/api/*` endpoints except `/api/health`, `/api/auth/status`, `/api/auth/pair`, and static UI assets.
- **Loopback convenience:** Default `protube --port 5050` binds strictly to `127.0.0.1` and operates without pairing for localhost requests.
- **Short-lived pairing exchange:** `protube --port 5050 --lan` generates an 8-character cryptographic pairing code (5-minute TTL, single-use rotation, press **Enter** in the terminal to regenerate anytime) and exchanges it via `POST /api/auth/pair` for a 256-bit random session token (`HttpOnly; SameSite=Strict; Secure` cookie) + CSRF token (`X-ProTube-Csrf`).
- **Brute-force protection:** Constant-time comparison on SHA-256 digests (`subtle::ConstantTimeEq`), per-IP failure lockout, and global pairing-attempt throttling (`429`).
- **Zero credentials in URLs or logs:** URL query parameters carrying `pin`, `token`, `session`, `auth`, or `code` are rejected (`400 Bad Request`). SSE (`/api/events`) and downloads (`/api/jobs/:id/file`) authenticate via cookie.
- **Origin & CSRF validation:** Accepts only `localhost` or IP-literal `Host` headers; mutating authenticated requests require matching same-site `Origin` + `X-ProTube-Csrf`.
- **LAN HTTPS by default:** `--lan` serves via `tokio-rustls` using a persisted ECDSA P-256 certificate (regenerated only when missing, invalid, or when the LAN IP changes) with its SHA-256 fingerprint printed at startup. Plain HTTP requires explicit `--allow-insecure-http`.

### URL Validation, SSRF & OS Subprocess Isolation (`detector.rs`, `net_guard.rs`, `sandbox.rs`)
- **Strict URL & source validation:** Rejects non-`http`/`https` schemes, embedded credentials (`user:pass@`), lookalike hosts (`youtube.com.evil.com`), profile/home pages without media IDs, and client-supplied `source` spoofing.
- **Linux OS-level isolation (`IsolationTier::StrictOs`):** On Linux hosts supporting unprivileged user namespaces (`CLONE_NEWUSER | CLONE_NEWNET`) and Landlock ABI, `yt-dlp` runs inside an isolated network namespace whose only egress is a bridged `AF_UNIX` socket routed through ProTube's host `SsrfConnectProxy`, combined with Landlock write confinement to the job's private staging directory. Local `ffmpeg` runs inside an airgapped namespace (`SandboxProfile::AirgappedMediaTool`) without network egress.
- **Linux compatibility fallback & Windows:** When user namespaces or Landlock are unavailable (or when `IsolationMode::BestEffort` permits it), `IsolationTier::FilesystemAndProxy` / `IsolationTier::ProxyCompatibility` configures `--proxy` and proxy environment variables alongside strict redirect/IP checks (`ClientBuilder::resolve_to_addrs`, max 5 hops, sensitive header stripping on cross-origin or HTTPS->HTTP redirects).
- **`IsolationMode` policy:** Configured via Settings (`Auto`, `Strict`, `BestEffort`). Under `Strict`, ProTube refuses to fall back silently if `StrictOs` requirements are unmet. Inspect live host posture anytime via terminal `[d] Diagnostics` or `GET /api/diagnostics`.

| Capability | Linux (`StrictOs`) | Windows (`ProxyCompatibility`) |
| :--- | :--- | :--- |
| **Network Egress Control** | `CLONE_NEWUSER \| CLONE_NEWNET` + `AF_UNIX` SSRF proxy bridge; airgapped `ffmpeg` | Loopback `SsrfConnectProxy` via `--proxy` & proxy env vars (not OS-enforced) |
| **Filesystem Write Scope** | Landlock write restriction to job staging dir + handle checks | Approved root canonicalization, `FILE_ATTRIBUTE_REPARSE_POINT` check, reserved-name sanitization |
| **Process Tree Cleanup** | `process_group(0)` -> `SIGTERM` then `SIGKILL` to `-pgid` | `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `taskkill /PID <pid> /T /F` |
| **Private Staging Mode** | Directory mode `0o700` inside `protube_inst_*` | Per-instance staging dir inside `%LOCALAPPDATA%`/cache |

### Output Directory Security (`path_guard.rs`)
- Remote clients cannot supply arbitrary absolute `output_dir` paths or overwrite host settings unless `--allow-remote-settings` is enabled.
- Playlist outputs validate containment inside the approved root (`test_playlist_contained_subdir_blocks_symlinks_and_escapes`), rejecting symlinks and Windows junctions/reparse points and atomically reserving collision-safe final filenames (`publish_staged_file`).

---

## 4. Storage Coordination, Estimation, Scheduler & HTTP Range

### Cross-Process Storage Coordination (`estimator.rs` + `storage_coord.rs`)
- **Parallel inspection (`/api/inspect/prepare`):** URL extraction and disk capacity inspection run concurrently, computing exact/estimated/unknown-size peak storage across split video+audio streams, FFmpeg muxing coexistence, playlists, and ZIP packaging (`/api/storage/estimate`).
- **Atomic SQLite reservations:** Independent ProTube processes register active heartbeat leases in shared SQLite storage and deduct other instances' live reservations plus `PROTUBE_MIN_FREE_DISK_BYTES` before admitting any job. Dead-instance cleanup checks both heartbeat expiry and PID/lock state while preserving unknown or unrelated directories.
- **Disk-full resilience:** When staging or write errors hit OS disk-full conditions (`ENOSPC`/`EDQUOT`), only the failed job's incomplete staging artifacts are removed while intact sibling files and cleanup continue even if the SQLite database cannot temporarily write.

### Dynamic Concurrency, RFC 9110 Range & Cleanup (`queue.rs`, `cleanup.rs`, `range.rs`)
- Single shared `SchedulerState` with `max_concurrency`, bounded pending queue (`PROTUBE_MAX_PENDING`, default `32`), `Notify` wakeups, and RAII `SlotGuard`.
- `GET` and `HEAD /api/jobs/:id/file` support byte ranges, suffix ranges (`-N`), `If-Range`, `416 Range Not Satisfiable`, and ZIP64 >4 GiB streaming while holding `TransferGuard` so active or interrupted transfers are never prematurely evicted.

---

## 5. Releases, Auto-Updater & CI/CD

- **Single version source of truth:** Workspace version lives in root `Cargo.toml` (`protube --version` / `protube --build-info`).
- **Release-gated updates:** `updater.rs` verifies non-draft GitHub Releases with matching platform binaries, `SHA256SUMS.txt`, and `release-manifest.json`, preventing downgrades or incomplete-CI notifications. `/api/update/apply` and `/api/update/skip` reject remote LAN clients (`403 Forbidden`) and active downloads (`409 Conflict`).
- **CircleCI optimized routing (`.circleci/`):** Feature branches run lightweight CI (adding `windows-compat` when Windows-sensitive files change), docs-only commits run `docs-only`, `main` application merges run concurrent Linux+Windows release builds + recoverable staged `latest` publishing, and `v*` tags promote verified commit artifacts cleanly.

### Startup Update Discovery & Clickable Contact (`v0.1.4`)
- **Non-blocking asynchronous background startup update discovery:** Removes the fixed ~1.2 s startup blocking cutoff in favor of non-blocking background discovery with bounded per-request timeouts (`PROTUBE_UPDATE_TIMEOUT_SECS`), exponential backoff retries, immediate exit cancellation, and a shared SQLite check cache (`PROTUBE_UPDATE_CACHE_TTL_SECS`, default `300` s).
- **Safe interactive notification timing:** Displays upgrade prompts when idle at a clean prompt boundary without corrupting partially typed text or active download progress bars (with safe boundary fallback on Windows console hosts).
- **Clickable OSC 8 terminal developer contact:** Renders `https://t.me/coder_chandan` as an OSC 8 hyperlink in compatible interactive terminals with plain-text URL fallback and strict `NO_COLOR`/`TERM=dumb`/non-TTY hygiene.
- **Per-release CI changelog extraction:** Reads exact version sections from `CHANGELOG.md` during CircleCI manifest packaging.

---

## 6. Documented Security & Resource Limitations (`v0.1.4`)

- **Temporary Storage Quotas (`cleanup.rs`, `storage_coord.rs`, `queue.rs`):** Capacity enforcement uses cross-process SQLite leases, host disk-reserve checks (`statvfs` / `GetDiskFreeSpaceExW`), and ~400 ms staging-directory polling to cancel over-budget downloads, rather than OS kernel block quotas (`cgroups` / `setrlimit`). Fast subprocess bursts can overshoot temporarily between scans before termination completes.
- **Subprocess Network Isolation (`sandbox.rs`, `net_guard.rs`, `ytdlp.rs`):** Strong OS network namespace isolation (`StrictOs`) applies to Linux hosts with unprivileged user namespaces and Landlock ABI. On Windows (`ProxyCompatibility`) or when running under `BestEffort` compatibility fallback or `PROTUBE_DISABLE_YTDLP_PROXY=1`, external subprocesses are not kernel-confined to the proxy and can bypass application proxy variables.
- **Filesystem TOCTOU (`path_guard.rs`):** Ancestor chains, targets, symlinks, and Windows reparse points are checked in Rust prior to tool execution, but external tools (`yt-dlp`, `ffmpeg`) open string paths rather than inherited directory file descriptors.


## v0.1.4 installation and progress

The end-user installation assistants verify a compatible release binary before invoking its local `--doctor --json` diagnostics. Explicit `build.sh` and `build.ps1` scripts retain source compilation. Installation and uninstallation preserve shared dependencies and user data.

Streaming subprocess callbacks receive stdout and stderr. Download progress is forced for redirected subprocess output. Processing stages without reliable totals are displayed without percentages, and successful publication determines completed status. Private staging retains existing ownership, lock and storage coordination. Windows adds the Hidden attribute to application staging without clearing existing attributes.

See [installation and release-candidate validation](INSTALLATION.md) for platform status, current dependency minima, package-manager limitations and native Windows verification gates.

# ProTube Architecture, Security & Usage Guide

**Version:** `v0.1.9` · **Repository:** <https://github.com/chandan0000001/youtubedownloader>

---

## 1. Workspace Structure

```text
youtubedownloader/
├── Cargo.toml                  # Cargo workspace (crates/core, crates/protube)
├── CHANGELOG.md                # Versioned changelog parsed by CI release packaging
├── install.sh / install.ps1    # End-user precompiled binary installers (Auto & Manual Setup)
├── build.sh / build.ps1        # Explicit developer source compilation scripts
├── uninstall.sh / uninstall.ps1# Safe ProTube-only uninstallers (preserve deps & user data)
├── assets/                     # Studio artwork and workflow motion assets
├── docs/
│   ├── INSTALLATION.md         # Installers, dependencies, diagnostics & config reference
│   ├── ARCHITECTURE_AND_USAGE.md
│   ├── RELEASE_NOTES_v0.1.2.md # Historical v0.1.2 security hardening notes
│   ├── RELEASE_NOTES_v0.1.3.md # Historical v0.1.3 sandbox & storage notes
│   ├── RELEASE_NOTES_v0.1.4.md # Historical v0.1.4 progress UI, installer & updater notes
│   ├── RELEASE_NOTES_v0.1.5.md # Historical v0.1.5 unified dependency manager & setup notes
│   └── RELEASE_NOTES_v0.1.6.md # v0.1.6 hybrid Instagram engine, gallery-dl & dynamic-port release notes
├── crates/
│   ├── core/ (`protube-core`)
│   │   └── src/
│   │       ├── dependencies.rs # Unified OS/distro/PM detection, local probes, setup lock & Auto/Manual plans
│   │       ├── detector.rs     # Strict URL parsing, exact/bounded host matching, filename sanitization
│   │       ├── estimator.rs    # Concurrent preparation & peak simultaneous storage estimation
│   │       ├── storage_coord.rs# Shared SQLite cross-process instance leases & atomic capacity reservations
│   │       ├── sandbox.rs      # Linux user+netns+Landlock & AF_UNIX SSRF bridge; Windows capabilities probe
│   │       ├── net_guard.rs    # SSRF IP/hostname checks, SsrfConnectProxy & pinned reqwest redirects
│   │       ├── path_guard.rs   # Remote vs local output_dir isolation, symlink/reparse & Hidden staging attr
│   │       ├── paths.rs        # ProTube data/config/cache paths + display_path friendly Windows formatter
│   │       ├── process.rs      # Process-group (Unix) & Job Object (Windows) lifecycle + bounded stdio lines
│   │       ├── queue.rs        # Single authoritative dynamic scheduler, watchdog & SlotGuard
│   │       ├── cleanup.rs      # TransferGuard refcounted lifecycle cleanup, private staging & disk-full recovery
│   │       ├── tty_prompt.rs   # Cross-platform prompt wake contract (Unix raw wakeup / Windows standard fallback)
│   │       ├── youtube.rs      # Video (144p-4K) & Audio (MP3/M4A/WAV) + live/premiere VOD & stage callbacks
│   │       ├── playlist.rs     # Flat playlist inspection, max-tier fallback & concurrent batch downloader
│   │       ├── gallerydl.rs    # Sandboxed gallery-dl (--dump-json) runner, carousel parser, error & auth helpers
│   │       ├── instagram.rs    # Canonical /share/ resolver, Polaris data-sjs/embed -> gallery-dl -> yt-dlp + retry
│   │       ├── twitter.rs      # Validated vxtwitter/fxtwitter JSON + yt-dlp fallback
│   │       ├── ytdlp.rs        # Sandboxed yt-dlp runner (--ignore-config, --no-remote-components, DL_PROG)
│   │       ├── ffmpeg.rs       # Airgapped FFmpeg execution & M4A/MP3 cover-art tagging
│   │       └── store.rs        # SQLite settings, persistent history & shared update state
│   └── protube/ (`protube`)
│       └── src/
│           ├── auth.rs         # Pairing codes, port-scoped sessions, constant-time compare, Host/Origin/CSRF middleware
│           ├── ports.rs        # CLI --<port>/--port auto validation, WHATWG restricted-port checks & atomic bind
│           ├── tls.rs          # Local ECDSA P-256 LAN TLS generator/loader + SHA-256 fingerprint
│           ├── range.rs        # RFC 9110 Byte Range, Suffix, If-Range, HEAD & GuardedFileStream
│           ├── setup.rs        # Interactive `protube setup` assistant, `--doctor`, startup/upgrade gating & spinner HUD
│           ├── web.rs          # Axum HTTP/HTTPS router (/api/*), Dependency Manager endpoints & Range file delivery
│           ├── updater.rs      # Non-blocking background updater, SHA-256 staging/rollback & source fallback
│           ├── cli.rs          # Interactive terminal UI, live preparation HUD, indeterminate FFmpeg stages & cassette UI
│           └── ascii_art.rs    # RGB gradient pixel wordmark, studio cat, cassette frames & OSC 8 contact card
└── ui/                         # React + TypeScript + Vite + Tailwind browser/mobile UI
```

### Studio artwork and type

The two illustrated scenes use four-frame WebP sprite sheets derived from *Vtuber Loading* by RIOT MUSIC and *Confused Think About It* by Pudgy Penguins. The remaining scenes are original text drawings. The browser loads the selected sheet, steps through its frames with CSS, and pauses motion when the stage is offscreen or the tab is hidden. The illustrations, text scenes and display font are served by the local ProTube binary.

Browser headings use a compact Latin subset of Bricolage Grotesque. The terminal draws its wordmark with block characters and uses the terminal's configured typeface for prompts and paths. [Font license](../ui/public/fonts/Bricolage-OFL.txt)

---

## 2. Full Download Lifecycle

```mermaid
flowchart LR
    A["1. Parallel Prepare<br/>detector + dependencies + yt-dlp inspect<br/>+ statvfs/GetDiskFreeSpaceExW"] --> B["2. Peak Estimator<br/>estimator.rs<br/>Est. media vs Est. peak"]
    B --> C["3. Atomic SQLite Lease<br/>storage_coord.rs<br/>Cross-process capacity check"]
    C --> D["4. Private Stage (.protube_tmp)<br/>0o700 Unix / Hidden attr Windows<br/>sandbox.rs + ytdlp --newline --progress"]
    D --> E["5. Watchdog + Indeterminate Postproc<br/>~400ms usage poll · FFmpeg Merging<br/>MP3/M4A/WAV Convert · EmbedThumbnail"]
    E --> F["6. Atomic Publish<br/>path_guard.rs -> Friendly path<br/>or ZIP64 + TransferGuard (100%)"]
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
    Sched->>Proc: Enforce require_for_source, then spawn inside OS sandbox
    loop Real-time Telemetry & Watchdog
        Proc-->>Sched: stdout + stderr DL_PROG / FFmpeg stages (~400ms disk scan)
        Sched-->>Client: SSE Event (indeterminate during conversion until publish)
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
- **Origin, Host & Dynamic Port Security (`ports.rs`, `auth.rs`):** Accepts only `localhost` or IP-literal `Host` headers whose effective port matches the actual bound TCP port, rejects arbitrary DNS names, requires matching scheme + host + bound port on `Origin`, enforces `X-ProTube-Csrf` on state mutations, and scopes session cookies per port and server instance (`protube_session_<port>` + `instance_id`) so concurrent ProTube instances never authenticate against one another. Browser mode supports `--port <1-65535|auto>` and `--<port>` shorthand (`--5050`, `--5173`), blocks WHATWG Fetch restricted ports (`6000`, etc.), binds listeners atomically without check-then-bind races, and handles occupied ports safely without terminating other processes.
- **LAN HTTPS by default:** `--lan` serves via `tokio-rustls` using a persisted ECDSA P-256 certificate (regenerated only when missing, invalid, or when the LAN IP changes) with its SHA-256 fingerprint printed at startup. Plain HTTP requires explicit `--allow-insecure-http`.

### URL Validation, SSRF & OS Subprocess Isolation (`detector.rs`, `net_guard.rs`, `sandbox.rs`)
- **Strict URL & source validation:** Rejects non-`http`/`https` schemes, embedded credentials (`user:pass@`), lookalike hosts (`youtube.com.evil.com`), profile/home pages without media IDs, and client-supplied `source` spoofing.
- **Instagram authentication & route guards (`gallerydl.rs`, `web.rs`, `cli.rs`):** Supports Netscape `cookies.txt` validation (`sessionid`, non-symlink, <= 2 MiB, stored privately with `0o600` isolated from YouTube/X cookies) and browser cookie profiles. `/api/instagram/auth` is local-only (`403 Forbidden` over LAN), host paths are redacted on LAN `GET /api/settings`, and credentials are never sent on initial anonymous checks or logged.
- **Linux OS-level isolation (`IsolationTier::StrictOs`):** On Linux hosts supporting unprivileged user namespaces (`CLONE_NEWUSER | CLONE_NEWNET`) and Landlock ABI, `yt-dlp` and `gallery-dl` run inside an isolated network namespace whose only egress is a bridged `AF_UNIX` socket routed through ProTube's host `SsrfConnectProxy`, combined with Landlock write confinement to the job's private staging directory. Local `ffmpeg` runs inside an airgapped namespace (`SandboxProfile::AirgappedMediaTool`) without network egress.
- **Linux compatibility fallback & Windows:** When user namespaces or Landlock are unavailable (or when `IsolationMode::BestEffort` permits it), `IsolationTier::FilesystemAndProxy` / `IsolationTier::ProxyCompatibility` configures `--proxy` and proxy environment variables alongside strict redirect/IP checks (`ClientBuilder::resolve_to_addrs`, max 5 hops, sensitive header stripping on cross-origin or HTTPS->HTTP redirects).
- **`IsolationMode` policy:** Configured via Settings (`Auto`, `Strict`, `BestEffort`). Under `Strict`, ProTube refuses to fall back silently if `StrictOs` requirements are unmet. Inspect live host posture anytime via terminal `[d] Diagnostics` or `GET /api/diagnostics`.

| Capability | Linux (`StrictOs`) | Windows (`ProxyCompatibility`) |
| :--- | :--- | :--- |
| **Network Egress Control** | `CLONE_NEWUSER \| CLONE_NEWNET` + `AF_UNIX` SSRF proxy bridge; airgapped `ffmpeg` | Loopback `SsrfConnectProxy` via `--proxy` & proxy env vars (not OS-enforced) |
| **Filesystem Write Scope** | Landlock write restriction to job staging dir + handle checks | Approved root canonicalization, `FILE_ATTRIBUTE_REPARSE_POINT` check, reserved-name sanitization |
| **Process Tree Cleanup** | `process_group(0)` -> `SIGTERM` then `SIGKILL` to `-pgid` | `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `taskkill /PID <pid> /T /F` |
| **Private Staging Visibility** | Directory mode `0o700` inside `.protube_tmp/instances/protube_inst_*` | `FILE_ATTRIBUTE_HIDDEN` set on `.protube_tmp` preserving other attributes |

### Output Directory Security & Friendly Presentation (`path_guard.rs`, `paths.rs`)
- Remote clients cannot supply arbitrary absolute `output_dir` paths or overwrite host settings unless `--allow-remote-settings` is enabled.
- Playlist outputs validate containment inside the approved root (`test_playlist_contained_subdir_blocks_symlinks_and_escapes`), rejecting symlinks and Windows junctions/reparse points and atomically reserving collision-safe final filenames (`publish_staged_file`).
- `paths::display_path` strips `\\?\` and converts `\\?\UNC\` strictly at display boundaries (CLI completion/errors/settings/history and React UI) while keeping canonical internal paths untouched.

---

## 4. Storage Coordination, Estimation, Scheduler & Progress UI

### Dependency Diagnostics & Setup Assistant (`dependencies.rs`, `setup.rs`, `--doctor`, `protube setup`)
- Detects OS, CPU architecture, Linux `/etc/os-release` distribution family, package manager (`WinGet`, `Pacman`, `DNF`, `APT`, `Zypper`, plus macOS `Homebrew` source compatibility), and executable `PATH` validity.
- Runs parallel bounded 8-second local checks (`yt-dlp >= 2025.11.12`, `ffmpeg >= 4.4`, `ffprobe >= 4.4`, `deno >= 2.3.0`, `yt-dlp-ejs` via `--ignore-config --no-remote-components --verbose --simulate`, and `gallery-dl >= 1.32.20` non-blocking for YouTube/X), cleanly distinguishing `Installed`, `Missing`, `Incompatible`, `Inaccessible`, and `Unverified`.
- Fixes `protube --doctor` so ready systems never print repair prompts; exposes `/api/dependencies` & `/api/dependencies/recheck` (with Windows Registry `PATH` refresh) in Browser Settings while forbidding remote LAN setup calls (`POST /api/dependencies/setup` -> `403 Forbidden`).
- Integrates into first launch, `protube update` post-upgrade verification (with `release-manifest.json` `dependencies` compatibility metadata), pre-download gating (`require_for_source`), `install.sh` / `install.ps1`, and exclusive `setup.lock` concurrency safety.

### Cross-Process Storage Coordination (`estimator.rs` + `storage_coord.rs`)
- **Parallel inspection (`/api/inspect/prepare`):** URL extraction and disk capacity inspection run concurrently, computing **Est. media**, **Est. peak** (coexisting split tracks, FFmpeg muxing, and ZIP overlap), reserved space, and available host storage (`/api/storage/estimate`).
- **Atomic SQLite reservations:** Independent ProTube processes register active heartbeat leases in shared SQLite storage and deduct other instances' live reservations plus `PROTUBE_MIN_FREE_DISK_BYTES` before admitting any job. Dead-instance cleanup checks both heartbeat expiry and PID/lock state while preserving unknown or unrelated directories.
- **Disk-full resilience:** When staging or write errors hit OS disk-full conditions (`ENOSPC`/`EDQUOT`), only the failed job's incomplete staging artifacts are removed while intact sibling files and cleanup continue even if the SQLite database cannot temporarily write.

### Streaming Progress, Dynamic Concurrency & RFC 9110 Range (`ytdlp.rs`, `process.rs`, `queue.rs`, `range.rs`)
- `process.rs` drains both stdout and stderr lines to streaming callbacks while capping bounded stderr tails (64 KB). `ytdlp.rs` passes `--newline --progress --no-colors` so progress emits cleanly over redirected pipes and transitions to indeterminate `0.0%` processing phases (`FFmpeg Merging`, `MP3/M4A/WAV conversion`, `Embedding thumbnail`, `Writing metadata`, `Verifying and publishing final file`) until final publish sets `100%`.
- Single shared `SchedulerState` with `max_concurrency`, bounded pending queue (`PROTUBE_MAX_PENDING`, default `32`), `Notify` wakeups, and RAII `SlotGuard`.
- `GET` and `HEAD /api/jobs/:id/file` support byte ranges, suffix ranges (`-N`), `If-Range`, `416 Range Not Satisfiable`, and ZIP64 >4 GiB streaming while holding `TransferGuard`.

---

## 5. Releases, Auto-Updater, Clickable Contact & CI/CD

- **Single version source of truth:** Workspace version lives in root `Cargo.toml` (`protube --version` / `protube --build-info`).
- **Non-blocking startup updater & shared cache (`updater.rs`, `tty_prompt.rs`):** Checks GitHub Releases asynchronously with `PROTUBE_UPDATE_TIMEOUT_SECS` (12 s), backoff retries, clean exit cancellation, and a 300-second shared SQLite cache (`PROTUBE_UPDATE_CACHE_TTL_SECS`). Unix uses async raw TTY wakeups without clobbering active typing; Windows uses `FallbackToStandardPrompt` at clean command boundaries. `/api/update/apply` and `/api/update/skip` reject remote LAN clients (`403 Forbidden`) and active downloads (`409 Conflict`).
- **Clickable OSC 8 terminal contact (`ascii_art.rs`):** Emits OSC 8 hyperlinks for `https://t.me/coder_chandan` in interactive color-capable terminals and falls back cleanly to plain HTTPS URLs under `NO_COLOR`, `TERM=dumb`, or redirected output.
- **CircleCI routing (`.circleci/`):** Feature branches run `lightweight-ci` (automatically adding `windows-compat` when installers or Windows-sensitive Rust modules change); docs-only commits run `docs-only`; `validation_only=true` runs `ci-tests`, `build-linux`, `build-windows` (with native Windows installer fixture tests), and `verify-artifacts`; `main` merges publish recoverable staged `latest` releases; `v*` tags promote verified commit artifacts cleanly.

---

## 6. Documented Security & Resource Limitations (`v0.1.7`)

- **Temporary Storage Quotas (`cleanup.rs`, `storage_coord.rs`, `queue.rs`):** Capacity enforcement uses cross-process SQLite leases, host disk-reserve checks (`statvfs` / `GetDiskFreeSpaceExW`), and ~400 ms staging-directory polling to cancel over-budget downloads, rather than OS kernel block quotas (`cgroups` / `setrlimit`). Fast subprocess bursts can overshoot temporarily between scans before termination completes.
- **Subprocess Network Isolation (`sandbox.rs`, `net_guard.rs`, `ytdlp.rs`):** Strong OS network namespace isolation (`StrictOs`) applies to Linux hosts with unprivileged user namespaces and Landlock ABI. On Windows (`ProxyCompatibility`) or when running under `BestEffort` compatibility fallback or `PROTUBE_DISABLE_YTDLP_PROXY=1`, external subprocesses are not kernel-confined to the proxy and can bypass application proxy variables.
- **Filesystem TOCTOU (`path_guard.rs`):** Ancestor chains, targets, symlinks, and Windows reparse points are checked in Rust prior to tool execution, but external tools (`yt-dlp`, `ffmpeg`) open string paths rather than inherited directory file descriptors.


## 7. Native application lifecycle (v0.1.7)

`crates/protube/src/lifecycle/` is separate from media processing. CLI lifecycle dispatch precedes `ProTubeEngine::init`. A fixed per-user layout derives deletion authority independently of the untrusted JSON manifest; manifest path/scope/version/hash/integration validation cannot authorize arbitrary targets. Source/portable/custom/package locations remain distinct. Install scripts verify release payloads and hand v0.1.7 registration/rollback to the native executable; source builds use the same path.

`operation.lock` serializes install/update/uninstall. Runtime shared locks protect live application instances from removal. Uninstall additionally checks legacy instance locks within the known temporary workspace. Purge rejects custom overrides and deletes only the displayed database/WAL/SHM and managed Instagram cookie files; it does not recursively traverse downloaded media, reservations or source checkouts. Shared coordination roots may persist. Symlink/reparse ancestor checks protect lifecycle paths, but same-user filesystem races remain a residual limitation; this is not a new kernel filesystem sandbox.

Windows integration uses HKCU's ProTube uninstall key, safe executable quoting, dedicated user PATH and embedded PE resources. Registry tests use disposable application-specific HKCU scopes. The Windows native helper validates its token, fixed paths, hashes and parent-exit wait before removal; unsupported image cleanup is reported as deferred. No shell helper is generated. The optional native Start Menu shortcut is selected with `--install --start-menu`.

The updater captures the launch executable path before Unix rename, verifies a downloaded binary's version/commit before replacement, records installed-versus-running state, and updates managed registration. It does not claim a running process upgraded in place. CLI returns out of the old input loop; verified restart occurs after releasing engine/runtime resources. Browser restart uses host-only authorization and a shared enqueue/restart gate, waits for inactive jobs, preserves the concrete port, then reconnects with bounded polling. Live in-memory sessions are re-established after restart. Existing history/settings/reservations persist.

The standalone website remains independently built; website/docs-only changes retain the skip route. Lifecycle/resources/build-script changes select Windows validation. Full validate-only keeps publishing disabled; the existing rolling/versioned release and verified tag-artifact reuse architecture is unchanged. Future Authenticode signing belongs before checksum/manifest generation and requires separate owner-managed credentials; none are added to CI.

See [installation and removal](INSTALLATION.md), [Instagram authentication](INSTAGRAM_AUTHENTICATION.md), [v0.1.9 release notes](RELEASE_NOTES_v0.1.9.md), [v0.1.8 release notes](RELEASE_NOTES_v0.1.8.md), and [v0.1.7 release notes](RELEASE_NOTES_v0.1.7.md). Historical release notes are preserved unchanged.

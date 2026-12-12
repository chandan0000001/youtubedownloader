# ProTube v0.1.6 — Instagram Media Engine, `gallery-dl` Integration & Dynamic Ports (Release Candidate)

> **Status:** Release candidate (`feature/instagram-media-engine`), pending final CircleCI validation and explicit release approval. The latest published stable release remains `v0.1.5` until `v0.1.6` is merged and published.

ProTube `v0.1.6` introduces a dedicated hybrid Instagram extraction engine, canonical `/share/` link resolution, sandboxed external `gallery-dl` support, automatic full-carousel downloads with partial-failure retry, isolated response-based Instagram authentication, `gallery-dl >= 1.32.20` lifecycle management inside the `v0.1.5` dependency assistant, and dynamic port selection with per-port/per-instance session isolation.

## Key Improvements

- **Canonical Instagram URL & Share Resolution (`detector.rs`, `instagram.rs`, `net_guard.rs`):**
  - Supports `/p/<shortcode>/`, `/reel/<shortcode>/`, `/reels/<shortcode>/`, `/tv/<shortcode>/`, user-prefixed `/<username>/{p,reel,reels,tv}/<shortcode>/`, `/share/<token>/`, and `/share/{p,reel,reels,tv}/<token>/`, treating presentation parameters like `?img_index=` strictly as non-filtering hints and normalizing to the canonical post URL.
  - Resolves `/share/` URLs server-side using navigation headers (`Sec-Fetch-Dest`, `Sec-Fetch-Mode`, `Sec-Fetch-Site`), per-hop HTTPS + `instagram.com` host allowlist checks, DNS/SSRF validation, sensitive header stripping, zero cookies on initial resolution, and canonical `<link rel="canonical">` parsing—never mistaking a share token for a media shortcode.
  - Explicitly rejects deferred Instagram URLs (`Stories`, returning an actionable message with optional clickable reference `https://www.snapgram.io/instagram-story-downloader/` for public stories; `Highlights`; and `Profile` pages).
- **Hybrid Instagram Pipeline with Sandboxed `gallery-dl` (`gallerydl.rs`, `instagram.rs`):**
  - **Stage 1 (Native Rust Polaris `data-sjs` + Embed Fallback):** Inspects the SSRF-pinned post page (`xig_polaris_media.if_not_gated_logged_out` via document navigation headers) alongside legacy embed completeness checks (`carousel_media_count` / `edge_sidecar_to_children`), picking full-resolution uncropped image/video candidates in original carousel order and rejecting Reel thumbnail downgrades.
  - **Stage 2 (Sandboxed `gallery-dl >= 1.32.20`, external GPLv2 CLI):** Invoked via `--config-ignore --dump-json` inside ProTube's OS sandbox (`CLONE_NEWUSER | CLONE_NEWNET` + `Landlock` + `AF_UNIX` SSRF proxy bridge on Linux; Job Objects + loopback SSRF proxy on Windows) whenever guest HTML metadata is gated or incomplete (such as endpoints returning `401 Unauthorized` on `/api/v1/media/<id>/info/`, upstream `gallery-dl` #6688 / #9564), skipping preview thumbnails (`type == "p"`) and sorting/numbering full carousels as `ig_<SHORTCODE>_00001.<ext>`.
  - **Stage 3 (`yt-dlp` Video/Reel Fallback):** Handles DASH/HLS Reel & video streams without downgrading Videos to cover thumbnails.
- **Full Carousel Downloads & Partial-Failure Retry (`chunked.rs`, `queue.rs`, `cli.rs`, `QueuePanel.tsx`):**
  - Downloads all carousel photos and videos automatically at best available source quality (zero resolution downgrade or unnecessary re-encoding; X/Twitter behavior preserved).
  - Preserves completed media files cleanly if partial items fail or storage hits an error, reporting exact counts (`"8 of 10 media items downloaded successfully. 2 items failed."`) and providing **Retry failed items** in both CLI and Browser UI (`/api/jobs/{id}/retry`).
- **Isolated Response-Based Instagram Auth & Error Classification (`gallerydl.rs`, `web.rs`, `SettingsPanel.tsx`):**
  - Always attempts anonymous public extraction first; retries with credentials once only on auth-recoverable responses (`AuthenticationRequired`, `SessionExpired`, `PrivateContentDenied`, `AgeOrEligibilityRestricted`)—never spamming retries on rate limits (`429`), unavailable (`404`), or network failures.
  - Stores Instagram cookie settings independently from YouTube/X cookies (`instagram_cookie_source` / `instagram_cookie_file_path`), validates Netscape `cookies.txt` (`sessionid` present, no symlinks, <= 2 MiB), writes managed cookie files with `0600` permissions, masks host paths and rejects remote mutations over `--lan` (`403 Forbidden`), and never logs secrets.
- **Extended Dependency & Setup Assistant (`dependencies.rs`, `setup.rs`, `install.sh`, `install.ps1`):**
  - Adds **`gallery-dl >= 1.32.20`** as the sixth inspected dependency (WinGet `mikf.gallery-dl`, Arch `pacman`, isolated `pipx` / distro packages without `--break-system-packages`, macOS `Homebrew`).
  - Keeps YouTube and X downloads completely **non-blocked** when `gallery-dl` is absent (`require_for_source`), preserves shared `gallery-dl` and `python`/`pipx` in `uninstall.sh` / `uninstall.ps1`, and updates `release-manifest.json` (`dependencies.gallery_dl: "1.32.20"`).
- **Dynamic Port Management & Cross-Instance Isolation (`ports.rs`, `auth.rs`, `web.rs`):**
  - Supports `--port <1-65535|auto>` and numeric shorthand flags (`--5050`, `--5173`, `--8080`, `--9000`) while keeping plain `protube` in normal CLI mode and rejecting invalid, negative, conflicting, and WHATWG browser-restricted ports (`6000`, `22`, `5060`, `10080`, etc.).
  - Retains the bound `TcpListener` directly (`resolve_and_bind_listener`) to eliminate check-then-bind races, suggests an open port on conflicts (prompting interactively or returning an actionable error in non-interactive mode without terminating other applications), prints clickable OSC 8 Local/LAN URLs (LAN URL shown only under `--lan`), and displays the actual port in React UI headers/settings.
  - Enforces exact bound-port matching on `Host` and `Origin` checks alongside per-port/per-instance session cookies (`protube_session_<port>`) so concurrent ProTube browser servers cannot cross-authenticate.

## Verification Scope & Limitations

- Live verification on the host covers public `/share/` canonical resolution (`https://www.instagram.com/share/GmTlUB_wr`), full public multi-image carousel extraction (`Dgu0wankfmF` 12 items with `?img_index=1` and `DgsAkxKGMsf` 7 items), and public Reel HD download (`Dg1radxBcBj`), alongside sandboxed Rust/React/Python suites (mocked `gallery-dl` JSON, Netscape cookies, expired/invalid cookie rejection, HTTP LAN `403` guards, partial carousel failure & retry).
- Instagram posts where Meta explicitly gates anonymous access (`if_not_gated_logged_out: null` + `/api/v1/media/.../info/` `401 Unauthorized`) cannot be extracted anonymously without a user-configured Instagram session in `Settings -> Instagram Auth`.

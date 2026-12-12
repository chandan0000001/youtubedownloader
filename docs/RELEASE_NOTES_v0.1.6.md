# ProTube v0.1.6 — Instagram Media Engine, `gallery-dl` Integration & Dynamic Ports

> **Status:** Published on 2026-12-12. [Permanent v0.1.6](https://github.com/chandan0000001/youtubedownloader/releases/tag/v0.1.6) and [rolling latest](https://github.com/chandan0000001/youtubedownloader/releases/tag/latest) use commit `56ada504c761badd17d66706a63ac49bdd1be202e4728640c8d9b985a85e02f2`.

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

- Pre-release live verification on the host covers public `/share/` canonical resolution (`https://www.instagram.com/share/GmTlUB_wr`), full public multi-image carousel extraction (`Dgu0wankfmF` 12 items with `?img_index=1` and `DgsAkxKGMsf` 7 items), and public Reel HD download (`Dg1radxBcBj`), alongside sandboxed Rust/React/Python suites (mocked `gallery-dl` JSON, Netscape cookies, expired/invalid cookie rejection, HTTP LAN `403` guards, partial carousel failure & retry).
- Instagram posts where Meta explicitly gates anonymous access (`if_not_gated_logged_out: null` + `/api/v1/media/.../info/` `401 Unauthorized`) cannot be extracted anonymously without a user-configured Instagram session in `Settings -> Instagram Auth`.

## Release Verification

- [Validate-only pipeline #53](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/53): tests, Linux and Windows builds, and artifact verification passed for the exact feature commit.
- [Production pipeline #54](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/54): main used that same commit; tests, both builds, verification and publishing passed.
- [Tag promotion pipeline #56](https://app.circleci.com/pipelines/github/chandan0000001/youtubedownloader/56): verified artifact reuse and publishing passed without recompilation.

| Binary | Bytes | SHA-256 |
| --- | ---: | --- |
| Linux x86_64 | 27,991,880 | `59f2291142348e8276ad7c846cf113c1a8ffcff5d91d0189783cf258d399187a` |
| Windows x86_64 | 20,670,464 | `870cc5707411a417c63c928ace0d7636c485a9cf3f1d2229a2b76d1980aa77e9` |

Downloaded Linux binaries passed version/build-identity/help smoke checks. The published v0.1.5 Linux executable discovered v0.1.6 through live GitHub update lookup in an isolated test profile. Windows CI passed; interactive Windows 11 installation and real Instagram account sessions were not rerun during publication. No new macOS or ARM binary support is claimed.

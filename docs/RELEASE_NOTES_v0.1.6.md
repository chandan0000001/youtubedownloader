# ProTube v0.1.6 — Instagram Media Engine & `gallery-dl` Integration (Release Candidate)

> **Status:** Release candidate (`feature/instagram-media-engine`), pending final CircleCI validation and explicit release approval. The latest published stable release remains `v0.1.5` until `v0.1.6` is merged and published.

ProTube `v0.1.6` introduces a dedicated hybrid Instagram extraction engine, canonical `/share/` link resolution, sandboxed external `gallery-dl` support, automatic full-carousel downloads with partial-failure retry, isolated response-based Instagram authentication, and `gallery-dl >= 1.32.20` lifecycle management inside the `v0.1.5` dependency assistant.

## Key Improvements

- **Canonical Instagram URL & Share Resolution (`detector.rs`, `instagram.rs`, `net_guard.rs`):**
  - Supports `/p/<shortcode>/`, `/reel/<shortcode>/`, `/reels/<shortcode>/`, `/tv/<shortcode>/`, user-prefixed `/<username>/{p,reel,reels,tv}/<shortcode>/`, `/share/<token>/`, and `/share/{p,reel,reels,tv}/<token>/`.
  - Resolves `/share/` URLs server-side using navigation headers (`Sec-Fetch-Dest`, `Sec-Fetch-Mode`, `Sec-Fetch-Site`), per-hop HTTPS + `instagram.com` host allowlist checks, DNS/SSRF validation, sensitive header stripping, zero cookies on initial resolution, and canonical `<link rel="canonical">` parsing—never mistaking a share token for a media shortcode.
  - Explicitly rejects deferred Instagram URLs (`Stories`, returning an actionable message with optional clickable reference `https://www.snapgram.io/instagram-story-downloader/` for public stories; `Highlights`; and `Profile` pages).
- **Hybrid Instagram Pipeline with Sandboxed `gallery-dl` (`gallerydl.rs`, `instagram.rs`):**
  - **Stage 1 (Native Rust Embed/GraphQL):** Extracts anonymous public single posts/reels fast while enforcing strict sidecar carousel counts (`carousel_media_count` / `edge_sidecar_to_children`) and rejecting Reel thumbnail downgrades.
  - **Stage 2 (Sandboxed `gallery-dl >= 1.32.20`, external GPLv2 CLI):** Invoked via `--config-ignore --dump-json` inside ProTube's OS sandbox (`CLONE_NEWUSER | CLONE_NEWNET` + `Landlock` + `AF_UNIX` SSRF proxy bridge on Linux; Job Objects + loopback SSRF proxy on Windows), skipping preview thumbnails (`type == "p"`) and sorting/numbering full carousels as `ig_<SHORTCODE>_00001.<ext>`. Chosen alongside native extraction because upstream `gallery-dl >= 1.32.20` decodes `/share/` tokens and full sidecar metadata cleanly when Instagram's unauthenticated embed endpoint omits carousel items.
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

## Verification Scope & Limitations

- Local verification covers all `protube-core` / `protube` Rust unit & integration suites, React production build & tests, CircleCI script/installer tests (mocked `gallery-dl` JSON, Netscape cookie validation, mocked LAN HTTP security checks, loopback share resolution, partial carousel retry), plus live host checks for `/share/GmTlUB_wr` canonical resolution and `/reels/Dg1radxBcBj/` download when `gallery-dl` is absent on PATH.
- Authenticated private/age-gated Instagram posts and full live `gallery-dl` mixed-carousel extractions require `gallery-dl >= 1.32.20` and a valid host Instagram session, and were validated via isolated fixture suites rather than live host credentials.

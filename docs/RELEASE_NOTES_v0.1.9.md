# ProTube v0.1.9 — Reddit Downloader & Modular Architecture

**Release Date:** December 30, 2026

## What's New

- **Reddit Downloader (`crates/core/src/reddit/`):**
  - Supports Reddit image posts, video posts, multi-image galleries, and `/s/` share links (`/r/.../s/...`, `/r/.../comments/...`).
  - Resolves `/s/` share URLs through SSRF-validated, domain-pinned redirects (`resolve_reddit_share_url`) and rejects text-only posts cleanly without false errors or empty files.
  - Organizes downloaded Reddit media under `Downloads/ProDownloader/Reddit/`.
- **Modular Codebase & Extracted Test Suites:**
  - Reorganized `crates/core/src/` into domain folders (`download/chunk/`, `engine/`, `instagram/`, `os/sandbox/`, `reddit/`, `security/`, `storage/{cleanup,coordinator}/`, `x/`, `youtube/`) and `crates/protube/src/` into `cli/`, `lifecycle/`, `server/`, `setup/`, `updater/`, `web/`.
  - Extracted inline `#[cfg(test)]` modules out of production files into `crates/core/tests/` and `crates/protube/tests/`.
- **Verified Live Platform Coverage:**
  - Live QA passed on YouTube Shorts (`1080p` video + `MP3` audio), Instagram (`/share/` and `/p/` video), X status videos, and Reddit (image, video, 9-image gallery, and text-only rejection).
  - Preserves all `v0.1.8` YouTube Shorts `1080p` + 64 MiB metadata cap fixes, `v0.1.7` native lifecycle manager, and `v0.1.6` hybrid Instagram engine + dynamic ports.

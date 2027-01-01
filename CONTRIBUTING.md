# Contributing to ProTube

Thank you for your interest in contributing to ProTube!

## Development Setup

- **Rust:** Stable toolchain (`rustfmt` and `clippy` required)
- **Node.js:** Node 20+ for `ui/` and `website/`
- **Runtime Tools (for live QA):** `yt-dlp`, `ffmpeg`, `ffprobe`, `deno`, `yt-dlp-ejs`, and optional `gallery-dl`

## Repository Layout

- `crates/core/` (`protube-core`): Download engine, URL detector, SSRF/path/sandbox security, SQLite storage coordination, and platform extractors (`youtube/`, `instagram/`, `reddit/`, `x/`).
- `crates/protube/` (`protube`): CLI, Axum HTTP/HTTPS server, LAN pairing/auth, lifecycle manager, dependency assistant, and auto-updater.
- `ui/`: Embedded React + TypeScript + Vite browser interface.
- `website/`: Standalone documentation and download website.
- `.circleci/`: Primary CI/CD pipeline configuration and verification scripts.

## Before Opening a Pull Request

Run the local verification suite before pushing:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 -B -m unittest discover -s .circleci/scripts -p 'test_*.py' -v
npm --prefix ui run build && npm --prefix ui test
npm --prefix website run build && node --test website/tests/release.test.ts
```

## Guidelines

- Keep changes modular and place new tests under `crates/*/tests/`, `ui/tests/`, or `website/tests/`.
- Preserve existing SSRF, path-containment, LAN authentication, and sandbox guarantees.
- Never commit personal `cookies.txt`, tokens, or large local media/showcase files.

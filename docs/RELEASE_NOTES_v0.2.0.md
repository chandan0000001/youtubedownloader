# ProTube v0.2.0 — Speedups, Multi-Arch Packaging & Governance

**Release Date:** January 1, 2027

## What's New

- **Winter Snow Terminal UI:** Replaced the default rainbow RGB Fade banner with a crisp **Winter Snow** theme featuring drifting snowflakes and glacier-cyan/ice-white terminal accents.
- **Faster Chunked & Fragmented Downloads:**
  - Replaced per-chunk `.part` files and sequential merge copies with pre-allocated staged files and direct positional offset writes (`write_at` on Unix, `seek_write` on Windows).
  - Tuned chunked transfers to `24 MiB` threshold, `4 MiB` chunks, and `8` concurrent workers, and unified `--concurrent-fragments 8` / `--http-chunk-size 4M` across YouTube, X, Instagram, and Reddit extractors.
- **Multi-Architecture & Packaged Release Assets:**
  - Added Linux `aarch64` (`aarch64-unknown-linux-gnu`) binary builds alongside Linux `x86_64` and Windows `x86_64`.
  - Publishes versioned `.tar.gz` and `.zip` archives (`protube-v0.2.0-x86_64-unknown-linux-gnu.tar.gz`, `protube-v0.2.0-aarch64-unknown-linux-gnu.tar.gz`, `protube-v0.2.0-x86_64-pc-windows-msvc.zip`) and `checksums.txt` / `SHA256SUMS` alongside raw updater binaries (`protube-linux-x86_64`, `protube-windows-x86_64.exe`, `SHA256SUMS.txt`, `release-manifest.json`).
- **Governance, Security Policy & Modularity:**
  - Added `LICENSE` (MIT), `SECURITY.md`, `CONTRIBUTING.md`, and `CODE_OF_CONDUCT.md`.
  - Split oversized modules in `crates/core/src/instagram/`, `crates/protube/src/lifecycle/`, and `ui/src/components/`.
  - Added automatic `website` build and unit test verification in CircleCI.

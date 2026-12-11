# ProTube v0.1.5 — Native Cross-Platform Installation & Dependency Assistant

ProTube `v0.1.5` integrates OS, distribution, package-manager, and runtime dependency management directly into the ProTube binary, CLI, updater, and Browser Settings UI.

## Key Improvements

- **Unified Cross-Platform Dependency Engine (`dependencies.rs`):**
  - Detects operating system, CPU architecture, Linux distribution (`/etc/os-release` `ID` / `ID_LIKE`), package manager (`WinGet`, `Pacman`, `DNF`, `APT`, `Zypper`, plus `Homebrew` source compatibility on macOS), and executable `PATH` validity.
  - Parallel 8-second bounded local probes distinguish `Installed`, `Missing`, `Incompatible`, `Inaccessible` (present without executable permissions or failing launch), and `Unverified` states across `yt-dlp` (`>= 2025.11.12`), `ffmpeg` (`>= 4.4`), `ffprobe` (`>= 4.4`), `deno` (`>= 2.3.0`), and local `yt-dlp-ejs` (`--no-remote-components`).
  - Fixes the `v0.1.4` `protube --doctor` bug where ready environments previously printed missing-dependency repair instructions.
- **Interactive Setup Assistant (`protube setup`, `--auto`, `--manual`, `setup.rs`):**
  - Preserves ProTube's RGB Fade banner with a multi-step animated status flow (`Detecting operating system`, `Detecting package manager`, `Checking installed dependencies`, `Checking compatible versions`, `Preparing installation`, `Verifying installation`) without fabricated percentages.
  - Offers five interactive actions: **[1] Auto Setup** (consent-gated structured subprocess execution of missing items only), **[2] Manual Setup** (copyable OS/distro/upstream commands + recheck), **[3] Recheck Dependencies** (including Windows Registry/WinGet session `PATH` refresh without restarting), **[4] Skip for Now** (persisted cleanly in SQLite), and **[5] Quit**.
  - Enforces an exclusive `setup.lock` so concurrent ProTube instances cannot collide on package-manager operations, handles non-interactive terminals safely without hanging, and never installs compilers (`Rust`, `Cargo`, `Node.js`, `CMake`) for binary users.
- **Lifecycle, Updater & Installer Integration (`cli.rs`, `updater.rs`, `install.sh`, `install.ps1`, `verify_artifacts.py`):**
  - Checks dependencies cleanly at startup, offers post-update dependency verification after `protube update` (resetting previous skip state across version upgrades so newly introduced requirements like Windows `deno` are surfaced before downloads), and records backward-compatible `dependencies` requirements in CI `release-manifest.json`.
  - Delegates `install.sh` / `install.ps1` setup directly to staged `protube setup` when supported while retaining `build.sh` / `build.ps1` for developer compilation and ProTube-only `uninstall.sh` / `uninstall.ps1`.
- **Browser Settings Dependency Manager (`web.rs`, `SettingsPanel.tsx`):**
  - Displays all 5 runtime dependencies, installed/minimum versions, resolved paths, and copyable manual setup instructions with `Recheck Dependencies` (`/api/dependencies/recheck`), while rejecting remote LAN setup requests (`/api/dependencies/setup` -> `403 Forbidden`).

## Limitations & Security Boundaries

- Distro repositories (e.g., Debian/Ubuntu `APT` or Fedora `DNF`) may lag behind `yt-dlp >= 2025.11.12`, `deno >= 2.3.0`, or omit `yt-dlp-ejs`; when post-install verification finds remaining gaps, ProTube reports them explicitly and surfaces official upstream instructions rather than claiming success.
- Precompiled binaries target Linux `x86_64` and Windows `x86_64`; macOS Homebrew integration supports source builds (`build.sh`), not published precompiled macOS binaries.
- Preserves existing Linux `StrictOs` vs. Windows `ProxyCompatibility`, soft storage quota, and external tool string-path boundaries.

# ProTube installation and removal

## Binary platforms

Published release packaging targets Linux x86_64 and Windows x86_64. Linux binaries need a compatible GNU/Linux runtime. Windows binaries target Windows 11 x64. Verify the release assets before installing. Precompiled macOS and ARM artifacts are unavailable.

macOS and other architectures require a source build with a compatible Rust toolchain and native build dependencies. Native macOS validation is pending.

## Install a published binary

The installation assistant downloads release metadata and a compatible executable into temporary staging. It checks SHA-256, manifest size, schema, version and commit identity, then runs the staged executable's build diagnostics. The working installation is replaced after requirement checks succeed.

Checksums and manifests come from the same GitHub release. They provide consistency and corruption checks. Independent publisher signatures are not supplied.

The v0.1.4 installer requires a v0.1.4-or-newer executable with dependency diagnostics. Use the existing v0.1.3 manual binary procedure until v0.1.4 is published.

### Linux x86_64

The installer needs Python 3 for HTTPS and JSON verification. Download the script, inspect it, then execute it as your normal user.

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/main/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.4
```

Use `bash install.sh --auto --version v0.1.4` to consent to automatic installation of missing requirements. Package installation may request sudo. Application installation uses `~/.local/bin/protube`. When that directory is absent from PATH, the assistant prints the directory to add to the user's shell configuration.

The assistant detects pacman, apt-get, dnf, zypper and apk. Package availability depends on the configured repositories. An older yt-dlp package or a repository without Deno/EJS will require Manual Setup with current official distributions. No success is reported until requirements pass.

### Windows x86_64

Run PowerShell as your normal user.

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/main/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.4
```

Use `-Auto` to consent to Auto Setup. WinGet packages are `yt-dlp.yt-dlp`, `Gyan.FFmpeg` and `DenoLand.Deno`. FFmpeg supplies FFprobe, so the package is requested once. The script refreshes the current process PATH from persistent user and machine PATH after installation. Missing requirements are rechecked.

The application installs into `%LOCALAPPDATA%\ProTube\bin`. That dedicated directory is added to user PATH once. A running executable can retain a previous `.old` backup until it exits. Close ProTube before upgrades or removal.

## Runtime requirements

| Requirement | Minimum checked | Use |
| --- | --- | --- |
| yt-dlp | 2025.11.12 | Extraction and downloads |
| FFmpeg | 4.4 | Conversion, merging and tagging |
| FFprobe | 4.4 | Media verification |
| Deno | 2.3.0 | YouTube JavaScript challenges |
| Local yt-dlp-ejs | Detected in yt-dlp's local inventory | YouTube JavaScript challenges |

The application currently selects Deno for supported YouTube setup. Installing Node alone does not satisfy this configuration. Other yt-dlp runtimes require explicit application integration.

Official bundled yt-dlp distributions include EJS. Third-party packages may require matching EJS components. No unrestricted remote component downloads are enabled. Consult the [official dependency documentation](https://github.com/yt-dlp/yt-dlp#dependencies) and [EJS setup guide](https://github.com/yt-dlp/yt-dlp/wiki/EJS).

Rust, Cargo, Node, npm, CMake and C++ build tools are developer build requirements. Binary users need no compiler toolchain.

## Auto Setup and Manual Setup

Compatible installed requirements are reused. If requirements are missing, choose Auto Setup to run the displayed package-manager plan, Manual Setup to install the displayed requirements yourself and recheck, or Cancel. Declined elevation, unavailable package managers, network failures and incompatible repository packages stop setup safely.

Dependency repair may install shared system packages. Uninstalling ProTube always preserves those packages.

## Diagnostics and startup

```bash
protube --doctor
protube --doctor --json
protube
protube --port 5050
protube --port 5050 --lan
```

Diagnostics use local executable probes with bounded timeouts. Download execution checks its required dependencies before starting the downloader. Settings and help remain usable independently. LAN mode requires pairing and uses HTTPS by default. Existing Linux strict isolation and Windows ProxyCompatibility behavior remain applicable.

## Developer source builds

From a source checkout, use the explicit developer builder.

```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
bash build.sh
```

On Windows, use `git clone`, enter the checkout and run `.\build.ps1`. The Windows source builder requires the MSVC C++ toolchain, CMake, Rust and Node/npm, in addition to runtime requirements. Source builders retain the previous source-compilation workflow.

## Update

```bash
protube --build-info
protube --check-update
protube update
```

The updater verifies published assets before replacement. For an explicit managed source rebuild, use `protube update --manual`. An existing checkout can be updated using `git pull --ff-only` followed by `build.sh` or `build.ps1`.

## Uninstall

Download and inspect the matching uninstaller as with installation, then run:

```bash
bash uninstall.sh
```

On Windows run `.\uninstall.ps1`. Repeat removal is safe. The scripts remove the ProTube executable only. The Windows script removes its dedicated PATH entry when the dedicated bin directory has become empty. The shared Linux `~/.local/bin` directory is retained.

Downloaded media, configuration, history and cookies are preserved. FFmpeg, FFprobe, yt-dlp, Deno, Python, Rust, Cargo, Node, npm, Git, CMake and Visual Studio Build Tools are preserved, including packages originally installed by Auto Setup.

## Staging and storage

Private per-job staging lives on the destination filesystem for atomic publication. Windows staging directories receive the Hidden attribute while preserving other attributes. Unix staging remains dot-prefixed with private permissions. An empty shared staging root and required ownership or locking files may persist.

Media-size estimates and peak processing reservations serve different purposes. Metadata can estimate the final file imperfectly. Peak storage includes intermediate streams, conversion and safety overhead. Available storage excludes the host reserve and active reservations. Completion reports actual final file sizes.

## Release-candidate validation

Native Windows PowerShell and runtime validation must pass before production release. The Linux host's current VMware inventory contains no running guest. Linux mocks establish script logic only. They do not establish native Windows compatibility.

Run the exact candidate binary's `--build-info` and `--doctor --json` in Windows, then exercise MP3, M4A, WAV and MP4 downloads, staging cleanup/Hidden attributes, repeated installation and uninstall with shared-dependency checks. Record the candidate commit and test output before authorizing promotion.

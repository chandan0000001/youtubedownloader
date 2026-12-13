# ProTube installation, application lifecycle and removal

The published stable release remains [v0.1.6](https://github.com/chandan0000001/youtubedownloader/releases/tag/v0.1.6). This branch implements **v0.1.7, a release candidate**. New lifecycle flags require a v0.1.7 executable; they cannot be added to an old executable by downloading a newer script. No v0.1.7 release is published until final validation and owner approval.

## Supported platforms

| Platform | Official asset | Installation | Validation boundary |
| --- | --- | --- | --- |
| Linux x86_64 | `protube-linux-x86_64` | Per-user binary or shell installer | Linux runtime and release CI |
| Windows x86_64 | `protube-windows-x86_64.exe` | Per-user binary or PowerShell installer | Native Windows CircleCI; interactive Windows 11 desktop QA is separate |
| macOS Intel / Apple Silicon | None | Source compilation where compatible | Native runtime unverified without a macOS host |
| ARM Linux / other CPUs | None | Source compilation where compatible | No published ARM binary or universal compatibility claim |

Never rename an incompatible executable to make it appear compatible. GitHub's automatic **Source code ZIP** and **tar.gz** links contain source snapshots, not a precompiled portable installer. ProTube does not currently publish portable ZIP packages, MSI or MSIX installers.

## Recommended installation for normal users

Binary users need no Rust, Cargo, Node.js, npm, CMake or compiler toolchain. The Linux bootstrap script uses Python 3 for HTTPS, JSON and checksum handling; Python is not a dependency of the Rust executable itself.

### Current published stable scripts

Linux x86_64, as your normal user:

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.6/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.6
```

Windows x86_64, in Windows Terminal or PowerShell as your normal user:

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.6/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.6
```

Respect your organization's script policy. Do not disable system-wide execution policies, Defender, SmartScreen or Mark of the Web. The installer refreshes session PATH after WinGet updates persistent user/machine PATH. A new terminal may still be needed after application installation.

### v0.1.7 script workflow after publication

The following version-pinned URLs become usable **after the approved v0.1.7 tag exists**. Until then use a validated candidate artifact or the published stable instructions above.

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.7/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.7
```

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.7/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.7
```

Both scripts select the correct published platform asset, verify SHA-256/checksum/manifest/build identity, then delegate installation to the staged executable's native lifecycle manager. Legacy script logic is retained only for releases without lifecycle flags. Missing-only automatic dependency setup is selected with `bash install.sh --auto` or `.\install.ps1 -Auto`.

## Direct executable installation (v0.1.7+)

Download the matching executable, `SHA256SUMS.txt` and `release-manifest.json` from the **same approved release or validated candidate artifact set**. Check integrity before executing. Keep the metadata beside the downloaded Windows executable. The lifecycle manager checks published release integrity when it recognizes an official release filename; renamed/custom/source executables have local build-identity checks rather than an independent publisher signature.

Linux:

```bash
chmod +x protube-linux-x86_64
./protube-linux-x86_64 --install
protube --install-info
protube --doctor
protube
```

Windows:

```powershell
.\protube-windows-x86_64.exe --install
protube --install-info
protube --doctor
protube
```

The destination is `~/.local/bin/protube` on Unix and `%LOCALAPPDATA%\ProTube\bin\protube.exe` on Windows. Installation stages on the destination filesystem, locks competing lifecycle operations, verifies identity, refuses unrelated executables/newer versions, and rolls back failed replacements. No whole-system search is performed.

On Unix, a lifecycle-owned PATH activation line is added once to `.profile` and existing `.bashrc`/`.zshrc` files. A fixed activation file lives under the lifecycle metadata directory. Existing shell content is preserved. Start a new terminal, or source the displayed activation file. Uninstall removes only its exact activation line; shared `~/.local/bin` remains.

On Windows the native manager maintains the dedicated user PATH entry and one HKCU Installed Apps entry. Windows Settings → Apps → Installed apps → **ProTube** → Uninstall invokes the same native `--uninstall` command. Application icons/version metadata do not confer Authenticode signatures or SmartScreen reputation. An optional Start Menu shortcut is created with `--install --start-menu` (or PowerShell installer `-StartMenu`).

Existing unregistered v0.1.6 executables at the managed location are inspected and migrated in place. History/settings/media are not reset. External package-managed locations are not modified by the native remover; use their owning package manager. `--install-info` reports managed, legacy, portable, direct, custom, source or package-location detection. Detection is conservative, not a claim to recognize every third-party package manager.

## Portable and custom execution

An executable can be used without installation:

```powershell
.\protube-windows-x86_64.exe --version
.\protube-windows-x86_64.exe --port auto
```

```bash
chmod +x protube-linux-x86_64
./protube-linux-x86_64 --port auto
```

Portable use does not register Windows Installed Apps. Close the program and delete **only its executable** when finished. `--uninstall` prints precise manual-removal guidance for portable/custom/source locations. Never recursively delete an extraction directory or Git checkout because it happens to contain ProTube. Source repositories and Cargo build directories remain user-owned.

## Runtime dependencies and setup

| Tool | Minimum | Purpose |
| --- | --- | --- |
| yt-dlp | 2025.11.12 | Supported extraction/download paths |
| FFmpeg / FFprobe | 4.4 | Conversion, merge and stream verification |
| Deno | 2.3.0 | Full YouTube JavaScript solving |
| Local yt-dlp-ejs | Matching yt-dlp distribution | Local challenge scripts; Deno alone is insufficient |
| gallery-dl | 1.32.20 | Instagram fallback; absence does not block YouTube/X |

```bash
protube --doctor
protube --doctor --json
protube setup
protube setup --auto
protube setup --manual
```

The assistant checks actual executable launch/version compatibility, offers **Auto Setup**, **Manual Setup**, **Recheck Dependencies**, **Skip for Now**, and **Quit**. Auto Setup displays its missing-only plan and asks consent before package changes/elevation. Manual Setup prints commands; it does not run package managers. Skipping allows application installation but does not claim runtime readiness. Lifecycle information and removal work without media tools. Local EJS and Deno stay compatible with the existing sandbox; unrestricted remote components remain disabled.

### Distribution-specific packages

Review the generated `protube setup --manual` plan on your actual host. Repository versions and enabled repositories differ.

```bash
# Arch and supported derivatives
sudo pacman -S --needed -- yt-dlp yt-dlp-ejs ffmpeg deno gallery-dl

# Fedora: verify compatible Deno and local EJS separately if repositories omit them
sudo dnf install -y -- yt-dlp ffmpeg gallery-dl

# Ubuntu / Debian: official repositories can contain older versions
sudo apt-get update
sudo apt-get install -y -- yt-dlp ffmpeg pipx
pipx install gallery-dl

# openSUSE, where the packages/repositories are available
sudo zypper install -y -- yt-dlp ffmpeg deno gallery-dl
```

Windows Auto Setup uses WinGet IDs `yt-dlp.yt-dlp`, `Gyan.FFmpeg` (also FFprobe), `DenoLand.Deno`, and `mikf.gallery-dl`. macOS source environments use the existing Homebrew adapter. Do not reinstall compatible dependencies or use `pip --break-system-packages`.

Official requirements: [yt-dlp dependencies](https://github.com/yt-dlp/yt-dlp#dependencies), [local EJS guide](https://github.com/yt-dlp/yt-dlp/wiki/EJS). Distro packages need their own compatibility checks.

## Developer source builds

Build dependencies are Git, Rust/Cargo, Node.js/npm, CMake, and a native C/C++ toolchain. Windows uses MSVC/Visual Studio C++ Build Tools; Unix uses the host compiler. These are separate from runtime dependencies. Install source toolchains deliberately; normal binary users do not need them.

From this candidate checkout:

```bash
git switch feature/unified-application-lifecycle
bash build.sh
```

```powershell
git switch feature/unified-application-lifecycle
.\build.ps1
```

After publication, a version-pinned clone is:

```bash
git clone --branch v0.1.7 --depth 1 https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
bash build.sh
```

Windows uses `.\build.ps1` instead. macOS source compilation uses `bash build.sh` after manually installing the required compatible toolchain; native macOS behavior remains unverified. Source scripts delegate final installation to the same native manager.

For GitHub Source code ZIP/tar.gz, extract the source snapshot into a directory you own, inspect it, install build prerequisites, then run `bash build.sh` or `.\build.ps1`. Source archives may lack embedded Git commit identity; this does not make them verified release binaries. Retain the checkout/archive extraction directory after uninstalling.

Manual compilation without installation:

```bash
npm --prefix ui ci
npm --prefix ui run build
cargo build --release --locked
./target/release/protube --build-info
```

On Windows the last command is `.\target\release\protube.exe --build-info`. The standalone `website/` is never needed to build ProTube.

## Updates and restart

```bash
protube --check-update
protube update
protube update --manual
```

A verified binary replacement does not change the running process. The terminal explicitly distinguishes previous, installed and running versions, then offers **Restart ProTube now** or **Exit and restart manually**. The old input loop exits after a successful update. Choosing restart launches the verified new executable after owned resources are released. Launch failure leaves the installed update available for manual launch; no repeated restart loop is created.

Browser updates leave a persistent restart-required notice. Only local loopback users can request restart, and active/queued downloads block it. The browser reconnects on the same concrete port. Remote LAN users cannot install, uninstall, run privileged setup or restart the host. Restart creates new live browser sessions; pair again where required. No active download is automatically terminated for a restart.

`protube update --manual` protects user Git checkouts and reports a skipped outcome when it only prints instructions or the user cancels. It must not report a successful update in those cases.

## Safe removal (v0.1.7+)

```bash
protube --uninstall --dry-run
protube --uninstall
protube --uninstall --purge
```

Normal uninstall shows its method, paths and preservation policy, requires terminal confirmation, refuses active instances, and removes only verified owned application/integration files. Windows Settings uses the same command. Windows self-removal uses a copied native helper with a token-bound plan, a bounded parent-exit wait and a fixed deletion scope; no temporary shell script or arbitrary shell command is used. Unsupported/locked helper cleanup is reported as deferred rather than claiming total removal.

By default preserve **all downloaded media, settings/history, managed and user-supplied cookies, repositories, user content and every shared dependency**: yt-dlp, FFmpeg, FFprobe, Deno, gallery-dl, Python/pipx, Rust/Cargo, Node.js/npm, Git, CMake, VS Build Tools and unrelated packages.

Purge requires separate explicit confirmation after the exact scope is shown. It deletes only the default ProTube `db.sqlite`/WAL/SHM and managed `instagram_cookies.txt` files. It does not recursively erase data/cache directories, active instance staging, reservations, custom cookie files or media. Coordination lock files and empty metadata directories may remain. Unsafe overrides (`PROTUBE_DATA_DIR`, `PROTUBE_CONFIG_DIR`, `PROTUBE_CACHE_DIR`), symlinks/reparse points and filesystem-root layouts are rejected; inspect custom locations manually.

Legacy releases use the inspected `bash uninstall.sh` / `.\uninstall.ps1` scripts from their source/tag. The new scripts delegate when lifecycle flags exist and otherwise use a verified, confirmed, application-only fallback. Old binaries cannot execute `--uninstall` until upgraded. For developer builds installed into the managed location, native uninstall removes the installed copy while retaining the source and `target/` directory.

After removal open a new terminal and check command resolution:

```bash
command -v protube
command -v ffmpeg
command -v yt-dlp
```

```powershell
Get-Command protube -ErrorAction SilentlyContinue
Get-Command ffmpeg, yt-dlp
Test-Path "$env:LOCALAPPDATA\ProTube\bin\protube.exe"
```

Another portable/package-managed ProTube on PATH can still resolve. Do not delete it automatically.

## Storage, authentication and security boundaries

The download engine is unchanged. `.protube_tmp` is private per-job staging on the appropriate filesystem; Windows adds Hidden without clearing attributes. Successfully completed/cancelled/failed job artifacts follow existing guarded cleanup; active siblings and reservations remain protected. An empty staging root is not a leak.

Est. media, reserved processing peak, actual downloaded bytes, final output size and usable free space are separate values. Storage quotas are soft monitoring/reservations rather than kernel-enforced quotas. Linux strict namespace/Landlock support and Windows ProxyCompatibility have different isolation guarantees. Checksums from a release do not provide independent publisher authentication.

See [architecture and limitations](ARCHITECTURE_AND_USAGE.md), [Instagram authentication](INSTAGRAM_AUTHENTICATION.md), and [v0.1.7 release notes](RELEASE_NOTES_v0.1.7.md).

Lifecycle ownership/coordination live in `~/.protube/lifecycle` (Windows: `%USERPROFILE%\.protube\lifecycle`), independently of application data overrides. After upgrading an unregistered v0.1.6 copy, run `protube --install` once to explicitly opt into native registration. Portable copies are never automatically registered. Manual source updates retain previous source caches for inspection instead of deleting ignored user files.

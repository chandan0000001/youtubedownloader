#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "--from-source" ]]; then
    shift
    exec bash "$(dirname "${BASH_SOURCE[0]}")/build.sh" "$@"
fi
# Python is used only by this installer for HTTPS, JSON and integrity verification.
command -v python3 >/dev/null || { echo "Install Python 3 using your package manager, then rerun this installer."; exit 1; }
installer_script="$(mktemp)"
trap 'rm -f "$installer_script"' EXIT
cat > "$installer_script" <<'PY'
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request

REPO = "chandan0000001/youtubedownloader"

def run(args, **kwargs):
    return subprocess.run(args, check=True, timeout=kwargs.pop("timeout", 60), **kwargs)

def fetch(url):
    if not url.startswith("https://"):
        raise ValueError("Only HTTPS release URLs are accepted")
    request = urllib.request.Request(url, headers={"User-Agent": "ProTube-installer"})
    with urllib.request.urlopen(request, timeout=60) as response:
        if not response.url.startswith("https://"):
            raise ValueError("Refusing an insecure redirect")
        data = response.read(150 * 1024 * 1024 + 1)
        if len(data) > 150 * 1024 * 1024:
            raise ValueError("Release asset exceeds installer size limit")
        return data

def verify(payload, manifest, sums, asset, expected_version):
    if manifest.get("schema_version") != 1 or manifest.get("version") != expected_version:
        raise ValueError("Release manifest version mismatch")
    commit = manifest.get("commit_sha", "")
    if not re.fullmatch(r"(?:[a-fA-F0-9]{40}|[a-fA-F0-9]{64})", commit):
        raise ValueError("Invalid manifest commit identity")
    info = manifest["assets"][asset]
    entries = [line.split() for line in sums.splitlines()]
    hashes = [parts[0].lower() for parts in entries if len(parts) == 2 and parts[1].lstrip("*") == asset]
    digest = hashlib.sha256(payload).hexdigest()
    if hashes != [digest] or info["sha256"].lower() != digest or info["size_bytes"] != len(payload):
        raise ValueError("Release checksum, manifest hash or size mismatch")
    return commit

def packages(missing):
    groups = {"yt-dlp": "yt-dlp", "yt-dlp-ejs": "yt-dlp-ejs", "ffmpeg": "ffmpeg", "ffprobe": "ffmpeg", "deno": "deno", "gallery-dl": "gallery-dl"}
    wanted = sorted({groups[name] for name in missing})
    for manager, prefix in [("pacman", ["-S", "--needed"]), ("apt-get", ["install"]), ("dnf", ["install"]), ("zypper", ["install"]), ("apk", ["add"])]:
        if shutil.which(manager):
            return manager, prefix, wanted
    raise RuntimeError("No supported package manager. Use Manual Setup.")

def requirements(binary):
    result = subprocess.run([str(binary), "--doctor", "--json"], capture_output=True, text=True, timeout=45)
    if result.returncode not in (0, 1):
        raise RuntimeError("The release cannot run dependency diagnostics")
    status = json.loads(result.stdout)
    for entry in status:
        print("[{}] {}  {}".format("OK" if entry["ready"] else "MISSING / INCOMPATIBLE", entry["name"], entry["detail"]))
    return [entry["name"] for entry in status if not entry["ready"]]

def setup(binary, mode):
    missing = requirements(binary)
    if not missing:
        return
    binary_path = Path(binary)
    if binary_path.is_file():
        try:
            help_out = subprocess.run([str(binary_path), "--help"], capture_output=True, text=True, timeout=15)
            if "--setup" in (help_out.stdout + help_out.stderr):
                cmd = [str(binary_path), "setup"]
                if mode == "auto":
                    cmd.append("--auto")
                res = subprocess.run(cmd, timeout=1800)
                if res.returncode != 0:
                    raise RuntimeError("Dependency setup did not complete or requirements remain missing.")
                return
        except OSError:
            pass
    while True:
        if not missing:
            return
        manager = None
        try:
            manager, prefix, wanted = packages(missing)
            print("Suggested command:", " ".join(["sudo", manager, *prefix, *wanted]))
        except RuntimeError as error:
            print(error)
        print("Local EJS is required. If your package manager omits it, use an official bundled yt-dlp distribution.")
        print("Official guidance: https://github.com/yt-dlp/yt-dlp/wiki/EJS")
        choice = "1" if mode == "auto" else input("[1] Auto Setup  [2] Manual Setup / recheck  [q] Cancel: ").strip()
        if choice == "q":
            raise RuntimeError("Installation cancelled")
        if choice == "1":
            if manager is None:
                raise RuntimeError("Automatic setup is unavailable")
            print("Packages to install or repair:", ", ".join(wanted))
            command = [manager, *prefix, *wanted]
            if os.geteuid() != 0:
                command.insert(0, "sudo")
            run(command, timeout=1800)
            # Package installation can leave incompatible repositories or absent EJS.
            if mode == "auto" and requirements(binary):
                raise RuntimeError("Requirements remain unavailable. Use Manual Setup with current packages.")
            missing = requirements(binary)
        elif choice == "2":
            input("Install requirements in another terminal, then press Enter to recheck.")
            missing = requirements(binary)
        else:
            raise RuntimeError("Invalid setup choice")

def main():
    parser = argparse.ArgumentParser(description="ProTube binary Installation Assistant")
    parser.add_argument("--version", default="latest", help="Published tag, for example v0.1.6")
    parser.add_argument("--auto", action="store_true", help="Consent to install missing requirements using the package manager")
    args = parser.parse_args()
    if platform.system() != "Linux" or platform.machine().lower() not in ("x86_64", "amd64"):
        raise RuntimeError("No published compatible binary. Use build.sh from a source checkout where supported.")
    print("PROTUBE — Installation Assistant")
    print("Operating system:", platform.platform())
    print("Architecture:", platform.machine())
    print("Existing installation:", shutil.which("protube") or "none on PATH")
    release_path = "latest" if args.version == "latest" else "tags/" + args.version
    release = json.loads(fetch("https://api.github.com/repos/" + REPO + "/releases/" + release_path))
    if release.get("draft") or release.get("prerelease"):
        raise ValueError("Refusing a draft or prerelease")
    tag = release["tag_name"]
    assets = {a["name"]: a["browser_download_url"] for a in release["assets"]}
    asset = "protube-linux-x86_64"
    with tempfile.TemporaryDirectory(prefix="protube-install-") as scratch:
        stage = Path(scratch)
        payload = fetch(assets[asset])
        manifest = json.loads(fetch(assets["release-manifest.json"]))
        version = manifest["version"]
        if tag != "latest" and tag != "v" + version:
            raise ValueError("Release tag and manifest version disagree")
        if args.version != "latest" and args.version != tag:
            raise ValueError("Requested release tag mismatch")
        commit = verify(payload, manifest, fetch(assets["SHA256SUMS.txt"]).decode(), asset, version)
        binary = stage / "protube"
        binary.write_bytes(payload)
        binary.chmod(0o700)
        info = subprocess.check_output([str(binary), "--build-info"], text=True, timeout=15)
        if ("v" + version) not in info or commit[:12] not in info:
            raise ValueError("Executable version or embedded commit identity mismatch")
        # v0.1.7+ owns installation, registration and rollback in one native module.
        try:
            help_text = subprocess.check_output([str(binary), "--help"], text=True, timeout=15)
        except (OSError, subprocess.SubprocessError):
            help_text = ""
        if "--install-info" in help_text:
            command = [str(binary), "--install", "--install-method", "shell_script"]
            if args.auto:
                command.append("--auto")
            run(command, timeout=1800)
            return
        setup(binary, "auto" if args.auto else "interactive")
        bindir = Path.home() / ".local/bin"
        bindir.mkdir(parents=True, exist_ok=True)
        destination = bindir / "protube"
        # Same-filesystem atomic replacement keeps the old executable until all checks pass.
        fd, name = tempfile.mkstemp(prefix=".protube-install-", dir=bindir)
        try:
            with os.fdopen(fd, "wb") as output:
                output.write(payload)
                output.flush()
                os.fsync(output.fileno())
            os.chmod(name, 0o755)
            os.replace(name, destination)
        finally:
            if os.path.exists(name):
                os.unlink(name)
        print("Installed", version, "at", destination)
        if str(bindir) not in os.environ.get("PATH", "").split(os.pathsep):
            print('Add this directory to your shell PATH: ' + str(bindir))
        print("Run protube or protube --port 5050")

if __name__ == "__main__":
    try:
        main()
    except (Exception, KeyboardInterrupt) as error:
        print("Installation stopped:", error, file=sys.stderr)
        sys.exit(1)
PY
python3 "$installer_script" "$@"

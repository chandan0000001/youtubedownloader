#!/usr/bin/env python3
"""Cross-verify staged Linux and Windows binaries, embedded commit SHAs, and emit release-manifest.json & BUILD_METADATA.txt."""

import datetime
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path


def read_workspace_version() -> str:
    cargo_toml = Path("Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo_toml)
    if not m:
        raise RuntimeError("Could not determine workspace version from Cargo.toml")
    return m.group(1).strip()


def extract_release_notes(
    version: str,
    tag: str,
    changelog_path: Path = Path("CHANGELOG.md"),
) -> list[str]:
    if not changelog_path.is_file():
        raise RuntimeError(f"Missing required changelog file: {changelog_path}")

    content = changelog_path.read_text(encoding="utf-8")
    target = version.strip().lstrip("vV")
    heading_re = re.compile(r"^##\s+\[?v?([0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?)\]?(?:\s|$)")

    in_target_section = False
    notes: list[str] = []
    for raw_line in content.splitlines():
        line = raw_line.strip()
        m = heading_re.match(line)
        if m:
            sec_ver = m.group(1)
            if in_target_section:
                break
            if sec_ver == target:
                in_target_section = True
            continue
        if in_target_section and (line.startswith("- ") or line.startswith("* ")):
            item = line[2:].strip()
            if item:
                notes.append(item)

    if not in_target_section:
        raise RuntimeError(f"CHANGELOG.md has no section for version '{target}'")
    if not notes:
        raise RuntimeError(f"CHANGELOG.md section for version '{target}' contains no release bullet items")
    if tag:
        notes.append(f"Versioned release {tag}")
    return notes


def main() -> int:
    expected_sha = os.environ["CIRCLE_SHA1"].strip()
    short_sha = expected_sha[:12]
    branch = os.environ.get("CIRCLE_BRANCH", "").strip()
    tag = os.environ.get("CIRCLE_TAG", "").strip()

    version = read_workspace_version()
    if tag and tag.lstrip("vV") != version:
        print(
            f"ERROR: Version tag '{tag}' does not match Cargo.toml workspace version '{version}'.",
            file=sys.stderr,
        )
        return 1

    linux_bin = Path("verified/release-assets/protube-linux-x86_64")
    ver_out = subprocess.check_output([str(linux_bin), "--version"], text=True).strip()
    if ver_out != f"protube {version}":
        print(
            f"ERROR: Unexpected `--version` output '{ver_out}', expected 'protube {version}'.",
            file=sys.stderr,
        )
        return 1

    linux_meta = json.loads(Path("staged/meta-linux.json").read_text(encoding="utf-8"))
    win_meta = json.loads(Path("staged/meta-windows.json").read_text(encoding="utf-8"))

    checks = (
        ("linux", linux_meta, linux_bin),
        ("windows", win_meta, Path("verified/release-assets/protube-windows-x86_64.exe")),
    )

    assets_manifest: dict[str, dict[str, object]] = {}
    for label, meta, rel_path in checks:
        if meta["commit_sha"] != expected_sha:
            print(f"ERROR: {label} commit_sha mismatch: {meta['commit_sha']} != {expected_sha}", file=sys.stderr)
            return 1
        if meta["short_sha"] != short_sha:
            print(f"ERROR: {label} short_sha mismatch: {meta['short_sha']} != {short_sha}", file=sys.stderr)
            return 1
        raw = rel_path.read_bytes()
        if short_sha.encode("utf-8") not in raw:
            print(f"ERROR: {rel_path} missing embedded commit SHA {short_sha}", file=sys.stderr)
            return 1
        actual_hash = hashlib.sha256(raw).hexdigest()
        if actual_hash != meta["sha256"]:
            print(f"ERROR: {label} sha256 drift between build and verify jobs", file=sys.stderr)
            return 1
        if len(raw) != meta["size_bytes"]:
            print(f"ERROR: {label} size drift between build and verify jobs", file=sys.stderr)
            return 1
        assets_manifest[rel_path.name] = {
            "sha256": actual_hash,
            "size_bytes": len(raw),
        }

    sums_path = Path("verified/release-assets/SHA256SUMS.txt")
    sums_bytes = sums_path.read_bytes()
    assets_manifest["SHA256SUMS.txt"] = {
        "sha256": hashlib.sha256(sums_bytes).hexdigest(),
        "size_bytes": len(sums_bytes),
    }

    release_assets_dir = Path("verified/release-assets")
    linux_arm64 = release_assets_dir / "protube-linux-aarch64"
    if linux_arm64.is_file():
        arm_raw = linux_arm64.read_bytes()
        if short_sha.encode("utf-8") not in arm_raw:
            print(f"ERROR: {linux_arm64} missing embedded commit SHA {short_sha}", file=sys.stderr)
            return 1

    for extra_path in sorted(release_assets_dir.iterdir()):
        if not extra_path.is_file() or extra_path.name == "release-manifest.json":
            continue
        if extra_path.name not in assets_manifest:
            extra_bytes = extra_path.read_bytes()
            assets_manifest[extra_path.name] = {
                "sha256": hashlib.sha256(extra_bytes).hexdigest(),
                "size_bytes": len(extra_bytes),
            }

    from verify_windows_resources import inspect_resources
    if tuple(map(int,version.split("."))) >= (0,1,7):
        inspect_resources(Path("verified/release-assets/protube-windows-x86_64.exe"), version)

    manifest = {
        "schema_version": 1,
        "version": version,
        "tag": tag or f"v{version}",
        "channel": "tag" if tag else "latest",
        "commit_sha": expected_sha,
        "short_sha": short_sha,
        "published_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "release_notes": extract_release_notes(version, tag),
        "dependencies": {
            "yt_dlp": "2025.11.12",
            "ffmpeg": "4.4",
            "ffprobe": "4.4",
            "deno": "2.3.0",
            "local_yt_dlp_ejs": True,
            "gallery_dl": "1.32.20",
        },
        "assets": assets_manifest,
    }
    manifest_path = Path("verified/release-assets/release-manifest.json")
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    lines = [
        f"version={version}",
        f"commit_sha={expected_sha}",
        f"short_sha={short_sha}",
        f"branch={branch}",
        f"tag={tag}",
        f"linux_sha256={linux_meta['sha256']}",
        f"linux_size={linux_meta['size_bytes']}",
        f"windows_sha256={win_meta['sha256']}",
        f"windows_size={win_meta['size_bytes']}",
    ]
    out_path = Path("verified/meta/BUILD_METADATA.txt")
    out_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

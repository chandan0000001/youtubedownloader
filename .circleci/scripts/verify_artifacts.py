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


def extract_release_notes(tag: str) -> list[str]:
    notes = [
        "Hardened filesystem containment and handle/reparse-point checks for playlist output paths",
        "Strict URL/source server-side derivation, bounded metadata reads, and redirect credential stripping",
        "SSRF-validating loopback proxy for yt-dlp plus hardened chunk Content-Range and ETag verification",
        "Transfer-aware temp storage reservations, free-disk reserve checks, and safe startup cleanup",
        "Web UI stale inspect request cancellation (AbortController) and Telegram Contact (@coder_chandan)",
    ]
    if tag:
        notes.append(f"Versioned security and reliability release {tag}")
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

    manifest = {
        "schema_version": 1,
        "version": version,
        "tag": tag or f"v{version}",
        "channel": "tag" if tag else "latest",
        "commit_sha": expected_sha,
        "short_sha": short_sha,
        "published_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "release_notes": extract_release_notes(tag),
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

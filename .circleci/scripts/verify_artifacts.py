#!/usr/bin/env python3
"""Cross-verify staged Linux and Windows binaries, embedded commit SHAs, and emit BUILD_METADATA.txt."""

import hashlib
import json
import os
import sys
from pathlib import Path


def main() -> int:
    expected_sha = os.environ["CIRCLE_SHA1"].strip()
    short_sha = expected_sha[:12]

    linux_meta = json.loads(Path("staged/meta-linux.json").read_text(encoding="utf-8"))
    win_meta = json.loads(Path("staged/meta-windows.json").read_text(encoding="utf-8"))

    checks = (
        ("linux", linux_meta, Path("verified/release-assets/protube-linux-x86_64")),
        ("windows", win_meta, Path("verified/release-assets/protube-windows-x86_64.exe")),
    )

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

    lines = [
        f"commit_sha={expected_sha}",
        f"short_sha={short_sha}",
        f"branch={os.environ.get('CIRCLE_BRANCH', '')}",
        f"tag={os.environ.get('CIRCLE_TAG', '')}",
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

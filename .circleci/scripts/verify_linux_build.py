#!/usr/bin/env python3
"""Verify embedded commit SHA in the compiled Linux release binary and write build metadata."""

import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path


def main() -> int:
    circle_sha = os.environ["CIRCLE_SHA1"].strip()
    short_sha = subprocess.check_output(["git", "rev-parse", "--short=12", "HEAD"], text=True).strip()
    if not circle_sha.startswith(short_sha):
        print(f"ERROR: HEAD short SHA ({short_sha}) does not match CIRCLE_SHA1 ({circle_sha})", file=sys.stderr)
        return 1

    bin_path = Path("dist/protube-linux-x86_64")
    if not bin_path.is_file() or bin_path.stat().st_size == 0:
        print(f"ERROR: Missing or empty {bin_path}", file=sys.stderr)
        return 1

    data = bin_path.read_bytes()
    if short_sha.encode("utf-8") not in data:
        print(f"ERROR: Embedded commit SHA '{short_sha}' not found in {bin_path}", file=sys.stderr)
        return 1

    digest = hashlib.sha256(data).hexdigest()
    meta = {
        "platform": "linux-x86_64",
        "asset": "protube-linux-x86_64",
        "commit_sha": circle_sha,
        "short_sha": short_sha,
        "size_bytes": len(data),
        "sha256": digest,
    }
    Path("dist/meta-linux.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
    print(f"Verified embedded SHA {short_sha} in protube-linux-x86_64 ({len(data)} bytes, sha256={digest})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

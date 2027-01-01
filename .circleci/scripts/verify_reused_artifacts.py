#!/usr/bin/env python3
"""Download and cryptographically re-verify trusted `main` ci-and-release artifacts for tag promotion."""

import datetime
import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.request
from pathlib import Path


def fail(msg: str) -> None:
    print(f"ERROR: {msg}", file=sys.stderr)
    raise SystemExit(1)


def read_workspace_version() -> str:
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', Path("Cargo.toml").read_text(encoding="utf-8"))
    if not m:
        fail("Could not determine workspace version from Cargo.toml")
    return m.group(1).strip()


def api_get(path: str):
    url = path if path.startswith("https://") else f"https://circleci.com/api/v2{path}"
    req = urllib.request.Request(url, headers={"Accept": "application/json"})
    token = os.environ.get("CIRCLE_TOKEN", "").strip()
    if token:
        req.add_header("Circle-Token", token)
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def download_file(url: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    res = subprocess.run(
        ["curl", "-fsSL", "--retry", "3", "--retry-delay", "5", url, "-o", str(dest)],
        text=True,
        capture_output=True,
    )
    if res.returncode != 0:
        fail(f"Failed downloading artifact {dest.name}: {res.stderr}")


def main() -> int:
    circle_sha = os.environ["CIRCLE_SHA1"].strip()
    short_sha = circle_sha[:12]
    tag = os.environ.get("CIRCLE_TAG", "").strip()
    owner = os.environ["CIRCLE_PROJECT_USERNAME"].strip()
    repo_name = os.environ["CIRCLE_PROJECT_REPONAME"].strip()
    repo_slug = f"{owner}/{repo_name}"

    if not tag:
        fail("verify_reused_artifacts.py must only run for a version tag.")
    version = read_workspace_version()
    if tag.lstrip("vV") != version:
        fail(f"Version tag '{tag}' does not match Cargo.toml version '{version}'.")

    pipelines = api_get(f"/project/gh/{repo_slug}/pipeline?branch=main").get("items", [])
    matched_artifacts = None
    matched_desc = ""

    for p in pipelines:
        vcs = p.get("vcs", {})
        if vcs.get("branch") != "main" or vcs.get("revision") != circle_sha or p.get("state") != "created":
            continue
        wfs = api_get(f"/pipeline/{p['id']}/workflow").get("items", [])
        rel_wf = next((w for w in wfs if w.get("name") == "ci-and-release" and w.get("status") == "success"), None)
        if not rel_wf:
            continue
        jobs = api_get(f"/workflow/{rel_wf['id']}/job").get("items", [])
        by_name = {j.get("name"): j for j in jobs}
        required = ("ci-tests", "build-linux", "build-windows", "verify-artifacts", "publish-release")
        if not all(by_name.get(n, {}).get("status") == "success" for n in required):
            continue
        vnum = by_name["verify-artifacts"].get("job_number")
        arts = api_get(f"/project/gh/{repo_slug}/{vnum}/artifacts").get("items", [])
        by_path = {a.get("path"): a.get("url") for a in arts}
        needed = (
            "protube-build-metadata/BUILD_METADATA.txt",
            "protube-release-assets/release-manifest.json",
            "protube-release-assets/SHA256SUMS.txt",
            "protube-release-assets/protube-linux-x86_64",
            "protube-release-assets/protube-windows-x86_64.exe",
        )
        if all(by_path.get(k) for k in needed):
            matched_artifacts = by_path
            matched_desc = f"pipeline #{p.get('number')} verify-artifacts #{vnum}"
            break

    if not matched_artifacts:
        fail(f"Could not find verified main ci-and-release artifacts for {circle_sha}.")

    print(f"Promoting verified artifacts from {matched_desc} ({short_sha})...")
    assets_dir = Path("verified/release-assets")
    meta_dir = Path("verified/meta")
    assets_dir.mkdir(parents=True, exist_ok=True)
    meta_dir.mkdir(parents=True, exist_ok=True)

    download_file(matched_artifacts["protube-build-metadata/BUILD_METADATA.txt"], meta_dir / "BUILD_METADATA.txt")
    download_file(matched_artifacts["protube-release-assets/SHA256SUMS.txt"], assets_dir / "SHA256SUMS.txt")
    download_file(matched_artifacts["protube-release-assets/release-manifest.json"], assets_dir / "release-manifest.json")
    download_file(matched_artifacts["protube-release-assets/protube-linux-x86_64"], assets_dir / "protube-linux-x86_64")
    download_file(matched_artifacts["protube-release-assets/protube-windows-x86_64.exe"], assets_dir / "protube-windows-x86_64.exe")

    manifest_preview = json.loads((assets_dir / "release-manifest.json").read_text(encoding="utf-8"))
    for asset_name in manifest_preview.get("assets", {}):
        dest_path = assets_dir / asset_name
        if not dest_path.exists():
            art_key = f"protube-release-assets/{asset_name}"
            if art_key not in matched_artifacts:
                fail(f"Missing reused asset '{art_key}' referenced in release-manifest.json")
            download_file(matched_artifacts[art_key], dest_path)

    meta_kv = dict(line.split("=", 1) for line in (meta_dir / "BUILD_METADATA.txt").read_text().splitlines() if "=" in line)
    if meta_kv.get("commit_sha") != circle_sha or meta_kv.get("branch") != "main" or meta_kv.get("version") != version:
        fail("Provenance mismatch in downloaded BUILD_METADATA.txt")

    chk = subprocess.run(["sha256sum", "-c", "SHA256SUMS.txt"], cwd=assets_dir, text=True, capture_output=True)
    if chk.returncode != 0:
        fail(f"SHA256SUMS verification failed on downloaded artifacts:\n{chk.stdout}\n{chk.stderr}")

    linux_bin = assets_dir / "protube-linux-x86_64"
    win_bin = assets_dir / "protube-windows-x86_64.exe"
    linux_bin.chmod(0o755)

    for label, path, key in (("linux", linux_bin, "linux"), ("windows", win_bin, "windows")):
        data = path.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if digest != meta_kv.get(f"{key}_sha256") or len(data) != int(meta_kv.get(f"{key}_size", "-1")):
            fail(f"{label} artifact digest/size mismatch against BUILD_METADATA.txt")
        if short_sha.encode("utf-8") not in data:
            fail(f"{label} reused binary missing embedded SHA {short_sha}")

    ver_out = subprocess.check_output([str(linux_bin), "--version"], text=True).strip()
    if ver_out != f"protube {version}":
        fail(f"Reused Linux binary returned '{ver_out}', expected 'protube {version}'")
    subprocess.run([str(linux_bin), "--help"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)

    file_out_linux = subprocess.check_output(["file", str(linux_bin)], text=True).strip()
    file_out_win = subprocess.check_output(["file", str(win_bin)], text=True).strip()
    if "x86-64" not in file_out_linux or "ELF" not in file_out_linux:
        fail(f"Unexpected Linux binary architecture header: {file_out_linux}")
    if "x86-64" not in file_out_win or "PE32+" not in file_out_win:
        fail(f"Unexpected Windows binary architecture header: {file_out_win}")

    # Stamp manifest channel/tag cleanly while preserving verified binary hashes & sizes
    manifest = json.loads((assets_dir / "release-manifest.json").read_text(encoding="utf-8"))
    manifest["tag"] = tag
    manifest["channel"] = "tag"
    manifest["published_at"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    notes = manifest.get("release_notes", [])
    tag_note = f"Versioned release {tag}"
    if tag_note not in notes:
        notes.append(tag_note)
        manifest["release_notes"] = notes
    (assets_dir / "release-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    print(f"Cryptographically verified reused artifacts from {matched_desc} for tag {tag}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

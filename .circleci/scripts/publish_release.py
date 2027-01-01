#!/usr/bin/env python3
"""Serialized, recoverable GitHub Release publisher for ProTube.

Safety properties:
- Preserves existing last-known-good rolling `latest` release assets while new replacements upload and verify
  under temporary `__staging_<sha>_` names; rolls back staged assets on upload failure before touching live assets.
- Enforces stale-commit protection against origin/main (tolerating subsequent doc-only commits).
- Keeps versioned `v*` releases immutable (refuses to overwrite existing release or draft).
- Verifies release-manifest.json, SHA256SUMS.txt, and embedded commit SHAs before publishing.
"""

import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

CORE_REQUIRED_ASSETS = (
    "protube-linux-x86_64",
    "protube-windows-x86_64.exe",
    "SHA256SUMS.txt",
    "release-manifest.json",
)


def fail(msg: str, code: int = 1) -> None:
    print(f"ERROR: {msg}", file=sys.stderr)
    raise SystemExit(code)


def run(cmd: list[str], check: bool = True, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, text=True, capture_output=True, check=check, cwd=cwd)


def is_doc_only_path(path: str) -> bool:
    norm = path.strip().replace("\\", "/")
    if not norm:
        return False
    lower = norm.lower()
    name = lower.rsplit("/", 1)[-1]
    if lower.startswith("docs/") or lower.endswith(".md") or lower.endswith(".mdx"):
        return True
    return name in {"license", "license.txt", "copying", ".gitattributes"} or name.startswith("license-")


def is_non_release_path(path: str) -> bool:
    norm = path.strip().replace("\\", "/")
    if not norm:
        return False
    lower = norm.lower()
    return (
        is_doc_only_path(path)
        or lower.startswith("website/")
        or lower.startswith(".circleci/")
        or lower.startswith(".github/")
    )


def main() -> int:
    token = os.environ.get("GH_TOKEN", "").strip()
    if not token:
        fail("GH_TOKEN is required from context 'protube-release'.")

    if os.environ.get("CIRCLE_PULL_REQUEST") or os.environ.get("CIRCLE_PULL_REQUESTS"):
        fail("Pull requests are strictly forbidden from publishing production releases.")

    circle_sha = os.environ.get("CIRCLE_SHA1", "").strip()
    short_sha = circle_sha[:12]
    branch = os.environ.get("CIRCLE_BRANCH", "").strip()
    tag = os.environ.get("CIRCLE_TAG", "").strip()
    owner = os.environ["CIRCLE_PROJECT_USERNAME"]
    repo_name = os.environ["CIRCLE_PROJECT_REPONAME"]
    repo = f"{owner}/{repo_name}"

    if tag:
        if not re.fullmatch(r"v[0-9]+\.[0-9]+(\.[0-9]+)?([-.+][0-9A-Za-z.-]+)?", tag):
            fail(f"Refusing unexpected tag format '{tag}'. Expected semantic version tag like v0.1.1.")
        run(["git", "fetch", "--no-tags", "origin", "main"])
        anc = run(["git", "merge-base", "--is-ancestor", circle_sha, "origin/main"], check=False)
        if anc.returncode != 0:
            fail(f"Version tag '{tag}' ({short_sha}) is not an ancestor of origin/main; refusing release.")
        is_tag_release = True
    else:
        if branch != "main":
            fail(f"Non-main branch '{branch}' cannot publish production releases.")
        is_tag_release = False

    assets_dir = Path("bundle/release-assets")
    meta_file = Path("bundle/meta/BUILD_METADATA.txt")
    if not meta_file.is_file():
        fail("Missing bundle/meta/BUILD_METADATA.txt")
    meta_kv = dict(
        line.split("=", 1)
        for line in meta_file.read_text(encoding="utf-8").splitlines()
        if "=" in line
    )
    if meta_kv.get("commit_sha") != circle_sha:
        fail(f"BUILD_METADATA commit_sha mismatch: {meta_kv.get('commit_sha')} != {circle_sha}")
    app_version = meta_kv.get("version", "").strip()
    if not app_version:
        fail("Missing version in BUILD_METADATA.txt")

    chk = run(["sha256sum", "-c", "SHA256SUMS.txt"], check=False, cwd=assets_dir)
    if chk.returncode != 0:
        fail(f"Checksum verification failed before publish:\n{chk.stdout}\n{chk.stderr}")

    manifest_path = assets_dir / "release-manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("commit_sha") != circle_sha or manifest.get("short_sha") != short_sha:
        fail("release-manifest.json commit identity mismatch")
    if manifest.get("version") != app_version:
        fail(f"release-manifest.json version mismatch ({manifest.get('version')} != {app_version})")

    manifest_assets = sorted(manifest.get("assets", {}).keys())
    expected_assets = list(dict.fromkeys([*CORE_REQUIRED_ASSETS, *manifest_assets]))

    local_sizes: dict[str, int] = {}
    for name in expected_assets:
        p = assets_dir / name
        if not p.is_file() or p.stat().st_size == 0:
            fail(f"Missing or empty release asset: {p}")
        data = p.read_bytes()
        local_sizes[name] = len(data)
        if name in ("protube-linux-x86_64", "protube-linux-aarch64", "protube-windows-x86_64.exe"):
            if short_sha.encode("utf-8") not in data:
                fail(f"Asset {name} does not contain embedded commit SHA {short_sha}")
        if name != "release-manifest.json":
            m_entry = manifest.get("assets", {}).get(name)
            actual_sha = hashlib.sha256(data).hexdigest()
            if not m_entry or m_entry.get("sha256") != actual_sha or int(m_entry.get("size_bytes", -1)) != len(data):
                fail(f"release-manifest.json asset mismatch for {name}")

    def gh_api(method: str, path: str, body=None, allow_status=()):
        url = f"https://api.github.com{path}"
        data = None if body is None else json.dumps(body).encode("utf-8")
        req = urllib.request.Request(url, data=data, method=method)
        req.add_header("Authorization", f"Bearer {token}")
        req.add_header("Accept", "application/vnd.github+json")
        req.add_header("X-GitHub-Api-Version", "2022-11-28")
        req.add_header("User-Agent", "ProTube-CircleCI-Publisher")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                raw = resp.read().decode("utf-8")
                return resp.status, (json.loads(raw) if raw else {})
        except urllib.error.HTTPError as exc:
            raw = exc.read().decode("utf-8", errors="replace")
            if exc.code in allow_status:
                return exc.code, (json.loads(raw) if raw.strip().startswith("{") else {"raw": raw})
            fail(f"GitHub API {method} {path} returned HTTP {exc.code}: {raw}")
        return 500, {}

    def get_main_head() -> str:
        _, commit_obj = gh_api("GET", f"/repos/{repo}/commits/main")
        return commit_obj["sha"]

    def resolve_tag_sha(tag_name: str):
        encoded = urllib.parse.quote(tag_name, safe="")
        status, ref_obj = gh_api("GET", f"/repos/{repo}/git/ref/tags/{encoded}", allow_status=(404,))
        if status == 404:
            return None
        obj = ref_obj["object"]
        if obj["type"] == "tag":
            _, tag_obj = gh_api("GET", f"/repos/{repo}/git/tags/{obj['sha']}")
            return tag_obj["object"]["sha"]
        return obj["sha"]

    def ensure_latest_git_ref() -> None:
        qtag = urllib.parse.quote("latest", safe="")
        status, _ = gh_api("GET", f"/repos/{repo}/git/ref/tags/{qtag}", allow_status=(404,))
        if status == 404:
            gh_api("POST", f"/repos/{repo}/git/refs", {"ref": "refs/tags/latest", "sha": circle_sha})
        else:
            gh_api("PATCH", f"/repos/{repo}/git/refs/tags/{qtag}", {"sha": circle_sha, "force": True})

    def upload_asset(upload_url_tmpl: str, file_path: Path, remote_name: str) -> dict:
        base_url = upload_url_tmpl.split("{", 1)[0]
        target_url = f"{base_url}?name={urllib.parse.quote(remote_name)}"
        ctype = "application/json" if file_path.suffix == ".json" else (
            "text/plain" if file_path.suffix == ".txt" else "application/octet-stream"
        )
        res = subprocess.run(
            [
                "curl",
                "-fsS",
                "--retry",
                "3",
                "--retry-delay",
                "5",
                "-X",
                "POST",
                "-H",
                f"Authorization: Bearer {token}",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "X-GitHub-Api-Version: 2022-11-28",
                "-H",
                f"Content-Type: {ctype}",
                "--data-binary",
                f"@{file_path}",
                target_url,
            ],
            text=True,
            capture_output=True,
        )
        if res.returncode != 0:
            raise RuntimeError(f"Upload failed for {remote_name}: {res.stderr}")
        return json.loads(res.stdout) if res.stdout.strip() else {}

    def verify_named_assets(release_id: int, expected_map: dict[str, str]) -> dict[str, dict]:
        _, remote_assets = gh_api("GET", f"/repos/{repo}/releases/{release_id}/assets?per_page=100")
        by_name = {a["name"]: a for a in remote_assets}
        verified: dict[str, dict] = {}
        for remote_name, local_name in expected_map.items():
            a = by_name.get(remote_name)
            if not a:
                raise RuntimeError(f"Missing expected uploaded asset '{remote_name}' on release {release_id}")
            expected_sz = local_sizes[local_name]
            if a.get("state") != "uploaded" or int(a.get("size", -1)) != expected_sz:
                raise RuntimeError(
                    f"Asset verification failed for {remote_name}: state={a.get('state')} size={a.get('size')} expected={expected_sz}"
                )
            verified[remote_name] = a
        return verified

    def ensure_latest_main_not_superseded(target_sha: str, main_head_sha: str) -> bool:
        if main_head_sha == target_sha:
            return True
        run(["git", "fetch", "--no-tags", "origin", "main", main_head_sha], check=False)
        is_anc = run(["git", "merge-base", "--is-ancestor", target_sha, main_head_sha], check=False)
        if is_anc.returncode != 0:
            print(f"[STALE COMMIT GUARD] {target_sha[:12]} is not an ancestor of origin/main ({main_head_sha[:12]}). Skipping.")
            return False
        diff = run(["git", "diff", "--name-only", target_sha, main_head_sha], check=False)
        if diff.returncode != 0:
            print(f"[STALE COMMIT GUARD] origin/main advanced to {main_head_sha[:12]}. Skipping.")
            return False
        newer_files = [line for line in diff.stdout.splitlines() if line.strip()]
        non_docs = [p for p in newer_files if not is_non_release_path(p)]
        if non_docs:
            print(
                f"[STALE COMMIT GUARD] Newer application changes ({', '.join(non_docs[:5])}) "
                f"landed on main ({main_head_sha[:12]}). Skipping stale rolling release."
            )
            return False
        print(
            f"[STALE COMMIT GUARD] Commits between {target_sha[:12]} and main ({main_head_sha[:12]}) "
            "are documentation/CI-only; proceeding with current release commit."
        )
        return True

    def format_release_body(heading: str) -> str:
        bullet_lines = "\n".join(f"- {n}" for n in manifest.get("release_notes", []))
        return (
            f"{heading}\n\n"
            f"**Version:** `v{app_version}` (`{short_sha}`)\n\n"
            f"### What's New\n{bullet_lines}\n\n"
            "Update existing installations with `protube update` "
            "(or fallback to `git clone https://github.com/chandan0000001/youtubedownloader.git`)."
        )

    def publish_rolling_latest() -> None:
        main_head = get_main_head()
        if not ensure_latest_main_not_superseded(circle_sha, main_head):
            return

        _, releases = gh_api("GET", f"/repos/{repo}/releases?per_page=50")
        existing_latest = next((r for r in releases if r.get("tag_name") == "latest"), None)
        if existing_latest:
            existing_target = existing_latest.get("target_commitish", "")
            if existing_target == circle_sha and not existing_latest.get("draft", False):
                try:
                    verify_named_assets(existing_latest["id"], {n: n for n in expected_assets})
                    print(f"Rolling 'latest' is already published and verified for {short_sha}; skipping duplicate upload.")
                    return
                except Exception:
                    pass
            if re.fullmatch(r"[0-9a-fA-F]{40}", existing_target) and existing_target != circle_sha:
                run(["git", "fetch", "--no-tags", "origin", existing_target], check=False)
                anc = run(["git", "merge-base", "--is-ancestor", circle_sha, existing_target], check=False)
                if anc.returncode == 0:
                    print(f"[STALE COMMIT GUARD] Existing 'latest' ({existing_target[:12]}) is already newer than {short_sha}. Skipping.")
                    return

        title = f"ProTube v{app_version} Latest ({short_sha})"
        notes = format_release_body(f"Rolling `latest` build for commit `{circle_sha}`.")

        if not existing_latest:
            _, created = gh_api(
                "POST",
                f"/repos/{repo}/releases",
                {
                    "tag_name": "latest",
                    "target_commitish": circle_sha,
                    "name": title,
                    "body": notes,
                    "draft": True,
                },
            )
            rel_id = created["id"]
            upload_tmpl = created["upload_url"]
            try:
                for name in expected_assets:
                    upload_asset(upload_tmpl, assets_dir / name, name)
                verify_named_assets(rel_id, {n: n for n in expected_assets})
                ensure_latest_git_ref()
                gh_api("PATCH", f"/repos/{repo}/releases/{rel_id}", {"draft": False})
            except Exception as exc:
                print(f"Rollback: deleting incomplete new 'latest' draft {rel_id}: {exc}", file=sys.stderr)
                gh_api("DELETE", f"/repos/{repo}/releases/{rel_id}", allow_status=(204, 404))
                fail(str(exc))
            print(f"Created rolling 'latest' release v{app_version} ({short_sha}).")
            return

        # Existing `latest`: keep last known-good assets live while uploading & verifying `__staging_<sha>_*`.
        rel_id = existing_latest["id"]
        upload_tmpl = existing_latest["upload_url"]
        _, current_assets = gh_api("GET", f"/repos/{repo}/releases/{rel_id}/assets?per_page=100")

        # Clean up only stale staging remnants from any previously aborted run; keep live assets untouched.
        live_assets = []
        for asset in current_assets:
            if asset["name"].startswith("__staging_"):
                gh_api("DELETE", f"/repos/{repo}/releases/assets/{asset['id']}", allow_status=(204, 404))
            else:
                live_assets.append(asset)

        staged_map = {f"__staging_{short_sha}_{name}": name for name in expected_assets}
        uploaded_staged_ids: list[int] = []
        try:
            for remote_staged, local_name in staged_map.items():
                up = upload_asset(upload_tmpl, assets_dir / local_name, remote_staged)
                if "id" in up:
                    uploaded_staged_ids.append(int(up["id"]))
            verified_staged = verify_named_assets(rel_id, staged_map)
        except Exception as exc:
            print(f"Upload failed; cleaning staged assets while keeping last-known-good 'latest' intact: {exc}", file=sys.stderr)
            for aid in uploaded_staged_ids:
                gh_api("DELETE", f"/repos/{repo}/releases/assets/{aid}", allow_status=(204, 404))
            fail(str(exc))

        # All replacement assets are verified on GitHub. Swap names inside brief draft window.
        gh_api("PATCH", f"/repos/{repo}/releases/{rel_id}", {"draft": True})
        for old_asset in live_assets:
            gh_api("DELETE", f"/repos/{repo}/releases/assets/{old_asset['id']}", allow_status=(204, 404))
        for remote_staged, local_name in staged_map.items():
            aid = verified_staged[remote_staged]["id"]
            gh_api("PATCH", f"/repos/{repo}/releases/assets/{aid}", {"name": local_name})

        verify_named_assets(rel_id, {n: n for n in expected_assets})
        ensure_latest_git_ref()
        gh_api(
            "PATCH",
            f"/repos/{repo}/releases/{rel_id}",
            {
                "tag_name": "latest",
                "target_commitish": circle_sha,
                "name": title,
                "body": notes,
                "draft": False,
            },
        )
        print(f"Published recoverable rolling 'latest' release v{app_version} ({short_sha}).")

    if is_tag_release:
        remote_tag_sha = resolve_tag_sha(tag)
        if remote_tag_sha != circle_sha:
            fail(f"Stale/moved tag guard: remote tag '{tag}' points to {remote_tag_sha}, not {circle_sha}.")
        _, releases = gh_api("GET", f"/repos/{repo}/releases?per_page=100")
        for rel in releases:
            if rel.get("tag_name") == tag:
                fail(f"Refusing to overwrite existing versioned release '{tag}' (release id {rel.get('id')}).")

        title = f"ProTube {tag}"
        notes = format_release_body(f"Versioned release `{tag}` built from commit `{circle_sha}`.")
        _, created = gh_api(
            "POST",
            f"/repos/{repo}/releases",
            {
                "tag_name": tag,
                "target_commitish": circle_sha,
                "name": title,
                "body": notes,
                "draft": True,
                "prerelease": "-" in tag,
            },
        )
        rel_id = created["id"]
        upload_tmpl = created["upload_url"]
        try:
            for name in expected_assets:
                upload_asset(upload_tmpl, assets_dir / name, name)
            verify_named_assets(rel_id, {n: n for n in expected_assets})
            gh_api("PATCH", f"/repos/{repo}/releases/{rel_id}", {"draft": False})
        except Exception as exc:
            print(f"Rollback: deleting incomplete draft release {rel_id}: {exc}", file=sys.stderr)
            gh_api("DELETE", f"/repos/{repo}/releases/{rel_id}", allow_status=(204, 404))
            fail(str(exc))
        print(f"Published immutable versioned release {tag} ({short_sha}).")

        # Keep rolling `latest` synchronized to the same revision if this tag is `main` HEAD
        if get_main_head() == circle_sha:
            publish_rolling_latest()
        return 0

    publish_rolling_latest()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

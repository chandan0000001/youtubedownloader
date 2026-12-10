#!/usr/bin/env python3
"""Serialized atomic GitHub Release publisher for ProTube with stale-commit and immutability guards."""

import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path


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
            fail(f"Refusing unexpected tag format '{tag}'. Expected semantic version tag like v0.1.0.")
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

    chk = run(["sha256sum", "-c", "SHA256SUMS.txt"], check=False, cwd=assets_dir)
    if chk.returncode != 0:
        fail(f"Checksum verification failed before publish:\n{chk.stdout}\n{chk.stderr}")

    expected_assets = ["protube-linux-x86_64", "protube-windows-x86_64.exe", "SHA256SUMS.txt"]
    local_sizes: dict[str, int] = {}
    for name in expected_assets:
        p = assets_dir / name
        if not p.is_file() or p.stat().st_size == 0:
            fail(f"Missing or empty release asset: {p}")
        local_sizes[name] = p.stat().st_size
        if name != "SHA256SUMS.txt" and short_sha.encode("utf-8") not in p.read_bytes():
            fail(f"Asset {name} does not contain embedded commit SHA {short_sha}")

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

    def upload_asset(upload_url_tmpl: str, file_path: Path) -> None:
        base_url = upload_url_tmpl.split("{", 1)[0]
        target_url = f"{base_url}?name={urllib.parse.quote(file_path.name)}"
        ctype = "text/plain" if file_path.suffix == ".txt" else "application/octet-stream"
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
            raise RuntimeError(f"Upload failed for {file_path.name}: {res.stderr}")

    def verify_uploaded_assets(release_id: int) -> None:
        _, remote_assets = gh_api("GET", f"/repos/{repo}/releases/{release_id}/assets?per_page=100")
        by_name = {a["name"]: a for a in remote_assets}
        if set(by_name.keys()) != set(expected_assets):
            raise RuntimeError(f"Asset set mismatch on GitHub release {release_id}: {sorted(by_name.keys())}")
        for name, expected_sz in local_sizes.items():
            a = by_name[name]
            if a.get("state") != "uploaded" or int(a.get("size", -1)) != expected_sz:
                raise RuntimeError(
                    f"Asset verification failed for {name}: state={a.get('state')} size={a.get('size')} expected={expected_sz}"
                )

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
        non_docs = [p for p in newer_files if not is_doc_only_path(p)]
        if non_docs:
            print(
                f"[STALE COMMIT GUARD] Newer non-doc changes ({', '.join(non_docs[:5])}) "
                f"landed on main ({main_head_sha[:12]}). Skipping stale rolling release."
            )
            return False
        print(
            f"[STALE COMMIT GUARD] Commits between {target_sha[:12]} and main ({main_head_sha[:12]}) "
            "are documentation-only; proceeding with current release commit."
        )
        return True

    if is_tag_release:
        remote_tag_sha = resolve_tag_sha(tag)
        if remote_tag_sha != circle_sha:
            fail(f"Stale/moved tag guard: remote tag '{tag}' points to {remote_tag_sha}, not {circle_sha}.")
        _, releases = gh_api("GET", f"/repos/{repo}/releases?per_page=100")
        for rel in releases:
            if rel.get("tag_name") == tag:
                fail(f"Refusing to overwrite existing versioned release '{tag}' (release id {rel.get('id')}).")

        title = f"ProTube {tag}"
        notes = f"ProTube versioned release `{tag}` built from commit `{circle_sha}` (`{short_sha}`).\n\nUpdate existing installations with `protube update`."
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
                upload_asset(upload_tmpl, assets_dir / name)
            verify_uploaded_assets(rel_id)
            gh_api("PATCH", f"/repos/{repo}/releases/{rel_id}", {"draft": False})
        except Exception as exc:
            print(f"Rollback: deleting incomplete draft release {rel_id}: {exc}", file=sys.stderr)
            gh_api("DELETE", f"/repos/{repo}/releases/{rel_id}", allow_status=(204, 404))
            fail(str(exc))
        print(f"Published immutable versioned release {tag} ({short_sha}).")
        return 0

    main_head = get_main_head()
    if not ensure_latest_main_not_superseded(circle_sha, main_head):
        return 0

    _, releases = gh_api("GET", f"/repos/{repo}/releases?per_page=50")
    existing_latest = next((r for r in releases if r.get("tag_name") == "latest"), None)
    if existing_latest:
        existing_target = existing_latest.get("target_commitish", "")
        if re.fullmatch(r"[0-9a-fA-F]{40}", existing_target) and existing_target != circle_sha:
            run(["git", "fetch", "--no-tags", "origin", existing_target], check=False)
            anc = run(["git", "merge-base", "--is-ancestor", circle_sha, existing_target], check=False)
            if anc.returncode == 0:
                print(f"[STALE COMMIT GUARD] Existing 'latest' ({existing_target[:12]}) is already newer than {short_sha}. Skipping.")
                return 0

    notes = f"Automated ProTube rolling build from commit `{circle_sha}` (`{short_sha}`).\n\nUpdate existing installations with `protube update`."
    title = f"ProTube Latest ({short_sha})"

    if existing_latest:
        rel_id = existing_latest["id"]
        _, updated = gh_api(
            "PATCH",
            f"/repos/{repo}/releases/{rel_id}",
            {
                "tag_name": "latest",
                "target_commitish": circle_sha,
                "name": title,
                "body": notes,
                "draft": True,
            },
        )
        upload_tmpl = updated["upload_url"]
        _, old_assets = gh_api("GET", f"/repos/{repo}/releases/{rel_id}/assets?per_page=100")
        for asset in old_assets:
            gh_api("DELETE", f"/repos/{repo}/releases/assets/{asset['id']}", allow_status=(204, 404))
    else:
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

    ensure_latest_git_ref()
    for name in expected_assets:
        upload_asset(upload_tmpl, assets_dir / name)
    verify_uploaded_assets(rel_id)

    gh_api(
        "PATCH",
        f"/repos/{repo}/releases/{rel_id}",
        {
            "draft": False,
            "target_commitish": circle_sha,
            "name": title,
            "body": notes,
        },
    )
    print(f"Published atomic rolling 'latest' release ({short_sha}).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

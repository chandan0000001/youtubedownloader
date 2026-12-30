#!/usr/bin/env python3
"""CircleCI dynamic pipeline router for ProTube.

Routes every pipeline into one of six mutually exclusive workflows covering four execution modes:
- Mode D (run_docs_only): Documentation/license/independent website changes skip application work.
- Duplicate guard (run_duplicate_skip): Skips redundant feature-branch/PR runs for an already-validated SHA.
- Mode A (run_lightweight_ci): Feature branches & PRs run lightweight lint/fmt/clippy/tests/UI checks only.
- Mode A+ Windows (run_windows_compat): Feature branches touching Windows-sensitive files or with
  `validate_windows=true` add a Windows compatibility check without building/publishing release packages.
- Mode B (run_validate_only): Manual `validation_only=true` runs full cross-platform package build + verify
  without publishing releases or attaching release credentials.
- Mode C (run_ci_and_release / run_tag_promote): Trusted `main` app changes and `v*` tags publish releases;
  `v*` tags on already-published `main` commits reuse verified main artifacts after provenance checks.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Callable


def run(cmd: list[str], check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, text=True, capture_output=True, check=check)


def is_doc_only_path(path: str) -> bool:
    norm = path.strip().replace("\\", "/")
    if not norm:
        return False
    lower = norm.lower()
    name = lower.rsplit("/", 1)[-1]
    if lower.startswith("docs/") or lower.endswith(".md") or lower.endswith(".mdx"):
        return True
    return name in {"license", "license.txt", "copying", ".gitattributes"} or name.startswith("license-")


def is_website_path(path: str) -> bool:
    """The standalone product site cannot affect the Rust application or embedded ui/."""
    parts = path.strip().replace("\\", "/").split("/")
    return len(parts) > 1 and parts[0] == "website" and all(part not in {"", ".", ".."} for part in parts)


def is_app_skip_path(path: str) -> bool:
    return is_doc_only_path(path) or is_website_path(path)


def is_infra_only_path(path: str) -> bool:
    """Paths that only govern CI/CD workflows and cannot affect compiled app binaries."""
    norm = path.strip().replace("\\", "/")
    if not norm:
        return False
    lower = norm.lower()
    return lower.startswith(".circleci/") or lower.startswith(".github/")


def is_non_app_release_path(path: str) -> bool:
    return is_app_skip_path(path) or is_infra_only_path(path)


WINDOWS_SENSITIVE_PATHS = {
    "install.ps1",
    "install.sh",
    "build.sh",
    "build.ps1",
    "uninstall.sh",
    "crates/core/src/dependencies.rs",
    "crates/core/src/gallerydl.rs",
    "crates/core/src/instagram.rs",
    "crates/core/src/ytdlp.rs",
    "crates/protube/build.rs",
    "crates/protube/cargo.toml",
    "cargo.toml",
    "cargo.lock",
    "crates/protube/src/cli.rs",
    "crates/protube/src/ports.rs",
    "crates/protube/src/lib.rs",
    "crates/protube/src/setup.rs",
    "uninstall.ps1",
    "crates/core/src/process.rs",
    "crates/core/src/tty_prompt.rs",
    "crates/core/src/path_guard.rs",
    "crates/core/src/paths.rs",
    "crates/protube/src/updater.rs",
    "crates/protube/src/tls.rs",
    "crates/protube/src/web.rs",
    "crates/protube/tests/restart_server_tests.rs",
}


def is_windows_sensitive_path(path: str) -> bool:
    norm = path.strip().replace("\\", "/").lower()
    return (
        norm in WINDOWS_SENSITIVE_PATHS
        or norm.startswith(
            (
                "crates/protube/src/lifecycle/",
                "crates/protube/src/cli/",
                "crates/protube/src/web/",
                "crates/protube/src/updater/",
                "crates/protube/src/server/",
                "crates/protube/src/setup/",
                "crates/protube/resources/",
                "crates/protube/tests/lifecycle",
                "crates/core/src/os/",
                "crates/core/src/instagram/",
                "crates/core/src/reddit/",
                "crates/core/src/storage/",
                "crates/core/src/engine/",
                "crates/core/src/download/",
                "crates/core/src/security/",
            )
        )
        or (norm.startswith(".circleci/scripts/") and norm.endswith(".ps1"))
    )


def parse_bool_str(raw: str) -> bool:
    val = str(raw).strip().lower()
    if val in {"1", "true", "yes"}:
        return True
    if val in {"0", "false", "no", ""}:
        return False
    raise ValueError(f"Invalid boolean flag value: {raw!r}")


def read_workspace_version(cargo_toml_path: Path = Path("Cargo.toml")) -> str | None:
    if not cargo_toml_path.is_file():
        return None
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo_toml_path.read_text(encoding="utf-8"))
    return m.group(1).strip() if m else None


def detect_changed_files(circle_branch: str, compare_url: str) -> list[str] | None:
    if circle_branch != "main":
        run(["git", "fetch", "--no-tags", "--depth=50", "origin", "main"], check=False)
        mb = run(["git", "merge-base", "origin/main", "HEAD"], check=False)
        base = mb.stdout.strip() if mb.returncode == 0 else ""
        if base:
            diff = run(["git", "diff", "--name-only", base, "HEAD"], check=False)
            if diff.returncode == 0:
                return [line for line in diff.stdout.splitlines() if line.strip()]
        return None

    m = re.search(r"/compare/([0-9a-fA-F]+)\.\.\.([0-9a-fA-F]+)$", compare_url)
    if m and set(m.group(1)) != {"0"}:
        old_sha, new_sha = m.group(1), m.group(2)
        run(["git", "fetch", "--no-tags", "--depth=50", "origin", old_sha], check=False)
        diff = run(["git", "diff", "--name-only", old_sha, new_sha], check=False)
        if diff.returncode == 0:
            return [line for line in diff.stdout.splitlines() if line.strip()]

    dt = run(
        ["git", "diff-tree", "--no-commit-id", "--name-only", "-r", "-m", "--first-parent", "HEAD"],
        check=False,
    )
    if dt.returncode == 0:
        return [line for line in dt.stdout.splitlines() if line.strip()]
    return None


def http_get_json(url: str, headers: dict[str, str] | None = None) -> Any:
    req = urllib.request.Request(url, method="GET", headers=headers or {"Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=15) as resp:
        return json.loads(resp.read().decode("utf-8"))


def http_get_text(url: str) -> str:
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=15) as resp:
        return resp.read().decode("utf-8")


def default_circleci_api_fetcher(path: str) -> Any:
    url = path if path.startswith("https://") else f"https://circleci.com/api/v2{path}"
    headers = {"Accept": "application/json"}
    token = os.environ.get("CIRCLE_TOKEN", "").strip()
    if token:
        headers["Circle-Token"] = token
    return http_get_json(url, headers=headers)


def find_validated_duplicate_feature_pipeline(
    repo_slug: str,
    branch: str,
    revision: str,
    current_pipeline_id: str,
    needs_windows: bool,
    api_get: Callable[[str], Any] = default_circleci_api_fetcher,
) -> int | None:
    """Return prior pipeline number if identical branch+SHA already passed matching validation."""
    if not repo_slug or not branch or branch == "main" or not revision:
        return None
    try:
        qbranch = urllib.parse.quote(branch, safe="")
        pipelines = api_get(f"/project/gh/{repo_slug}/pipeline?branch={qbranch}").get("items", [])
    except Exception:
        return None

    accepted_workflows = (
        {"windows-compat-ci", "validate-only"}
        if needs_windows
        else {"lightweight-ci", "windows-compat-ci", "validate-only"}
    )

    for p in pipelines:
        pid = p.get("id", "")
        if current_pipeline_id and pid == current_pipeline_id:
            continue
        vcs = p.get("vcs", {})
        if vcs.get("branch") != branch or vcs.get("revision") != revision:
            continue
        if p.get("state") != "created":
            continue
        try:
            wfs = api_get(f"/pipeline/{pid}/workflow").get("items", [])
        except Exception:
            continue
        for w in wfs:
            if w.get("name") in accepted_workflows and w.get("status") == "success":
                return p.get("number")
    return None


def verify_reusable_main_release_artifacts(
    repo_slug: str,
    tag_name: str,
    revision: str,
    expected_version: str | None,
    is_main_ancestor: bool,
    api_get: Callable[[str], Any] = default_circleci_api_fetcher,
    text_get: Callable[[str], str] = http_get_text,
) -> tuple[bool, str]:
    """Verify exact main ci-and-release artifacts exist with matching SHA, version, branch, and checksums."""
    if not repo_slug or not tag_name or not revision:
        return False, "Missing repo/tag/revision metadata"
    if not expected_version or tag_name.lstrip("vV") != expected_version:
        return False, f"Tag {tag_name} does not match Cargo.toml version {expected_version}"
    if not is_main_ancestor:
        return False, f"Revision {revision[:12]} is not verified on origin/main"

    try:
        pipelines = api_get(f"/project/gh/{repo_slug}/pipeline?branch=main").get("items", [])
    except Exception as exc:
        return False, f"CircleCI pipeline lookup failed ({exc})"

    for p in pipelines:
        vcs = p.get("vcs", {})
        if vcs.get("branch") != "main" or vcs.get("revision") != revision:
            continue
        if p.get("state") != "created":
            continue
        try:
            wfs = api_get(f"/pipeline/{p['id']}/workflow").get("items", [])
        except Exception:
            continue

        rel_wf = next((w for w in wfs if w.get("name") == "ci-and-release" and w.get("status") == "success"), None)
        if not rel_wf:
            continue

        try:
            jobs = api_get(f"/workflow/{rel_wf['id']}/job").get("items", [])
        except Exception:
            continue

        by_name = {j.get("name"): j for j in jobs}
        required = ("ci-tests", "build-linux", "build-windows", "verify-artifacts", "publish-release")
        if not all(by_name.get(name, {}).get("status") == "success" for name in required):
            continue

        verify_job_num = by_name["verify-artifacts"].get("job_number")
        if not verify_job_num:
            continue

        try:
            artifacts = api_get(f"/project/gh/{repo_slug}/{verify_job_num}/artifacts").get("items", [])
        except Exception:
            continue

        by_path = {a.get("path"): a.get("url") for a in artifacts}
        needed_paths = (
            "protube-build-metadata/BUILD_METADATA.txt",
            "protube-release-assets/release-manifest.json",
            "protube-release-assets/SHA256SUMS.txt",
            "protube-release-assets/protube-linux-x86_64",
            "protube-release-assets/protube-windows-x86_64.exe",
        )
        if not all(by_path.get(k) for k in needed_paths):
            continue

        try:
            meta_txt = text_get(by_path["protube-build-metadata/BUILD_METADATA.txt"])
            manifest_txt = text_get(by_path["protube-release-assets/release-manifest.json"])
            sums_txt = text_get(by_path["protube-release-assets/SHA256SUMS.txt"])
        except Exception:
            continue

        meta_kv = dict(line.split("=", 1) for line in meta_txt.splitlines() if "=" in line)
        try:
            manifest = json.loads(manifest_txt)
        except Exception:
            continue

        if meta_kv.get("commit_sha") != revision or meta_kv.get("branch") != "main" or meta_kv.get("version") != expected_version:
            continue
        if manifest.get("commit_sha") != revision or manifest.get("version") != expected_version:
            continue

        linux_asset = manifest.get("assets", {}).get("protube-linux-x86_64", {})
        win_asset = manifest.get("assets", {}).get("protube-windows-x86_64.exe", {})
        if linux_asset.get("sha256") != meta_kv.get("linux_sha256") or win_asset.get("sha256") != meta_kv.get("windows_sha256"):
            continue
        if meta_kv.get("linux_sha256", "") not in sums_txt or meta_kv.get("windows_sha256", "") not in sums_txt:
            continue

        return True, f"Reusing verified main pipeline #{p.get('number')} (verify job #{verify_job_num}) for {revision[:12]}"

    return False, f"No completed main ci-and-release pipeline found for {revision[:12]}; running full compilation"


def route_params_dict(mode: str) -> dict[str, bool]:
    modes = (
        "run_docs_only",
        "run_duplicate_skip",
        "run_lightweight_ci",
        "run_windows_compat",
        "run_validate_only",
        "run_ci_and_release",
        "run_tag_promote",
    )
    if mode not in modes:
        raise ValueError(f"Unknown route mode: {mode}")
    return {k: (k == mode) for k in modes}


def compute_routing(
    circle_branch: str,
    circle_tag: str,
    circle_sha: str,
    validation_only: bool,
    validate_windows: bool,
    changed_files: list[str] | None,
    duplicate_of_pipeline: int | None = None,
    reusable_main_result: tuple[bool, str] | None = None,
    force_release: bool = False,
) -> tuple[dict[str, bool], str]:
    # 1. Explicit manual full validation (Mode B) always compiles & verifies without publishing
    if validation_only:
        return route_params_dict("run_validate_only"), (
            "Manual validation_only=true requested; running full Linux+Windows build validation without publishing."
        )

    # 2. Version tag release (`v*`) -> reuse verified main artifacts if eligible, else full Mode C
    if circle_tag:
        if reusable_main_result and reusable_main_result[0]:
            return route_params_dict("run_tag_promote"), reusable_main_result[1]
        detail = reusable_main_result[1] if reusable_main_result else "full release build required"
        return route_params_dict("run_ci_and_release"), (
            f"Version tag '{circle_tag}' detected ({detail}); running full build/test/release pipeline."
        )

    # 3. Trusted `main` branch pushes/merges
    if circle_branch == "main":
        if force_release:
            return route_params_dict("run_ci_and_release"), (
                "Explicit force_release=true requested on main; running full production build and release."
            )
        if not validate_windows and changed_files and all(is_app_skip_path(p) for p in changed_files):
            return route_params_dict("run_docs_only"), (
                f"Documentation/website-only change on main ({len(changed_files)} file(s)): {', '.join(changed_files[:8])}"
            )
        if changed_files and all(is_non_app_release_path(p) for p in changed_files):
            if validate_windows:
                return route_params_dict("run_windows_compat"), (
                    f"CI/CD infrastructure change on main with validate_windows=true ({len(changed_files)} file(s)); running tests without release."
                )
            return route_params_dict("run_lightweight_ci"), (
                f"CI/CD infrastructure change on main ({len(changed_files)} file(s)): {', '.join(changed_files[:8])}; running CI validation without publishing a release."
            )
        reason = (
            f"Application/config change on main ({len(changed_files)} file(s))"
            if changed_files
            else "Could not narrow changed paths on main safely; running full production release pipeline."
        )
        return route_params_dict("run_ci_and_release"), reason

    # 4. Feature branches & Pull Requests
    if not validate_windows and changed_files and all(is_app_skip_path(p) for p in changed_files):
        return route_params_dict("run_docs_only"), (
            f"Documentation/website-only change ({len(changed_files)} file(s)): {', '.join(changed_files[:8])}"
        )

    needs_windows = validate_windows or bool(
        changed_files and any(is_windows_sensitive_path(p) for p in changed_files)
    )

    if duplicate_of_pipeline is not None:
        return route_params_dict("run_duplicate_skip"), (
            f"Duplicate trigger for already-validated revision {circle_sha[:12]} (pipeline #{duplicate_of_pipeline}); skipping."
        )

    if needs_windows:
        why = "validate_windows=true" if validate_windows else "Windows-sensitive changes detected"
        return route_params_dict("run_windows_compat"), (
            f"Feature branch/PR ({why}); running CI tests + Windows compatibility validation without release packaging."
        )

    reason = (
        f"Feature branch/PR application change ({len(changed_files)} file(s)); running lightweight CI only."
        if changed_files
        else "Could not narrow changed paths safely; defaulting to lightweight CI on feature branch."
    )
    return route_params_dict("run_lightweight_ci"), reason


def main() -> int:
    parser = argparse.ArgumentParser(description="Route ProTube CircleCI continuation workflow.")
    parser.add_argument("--validation-only", default="false", help="Boolean string for validation_only")
    parser.add_argument("--validate-windows", default="false", help="Boolean string for validate_windows")
    parser.add_argument("--force-release", default="false", help="Force full release build on main")
    parser.add_argument("--continue-config", default=".circleci/continue_config.yml")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    validation_only = parse_bool_str(args.validation_only)
    validate_windows = parse_bool_str(args.validate_windows)
    force_release = parse_bool_str(args.force_release)
    circle_tag = os.environ.get("CIRCLE_TAG", "").strip()
    circle_branch = os.environ.get("CIRCLE_BRANCH", "").strip()
    circle_sha = os.environ.get("CIRCLE_SHA1", "").strip()
    compare_url = os.environ.get("CIRCLE_COMPARE_URL", "").strip()
    pipeline_id = os.environ.get("CIRCLE_PIPELINE_ID", "").strip()
    owner = os.environ.get("CIRCLE_PROJECT_USERNAME", "").strip()
    repo_name = os.environ.get("CIRCLE_PROJECT_REPONAME", "").strip()
    repo_slug = f"{owner}/{repo_name}" if owner and repo_name else ""

    changed_files = None
    reusable_main_result = None
    duplicate_of_pipeline = None

    if not validation_only:
        if circle_tag:
            expected_ver = read_workspace_version()
            run(["git", "fetch", "--no-tags", "--depth=50", "origin", "main"], check=False)
            anc = run(["git", "merge-base", "--is-ancestor", circle_sha, "origin/main"], check=False)
            reusable_main_result = verify_reusable_main_release_artifacts(
                repo_slug=repo_slug,
                tag_name=circle_tag,
                revision=circle_sha,
                expected_version=expected_ver,
                is_main_ancestor=(anc.returncode == 0),
            )
        else:
            changed_files = detect_changed_files(circle_branch, compare_url)
            if circle_branch != "main" and not (
                not validate_windows and changed_files and all(is_app_skip_path(p) for p in changed_files)
            ):
                needs_windows = validate_windows or bool(
                    changed_files and any(is_windows_sensitive_path(p) for p in changed_files)
                )
                duplicate_of_pipeline = find_validated_duplicate_feature_pipeline(
                    repo_slug=repo_slug,
                    branch=circle_branch,
                    revision=circle_sha,
                    current_pipeline_id=pipeline_id,
                    needs_windows=needs_windows,
                )

    params, reason = compute_routing(
        circle_branch=circle_branch,
        circle_tag=circle_tag,
        circle_sha=circle_sha,
        validation_only=validation_only,
        validate_windows=validate_windows,
        changed_files=changed_files,
        duplicate_of_pipeline=duplicate_of_pipeline,
        reusable_main_result=reusable_main_result,
        force_release=force_release,
    )

    print(f"[pipeline-router] branch={circle_branch!r} tag={circle_tag!r} sha={circle_sha[:12]}")
    print(f"[pipeline-router] {reason}")
    print(f"[pipeline-router] parameters => {json.dumps(params)}")

    continue_cfg = Path(args.continue_config).read_text(encoding="utf-8")
    if args.dry_run:
        return 0

    continuation_key = os.environ.get("CIRCLE_CONTINUATION_KEY", "").strip()
    if not continuation_key:
        print("ERROR: CIRCLE_CONTINUATION_KEY is missing.", file=sys.stderr)
        return 1

    payload = json.dumps(
        {
            "continuation-key": continuation_key,
            "configuration": continue_cfg,
            "parameters": params,
        }
    ).encode("utf-8")

    req = urllib.request.Request(
        "https://circleci.com/api/v2/pipeline/continue",
        data=payload,
        method="POST",
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            body = resp.read().decode("utf-8", errors="replace")
            print(f"Continuation API HTTP status: {resp.status}")
            if body:
                print(body)
            return 0 if 200 <= resp.status < 300 else 1
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", errors="replace")
        print(f"ERROR: Continuation API HTTP {exc.code}: {body}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

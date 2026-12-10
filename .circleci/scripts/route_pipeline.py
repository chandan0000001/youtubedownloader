#!/usr/bin/env python3
"""CircleCI dynamic pipeline router for ProTube.

Routes pipelines into mutually exclusive workflows:
- docs-only: documentation/license-only changes skip builds & publishing.
- validate-only: feature branches, PRs, or manual validation_only=true runs.
- ci-and-release: main branch app changes or v* tags (when validation_only=false).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path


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


def parse_bool_str(raw: str) -> bool:
    val = str(raw).strip().lower()
    if val in {"1", "true", "yes"}:
        return True
    if val in {"0", "false", "no", ""}:
        return False
    raise ValueError(f"Invalid boolean flag value: {raw!r}")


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
        ["git", "diff-tree", "--no-commit-id", "--name-only", "-r", "--first-parent", "HEAD"],
        check=False,
    )
    if dt.returncode == 0:
        return [line for line in dt.stdout.splitlines() if line.strip()]
    return None


def compute_routing(
    circle_branch: str,
    circle_tag: str,
    compare_url: str,
    validation_only: bool,
    changed_files: list[str] | None,
) -> tuple[dict[str, bool], str]:
    if circle_tag:
        run_app_ci = True
        reason = f"Version tag detected ({circle_tag}); running full build/test/release pipeline."
    elif validation_only:
        run_app_ci = True
        reason = "Manual validation_only=true requested; running full validation without publishing."
    elif not changed_files:
        run_app_ci = True
        reason = "Could not narrow changed paths safely; defaulting to full CI pipeline."
    elif all(is_doc_only_path(p) for p in changed_files):
        run_app_ci = False
        reason = f"Documentation-only change ({len(changed_files)} file(s)): {', '.join(changed_files[:10])}"
    else:
        run_app_ci = True
        non_docs = [p for p in changed_files if not is_doc_only_path(p)]
        reason = f"Application/config change detected ({len(non_docs)} non-doc file(s)): {', '.join(non_docs[:10])}"

    run_docs_only = not run_app_ci
    trusted_release_ref = bool(circle_tag) or (circle_branch == "main")
    run_validate_only = run_app_ci and (validation_only or not trusted_release_ref)
    run_ci_and_release = run_app_ci and (not run_validate_only)

    params = {
        "run_docs_only": run_docs_only,
        "run_validate_only": run_validate_only,
        "run_ci_and_release": run_ci_and_release,
    }
    return params, reason


def main() -> int:
    parser = argparse.ArgumentParser(description="Route ProTube CircleCI continuation workflow.")
    parser.add_argument("--validation-only", default="false", help="Boolean string passed by CircleCI")
    parser.add_argument("--continue-config", default=".circleci/continue_config.yml")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    validation_only = parse_bool_str(args.validation_only)
    circle_tag = os.environ.get("CIRCLE_TAG", "").strip()
    circle_branch = os.environ.get("CIRCLE_BRANCH", "").strip()
    circle_sha = os.environ.get("CIRCLE_SHA1", "").strip()
    compare_url = os.environ.get("CIRCLE_COMPARE_URL", "").strip()

    changed_files = None
    if not circle_tag and not validation_only:
        changed_files = detect_changed_files(circle_branch, compare_url)

    params, reason = compute_routing(
        circle_branch=circle_branch,
        circle_tag=circle_tag,
        compare_url=compare_url,
        validation_only=validation_only,
        changed_files=changed_files,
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

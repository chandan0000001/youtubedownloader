#!/usr/bin/env python3
"""Unit tests for version-specific changelog extraction in verify_artifacts.py."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT_PATH = Path(__file__).resolve().parent / "verify_artifacts.py"
REPO_ROOT = SCRIPT_PATH.parents[2]
SPEC = importlib.util.spec_from_file_location("verify_artifacts", SCRIPT_PATH)
verify_artifacts = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(verify_artifacts)


def _extract_job_block(config_text: str, job_name: str) -> str:
    lines = config_text.splitlines()
    start_re = re.compile(rf"^  {re.escape(job_name)}:\s*$")
    next_job_re = re.compile(r"^  [A-Za-z0-9_-]+:\s*$")
    in_jobs = False
    collecting = False
    collected: list[str] = []
    for line in lines:
        if re.match(r"^jobs:\s*$", line):
            in_jobs = True
            continue
        if in_jobs and re.match(r"^[A-Za-z0-9_-]+:\s*$", line):
            break
        if not in_jobs:
            continue
        if not collecting:
            if start_re.match(line):
                collecting = True
                collected.append(line)
        else:
            if next_job_re.match(line):
                break
            collected.append(line)
    if not collected:
        raise AssertionError(f"Job '{job_name}' not found in continue_config.yml")
    return "\n".join(collected)


class VerifyArtifactsChangelogTests(unittest.TestCase):
    def test_extracts_exact_version_notes_from_repo_changelog(self) -> None:
        changelog = REPO_ROOT / "CHANGELOG.md"
        notes_013 = verify_artifacts.extract_release_notes("0.1.3", "v0.1.3", changelog)
        joined_013 = " ".join(notes_013).lower()
        self.assertIn("cross-process", joined_013)
        self.assertIn("landlock", joined_013)
        self.assertIn("private staging", joined_013)
        self.assertIn("Versioned release v0.1.3", notes_013)
        self.assertNotIn("Hardened filesystem containment", joined_013)

        notes_014 = verify_artifacts.extract_release_notes("0.1.4", "", changelog)
        joined_014 = " ".join(notes_014).lower()
        self.assertIn("background update", joined_014)
        self.assertIn("https://t.me/coder_chandan", joined_014)

        notes_015 = verify_artifacts.extract_release_notes("0.1.5", "", changelog)
        joined_015 = " ".join(notes_015).lower()
        self.assertIn("protube setup", joined_015)
        self.assertIn("dependency manager", joined_015)

        notes_016 = verify_artifacts.extract_release_notes("0.1.6", "", changelog)
        joined_016 = " ".join(notes_016).lower()
        self.assertIn("instagram", joined_016)
        self.assertIn("gallery-dl", joined_016)

    def test_fails_when_version_missing_from_changelog(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "CHANGELOG.md"
            p.write_text("## [0.1.0]\n- Initial release\n", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                verify_artifacts.extract_release_notes("9.9.9", "", p)

    def test_verify_artifacts_job_runs_no_powershell_and_build_windows_verifies_fixtures(self) -> None:
        cfg_text = (REPO_ROOT / ".circleci/continue_config.yml").read_text(encoding="utf-8")
        verify_block = _extract_job_block(cfg_text, "verify-artifacts")
        self.assertIn("cimg/base:current", verify_block)
        self.assertNotIn("$ErrorActionPreference", verify_block)
        self.assertNotIn("Management.Automation", verify_block)
        self.assertNotIn("test_windows_installers.ps1", verify_block)

        win_build_block = _extract_job_block(cfg_text, "build-windows")
        self.assertIn("windows-server-2022", win_build_block)
        self.assertIn("shell: powershell.exe", win_build_block)
        self.assertIn("test_windows_installers.ps1 -Candidate .\\dist\\protube-windows-x86_64.exe", win_build_block)

        win_compat_block = _extract_job_block(cfg_text, "windows-compat")
        self.assertIn("test_windows_installers.ps1", win_compat_block)

    def test_verify_artifacts_end_to_end_supports_sha1_and_sha256_commits(self) -> None:
        for commit_sha in ("a" * 40, "b" * 64):
            short_sha = commit_sha[:12]
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                (tmp_path / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.6"\n', encoding="utf-8")
                shutil.copy(REPO_ROOT / "CHANGELOG.md", tmp_path / "CHANGELOG.md")
                assets_dir = tmp_path / "verified" / "release-assets"
                meta_dir = tmp_path / "verified" / "meta"
                staged_dir = tmp_path / "staged"
                assets_dir.mkdir(parents=True)
                meta_dir.mkdir(parents=True)
                staged_dir.mkdir(parents=True)

                linux_payload = f"linux fixture {short_sha}".encode("utf-8")
                win_payload = f"windows fixture {short_sha}".encode("utf-8")
                (assets_dir / "protube-linux-x86_64").write_bytes(linux_payload)
                (assets_dir / "protube-windows-x86_64.exe").write_bytes(win_payload)
                linux_hash = hashlib.sha256(linux_payload).hexdigest()
                win_hash = hashlib.sha256(win_payload).hexdigest()
                (assets_dir / "SHA256SUMS.txt").write_text(
                    f"{linux_hash}  protube-linux-x86_64\n{win_hash}  protube-windows-x86_64.exe\n",
                    encoding="utf-8",
                )
                (staged_dir / "meta-linux.json").write_text(
                    json.dumps({"commit_sha": commit_sha, "short_sha": short_sha, "sha256": linux_hash, "size_bytes": len(linux_payload)}),
                    encoding="utf-8",
                )
                (staged_dir / "meta-windows.json").write_text(
                    json.dumps({"commit_sha": commit_sha, "short_sha": short_sha, "sha256": win_hash, "size_bytes": len(win_payload)}),
                    encoding="utf-8",
                )

                old_cwd = Path.cwd()
                try:
                    os.chdir(tmp_path)
                    with (
                        patch.dict(
                            os.environ,
                            {
                                "CIRCLE_SHA1": commit_sha,
                                "CIRCLE_BRANCH": "fix/update-notification-and-contact",
                                "CIRCLE_TAG": "",
                            },
                        ),
                        patch.object(verify_artifacts.subprocess, "check_output", return_value="protube 0.1.6\n"),
                    ):
                        self.assertEqual(verify_artifacts.main(), 0)
                finally:
                    os.chdir(old_cwd)

                manifest = json.loads((assets_dir / "release-manifest.json").read_text(encoding="utf-8"))
                self.assertEqual(manifest["version"], "0.1.6")
                self.assertEqual(manifest["dependencies"]["deno"], "2.3.0")
                self.assertEqual(manifest["dependencies"]["gallery_dl"], "1.32.20")
                self.assertEqual(manifest["commit_sha"], commit_sha)
                self.assertEqual(manifest["short_sha"], short_sha)
                self.assertIn("protube-windows-x86_64.exe", manifest["assets"])
                build_meta = (meta_dir / "BUILD_METADATA.txt").read_text(encoding="utf-8")
                self.assertIn(f"commit_sha={commit_sha}", build_meta)

    def test_publish_release_stale_guard_ignores_website_and_docs(self) -> None:
        pub_path = Path(__file__).resolve().parent / "publish_release.py"
        spec = importlib.util.spec_from_file_location("publish_release", pub_path)
        pub = importlib.util.module_from_spec(spec)
        assert spec and spec.loader
        spec.loader.exec_module(pub)
        self.assertTrue(pub.is_non_release_path("website/src/release.ts"))
        self.assertTrue(pub.is_non_release_path("docs/RELEASE_NOTES_v0.1.8.md"))
        self.assertTrue(pub.is_non_release_path(".circleci/scripts/publish_release.py"))
        self.assertFalse(pub.is_non_release_path("crates/core/src/youtube.rs"))


if __name__ == "__main__":
    unittest.main()

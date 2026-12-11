#!/usr/bin/env python3
"""Automated regression tests for ProTube CircleCI pipeline routing and artifact reuse guards."""

import json
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import route_pipeline as rp  # noqa: E402


REPO_ROOT = Path(__file__).resolve().parents[2]


class RoutePipelineTests(unittest.TestCase):
    def assert_single_mode(self, params: dict[str, bool], expected_true: str) -> None:
        true_keys = [k for k, v in params.items() if v]
        self.assertEqual(true_keys, [expected_true], f"Expected only {expected_true}, got {params}")

    def test_01_feature_branch_app_change_uses_lightweight_ci(self) -> None:
        params, _ = rp.compute_routing(
            circle_branch="feature/fast-ui",
            circle_tag="",
            circle_sha="1111111111111111111111111111111111111111",
            validation_only=False,
            validate_windows=False,
            changed_files=["crates/core/src/queue.rs", "ui/src/App.tsx"],
        )
        self.assert_single_mode(params, "run_lightweight_ci")

    def test_02_duplicate_pr_or_push_trigger_skips_redundant_run(self) -> None:
        rev = "aaaa1111bbbb2222cccc3333dddd4444eeee5555"
        fake_pipelines = {
            "/project/gh/chandan0000001/youtubedownloader/pipeline?branch=feature%2Fmy-pr": {
                "items": [
                    {
                        "id": "current-pid",
                        "number": 21,
                        "state": "created",
                        "vcs": {"branch": "feature/my-pr", "revision": rev},
                    },
                    {
                        "id": "older-pid",
                        "number": 20,
                        "state": "created",
                        "vcs": {"branch": "feature/my-pr", "revision": rev},
                    },
                ]
            },
            "/pipeline/older-pid/workflow": {
                "items": [{"id": "wf-20", "name": "lightweight-ci", "status": "success"}]
            },
        }
        dup = rp.find_validated_duplicate_feature_pipeline(
            repo_slug="chandan0000001/youtubedownloader",
            branch="feature/my-pr",
            revision=rev,
            current_pipeline_id="current-pid",
            needs_windows=False,
            api_get=lambda path: fake_pipelines[path],
        )
        self.assertEqual(dup, 20)

        # If Windows compat is needed, an earlier lightweight-ci run must NOT satisfy it
        dup_win = rp.find_validated_duplicate_feature_pipeline(
            repo_slug="chandan0000001/youtubedownloader",
            branch="feature/my-pr",
            revision=rev,
            current_pipeline_id="current-pid",
            needs_windows=True,
            api_get=lambda path: fake_pipelines[path],
        )
        self.assertIsNone(dup_win)

        params, _ = rp.compute_routing(
            circle_branch="feature/my-pr",
            circle_tag="",
            circle_sha=rev,
            validation_only=False,
            validate_windows=False,
            changed_files=["crates/protube/src/cli.rs"],
            duplicate_of_pipeline=dup,
        )
        self.assert_single_mode(params, "run_duplicate_skip")

    def test_03_new_commit_on_pr_invalidates_previous_validation(self) -> None:
        old_rev = "1111111111111111111111111111111111111111"
        new_rev = "2222222222222222222222222222222222222222"
        fake = {
            "/project/gh/o/r/pipeline?branch=feature%2Fpr": {
                "items": [
                    {"id": "p1", "number": 1, "state": "created", "vcs": {"branch": "feature/pr", "revision": old_rev}}
                ]
            },
            "/pipeline/p1/workflow": {"items": [{"name": "lightweight-ci", "status": "success"}]},
        }
        dup = rp.find_validated_duplicate_feature_pipeline(
            "o/r", "feature/pr", new_rev, "p2", False, api_get=lambda p: fake[p]
        )
        self.assertIsNone(dup)
        params, _ = rp.compute_routing(
            "feature/pr", "", new_rev, False, False, ["crates/core/src/lib.rs"], duplicate_of_pipeline=dup
        )
        self.assert_single_mode(params, "run_lightweight_ci")

    def test_04_and_05_main_merge_or_direct_push_runs_ci_and_release(self) -> None:
        for files in (
            ["crates/protube/src/web.rs", "ui/src/App.tsx"],
            ["Cargo.toml", ".circleci/config.yml"],
            ["install.sh"],
        ):
            params, _ = rp.compute_routing(
                "main", "", "abcd" * 10, False, False, files
            )
            self.assert_single_mode(params, "run_ci_and_release")

    def test_05b_infra_only_on_main_validates_without_release_unless_forced(self) -> None:
        infra_files = [
            ".circleci/config.yml",
            ".circleci/continue_config.yml",
            ".circleci/scripts/route_pipeline.py",
            ".circleci/scripts/test_route_pipeline.py",
            ".circleci/scripts/verify_reused_artifacts.py",
            ".github/workflows/ci.yml",
            "README.md",
        ]
        # Default merge/push of CI-only PR into main runs lightweight-ci (no release, no binary, no user alert)
        params, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, infra_files)
        self.assert_single_mode(params, "run_lightweight_ci")

        # Infra-only on main with validate_windows=true runs Windows compat checks without release
        params_win, _ = rp.compute_routing("main", "", "abcd" * 10, False, True, infra_files)
        self.assert_single_mode(params_win, "run_windows_compat")

        # Explicit force_release=true on main overrides and runs ci-and-release
        params_force, _ = rp.compute_routing(
            "main", "", "abcd" * 10, False, False, infra_files, force_release=True
        )
        self.assert_single_mode(params_force, "run_ci_and_release")

        # Any app/installer path mixed in is never treated as infra-only
        self.assertFalse(rp.is_infra_only_path("crates/protube/src/main.rs"))
        self.assertFalse(rp.is_infra_only_path("install.ps1"))

    def test_06_documentation_only_skips_builds_on_main_and_branches_safely(self) -> None:
        doc_files = ["README.md", "docs/INSTALLATION.md", "docs/ARCHITECTURE_AND_USAGE.md", "LICENSE"]
        for branch in ("main", "feature/docs-tweak"):
            params, _ = rp.compute_routing(branch, "", "abcd" * 10, False, False, doc_files)
            self.assert_single_mode(params, "run_docs_only")

        for code_file in (
            "crates/protube/src/main.rs",
            "ui/src/App.tsx",
            "Cargo.toml",
            "install.sh",
            "install.ps1",
            ".circleci/scripts/route_pipeline.py",
        ):
            self.assertFalse(rp.is_doc_only_path(code_file), f"{code_file} must never be classified docs-only")

    def test_website_paths_are_excluded_from_application_routing(self) -> None:
        website_files = [
            "website/package.json", "website/package-lock.json", "website/src/App.tsx",
            "website/public/media/protube-showcase-1080p.mp4", "website/vercel.json",
            "website/tests/e2e/site.spec.ts", "website/README.md",
        ]
        for branch in ("main", "feature/website"):
            for files in (website_files, website_files + ["docs/INSTALLATION.md"]):
                params, reason = rp.compute_routing(branch, "", "abcd" * 10, False, False, files)
                self.assert_single_mode(params, "run_docs_only")
                self.assertIn("website", reason)
        for path in website_files:
            self.assertTrue(rp.is_website_path(path))
        for path in ("ui/src/App.tsx", "website-other/src/App.tsx", "website/../Cargo.toml", "crates/website/lib.rs"):
            self.assertFalse(rp.is_website_path(path))
        self.assertTrue(rp.is_website_path(r"website\src\App.tsx"))

    def test_website_exclusion_preserves_mixed_and_explicit_application_validation(self) -> None:
        for app_path in ("Cargo.toml", "crates/core/src/queue.rs", "ui/src/App.tsx", "install.sh"):
            params, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, ["website/src/App.tsx", app_path])
            self.assert_single_mode(params, "run_ci_and_release")
        params, _ = rp.compute_routing("feature/site", "", "abcd" * 10, False, False, ["website/src/App.tsx", "install.ps1"])
        self.assert_single_mode(params, "run_windows_compat")
        for branch in ("main", "feature/site"):
            params, _ = rp.compute_routing(branch, "", "abcd" * 10, True, False, ["website/src/App.tsx"])
            self.assert_single_mode(params, "run_validate_only")
            params, _ = rp.compute_routing(branch, "", "abcd" * 10, False, True, ["website/src/App.tsx"])
            self.assert_single_mode(params, "run_windows_compat")
        forced, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, ["website/src/App.tsx"], force_release=True)
        self.assert_single_mode(forced, "run_ci_and_release")
        tagged, _ = rp.compute_routing("", "v0.1.5", "abcd" * 10, False, False, ["website/src/App.tsx"])
        self.assert_single_mode(tagged, "run_ci_and_release")
        infra, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, ["website/src/App.tsx", ".circleci/scripts/route_pipeline.py"])
        self.assert_single_mode(infra, "run_lightweight_ci")

    def test_07_manual_validation_only_preserves_full_build_without_publish(self) -> None:
        for branch, tag, files in (
            ("feature/x", "", ["README.md"]),
            ("main", "", ["crates/core/src/lib.rs"]),
            ("", "v0.1.1", None),
        ):
            params, _ = rp.compute_routing(branch, tag, "abcd" * 10, True, False, files)
            self.assert_single_mode(params, "run_validate_only")

    def test_08_windows_sensitive_change_or_flag_triggers_windows_compat(self) -> None:
        params, _ = rp.compute_routing(
            "feature/win-fix", "", "abcd" * 10, False, False, ["install.ps1", "README.md"]
        )
        self.assert_single_mode(params, "run_windows_compat")

        params_flag, _ = rp.compute_routing(
            "feature/generic", "", "abcd" * 10, False, True, ["crates/protube/src/cli.rs"]
        )
        self.assert_single_mode(params_flag, "run_windows_compat")

    def test_09_version_tag_reuses_verified_main_artifacts_and_never_feature_branch(self) -> None:
        rev = "0f02d3b775f5bcf5718ee1ac1e6cdd4702057bf4"
        linux_hash = "d7addbdc1243889a84cb1b7b7e8265a87d82731f4d77245dbe59ca760b4e80f2"
        win_hash = "adb00a2b00cc06f116e92ba891a90f0da0a6f227775a4bc4c59d2076128e750f"

        def make_fake_api(branch_name="main", version="0.1.1", wf_status="success"):
            json_map = {
                "/project/gh/o/r/pipeline?branch=main": {
                    "items": [
                        {"id": "p-main", "number": 8, "state": "created", "vcs": {"branch": branch_name, "revision": rev}}
                    ]
                },
                "/pipeline/p-main/workflow": {
                    "items": [{"id": "wf-main", "name": "ci-and-release", "status": wf_status}]
                },
                "/workflow/wf-main/job": {
                    "items": [
                        {"name": "ci-tests", "job_number": 24, "status": "success"},
                        {"name": "build-linux", "job_number": 26, "status": "success"},
                        {"name": "build-windows", "job_number": 25, "status": "success"},
                        {"name": "verify-artifacts", "job_number": 27, "status": "success"},
                        {"name": "publish-release", "job_number": 29, "status": "success"},
                    ]
                },
                "/project/gh/o/r/27/artifacts": {
                    "items": [
                        {"path": "protube-build-metadata/BUILD_METADATA.txt", "url": "https://art/meta"},
                        {"path": "protube-release-assets/release-manifest.json", "url": "https://art/manifest"},
                        {"path": "protube-release-assets/SHA256SUMS.txt", "url": "https://art/sums"},
                        {"path": "protube-release-assets/protube-linux-x86_64", "url": "https://art/linux"},
                        {"path": "protube-release-assets/protube-windows-x86_64.exe", "url": "https://art/win"},
                    ]
                },
            }
            text_map = {
                "https://art/meta": (
                    f"version={version}\ncommit_sha={rev}\nshort_sha={rev[:12]}\nbranch={branch_name}\n"
                    f"linux_sha256={linux_hash}\nwindows_sha256={win_hash}\n"
                ),
                "https://art/manifest": json.dumps(
                    {
                        "version": version,
                        "commit_sha": rev,
                        "assets": {
                            "protube-linux-x86_64": {"sha256": linux_hash},
                            "protube-windows-x86_64.exe": {"sha256": win_hash},
                        },
                    }
                ),
                "https://art/sums": f"{linux_hash}  protube-linux-x86_64\n{win_hash}  protube-windows-x86_64.exe\n",
            }
            return json_map, text_map

        jmap, tmap = make_fake_api()
        reusable = rp.verify_reusable_main_release_artifacts(
            "o/r", "v0.1.1", rev, "0.1.1", True, api_get=lambda p: jmap[p], text_get=lambda u: tmap[u]
        )
        self.assertTrue(reusable[0], reusable[1])
        params, _ = rp.compute_routing("", "v0.1.1", rev, False, False, None, reusable_main_result=reusable)
        self.assert_single_mode(params, "run_tag_promote")

        # Feature branch provenance must NEVER be reused
        jmap_feat, tmap_feat = make_fake_api(branch_name="feature/v0.1.1")
        no_feat = rp.verify_reusable_main_release_artifacts(
            "o/r", "v0.1.1", rev, "0.1.1", True, api_get=lambda p: jmap_feat[p], text_get=lambda u: tmap_feat[u]
        )
        self.assertFalse(no_feat[0])

        # Tag/version mismatch or unmerged SHA falls back cleanly to full ci-and-release
        unmerged = rp.verify_reusable_main_release_artifacts(
            "o/r", "v0.1.1", rev, "0.1.1", False, api_get=lambda p: jmap[p], text_get=lambda u: tmap[u]
        )
        self.assertFalse(unmerged[0])
        params_fb, _ = rp.compute_routing("", "v0.1.1", rev, False, False, None, reusable_main_result=unmerged)
        self.assert_single_mode(params_fb, "run_ci_and_release")

    def test_10_rolling_latest_tag_regex_excludes_latest(self) -> None:
        cfg_txt = (REPO_ROOT / ".circleci" / "config.yml").read_text(encoding="utf-8")
        self.assertIn("only: /^v.*/", cfg_txt)
        self.assertIsNone(re.match(r"^v.*", "latest"))
        self.assertIsNotNone(re.match(r"^v.*", "v0.1.1"))

    def test_13_unavailable_changed_files_fails_safe(self) -> None:
        p_feat, _ = rp.compute_routing("feature/unknown", "", "abcd" * 10, False, False, None)
        self.assert_single_mode(p_feat, "run_lightweight_ci")

        p_main, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, None)
        self.assert_single_mode(p_main, "run_ci_and_release")

    def test_14_trigger_parameter_parity_and_non_collision(self) -> None:
        setup_txt = (REPO_ROOT / ".circleci" / "config.yml").read_text(encoding="utf-8")
        cont_txt = (REPO_ROOT / ".circleci" / "continue_config.yml").read_text(encoding="utf-8")

        for param in ("validation_only", "validate_windows", "force_release"):
            pattern = rf"(?ms)^\s*{param}:\s*\n\s*type:\s*boolean\s*\n\s*default:\s*false\b"
            self.assertRegex(setup_txt, pattern, f"{param} missing/mismatched in config.yml")
            self.assertRegex(cont_txt, pattern, f"{param} missing/mismatched in continue_config.yml")

        for run_param in (
            "run_docs_only",
            "run_duplicate_skip",
            "run_lightweight_ci",
            "run_windows_compat",
            "run_validate_only",
            "run_ci_and_release",
            "run_tag_promote",
        ):
            self.assertIn(f"  {run_param}:\n", cont_txt)

        # Manual trigger parameters must route properly WITHOUT being re-emitted in continuation params
        p_val, _ = rp.compute_routing("fix/security-reliability-hardening", "", "abcd" * 10, True, False, ["docs/README.md"])
        self.assert_single_mode(p_val, "run_validate_only")
        for orig in ("validation_only", "validate_windows", "force_release"):
            self.assertNotIn(orig, p_val)

        p_win, _ = rp.compute_routing("fix/security-reliability-hardening", "", "abcd" * 10, False, True, ["docs/README.md"])
        self.assert_single_mode(p_win, "run_windows_compat")

        # force_release=true forces release on main even for docs/infra, never on feature branches
        p_force_main, _ = rp.compute_routing("main", "", "abcd" * 10, False, False, ["docs/ARCHITECTURE_AND_USAGE.md"], force_release=True)
        self.assert_single_mode(p_force_main, "run_ci_and_release")
        p_force_feat, _ = rp.compute_routing("fix/security-reliability-hardening", "", "abcd" * 10, False, False, ["crates/core/src/lib.rs"], force_release=True)
        self.assert_single_mode(p_force_feat, "run_lightweight_ci")


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Unit tests for version-specific changelog extraction in verify_artifacts.py."""

import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).resolve().parent / "verify_artifacts.py"
SPEC = importlib.util.spec_from_file_location("verify_artifacts", SCRIPT_PATH)
verify_artifacts = importlib.util.module_from_spec(SPEC)
assert SPEC and SPEC.loader
SPEC.loader.exec_module(verify_artifacts)


class VerifyArtifactsChangelogTests(unittest.TestCase):
    def test_extracts_exact_version_notes_from_repo_changelog(self) -> None:
        changelog = SCRIPT_PATH.parents[2] / "CHANGELOG.md"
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

    def test_fails_when_version_missing_from_changelog(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "CHANGELOG.md"
            p.write_text("## [0.1.0]\n- Initial release\n", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                verify_artifacts.extract_release_notes("9.9.9", "", p)


if __name__ == "__main__":
    unittest.main()

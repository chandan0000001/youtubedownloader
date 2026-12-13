"""Cross-step toolchain contracts; actual host/link tests run on Windows CI."""
from pathlib import Path
import re
import unittest

import route_pipeline

ROOT = Path(__file__).resolve().parents[2]
CONTEXT = r". .\.circleci\scripts\windows_rust_context.ps1"


def missing_windows_rust_context(config):
    jobs = config.split("\njobs:\n", 1)[1]
    parts = re.split(r"(?m)^  ([a-z][a-z0-9-]*):\n", jobs)
    missing = []
    for name, body in zip(parts[1::2], parts[2::2]):
        if "shell: powershell.exe" not in body:
            continue
        for step in body.split("      - run:\n")[1:]:
            command = step.split("command: |\n", 1)[-1]
            rust = re.search(r"(?m)^\s*cargo (?:build|test|check|clean)\b", command)
            if not rust:
                continue
            before = command[:rust.start()].splitlines()
            if not any(line.strip() == CONTEXT for line in before):
                title = re.search(r"name: ([^\n]+)", step)
                missing.append((name, title.group(1) if title else "unnamed"))
    return missing


class WindowsCiContextTests(unittest.TestCase):
    def test_every_windows_rust_step_selects_its_own_native_context(self):
        config = (ROOT / ".circleci/continue_config.yml").read_text()
        self.assertEqual(missing_windows_rust_context(config), [])

    def test_missing_context_in_post_fixture_release_step_is_rejected(self):
        config = (ROOT / ".circleci/continue_config.yml").read_text()
        prefix, fixture = config.split("name: Verify Windows installer fixtures\n", 1)
        broken = prefix + "name: Verify Windows installer fixtures\n" + fixture.replace(CONTEXT, "# context omitted", 1)
        self.assertEqual(missing_windows_rust_context(broken), [("build-windows", "Verify Windows installer fixtures")])

    def test_ci_powershell_context_changes_require_native_windows_validation(self):
        for path in [".circleci/scripts/windows_rust_context.ps1", ".circleci/scripts/test_windows_rust_context.ps1", ".circleci/scripts/test_windows_installers.ps1"]:
            flags, _ = route_pipeline.compute_routing("feature/unified-application-lifecycle", "", "abc", False, False, [path])
            self.assertTrue(flags["run_windows_compat"], path)
            self.assertFalse(flags["run_ci_and_release"], path)
            (ROOT / path).read_bytes().decode("ascii")


if __name__ == "__main__":
    unittest.main()

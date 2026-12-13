"""Installer regressions use disposable homes and mocked network/package execution."""
import hashlib
import json
from pathlib import Path
import tempfile
import types
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SOURCE = (ROOT / "install.sh").read_text().split('<<\'PY\'\n', 1)[1].split('\nPY\n', 1)[0]
INSTALLER = types.ModuleType("installer_under_test")
exec(compile(SOURCE, "install.sh embedded installer", "exec"), INSTALLER.__dict__)
i = INSTALLER


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.asset = "protube-linux-x86_64"
        self.payload = b"disposable binary fixture"
        self.sha = hashlib.sha256(self.payload).hexdigest()
        self.commit = "a" * 40
        self.manifest = dict(schema_version=1, version="0.1.6", commit_sha=self.commit,
                             assets={self.asset: dict(sha256=self.sha, size_bytes=len(self.payload))})
        self.sums = self.sha + "  " + self.asset

    def test_windows_scripts_are_compatible_with_powershell_51_decoding(self):
        for name in ["install.ps1", "build.ps1", "uninstall.ps1", ".circleci/scripts/test_windows_installers.ps1"]:
            (ROOT / name).read_bytes().decode("ascii")

    def test_checksum_and_metadata(self):
        self.assertEqual(i.verify(self.payload, self.manifest, self.sums, self.asset, "0.1.6"), self.commit)
        sha256_commit = {**self.manifest, "commit_sha": "b" * 64}
        self.assertEqual(i.verify(self.payload, sha256_commit, self.sums, self.asset, "0.1.6"), "b" * 64)
        for payload, sums in [(b"corrupt", self.sums), (self.payload, ""), (self.payload, self.sums + "\n" + self.sums)]:
            with self.assertRaises(ValueError):
                i.verify(payload, self.manifest, sums, self.asset, "0.1.6")
        for field, value in [("version", "0.1.5"), ("commit_sha", "invalid"), ("schema_version", 99)]:
            data = {**self.manifest, field: value}
            with self.assertRaises(ValueError):
                i.verify(self.payload, data, self.sums, self.asset, "0.1.6")

    def test_dependency_setup_cases(self):
        with patch.object(i, "requirements", return_value=[]), patch.object(i, "run") as run:
            i.setup(Path("fixture"), "auto")
            run.assert_not_called()
        for missing in [["ffprobe"], ["yt-dlp", "ffmpeg", "ffprobe", "deno", "yt-dlp-ejs"], ["gallery-dl"]]:
            with patch.object(i, "requirements", side_effect=[missing, [], []]), patch.object(i.shutil, "which", return_value="/mock/pacman"), patch.object(i, "run") as run:
                i.setup(Path("fixture"), "auto")
                self.assertEqual(run.call_count, 1)
                args = run.call_args.args[0]
                if "gallery-dl" in missing:
                    self.assertIn("gallery-dl", args)
                    self.assertEqual(args.count("ffmpeg"), 0)
                else:
                    self.assertEqual(args.count("ffmpeg"), 1)
        with patch.object(i, "requirements", return_value=["deno"]), patch.object(i.shutil, "which", return_value=None):
            with self.assertRaises(RuntimeError):
                i.setup(Path("fixture"), "auto")

    def test_cancel_manual_and_incompatible(self):
        with patch.object(i, "requirements", return_value=["deno"]), patch("builtins.input", return_value="q"):
            with self.assertRaises(RuntimeError):
                i.setup(Path("fixture"), "interactive")
        with patch.object(i, "requirements", side_effect=[["deno"], []]), patch("builtins.input", side_effect=["2", ""]), patch.object(i, "run") as run:
            i.setup(Path("fixture"), "interactive")
            run.assert_not_called()
        with patch.object(i, "requirements", return_value=["deno"]), patch.object(i.shutil, "which", return_value="/mock/pacman"), patch.object(i, "run"):
            with self.assertRaises(RuntimeError):
                i.setup(Path("fixture"), "auto")

    def test_private_download_and_install_repeated(self):
        assets = [{"name": n, "browser_download_url": "https://fixture/" + n}
                  for n in [self.asset, "SHA256SUMS.txt", "release-manifest.json"]]
        release = dict(tag_name="v0.1.6", assets=assets)
        def fetch(url):
            if "/releases/" in url:
                return json.dumps(release).encode()
            return {self.asset: self.payload, "SHA256SUMS.txt": self.sums.encode(),
                    "release-manifest.json": json.dumps(self.manifest).encode()}[url.rsplit("/", 1)[-1]]
        with tempfile.TemporaryDirectory() as home, patch.object(i.Path, "home", return_value=Path(home)), patch.object(i, "fetch", side_effect=fetch), patch.object(i.platform, "system", return_value="Linux"), patch.object(i.platform, "machine", return_value="x86_64"), patch.object(i, "requirements", return_value=[]), patch.object(i.subprocess, "check_output", return_value="ProTube v0.1.6 (aaaaaaaaaaaa)"), patch.object(i.sys, "argv", ["install.sh"]):
            i.main()
            i.main()
            target = Path(home) / ".local/bin/protube"
            self.assertEqual(target.read_bytes(), self.payload)
            with patch.object(i.os, "replace", side_effect=PermissionError("denied")):
                with self.assertRaises(PermissionError):
                    i.main()
            self.assertEqual(target.read_bytes(), self.payload)
            with patch.object(i, "fetch", side_effect=OSError("network unavailable")):
                with self.assertRaises(OSError):
                    i.main()
            self.assertEqual(target.read_bytes(), self.payload)
            with patch.object(i.platform, "machine", return_value="aarch64"):
                with self.assertRaises(RuntimeError):
                    i.main()

    def test_uninstall_preserves_shared_and_user_data(self):
        with tempfile.TemporaryDirectory() as home:
            home = Path(home)
            bindir = home / ".local/bin"
            bindir.mkdir(parents=True)
            for name in ["protube", "ffmpeg", "ffprobe", "yt-dlp", "deno", "gallery-dl", "python", "cargo", "rustc", "node", "npm", "git", "cmake"]:
                (bindir / name).write_text("fixture")
            executable = bindir / "protube"
            executable.write_text("#!/bin/sh\ncase \"$1\" in --build-info) echo 'ProTube v0.1.6 (fixture)'; echo 'Repository: https://github.com/chandan0000001/youtubedownloader' ;; --help) echo 'legacy help' ;; esac\n")
            executable.chmod(0o700)
            data = home / "Downloads/media"
            data.parent.mkdir()
            data.write_text("preserve")
            config = home / ".config/protube/history"
            config.parent.mkdir(parents=True)
            config.write_text("preserve")
            # The legacy remover requires real terminal consent; use a disposable PTY.
            import pty, os, select, time
            for _ in range(2):
                pid, fd = pty.fork()
                if pid == 0:
                    os.execvpe("bash", ["bash", str(ROOT / "uninstall.sh")], {**i.os.environ,"HOME":str(home)})
                deadline=time.monotonic()+10
                status=None
                while time.monotonic()<deadline:
                    ready,_,_=select.select([fd],[],[],0.1)
                    if ready:
                        try:
                            output=os.read(fd,4096)
                            if b"[y/N]" in output: os.write(fd,b"y\n")
                        except OSError: pass
                    waited,status=os.waitpid(pid,os.WNOHANG)
                    if waited: break
                else:
                    os.kill(pid,9);os.waitpid(pid,0);self.fail("Legacy uninstall confirmation exceeded 10 seconds")
                os.close(fd)
                self.assertEqual(os.waitstatus_to_exitcode(status),0)
            self.assertFalse((bindir / "protube").exists())
            self.assertTrue(all((bindir / name).exists() for name in ["ffmpeg", "ffprobe", "yt-dlp", "deno", "gallery-dl", "python", "cargo", "rustc", "node", "npm", "git", "cmake"]))
            self.assertTrue(data.exists() and config.exists())


if __name__ == "__main__":
    unittest.main()

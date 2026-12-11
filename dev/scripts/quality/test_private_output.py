"""Focused migration output fences; no application, device or personal inputs."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
from private_output import ROOT, private_output


class PrivateOutputTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.output_root = Path(tempfile.mkdtemp(prefix="migration-output-controls-", dir=ROOT / "local-private/verification"))
        cls.shell = shutil.which("pwsh") or shutil.which("powershell")
        if not cls.shell:
            raise RuntimeError("PowerShell is required for these Windows output controls")

    def ps(self, body, **values):
        env = os.environ.copy()
        env.update({"KOUPHONIC_TEST_" + k: str(v) for k, v in values.items()})
        env["KOUPHONIC_TEST_HELPER"] = str(SCRIPTS / "private-output.ps1")
        return subprocess.run([self.shell, "-NoProfile", "-NonInteractive", "-Command", body], env=env, capture_output=True, text=True)

    def stage(self, exe, receipt):
        return subprocess.run([sys.executable, "-B", str(SCRIPTS / "stage-matched-runtime.py"), "--executable", str(exe), "--receipt", str(receipt)], capture_output=True, text=True)

    def test_plain_fresh_unicode_path(self):
        path = self.output_root / "Unicode-音楽 space" / "receipt.json"
        self.assertEqual(private_output(path, area="verification", fresh=True), path)
        result = self.ps(". $env:KOUPHONIC_TEST_HELPER; Get-KouphonicPrivateOutput -Path $env:KOUPHONIC_TEST_PATH -Area verification -Fresh", PATH=path)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(path.exists())

    def test_rejects_preserved_external_root_and_windows_aliases(self):
        paths = [ROOT / "local-private/preserved/new.json", ROOT / "dev/target/new.json", ROOT / "local-private/verification", self.output_root / "CON.txt", self.output_root / "trailing.", self.output_root / "data:stream"]
        for path in paths:
            with self.subTest(path=str(path)):
                with self.assertRaises(ValueError):
                    private_output(path, area="verification")
                result = self.ps("$ErrorActionPreference='Stop'; . $env:KOUPHONIC_TEST_HELPER; Get-KouphonicPrivateOutput -Path $env:KOUPHONIC_TEST_PATH -Area verification", PATH=path)
                self.assertNotEqual(result.returncode, 0, result.stdout)

    def test_existing_output_is_preserved(self):
        path = self.output_root / "existing.json"
        path.write_bytes(b"retained-output")
        with self.assertRaises(ValueError):
            private_output(path, area="verification", fresh=True)
        result = self.ps("$ErrorActionPreference='Stop'; . $env:KOUPHONIC_TEST_HELPER; Get-KouphonicPrivateOutput -Path $env:KOUPHONIC_TEST_PATH -Area verification -Fresh", PATH=path)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(path.read_bytes(), b"retained-output")

    def test_junction_is_refused_before_write(self):
        sink = self.output_root / "retained-input"
        sink.mkdir()
        sentinel = sink / "sentinel"
        sentinel.write_bytes(b"unchanged")
        link = self.output_root / "linked-output"
        result = self.ps("New-Item -ItemType Junction -Path $env:KOUPHONIC_TEST_LINK -Target $env:KOUPHONIC_TEST_SINK | Out-Null", LINK=link, SINK=sink)
        self.assertEqual(result.returncode, 0, result.stderr)
        try:
            with self.assertRaisesRegex(ValueError, "Reparse"):
                private_output(link / "new.json", area="verification", fresh=True)
            result = self.ps("$ErrorActionPreference='Stop'; . $env:KOUPHONIC_TEST_HELPER; Get-KouphonicPrivateOutput -Path $env:KOUPHONIC_TEST_PATH -Area verification -Fresh", PATH=link / "new.json")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Reparse", result.stderr)
            # Test the real staging entry point rather than only its helper.
            exe = self.output_root / "junction-stage.exe"
            exe.write_bytes(b"not-executed")
            result = self.stage(exe, link / "new.json")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Reparse", result.stderr)
            self.assertEqual(sorted(p.name for p in sink.iterdir()), ["sentinel"])
            self.assertEqual(sentinel.read_bytes(), b"unchanged")
        finally:
            if link.is_junction():
                os.rmdir(link)  # Remove only our junction, never the retained input.

    def test_staging_refuses_preserved_receipt_and_executable(self):
        exe = self.output_root / "receipt-stage.exe"
        exe.write_bytes(b"not-executed")
        result = self.stage(exe, ROOT / "local-private/preserved/forbidden-new-receipt.json")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("active local-private", result.stderr)
        self.assertFalse((self.output_root / "native").exists())
        result = self.stage(ROOT / "local-private/preserved/forbidden.exe", self.output_root / "forbidden-receipt.json")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.output_root / "forbidden-receipt.json").exists())

    def test_staging_preserves_incompatible_native_image(self):
        base = self.output_root / "incompatible"
        base.mkdir()
        exe = base / "probe.exe"
        exe.write_bytes(b"not-executed")
        graph = json.loads((ROOT / "native/optional-ffmpeg/host/src/source-set.json").read_text())
        native = base / "native/ffmpeg"
        native.mkdir(parents=True)
        first = native / graph["nodes"][0]["name"]
        first.write_bytes(b"incompatible-original")
        result = self.stage(exe, base / "receipt.json")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Preserving incompatible", result.stderr)
        self.assertEqual(first.read_bytes(), b"incompatible-original")
        self.assertFalse((base / "receipt.json").exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)

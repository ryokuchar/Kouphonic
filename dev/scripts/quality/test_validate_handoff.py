"""Tiny synthetic fixtures only; no application or historical helper execution."""

import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import validate_handoff as contract


class HandoffTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kouphonic-handoff-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.expected = {"status": "passed", "qualifications": [],
                         "check_ids": ["contents"]}
        self.packet = self.result("proof", "packet")
        self.write("source.txt", b"synthetic source\n")
        self.write("report.txt", b"scoped synthetic report\n")
        self.write_json("packet.json", self.packet)
        self.manifest = {"schema": 1, "campaign": "future-campaign", "attempt": "new-01",
                         "files": [self.file("source", "source", "source.txt"),
                                   self.file("report", "deliverable", "report.txt"),
                                   self.file("proof", "packet", "packet.json")],
                         "packet_expectations": [{"file_id": "proof", "expect": copy.deepcopy(self.expected)}]}
        self.receipt = self.result("receipt", "receipt")
        self.reseal()

    def result(self, record_id, kind):
        return {"schema": 1, "kind": kind, "campaign": "future-campaign", "attempt": "new-01",
                "id": record_id, "status": "passed", "exit_code": 0,
                "checks": [{"id": "contents", "passed": True}],
                "failures": {name: [] for name in contract.FAILURE_FIELDS}, "qualifications": []}

    def write(self, path, raw):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(raw)

    def write_json(self, path, value):
        self.write(path, json.dumps(value, ensure_ascii=True).encode("utf-8"))

    def file(self, record_id, role, path):
        raw = (self.root / path).read_bytes()
        return {"id": record_id, "role": role, "path": path,
                "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}

    def reseal(self):
        # A contradictory producer can be perfectly hash-consistent.
        self.receipt["files"] = copy.deepcopy(self.manifest["files"])
        self.write_json("receipt.json", self.receipt)
        receipt_file = self.file("receipt", "deliverable", "receipt.json")
        self.manifest["receipt"] = {k: receipt_file[k] for k in ("path", "sha256", "bytes")}
        self.manifest["receipt"]["expect"] = copy.deepcopy(self.expected)
        self.seal_manifest()

    def seal_manifest(self):
        self.write_json("manifest.json", self.manifest)
        self.pin = hashlib.sha256((self.root / "manifest.json").read_bytes()).hexdigest()

    def seal_packet(self):
        self.write_json("packet.json", self.packet)
        self.manifest["files"][2] = self.file("proof", "packet", "packet.json")
        self.reseal()

    def validate(self, **changes):
        args = dict(root=self.root, manifest_path="manifest.json", manifest_sha256=self.pin,
                    campaign="future-campaign", attempt="new-01", producer_exit_code=0)
        args.update(changes)
        return contract.validate(**args)

    def reject(self, **changes):
        result = self.validate(**changes)
        self.assertFalse(result["admitted"], result)
        self.assertEqual(result["outcome"], "HANDOFF_CHECK_FAILED")
        self.assertTrue(result["errors"])
        self.assertEqual(result["verified_files"], [])
        return result

    def cli(self, exit_code="0"):
        process = subprocess.run([sys.executable, "-B", str(Path(contract.__file__).absolute()),
                                  "--root", str(self.root), "--manifest", "manifest.json",
                                  "--manifest-sha256", self.pin, "--campaign", "future-campaign",
                                  "--attempt", "new-01", "--producer-exit-code", exit_code],
                                 capture_output=True, text=True, check=False)
        self.assertEqual(process.stderr, "")
        return process.returncode, json.loads(process.stdout)

    def test_valid_exact_inventory_and_cli(self):
        result = self.validate()
        self.assertTrue(result["admitted"], result)
        self.assertEqual(len(result["verified_files"]), 3)
        self.assertEqual(result["outcome"], "HANDOFF_ADMITTED")
        code, observed = self.cli()
        self.assertEqual(code, 0)
        self.assertEqual(observed, result)

    def test_valid_qualified_preserves_scoped_not_pass(self):
        qualification = {"id": "old-symbol", "scope": "one historical debug-symbol artifact",
                         "disposition": "NOT PASS", "reason": "retained discrepancy; outside new source scope"}
        self.packet.update(status="qualified", qualifications=[qualification])
        self.manifest["packet_expectations"][0]["expect"].update(
            status="qualified", qualifications=[qualification])
        self.seal_packet()
        result = self.validate()
        self.assertTrue(result["admitted"], result)
        self.assertEqual(result["outcome"], "HANDOFF_ADMITTED_QUALIFIED")
        self.assertEqual(result["qualifications"], [{"record_id": "proof", **qualification}])

    def test_missing_source_deliverable_receipt_packet(self):
        for name in ("source.txt", "report.txt", "receipt.json", "packet.json"):
            with self.subTest(name=name):
                target = self.root / name
                raw = target.read_bytes()
                target.unlink()
                self.reject()
                target.write_bytes(raw)

    def test_same_size_hash_drift(self):
        self.write("source.txt", b"synthetic sourcE\n")
        self.assertIn("SHA-256 drift", self.reject()["errors"][0])

    def test_manifest_pin_and_external_identities(self):
        self.reject(manifest_sha256="0" * 64)
        self.reject(campaign="other")
        self.reject(attempt="old-01")
        self.receipt["attempt"] = "old-01"
        self.reseal()
        self.reject()
        self.receipt["attempt"] = "new-01"
        self.packet["campaign"] = "other"
        self.seal_packet()
        self.reject()

    def test_failed_incomplete_unknown_packet_cannot_be_overridden(self):
        for status in ("failed", "incomplete", "HOLD", "unknown", None):
            with self.subTest(status=status):
                self.packet["status"] = status
                self.seal_packet()
                self.reject()

    def test_nonzero_unknown_and_malformed_exits(self):
        for record in (self.packet, self.receipt):
            for value in (1, -1, None, "0", "unknown", False, True, 0.0, [], {}):
                with self.subTest(kind=record["kind"], value=value):
                    record["exit_code"] = value
                    self.seal_packet()
                    self.reject()
            record["exit_code"] = 0

    def test_observed_failure_exit_overrides_optimistic_written_receipt(self):
        for value in (1, None, "0", False, 0.0):
            with self.subTest(value=value):
                self.reject(producer_exit_code=value)
        for value in ("1", "unknown", "null", "0.0", "00", "false"):
            with self.subTest(cli=value):
                code, result = self.cli(value)
                self.assertEqual(code, 1)
                self.assertFalse(result["admitted"])

    def test_every_retained_failure_and_combination_is_terminal(self):
        for record in (self.packet, self.receipt):
            for mask in range(1, 1 << len(contract.FAILURE_FIELDS)):
                with self.subTest(kind=record["kind"], mask=mask):
                    record["failures"] = {name: ["retained initial error"] if mask & (1 << index) else []
                                          for index, name in enumerate(contract.FAILURE_FIELDS)}
                    self.seal_packet()
                    self.reject()
            record["failures"] = {name: [] for name in contract.FAILURE_FIELDS}

    def test_receipt_failed_status_despite_zero_exit(self):
        self.receipt["status"] = "failed"
        self.reseal()
        self.reject()

    def test_checks_require_unique_exact_true_set(self):
        for checks in ([], [{"id": "typo", "passed": True}],
                       [{"id": "contents", "passed": False}],
                       [{"id": "contents", "passed": 1}],
                       [{"id": "contents", "passed": True}] * 2):
            with self.subTest(checks=checks):
                self.packet["checks"] = checks
                self.seal_packet()
                self.reject()

    def test_duplicate_file_ids_and_case_paths(self):
        original = copy.deepcopy(self.manifest)
        for record in (copy.deepcopy(original["files"][0]),
                       {**original["files"][0], "id": "alias", "path": "SOURCE.txt"}):
            with self.subTest(record=record):
                self.manifest = copy.deepcopy(original)
                self.manifest["files"].append(record)
                self.reseal()
                self.reject()

    def test_receipt_identity_is_reserved(self):
        self.manifest["files"][2]["id"] = "receipt"
        self.manifest["packet_expectations"][0]["file_id"] = "receipt"
        self.reseal()
        self.reject()

    def test_modeled_hardlink_alias_rejected(self):
        self.write("alias.txt", (self.root / "source.txt").read_bytes())
        self.manifest["files"].append(self.file("alias", "source", "alias.txt"))
        self.reseal()
        original = contract.no_reparse
        def aliased_stat(path):
            # Sandbox denies actual hard-link creation; model returned file identity.
            return original(self.root / "source.txt" if path.name == "alias.txt" else path)
        with patch.object(contract, "no_reparse", side_effect=aliased_stat):
            self.assertIn("physical file", self.reject()["errors"][0])

    def test_modeled_symlink_and_reparse_rejected(self):
        from types import SimpleNamespace
        import stat
        for mode, attributes in ((stat.S_IFLNK, 0), (stat.S_IFREG, 0x400)):
            with self.subTest(mode=mode, attributes=attributes):
                with patch.object(Path, "lstat", return_value=SimpleNamespace(
                        st_mode=mode, st_file_attributes=attributes)):
                    self.assertIn("symlink/reparse", self.reject()["errors"][0])

    def test_aggregate_limit_and_changed_during_read(self):
        with patch.object(contract, "MAX_TOTAL_BYTES", 8):
            self.assertIn("aggregate byte limit", self.reject()["errors"][0])
        original = contract.os.fstat
        calls = 0
        def drifted_stat(descriptor):
            nonlocal calls
            calls += 1
            result = original(descriptor)
            if calls == 2:
                from types import SimpleNamespace
                return SimpleNamespace(st_dev=result.st_dev, st_ino=result.st_ino,
                                       st_size=result.st_size, st_mtime_ns=result.st_mtime_ns + 1)
            return result
        with patch.object(contract.os, "fstat", side_effect=drifted_stat):
            self.assertIn("changed during read", self.reject()["errors"][0])

    def test_no_arbitrary_traversal_or_windows_ambiguity(self):
        for path in ("../outside", "/source.txt", "C:/source.txt", "a\\source.txt",
                     "a//b", "./source.txt", "source.txt.", "source.txt ", "NUL.txt",
                     "com¹.txt", "source.txt:stream", "a/*", "a/\x00b"):
            with self.subTest(path=path):
                self.manifest["files"][0]["path"] = path
                self.reseal()
                self.reject()

    def test_unicode_paths_and_tags_remain_intact(self):
        name = "音楽/試験.txt"
        self.write(name, "Unicode metadata: 曲名\n".encode("utf-8"))
        self.manifest["files"][0] = self.file("source", "source", name)
        self.reseal()
        self.assertTrue(self.validate()["admitted"])

    def test_required_inventory_and_packet_membership(self):
        original = copy.deepcopy(self.manifest)
        for change in ("empty", "no-source", "no-deliverable", "no-packet", "orphan", "duplicate"):
            with self.subTest(change=change):
                self.manifest = copy.deepcopy(original)
                if change == "empty":
                    self.manifest["files"] = []
                elif change.startswith("no-"):
                    role = change[3:]
                    self.manifest["files"] = [r for r in self.manifest["files"] if r["role"] != role]
                elif change == "orphan":
                    self.manifest["packet_expectations"][0]["file_id"] = "orphan"
                else:
                    self.manifest["packet_expectations"] *= 2
                self.reseal()
                self.reject()

    def test_receipt_inventory_not_merely_cardinality(self):
        self.receipt["files"][0]["id"] = "orphan"
        self.write_json("receipt.json", self.receipt)
        descriptor = self.file("receipt", "deliverable", "receipt.json")
        self.manifest["receipt"].update({k: descriptor[k] for k in ("bytes", "sha256")})
        self.seal_manifest()
        self.reject()

    def test_receipt_inventory_rejects_equal_valued_wrong_numeric_type(self):
        self.receipt["files"][0]["bytes"] = float(self.receipt["files"][0]["bytes"])
        self.write_json("receipt.json", self.receipt)
        descriptor = self.file("receipt", "deliverable", "receipt.json")
        self.manifest["receipt"].update({k: descriptor[k] for k in ("bytes", "sha256")})
        self.seal_manifest()
        self.reject()

    def test_malformed_numeric_bytes_and_schema(self):
        for value in (None, False, "17", 17.0, -1, contract.MAX_FILE_BYTES + 1):
            with self.subTest(value=value):
                self.manifest["files"][0]["bytes"] = value
                self.reseal()
                self.reject()
        self.manifest["schema"] = True
        self.seal_manifest()
        self.reject()

    def test_nonstandard_json_duplicates_and_depth(self):
        for raw in (b'{"schema":1,"schema":1}', b'{"exit":NaN}', b'{"exit":Infinity}',
                    b'[' * 33 + b']' * 33, b'{"broken":', b'\xff'):
            with self.subTest(raw=raw[:40]):
                self.write("manifest.json", raw)
                pin = hashlib.sha256(raw).hexdigest()
                self.reject(manifest_sha256=pin)

    def test_limits_before_materialization(self):
        self.write("manifest.json", b" " * (contract.MAX_JSON + 1))
        self.reject(manifest_sha256=hashlib.sha256((self.root / "manifest.json").read_bytes()).hexdigest())
        self.manifest["files"] *= 44
        self.reseal()
        self.reject()

    def test_unknown_fields_and_missing_failure_dimensions(self):
        self.packet["command"] = "must never execute"
        self.seal_packet()
        self.reject()
        del self.packet["command"]
        del self.packet["failures"]["initial_mismatches"]
        self.seal_packet()
        self.reject()

    def test_qualification_cannot_be_silently_added_or_removed(self):
        self.packet["qualifications"] = [{"id": "q", "scope": "synthetic scope",
                                           "disposition": "deferred", "reason": "untested"}]
        self.seal_packet()
        self.reject()

    def test_stale_saved_success_never_reused_after_failure(self):
        code, old_result = self.cli()
        self.assertEqual(code, 0)
        self.write_json("previous-success.json", old_result)
        previous = (self.root / "previous-success.json").read_bytes()
        (self.root / "packet.json").unlink()
        code, fresh_result = self.cli()
        self.assertEqual(code, 1)
        self.assertFalse(fresh_result["admitted"])
        self.assertEqual(fresh_result["outcome"], "HANDOFF_CHECK_FAILED")
        self.assertEqual((self.root / "previous-success.json").read_bytes(), previous)


if __name__ == "__main__":
    unittest.main()

"""Read-only admission of the bounded v1 future-handoff contract (see docs)."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys

MAX_JSON = 1024 * 1024
MAX_FILES = 128
MAX_FILE_BYTES = 512 * 1024 * 1024
MAX_TOTAL_BYTES = 1024 * 1024 * 1024
MAX_ITEMS = 128
FAILURE_FIELDS = (
    "initial_mismatches", "input_mismatches", "source_errors", "prior_drift",
    "broken_links",
)
IDENTIFIER = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,95}\Z")
HASH = re.compile(r"[0-9a-f]{64}\Z")
RESERVED = re.compile(r"(?:CON|PRN|AUX|NUL|CLOCK\$|CONIN\$|CONOUT\$|"
                      r"COM[1-9¹²³]|LPT[1-9¹²³])(?:\.|$)", re.IGNORECASE)


class Rejected(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise Rejected(message)


def fields(value, names, where):
    require(type(value) is dict and set(value) == set(names),
            f"{where}: missing or unknown fields")


def identifier(value):
    require(type(value) is str and IDENTIFIER.fullmatch(value) is not None,
            "invalid identifier")
    return value


def bounded_text(value):
    require(type(value) is str and bool(value.strip())
            and len(value.encode("utf-8")) <= 1024, "invalid bounded text")


def items(value, nonempty=False):
    require(type(value) is list and len(value) <= MAX_ITEMS
            and (not nonempty or bool(value)), "invalid bounded array")
    return value


def digest(value):
    require(type(value) is str and HASH.fullmatch(value) is not None,
            "SHA-256 must be 64 lowercase hex digits")
    return value


def path_parts(value):
    bounded_text(value)
    parts = value.split("/")
    require(all(part and part not in (".", "..")
                and not part.endswith((" ", "."))
                and not RESERVED.match(part)
                and not any(ord(c) < 32 or c in '\\:<>"|?*' for c in part)
                for part in parts), "unsafe or ambiguous relative path")
    return parts


def no_reparse(path):
    info = path.lstat()
    require(not stat.S_ISLNK(info.st_mode)
            and not (getattr(info, "st_file_attributes", 0) & 0x400),
            "symlink/reparse path rejected")
    return info


class Files:
    """Explicit paths only; no directory enumeration or recursive expansion."""

    def __init__(self, root):
        self.root = Path(root).absolute()
        for component in (*reversed(self.root.parents), self.root):
            require(stat.S_ISDIR(no_reparse(component).st_mode),
                    "root ancestor is not a directory")
        self.names = set()
        self.identities = set()
        self.total = 0

    def read(self, name, expected_hash=None, expected_bytes=None, json_file=False):
        parts = path_parts(name)
        folded = name.casefold()
        require(folded not in self.names, "duplicate/aliased path")
        self.names.add(folded)
        path = self.root
        for part in parts:
            path = path / part
            info = no_reparse(path)
        require(stat.S_ISREG(info.st_mode), "declared input is not a regular file")
        identity = (info.st_dev, info.st_ino)
        require(identity not in self.identities, "duplicate physical file identity")
        self.identities.add(identity)
        limit = MAX_JSON if json_file else MAX_FILE_BYTES
        require(info.st_size <= limit, "input exceeds byte limit")
        if expected_bytes is not None:
            require(info.st_size == expected_bytes, "file byte count drift")
        self.total += info.st_size
        require(self.total <= MAX_TOTAL_BYTES, "aggregate byte limit exceeded")
        hasher = hashlib.sha256()
        captured = bytearray() if json_file else None
        count = 0
        with path.open("rb") as stream:
            opened = os.fstat(stream.fileno())
            require((opened.st_dev, opened.st_ino) == identity,
                    "file identity changed before read")
            while True:
                chunk = stream.read(min(65536, limit + 1 - count))
                if not chunk:
                    break
                count += len(chunk)
                require(count <= limit, "input grew beyond byte limit")
                hasher.update(chunk)
                if captured is not None:
                    captured.extend(chunk)
            final = os.fstat(stream.fileno())
        after = no_reparse(path)
        signature = lambda s: (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns)
        require(signature(info) == signature(opened) == signature(final)
                == signature(after) and count == info.st_size,
                "input changed during read")
        actual_hash = hasher.hexdigest()
        if expected_hash is not None:
            require(actual_hash == expected_hash, "file SHA-256 drift")
        return bytes(captured) if captured is not None else None


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate JSON key")
        result[key] = value
    return result


def parse_json(raw):
    # Bound nesting before json.loads, including malformed/deep input.
    depth = 0
    quoted = escaped = False
    for char in raw.decode("utf-8"):
        if quoted:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                quoted = False
        elif char == '"':
            quoted = True
        elif char in "[{":
            depth += 1
            require(depth <= 32, "JSON nesting limit exceeded")
        elif char in "]}":
            depth -= 1
    def reject_constant(value):
        raise Rejected("non-finite JSON numeric constant")
    return json.loads(raw, object_pairs_hook=unique_object,
                      parse_constant=reject_constant)


def qualifications(value):
    seen = set()
    for row in items(value):
        fields(row, ("id", "scope", "disposition", "reason"), "qualification")
        key = identifier(row["id"])
        require(key not in seen, "duplicate qualification")
        seen.add(key)
        for name in ("scope", "disposition", "reason"):
            bounded_text(row[name])


def expectation(value):
    fields(value, ("status", "qualifications", "check_ids"), "expectation")
    require(value["status"] in ("passed", "qualified"), "invalid expected status")
    qualifications(value["qualifications"])
    require(bool(value["qualifications"]) == (value["status"] == "qualified"),
            "status/qualification contradiction")
    ids = [identifier(x) for x in items(value["check_ids"], nonempty=True)]
    require(len(set(ids)) == len(ids), "duplicate expected check")


def file_record(row):
    fields(row, ("id", "role", "path", "sha256", "bytes"), "file record")
    identifier(row["id"])
    require(row["role"] in ("source", "deliverable", "packet"), "unknown file role")
    path_parts(row["path"])
    digest(row["sha256"])
    require(type(row["bytes"]) is int and 0 <= row["bytes"] <= MAX_FILE_BYTES,
            "invalid file byte count")


def result_record(value, expected, campaign, attempt, record_id, kind):
    names = ("schema", "kind", "campaign", "attempt", "id", "status",
             "exit_code", "checks", "failures", "qualifications")
    fields(value, (*names, "files") if kind == "receipt" else names, kind)
    require(type(value["schema"]) is int and value["schema"] == 1,
            "unsupported record schema")
    require(value["kind"] == kind and value["campaign"] == campaign
            and value["attempt"] == attempt and value["id"] == record_id,
            "record identity mismatch")
    # Validate every failure dimension even when the producer printed success.
    fields(value["failures"], FAILURE_FIELDS, "failures")
    for name in FAILURE_FIELDS:
        for message in items(value["failures"][name]):
            bounded_text(message)
        require(not value["failures"][name], f"retained failure: {name}")
    require(type(value["exit_code"]) is int and value["exit_code"] == 0,
            "nonzero, malformed or unknown exit code")
    require(value["status"] == expected["status"], "failed/incomplete/unknown status")
    qualifications(value["qualifications"])
    require(value["qualifications"] == expected["qualifications"],
            "qualification binding mismatch")
    checks = {}
    for row in items(value["checks"], nonempty=True):
        fields(row, ("id", "passed"), "check")
        key = identifier(row["id"])
        require(key not in checks, "duplicate check identity")
        require(type(row["passed"]) is bool and row["passed"], "failed/unknown check")
        checks[key] = True
    require(set(checks) == set(expected["check_ids"]), "required check set mismatch")


def validate(root, manifest_path, manifest_sha256, campaign, attempt, producer_exit_code):
    """Return one fresh result; exit must be derived solely from admitted."""
    output = {"schema": 1, "campaign": campaign, "attempt": attempt,
              "manifest_sha256": manifest_sha256, "admitted": False,
              "producer_exit_code": producer_exit_code if type(producer_exit_code) is int else None,
              "outcome": "HANDOFF_CHECK_FAILED", "errors": [],
              "verified_files": [], "qualifications": []}
    try:
        identifier(campaign)
        identifier(attempt)
        digest(manifest_sha256)
        require(type(producer_exit_code) is int and producer_exit_code == 0,
                "caller-observed producer exit is nonzero, malformed or unknown")
        files = Files(root)
        manifest = parse_json(files.read(manifest_path, manifest_sha256, json_file=True))
        fields(manifest, ("schema", "campaign", "attempt", "receipt", "files",
                          "packet_expectations"), "manifest")
        require(type(manifest["schema"]) is int and manifest["schema"] == 1,
                "unsupported manifest schema")
        require(manifest["campaign"] == campaign and manifest["attempt"] == attempt,
                "manifest identity mismatch")
        records = items(manifest["files"], nonempty=True)
        require(len(records) <= MAX_FILES, "file count limit exceeded")
        by_id = {}
        for row in records:
            file_record(row)
            require(row["id"] != "receipt", "receipt is a reserved record identity")
            require(row["id"] not in by_id, "duplicate file identity")
            by_id[row["id"]] = row
        require({"source", "deliverable"} <= {r["role"] for r in records},
                "source and deliverable inputs are required")
        packet_ids = {r["id"] for r in records if r["role"] == "packet"}
        require(bool(packet_ids), "at least one packet is required")
        expectations = {}
        for row in items(manifest["packet_expectations"], nonempty=True):
            fields(row, ("file_id", "expect"), "packet expectation")
            key = identifier(row["file_id"])
            require(key not in expectations, "duplicate packet expectation")
            expectation(row["expect"])
            expectations[key] = row["expect"]
        require(set(expectations) == packet_ids, "packet expectation set mismatch")
        receipt_info = manifest["receipt"]
        fields(receipt_info, ("path", "sha256", "bytes", "expect"), "receipt descriptor")
        file_record({"id": "receipt", "role": "deliverable",
                     **{k: receipt_info[k] for k in ("path", "sha256", "bytes")}})
        expectation(receipt_info["expect"])
        receipt = parse_json(files.read(receipt_info["path"], receipt_info["sha256"],
                                        receipt_info["bytes"], json_file=True))
        result_record(receipt, receipt_info["expect"], campaign, attempt, "receipt", "receipt")
        for row in items(receipt["files"], nonempty=True):
            file_record(row)
        require(receipt["files"] == records, "receipt inventory differs from expected manifest")
        qualified = []
        for row in records:
            raw = files.read(row["path"], row["sha256"], row["bytes"],
                             json_file=row["role"] == "packet")
            if row["role"] == "packet":
                packet = parse_json(raw)
                result_record(packet, expectations[row["id"]], campaign, attempt,
                              row["id"], "packet")
                qualified.extend({"record_id": row["id"], **q}
                                 for q in packet["qualifications"])
        qualified.extend({"record_id": "receipt", **q} for q in receipt["qualifications"])
        # Publish no partial inventory or optimistic status on any rejected input.
        output.update(admitted=True, verified_files=records, qualifications=qualified,
                      outcome="HANDOFF_ADMITTED_QUALIFIED" if qualified else "HANDOFF_ADMITTED")
    except (ValueError, OSError, RecursionError, TypeError, OverflowError) as error:
        output["errors"] = [str(error)[:1024]]
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--manifest", required=True, help="canonical root-relative path")
    parser.add_argument("--manifest-sha256", required=True, help="caller-trusted pinned digest")
    parser.add_argument("--campaign", required=True)
    parser.add_argument("--attempt", required=True)
    parser.add_argument("--producer-exit-code", required=True,
                        help="caller-observed producer exit; only literal 0 admits")
    args = parser.parse_args()
    observed_exit = 0 if args.producer_exit_code == "0" else args.producer_exit_code
    result = validate(args.root, args.manifest, args.manifest_sha256, args.campaign,
                      args.attempt, observed_exit)
    print(json.dumps(result, ensure_ascii=True, allow_nan=False, sort_keys=True))
    return 0 if result["admitted"] else 1


if __name__ == "__main__":
    sys.exit(main())

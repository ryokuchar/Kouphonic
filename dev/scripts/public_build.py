"""Build and inspect public Windows images without exposing local identity values."""

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess


REPOSITORY_VARIABLE = "KOUPHONIC_PUBLIC_REPOSITORY_URL"
REPOSITORY = re.compile(r"https://github\.com/[A-Za-z0-9-]+/[A-Za-z0-9_.-]+")
RELEASE_LINK_ARGS = ("--", "-Clink-arg=/DEBUG:NONE")
CHECKOUT = Path(__file__).resolve().parents[2]
LOCAL_RESOURCE_MODES = ("SLINT_EMBED_TEXTURES", "DEP_MCU_BOARD_SUPPORT_MCU_EMBED_TEXTURES", "SLINT_LIVE_PREVIEW")
TOKEN = re.compile(
    r"(?<![A-Z0-9_-])(?:gh[pousr]_[A-Z0-9_]{24,}|github_pat_[A-Z0-9_]{35,}|"
    r"(?:AKIA|ASIA)[A-Z0-9]{16}|xox[abprs]-[A-Z0-9-]{20,}|sk-(?:proj-)?[A-Z0-9_-]{20,}|"
    r"glpat-[A-Z0-9_-]{16,}|AIza[A-Z0-9_-]{35,}|hf_[A-Z0-9]{28,}|npm_[A-Z0-9]{30,}|"
    r"pypi-[A-Z0-9_-]{40,}|-----BEGIN [A-Z ]*PRIVATE KEY-----)(?![A-Z0-9_-])",
    re.I,
)
EMAIL = re.compile(
    r"(?<![\w.+%/-])[\w][\w.+%-]{0,63}@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,32}(?![\w-])",
    re.I,
)
UNC = re.compile(
    r"(?<![\w:./%\\])\\{2,4}(?:\?\\{1,2}UNC\\{1,2})?"
    r"(?P<host>\w[\w.-]*)\\{1,2}(?P<share>[\w.$ -]+?)(?=$|[\\/\r\n\t\"' ,;])",
    re.I,
)
UNC_FIXTURE_SUFFIX = re.compile(r"\\{1,2}file\.wav(?=$|[\r\n\t\"' ,;])", re.I)


@dataclass(frozen=True)
class ScanRules:
    text: dict[str, re.Pattern[str]]
    unicode_identities: dict[str, str]
    public_emails: frozenset[str]


def public_notice_emails():
    license_dir = CHECKOUT / "assets/licenses"
    catalog = json.loads((license_dir / "catalog.json").read_text(encoding="utf-8"))
    # This upstream address is printed by libavutil's logging code.
    allowed = {"ffmpeg-devel@ffmpeg.org"}
    for digest in catalog["objects"]:
        if not re.fullmatch("[a-f0-9]{64}", digest):
            raise ValueError("Invalid notice identity")
        content = (license_dir / "text" / f"{digest}.txt").read_bytes()
        if hashlib.sha256(content).hexdigest() != digest:
            raise ValueError("Changed public notice text")
        allowed.update(match[0].casefold() for match in EMAIL.finditer(content.decode("utf-8", "replace")))
    return frozenset(allowed)


def public_repository(environment):
    value = environment.get(REPOSITORY_VARIABLE, "")
    if REPOSITORY.fullmatch(value) and value.rsplit("/", 1)[1] not in {".", ".."} and not TOKEN.search(value):
        return value
    return ""


def prepare_environment(environment):
    prepared = environment.copy()
    repository = public_repository(environment)
    if environment.get(REPOSITORY_VARIABLE) and not repository:
        print(f"Ignoring invalid {REPOSITORY_VARIABLE}.", flush=True)
    prepared[REPOSITORY_VARIABLE] = repository
    prepared["SLINT_EMBED_RESOURCES"] = "true"
    for key in ("CL", "_CL_", "LINK", "_LINK_", *LOCAL_RESOURCE_MODES):
        prepared.pop(key, None)
    return prepared


def pe_metadata(data):
    if data[:2] != b"MZ":
        raise ValueError("Missing Windows executable header")
    pe, = struct.unpack_from("<I", data, 60)
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("Missing PE header")
    optional = pe + 24
    magic, = struct.unpack_from("<H", data, optional)
    if magic not in (0x10B, 0x20B):
        raise ValueError("Unrecognized PE optional header")
    directories = optional + (112 if magic == 0x20B else 96)
    size, = struct.unpack_from("<H", data, pe + 20)
    count, = struct.unpack_from("<I", data, directories - 4)
    if count < 7 or directories + 56 > optional + size:
        raise ValueError("Incomplete PE data directories")
    certificate, certificate_size = struct.unpack_from("<II", data, directories + 32)
    if certificate_size and (not certificate or certificate + certificate_size > len(data)):
        raise ValueError("Invalid PE certificate table")
    debug, length = struct.unpack_from("<II", data, directories + 48)
    references = []
    if not debug and not length:
        return references, bool(certificate_size)
    section_count, = struct.unpack_from("<H", data, pe + 6)
    for section in range(optional + size, optional + size + 40 * section_count, 40):
        address, raw_size, raw_offset = struct.unpack_from("<III", data, section + 12)
        if address <= debug and debug + length <= address + raw_size:
            start = raw_offset + debug - address
            break
    else:
        raise ValueError("PE debug directory is outside the file sections")
    if not length or length % 28 or start + length > len(data):
        raise ValueError("Invalid PE debug directory")
    for entry in range(start, start + length, 28):
        kind, size, _, offset = struct.unpack_from("<IIII", data, entry + 12)
        if kind == 2:
            record = data[offset:offset + size]
            header_size = {b"RSDS": 24, b"NB10": 16}.get(record[:4])
            if not header_size or offset + size > len(data) or b"\0" not in record[header_size:]:
                raise ValueError("Invalid PE CodeView record")
            references.append(record[header_size:].split(b"\0", 1)[0])
    return references, bool(certificate_size)


def scan_patterns(environment):
    paths = r"[\\/]"
    patterns = {
        "Windows profile path": rf"(?:[A-Z]:{paths}+|/(?:mnt/)?[A-Z]/)(?:Users|Documents and Settings){paths}+",
        "Windows account SID": r"\bS-1-5-21-(?:[0-9]{8,10}-){3}[0-9]{3,10}\b",
        "credential in URL": r"\b(?:https?|sftp|ftp|ssh)://[^:/\s@<>]+:[^/\s@<>]+@",
        "credential-shaped token": TOKEN.pattern,
    }
    checkout = CHECKOUT.as_posix().casefold()
    for key in ("USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOMESHARE", "RUSTUP_HOME", "TEMP", "TMP"):
        value = environment.get(key, "").replace("\\", "/").rstrip("/")
        if len(value) > 3 and not (value.casefold() == checkout or value.casefold().startswith(checkout + "/")):
            prefix = paths.join(re.escape(part) for part in value.split("/"))
            patterns[f"local directory ({key})"] = prefix + paths
    identities = {k: environment.get(k, "") for k in (
        "USERNAME", "COMPUTERNAME", "USERDOMAIN", "GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL",
    )}
    if shutil.which("git"):
        for key in ("name", "email"):
            result = subprocess.run(["git", "config", "--get", f"user.{key}"], capture_output=True)
            if result.returncode == 0:
                identities[f"Git {key}"] = result.stdout.decode("utf-8", "replace").strip()
    unicode_identities = {}
    for key, value in identities.items():
        if len(value) >= 4 and value.casefold() not in {"kouphonic", "user", "admin", "system", "workgroup"}:
            label = f"local identity ({key})"
            patterns[label] = rf"(?<![A-Z0-9_-]){re.escape(value)}(?![A-Z0-9_-])"
            if not value.isascii():
                unicode_identities[label] = value
    if environment.get(REPOSITORY_VARIABLE) and not public_repository(environment):
        patterns["rejected publication URL"] = re.escape(environment[REPOSITORY_VARIABLE])
    return ScanRules({name: re.compile(pattern, re.I) for name, pattern in patterns.items()},
                     unicode_identities, public_notice_emails())


def inspect_image(path, patterns, approved_repository):
    if path.suffix.lower() not in {".exe", ".dll"}:
        raise ValueError("Expected an EXE or DLL. Keep build intermediates and PDB files private.")
    data = path.read_bytes()
    metadata, signed = pe_metadata(data)
    findings = set()
    if any(re.search(rb"[\\/:]", name) for name in metadata):
        findings.add("CodeView path")
    allowed_url = (re.compile(re.escape(approved_repository) + r"(?![A-Z0-9_.?/#&-])", re.I)
                   if approved_repository else None)
    encodings = (
        (re.compile(rb"[\x20-\x7e\x80-\xff]{8,}"), "utf-8"),
        (re.compile(rb"(?:[\x20-\x7e]\x00){6,}"), "utf-16-le"),
    )
    for runs, encoding in encodings:
        for match in runs.finditer(data):
            value = match[0].decode(encoding, "replace")
            # A public URL can account for a publisher name. It never excuses a credential.
            identity_text = allowed_url.sub("", value) if allowed_url else value
            findings.update(name for name, pattern in patterns.text.items()
                            if name not in findings and pattern.search(
                                identity_text if name.startswith("local identity (") else value))
            if "unreviewed email address" not in findings and any(
                match[0].casefold() not in patterns.public_emails for match in EMAIL.finditer(value)
            ):
                findings.add("unreviewed email address")
            if "UNC share path" not in findings and any(
                not ((match["host"].casefold(), match["share"].casefold()) == ("server", "share")
                     and UNC_FIXTURE_SUFFIX.match(value, match.end()))
                for match in UNC.finditer(value)
            ):
                findings.add("UNC share path")
    # ASCII runs cannot represent a Unicode account, host, or author name.
    for label, identity in patterns.unicode_identities.items():
        if any(value.encode(encoding) in data
               for value in {identity, identity.lower(), identity.upper()}
               for encoding in ("utf-16-le", "utf-16-be")):
            findings.add(label)
    return {"file": path.name, "sha256": hashlib.sha256(data).hexdigest(),
            "codeview_records": len(metadata), "authenticode_present": signed, "findings": sorted(findings)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    cargo = commands.add_parser("cargo", help="Run Cargo with publication environment overrides.")
    cargo.add_argument("arguments", nargs=argparse.REMAINDER)
    scan = commands.add_parser("scan", help="Inspect the exact EXE and DLL bytes selected for publication.")
    scan.add_argument("images", type=Path, nargs="+")
    args = parser.parse_args()
    if args.command == "cargo":
        link_args = RELEASE_LINK_ARGS if args.arguments[:1] == ["rustc"] else ()
        return subprocess.run(["cargo", *args.arguments, *link_args],
                              env=prepare_environment(os.environ)).returncode
    approved = public_repository(os.environ)
    patterns = scan_patterns(os.environ)
    results = []
    for path in args.images:
        try:
            results.append(inspect_image(path, patterns, approved))
        except (OSError, ValueError, struct.error) as error:
            results.append({"file": path.name, "findings": [type(error).__name__ + " while reading PE"]})
    print(json.dumps(results, indent=2))
    return int(any(row["findings"] for row in results))


if __name__ == "__main__":
    raise SystemExit(main())

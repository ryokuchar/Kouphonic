"""Check both Kouphonic release ZIPs against their manifests and SHA256SUMS.txt."""

import argparse
import hashlib
import json
import re
import stat
import subprocess
import tarfile
import zipfile
from pathlib import Path

from matched_runtime import RUNTIME_DLLS
from publication_inputs import RELEASE_NOTICES


BUILD_RECORD = "RELEASE-BUILD.json"
PROJECT_MANIFEST = "PUBLIC-SOURCE-MANIFEST.json"
EXPORT_MANIFEST = "SOURCE-EXPORT.json"
NATIVE_GRAPH = "native/optional-ffmpeg/host/src/source-set.json"
WINDOWS_DEVICE = re.compile(r"(?i)^(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[1-9¹²³])$")
VENDOR_CONFIG = b'\n[source.crates-io]\nreplace-with = "recipient-vendor"\n[source.recipient-vendor]\ndirectory = "vendor"\n'


def require(condition, message):
    if not condition:
        raise ValueError(message)


def file_identity(stream, size):
    return {"bytes": size, "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}


def expected(row):
    return {"bytes": row["bytes"], "sha256": row["sha256"].lower()}


def members(archive):
    entries = {}
    seen = set()
    for entry in archive.infolist():
        name = entry.orig_filename
        parts = name.split("/")
        require(all(part and part not in {".", ".."} and not part.endswith((" ", "."))
                    and not re.search(r'[\\:*?"<>|\x00-\x1f]', part)
                    and not WINDOWS_DEVICE.fullmatch(part.split(".", 1)[0].rstrip()) for part in parts),
                f"Unsafe ZIP member: {name!r}")
        require(not stat.S_ISLNK(entry.external_attr >> 16), f"ZIP symlink: {name}")
        require(name.casefold() not in seen, f"Duplicate ZIP member: {name}")
        seen.add(name.casefold())
        entries[name] = entry
    for name in entries:
        prefix = name
        while "/" in prefix:
            prefix = prefix.rsplit("/", 1)[0]
            require(prefix.casefold() not in seen, f"File used as a directory: {prefix}")
    return entries


def zip_identity(archive, entry):
    with archive.open(entry) as stream:
        return file_identity(stream, entry.file_size)


def verify_git(repository, ref, project, commit):
    command = ["git", "-C", str(repository)]
    resolved = subprocess.check_output(
        [*command, "rev-parse", "--verify", f"{ref}^{{commit}}"], text=True
    ).strip()
    require(not commit or resolved == commit, "Git reference differs from the build commit")
    with subprocess.Popen([*command, "archive", "--format=tar", resolved],
                          stdout=subprocess.PIPE) as git:
        with tarfile.open(fileobj=git.stdout, mode="r|") as archive:
            tree = {entry.name: file_identity(archive.extractfile(entry), entry.size)
                    for entry in archive if entry.isfile()}
        require(git.wait() == 0, "Git archive failed")
    require(project == tree, f"Project manifest differs from Git commit {resolved}")


def verify(source_path, runtime_path, sums_path, repository, ref):
    require(source_path.name != runtime_path.name, "ZIP names must differ")
    sums = {}
    for line in sums_path.read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64})  (.+)", line)
        require(match and match[2] not in sums, f"Invalid checksum line: {line!r}")
        sums[match[2]] = match[1].lower()
    require(sums.keys() == {source_path.name, runtime_path.name}, "Unexpected checksum file set")
    for path in (source_path, runtime_path):
        with path.open("rb") as stream:
            require(hashlib.file_digest(stream, "sha256").hexdigest() == sums[path.name],
                    f"ZIP checksum mismatch: {path.name}")

    with zipfile.ZipFile(source_path) as source, zipfile.ZipFile(runtime_path) as runtime:
        source_entries = members(source)
        runtime_entries = members(runtime)
        record_bytes = source.read(BUILD_RECORD)
        record = json.loads(record_bytes)
        commit = record.get("source_commit")
        if commit or BUILD_RECORD in runtime_entries:
            require(runtime.read(BUILD_RECORD) == record_bytes, "Runtime build record differs")

        export = json.loads(source.read(EXPORT_MANIFEST))
        require(export["schema"] == 1, "Unknown source export schema")
        rows = {row["path"]: expected(row) for row in export["files"]}
        require(len(rows) == len(export["files"]), "Duplicate export manifest path")
        require(rows.keys() == source_entries.keys() - {EXPORT_MANIFEST},
                "Source ZIP member set differs from its export manifest")
        for name, identity in rows.items():
            require(zip_identity(source, source_entries[name]) == identity,
                    f"Source identity mismatch: {name}")

        require(rows[PROJECT_MANIFEST]["sha256"] == record["source_root_manifest_sha256"].lower(),
                "Project manifest hash differs from the build record")
        project = json.loads(source.read(PROJECT_MANIFEST))["files"]
        require(project.keys() <= rows.keys(), "Project manifest files are missing from source ZIP")
        config = ".cargo/config.toml"
        require(project[config]["sha256"] == record["cargo_profile_configuration_sha256"].lower(),
                "Project Cargo configuration differs from the build record")
        differences = sorted(name for name, identity in project.items()
                             if name != config and rows[name] != identity)
        if commit:
            require(re.fullmatch("[0-9a-f]{40}", commit), "Invalid source commit ID")
            require(not differences, f"Exported project files differ: {differences}")
            cargo = source.read(config)
            require(cargo.endswith(VENDOR_CONFIG), "Source ZIP is missing offline Cargo vendor settings")
            original = cargo[:-len(VENDOR_CONFIG)]
            require(any({"bytes": len(candidate), "sha256": hashlib.sha256(candidate).hexdigest()} == project[config]
                        for candidate in (original, original.replace(b"\n", b"\r\n"))),
                    "Exported Cargo configuration has changes beyond the vendor settings")
        require(rows["Cargo.lock"]["sha256"] == record["cargo_lock_sha256"].lower(),
                "Cargo lock differs from the build record")
        require(rows[NATIVE_GRAPH]["sha256"] == record["native_source_set_sha256"].lower(),
                "Native graph differs from the build record")
        graph = json.loads(source.read(NATIVE_GRAPH))
        require(graph["set_id"] == record["native_source_set"], "Native graph set ID differs")
        native = {f"native/ffmpeg/{name}" for name in RUNTIME_DLLS}
        native_rows = {row["path"]: expected(row) for row in record["native_images"]}
        require(len(record["native_images"]) == len(native) and native_rows.keys() == native
                and native_rows == {f"native/ffmpeg/{node['name']}": expected(node)
                                    for node in graph["nodes"]}, "Native graph image records differ")
        exe = record["executable"]
        require(exe["path"] == "Kouphonic.exe", "Unexpected executable name")
        images = {exe["path"]: expected(exe), **native_rows}
        catalog = "assets/licenses/catalog.json"
        notices = {"LICENSE": rows["LICENSE"], "licenses/catalog.json": rows[catalog]}
        notices.update({f"licenses/{target}": rows[name] for target, name in RELEASE_NOTICES.items()})
        supplements = "assets/licenses/distribution/"
        for name in rows:
            if name.startswith((supplements + "rust/", supplements + "unicode/")):
                notices["licenses/" + name.removeprefix(supplements)] = rows[name]
        for digest in json.loads(source.read(catalog))["objects"]:
            name = f"text/{digest}.txt"
            notices["licenses/" + name] = rows["assets/licenses/" + name]
        payload = images | notices
        required = set(payload) | {"README.txt", "licenses/INDEX.txt"}
        require(required <= runtime_entries.keys(), "Runtime ZIP is incomplete")
        for name, entry in runtime_entries.items():
            require(name in required or name == BUILD_RECORD,
                    f"Unexpected runtime ZIP member: {name}")
            identity = zip_identity(runtime, entry)
            if name in payload:
                require(identity == payload[name], f"Runtime payload identity mismatch: {name}")
        if repository:
            require(ref or commit, "Use --git-ref for a build record without a source commit")
            verify_git(repository, ref or commit, project, commit)

    if differences:
        print("Legacy source export has refreshed files: " + ", ".join(differences))
    print(f"Verified both ZIP checksums, {len(rows)} source entries, "
          f"{len(images)} Windows images and {len(notices)} notice files.")
    if commit:
        print(f"Build source commit: {commit}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--sums", type=Path, required=True)
    parser.add_argument("--git-repository", type=Path)
    parser.add_argument("--git-ref")
    args = parser.parse_args()
    if args.git_ref and not args.git_repository:
        parser.error("--git-ref requires --git-repository")
    try:
        verify(args.source, args.runtime, args.sums, args.git_repository, args.git_ref)
    except (KeyError, TypeError, ValueError, OSError, RuntimeError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        parser.exit(1, f"Release verification failed: {error}\n")


if __name__ == "__main__":
    main()

"""Render the application SVG at each Windows shell size; preserve PNG alpha.

Requires Inkscape on PATH (or --inkscape). Python uses only the standard library.
Builds consume the checked-in ICO and require no SVG conversion tools.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import uuid

ROOT = Path(__file__).resolve().parents[2]
SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inkscape", default=shutil.which("inkscape"))
    parser.add_argument("--check", action="store_true", help="compare without replacing assets")
    args = parser.parse_args()
    if not args.inkscape:
        parser.error("Inkscape is required; select its CLI with --inkscape")
    source = ROOT / "assets/icons/app-icon-grad.svg"
    destination = source.with_suffix(".ico")
    # Retain rendered inputs and failed attempts under dev; normal inherited
    # Windows permissions also let the external renderer write these files.
    work = ROOT / "dev/target" / f"app-icon-{uuid.uuid4().hex}"
    work.mkdir(parents=True)
    renderer_env = os.environ.copy()
    for name, directory in (("INKSCAPE_PROFILE_DIR", "profile"),
                            ("APPDATA", "appdata"), ("LOCALAPPDATA", "local"),
                            ("TEMP", "tmp"), ("TMP", "tmp")):
        path = work / directory
        path.mkdir(exist_ok=True)
        renderer_env[name] = str(path)
    pngs = []
    for size in SIZES:
        png = work / f"{size}.png"
        subprocess.run([
            args.inkscape, str(source), "--export-area-page",
            f"--export-width={size}", f"--export-height={size}",
            "--export-background-opacity=0", f"--export-filename={png}",
        ], check=True, capture_output=True, env=renderer_env)
        data = png.read_bytes()
        assert data[:8] == b"\x89PNG\r\n\x1a\n"
        assert struct.unpack_from(">II", data, 16) == (size, size)
        assert data[24:26] == bytes((8, 6)), "Expected 8-bit RGBA PNG"
        pngs.append(data)
    offset = 6 + 16 * len(SIZES)
    entries = []
    for size, data in zip(SIZES, pngs):
        edge = size if size < 256 else 0
        entries.append(struct.pack("<BBBBHHII", edge, edge, 0, 0, 1, 32, len(data), offset))
        offset += len(data)
    ico = struct.pack("<HHH", 0, 1, len(SIZES)) + b"".join(entries) + b"".join(pngs)
    if args.check:
        assert destination.read_bytes() == ico, "ICO is stale; regenerate from the current SVG"
    else:
        destination.write_bytes(ico)
    version = subprocess.check_output([args.inkscape, "--version"], text=True, env=renderer_env).strip()
    print(json.dumps({
        "source": str(source.relative_to(ROOT)),
        "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
        "ico": str(destination.relative_to(ROOT)), "ico_sha256": hashlib.sha256(ico).hexdigest(),
        "sizes": SIZES, "renderer": version, "check": args.check,
        "rendered_inputs": str(work.relative_to(ROOT)),
    }, indent=2))


if __name__ == "__main__":
    main()

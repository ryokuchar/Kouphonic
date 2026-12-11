# SPDX-License-Identifier: GPL-3.0-only
"""Generate the four synthetic long-position carriers and independent PCM windows."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess

from private_output import private_output

CASES = (
    ("mp3-cbr", "mp3", 44100, "libmp3lame", "-b:a", "320k"),
    ("mp3-low", "mp3", 8000, "libmp3lame", "-b:a", "24k"),
    ("mp3-vbr", "mp3", 8000, "libmp3lame", "-q:a", "2"),
    ("vorbis", "ogg", 8000, "libvorbis", "-q:a", "5"),
)
WINDOW_FRAMES = 256
FRAME_BYTES = 8  # Stereo f32le.
SIGNAL_SECONDS = 1802


def identity(path):
    with path.open("rb") as payload:
        digest = hashlib.file_digest(payload, "sha256").hexdigest()
    return {"path": path.name, "bytes": path.stat().st_size, "sha256": digest}


def reference_windows(command, targets, output, name):
    windows = {target: bytearray() for target in targets}
    cursor = 0
    remainder = b""
    with (output / f"{name}-oracle.log").open("xb") as log:
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=log) as child:
            while chunk := child.stdout.read(65536):
                chunk = remainder + chunk
                size = len(chunk) // FRAME_BYTES * FRAME_BYTES
                remainder = chunk[size:]
                end = cursor + size // FRAME_BYTES
                for target, window in windows.items():
                    start = max(cursor, target)
                    stop = min(end, target + WINDOW_FRAMES)
                    if start < stop:
                        window.extend(chunk[(start - cursor) * FRAME_BYTES:(stop - cursor) * FRAME_BYTES])
                cursor = end
            if child.wait() != 0 or remainder:
                raise RuntimeError(f"Independent decode failed for {name}, see {log.name}")

    receipts = []
    for target, window in windows.items():
        if len(window) != WINDOW_FRAMES * FRAME_BYTES:
            raise RuntimeError(f"Short independent window for {name} at {target}")
        path = output / f"{name}-{target}.f32"
        with path.open("xb") as payload:
            payload.write(window)
        receipts.append(identity(path))
    return cursor, receipts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable with libmp3lame and libvorbis")
    args = parser.parse_args()
    ffmpeg = shutil.which(args.ffmpeg)
    if ffmpeg is None:
        parser.error("FFmpeg executable was not found")
    ffmpeg = str(Path(ffmpeg).resolve())
    output = private_output(args.output.absolute(), area="fixture-maps", fresh=True)
    output.mkdir(parents=True, exist_ok=False)

    cases = []
    for name, extension, rate, encoder, option, option_value in CASES:
        media = output / f"{name}.{extension}"
        # Nonstationary, distinct stereo planes from the original synthetic recipe.
        signal = (
            "aevalsrc=0.3*sin(2*PI*(131*t+0.017*t*t))+0.1*sin(2*PI*997*t)"
            f"|0.27*sin(2*PI*(193*t+0.021*t*t)):s={rate}:d={SIGNAL_SECONDS}"
        )
        encode = [
            ffmpeg, "-v", "error", "-nostdin", "-f", "lavfi", "-i", signal,
            "-map_metadata", "-1", "-c:a", encoder, option, option_value, str(media),
        ]
        with (output / f"{name}-encode.log").open("xb") as log:
            subprocess.run(encode, stdout=log, stderr=log, check=True)
        targets = [0, 8388607, 8388608, 8388609, rate * 300, rate * 600, rate * 1800]
        decode = [
            ffmpeg, "-v", "error", "-nostdin", "-i", str(media), "-f", "f32le",
            "-acodec", "pcm_f32le", "-",
        ]
        total, windows = reference_windows(decode, targets, output, name)
        cases.append({
            "media": identity(media), "rate": rate, "frames": total,
            "targets": targets, "windows": windows, "encode": encode, "decode": decode,
        })
        print(f"{name} {total} reference frames {media.stat().st_size} encoded bytes", flush=True)
    version = subprocess.check_output([ffmpeg, "-version"], text=True)
    record = {
        "license": "CC0-1.0 generated stereo audio and independent PCM",
        "ffmpeg": {"executable": identity(Path(ffmpeg)), "version": version},
        "cases": cases,
    }
    (output / "PROVENANCE.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

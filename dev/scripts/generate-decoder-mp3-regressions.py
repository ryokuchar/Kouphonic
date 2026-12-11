#!/usr/bin/env python3
"""Build the small MP3 regression inputs with FFmpeg's independent mp3float decoder."""
# SPDX-License-Identifier: GPL-3.0-only

import argparse
import hashlib
import math
from pathlib import Path
import struct
import subprocess
import tempfile


def run(tool, arguments, input_bytes):
    process = subprocess.run(
        [tool, "-hide_banner", "-loglevel", "error", "-nostdin", *arguments],
        input=input_bytes, capture_output=True, check=False, timeout=30,
    )
    if process.returncode or process.stderr:
        raise RuntimeError(process.stderr.decode(errors="replace"))
    return process.stdout


def split_frames(data):
    frames = []
    offset = 0
    while offset < len(data):
        header = data[offset:offset + 4]
        assert len(header) == 4 and header[0] == 255 and header[1] & 0xE6 == 0xE2
        version = (header[1] >> 3) & 3
        assert version in (0, 2, 3)
        rate = (44100, 48000, 32000)[(header[2] >> 2) & 3] // {3: 1, 2: 2, 0: 4}[version]
        rates = (
            (0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320)
            if version == 3
            else (0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160)
        )
        bitrate = rates[header[2] >> 4]
        size = (144000 if version == 3 else 72000) * bitrate // rate + ((header[2] >> 1) & 1)
        assert size >= 4 and offset + size <= len(data)
        frames.append(data[offset:offset + size])
        offset += size
    assert frames
    return frames


def pcm(tool, frames):
    return run(tool, [
        "-c:a", "mp3float", "-f", "mp3", "-i", "pipe:0",
        "-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "f32le", "pipe:1",
    ], frames)


def crc16(data):
    result = 0
    for byte in data:
        result ^= byte
        for _ in range(8):
            result = (result >> 1) ^ (0xA001 if result & 1 else 0)
    return result


def tag_variants(first, audio_length, count, tag_offset, lame):
    total_bytes = len(first) + audio_length
    for width in range(5):
        entries = int(width != 0)
        scale = total_bytes if width == 1 else entries
        body = b"VBRI" + struct.pack(
            ">HHHIIHHHH", 1, 0xBEEF, 75, total_bytes, count,
            entries, scale, width, count if entries else 0,
        )
        if entries:
            body += (1 if width == 1 else total_bytes).to_bytes(width, "big")
        yield f"vbri-w{width}", 36, body, False
    for tag in (b"Xing", b"Info"):
        kind = tag.decode().lower()
        for flags in (0, 2, 4, 8, 14):
            body = tag + struct.pack(">I", flags)
            if flags & 2:
                body += struct.pack(">I", total_bytes)
            if flags & 4:
                body += bytes(range(100))
            if flags & 8:
                body += struct.pack(">I", 75)
            yield f"{kind}-countless-f{flags}", tag_offset, body, False
        for trailing in (None, 0, 1, 576, 1152, 3566):
            extension = bytearray(lame)
            if trailing is not None:
                trim = int.from_bytes(extension[21:24], "big")
                extension[21:24] = ((trim & 0xFFF000) | (trailing + 529)).to_bytes(3, "big")
            label = "tail" if trailing is None else f"t{trailing}"
            yield f"{kind}-countless-lame-{label}", tag_offset, tag + bytes(4) + extension, True


def write_rows(path, rows):
    path.write_text("".join("\t".join(map(str, row)) + "\n" for row in rows), encoding="ascii", newline="\n")


def make_tags(tool, destination):
    destination.mkdir()
    main, info = [], []
    headers = bytearray()
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        for rate in (44100, 22050, 11025):
            for channels in (1, 2):
                for mode in ("cbr", "vbr"):
                    stem = f"mp3-r{rate}-c{channels}-{mode}"
                    signal = b"".join(
                        struct.pack("<f",
                            .14 * math.sin(2 * math.pi * (431, 997)[channel] * n / rate + channel * .3)
                            + .04 * math.sin(2 * math.pi * 173 * n / rate))
                        for n in range(8197) for channel in range(channels)
                    )
                    encoded = Path(temp) / f"{stem}.mp3"
                    bitrate = {44100: "128k", 22050: "64k", 11025: "32k"}[rate]
                    rate_args = ["-b:a", bitrate] if mode == "cbr" else ["-q:a", "3"]
                    run(tool, [
                        "-f", "f32le", "-ar", str(rate), "-ac", str(channels), "-i", "pipe:0",
                        "-c:a", "libmp3lame", *rate_args, "-map_metadata", "-1",
                        "-id3v2_version", "0", "-write_id3v1", "0", "-write_xing", "1", str(encoded),
                    ], signal)
                    first, *packets = split_frames(encoded.read_bytes())
                    audio = b"".join(packets)
                    reference = pcm(tool, audio)
                    version = (first[1] >> 3) & 3
                    coded = len(packets) * (1152 if version == 3 else 576)
                    assert len(reference) == coded * channels * 4
                    assert any(abs(x[0]) > 1e-5 for x in struct.iter_unpack("<f", reference))
                    side = ((17, 32) if version == 3 else (9, 17))[channels - 1]
                    tag_offset = 4 + side
                    assert first[tag_offset:tag_offset + 4] in (b"Xing", b"Info")
                    flags = int.from_bytes(first[tag_offset + 4:tag_offset + 8], "big")
                    assert flags & 1 and int.from_bytes(first[tag_offset + 8:tag_offset + 12], "big") == len(packets)
                    extension = tag_offset + 8 + sum(size for bit, size in ((1, 4), (2, 4), (4, 100), (8, 4)) if flags & bit)
                    lame = first[extension:extension + 36]
                    assert len(lame) == 36 and lame[:4] in (b"Lavc", b"Lavf", b"LAME")
                    (destination / f"{stem}.mp3").write_bytes(audio)
                    (destination / f"{stem}.f32").write_bytes(reference)
                    for kind, offset, body, trim_metadata in tag_variants(first, len(audio), len(packets), tag_offset, lame):
                        header = bytearray(first[:4] + bytes(len(first) - 4))
                        assert offset + len(body) <= len(header)
                        header[offset:offset + len(body)] = body
                        leading = trailing = 0
                        if trim_metadata:
                            trim = int.from_bytes(body[29:32], "big")
                            leading, trailing = (trim >> 12) + 529, (trim & 4095) - 529
                            assert 0 <= trailing and leading + trailing < coded
                            header[offset + 42:offset + 44] = crc16(header[:offset + 42]).to_bytes(2, "big")
                        row = [
                            f"{stem}-{kind}.mp3", kind, rate, channels, version, len(packets), coded,
                            stem, coded - leading - trailing, leading, trailing, trim_metadata,
                            len(headers), len(header),
                        ]
                        (info if kind.startswith("info-") else main).append(row)
                        headers.extend(header)
    assert (len(main), len(info)) == (192, 132)
    write_rows(destination / "tags.tsv", main)
    write_rows(destination / "info.tsv", info)
    (destination / "tags.bin").write_bytes(headers)


def make_crc(tool, source, destination):
    destination.mkdir()
    (destination / "fixtures").mkdir()
    count = 0
    for name in ("protected", "audio-only"):
        rows = (source / f"{name}.tsv").read_text(encoding="ascii").splitlines()
        output_rows = []
        (destination / name).mkdir()
        for row in rows:
            fields = row.split("\t")
            label, media_key = fields[:2]
            total, channels = map(int, fields[3:5])
            data = (source / media_key).read_bytes()
            packets = split_frames(data)
            leading = trailing = 0
            if name == "protected":
                leading, trailing = map(int, fields[6:8])
                packets = packets[1:]
            decoded = pcm(tool, b"".join(packets))
            if len(decoded) != (total + leading + trailing) * channels * 4:
                raise ValueError(f"{label}: unexpected independent PCM length {len(decoded)}")
            expected = decoded[leading * channels * 4:(leading + total) * channels * 4]
            assert any(abs(x[0]) > 1e-5 for x in struct.iter_unpack("<f", expected)), label
            (destination / media_key).write_bytes(data)
            fields[2] = f"{name}/{label}.f32"
            (destination / fields[2]).write_bytes(expected)
            output_rows.append(fields)
            count += 1
        write_rows(destination / f"{name}.tsv", output_rows)
    for name in ("physical-frames.tsv", "fixtures/44100-j-freeformat.mp3"):
        (destination / name).write_bytes((source / name).read_bytes())
    assert count == 138


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--output", required=True, type=Path, help="Fresh directory in local-private")
    parser.add_argument("--crc-corpus", type=Path, help="Checked-in mp3-crc directory containing the synthetic inputs")
    parser.add_argument("--only", choices=("tags", "crc"))
    args = parser.parse_args()
    if args.only != "tags" and args.crc_corpus is None:
        parser.error("--crc-corpus is required to generate the CRC references")
    args.output.mkdir(parents=True)
    if args.only != "crc":
        make_tags(args.ffmpeg, args.output / "mp3-tags")
    if args.only != "tags":
        make_crc(args.ffmpeg, args.crc_corpus, args.output / "mp3-crc")
    files = sorted(p for p in args.output.rglob("*") if p.is_file())
    for path in files:
        print(hashlib.sha256(path.read_bytes()).hexdigest(), path.relative_to(args.output).as_posix())
    print(f"{len(files)} files, {sum(p.stat().st_size for p in files)} bytes")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Build the D59 and D67 setup variants from the retained synthetic Vorbis baseline."""
# SPDX-License-Identifier: GPL-3.0-only

import argparse
import hashlib
from pathlib import Path
import struct
import subprocess


class Bits:
    def __init__(self, data):
        self.data = data
        self.offset = 0

    def get(self, count):
        start = self.offset
        self.skip(count)
        word = int.from_bytes(self.data[start // 8:(self.offset + 7) // 8], "little")
        return (word >> (start % 8)) & ((1 << count) - 1)

    def skip(self, count):
        self.offset += count
        assert self.offset <= len(self.data) * 8, "short Vorbis setup"


def lookup1_values(entries, dimensions):
    low, high = 0, entries + 1
    while high - low > 1:
        mid = (high + low) // 2
        if mid ** dimensions <= entries:
            low = mid
        else:
            high = mid
    return low


def codebook_end(setup):
    assert setup.startswith(b"\x05vorbis")
    reader = Bits(setup[7:])
    count = reader.get(8) + 1
    for _ in range(count):
        assert reader.get(24) == 0x564342
        dimensions, entries = reader.get(16), reader.get(24)
        assert dimensions and entries
        if reader.get(1):
            length = reader.get(5) + 1
            remaining = entries
            while remaining:
                used = reader.get(remaining.bit_length())
                assert length <= 32 and used <= remaining
                remaining -= used
                length += 1
        elif reader.get(1):
            for _ in range(entries):
                if reader.get(1):
                    reader.skip(5)
        else:
            reader.skip(entries * 5)
        lookup = reader.get(4)
        assert lookup in (0, 1, 2)
        if lookup:
            reader.skip(64)
            width = reader.get(4) + 1
            reader.skip(1)
            values = lookup1_values(entries, dimensions) if lookup == 1 else entries * dimensions
            reader.skip(values * width)
    return count, reader.offset


def bits(value, count):
    return ((value >> shift) & 1 for shift in range(count))


def appended_setup(setup, total, dimensions):
    count, end = codebook_end(setup)
    assert count < total <= 256
    payload = [bit for byte in setup[7:] for bit in bits(byte, 8)]
    book = [
        *bits(0x564342, 24), *bits(dimensions, 16), *bits(2, 24),
        0, 0,  # Unordered, dense.
        *bits(0, 5), *bits(0, 5),  # Two complete one-bit Huffman codes.
        *bits(0, 4),  # No lookup vectors.
    ]
    # Appending after the last book preserves every original book index.
    output = [*bits(total - 1, 8), *payload[8:end], *(book * (total - count)), *payload[end:]]
    result = bytearray((len(output) + 7) // 8)
    for index, bit in enumerate(output):
        result[index // 8] |= bit << (index % 8)
    result = b"\x05vorbis" + result
    assert codebook_end(result)[0] == total
    return result


def ogg_crc(data):
    crc = 0
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04C11DB7 if crc & 0x80000000 else 0)) & 0xFFFFFFFF
    return crc


def pages(media):
    offset = 0
    while offset < len(media):
        assert media[offset:offset + 5] == b"OggS\0"
        table_end = offset + 27 + media[offset + 26]
        end = table_end + sum(media[offset + 27:table_end])
        assert end <= len(media)
        page = media[offset:end]
        assert ogg_crc(page[:22] + bytes(4) + page[26:]) == int.from_bytes(page[22:26], "little")
        yield page
        offset = end


def packets(page):
    offset = 27 + page[26]
    parts = []
    for size in page[27:offset]:
        parts.append(page[offset:offset + size])
        offset += size
        if size != 255:
            yield b"".join(parts)
            parts.clear()
    assert not parts


def replace_setup(page, comment, setup):
    laces = b"".join(bytes([255]) * (size // 255) + bytes([size % 255]) for size in (len(comment), len(setup)))
    header = page[:22] + bytes(4) + bytes([len(laces)])
    candidate = bytearray(header + laces + comment + setup)
    candidate[22:26] = ogg_crc(candidate).to_bytes(4, "little")
    return bytes(candidate)


def decode(tool, media):
    reference = subprocess.run([
        tool, "-hide_banner", "-v", "error", "-nostdin", "-c:a", "vorbis", "-i", "pipe:0",
        "-map", "0:a:0", "-c:a", "pcm_f64le", "-f", "f64le", "pipe:1",
    ], input=media, capture_output=True, check=True, timeout=20)
    assert not reference.stderr, reference.stderr
    return reference.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--reference", required=True, type=Path, help="Retained full independent f64 PCM")
    parser.add_argument("--output", required=True, type=Path, help="Fresh directory in local-private")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    args = parser.parse_args()

    original = args.baseline.read_bytes()
    ident_page, setup_page, audio_page = pages(original)
    ident, = packets(ident_page)
    comment, setup = packets(setup_page)
    reference = decode(args.ffmpeg, original)
    retained = args.reference.read_bytes()
    assert len(retained) == 32768 * 2 * 8
    # FFmpeg's Ogg demuxer may discard the final overlap. The full EOF oracle
    # used by the tests is the retained libsndfile result.
    assert 32000 * 2 * 8 <= len(reference) <= len(retained)
    assert any(abs(sample[0]) > 1e-5 for sample in struct.iter_unpack("<d", reference))
    assert all(
        abs(actual[0] - expected[0]) <= 4e-5
        for actual, expected in zip(struct.iter_unpack("<d", reference), struct.iter_unpack("<d", retained))
    )
    args.output.mkdir(parents=True)
    cases = [(f"count-{count}", count, 1) for count in (63, 64, 65, 255, 256)]
    cases.append(("count-63-alternate", 63, 2))
    for name, total, dimensions in cases:
        header = appended_setup(setup, total, dimensions)
        modified = ident_page + replace_setup(setup_page, comment, header) + audio_page
        ident_check, setup_check, audio_check = pages(modified)
        assert ident_check == ident_page and audio_check == audio_page
        assert list(packets(setup_check)) == [comment, header]
        assert decode(args.ffmpeg, modified) == reference, name
        (args.output / f"{name}.ogg").write_bytes(modified)
        if dimensions == 1:
            (args.output / f"{name}.extra").write_bytes(ident + header)
    first = (args.output / "count-63.ogg").read_bytes()
    second = (args.output / "count-63-alternate.ogg").read_bytes()
    assert len(first) == len(second) and first != second
    for file in sorted(args.output.iterdir()):
        print(hashlib.sha256(file.read_bytes()).hexdigest(), file.name)


if __name__ == "__main__":
    main()

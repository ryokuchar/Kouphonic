"""GPL-3.0-only. Bounded x64 FFmpeg DEF/export/import reconciliation.

No DLL loading, compiler discovery or library generation occurs here. The
PowerShell owner supplies path/identity admission and the existing PE preflight.
Only named, nonforwarded, ordinary code/data exports are supported. The PE
extension supplies ordinals, export DLL identity and stricter section evidence;
it does not change portable-pe.ps1's existing semantics.
"""
import argparse
import hashlib
import json
import pathlib
import re
import struct

MAX_PE = 256 * 1024 * 1024
MAX_DEF = 1024 * 1024
MAX_LIB = 16 * 1024 * 1024
MAX_EXPORTS = 65536
NAME = re.compile(r"[A-Za-z_?][A-Za-z0-9_?$@]*\Z", re.ASCII)
DLL = re.compile(r"[A-Za-z0-9_-]+\.dll\Z", re.ASCII)


class Refusal(ValueError):
    """An unsupported or malformed input; never infer a missing classification."""


def require(condition, message):
    if not condition:
        raise Refusal(message)


class Bytes:
    def __init__(self, data, maximum):
        require(len(data) <= maximum, "input byte limit exceeded")
        self.data = data

    def span(self, at, count):
        require(0 <= at <= len(self.data) and 0 <= count <= len(self.data) - at,
                "byte span outside input")
        return self.data[at:at + count]

    def number(self, at, fmt):
        return struct.unpack(fmt, self.span(at, struct.calcsize(fmt)))[0]

    def u16(self, at):
        return self.number(at, "<H")

    def u32(self, at):
        return self.number(at, "<I")


def parse_exports(data, expected_dll):
    require(DLL.fullmatch(expected_dll), "unsupported DLL identity")
    b = Bytes(data, MAX_PE)
    require(b.u16(0) == 0x5A4D, "missing DOS signature")
    pe = b.u32(60)
    require(b.u32(pe) == 0x4550 and b.u16(pe + 4) == 0x8664,
            "expected x64 PE")
    require(b.u16(pe + 22) & 0x2000, "expected a DLL image")
    count, opt_size = b.u16(pe + 6), b.u16(pe + 20)
    require(1 <= count <= 96 and opt_size >= 120, "unsupported PE header")
    opt = pe + 24
    b.span(opt, opt_size)
    require(b.u16(opt) == 0x20B, "expected PE32+")
    ndir = b.u32(opt + 108)
    require(1 <= ndir <= (opt_size - 112) // 8, "invalid directory count")
    image_size, headers = b.u32(opt + 56), b.u32(opt + 60)
    section_at = opt + opt_size
    require(section_at + count * 40 <= headers <= len(data), "invalid headers")
    require(headers <= image_size, "invalid image extent")
    sections = []
    for index in range(count):
        at = section_at + index * 40
        b.span(at, 40)
        raw_name = b.span(at, 8).split(b"\0", 1)[0]
        require(raw_name and all(32 <= c < 127 for c in raw_name),
                "invalid section name")
        virtual, rva, raw, offset = (b.u32(at + n) for n in (8, 12, 16, 20))
        extent = max(virtual, raw)
        require(rva >= headers and extent <= image_size - rva,
                "section outside image")
        b.span(offset, raw)
        require(not raw or offset >= headers, "section overlaps headers")
        sections.append(dict(name=raw_name.decode("ascii"), rva=rva,
                             extent=extent, raw=raw, offset=offset,
                             flags=b.u32(at + 36)))
    for index, left in enumerate(sections):
        for right in sections[index + 1:]:
            require(not (left["extent"] and right["extent"] and
                         max(left["rva"], right["rva"]) <
                         min(left["rva"] + left["extent"],
                             right["rva"] + right["extent"])),
                    "ambiguous overlapping virtual sections")
            require(not (left["raw"] and right["raw"] and
                         max(left["offset"], right["offset"]) <
                         min(left["offset"] + left["raw"],
                             right["offset"] + right["raw"])),
                    "ambiguous overlapping raw sections")

    def section(rva):
        found = [s for s in sections if s["rva"] <= rva < s["rva"] + s["extent"]]
        require(len(found) == 1, "export RVA is not uniquely section-backed")
        return found[0]

    def ptr(rva, length=1):
        require(0 < rva < 2**32 and 0 <= length <= 2**32 - rva,
                "invalid RVA span")
        if rva < headers:
            require(length <= headers - rva, "RVA crosses headers")
            b.span(rva, length)
            return rva
        s = section(rva)
        delta = rva - s["rva"]
        require(delta <= s["raw"] and length <= s["raw"] - delta,
                "RVA lacks raw file backing")
        return s["offset"] + delta

    def string(rva):
        out = bytearray()
        for n in range(4096):
            value = b.span(ptr(rva + n), 1)[0]
            if value == 0:
                require(out and all(32 <= c < 127 for c in out),
                        "empty or non-ASCII export string")
                return out.decode("ascii")
            out.append(value)
        raise Refusal("unterminated export string")

    erva, esize = b.u32(opt + 112), b.u32(opt + 116)
    require(erva and esize >= 40, "missing or short export directory")
    e = ptr(erva, esize)
    require(string(b.u32(e + 12)) == expected_dll, "export DLL identity mismatch")
    base, nf, nn = (b.u32(e + n) for n in (16, 20, 24))
    require(0 < nn <= MAX_EXPORTS and 0 < nf <= MAX_EXPORTS,
            "empty or oversized export inventory")
    require(base >= 1 and base + nf - 1 <= 65535, "unsupported export ordinals")
    funcs, names, ords = (ptr(b.u32(e + n), size) for n, size in
                          ((28, nf * 4), (32, nn * 4), (36, nn * 2)))
    exports = {}
    named_indexes = set()
    previous_name = None
    for index in range(nn):
        name = string(b.u32(names + index * 4))
        require(NAME.fullmatch(name), "unsupported export name")
        require(previous_name is None or previous_name < name,
                "export names are not strictly sorted")
        previous_name = name
        ordinal_index = b.u16(ords + index * 2)
        require(ordinal_index < nf and name not in exports,
                "invalid ordinal or duplicate export name")
        named_indexes.add(ordinal_index)
        rva = b.u32(funcs + ordinal_index * 4)
        require(rva != 0, "null export RVA")
        require(not erva <= rva < erva + esize, "forwarded exports unsupported")
        s = section(rva)
        flags = s["flags"]
        code, execute = bool(flags & 0x20), bool(flags & 0x20000000)
        initialized, uninitialized = bool(flags & 0x40), bool(flags & 0x80)
        require(flags & 0x40000000, "unreadable export section")
        if code and execute and not (initialized or uninitialized):
            ptr(rva)
            kind = "CODE"
        elif not (code or execute) and initialized != uninitialized:
            if initialized:
                ptr(rva)
            kind = "DATA"
        else:
            raise Refusal("ambiguous export section classification")
        exports[name] = dict(name=name, ordinal=base + ordinal_index,
                             rva=rva, section=s["name"], kind=kind)
    for index in range(nf):
        require(index in named_indexes or b.u32(funcs + index * 4) == 0,
                "ordinal-only exports unsupported")
    return exports


def parse_def(text, expected_dll):
    require(DLL.fullmatch(expected_dll), "unsupported DLL identity")
    require(len(text.encode("utf-8")) <= MAX_DEF, "DEF byte limit exceeded")
    require(all(c in "\t\r\n" or 32 <= ord(c) < 127 for c in text),
            "DEF must contain ASCII text")
    rows, started, library = {}, False, False
    for line in text.splitlines():
        require(len(line) <= 4096, "DEF line limit exceeded")
        line = line.split(";", 1)[0].strip()
        if not line:
            continue
        if line == "EXPORTS":
            require(not started, "duplicate EXPORTS statement")
            started = True
            continue
        if line.startswith("LIBRARY ") and not started:
            require(not library, "duplicate LIBRARY statement")
            value = line[8:].strip()
            if value.startswith('"') and value.endswith('"'):
                value = value[1:-1]
            require(value == expected_dll, "DEF DLL identity mismatch")
            library = True
            continue
        require(started, "unsupported DEF statement")
        match = re.fullmatch(r"([A-Za-z_?][A-Za-z0-9_?$@]*)(?:\s+@([0-9]+))?(?:\s+(DATA))?", line)
        require(match is not None, "unsupported DEF export declaration")
        name, ordinal, data_kind = match.groups()
        require(name not in rows, "duplicate DEF name")
        ordinal = int(ordinal) if ordinal else None
        require(ordinal is None or 1 <= ordinal <= 65535, "invalid DEF ordinal")
        rows[name] = dict(ordinal=ordinal, data=bool(data_kind))
        require(len(rows) <= MAX_EXPORTS, "DEF export count exceeded")
    require(started and rows, "empty DEF exports")
    return rows


def reconcile(exports, text, expected_dll):
    rows = parse_def(text, expected_dll)
    require(rows.keys() == exports.keys(), "DEF/DLL exact name coverage mismatch")
    for name, row in rows.items():
        export = exports[name]
        require(row["ordinal"] is None or row["ordinal"] == export["ordinal"],
                "DEF/DLL ordinal mismatch")
        require(not row["data"] or export["kind"] == "DATA",
                "DEF DATA declaration contradicts DLL code")
    ordered = [exports[name] for name in sorted(exports)]
    output = [f'LIBRARY "{expected_dll}"', "EXPORTS"]
    for row in ordered:
        suffix = " DATA" if row["kind"] == "DATA" else ""
        # LIB /DEF with explicit ordinals emits ordinal-bound short imports.
        # Keep exact DLL ordinals in the ledger, while consumers bind by name.
        output.append(f'    {row["name"]}{suffix}')
    # CODE is explicit in the ledger; DEF code is represented by omission of DATA.
    return "\n".join(output) + "\n", ordered


def parse_imports(data):
    b = Bytes(data, MAX_LIB)
    require(b.span(0, 8) == b"!<arch>\n", "invalid library signature")
    at, imports, full_objects = 8, {}, 0
    expected_index, linker_members, descriptor_symbols = {}, [], set()

    def index_symbol(name, offset):
        require(name not in expected_index, "ambiguous archive symbol namespace")
        expected_index[name] = offset
    while at < len(data):
        h = b.span(at, 60)
        require(h[58:60] == b"`\n", "invalid archive member header")
        size_text = h[48:58].strip()
        require(size_text.isdigit(), "invalid archive member length")
        size = int(size_text)
        payload = b.span(at + 60, size)
        member_name = h[:16].rstrip(b" ")
        if member_name == b"/":
            linker_members.append(payload)
            require(len(linker_members) <= 2, "excess archive linker members")
        elif member_name != b"//":
            require(len(payload) >= 20, "short archive object")
            if payload[:4] == b"\0\0\xff\xff":
                p = Bytes(payload, MAX_LIB)
                require(p.u16(4) == 0 and p.u16(6) == 0x8664,
                        "unsupported short import header")
                length, flags = p.u32(12), p.u16(18)
                require(length == len(payload) - 20 and flags >> 5 == 0,
                        "invalid short import extent or reserved bits")
                name_type = (flags >> 2) & 7
                require((flags & 3) in (0, 1) and name_type in (1, 2),
                        "expected named CODE/DATA import")
                strings = payload[20:].split(b"\0")
                require(len(strings) == 3 and strings[-1] == b"",
                        "invalid import name strings")
                try:
                    name, dll = (s.decode("ascii") for s in strings[:2])
                except UnicodeDecodeError as error:
                    raise Refusal("non-ASCII import identity") from error
                require(NAME.fullmatch(name) and DLL.fullmatch(dll),
                        "unsupported import identity")
                # NOPREFIX preserves these exact names only when no leading
                # decoration is present; do not silently remap decorated names.
                require(name_type != 2 or name[0] not in '_?@',
                        "prefix-removing import would change exact name")
                require(name not in imports, "duplicate import name")
                imports[name] = dict(dll=dll, kind="CODE" if not flags & 3 else "DATA",
                                     hint=p.u16(16))
                index_symbol("__imp_" + name, at)
                if not flags & 3:
                    index_symbol(name, at)
                require(len(imports) <= MAX_EXPORTS, "import count exceeded")
            else:
                # Standard MSVC import descriptor/null descriptor/null thunk objects.
                # Bound their COFF tables; classification claims concern short entries.
                p = Bytes(payload, MAX_LIB)
                require(p.u16(0) == 0x8664 and p.u16(16) == 0,
                        "unsupported full COFF archive object")
                ns, sym, nsyms = p.u16(2), p.u32(8), p.u32(12)
                require(1 <= ns <= 16 and nsyms <= 64, "unsupported descriptor object")
                p.span(20, ns * 40)
                p.span(sym, nsyms * 18)
                strings_at = sym + nsyms * 18
                strings_size = p.u32(strings_at)
                require(strings_size >= 4, "invalid descriptor string table")
                p.span(strings_at, strings_size)
                for si in range(ns):
                    sh = 20 + si * 40
                    raw_size, raw_at = p.u32(sh + 16), p.u32(sh + 20)
                    p.span(raw_at, raw_size)
                    p.span(p.u32(sh + 24), p.u16(sh + 32) * 10)
                si = 0
                while si < nsyms:
                    sy = sym + si * 18
                    aux = payload[sy + 17]
                    require(aux < nsyms - si, "descriptor auxiliary symbols outside table")
                    sec = p.number(sy + 12, "<h")
                    require(-2 <= sec <= ns, "invalid descriptor symbol section")
                    if payload[sy + 16] == 2 and sec > 0:
                        if p.u32(sy) == 0:
                            off = p.u32(sy + 4)
                            require(4 <= off < strings_size, "invalid descriptor symbol string")
                            raw = payload[strings_at + off:strings_at + strings_size]
                        else:
                            raw = p.span(sy, 8) + b"\0"
                        require(b"\0" in raw, "unterminated descriptor symbol")
                        name = raw.split(b"\0", 1)[0].decode("ascii")
                        require(name not in descriptor_symbols, "duplicate descriptor symbol")
                        descriptor_symbols.add(name)
                        index_symbol(name, at)
                    si += 1 + aux
                full_objects += 1
                require(full_objects <= 3, "unexpected full COFF objects")
        at += 60 + size
        if size % 2:
            require(b.span(at, 1) == b"\n", "invalid archive padding")
            at += 1
    require(at == len(data) and imports, "empty or truncated import library")
    dll_names = {row["dll"] for row in imports.values()}
    require(len(dll_names) == 1, "mixed DLL identities in import library")
    stem = next(iter(dll_names))[:-4]
    require(descriptor_symbols == {"__IMPORT_DESCRIPTOR_" + stem,
                                  "__NULL_IMPORT_DESCRIPTOR",
                                  "\x7f" + stem + "_NULL_THUNK_DATA"},
            "unexpected descriptor definitions")
    require(len(linker_members) == 2, "two MSVC archive indexes required")

    def names_from(raw, count):
        require(raw.endswith(b"\0"), "unterminated archive index strings")
        strings = raw[:-1].split(b"\0")
        require(len(strings) == count, "archive index string count mismatch")
        try:
            return [s.decode("ascii") for s in strings]
        except UnicodeDecodeError as error:
            raise Refusal("non-ASCII archive index") from error

    first = Bytes(linker_members[0], MAX_LIB)
    number = first.number(0, ">I")
    require(number == len(expected_index), "first archive index count mismatch")
    offsets = [first.number(4 + i * 4, ">I") for i in range(number)]
    names = names_from(first.data[4 + number * 4:], number)
    require(len(set(names)) == number and dict(zip(names, offsets)) == expected_index,
            "first archive index mapping mismatch")
    second = Bytes(linker_members[1], MAX_LIB)
    nmembers = second.u32(0)
    require(nmembers <= MAX_EXPORTS + 3, "archive index member limit exceeded")
    offsets = [second.u32(4 + i * 4) for i in range(nmembers)]
    require(offsets == sorted(set(offsets)) and set(offsets) == set(expected_index.values()),
            "second archive member offsets mismatch")
    number_at = 4 + nmembers * 4
    number = second.u32(number_at)
    require(number == len(expected_index), "second archive index count mismatch")
    indices = [second.u16(number_at + 4 + i * 2) for i in range(number)]
    require(all(1 <= i <= nmembers for i in indices), "invalid archive index member")
    names = names_from(second.data[number_at + 4 + number * 2:], number)
    require(names == sorted(set(names)) and
            dict(zip(names, (offsets[i - 1] for i in indices))) == expected_index,
            "second archive index mapping mismatch")
    return imports


def audit_imports(exports, data, expected_dll):
    imports = parse_imports(data)
    require(imports.keys() == exports.keys(), "library/DLL exact name coverage mismatch")
    for name, row in imports.items():
        require(row["dll"] == expected_dll, "library DLL identity mismatch")
        require(row["kind"] == exports[name]["kind"], "library CODE/DATA mismatch")
    return dict(code=sum(r["kind"] == "CODE" for r in imports.values()),
                data=sum(r["kind"] == "DATA" for r in imports.values()),
                exports=len(imports), method="bounded short COFF import entries; independent linker/index/consumer checks required")


def read(path, maximum):
    with pathlib.Path(path).open("rb") as stream:
        value = stream.read(maximum + 1)
    require(len(value) <= maximum, "file byte limit exceeded")
    return value


def digest(data):
    return hashlib.sha256(data).hexdigest().upper()


def write_new(path, text):
    with pathlib.Path(path).open("x", encoding="utf-8", newline="\n") as stream:
        stream.write(text)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=("prepare", "audit"))
    p.add_argument("--dll", required=True)
    p.add_argument("--expected-dll", required=True)
    p.add_argument("--def-file")
    p.add_argument("--lib-file")
    p.add_argument("--output")
    p.add_argument("--report", required=True)
    a = p.parse_args()
    dll = read(a.dll, MAX_PE)
    exports = parse_exports(dll, a.expected_dll)
    result = dict(dll=a.expected_dll, dll_sha256=digest(dll), adoption=False)
    if a.action == "prepare":
        require(a.def_file and a.output and not a.lib_file, "prepare arguments incomplete")
        source_def = read(a.def_file, MAX_DEF)
        try:
            text = source_def.decode("ascii")
        except UnicodeDecodeError as error:
            raise Refusal("DEF must contain ASCII text") from error
        corrected, rows = reconcile(exports, text, a.expected_dll)
        result.update(source_def_sha256=digest(source_def),
                      corrected_def_sha256=digest(corrected.encode("ascii")), exports=rows)
        write_new(a.output, corrected)
    else:
        require(a.lib_file and not (a.def_file or a.output), "audit arguments incomplete")
        library = read(a.lib_file, MAX_LIB)
        result.update(library_sha256=digest(library), audit=audit_imports(exports, library, a.expected_dll))
    write_new(a.report, json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()

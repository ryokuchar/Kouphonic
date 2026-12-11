"""GPL-3.0-only. Unrun synthetic controls; no disk writes or native execution."""
import struct
import unittest

from ffmpeg_import_library import (Refusal, audit_imports, parse_def,
                                   parse_exports, parse_imports, reconcile)


def put16(data, at, value):
    struct.pack_into("<H", data, at, value)


def put32(data, at, value):
    struct.pack_into("<I", data, at, value)


def fixture():
    b = bytearray(0xA00)
    put16(b, 0, 0x5A4D)
    put32(b, 60, 0x40)
    put32(b, 0x40, 0x4550)
    put16(b, 0x44, 0x8664)
    put16(b, 0x46, 2)
    put16(b, 0x54, 240)
    put16(b, 0x56, 0x2000)
    put16(b, 0x58, 0x20B)
    put32(b, 0x58 + 56, 0x3000)
    put32(b, 0x58 + 60, 0x400)
    put32(b, 0x58 + 108, 16)
    put32(b, 0x58 + 112, 0x2000)
    put32(b, 0x58 + 116, 0x100)
    for at, name, rva, raw, offset, flags in (
        (0x148, b".text", 0x1000, 0x200, 0x400, 0x60000020),
        (0x170, b".rdata", 0x2000, 0x400, 0x600, 0x40000040),
    ):
        b[at:at + len(name)] = name
        for delta, value in ((8, raw), (12, rva), (16, raw), (20, offset), (36, flags)):
            put32(b, at + delta, value)
    e = 0x600
    for delta, value in ((12, 0x2080), (16, 10), (20, 3), (24, 4),
                         (28, 0x20A0), (32, 0x20C0), (36, 0x20E0)):
        put32(b, e + delta, value)
    b[0x680:0x68C] = b"fixture.dll\0"
    for i, rva in enumerate((0x1000, 0x1001, 0x2300)):
        put32(b, 0x6A0 + i * 4, rva)
    cursor = 0x740
    for i, (name, ordinal_index) in enumerate((('Sample', 0), ('function_size', 1),
                                              ('sample', 0), ('value', 2))):
        text = name.encode() + b"\0"
        put32(b, 0x6C0 + i * 4, cursor - 0x600 + 0x2000)
        put16(b, 0x6E0 + i * 2, ordinal_index)
        b[cursor:cursor + len(text)] = text
        cursor += len(text)
    return b


def member(name, payload):
    h = (name.ljust(16) + "0".ljust(12) + "0".ljust(6) + "0".ljust(6) +
         "0".ljust(8) + str(len(payload)).ljust(10) + "`\n").encode("ascii")
    return h + payload + (b"\n" if len(payload) % 2 else b"")


def descriptor(name):
    text = name.encode("ascii") + b"\0"
    h = struct.pack("<HHIIIHH", 0x8664, 1, 0, 60, 1, 0, 0)
    section = bytes(40)
    symbol = struct.pack("<IIIhHBB", 0, 4, 0, 1, 0, 2, 0)
    return h + section + symbol + struct.pack("<I", 4 + len(text)) + text


def library(exports, all_code=False, dll="fixture.dll"):
    objects = []
    symbols = []
    for name in ("__IMPORT_DESCRIPTOR_fixture", "__NULL_IMPORT_DESCRIPTOR",
                 "\x7ffixture_NULL_THUNK_DATA"):
        objects.append(member('fixture.dll/', descriptor(name)))
        symbols.append([name])
    for name, row in sorted(exports.items()):
        code = all_code or row['kind'] == 'CODE'
        text = name.encode() + b'\0' + dll.encode() + b'\0'
        header = struct.pack('<HHHHIIHH', 0, 0xFFFF, 0, 0x8664, 0,
                             len(text), 0, 4 | (0 if code else 1))
        objects.append(member('fixture.dll/', header + text))
        symbols.append(['__imp_' + name] + ([name] if code else []))
    all_names = [name for group in symbols for name in group]
    first_size = 4 + 4 * len(all_names) + sum(len(n) + 1 for n in all_names)
    second_size = (4 + 4 * len(objects) + 4 + 2 * len(all_names) +
                   sum(len(n) + 1 for n in all_names))
    pos = 8 + len(member('/', bytes(first_size))) + len(member('/', bytes(second_size)))
    offsets = []
    index = {}
    for obj, group in zip(objects, symbols):
        offsets.append(pos)
        for name in group:
            index[name] = pos
        pos += len(obj)
    first = struct.pack('>I', len(all_names))
    first += b''.join(struct.pack('>I', index[name]) for name in all_names)
    first += b''.join(name.encode() + b'\0' for name in all_names)
    ordered = sorted(all_names)
    second = struct.pack('<I', len(objects)) + b''.join(struct.pack('<I', off) for off in offsets)
    second += struct.pack('<I', len(ordered))
    second += b''.join(struct.pack('<H', offsets.index(index[name]) + 1) for name in ordered)
    second += b''.join(name.encode() + b'\0' for name in ordered)
    return b'!<arch>\n' + member('/', first) + member('/', second) + b''.join(objects)


class ImportLibraryControls(unittest.TestCase):
    def setUp(self):
        self.pe = fixture()
        self.exports = parse_exports(self.pe, 'fixture.dll')
        self.text = 'EXPORTS\n' + '\n'.join(self.exports) + '\n'

    def refuses(self, pattern, operation):
        with self.assertRaisesRegex(Refusal, pattern):
            operation()

    def test_code_data_without_suffix_heuristics(self):
        self.assertEqual(self.exports['function_size']['kind'], 'CODE')
        self.assertEqual(self.exports['value']['kind'], 'DATA')

    def test_exact_case_and_named_address_alias(self):
        self.assertEqual(self.exports['Sample']['ordinal'], 10)
        self.assertEqual(self.exports['sample']['ordinal'], 10)
        self.assertNotIn('SAMPLE', self.exports)
        output, rows = reconcile(self.exports, self.text, 'fixture.dll')
        self.assertIn('    Sample\n', output)
        self.assertIn('    sample\n', output)
        self.assertEqual([r['ordinal'] for r in rows if r['name'] in ('Sample', 'sample')], [10, 10])
        self.assertEqual(len(rows), 4)

    def test_explicit_data_and_ordinal_roundtrip(self):
        output, _ = reconcile(self.exports, self.text, 'fixture.dll')
        self.assertIn('value DATA', output)
        self.assertNotIn('@', output)
        self.assertEqual(reconcile(self.exports, output, 'fixture.dll')[0], output)

    def test_explicit_input_ordinals_reconcile_but_do_not_control_lib_binding(self):
        text = 'LIBRARY "fixture.dll"\nEXPORTS\nSample @10\nfunction_size @11\nsample @10\nvalue @12 DATA\n'
        output, rows = reconcile(self.exports, text, 'fixture.dll')
        self.assertNotIn('@', output)
        self.assertEqual({r['name']: r['ordinal'] for r in rows},
                         {'Sample': 10, 'function_size': 11, 'sample': 10, 'value': 12})

    def test_old_all_code_is_red_new_data_is_green(self):
        self.refuses('CODE/DATA mismatch', lambda: audit_imports(
            self.exports, library(self.exports, all_code=True), 'fixture.dll'))
        self.assertEqual(audit_imports(self.exports, library(self.exports), 'fixture.dll')['data'], 1)

    def test_wrong_def_case_or_missing_or_extra_name(self):
        for text in (self.text.replace('Sample', 'SAMPLE'),
                     self.text.replace('value\n', ''), self.text + 'extra\n'):
            with self.subTest(text=text):
                self.refuses('coverage', lambda: reconcile(self.exports, text, 'fixture.dll'))

    def test_def_duplicate_ordinal_and_kind_conflicts(self):
        self.refuses('duplicate', lambda: parse_def(self.text + 'value\n', 'fixture.dll'))
        self.refuses('ordinal mismatch', lambda: reconcile(
            self.exports, self.text.replace('value', 'value @11'), 'fixture.dll'))
        self.refuses('contradicts', lambda: reconcile(
            self.exports, self.text.replace('function_size', 'function_size DATA'), 'fixture.dll'))

    def test_def_dll_identity_and_unsupported_grammar(self):
        self.refuses('DLL identity', lambda: parse_def('LIBRARY Fixture.dll\n' + self.text, 'fixture.dll'))
        for row in ('value=other.value', 'value=Sample', 'value @12 NONAME', 'value PRIVATE', 'value CODE'):
            with self.subTest(row=row):
                self.refuses('unsupported', lambda: parse_def('EXPORTS\n' + row, 'fixture.dll'))

    def test_def_empty_nonascii_or_excess_limits(self):
        self.refuses('empty', lambda: parse_def('EXPORTS\n', 'fixture.dll'))
        self.refuses('ASCII', lambda: parse_def('EXPORTS\nvalu\u00e9', 'fixture.dll'))
        self.refuses('byte limit', lambda: parse_def(' ' * (1024 * 1024 + 1), 'fixture.dll'))

    def test_pe_identity_and_truncation(self):
        self.refuses('DLL identity', lambda: parse_exports(self.pe, 'other.dll'))
        self.refuses('span', lambda: parse_exports(self.pe[:64], 'fixture.dll'))

    def test_forwarded_and_null_exports(self):
        for rva, pattern in ((0x2050, 'forwarded'), (0, 'null')):
            put32(self.pe, 0x6A8, rva)
            self.refuses(pattern, lambda: parse_exports(self.pe, 'fixture.dll'))

    def test_ambiguous_or_unreadable_export_section(self):
        for flags in (0x40000060, 0x40000000, 0x60000040, 0x40):
            put32(self.pe, 0x170 + 36, flags)
            self.refuses('ambiguous|unreadable', lambda: parse_exports(self.pe, 'fixture.dll'))

    def test_overlapping_sections(self):
        put32(self.pe, 0x170 + 12, 0x1100)
        self.refuses('overlapping', lambda: parse_exports(self.pe, 'fixture.dll'))

    def test_virtual_uninitialized_data_supported(self):
        put32(self.pe, 0x170 + 8, 0x600)
        put32(self.pe, 0x170 + 36, 0x40000080)
        put32(self.pe, 0x6A8, 0x2500)
        self.assertEqual(parse_exports(self.pe, 'fixture.dll')['value']['kind'], 'DATA')

    def test_invalid_export_ordinal_and_unsorted_names(self):
        put16(self.pe, 0x6E0, 3)
        self.refuses('ordinal', lambda: parse_exports(self.pe, 'fixture.dll'))
        self.pe = fixture()
        put32(self.pe, 0x6C0, 0x2147)
        self.refuses('sorted', lambda: parse_exports(self.pe, 'fixture.dll'))

    def test_raw_backing_and_ordinal_only_refused(self):
        put32(self.pe, 0x6C0, 0x2400)
        self.refuses('backed|backing', lambda: parse_exports(self.pe, 'fixture.dll'))
        self.pe = fixture()
        put16(self.pe, 0x6E6, 0)
        self.refuses('ordinal-only', lambda: parse_exports(self.pe, 'fixture.dll'))

    def test_library_identity_truncation_and_index_corruption(self):
        self.refuses('descriptor|identity', lambda: audit_imports(
            self.exports, library(self.exports, dll='other.dll'), 'fixture.dll'))
        good = library(self.exports)
        self.refuses('span|padding', lambda: parse_imports(good[:-1]))
        bad = bytearray(good)
        bad[72:76] = b'\0\0\0\0'  # First linker's first member offset.
        self.refuses('index mapping', lambda: parse_imports(bad))


if __name__ == '__main__':
    unittest.main()

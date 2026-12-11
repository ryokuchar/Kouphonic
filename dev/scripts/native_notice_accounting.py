"""Reviewed native source notices and selected combined terms; no binary claim."""
from pathlib import Path
import hashlib
import json
import re

ACCOUNTING = 'assets/licenses/native-source-notices.json'


def digest(data):
    return hashlib.sha256(data).hexdigest()


def project_ranges(root):
    """Find explicit project GPL comment declarations, including mixed files."""
    base = root / 'native/build-inputs/source'
    found = []
    for path in sorted(base.rglob('*')):
        if not path.is_file() or path.suffix.lower() not in ('.c', '.h', '.asm'):
            continue
        data = path.read_bytes()
        for match in re.finditer(rb'/\*.*?\*/', data, re.S):
            if b'GPL-3.0-only' not in match.group():
                continue
            first = data[:match.start()].count(b'\n') + 1
            last = first + match.group().count(b'\n')
            text = b''.join(data.splitlines(keepends=True)[first - 1:last])
            found.append((path.relative_to(root).as_posix(), first, last, digest(text)))
    return found


def load_checked(root):
    data = json.loads((root / ACCOUNTING).read_text(encoding='utf-8'))
    assert data['format'] == 1
    assert data['upstream_expression'] == 'LGPL-2.1-or-later'
    assert data['project_additions_expression'] == 'GPL-3.0-only'
    assert data['selected_combined_expression'] == 'GPL-3.0-only'
    assert data['selected_display'] == 'GPL-3.0-only for the patched combined work'
    expected = {
        'native/build-inputs/source/libavutil/Makefile': ['kpt_native.o', 'kpt_offsets.o', 'exec_util.o'],
        'native/build-inputs/source/libavformat/Makefile': ['exec_format.o'],
    }
    assert {row['path']: row['unconditional_objects'] for row in data['build_evidence']} == expected
    for row in data['build_evidence']:
        path = root / row['path']
        source = path.read_bytes()
        assert digest(source) == row['source_sha256'], path
        # Each reviewed object is appended outside CONFIG_GPL or another selector.
        unconditional = re.findall(r'^OBJS\s*\+=\s*(.*)$', source.decode('utf-8'), re.M)
        objects = {word for line in unconditional for word in line.split()}
        assert set(row['unconditional_objects']) <= objects, path
        for name in row['unconditional_objects']:
            code = path.parent / name.replace('.o', '.c')
            assert code.read_bytes().startswith(b'/* GPL-3.0-only.'), code
    recorded = []
    for row in data['source_notices']:
        path = root / row['path']
        source = path.read_bytes()
        assert digest(source) == row['source_sha256'], path
        first, last = row['first_line'], row['last_line']
        lines = source.splitlines(keepends=True)
        assert 1 <= first <= last <= len(lines), path
        text = b''.join(lines[first - 1:last])
        assert b'GPL-3.0-only' in text and digest(text) == row['sha256'], path
        recorded.append((row['path'], first, last, row['sha256']))
    assert recorded == project_ranges(root), 'Native project GPL source notices changed; review original terms and exact ranges'
    notice = (root / data['selection_notice']).read_text(encoding='utf-8')
    assert 'GPL-3.0-only' in notice and 'LGPL-2.1-or-later' in notice
    assert data['selection_notice_sha256'] == digest((root / data['selection_notice']).read_bytes())
    return data


def verify_catalog(catalog, data, root):
    entry = next(e for e in catalog['entries'] if e['name'] == 'FFmpeg')
    assert entry['expression'] == data['upstream_expression'], 'Do not rewrite the original upstream FFmpeg expression'
    assert entry['project_additions_expression'] == data['project_additions_expression']
    assert entry['selected_combined_expression'] == data['selected_combined_expression']
    assert entry['selected'] == data['selected_display'], 'Patched combined FFmpeg must not be labeled solely LGPL'
    assert entry['scope'] == data['scope']
    texts = {text['sha256'] for text in entry['texts']}
    assert {row['sha256'] for row in data['source_notices']} <= texts
    assert data['selection_notice_sha256'] in texts
    for path in ('LICENSE', 'native/build-inputs/source/LICENSE.md',
                 'native/build-inputs/source/COPYING.LGPLv2.1',
                 'native/build-inputs/source/COPYING.GPLv3'):
        assert digest((root / path).read_bytes()) in texts, path
    opus = next(e for e in catalog['entries'] if e['name'] == 'Opus')
    assert opus['expression'] == 'BSD-3-Clause', 'Preserve the original Opus expression'
    opus_copying = digest((root / 'native/build-inputs/opus-source/COPYING').read_bytes())
    assert opus_copying in {text['sha256'] for text in opus['texts']}, 'Preserve full Opus COPYING including patent references'
    return entry

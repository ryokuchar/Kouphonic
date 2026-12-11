"""Assemble a source-bound Windows notice inventory, without claiming release closure.

Inputs are the saved locked Windows normal/no-proc-macro Cargo tree and metadata,
retained dependency files, and exact-revision upstream receipts. No network I/O.
"""
import hashlib
import json
from pathlib import Path, PureWindowsPath
import re
from native_notice_accounting import ACCOUNTING, load_checked

ROOT = Path(__file__).resolve().parents[2]
RUN = ROOT / 'dev/validation/settings-about-motion-20261108'
OUT = ROOT / 'assets/licenses'

def digest(data):
    return hashlib.sha256(data).hexdigest()

def recorded_source(value, workspace):
    relative = PureWindowsPath(value).relative_to(PureWindowsPath(workspace))
    assert '..' not in relative.parts
    return ROOT.joinpath(*relative.parts)


def main():
    metadata = json.loads((RUN / 'windows-metadata.json').read_text())
    tree = (RUN / 'windows-runtime-tree.txt').read_text()
    members = {(m[1], m[2]) for line in tree.splitlines() if (m := re.match(r'([^ ]+) v([^ ]+)', line))}
    upstream = json.loads((RUN / 'upstream-results.json').read_text())
    supplemental_path = OUT / 'supplemental-notices.json'
    supplemental = json.loads(supplemental_path.read_text(encoding='utf-8'))
    assert supplemental['format'] == 1
    lock = __import__('tomllib').loads((ROOT / 'Cargo.lock').read_text())['package']
    checksums = {(p['name'], p['version']): p.get('checksum') for p in lock}
    entries, objects = [], {}
    (OUT / 'text').mkdir(parents=True, exist_ok=True)

    def text_file(path, source=None, first_line=None, last_line=None, title=None):
        data = path.read_bytes()
        if first_line is not None:
            assert 1 <= first_line <= last_line <= len(data.splitlines())
            data = b''.join(data.splitlines(keepends=True)[first_line - 1:last_line])
        data.decode('utf-8')  # Reject lossy decoding.
        sha = digest(data)
        target = OUT / 'text' / (sha + '.txt')
        if target.exists():
            assert target.read_bytes() == data
        else:
            target.write_bytes(data)
        origin = source or path.relative_to(ROOT).as_posix()
        if first_line is not None:
            origin += f':lines:{first_line}:{last_line}'
        objects.setdefault(sha, {'bytes': len(data), 'origins': []})
        if origin not in objects[sha]['origins']:
            objects[sha]['origins'].append(origin)
        return {'title': title or path.name, 'sha256': sha}

    packages = [p for p in metadata['packages'] if (p['name'], p['version']) in members]
    # The GPL widget templates are generated into the executable, although the
    # compiler itself runs on the build host and is excluded from the runtime tree.
    packages += [p for p in metadata['packages'] if p['name'] == 'i-slint-compiler']
    for p in sorted(packages, key=lambda p: (p['name'].lower(), p['version'])):
        if p['name'].startswith('kouphonic'):
            continue
        directory = recorded_source(p['manifest_path'], metadata['workspace_root']).parent
        selected = 'GPL-3.0-only' if p['name'].startswith(('slint', 'i-slint')) else ''
        files = [f for f in sorted(directory.iterdir()) if f.is_file()
                 and any(s in f.name.upper() for s in ('LICEN', 'COPYING', 'NOTICE', 'COPYRIGHT'))]
        notices = [text_file(f) for f in files]
        if selected:
            notices.append(text_file(ROOT / 'LICENSE'))
            # Preserve the original per-file copyright and chosen-license header.
            source = next((f for f in directory.rglob('*.rs')
                           if 'Copyright' in f.read_text(encoding='utf-8', errors='replace')[:300]), None)
            if source:
                header = source.read_bytes().decode('utf-8').splitlines(keepends=True)[:4]
                raw = ''.join(line for line in header if line.startswith('//')).encode('utf-8')
                sha = digest(raw); (OUT / 'text' / (sha + '.txt')).write_bytes(raw)
                objects.setdefault(sha, {'bytes': len(raw), 'origins': []})['origins'].append(source.relative_to(ROOT).as_posix() + ':header')
                notices.append({'title': 'Upstream source copyright header', 'sha256': sha})
        if not notices:
            receipts = [r for r in upstream if r['package'] == p['name'] and r['version'] == p['version']]
            for receipt in receipts:
                if 'errors' in receipt:
                    continue
                path = ROOT / receipt['file']
                assert digest(path.read_bytes()) == receipt['sha256']
                notices.append(text_file(path, receipt['url']))
        # Explicitly reviewed source notices only; never infer grants from a
        # package expression or substitute a generic license for a source notice.
        for item in supplemental['notices']:
            if (item['package'], item['version']) != (p['name'], p['version']):
                continue
            source = directory / item['path']
            assert digest(source.read_bytes()) == item['source_sha256'], source
            notice = text_file(source, first_line=item['first_line'],
                               last_line=item['last_line'], title=item['title'])
            assert notice['sha256'] == item['sha256'], source
            notices.append(notice)
        assert notices, f"Missing exact license text: {p['name']} {p['version']}"
        vcs = directory / '.cargo_vcs_info.json'
        entries.append({'name': p['name'], 'version': p['version'], 'expression': p['license'],
                        'selected': selected, 'source': p['source'] or directory.relative_to(ROOT).as_posix(),
                        'manifest_sha256': digest((directory / 'Cargo.toml').read_bytes()),
                        'package_checksum': checksums.get((p['name'], p['version'])),
                        'vcs': json.loads(vcs.read_text()) if vcs.exists() else None,
                        'scope': 'Generated GPL widget templates' if p['name'] == 'i-slint-compiler' else 'Selected Windows dependency',
                        'texts': notices})
    # libsqlite3-sys's MIT grant covers the wrapper, not SQLite's amalgamation.
    sqlite = next(recorded_source(p['manifest_path'], metadata['workspace_root']).parent for p in packages if p['name'] == 'libsqlite3-sys')
    header = sqlite / 'sqlite3/sqlite3.h'
    data = header.read_bytes()
    data = data[:data.index(b'*/') + 2]  # Exact upstream first comment, unchanged.
    sha = digest(data); (OUT / 'text' / (sha + '.txt')).write_bytes(data)
    objects[sha] = {'bytes': len(data), 'origins': [header.relative_to(ROOT).as_posix() + ':copyright-disclaimer']}
    entries.append({'name': 'SQLite', 'version': '3.50.2', 'expression': 'Public domain (upstream copyright disclaimer)', 'selected': '',
                    'scope': 'Bundled amalgamation through libsqlite3-sys', 'texts': [{'title': 'SQLite upstream disclaimer', 'sha256': sha}]})
    graph_path = ROOT / 'native/optional-ffmpeg/host/src/source-set.json'
    graph = json.loads(graph_path.read_text())
    native_accounting = load_checked(ROOT)
    for name, version, expression, files in [
        ('FFmpeg', '8.0.3', native_accounting['upstream_expression'], ['LICENSE.md', 'COPYING.LGPLv2.1', 'COPYING.GPLv3']),
        ('Opus', '1.6.1', 'BSD-3-Clause', ['COPYING']),
    ]:
        base = ROOT / ('native/build-inputs/source' if name == 'FFmpeg' else 'native/build-inputs/opus-source')
        entry = {'name': name, 'version': version, 'expression': expression, 'selected': '',
                 'scope': 'Optional native source notices; binary/source correspondence review remains open',
                 'graph_set_id': graph['set_id'], 'graph_sha256': digest(graph_path.read_bytes()),
                 'texts': [text_file(base / f) for f in files]}
        if name == 'FFmpeg':
            # Keep the upstream expression; the selection concerns the patched
            # combined work containing unconditional GPL project additions.
            entry.update(selected=native_accounting['selected_display'],
                         scope=native_accounting['scope'],
                         project_additions_expression=native_accounting['project_additions_expression'],
                         selected_combined_expression=native_accounting['selected_combined_expression'])
            entry['texts'].append(text_file(ROOT / native_accounting['selection_notice'], title='Patched combined native work notice'))
            entry['texts'].append(text_file(ROOT / 'LICENSE', title='Kouphonic project GPL-3.0-only terms'))
            for row in native_accounting['source_notices']:
                entry['texts'].append(text_file(ROOT / row['path'], first_line=row['first_line'], last_line=row['last_line'], title=row['title']))
        entries.append(entry)
    entries.sort(key=lambda e: (e['name'].lower(), e['version']))
    document = {'format': 1, 'target': 'x86_64-pc-windows-msvc', 'features': [],
                'cargo_lock_sha256': digest((ROOT / 'Cargo.lock').read_bytes()),
                'runtime_tree_sha256': digest((RUN / 'windows-runtime-tree.txt').read_bytes()),
                'supplemental_notices_sha256': digest(supplemental_path.read_bytes()),
                'native_source_notices_sha256': digest((ROOT / ACCOUNTING).read_bytes()),
                'native_graph': graph, 'native_graph_sha256': digest(graph_path.read_bytes()),
                'limitations': ['Selected source/dependency inventory, not a linker-retention inventory or release qualification.',
                               'Component-internal third-party notices, standard-library/CRT attribution and complete corresponding-source review remain open.',
                               'Native source/configuration notices are retained; full correspondence to the active graph has not been established.'],
                'entries': entries, 'objects': objects}
    (OUT / 'catalog.json').write_text(json.dumps(document, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    lines = ['// Generated by dev/scripts/assemble-notices.py. GPL-3.0-only.',
             'const NATIVE_SET_ID: &str = ' + json.dumps(graph['set_id']) + ';',
             'static ENTRIES: &[Entry] = &[']
    for entry in entries:
        quoted = lambda s: json.dumps(s, ensure_ascii=False)
        lines.append('Entry { name: '+quoted(entry['name'])+', version: '+quoted(entry['version'])+', expression: '+quoted(entry['expression'])+', selected: '+quoted(entry['selected'])+', scope: '+quoted(entry['scope'])+', texts: &[')
        for notice in entry['texts']:
            lines.append('Notice { title: '+quoted(notice['title'])+', text: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/licenses/text/'+notice['sha256']+'.txt")) },')
        lines.append('] },')
    lines.append('];')
    (ROOT / 'src/ui/oss_catalog.rs').write_text('\n'.join(lines) + '\n', encoding='utf-8')
    print(f'{len(entries)} entries, {len(objects)} exact-text objects, {sum(o["bytes"] for o in objects.values())} bytes')

if __name__ == '__main__':
    main()

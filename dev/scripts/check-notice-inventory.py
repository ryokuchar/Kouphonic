"""Verify compiled notice objects and their selected-source bindings. No build."""
import hashlib
import json
from pathlib import Path, PureWindowsPath
import re
import tomllib
import tarfile
from native_notice_accounting import ACCOUNTING, load_checked, verify_catalog

ROOT = Path(__file__).resolve().parents[2]
BASE = ROOT / 'assets/licenses'
RUN = ROOT / 'dev/validation/settings-about-motion-20261108'

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def recorded_source(value, workspace):
    relative = PureWindowsPath(value).relative_to(PureWindowsPath(workspace))
    assert '..' not in relative.parts
    return ROOT.joinpath(*relative.parts)


def main():
    catalog = json.loads((BASE / 'catalog.json').read_text(encoding='utf-8'))
    assert catalog['target'] == 'x86_64-pc-windows-msvc' and catalog['features'] == []
    assert sha(ROOT / 'Cargo.lock') == catalog['cargo_lock_sha256']
    assert sha(RUN / 'windows-runtime-tree.txt') == catalog['runtime_tree_sha256']
    assert sha(ROOT / 'native/optional-ffmpeg/host/src/source-set.json') == catalog['native_graph_sha256']
    assert json.loads((ROOT / 'native/optional-ffmpeg/host/src/source-set.json').read_text()) == catalog['native_graph']
    supplemental_path = BASE / 'supplemental-notices.json'
    assert sha(supplemental_path) == catalog['supplemental_notices_sha256']
    supplemental = json.loads(supplemental_path.read_text(encoding='utf-8'))
    native_accounting = load_checked(ROOT)
    assert sha(ROOT / ACCOUNTING) == catalog['native_source_notices_sha256']
    verify_catalog(catalog, native_accounting, ROOT)
    assert supplemental['format'] == 1
    origin_checks = 0
    upstream = json.loads((RUN / 'upstream-results.json').read_text())
    for digest, item in catalog['objects'].items():
        path = BASE / 'text' / (digest + '.txt')
        assert sha(path) == digest and path.stat().st_size == item['bytes'], path
        path.read_bytes().decode('utf-8')
        assert item['origins']
        for origin in item['origins']:
            if origin.startswith('https://'):
                assert any(r.get('url') == origin and r.get('sha256') == digest for r in upstream), origin
            elif origin.endswith(':header'):
                source = (ROOT / origin.removesuffix(':header')).read_bytes().decode('utf-8')
                data = ''.join(line for line in source.splitlines(keepends=True)[:4] if line.startswith('//')).encode('utf-8')
                assert data == path.read_bytes(), origin
            elif origin.endswith(':copyright-disclaimer'):
                source = (ROOT / origin.removesuffix(':copyright-disclaimer')).read_bytes()
                assert source[:source.index(b'*/') + 2] == path.read_bytes(), origin
            elif ':lines:' in origin:
                source, span = origin.rsplit(':lines:', 1)
                first, last = map(int, span.split(':'))
                lines = (ROOT / source).read_bytes().splitlines(keepends=True)
                assert 1 <= first <= last <= len(lines), origin
                assert b''.join(lines[first - 1:last]) == path.read_bytes(), origin
            else:
                assert (ROOT / origin).read_bytes() == path.read_bytes(), origin
            origin_checks += 1
    metadata = json.loads((RUN / 'windows-metadata.json').read_text())
    tree = (RUN / 'windows-runtime-tree.txt').read_text()
    expected = {(m[1], m[2]) for line in tree.splitlines() if (m := re.match(r'([^ ]+) v([^ ]+)', line)) and not m[1].startswith('kouphonic')}
    expected |= {('i-slint-compiler', '1.18.1'), ('SQLite', '3.50.2'), ('FFmpeg', '8.0.3'), ('Opus', '1.6.1')}
    actual = {(entry['name'], entry['version']) for entry in catalog['entries']}
    assert actual == expected, (actual - expected, expected - actual)
    assert len(actual) == len(catalog['entries'])
    packages = {(p['name'], p['version']): p for p in metadata['packages']}
    by_key = {(e['name'], e['version']): e for e in catalog['entries']}
    for item in supplemental['notices']:
        key = (item['package'], item['version'])
        directory = recorded_source(packages[key]['manifest_path'], metadata['workspace_root']).parent
        source = directory / item['path']
        assert sha(source) == item['source_sha256'], source
        origin = source.relative_to(ROOT).as_posix() + f":lines:{item['first_line']}:{item['last_line']}"
        assert origin in catalog['objects'][item['sha256']]['origins'], origin
        assert {'title': item['title'], 'sha256': item['sha256']} in by_key[key]['texts'], key
    archive_checks, archive_texts, missing_archives = 0, 0, []
    for entry in catalog['entries']:
        assert entry['texts']
        for notice in entry['texts']:
            assert notice['sha256'] in catalog['objects']
        key = (entry['name'], entry['version'])
        if key in packages:
            path = recorded_source(packages[key]['manifest_path'], metadata['workspace_root'])
            assert sha(path) == entry['manifest_sha256'], key
            assert tomllib.loads(path.read_text())['package']['license'] == entry['expression'], key
            if entry.get('package_checksum') and packages[key]['source']:
                directory = path.parent
                archive = ROOT / 'dev/cargo-home/registry/cache' / directory.parent.name / (directory.name + '.crate')
                if not archive.exists():
                    missing_archives.append(directory.name)
                    continue
                assert sha(archive) == entry['package_checksum'], key
                with tarfile.open(archive, 'r:gz') as package:
                    vcs = directory / '.cargo_vcs_info.json'
                    if vcs.exists():
                        assert package.extractfile(directory.name + '/.cargo_vcs_info.json').read() == vcs.read_bytes(), key
                    for notice in entry['texts']:
                        for origin in catalog['objects'][notice['sha256']]['origins']:
                            prefix = directory.relative_to(ROOT).as_posix() + '/'
                            if origin.startswith(prefix) and ':' not in origin:
                                relative = origin.removeprefix(prefix)
                                data = package.extractfile(directory.name + '/' + relative).read()
                                assert hashlib.sha256(data).hexdigest() == notice['sha256'], origin
                                archive_texts += 1
                            elif origin.startswith(prefix) and ':lines:' in origin:
                                relative, span = origin.removeprefix(prefix).rsplit(':lines:', 1)
                                first, last = map(int, span.split(':'))
                                data = package.extractfile(directory.name + '/' + relative).read()
                                assert data == (directory / relative).read_bytes(), origin
                                notice_data = b''.join(data.splitlines(keepends=True)[first - 1:last])
                                assert hashlib.sha256(notice_data).hexdigest() == notice['sha256'], origin
                                archive_texts += 1
                archive_checks += 1
    generated = (ROOT / 'src/ui/oss_catalog.rs').read_text(encoding='utf-8')
    assert set(re.findall(r'/text/([a-f0-9]{64})\.txt', generated)) == set(catalog['objects'])
    # Bind every compiled row and its ordered texts, not only the set of hashes:
    # swapping two entries' notices must fail this focused check.
    generator = generated.splitlines()[0]
    assert generator in {
        '// Generated by dev/scripts/assemble-notices.py. GPL-3.0-only.',
        '// Generated by dev/scripts/recipient-bind.py. GPL-3.0-only.',
    }, 'unrecognized notice inventory generator'
    lines = [generator,
             'const NATIVE_SET_ID: &str = ' + json.dumps(catalog['native_graph']['set_id']) + ';',
             'static ENTRIES: &[Entry] = &[']
    quoted = lambda s: json.dumps(s, ensure_ascii=False)
    for entry in catalog['entries']:
        lines.append('Entry { name: '+quoted(entry['name'])+', version: '+quoted(entry['version'])+', expression: '+quoted(entry['expression'])+', selected: '+quoted(entry['selected'])+', scope: '+quoted(entry['scope'])+', texts: &[')
        for notice in entry['texts']:
            lines.append('Notice { title: '+quoted(notice['title'])+', text: include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/licenses/text/'+notice['sha256']+'.txt")) },')
        lines.append('] },')
    lines.append('];')
    assert generated == '\n'.join(lines) + '\n', 'compiled entry/text mapping differs from catalog'
    for source, binding in [('Cargo.toml','binding-cargo.toml'),('Cargo.lock','binding-cargo.lock'),
                            ('native/optional-ffmpeg/host/src/source-set.json','binding-native.json')]:
        assert (ROOT / source).read_bytes() == (BASE / binding).read_bytes(), source
    print(json.dumps({'entries': len(actual), 'exact_text_objects': len(catalog['objects']),
                      'text_bytes': sum(o['bytes'] for o in catalog['objects'].values()),
                      'native_set': catalog['native_graph']['set_id'],
                      'verified_origins': origin_checks, 'locked_registry_archives': archive_checks,
                      'archive_notice_matches': archive_texts, 'missing_registry_archives': missing_archives,
                      'reviewed_supplemental_ranges': len(supplemental['notices']),
                      'native_project_notice_ranges': len(native_accounting['source_notices']),
                      'native_project_notice_files': len({row['path'] for row in native_accounting['source_notices']}),
                      'native_selected_combined_expression': native_accounting['selected_combined_expression'],
                      'result': 'source bindings and exact text hashes verified',
                      'limitations': catalog['limitations']}, indent=2))

if __name__ == '__main__':
    main()

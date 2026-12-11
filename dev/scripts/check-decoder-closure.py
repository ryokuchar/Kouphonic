"""Check public decoder fixtures and optionally the restored historical closure."""
import argparse
from pathlib import Path,PureWindowsPath,PurePosixPath
import json,hashlib

root = Path(__file__).resolve().parents[2]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--public-only', action='store_true')
parser.add_argument('--historical-counts', action='store_true', help='Also require the original D59 count witnesses')
parser.add_argument("--historical-workspace", type=PureWindowsPath,
                    help="Original Windows root recorded in absolute D59 count keys")
args = parser.parse_args()
if args.public_only and args.historical_counts:
    parser.error('--public-only cannot be combined with --historical-counts')
if args.historical_workspace is not None:
    if not args.historical_counts or not args.historical_workspace.is_absolute():
        parser.error('--historical-workspace requires --historical-counts and an absolute Windows root')


def check_public_fixtures(directory):
    size_limit = 1024 * 1024
    manifest = directory / 'SHA256SUMS.tsv'
    expected = set()
    total = maximum = 0
    errors = []
    for line in manifest.read_text(encoding='ascii').splitlines():
        size_text, digest, name = line.split('\t')
        size = int(size_text)
        key = PurePosixPath(name)
        if (not key.parts or key.is_absolute() or '..' in key.parts
                or '\\' in name or ':' in name or key in expected
                or key.as_posix() != name or not 0 < size <= size_limit):
            raise SystemExit(f'Invalid public fixture row: {line}')
        expected.add(key)
        path = directory.joinpath(*key.parts)
        if not path.is_file():
            errors.append(f'missing public input {key}')
            continue
        actual_size = path.stat().st_size
        total += actual_size
        maximum = max(maximum, actual_size)
        if actual_size != size:
            errors.append(f'public input size mismatch {key}: {actual_size}, expected {size}')
        elif hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            errors.append(f'public input identity mismatch {key}')
    actual = {PurePosixPath(path.relative_to(directory).as_posix()) for path in directory.rglob('*')
              if path.is_file() and path not in (manifest, directory / 'README.md')}
    errors.extend(f'unindexed public input {key}' for key in sorted(actual - expected))
    if not expected:
        errors.append('empty public fixture manifest')
    print(f'Public fixtures: {len(expected)} files, {total} bytes, largest {maximum} bytes '
          f'(1 MiB per file), failures: {len(errors)}')
    return errors


bad = check_public_fixtures(root / 'dev/tests/fixtures/decoder-regressions')
if args.public_only:
    for error in bad:
        print(error)
    raise SystemExit(bool(bad))

record = json.loads((root/'dev/fixtures/decoder-closure-20261108/IDENTITIES.json').read_text(encoding='utf-8'))
seen = set()
def locate(s):
 p=PureWindowsPath(s);parts=p.parts
 if p.drive or p.root or '..' in parts or not parts or parts[0]!='dev':raise ValueError('Unsafe fixture key: '+s)
 return root.joinpath(*parts)
for x in record['files']:
 p=PurePosixPath(x['path'])
 if p.is_absolute() or '..' in p.parts or not p.parts or p.parts[0]!='dev' or p in seen:raise SystemExit('Unsafe or duplicate index path')
 seen.add(p);f=root.joinpath(*p.parts)
 if not f.is_file():bad.append('missing '+str(p));continue
 b=f.read_bytes()
 if len(b)!=x['bytes'] or hashlib.sha256(b).hexdigest().upper()!=x['sha256']:bad.append('identity '+str(p))
base='dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/';r70=base+'implementation-r70-vorbis-full-constructor/';r82=base+'implementation-r82-core-rate-floor/';ogg=base+'ogg-continuation-leaf-r1/amendment-r4/'
count_table = r70 + 'COUNT_CASES.tsv'
tables=[r70+n for n in ['CASES.tsv','BOOKS.tsv','COUNT_CASES.tsv','TAIL_CASES.tsv','TAIL_NEGATIVES.tsv','R63_CASES.tsv']]+[r82+n for n in ['VORBIS_CASES_CANONICAL.tsv','PROVIDER_CASES.tsv','PROVIDER_PCM_CASES.tsv','VORBIS_CASES_SF.tsv','VORBIS_CASES.tsv']];references=0
for table in tables:
    if table == count_table and not args.historical_counts:
        continue
    for line in (root / table).read_text(encoding='utf-8-sig').splitlines():
        cells = line.split('\t')
        if table == count_table:
            # Audit the original names separately from the public witnesses.
            if len(cells) != 3:
                raise SystemExit(f'Invalid count fixture row in {table}: {line}')
            key = PureWindowsPath(cells[2])
            if key.anchor:
                if args.historical_workspace is None or not key.is_relative_to(args.historical_workspace):
                    raise SystemExit(f"Supply the original Windows root with --historical-workspace for {table}")
                key = key.relative_to(args.historical_workspace)
            if key.suffix != '.extra':
                raise SystemExit(f'Invalid count fixture key in {table}: {key}')
            keys = (str(key), str(key.with_suffix('.ogg')))
        else:
            keys = (cell for cell in cells if cell.startswith(('dev/', 'dev\\')))
        for key in keys:
            references += 1
            if not locate(key).is_file():
                bad.append('missing table input ' + key)
provider=json.loads((root/(r82+'PROVIDER_INPUTS.json')).read_text(encoding='utf-8-sig'))
for case in provider['cases']:
 for k in ('media','reference'):
  row=case[k];p=locate(row['path'])
  if not p.is_file():bad.append('missing provider '+row['path']);continue
  b=p.read_bytes()
  if len(b)!=row['bytes'] or hashlib.sha256(b).hexdigest().upper()!=row['sha256'].upper():bad.append('provider identity '+row['path'])
for row in json.loads((root/(ogg+'FIXTURE_ORACLE_IDENTITIES_R4.json')).read_text(encoding='utf-8-sig')):
 p=locate(row['path'])
 if not p.is_file():bad.append('missing Ogg fixture '+row['path']);continue
 b=p.read_bytes()
 if len(b)!=row['bytes'] or hashlib.sha256(b).hexdigest().upper()!=row['sha256'].upper():bad.append('Ogg identity '+row['path'])
for row in json.loads((root/(ogg+'NEGATIVE_FIXTURES.json')).read_text(encoding='utf-8-sig')):
 p=root/(ogg+'negative-fixtures')/(row['name']+'.ogg')
 if not p.is_file():bad.append('missing Ogg negative '+row['name']);continue
 b=p.read_bytes()
 if len(b)!=row['bytes'] or hashlib.sha256(b).hexdigest().upper()!=row['sha256'].upper():bad.append('Ogg negative identity '+row['name'])
print('Indexed files:',len(record['files']),'table references:',references,'provider cases:',len(provider['cases']),'failures:',len(bad))
for x in bad:print(x)
raise SystemExit(bool(bad))

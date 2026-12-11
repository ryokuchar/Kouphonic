"""Audit the selected decoder policy and optionally run six synthetic controls.

All new state stays in a fresh local-private/verification directory. This does
not rebind policies, rebuild native images, open audio endpoints or publish data.
"""
from pathlib import Path
import argparse,datetime,hashlib,json,os,re,shutil,subprocess
from matched_runtime import runtime_sources
from private_output import private_output
ROOT=Path(__file__).resolve().parents[2]
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest().upper()
def fact(p):return dict(path=p.relative_to(ROOT).as_posix(),bytes=p.stat().st_size,sha256=sha(p))
def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def audit():
    provider = ROOT / 'src/decoder_provider/ffmpeg.rs'
    selections = re.findall(
        r'#\[path\s*=\s*"(ffmpeg/playback_profile_(\d+)\.rs)"\]\s*'
        r'pub\(crate\) mod playback_profile_1012;',
        provider.read_text(encoding='utf-8'),
    )
    require(len(selections) == 1, 'Expected exactly one native profile selection')
    path, revision = selections[0]
    policy = provider.parent / path
    source = policy.read_text(encoding='utf-8')
    require(
        re.search(r'policy_revision:\s*std::num::NonZeroU32::new\(' + revision + r'\)', source),
        'Selected policy file and revision differ',
    )

    def digest(field):
        match = re.search(
            r'\b' + field + r':\s*\[\s*((?:0x[\da-fA-F]{2}\s*,\s*){31}0x[\da-fA-F]{2})\s*,?\s*\]',
            source,
        )
        require(match is not None, f'Missing 32-byte {field} in {policy.name}')
        return ''.join(re.findall(r'0x([\da-fA-F]{2})', match[1])).upper()

    table = re.search(
        r'const SOURCES\s*:\s*&\[\(&\[u8\],\s*&str\)\]\s*=\s*&\[\s*\n(.*?)\n\s*\];',
        source, re.S,
    )
    require(table is not None and table[1].strip(), f'Missing SOURCES entries in {policy.name}')
    seen = set()
    for line in table[1].splitlines():
        entry = re.fullmatch(r'\s*\(include_bytes!\("([^"]+)"\),\s*"([A-F0-9]{64})"\),\s*', line)
        require(entry is not None, f'Unrecognized SOURCES entry in {policy.name}: {line}')
        relative, expected = entry.groups()
        file = (policy.parent / relative).resolve()
        require(file.is_relative_to(ROOT) and file not in seen,
                f'Invalid or duplicate policy input: {relative}')
        seen.add(file)
        require(file.is_file() and sha(file) == expected,
                f'Native profile policy{revision} source mismatch: {file.relative_to(ROOT).as_posix()}')
    manifest = ROOT / 'native/optional-ffmpeg/host/src/source-set.json'
    require(sha(manifest) == digest('runtime_set_sha256'),
            'Native runtime source-set differs from the selected policy')
    return dict(
        bound_sources=len(seen), all_match=True, policy_revision=int(revision),
        decoder_policy_sha256=digest('decoder_policy_sha256'), policy=fact(policy),
        native_manifest=fact(manifest),
    )
p=argparse.ArgumentParser();p.add_argument('--audit-only',action='store_true');p.add_argument('--exe',type=Path);p.add_argument('--run-name');a=p.parse_args()
if a.audit_only:
 try:
  print(json.dumps(audit(),indent=2))
 except (OSError,ValueError) as error:
  raise SystemExit(str(error)) from None
 raise SystemExit(0)
if not a.exe or not a.run_name or not re.fullmatch(r'[A-Za-z0-9_-]+',a.run_name):p.error('--exe and a safe --run-name are required')
run=private_output(ROOT/'local-private/verification'/a.run_name,area='verification',fresh=True);run.mkdir(parents=True,exist_ok=False)
record=dict(started_utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),physical_output=False)
try:
 record['before']=audit()
 private=ROOT/'local-private/preserved'
 retained_fixtures=private/'dev/target/full-profile-successor-fixtures-20261109-r1'
 fixtures=run/'fixtures';fixtures.mkdir()
 harness=ROOT/'dev/verification/native-profile/harness';matrix=harness/'matrices/APPLICATION.json'
 cases=json.loads(matrix.read_text(encoding='utf-8'))
 require(isinstance(cases,list) and len(cases)==6,'Expected the six selected application controls')
 facts=[]
 for row in cases:
  for role in ['media','oracle','independent_s16']:
   if role in row:
    item=row[role];key=Path(item['path'])
    require(not key.anchor and '..' not in key.parts,f'Invalid fixture path: {key}')
    f=retained_fixtures/key
    if not f.is_file():f=private/key
    require(f.is_file() and f.stat().st_size==item['bytes'] and sha(f)==item['sha256'].upper(),
            f'Missing or mismatched {role}: {key}')
    q=fixtures/key;q.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(f,q);facts.append(fact(q))
 record['fixtures']=facts;record['matrix']=fact(matrix)
 graph_path=ROOT/'native/optional-ffmpeg/host/src/source-set.json'
 graph=json.loads(graph_path.read_text(encoding='utf-8'));images=[]
 # The retained controls and the compiled harness use the same native graph.
 # Preserve the recorded expectation for the original retained control graph.
 expected=private/'dev/target/native-profile-1012-20261109-r1/expected-runtime.json'
 v=json.loads(expected.read_text(encoding='utf-8'))
 require(v['schema']==1 and v['policy_revision']==1012 and v['production_mask']==31
         and sha(harness/'source-set.json')==v['runtime_set_sha256'],
         'The retained synthetic fixture reference differs from its original graph')
 record['retained_expectation']=fact(expected)
 graph_sha256=record['before']['native_manifest']['sha256']
 v.update(policy_revision=record['before']['policy_revision'],set_id=graph['set_id'],runtime_set_sha256=graph_sha256,
          decoder_policy_sha256=record['before']['decoder_policy_sha256'])
 expectation=run/'expected-runtime.json'
 expectation.write_text(json.dumps(v,indent=2)+'\n',encoding='utf-8')
 record['expectation']=fact(expectation)
 native=run/'native/ffmpeg';native.mkdir(parents=True)
 for f,item in runtime_sources(ROOT,graph,graph_sha256):
  q=native/item['name'];shutil.copy2(f,q);row=fact(q)
  require(row['bytes']==item['bytes'] and row['sha256']==item['sha256'].upper(),f'Staged native image changed: {q.name}')
  images.append(row)
 record['native_images']=images
 exe=run/'application_native_smoke.exe';shutil.copy2(a.exe.resolve(),exe);record['image']=fact(exe)
 env=os.environ.copy();env['KOUPHONIC_PROFILE_EXPECTATION']=str(run/'expected-runtime.json');env['KOUPHONIC_PROFILE_FIXTURES']=str(fixtures);env['TEMP']=str(run/'tmp');env['TMP']=env['TEMP'];Path(env['TEMP']).mkdir();env['RUST_BACKTRACE']='1'
 args=[str(exe),'codecs',str(matrix)];record['arguments']=args
 with (run/'stdout.log').open('xb')as stdout,(run/'stderr.log').open('xb')as stderr:
  process=subprocess.Popen(args,cwd=run,env=env,stdout=stdout,stderr=stderr);record['original_pid']=process.pid;record['actual_exit']=process.wait();record['original_wait_completed']=True
 if record['actual_exit']==0:
  payload=json.loads((run/'stdout.log').read_text(encoding='utf-8').splitlines()[-1])
  require(payload['policy']==v['policy_revision'] and payload['original_application_owners'] is True
          and payload['physical_output'] is False and len(payload['checks'])==36,
          'Native control result differs from its required policy, owners or count')
  record['passed_legs']=36;(run/'REPORT.json').write_text(json.dumps(payload,indent=2)+'\n')
 else:raise RuntimeError('Native control returned '+str(record['actual_exit']))
 record['after']=audit()
 require(record['before']==record['after'],'Native profile selection changed during the controls')
 record['status']='passed'
except Exception as e:
 record['status']='failed';record['failure']=repr(e);raise
finally:
 record['finished_utc']=datetime.datetime.now(datetime.timezone.utc).isoformat();(run/'RESULT.json').write_text(json.dumps(record,indent=2)+'\n');print(json.dumps(record,indent=2))

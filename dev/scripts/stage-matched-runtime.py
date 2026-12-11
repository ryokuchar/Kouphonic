"""Stage the exact current four-node graph and verify local evaluation import.

Use a matching release ZIP or verified local runtime inputs.
Existing differing images are preserved and refused.
"""
from pathlib import Path
import argparse,hashlib,json,os,runpy,shutil,subprocess,uuid,wave,zipfile
from matched_runtime import runtime_nodes, runtime_sources
from private_output import private_output
ROOT=Path(__file__).resolve().parents[2]
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest().upper()


def image_matches(image, node):
    return image.stat().st_size == node['bytes'] and sha(image) == node['sha256'].upper()


def runtime_zip_images(path, nodes):
    """Read only the four exact image members and verify all before staging."""
    images = []
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        for node in nodes:
            member = 'native/ffmpeg/' + node['name']
            matches = [entry for entry in entries if entry.orig_filename.casefold() == member.casefold()]
            if len(matches) != 1 or matches[0].orig_filename != member or matches[0].file_size != node['bytes']:
                raise ValueError('Missing, ambiguous or wrong-size release runtime image: ' + member)
            data = archive.read(matches[0])
            if hashlib.sha256(data).hexdigest().upper() != node['sha256'].upper():
                raise ValueError('Release runtime image differs from the active graph: ' + member)
            images.append((data, node))
    return images


def install_verified_release(executable, destination, result):
    target = private_output(destination, area='build')
    runtime = private_output(target.parent / 'native/ffmpeg', area='build')
    runtime_exists = runtime.exists()
    if runtime_exists:
        for row in result['native_images']:
            image = private_output(runtime / Path(row['path']).name, area='build')
            if not image.is_file() or sha(image) != row['sha256']:
                raise RuntimeError(f'Existing native runtime differs or is incomplete: {image}')

    target.parent.mkdir(parents=True, exist_ok=True)
    pending_exe = private_output(
        target.with_name(f'.release-{uuid.uuid4().hex}.tmp'), area='build', fresh=True)
    try:
        with pending_exe.open('xb') as dst, executable.open('rb') as src:
            shutil.copyfileobj(src, dst)
        expected = result['image']['sha256']
        if sha(pending_exe) != expected:
            raise RuntimeError('Release executable differs from the verified image')
        if not runtime_exists:
            pending_runtime = private_output(
                runtime.with_name(f'.ffmpeg-{uuid.uuid4().hex}'), area='build', fresh=True)
            pending_runtime.mkdir(parents=True, exist_ok=False)
            for row in result['native_images']:
                source = ROOT / row['path']
                image = pending_runtime / source.name
                shutil.copyfile(source, image)
                if sha(image) != row['sha256']:
                    raise RuntimeError(f'Release runtime differs from the verified image: {image}')
            pending_runtime.rename(runtime)
        if not target.is_file() or sha(target) != expected:
            try:
                os.replace(pending_exe, target)
            except PermissionError as error:
                raise RuntimeError(
                    f'Cannot replace {target}. If Kouphonic is running from that path, '
                    f'exit it and retry. The verified build is at {executable}.'
                ) from error
    finally:
        pending_exe.unlink(missing_ok=True)


p=argparse.ArgumentParser();p.add_argument('--executable',required=True,type=Path);p.add_argument('--receipt',required=True,type=Path)
p.add_argument('--install-into',type=Path,help='Replace a local Release executable after the staged image passes import verification')
p.add_argument('--runtime-zip',type=Path,help='Import the exact native DLLs from a matching Windows release ZIP')
a=p.parse_args()
exe=private_output(a.executable);assert exe.is_file()and exe.suffix.lower()=='.exe'
receipt=private_output(a.receipt,area='verification',fresh=True)
manifest=ROOT/'native/optional-ffmpeg/host/src/source-set.json'
manifest_bytes=manifest.read_bytes()
manifest_sha256=hashlib.sha256(manifest_bytes).hexdigest().upper()
graph=json.loads(manifest_bytes)
sources=(runtime_zip_images(a.runtime_zip, runtime_nodes(graph)) if a.runtime_zip else
         [(path.read_bytes(), node) for path, node in runtime_sources(ROOT, graph, manifest_sha256)])
out=private_output(exe.parent/'native/ffmpeg')
for _,node in sources:private_output(out/node['name'])
out.mkdir(parents=True,exist_ok=True)
rows=[]
for data,node in sources:
 q=out/node['name']
 if not q.exists():
  with q.open('xb') as output:output.write(data)
 if not image_matches(q,node):
  raise RuntimeError('Staged runtime differs from the active graph: '+node['name'])
 rows.append(dict(path=q.relative_to(ROOT).as_posix(),bytes=q.stat().st_size,sha256=sha(q)))
result=dict(image=dict(path=exe.relative_to(ROOT).as_posix(),bytes=exe.stat().st_size,sha256=sha(exe)),native_images=rows,manifest_sha256=manifest_sha256,application_executed=False,distribution_approval=False)
check=private_output(receipt.with_name(receipt.stem+'-import-check'),area='verification',fresh=True)
check.mkdir(parents=True,exist_ok=False)
check_exe=check/'Kouphonic.exe'
shutil.copyfile(exe,check_exe)
if sha(check_exe)!=result['image']['sha256']:
 raise RuntimeError('Evaluation check executable differs from staged image')
check_native=check/'native/ffmpeg'
check_native.mkdir(parents=True)
for row in rows:
 source=ROOT/row['path']
 dest=check_native/source.name
 shutil.copyfile(source,dest)
 if sha(dest)!=row['sha256']:
  raise RuntimeError('Evaluation check runtime differs from staged image: '+source.name)
fixtures=check/'evaluation-import-fixtures'
folder=fixtures/'folder'
folder.mkdir(parents=True)
flac,pcm,_=runpy.run_path(str(ROOT/'dev/scripts/recipient-fixture.py'))['generate']()
inputs=[fixtures/'single.wav',folder/'other.wav',folder/'native.flac']
for path,samples in zip(inputs[:2],(pcm,pcm[::-1])):
 with wave.open(str(path),'wb') as wav:
  wav.setparams((2,2,48000,0,'NONE','not compressed'))
  wav.writeframes(samples)
inputs[2].write_bytes(flac)
fixture_hashes={path.relative_to(check).as_posix():sha(path) for path in inputs}
temp=check/'tmp'
temp.mkdir()
env=dict(os.environ,TEMP=str(temp),TMP=str(temp))
args=[str(check_exe),'--check-installation','--check-evaluation-import']
with (check/'stdout.log').open('xb') as stdout,(check/'stderr.log').open('xb') as stderr:
 process=subprocess.run(args,cwd=check,env=env,stdout=stdout,stderr=stderr)
passed=(process.returncode==0
        and (check/'stdout.log').read_bytes().splitlines()==[b'EVALUATION_IMPORT_OK file=1 folder=2']
        and all(sha(check/path)==expected for path,expected in fixture_hashes.items()))
check_result=dict(status='passed' if passed else 'failed',actual_exit=process.returncode,
                  executable_sha256=sha(check_exe),input_sha256=fixture_hashes,
                  copy=check.relative_to(ROOT).as_posix())
(check/'result.json').write_text(json.dumps(check_result,indent=2)+'\n',encoding='utf-8')
if not passed:
 raise RuntimeError(f'Evaluation import check failed ({process.returncode}); inspect {check}')
result['import_check']=check_result
with receipt.open('x',encoding='utf-8')as f:f.write(json.dumps(result,indent=2)+'\n')
if a.install_into:
 install_verified_release(exe, a.install_into, result)
print(json.dumps(result,indent=2))

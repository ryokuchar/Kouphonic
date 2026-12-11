# SPDX-License-Identifier: GPL-3.0-only
"""Fresh exact component captures for bounded canonical mono/multichannel Opus.
No independent codec claim: the unchanged archive's official proof is separate.
"""
from pathlib import Path
from array import array
import hashlib, json, math, struct, subprocess, shutil

R = Path(__file__).resolve().parents[2]
W = R / 'dev/target/application-working/opus-multichannel-r1'
N = R / 'dev/target/application-working/opus-avheap-r2'
sha = lambda b: hashlib.sha256(b).hexdigest().upper()
# RFC7845/Vorbis speaker order to native mask order; independently applied to
# decoded interleaved PCM, not passed as a decoder mapping (unlike FFmpeg).
ORDER = [[0], [0,1], [0,2,1], [0,1,2,3], [0,2,1,3,4],
         [0,2,1,5,3,4], [0,2,1,6,5,3,4], [0,2,1,7,5,6,3,4]]

def record(p):
    b = p.read_bytes()
    return dict(path=p.relative_to(R).as_posix(), bytes=len(b), sha256=sha(b))

def save(name, value):
    with (W / name).open('x', encoding='utf8') as f: json.dump(value, f, indent=2)

def run(name, argv):
    with (W / (name + '.log')).open('xb') as f:
        p = subprocess.Popen([str(x) for x in argv], cwd=R, stdout=f, stderr=subprocess.STDOUT)
        code = p.wait()
    save(name + '-result.json', dict(original_pid=p.pid, original_wait_completed=True, argv=[str(x) for x in argv], exit_code=code))
    assert code == 0, name

def packets(data):
    result, pending, at = [], bytearray(), 0
    while at < len(data):
        assert data[at:at+4] == b'OggS'
        count = data[at+26]; body = at+27+count
        for size in data[at+27:body]:
            pending += data[body:body+size]; body += size
            if size < 255: result.append(bytes(pending)); pending.clear()
        at = body
    assert not pending and result[0][:8] == b'OpusHead' and result[1][:8] == b'OpusTags'
    return result

def header_change(data, change):
    data = bytearray(data); count = data[26]; start = 27+count
    end = start+sum(data[27:start]); header = bytearray(data[start:end]); change(header)
    assert len(header) == end-start
    data[start:end] = header; data[22:26] = bytes(4); crc = 0
    for value in data[:end]:
        crc ^= value << 24
        for _ in range(8): crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    data[22:26] = crc.to_bytes(4, 'little')
    return bytes(data)

def main():
    assert (W/'BEFORE.json').exists() and not (W/'reference').exists()
    official = json.loads((W/'CONFORMANCE_SUMMARY.json').read_text()); assert official['all_passed']
    out = W/'reference'; out.mkdir()
    shutil.copyfile(N/'sdk/bin/avutil-60.dll', out/'avutil-60.dll')
    archive = N/'opus-sdk/lib/opus.lib'
    assert record(archive)['sha256'] == '0048F31B80D2C43A00FB00C6AA3EC097960A19DC1420E25AAEE4DB1223CCAE2B'
    assert record(out/'avutil-60.dll')['sha256'] == '3F71B7C9E693166A3E47037F469092E24B697487BFB64AB072B4256F64D960C2'
    cl = ['cl','/nologo','/std:c17','/W4','/WX','/O2','/MT','/I'+str(N/'opus-sdk/include/opus'),'/I'+str(R/'native/optional-ffmpeg/c-heap'),str(R/'dev/tests/opus_multichannel_pcm.c'),str(archive),str(N/'sdk/lib/avutil.lib'),'/Fo'+str(out/'capture.obj'),'/Fe'+str(out/'capture.exe')]
    cmd = W/'reference-build.cmd'
    cmd.write_text('@echo off\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\nif errorlevel 1 exit /b 1\n'+subprocess.list2cmdline(cl)+'\nexit /b %errorlevel%\n')
    run('reference-build',['cmd.exe','/d','/c',cmd])
    matrix = json.loads((R/'dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/ordinary-provider-preparation-r16/OPUS_MATRIX.json').read_text())
    by = {x['id']: x for x in matrix}
    rows, captures, pcm, gains = [], [], {}, []

    def capture(name, source, spec, data=None, targets=None):
        original = R/source['path']; assert record(original)['sha256'] == source['sha256']
        media = original
        if data is not None: media = out/(name+'.opus'); media.write_bytes(data)
        stream = packets(media.read_bytes()); header = stream[0]; channels = header[9]
        packet_file = out/(name+'.bin')
        packet_file.write_bytes(struct.pack('<I',len(header))+header+b''.join(struct.pack('<I',len(x))+x for x in stream[2:]))
        raw = out/(name+'-raw.f32'); run(name+'-component',[out/'capture.exe',packet_file,raw])
        decoded = array('f',raw.read_bytes()); start = spec['preskip']*channels; end = start+spec['presentation_frames']*channels
        assert len(decoded)>=end
        # Reorder by copying original four-byte samples without arithmetic.
        retained = decoded[start:end]; values = array('f',(retained[i+j] for i in range(0,len(retained),channels) for j in ORDER[channels-1]))
        assert all(math.isfinite(x) for x in values) and len(set(values))>min(100,len(values)//2)
        if channels>1 and spec['presentation_frames']>100: assert len({values[j::channels].tobytes() for j in range(channels)})==channels
        presented = out/(name+'-presented.f32'); presented.write_bytes(values.tobytes()); pcm[name] = values
        row = dict(id=name,media=record(media),oracle=record(presented),repr='F32',rate=48000,channels=channels,bits=32,tolerance=0.0,relative_rms=0.0,reference_scope='Exact configured component; official conformance is separate')
        if targets is not None: row['targets'] = targets
        rows.append(row); captures.append(dict(id=name,header=header.hex(),spec=spec,media=record(media),packet_stream=record(packet_file),raw=record(raw),presented=record(presented),speaker_reorder=ORDER[channels-1],component_heap=json.loads((W/(name+'-component.log')).read_text())))

    for channels in range(1,9):
        base = by[f'encoded-c{channels}-n32777-q960-canonical']; s = base['expected_spec']; data = (R/base['media']['path']).read_bytes()
        for gain in [0,1536,-1536]:
            name = f'canonical-c{channels}-gain{gain}'; spec = dict(s,gain_q78=gain)
            changed = None if gain==0 else header_change(data,lambda h: h.__setitem__(slice(16,18),struct.pack('<h',gain)))
            targets = [0,1,311,312,313,960,16388,32776,32777] if gain==0 and channels in [1,3,8] else None
            capture(name,base['media'],spec,changed,targets)
        baseline = pcm[f'canonical-c{channels}-gain0']
        for gain in [1536,-1536]:
            actual = pcm[f'canonical-c{channels}-gain{gain}']; ratio = 10**(gain/5120)
            error = max(abs(a-b*ratio) for a,b in zip(actual,baseline)); wrong_zero = max(abs(a-b) for a,b in zip(actual,baseline)); wrong_double = max(abs(a-b*ratio*ratio) for a,b in zip(actual,baseline))
            assert error<=2e-6 and min(wrong_zero,wrong_double)>0.01
            gains.append(dict(channels=channels,gain_q8=gain,once_only_max_error=error,limit=2e-6,wrong_zero_error=wrong_zero,wrong_double_error=wrong_double))
    for channels in [1,2]:
        base = by[f'family0-c{channels}-v1']; data = (R/base['media']['path']).read_bytes()
        for gain in [0,1536,-1536]:
            name = f'family0-c{channels}-gain{gain}'
            changed = None if gain==0 else header_change(data,lambda h: h.__setitem__(slice(16,18),struct.pack('<h',gain)))
            capture(name,base['media'],dict(base['expected_spec'],gain_q78=gain),changed)
            assert pcm[name] == pcm[f'canonical-c{channels}-gain{gain}']
    for name in ['encoded-c1-n1-q960-canonical','encoded-c1-n959-q960-canonical','encoded-c1-n1921-q960-canonical','encoded-c1-n32777-q120-canonical','encoded-c1-n32777-q2880-canonical']:
        base=by[name]; n=base['expected_spec']['presentation_frames']; capture(name,base['media'],base['expected_spec'],targets=sorted({0,n//2,n-1,n}))
    rows.append(json.loads((N/'QUALIFIED_CODEC_INPUT.json').read_text())[0])
    for name in ['map-c1-forward','map-c2-reverse','map-c3-duplicate','map-c8-silent','map-c8-mixed','gain-c3-q257','gain-c8-q7680','preskip-0','preskip-65535','minor-c3-v2-e333','minor-c8-v15-e64995','family0-c1-v2']:
        source=by[name]['media']; assert record(R/source['path'])['sha256']==source['sha256'];rows.append(dict(id=name+'-unqualified',media=record(R/source['path']),refusal=True,expected='Unsupported'))
    for channels,kind in [(2,'swap'),(3,'swap'),(8,'duplicate'),(8,'silent')]:
        base=by[f'encoded-c{channels}-n32777-q960-canonical']; data=(R/base['media']['path']).read_bytes()
        def change(h):
            if kind=='swap': h[21],h[22]=h[22],h[21]
            else: h[22]=h[21] if kind=='duplicate' else 255
        p=out/f'canonical-streams-c{channels}-{kind}.opus';p.write_bytes(header_change(data,change));rows.append(dict(id=p.stem+'-unqualified',media=record(p),refusal=True,expected='Unsupported'))
    assert len({r['id'] for r in rows})==len(rows)
    save('COHORT_INPUTS.json',rows);save('COMPONENT_CAPTURES.json',captures)
    save('COMPONENT_SUMMARY.json',dict(positive_media=sum(not r.get('refusal',False) for r in rows),refusal_media=sum(r.get('refusal',False) for r in rows),archive=record(archive),tool=record(out/'capture.exe'),gain_controls=gains,all_component_heaps_freed=True,reference_is_not_independent_codec_oracle=True))
    print(json.dumps(dict(positive_media=36,refusal_media=16,component_captures=len(captures))))

if __name__=='__main__': main()

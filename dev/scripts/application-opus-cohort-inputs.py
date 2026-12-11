# GPL-3.0-only. Exact component references for the bounded canonical stereo cohort.
# Standards conformance is separate; these PCM files are not independent oracles.
from pathlib import Path
from array import array
import hashlib, json, math, struct, subprocess, shutil

R = Path(__file__).resolve().parents[2]
W = R / 'dev/target/application-working/opus-cohort-r1'
N = R / 'dev/target/application-working/opus-avheap-r2'
sha = lambda b: hashlib.sha256(b).hexdigest().upper()


def record(p):
    b = p.read_bytes()
    return dict(path=p.relative_to(R).as_posix(), bytes=len(b), sha256=sha(b))


def save(name, value):
    with (W / name).open('x', encoding='utf8') as f:
        json.dump(value, f, indent=2)


def run(name, argv):
    with (W / (name + '.log')).open('xb') as f:
        p = subprocess.Popen([str(x) for x in argv], cwd=R, stdout=f, stderr=subprocess.STDOUT)
        code = p.wait()
    save(name + '-result.json', dict(original_pid=p.pid, original_wait_completed=True, argv=[str(x) for x in argv], exit_code=code))
    assert code == 0, name


def packets(data):
    result, pending, at = [], bytearray(), 0
    while at < len(data):
        assert data[at:at + 4] == b'OggS'
        count = data[at + 26]
        body = at + 27 + count
        for size in data[at + 27:body]:
            pending += data[body:body + size]
            body += size
            if size < 255:
                result.append(bytes(pending)); pending.clear()
        at = body
    assert not pending and result[0][:8] == b'OpusHead' and result[1][:8] == b'OpusTags'
    return result


def main():
    assert (W / 'BEFORE.json').is_file() and not (W / 'reference').exists()
    assert json.loads((R / 'dev/target/application-working/opus-conformance-r1/SUMMARY.json').read_text())['all_passed']
    out = W / 'reference'; out.mkdir()
    shutil.copyfile(N / 'sdk/bin/avutil-60.dll', out / 'avutil-60.dll')
    assert record(out / 'avutil-60.dll')['sha256'] == '3F71B7C9E693166A3E47037F469092E24B697487BFB64AB072B4256F64D960C2'
    archive = N / 'opus-sdk/lib/opus.lib'
    assert record(archive)['sha256'] == '0048F31B80D2C43A00FB00C6AA3EC097960A19DC1420E25AAEE4DB1223CCAE2B'
    cl = ['cl', '/nologo', '/std:c17', '/W4', '/WX', '/O2', '/MT', '/I' + str(N / 'opus-sdk/include/opus'), str(R / 'dev/tests/opus_avheap_pcm.c'), str(archive), str(N / 'sdk/lib/avutil.lib'), '/Fo' + str(out / 'capture.obj'), '/Fe' + str(out / 'capture.exe')]
    cmd = W / 'reference-build.cmd'
    cmd.write_text('@echo off\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\nif errorlevel 1 exit /b 1\n' + subprocess.list2cmdline(cl) + '\nexit /b %errorlevel%\n')
    run('reference-build', ['cmd.exe', '/d', '/c', cmd])
    matrix = json.loads((R / 'dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/ordinary-provider-preparation-r16/OPUS_MATRIX.json').read_text())
    by = {x['id']: x for x in matrix}
    positive = ['encoded-c2-n32777-q960-canonical', 'family0-c2-v1', 'gain-c2-q1536', 'gain-c2-q-1536']
    rows, captures, raw_pcm = [], [], {}
    for name in positive:
        case = by[name]; s = case['expected_spec']; media = R / case['media']['path']
        assert record(media)['sha256'] == case['media']['sha256'] and media.stat().st_size == case['media']['bytes']
        stream = packets(media.read_bytes()); header = stream[0]
        assert header[8] == 1 and header[9] == 2 and s['preskip'] == 312 and s['streams'] == s['coupled'] == 1 and s['mapping'] == [0, 1]
        packet_file = out / (name + '.bin')
        packet_file.write_bytes(struct.pack('<IIi', 0x4b504f50, 2, s['gain_q78']) + b''.join(struct.pack('<I', len(x)) + x for x in stream[2:]))
        capture = out / (name + '-raw.f32')
        run(name + '-component', [out / 'capture.exe', packet_file, capture])
        b = capture.read_bytes(); start = s['preskip'] * 8; end = start + s['presentation_frames'] * 8
        assert len(b) >= end
        presented = out / (name + '-presented.f32'); presented.write_bytes(b[start:end])
        values = array('f', presented.read_bytes()); assert all(math.isfinite(x) for x in values) and len(set(values)) > 60000
        raw_pcm[name] = values
        row = dict(id=name, media=record(media), oracle=record(presented), repr='F32', rate=48000, channels=2, bits=32, tolerance=0.0, relative_rms=0.0, reference_scope='Exact configured libopus component; independent RFC8251 conformance is separate')
        if name == positive[0]: row['targets'] = [0, 1, 311, 312, 313, 960, s['presentation_frames'] // 2, s['presentation_frames'] - 1, s['presentation_frames']]
        rows.append(row)
        captures.append(dict(id=name, header=header.hex(), spec=s, media=record(media), packet_stream=record(packet_file), raw=record(capture), presented=record(presented)))
    base = raw_pcm[positive[0]]
    assert raw_pcm['family0-c2-v1'] == base
    gains = []
    for gain in [1536, -1536]:
        actual = raw_pcm['gain-c2-q' + str(gain)]
        ratio = 10 ** (gain / 5120)
        error = max(abs(a - b * ratio) for a, b in zip(actual, base))
        wrong_zero = max(abs(a - b) for a, b in zip(actual, base))
        wrong_double = max(abs(a - b * ratio * ratio) for a, b in zip(actual, base))
        assert error <= 2e-6 and wrong_zero > 1e-2 and wrong_double > 1e-2
        gains.append(dict(gain_q8=gain, once_only_max_error=error, unchanged_limit=2e-6, wrong_zero_error=wrong_zero, wrong_double_error=wrong_double))
    old = json.loads((N / 'QUALIFIED_CODEC_INPUT.json').read_text())[0]
    rows.append(old)
    for name in ['encoded-c1-n32777-q960-canonical', 'encoded-c3-n32777-q960-canonical', 'map-c2-forward', 'map-c2-reverse', 'map-c2-duplicate', 'map-c2-silent', 'gain-c2-q257', 'preskip-65535']:
        p = R / by[name]['media']['path']; assert record(p)['sha256'] == by[name]['media']['sha256']
        rows.append(dict(id=name + '-still-unqualified', media=record(p), refusal=True, expected='Unsupported'))
    # Valid stereo header, one coupled stream but noncanonical channel order.
    data = bytearray((R / by[positive[0]]['media']['path']).read_bytes())
    count = data[26]; header_at = 27 + count
    data[header_at + 21:header_at + 23] = bytes([1, 0])
    extent = header_at + sum(data[27:header_at]); data[22:26] = bytes(4); crc = 0
    for value in data[:extent]:
        crc ^= value << 24
        for _ in range(8): crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
    data[22:26] = crc.to_bytes(4, 'little')
    swapped = out / 'one-coupled-swapped.opus'; swapped.write_bytes(data)
    rows.append(dict(id='one-coupled-swapped-still-unqualified', media=record(swapped), refusal=True, expected='Unsupported'))
    original_reference = R / by[positive[0]]['independent_reference']['path']
    assert record(original_reference)['sha256'] == by[positive[0]]['independent_reference']['sha256']
    reference = array('f', original_reference.read_bytes()); assert len(reference) == len(base)
    peak = max(abs(a - b) for a, b in zip(base, reference)); rms = math.sqrt(sum((a-b)**2 for a,b in zip(base,reference)) / sum(b*b for b in reference))
    assert peak > 3e-6 and rms > 2e-6
    save('COHORT_INPUTS.json', rows)
    save('COMPONENT_CAPTURES.json', captures)
    save('COMPONENT_SUMMARY.json', dict(exact_adapter_reference_not_independent_codec_oracle=True, family0_family1_PCM_equal=True, gain_controls=gains, preserved_cross_decoder_peak=peak, preserved_cross_decoder_relative_RMS=rms, original_criterion=dict(peak=3e-6, relative_RMS=2e-6), original_criterion_passed=False, positive_media=5, refusal_media=9, capture_tool=record(out / 'capture.exe'), archive=record(archive)))
    print(json.dumps(dict(positive_media=5, refusal_media=9, exact_required_error=0, cross_decoder_criterion_still_failed=True)))


if __name__ == '__main__':
    main()

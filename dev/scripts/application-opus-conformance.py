# GPL-3.0-only. Fresh configured-archive RFC8251 evidence; no product admission.
from pathlib import Path
import hashlib, json, re, shutil, subprocess

R = Path(__file__).resolve().parents[2]
W = R / 'dev/target/application-working/opus-conformance-r1'
SDK = R / 'dev/target/application-working/opus-avheap-r2'
OFFICIAL = R / 'dev/artifacts/opus-official-conformance-20261024-r2'
CANON = R / 'dev/storage/recovered/sqfs-needed-20261106-r1'
VECTORS = CANON / 'archive-20261027-r1-C01/dev/target/opus-official-conformance-20261024-r1/vectors'
SCORER = CANON / 'archive-20261027-r1-D03/dev/artifacts/opus-official-conformance-20261024-r2/official-source/opus_compare.c'
sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest().upper()


def save(name, value):
    with (W / name).open('x', encoding='utf8') as f:
        json.dump(value, f, indent=2)


def run(name, argv, expected=0):
    with (W / (name + '.log')).open('xb') as f:
        p = subprocess.Popen([str(x) for x in argv], cwd=R, stdout=f, stderr=subprocess.STDOUT)
        code = p.wait()
    save(name + '-result.json', dict(argv=[str(x) for x in argv], original_pid=p.pid, original_wait_completed=True, exit_code=code, expected_exit_code=expected))
    assert code == expected, (name, code)
    return (W / (name + '.log')).read_text(errors='replace')


def main():
    assert not W.exists()
    W.mkdir()
    inputs = []
    members = json.loads((OFFICIAL / 'OFFICIAL_MEMBERS.json').read_text())
    for row in members:
        if row['name'].endswith('m.dec'):
            continue
        p = (R / 'dev/target/opus-official-conformance-20261024-r1/vectors' / row['name']) if row['name'].endswith('.bit') else VECTORS / row['name']
        data = p.read_bytes()
        assert len(data) == row['bytes'] and sha(p) == row['sha256'] and hashlib.sha1(data).hexdigest().upper() == row['published_rfc8251_sha1']
        inputs.append(dict(name=row['name'], path=p.relative_to(R).as_posix(), bytes=len(data), sha256=sha(p)))
    assert len(inputs) == 24 and sha(SCORER) == '387E5486B93899B012065F1C71FE27D96EADE36A7C0BD419F03945D124A110C7'
    archive = SDK / 'opus-sdk/lib/opus.lib'
    assert sha(archive) == '0048F31B80D2C43A00FB00C6AA3EC097960A19DC1420E25AAEE4DB1223CCAE2B'
    assert sha(SDK / 'sdk/bin/avutil-60.dll') == '3F71B7C9E693166A3E47037F469092E24B697487BFB64AB072B4256F64D960C2'
    save('PLAN.json', dict(scope='All12 RFC8251 non-m vectors, mono/stereo48000, no trim/gain fitting or scorer threshold changes', scorer='Unmodified official1.5.2 source', range_rule='Every supplied final range must match', application_admission=False, inputs=inputs, opus_archive_sha256=sha(archive), official_source_sha256=sha(SCORER)))
    shutil.copyfile(SDK / 'sdk/bin/avutil-60.dll', W / 'avutil-60.dll')
    shutil.copyfile(SCORER, W / 'opus_compare.c')
    source = R / 'dev/tests/opus_rfc_decode.c'
    cl = ['cl', '/nologo', '/std:c17', '/W4', '/WX', '/O2', '/MT', '/I' + str(SDK / 'opus-sdk/include/opus'), '/I' + str(R / 'native/optional-ffmpeg/c-heap'), str(source), str(archive), str(SDK / 'sdk/lib/avutil.lib'), '/Fo' + str(W / 'opus_rfc_decode.obj'), '/Fe' + str(W / 'opus_rfc_decode.exe')]
    score = ['cl', '/nologo', '/std:c17', '/W3', '/O2', '/MT', '/D_CRT_SECURE_NO_WARNINGS', str(W / 'opus_compare.c'), '/Fo' + str(W / 'opus_compare.obj'), '/Fe' + str(W / 'opus_compare.exe')]
    command = '@echo off\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\nif errorlevel 1 exit /b 1\n' + subprocess.list2cmdline(cl) + '\nif errorlevel 1 exit /b 1\n' + subprocess.list2cmdline(score) + '\nexit /b %errorlevel%\n'
    (W / 'build.cmd').write_text(command)
    run('build', ['cmd.exe', '/d', '/c', W / 'build.cmd'])
    save('TOOLS.json', [dict(path=str(p.relative_to(R)), sha256=sha(p), bytes=p.stat().st_size) for p in [source, SCORER, archive, W / 'opus_rfc_decode.exe', W / 'opus_compare.exe', W / 'avutil-60.dll']])
    by = {x['name']: R / x['path'] for x in inputs}
    results = []
    for n in range(1, 13):
        name = f'testvector{n:02}'
        for channels in [1, 2]:
            stem = f'{name}-c{channels}'
            pcm = W / (stem + '.s16')
            text = run(stem + '-decode', [W / 'opus_rfc_decode.exe', channels, by[name + '.bit'], pcm])
            row = json.loads(text.strip())
            expected_frames = by[name + '.dec'].stat().st_size // 4
            assert row['frames'] == expected_frames and pcm.stat().st_size == expected_frames * channels * 2 and row['range_mismatches'] == 0
            text = run(stem + '-score', [W / 'opus_compare.exe'] + (['-s'] if channels == 2 else []) + ['-r', '48000', by[name + '.dec'], pcm])
            match = re.search(r'quality[^\d-]*(-?\d+(?:\.\d+)?)', text, re.I)
            assert match, text
            row.update(vector=name, quality=float(match[1]), pcm_sha256=sha(pcm), official_score_exit=0, count_pass=True)
            results.append(row)
    # Negative controls test the range and official PCM checks, not the codec.
    bad = bytearray(by['testvector01.bit'].read_bytes()); bad[7] ^= 1
    (W / 'bad-expected-range.bit').write_bytes(bad)
    run('negative-range', [W / 'opus_rfc_decode.exe', 2, W / 'bad-expected-range.bit', W / 'bad-range.s16'], expected=5)
    (W / 'zero.s16').write_bytes(bytes(by['testvector01.dec'].stat().st_size))
    run('negative-score', [W / 'opus_compare.exe', '-s', '-r', '48000', by['testvector01.dec'], W / 'zero.s16'], expected=1)
    save('RESULTS.json', results)
    summary = dict(cases=len(results), all_passed=True, final_range_checks=sum(x['range_packets'] for x in results), final_range_mismatches=0, minimum_printed_quality=min(x['quality'] for x in results), positive_count_score_range_cases=24, negative_controls=2, every_original_wait_completed=True, conformance_scope='Configured archive, raw48k mono/stereo, RFC8251 non-m set only; no Application/container/DSP/output permit')
    save('SUMMARY.json', summary)
    print(json.dumps(summary))


if __name__ == '__main__':
    main()

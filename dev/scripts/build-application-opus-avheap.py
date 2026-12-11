"""GPL-3.0-only. Fresh pinned Opus/avcodec heap routing; no live image overwrite.

The recovered tar has the retained official hash. Existing immutable native
inputs are copied; only this new stage and fresh recovered namespace are edited.
"""
from pathlib import Path
import argparse, hashlib, json, os, shutil, subprocess, tarfile, difflib, sys

R = Path(__file__).resolve().parents[2]
W = R / 'dev/target/application-working/opus-avheap-r2'
RECOVERED = R / 'dev/storage/recovered/application-opus-avheap-r2'
OLD = R / 'dev/target/application-working/c-heap-r1'
TAR = R / 'dev/storage/recovered/sqfs-needed-20261106-r1/archive-20261027-r1-C01/dev/artifacts/opus-libopus-candidate-20261024-r2/download01/opus-1.6.1.tar.gz'
EXPECTED = '6FFCB593207BE92584DF15B32466ED64BBEC99109F007C82205F0194572411A1'
SOURCE_MANIFEST = R / 'dev/artifacts/opus-libopus-candidate-20261024-r2/OPUS_SOURCE.json'
sha = lambda p: hashlib.sha256(p.read_bytes()).hexdigest().upper()
posix = lambda p: '/' + p.drive[0].lower() + p.as_posix()[2:]

def save(p, value):
    with p.open('x', encoding='utf-8') as f: json.dump(value, f, indent=2)

def run(name, argv):
    with (W / (name + '.log')).open('xb') as log:
        result = subprocess.run(argv, cwd=R, stdout=log, stderr=subprocess.STDOUT)
    save(W / (name + '-result.json'), dict(argv=argv, exit_code=result.returncode, original_wait_completed=True))
    if result.returncode: raise RuntimeError(name + ' failed; original log retained')

def prepare():
    assert not W.exists() and not RECOVERED.exists()
    assert sha(TAR) == EXPECTED and shutil.disk_usage(R).free > 20 * 1024**3
    for parent in [R, R/'dev', R/'dev/storage', RECOVERED.parent]:
        assert parent.is_dir() and not parent.is_symlink() and not parent.is_junction()
    W.mkdir(); RECOVERED.mkdir()
    shutil.copyfile(TAR, RECOVERED/'opus-1.6.1.tar.gz')
    assert sha(RECOVERED/'opus-1.6.1.tar.gz') == EXPECTED
    with tarfile.open(RECOVERED/'opus-1.6.1.tar.gz') as archive:
        assert all((m.isfile() or m.isdir()) and (m.name == 'opus-1.6.1' or m.name.startswith('opus-1.6.1/')) for m in archive.getmembers())
        archive.extractall(RECOVERED, filter='data')
    rows = json.loads(SOURCE_MANIFEST.read_text())
    for row in rows:
        p = RECOVERED/row['path']
        assert p.is_file() and p.stat().st_size == row['bytes'] and sha(p) == row['sha256'].upper(), row['path']
    save(RECOVERED/'RECOVERY_RECEIPT.json', dict(original_archive=str(TAR.relative_to(R)), archive_sha256=EXPECTED,
        source_manifest=str(SOURCE_MANIFEST.relative_to(R)), source_manifest_sha256=sha(SOURCE_MANIFEST),
        verified_source_files=len(rows), byte_payload_verified=True, original_metadata_ACL_or_hardlinks_recreated=False))
    # Work on a new ordinary source copy, preserving the recovered before bytes.
    shutil.copytree(RECOVERED/'opus-1.6.1', W/'opus-source')
    diffs=[]
    def edit(p, replacements):
        before=p.read_text(); after=before
        for a,b in replacements:
            assert after.count(a)==1, (p,a)
            after=after.replace(a,b)
        diffs.extend(difflib.unified_diff(before.splitlines(True),after.splitlines(True),fromfile=str(p.relative_to(W)),tofile=str(p.relative_to(W))))
        p.write_text(after,newline='\n')
    edit(W/'opus-source/celt/os_support.h', [
        ('#include <stdlib.h>', '#include <stdlib.h>\n\n/* Matched private build: all Opus wrapper requests use the guarded avutil family. */\n#define KP_OPUS_AVUTIL_ALLOCATOR 1\nvoid *av_malloc(size_t size);\nvoid *av_realloc(void *ptr, size_t size);\nvoid av_free(void *ptr);'),
        ('return malloc(size);','return av_malloc(size);'),
        ('return realloc(ptr, size);','return av_realloc(ptr, size);'),
        ('   free(ptr);','   av_free(ptr);')])
    edit(W/'opus-source/src/opus.c', [('#include "opus_private.h"', '#include "opus_private.h"\n#include "os_support.h"\n\nint kp_opus_avutil_allocator_v1(void) { return KP_OPUS_AVUTIL_ALLOCATOR; }')])
    for a,b in [('source','source'),('build','build'),('sdk','sdk')]: shutil.copytree(OLD/a,W/b)
    edit(W/'source/libavcodec/libopusdec.c', [('unsigned kp_libopus_control_size(void);',
        'extern int kp_opus_avutil_allocator_v1(void);\nunsigned kp_libopus_allocator_v1(void) { return kp_opus_avutil_allocator_v1(); }\nunsigned kp_libopus_control_size(void);')])
    old_opus=R/'dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-format-api-r2/opus-inputs'
    for name in ['Makefile','ffbuild/config.mak']:
        p=W/'build'/name; text=p.read_text().replace(posix(OLD),posix(W)).replace(posix(old_opus),posix(W/'opus-sdk'));p.write_text(text,newline='\n')
    (W/'SOURCE_PATCH.diff').write_text(''.join(diffs),encoding='utf-8')
    save(W/'BEFORE_NATIVE_IMAGES.json',[dict(name=p.name,sha256=sha(p),bytes=p.stat().st_size)for p in sorted((OLD/'sdk/bin').glob('*.dll'))])
    save(W/'OPUS_SOURCE_AFTER.json',[dict(path=p.relative_to(W/'opus-source').as_posix(),sha256=sha(p),bytes=p.stat().st_size)for p in sorted((W/'opus-source').rglob('*'))if p.is_file()])
    print('Prepared fresh Opus heap source; all',len(rows),'retained source hashes match before the three-file patch.')

def opus():
    cmake=str(Path(os.environ['ProgramFiles']) / 'Microsoft Visual Studio/18/Community/Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe')
    args=[cmake,'-S',str(W/'opus-source'),'-B',str(W/'opus-build'),'-G','NMake Makefiles',
        '-DCMAKE_BUILD_TYPE=Release','-DCMAKE_INSTALL_PREFIX='+str(W/'opus-sdk'),'-DBUILD_SHARED_LIBS=OFF',
        '-DOPUS_BUILD_SHARED_LIBRARY=OFF','-DOPUS_BUILD_PROGRAMS=OFF','-DOPUS_BUILD_TESTING=OFF',
        '-DOPUS_STATIC_RUNTIME=ON','-DOPUS_ENABLE_FLOAT_API=ON','-DOPUS_FIXED_POINT=OFF',
        '-DOPUS_FLOAT_APPROX=OFF','-DOPUS_HARDENING=ON','-DOPUS_DRED=OFF','-DOPUS_OSCE=OFF',
        '-DOPUS_CUSTOM_MODES=OFF','-DOPUS_INSTALL_PKG_CONFIG_MODULE=ON']
    lines=['@echo off','setlocal','call "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\Common7\\Tools\\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul','if errorlevel 1 exit /b 1',
        'set TEMP='+str(R/'dev/target/application-working/tmp'),'set TMP=%TEMP%',subprocess.list2cmdline(args),'if errorlevel 1 exit /b 1',
        subprocess.list2cmdline([cmake,'--build',str(W/'opus-build'),'--config','Release','--parallel','2']),'if errorlevel 1 exit /b 1',
        subprocess.list2cmdline([cmake,'--install',str(W/'opus-build'),'--config','Release']),'exit /b %errorlevel%']
    (W/'build-opus.cmd').write_text('\n'.join(lines)+'\n')
    run('opus-build',['cmd.exe','/d','/c',str(W/'build-opus.cmd')])
    print('Built fresh pinned Opus archive:', sha(W/'opus-sdk/lib/opus.lib'))

def codec():
    tools='$root/dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/tools'
    (W/'build-codec.sh').write_text('#!/usr/bin/env bash\nset -eu\nroot="$(pwd)"\nexport PATH="'+tools+'/make-4.4.1-3-x86_64/usr/bin:'+tools+'/nasm-2.16.03-1-x86_64/usr/bin:/usr/bin:$PATH"\nexport TMPDIR="$root/dev/target/application-working/tmp"\nexport LC_ALL=C\ncd "'+posix(W/'build')+'"\nmake -j2 libavcodec/avcodec-62.dll\n',newline='\n')
    (W/'build-codec.cmd').write_text('@echo off\nsetlocal\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\Common7\\Tools\\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul\nif errorlevel 1 exit /b 1\nset MSYS2_PATH_TYPE=inherit\nset TEMP='+str(R/'dev/target/application-working/tmp')+'\nset TMP=%TEMP%\n"%ProgramFiles(x86)%\\msys64\\usr\\bin\\bash.exe" '+posix(W/'build-codec.sh')+'\nexit /b %errorlevel%\n',newline='\n')
    run('codec-build',['cmd.exe','/d','/c',str(W/'build-codec.cmd')])
    sys.path.insert(0,str(R/'dev/scripts'));import ffmpeg_import_library as imp
    dll=W/'build/libavcodec/avcodec-62.dll';exports=imp.parse_exports(dll.read_bytes(),dll.name)
    definition,_=imp.reconcile(exports,(W/'build/libavcodec/avcodec-62.def').read_text(),dll.name)
    (W/'avcodec.def').write_text(definition)
    run('codec-import-library',[str(Path(os.environ['ProgramFiles']) / 'Microsoft Visual Studio/18/Community/VC/Tools/MSVC/14.51.36231/bin/Hostx64/x64/lib.exe'),'/nologo','/machine:x64','/def:'+str(W/'avcodec.def'),'/out:'+str(W/'sdk/lib/avcodec.lib')])
    save(W/'CODEC_IMPORT_AUDIT.json',imp.audit_imports(exports,(W/'sdk/lib/avcodec.lib').read_bytes(),dll.name))
    shutil.copyfile(dll,W/'sdk/bin'/dll.name)
    for name in ['avformat-62.dll','avutil-60.dll']:assert sha(OLD/'sdk/bin'/name)==sha(W/'sdk/bin'/name)
    shutil.copyfile(W/'opus-source/COPYING',W/'sdk/OPUS-COPYING.txt')
    shutil.copyfile(W/'opus-sdk/lib/opus.lib',W/'sdk/lib/opus.lib')
    shutil.copytree(W/'opus-sdk/include/opus',W/'sdk/include/opus')
    print('Rebuilt avcodec with guarded Opus; avformat/avutil preserved:',sha(dll))

def component():
    out=W/'component-r2';out.mkdir()
    shutil.copyfile(W/'sdk/bin/avutil-60.dll',out/'avutil-60.dll')
    assert sha(out/'avutil-60.dll')==sha(OLD/'sdk/bin/avutil-60.dll')
    cl=['cl','/nologo','/std:c17','/W4','/WX','/O2','/MT',
        '/I'+str(W/'opus-sdk/include/opus'),'/I'+str(R/'native/optional-ffmpeg/c-heap'),
        str(R/'dev/tests/opus_avheap.c'),str(W/'opus-sdk/lib/opus.lib'),str(W/'sdk/lib/avutil.lib'),
        '/Fo'+str(out/'opus_avheap.obj'),'/Fe'+str(out/'opus_avheap.exe')]
    cmd=W/'component-build-r2.cmd';cmd.write_text('@echo off\nsetlocal\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\Common7\\Tools\\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul\nif errorlevel 1 exit /b 1\n'+subprocess.list2cmdline(cl)+'\nexit /b %errorlevel%\n')
    run('component-build-r2',['cmd.exe','/d','/c',str(cmd)])
    run('component-run-r2',[str(out/'opus_avheap.exe')])
    dump=str(Path(os.environ['ProgramFiles']) / 'Microsoft Visual Studio/18/Community/VC/Tools/MSVC/14.51.36231/bin/Hostx64/x64/dumpbin.exe')
    run('opus-symbols',[dump,'/symbols',str(W/'opus-sdk/lib/opus.lib')])
    import re
    symbols=(W/'opus-symbols.log').read_text(errors='replace')
    raw=re.findall(r'\bUNDEF\b[^\n]*\|\s*((?:__imp_)?_?(?:malloc|calloc|realloc|free|aligned_malloc|aligned_realloc|aligned_free))\s*$',symbols,re.M)
    assert not raw, raw
    wrapped={n:len(re.findall(r'\bUNDEF\b[^\n]*\|\s*'+n+r'\s*$',symbols,re.M))for n in ['av_malloc','av_realloc','av_free']}
    assert wrapped['av_malloc']>0 and wrapped['av_free']>0
    save(W/'OPUS_ALLOCATOR_SYMBOL_AUDIT.json',dict(archive_sha256=sha(W/'opus-sdk/lib/opus.lib'),raw_allocator_undefined_references=raw,avutil_allocator_undefined_references=wrapped,scope='Configured static archive explicit symbol references; excludes implicit CRT internals/stack/OS and does not qualify all libopus profiles'))
    print((W/'component-run-r2.log').read_text());print(wrapped)

def pcm():
    pcm_inputs()
    out=W/'pcm-component';out.mkdir();shutil.copyfile(W/'sdk/bin/avutil-60.dll',out/'avutil-60.dll')
    cl=['cl','/nologo','/std:c17','/W4','/WX','/O2','/MT','/I'+str(W/'opus-sdk/include/opus'),
        str(R/'dev/tests/opus_avheap_pcm.c'),str(W/'opus-sdk/lib/opus.lib'),str(W/'sdk/lib/avutil.lib'),
        '/Fo'+str(out/'opus_avheap_pcm.obj'),'/Fe'+str(out/'opus_avheap_pcm.exe')]
    cmd=W/'pcm-build.cmd';cmd.write_text('@echo off\nsetlocal\ncall "%ProgramFiles%\\Microsoft Visual Studio\\18\\Community\\Common7\\Tools\\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul\nif errorlevel 1 exit /b 1\n'+subprocess.list2cmdline(cl)+'\nexit /b %errorlevel%\n')
    run('pcm-build',['cmd.exe','/d','/c',str(cmd)])
    for name in ['frozen','qualified']:run('pcm-'+name,[str(out/'opus_avheap_pcm.exe'),str(W/('PCM_'+name.upper()+'.bin')),str(out/(name+'.f32'))])

def pcm_inputs():
    import struct
    base=R/'dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1'
    cases=json.loads((base/'ordinary-provider-preparation-r16/OPUS_MATRIX.json').read_text())
    frozen=next(x for x in cases if x['id']=='encoded-c2-n32777-q960-canonical')
    qualified=json.loads((R/'dev/research/application-opus-r128-inputs/inputs.json').read_text())['fixtures'][0]
    inputs={}
    for name,row in [('frozen',frozen['media']),('qualified',qualified)]:
        p=R/row['path'];b=p.read_bytes();assert sha(p)==row['sha256'].upper()
        packets=[];at=0;pending=bytearray()
        while at<len(b):
            assert b[at:at+4]==b'OggS';count=b[at+26];body=at+27+count
            for n in b[at+27:at+27+count]:
                pending+=b[body:body+n];body+=n
                if n<255:packets.append(bytes(pending));pending.clear()
            at=body
        assert not pending and packets[0][:8]==b'OpusHead' and packets[1][:8]==b'OpusTags'
        header=packets[0];assert header[9]==2
        # The frozen failure is canonical family1, component-only. It remains
        # refused by Application; both inputs use the same explicit 1/1/0,1 map.
        assert (header[18]==0 and len(header)==19) or (name=='frozen' and header[18:]==bytes([1,1,1,0,1]))
        skip=int.from_bytes(header[10:12],'little');gain=int.from_bytes(header[16:18],'little',signed=True)
        output=W/('PCM_'+name.upper()+'.bin');assert not output.exists()
        output.write_bytes(struct.pack('<IIi',0x4b504f50,2,gain)+b''.join(struct.pack('<I',len(x))+x for x in packets[2:]))
        inputs[name]=dict(media=row,family=header[18],preskip=skip,gain_q8=gain,packets=len(packets)-2,presented_frames=32777 if name=='frozen' else 32768)
    save(W/'PCM_INPUTS.json',inputs)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('action',choices=['prepare','opus','codec','component','pcm']);p.add_argument('--stage',default='opus-avheap-r2');a=p.parse_args()
    import re
    assert re.fullmatch(r'opus-avheap-r[1-9][0-9]*',a.stage)
    W=R/'dev/target/application-working'/a.stage;RECOVERED=R/'dev/storage/recovered'/('application-'+a.stage)
    {'prepare':prepare,'opus':opus,'codec':codec,'component':component,'pcm':pcm}[a.action]()

"""GPL-3.0-only. Source-only Windows x64 MSVC native rebuild; never admits runtime.

Explicit tools and preferred sources are inputs. Outputs must be a fresh directory
under this checkout's local-private/native-builds. No preserved SDK is an input.
"""
from pathlib import Path
import argparse, concurrent.futures, datetime, difflib, hashlib, json, os, re, shutil, subprocess, sys
import ffmpeg_import_library as imports
from private_output import private_output

def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest().upper()
def write(p, value):
    with p.open('x', encoding='utf-8', newline='\n') as f:
        f.write(value if isinstance(value,str) else json.dumps(value,indent=2,sort_keys=True)+'\n')
def files(root):
    rows=[]
    for p in sorted(root.rglob('*')):
        if p.is_symlink() or p.is_junction(): raise ValueError('Reparse input: '+str(p))
        if p.is_file(): rows.append(dict(path=p.relative_to(root).as_posix(),bytes=p.stat().st_size,sha256=sha(p)))
    return rows
def posix(p):
    p=p.resolve(); return '/'+p.drive[0].lower()+p.as_posix()[2:]
def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('ffmpeg','opus','vsdevcmd','cmake','bash','make','nasm'):p.add_argument('--'+n,type=Path,required=True)
    p.add_argument('--run-name',required=True);p.add_argument('--jobs',type=int,default=2)
    p.add_argument('--version-suffix',default='',help='Observable recipient modification to av_version_info; numeric ABI unchanged')
    a=p.parse_args(); root=Path(__file__).resolve().parents[2]
    if not re.fullmatch('[A-Za-z0-9_-]+',a.run_name) or not 1<=a.jobs<=32:raise ValueError('run name/jobs')
    if not re.fullmatch('[A-Za-z0-9_.-]{0,64}',a.version_suffix):raise ValueError('version suffix')
    for q in (root,a.ffmpeg,a.opus):
        if re.search(r'[\s"&|<>^%!]',str(q)):raise ValueError('Current MSYS recipe requires source/output root without spaces/metacharacters')
    for n in ('vsdevcmd','cmake','bash','make','nasm'):
        q=getattr(a,n).resolve()
        if not q.is_file() or re.search(r'["&|<>^%!\r\n]',str(q)):raise ValueError('Missing/unsafe tool '+n)
        setattr(a,n,q)
    out=private_output(root/'local-private/native-builds'/a.run_name,area='native-builds',fresh=True)
    out.mkdir(parents=True);(out/'tmp').mkdir();record={'schema':1,'scope':'candidate source-only build; no ordinary admission or legal qualification','started_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'steps':[]}
    def run(name,argv,env,cwd=out):
        log=out/(name+'.log')
        with log.open('xb')as stream:r=subprocess.run([str(x)for x in argv],cwd=cwd,env=env,stdout=stream,stderr=subprocess.STDOUT)
        row={'name':name,'arguments':[str(x)for x in argv],'cwd':str(cwd),'exit_code':r.returncode,'log_sha256':sha(log),'original_wait_completed':True};record['steps'].append(row)
        write(out/(name+'-result.json'),row)
        if r.returncode:raise RuntimeError(name+' failed; see '+str(log))
    try:
        # Only selected build variables are retained, never the complete environment.
        batch=out/'environment.cmd';write(batch,'@echo off\ncall "'+str(a.vsdevcmd)+'" -arch=x64 -host_arch=x64 >nul\nif errorlevel 1 exit /b %errorlevel%\nset\n')
        proc=subprocess.run(['cmd.exe','/d','/c',str(batch)],capture_output=True,check=True)
        env={k.upper():v for k,v in os.environ.items()}
        for line in proc.stdout.decode('utf-8',errors='strict').splitlines():
            if '='in line and not line.startswith('='):
                k,v=line.split('=',1);env[k.upper()]=v
        for k in list(env):
            if k.upper()in {'CL','_CL_','LINK','_LINK_','CFLAGS','CPPFLAGS','LDFLAGS','PKG_CONFIG_PATH','PKG_CONFIG_LIBDIR','FFMPEG_DIR','FFMPEG_MATCHED_SOURCE','CARGO_ENCODED_RUSTFLAGS'}:env.pop(k)
        env.update(TEMP=str(out/'tmp'),TMP=str(out/'tmp'),MSYS2_PATH_TYPE='inherit',VSLANG='1033')
        # MSVC uses the spelling passed by each build system in __FILE__.
        source_prefixes = (str(out), out.as_posix())
        env['CL'] = ' '.join(['/experimental:deterministic', *(
            f'/pathmap:{prefix}=kouphonic-native' for prefix in source_prefixes
        )])
        # Keep MSVC's link.exe ahead of MSYS's unrelated link utility.
        cl=Path(shutil.which('cl.exe',path=env['PATH'])or'')
        if not cl.is_file():raise ValueError('Missing selected cl.exe')
        env['PATH']=';'.join([str(a.make.parent),str(a.nasm.parent),str(cl.parent),str(a.bash.parent),env['PATH']])
        record['tools']={n:{'path':str(getattr(a,n)),'sha256':sha(getattr(a,n))}for n in ('vsdevcmd','cmake','bash','make','nasm')}
        for n in ('cl.exe','link.exe','lib.exe','dumpbin.exe','rc.exe'):
            q=Path(shutil.which(n,path=env['PATH'])or'')
            if not q.is_file():raise ValueError('Missing selected '+n)
            record['tools'][n]={'path':str(q),'sha256':sha(q)}
        record['environment']={k:v for k,v in env.items()if k.upper()in {'CL','INCLUDE','LIB','LIBPATH','VCTOOLSINSTALLDIR','WINDOWSSDKDIR','WINDOWSSDKVERSION','UCRTVERSION','VSCMD_VER','PATH'}}
        write(out/'tools.json',record['tools']);write(out/'build-environment.json',record['environment'])
        shutil.copyfile(Path(__file__),out/'EXECUTED-recipient-native.py')
        shutil.copyfile(Path(imports.__file__),out/'EXECUTED-ffmpeg_import_library.py')
        # Whole explicitly selected compiler/SDK include and library directories
        # are a conservative dependency superset, not a linker-retention claim.
        inputs={}
        for k in ('INCLUDE','LIB'):
            for value in env.get(k,'').split(';'):
                q=Path(value)
                if value and q.is_dir():inputs[str(q.resolve())]=files(q.resolve())
        inputs[str(cl.parent.resolve())]=files(cl.parent.resolve())
        write(out/'compiler-sdk-inputs.json',inputs)
        for name,source in [('ffmpeg-source',a.ffmpeg),('opus-source',a.opus)]:
            source=source.resolve(); before=files(source);write(out/(name+'-input.json'),before);(out/name).mkdir()
            def transfer(row):
                rel=Path(row['path']);dest=out/name/rel;dest.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(source/rel,dest)
            with concurrent.futures.ThreadPoolExecutor(max_workers=8)as pool:list(pool.map(transfer,before))
            if files(out/name)!=before:raise ValueError('source copy changed')
        ff=out/'ffmpeg-source';op=out/'opus-source'
        accounting_path=root/'assets/licenses/native-source-notices.json'
        accounting=json.loads(accounting_path.read_text())
        expressions={k:accounting[k]for k in ('upstream_expression','project_additions_expression','selected_combined_expression')}
        if expressions!={'upstream_expression':'LGPL-2.1-or-later','project_additions_expression':'GPL-3.0-only','selected_combined_expression':'GPL-3.0-only'}:raise ValueError('Native license selection requires review')
        observed=[]
        for q in sorted(ff.rglob('*')):
            if q.is_file()and q.suffix.lower()in ('.c','.h','.asm'):
                data=q.read_bytes()
                for match in re.finditer(rb'/\*.*?\*/',data,re.S):
                    if b'GPL-3.0-only' in match.group():
                        first=data[:match.start()].count(b'\n')+1;last=first+match.group().count(b'\n');text=b''.join(data.splitlines(keepends=True)[first-1:last]);observed.append((q.relative_to(ff).as_posix(),first,last,hashlib.sha256(text).hexdigest()))
        reviewed=[]
        for row in accounting['source_notices']:
            rel=Path(row['path']).relative_to('native/build-inputs/source');q=ff/rel
            if sha(q).lower()!=row['source_sha256']:raise ValueError('Reviewed native notice source changed: '+str(rel))
            reviewed.append((rel.as_posix(),row['first_line'],row['last_line'],row['sha256']))
        if observed!=reviewed:raise ValueError('Native project notice spans changed; review before rebuilding')
        for row in accounting['build_evidence']:
            q=ff/Path(row['path']).relative_to('native/build-inputs/source')
            if sha(q).lower()!=row['source_sha256']:raise ValueError('Reviewed native object selection changed')
        write(out/'native-license-selection.json',{'expressions':expressions,'reviewed_accounting_sha256':sha(accounting_path),'reviewed_accounting':accounting,'observed_project_notice_spans':observed,'qualification':'Selected combined terms; not legal or release qualification'})
        # Reporting-only source change: CONFIG_GPL and optional codec selections
        # are unchanged. Original upstream and project file notices stay intact.
        q=ff/'configure';before=q.read_bytes();anchor=b'    license="LGPL version 2.1 or later"\nfi\n';report=b'\n# Kouphonic selected combined native work; original upstream file grants remain.\nlicense="GPL version 3 only (Kouphonic patched combined work; upstream FFmpeg LGPL version 2.1 or later)"\n'
        if before.count(anchor)!=1:raise ValueError('Configure license selection context')
        q.write_bytes(before if report in before else before.replace(anchor,anchor+report))
        write(out/'license-reporting-change.json',{'path':'configure','before_sha256':hashlib.sha256(before).hexdigest().upper(),'after_sha256':sha(q),'optional_GPL_code_enabled':False,'patch':''.join(difflib.unified_diff(before.decode().splitlines(True),q.read_text().splitlines(True),fromfile='configure-before',tofile='configure-after'))})
        if a.version_suffix:
            q=ff/'libavutil/version.c';b=q.read_bytes();matches=re.findall(rb'return FFMPEG_VERSION(?: "[A-Za-z0-9_.-]+")?;',b);new=b'return FFMPEG_VERSION "-'+a.version_suffix.encode()+b'";'
            if len(matches)!=1:raise ValueError('version modification context')
            old=matches[0]
            q.write_bytes(b.replace(old,new));write(out/'recipient-modification.json',{'path':'libavutil/version.c','before_sha256':hashlib.sha256(b).hexdigest().upper(),'after_sha256':sha(q),'suffix':a.version_suffix,'numeric_ABI_unchanged':True})
        write(out/'ffmpeg-source-used.json',files(ff));write(out/'opus-source-used.json',files(op))
        env.update(KR_OUT=posix(out),KR_SOURCE=posix(ff),KR_OPUS=posix(out/'opus-sdk'),KR_JOBS=str(a.jobs))
        common=['--toolchain=msvc','--arch=x86_64','--target-os=win32','--enable-shared','--disable-static','--disable-autodetect','--disable-programs','--disable-doc','--disable-debug','--disable-everything','--disable-network','--disable-avdevice','--disable-avfilter','--disable-swscale','--disable-gpl','--disable-nonfree','--disable-version3','--extra-cflags=-MT','--extra-ldflags=-verbose:lib']
        def shell(name,body):
            q=out/(name+'.sh');write(q,'#!/usr/bin/env bash\nset -eu\nexport LC_ALL=C TMPDIR="$KR_OUT/tmp"\n'+body+'\n');run(name,[a.bash,posix(q)],env)
        # FFmpeg exposes these options verbatim through its version API.
        bootstrap=common+['--prefix=../bootstrap-sdk','--enable-avutil','--disable-avcodec','--disable-avformat','--disable-swresample','--disable-libopus']
        import shlex
        shell('bootstrap','mkdir "$KR_OUT/bootstrap-build"\ncd "$KR_OUT/bootstrap-build"\n"$KR_SOURCE/configure" '+' '.join(shlex.quote(x)for x in bootstrap)+'\nmake -j"$KR_JOBS"\nmake install')
        def reconcile(sdk,build,label):
            ledger=[]
            for dll in sorted((sdk/'bin').glob('*.dll')):
                stem=re.sub('-[0-9]+$','',dll.stem);orig=build/('lib'+stem)/(dll.stem+'.def')
                ex=imports.parse_exports(dll.read_bytes(),dll.name);text,rows=imports.reconcile(ex,orig.read_text(),dll.name)
                dest=out/(label+'-'+stem+'.def');write(dest,text);lib=sdk/'lib'/(stem+'.lib');lib.parent.mkdir(exist_ok=True)
                if lib.exists():shutil.copyfile(lib,out/(label+'-'+stem+'-original.lib'));lib.unlink()
                run(label+'-'+stem+'-import-library',[record['tools']['lib.exe']['path'],'/nologo','/machine:x64','/def:'+str(dest),'/out:'+str(lib)],env)
                audit=imports.audit_imports(ex,lib.read_bytes(),dll.name);ledger.append({'dll':dll.name,'dll_sha256':sha(dll),'exports':rows,'library_sha256':sha(lib),'audit':audit})
            if not ledger:raise ValueError('No produced DLLs')
            write(out/(label+'-import-audit.json'),ledger)
        reconcile(out/'bootstrap-sdk',out/'bootstrap-build','bootstrap')
        opts=['-DCMAKE_BUILD_TYPE=Release','-DCMAKE_INSTALL_PREFIX='+str(out/'opus-sdk'),'-DBUILD_SHARED_LIBS=OFF','-DOPUS_BUILD_SHARED_LIBRARY=OFF','-DOPUS_BUILD_PROGRAMS=OFF','-DOPUS_BUILD_TESTING=OFF','-DOPUS_STATIC_RUNTIME=ON','-DOPUS_ENABLE_FLOAT_API=ON','-DOPUS_FIXED_POINT=OFF','-DOPUS_FLOAT_APPROX=OFF','-DOPUS_HARDENING=ON','-DOPUS_DRED=OFF','-DOPUS_OSCE=OFF','-DOPUS_CUSTOM_MODES=OFF','-DOPUS_INSTALL_PKG_CONFIG_MODULE=ON']
        run('opus-configure',[a.cmake,'-S',op,'-B',out/'opus-build','-G','NMake Makefiles',*opts],env)
        run('opus-build',[a.cmake,'--build',out/'opus-build','--config','Release','--parallel',str(a.jobs)],env)
        run('opus-install',[a.cmake,'--install',out/'opus-build','--config','Release'],env)
        pkg=out/'pkg-config-opus';write(pkg,'''#!/usr/bin/env bash
set -eu
case "$*" in
 '--version') printf '1.0\\n';;
 '--exists --print-errors opus') test -f "$KR_OPUS/lib/opus.lib";;
 '--cflags --static opus') printf -- '-I%s/include/opus\\n' "$KR_OPUS";;
 '--libs --static opus') printf -- '-L%s/lib -lopus -L%s/bootstrap-sdk/lib -lavutil\\n' "$KR_OPUS" "$KR_OUT";;
 '--variable=includedir --static opus') printf '%s/include\\n' "$KR_OPUS";;
 *) printf 'Unsupported pkg-config query: %s\\n' "$*" >&2; exit 1;;
esac
''')
        final=common+['--prefix=../sdk','--enable-avformat','--enable-avcodec','--enable-avutil','--enable-swresample','--enable-protocol=file','--enable-demuxer=aac,mov,ogg,wv,wav,flac','--enable-decoder=flac,aac,alac,libopus,wavpack,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_f64le','--enable-parser=aac,opus,flac','--enable-libopus','--pkg-config=../pkg-config-opus','--pkg-config-flags=--static']
        shell('ffmpeg','chmod +x "$KR_OUT/pkg-config-opus"\nmkdir "$KR_OUT/ffmpeg-build"\ncd "$KR_OUT/ffmpeg-build"\n"$KR_SOURCE/configure" '+' '.join(shlex.quote(x)for x in final)+'\nmake -j"$KR_JOBS"\nmake install')
        reconcile(out/'sdk',out/'ffmpeg-build','final')
        write(out/'sdk-files.json',files(out/'sdk'))
        write(out/'build-products.json',{name:files(out/name)for name in ('bootstrap-build','ffmpeg-build','opus-build')})
        if files(ff)!=json.loads((out/'ffmpeg-source-used.json').read_text())or files(op)!=json.loads((out/'opus-source-used.json').read_text()):raise ValueError('Native source changed during build')
        record.update(status='built',bootstrap_binary_input=False,source_only=True)
    except BaseException as e:record.update(status='failed',error=repr(e));raise
    finally:
        record['finished_utc']=datetime.datetime.now(datetime.timezone.utc).isoformat();write(out/'RESULT.json',record)
if __name__=='__main__':main()

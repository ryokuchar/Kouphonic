// SPDX-License-Identifier: GPL-3.0-only
// Actual adapter constructor/AVIO/codec/read/seek on one exact SDK; not host admission.
use super::*;
use std::{mem::size_of, path::PathBuf};
struct Memory {
    audio: Vec<u8>,
    header: Option<[u8; 10]>,
    start: u64,
    reads: Vec<(u64, u32)>,
    read_starts: Vec<u64>,
    calls: usize,
    eof_calls: usize,
    fault: bool,
    cancel_on_fault: bool,
    handle: u64,
}
impl Memory {
    fn new(audio: Vec<u8>, tag: Option<(u8, u32)>) -> Self {
        let (header, start) = tag.map_or((None, 0), |(version, body)| {
            let mut h = [b'I', b'D', b'3', version, 0, 0, 0, 0, 0, 0];
            for i in 0..4 {
                h[9 - i] = ((body >> (i * 7)) & 127) as u8;
            }
            (Some(h), u64::from(body) + 10)
        });
        Self {
            audio,
            header,
            start,
            reads: Vec::new(),
            read_starts: Vec::new(),
            calls: 0,
            eof_calls: 0,
            fault: false,
            cancel_on_fault: false,
            handle: 0,
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read),
            length: self.start + self.audio.len() as u64,
        }
    }
    fn no_body_reads(&self) {
        for (index, &(at, n)) in self.reads.iter().enumerate() {
            assert!(n <= 32768);
            if self.header.is_some() {
                assert!(
                    at + u64::from(n) <= 10 || at >= self.read_starts[index],
                    "Opaque body read {at}+{n}, start {}",
                    self.start
                );
            }
        }
    }
}
unsafe extern "C" fn read(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.calls += 1;
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    let length = m.start + m.audio.len() as u64;
    if at == length {
        m.eof_calls += 1;
        return EOF;
    }
    if m.fault {
        if m.cancel_on_fault {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 1117;
        }
        return IO;
    }
    let n = u64::from(cap).min(length.saturating_sub(at)) as usize;
    if n == 0 {
        return IO;
    }
    m.reads.push((at, n as u32));
    m.read_starts.push(m.start);
    if let Some(header) = m.header {
        if at < 10 && at + n as u64 <= 10 {
            unsafe {
                ptr::copy_nonoverlapping(header.as_ptr().add(at as usize), out, n);
                *actual = n as u32;
            }
            return OK;
        }
        if at < m.start {
            unsafe {
                *cause = 1117;
            }
            return IO;
        }
    }
    let offset = (at - m.start) as usize;
    if offset + n > m.audio.len() {
        return IO;
    }
    unsafe {
        ptr::copy_nonoverlapping(m.audio.as_ptr().add(offset), out, n);
        *actual = n as u32;
    }
    OK
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_MONO_ADTS_FIXTURES").unwrap())
}
fn native_origins() {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
    }
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
    for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
        let wide = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!module.is_null());
        let mut path = [0u16; 32768];
        let n =
            unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
        assert!(n > 0 && n < path.len());
        let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
        assert_eq!(
            std::fs::canonicalize(&actual).unwrap(),
            std::fs::canonicalize(root.join(name)).unwrap()
        );
        println!("D12_ACTUAL_CODEC_ORIGIN {name} {}", actual.display());
    }
}
fn suffix(d: &mut Decoder, oracle: &[f32], start: u64, double: bool) {
    let channels = d.spec.channels as usize;
    let total = oracle.len() / channels;
    let mut at = start as usize;
    for _ in 0..10000 {
        let mut data = [f64::from_bits(0x4242424242424242); 1024];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: if double { F64 } else { 0 },
            data: data.as_mut_ptr().cast(),
            capacity_bytes: (512 * channels * if double { 8 } else { 4 }) as u64,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { d.read(&mut pcm, &mut spec) }.unwrap();
        if status == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            assert_eq!(d.info.flags & TRIM_KNOWN, 0);
            return;
        }
        assert_eq!(status, OK);
        assert_eq!(pcm.start_frame, at as u64);
        assert!(pcm.frames > 0);
        assert_eq!(pcm.representation, if double { F64 } else { F32 });
        for i in 0..pcm.frames as usize * channels {
            let actual = if double {
                data[i]
            } else {
                (unsafe { *data.as_ptr().cast::<f32>().add(i) }) as f64
            };
            assert!(
                (actual - f64::from(oracle[at * channels + i])).abs() <= 4e-5,
                "sample {} actual {actual} independent {}",
                at * channels + i,
                oracle[at * channels + i]
            );
        }
        at += pcm.frames as usize;
    }
    panic!("Missing actual native EOF")
}
#[test]
fn d12_real_all_adts_configs_tag_versions_sparse_extents_pcm_seek_eof_and_size_only() {
    native_origins();
    let root = root();
    let mut cases = 0;
    let mut legs = 0;
    for channels in [1, 2] {
        for rate in [
            96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
        ] {
            let name = format!("adts-c{channels}-r{rate}");
            let audio = std::fs::read(root.join(format!("{name}.aac"))).unwrap();
            let oracle = std::fs::read(root.join(format!("{name}.reference.f32")))
                .unwrap()
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>();
            let total = (oracle.len() / channels) as u64;
            let mut tags = vec![None];
            for version in [2, 3, 4] {
                for body in [0, 268435455] {
                    tags.push(Some((version, body)));
                }
            }
            if channels == 2 && rate == 48000 {
                for version in [2, 3, 4] {
                    for body in [1, 262143, 262144, 262145] {
                        tags.push(Some((version, body)));
                    }
                }
            }
            for tag in tags {
                let mut memory = Memory::new(audio.clone(), tag);
                let mut d = Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO)
                    .unwrap_or_else(|e| panic!("{name} {tag:?}: {e:?}"));
                assert_eq!(
                    (d.info.container, d.info.codec, d.info.profile),
                    (ADTS, CODEC_AAC_LC, 1)
                );
                assert_eq!(
                    (d.spec.sample_rate, d.spec.channels, d.spec.speaker_mask),
                    (rate, channels as u32, if channels == 1 { 4 } else { 3 })
                );
                assert_eq!(d.info.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
                let opaque = (&mut *d.io as *mut Io).cast();
                let calls = memory.reads.len();
                assert_eq!(
                    unsafe { seek_io(opaque, 0, sys::AVSEEK_SIZE) },
                    audio.len() as i64
                );
                for whence in [0, 1, 2, sys::AVSEEK_FORCE] {
                    assert_eq!(unsafe { seek_io(opaque, 0, whence) }, -38);
                }
                assert_eq!(memory.reads.len(), calls);
                if let Some(_) = tag {
                    assert_eq!(&memory.reads[..3], &[(0, 7), (7, 3), (memory.start, 7)]);
                } else {
                    assert_eq!(memory.reads[0], (0, 7));
                }
                for double in [false, true] {
                    if double {
                        assert_eq!(d.seek(0).unwrap(), OK);
                    }
                    suffix(&mut d, &oracle, 0, double);
                    legs += 1;
                    for target in [0, 1, 1023, 1024, total - 1, total] {
                        assert_eq!(d.seek(target).unwrap(), OK);
                        suffix(&mut d, &oracle, target, double);
                        legs += 1;
                    }
                }
                assert!(memory.eof_calls > 0);
                memory.no_body_reads();
                drop(d);
                cases += 1;
            }
        }
    }
    assert_eq!((cases, legs), (180, 2520));
    println!(
        "D12_NATIVE cases={cases} real_encoded_configs=24 full_suffix_EOF_legs={legs} no_opaque_body_reads=true logical_size_only=true max_sparse_tag_bytes=268435455"
    );
}
#[test]
fn d12_native_malformed_profile_io_cancel_sticky_and_failure_metadata() {
    let audio = std::fs::read(root().join("adts-c2-r48000.aac")).unwrap();
    let mut cases = 0;
    for mode in 0..8 {
        let mut memory = Box::new(Memory::new(audio.clone(), Some((4, 16))));
        let expected = match mode {
            0 => {
                memory.header.as_mut().unwrap()[3] = 5;
                UNSUPPORTED
            }
            1 => {
                memory.header.as_mut().unwrap()[4] = 255;
                UNSUPPORTED
            }
            2 => {
                memory.header.as_mut().unwrap()[6] = 0x80;
                UNSUPPORTED
            }
            3 => {
                memory.header.as_mut().unwrap()[5] = 1;
                INVALID
            }
            4 => {
                memory.header.as_mut().unwrap()[5] = 0x10;
                INVALID
            }
            5 => {
                memory.header.as_mut().unwrap()[6..10].fill(127);
                INVALID
            }
            6 => {
                memory.fault = true;
                IO
            }
            _ => {
                memory.fault = true;
                memory.cancel_on_fault = true;
                IO
            }
        };
        let source = memory.source();
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        memory.handle = id;
        let mut info = StreamInfo {
            size: size_of::<StreamInfo>() as u32,
            ..Default::default()
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(
            unsafe { crate::stream_info(id, &mut info, &mut spec) },
            expected,
            "mode{mode}"
        );
        let calls = memory.calls;
        let mut bytes = [0xa5; 8192];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: 0,
            data: bytes.as_mut_ptr(),
            capacity_bytes: 8192,
            frames: 77,
            representation: 0,
            start_frame: 88,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, expected);
        assert!(bytes.iter().all(|b| *b == 0xa5));
        assert_eq!(
            (pcm.frames, pcm.representation, pcm.start_frame),
            (77, 0, 88)
        );
        assert_eq!(unsafe { crate::seek(id, 0) }, expected);
        assert_eq!(memory.calls, calls);
        assert_eq!(unsafe { crate::close(id) }, OK);
        memory.no_body_reads();
        cases += 1;
    }
    assert_eq!(cases, 8);
    println!(
        "D12_NATIVE_FAILURE cases={cases} unchanged_destination_frames_start=true sticky_no_after_failure_source_reads=true completed_IO_over_native_cancel=true"
    );
}
#[test]
fn d12_native_seek_rejects_new_equal_spec_header_and_logical_descriptor() {
    let audio = std::fs::read(root().join("adts-c2-r48000.aac")).unwrap();
    let mut end = 0;
    let mut last = 0;
    while end < audio.len() {
        last = (((audio[end + 3] & 3) as usize) << 11)
            | ((audio[end + 4] as usize) << 3)
            | ((audio[end + 5] >> 5) as usize);
        end += last;
    }
    assert_eq!(end, audio.len());
    for mode in 0..3 {
        let tag = if mode == 0 { None } else { Some((3, 16)) };
        let mut memory = Box::new(Memory::new(audio.clone(), tag));
        let source = memory.source();
        let original_length = source.length;
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        memory.handle = id;
        let mut info = StreamInfo {
            size: size_of::<StreamInfo>() as u32,
            ..Default::default()
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(unsafe { crate::stream_info(id, &mut info, &mut spec) }, OK);
        let mut data = [0u8; 8192];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: data.as_mut_ptr(),
            capacity_bytes: 8192,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
        assert!(pcm.frames > 0);
        match mode {
            0 => memory.audio[2] ^= 2, // ADTS private bit: equal decoded configuration.
            1 => memory.header.as_mut().unwrap()[3] = 2, // Same view/config, different original envelope.
            _ => {
                memory.start += last as u64;
                let length = memory.audio.len();
                memory.audio.truncate(length - last);
                let body = memory.start - 10;
                for i in 0..4 {
                    memory.header.as_mut().unwrap()[9 - i] = ((body >> (i * 7)) & 127) as u8;
                }
            }
        }
        assert_eq!(memory.start + memory.audio.len() as u64, original_length);
        assert_eq!(unsafe { crate::seek(id, 73) }, INVALID);
        let calls = memory.calls;
        data.fill(0xa5);
        pcm.frames = 77;
        pcm.representation = 0;
        pcm.start_frame = 88;
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        assert_eq!(
            (pcm.frames, pcm.representation, pcm.start_frame),
            (77, 0, 88)
        );
        assert!(data.iter().all(|b| *b == 0xa5));
        assert_eq!(unsafe { crate::seek(id, 0) }, INVALID);
        assert_eq!(memory.calls, calls);
        assert_eq!(unsafe { crate::close(id) }, OK);
        memory.no_body_reads();
    }
    println!(
        "D12_NATIVE_SEEK new_equal_spec_source_changes=3 unchanged_failed_read_bytes_frames_start=true sticky_no_after_failure_callbacks=true original_length_unchanged=true"
    );
}

#[path = "ffmpeg_id3_footer_20261102.rs"]
mod footer_acquisition;

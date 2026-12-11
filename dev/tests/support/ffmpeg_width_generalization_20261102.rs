// GPL-3.0-only. D06 raw-codec proof precedes production profile gate changes.
use super::*;
use std::{mem::size_of, path::PathBuf};
fn root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_D_WIDTH_FIXTURES").expect("Admit exact D06 manifest first"),
    )
}
fn native_origins() {
    #[cfg(windows)]
    {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let expected = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let count = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!((1..path.len()).contains(&(count as usize)));
            let actual = PathBuf::from(OsString::from_wide(&path[..count as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(expected.join(name)).unwrap()
            );
            println!("D06_ACTUAL_CODEC_ORIGIN {name} {}", actual.display());
        }
    }
}
struct Native {
    context: *mut sys::AVCodecContext,
    frame: *mut sys::AVFrame,
    packet: *mut sys::AVPacket,
}
impl Drop for Native {
    fn drop(&mut self) {
        unsafe {
            sys::av_packet_free(&mut self.packet);
            sys::av_frame_free(&mut self.frame);
            sys::avcodec_free_context(&mut self.context);
        }
    }
}
// Isolated diagnostic only: original Apple packets/cookie -> the exact SDK codec.
// This does not change or override production container/profile admission.
fn raw_alac(stem: &str, channels: usize) -> (Vec<i32>, Option<i32>) {
    let root = root();
    let cookie = std::fs::read(root.join(format!("{stem}.cookie"))).unwrap();
    let bytes = std::fs::read(root.join(format!("{stem}.packets"))).unwrap();
    unsafe {
        let codec = sys::avcodec_find_decoder(sys::AVCodecID::AV_CODEC_ID_ALAC);
        assert!(!codec.is_null());
        let owner = Native {
            context: sys::avcodec_alloc_context3(codec),
            frame: sys::av_frame_alloc(),
            packet: sys::av_packet_alloc(),
        };
        assert!(!owner.context.is_null() && !owner.frame.is_null() && !owner.packet.is_null());
        let extra = sys::av_mallocz(36 + sys::AV_INPUT_BUFFER_PADDING_SIZE as usize).cast::<u8>();
        assert!(!extra.is_null());
        ptr::copy_nonoverlapping(
            [0, 0, 0, 36, b'a', b'l', b'a', b'c', 0, 0, 0, 0].as_ptr(),
            extra,
            12,
        );
        ptr::copy_nonoverlapping(cookie.as_ptr(), extra.add(12), cookie.len());
        (*owner.context).extradata = extra;
        (*owner.context).extradata_size = 36;
        assert_eq!(sys::avcodec_open2(owner.context, codec, ptr::null_mut()), 0);
        assert_eq!((*owner.context).bits_per_raw_sample, i32::from(cookie[5]));
        assert_eq!(
            (*owner.context).sample_fmt,
            sys::AVSampleFormat::AV_SAMPLE_FMT_S32P
        );
        assert_eq!(
            (*owner.context).ch_layout.u.mask,
            if channels == 1 { 4 } else { 3 }
        );
        let mut out = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let size = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let count = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
            at += 8;
            assert_eq!(sys::av_new_packet(owner.packet, size as i32), 0);
            ptr::copy_nonoverlapping(bytes[at..at + size].as_ptr(), (*owner.packet).data, size);
            at += size;
            let status = sys::avcodec_send_packet(owner.context, owner.packet);
            sys::av_packet_unref(owner.packet);
            if status < 0 {
                return (out, Some(status));
            }
            let status = sys::avcodec_receive_frame(owner.context, owner.frame);
            if status < 0 {
                return (out, Some(status));
            }
            assert_eq!((*owner.frame).nb_samples as usize, count);
            assert_eq!(
                (*owner.frame).format,
                sys::AVSampleFormat::AV_SAMPLE_FMT_S32P as i32
            );
            for n in 0..count {
                for ch in 0..channels {
                    let plane = *(*owner.frame).extended_data.add(ch);
                    out.push(ptr::read_unaligned(plane.cast::<i32>().add(n)));
                }
            }
            sys::av_frame_unref(owner.frame);
        }
        assert_eq!(sys::avcodec_send_packet(owner.context, ptr::null()), 0);
        assert_eq!(
            sys::avcodec_receive_frame(owner.context, owner.frame),
            sys::AVERROR_EOF
        );
        (out, None)
    }
}
#[test]
fn d06_raw_matched_sdk_alac20_and_alac32_are_independently_classified() {
    native_origins();
    let mut passed = 0;
    let mut unsupported = 0;
    for bits in [20, 32] {
        for channels in [1, 2] {
            for rate in [8000, 48000, 96000] {
                for total in [37, 4099, 32777] {
                    let stem = format!("alac-c{channels}-b{bits}-r{rate}-n{total}");
                    let (actual, error) = raw_alac(&stem, channels);
                    let oracle = std::fs::read(root().join(format!("{stem}.i32")))
                        .unwrap()
                        .chunks_exact(4)
                        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
                        .collect::<Vec<_>>();
                    if bits == 32 && channels == 2 {
                        assert_eq!(error, Some(sys::AVERROR_PATCHWELCOME), "{stem}");
                        let prefix = if total == 37 {
                            0
                        } else if total == 4099 {
                            4096
                        } else {
                            32768
                        };
                        assert_eq!(actual.len(), prefix * channels);
                        assert_eq!(actual, oracle[..actual.len()]);
                        println!(
                            "D06_PINNED_ALAC32_STEREO_DEFECT {stem} correct_prefix={prefix} error=AVERROR_PATCHWELCOME"
                        );
                        unsupported += 1;
                    } else {
                        assert_eq!(error, None, "{stem}");
                        assert_eq!(actual, oracle, "{stem}");
                        passed += 1;
                    }
                }
            }
        }
    }
    assert_eq!((passed, unsupported), (27, 9));
    println!(
        "D06_RAW_CODEC exact_original_pcm={passed} evidenced_alac32_stereo_defect={unsupported}"
    );
}

struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    max_read: usize,
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let memory = unsafe { &mut *context.cast::<Memory>() };
    memory.calls += 1;
    memory.max_read = memory.max_read.max(cap as usize);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if at == memory.bytes.len() as u64 {
        return EOF;
    }
    if at > memory.bytes.len() as u64 {
        return IO;
    }
    let length = (cap as usize).min(memory.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(memory.bytes.as_ptr().add(at as usize), out, length);
        *actual = length as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            max_read: 0,
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read_at),
            length: self.bytes.len() as u64,
        }
    }
}
#[test]
fn d06_production_widths_original_integer_precision_count_trim_seek_and_eof() {
    native_origins();
    let root = root();
    let rows = std::fs::read_to_string(root.join("cases.tsv")).unwrap();
    let mut profiles = [0; 3];
    let mut legs = 0;
    for row in rows.lines() {
        let columns = row.split('\t').collect::<Vec<_>>();
        assert_eq!(columns.len(), 9);
        let number = |i: usize| columns[i].parse::<u64>().unwrap();
        let channels = number(4) as usize;
        let bits = number(5) as u32;
        let total = number(6);
        let mut memory = Memory::new(std::fs::read(root.join(columns[1])).unwrap());
        let mut decoder = Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO)
            .unwrap_or_else(|e| panic!("{} {e:?}", columns[1]));
        assert_eq!(
            (decoder.info.codec, decoder.info.container),
            (number(2) as u32, number(8) as u32)
        );
        assert_eq!(
            (
                decoder.spec.sample_rate,
                decoder.spec.channels,
                decoder.spec.valid_bits,
                decoder.spec.representation,
                decoder.spec.speaker_mask
            ),
            (
                number(3) as u32,
                channels as u32,
                bits,
                I32,
                if channels == 1 { 4 } else { 3 }
            )
        );
        assert_eq!(
            decoder.info.flags & (TOTAL_KNOWN | TRIM_KNOWN),
            TOTAL_KNOWN | TRIM_KNOWN
        );
        assert_eq!(decoder.info.total_frames, total);
        let oracle = std::fs::read(root.join(columns[7]))
            .unwrap()
            .chunks_exact(4)
            .map(|v| i32::from_le_bytes(v.try_into().unwrap()))
            .collect::<Vec<_>>();
        assert_eq!(oracle.len(), total as usize * channels);
        if bits > 24 {
            let mut storage = [0x5a5a5a5au32; 128];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F32,
                data: storage.as_mut_ptr().cast(),
                capacity_bytes: 512,
                frames: 77,
                representation: 0,
                start_frame: 99,
            };
            let mut spec = Spec::default();
            assert_eq!(
                unsafe { decoder.read(&mut pcm, &mut spec) }.unwrap(),
                UNSUPPORTED
            );
            assert_eq!((pcm.frames, pcm.start_frame), (77, 99));
            assert!(storage.iter().all(|n| *n == 0x5a5a5a5a));
        }
        for (leg, start) in [0, 0, 1, 1023.min(total), 4096.min(total), total - 1, total]
            .into_iter()
            .enumerate()
        {
            if leg != 0 {
                assert_eq!(decoder.seek(start).unwrap(), OK);
            }
            let integer = leg % 2 == 0;
            let mut at = start;
            let mut eof = false;
            for _ in 0..10000 {
                let mut integers = [0i32; 1024];
                let mut floats = [f64::NAN; 1024];
                let mut pcm = Pcm {
                    size: size_of::<Pcm>() as u32,
                    reserved: if integer { I32 } else { F64 },
                    data: if integer {
                        integers.as_mut_ptr().cast()
                    } else {
                        floats.as_mut_ptr().cast()
                    },
                    capacity_bytes: (512 * channels * if integer { 4 } else { 8 }) as u64,
                    frames: 0,
                    representation: 0,
                    start_frame: 0,
                };
                let mut spec = Spec::default();
                let status = unsafe { decoder.read(&mut pcm, &mut spec) }
                    .unwrap_or_else(|e| panic!("{} start {start} at {at} {e:?}", columns[1]));
                assert_eq!(pcm.start_frame, at);
                if status == EOF {
                    assert_eq!(pcm.frames, 0);
                    eof = true;
                    break;
                }
                assert_eq!(status, OK);
                assert!((1..=512).contains(&pcm.frames));
                for i in 0..pcm.frames as usize * channels {
                    let expected = oracle[at as usize * channels + i];
                    if integer {
                        assert_eq!(
                            integers[i],
                            expected,
                            "{} sample {}",
                            columns[1],
                            at as usize * channels + i
                        );
                    } else {
                        assert_eq!(
                            floats[i],
                            f64::from(expected) / 2147483648.0,
                            "{}",
                            columns[1]
                        );
                    }
                }
                at += u64::from(pcm.frames);
            }
            assert!(eof);
            assert_eq!(at, total);
            assert_eq!(decoder.info.total_frames, total);
            legs += 1;
        }
        assert!(memory.max_read <= 32768);
        drop(decoder);
        profiles[if columns[0] == "alac20" {
            0
        } else if columns[0] == "alac32" {
            1
        } else {
            2
        }] += 1;
    }
    assert_eq!(profiles, [18, 9, 19]);
    assert_eq!(legs, 322);
    println!(
        "D06_PRODUCTION alac20=18 alac32_mono=9 wavpack8=19 exact_original_pcm_eof_legs={legs}"
    );
}

#[test]
fn d06_actual_abi_retained_profile_cookie_block_failures_and_cancel_are_sticky() {
    struct Owner(u64);
    impl Drop for Owner {
        fn drop(&mut self) {
            assert_eq!(unsafe { crate::close(self.0) }, OK);
        }
    }
    let root = root();
    let mut inputs = Vec::new();
    for rate in [8000, 48000, 96000] {
        for total in [37, 4099, 32777] {
            inputs.push((
                std::fs::read(root.join(format!("alac-c2-b32-r{rate}-n{total}.m4a"))).unwrap(),
                UNSUPPORTED,
                false,
            ));
        }
    }
    let base = std::fs::read(root.join("alac-c2-b20-r48000-n4099.m4a")).unwrap();
    let cookie = std::fs::read(root.join("alac-c2-b20-r48000-n4099.cookie")).unwrap();
    let offset = base
        .windows(cookie.len())
        .position(|x| x == cookie)
        .unwrap();
    for bits in [0, 17, 21, 33] {
        let mut bad = base.clone();
        bad[offset + 5] = bits;
        inputs.push((bad, UNSUPPORTED, false));
    }
    let base = std::fs::read(root.join("wavpack-c1-b8-r48000-n32777.wv")).unwrap();
    let mut positions = Vec::new();
    let mut at = 0;
    while base.get(at..at + 4) == Some(b"wvpk") {
        positions.push(at);
        at += u32::from_le_bytes(base[at + 4..at + 8].try_into().unwrap()) as usize + 8;
    }
    assert!(positions.len() >= 8);
    let late = positions[positions.len() - 2];
    for mode in 0..2 {
        let mut bad = base.clone();
        bad[late + if mode == 0 { 24 } else { 16 }] ^= 1;
        inputs.push((bad, INVALID, false));
    }
    for name in [
        "alac-c1-b20-r48000-n32777.m4a",
        "alac-c1-b32-r48000-n32777.m4a",
        "wavpack-c1-b8-r48000-n32777.wv",
    ] {
        inputs.push((std::fs::read(root.join(name)).unwrap(), CANCELED, true));
    }
    let mut faults = 0;
    let mut canceled = 0;
    for (case, (bytes, expected, cancel)) in inputs.into_iter().enumerate() {
        let mut memory = Memory::new(bytes);
        let source = memory.source();
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        let owner = Owner(id);
        let mut storage = [0x5a5a5a5a5a5a5a5au64; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: storage.as_mut_ptr().cast(),
            capacity_bytes: 1024,
            frames: 77,
            representation: 0,
            start_frame: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        if cancel {
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
            assert!(pcm.frames > 0);
            assert_eq!(unsafe { crate::cancel(id) }, OK);
        }
        let mut failed = false;
        let mut prefix = 0u64;
        for _ in 0..1000 {
            storage.fill(0x5a5a5a5a5a5a5a5a);
            pcm.frames = 77;
            pcm.start_frame = 99;
            let status = unsafe { crate::read(id, &mut pcm, &mut spec) };
            if status == OK {
                assert!(!cancel);
                assert!(case >= 13);
                prefix += u64::from(pcm.frames);
                continue;
            }
            assert_eq!(status, expected, "case {case} prefix {prefix}");
            assert_eq!((pcm.frames, pcm.start_frame), (77, 99));
            assert!(storage.iter().all(|x| *x == 0x5a5a5a5a5a5a5a5a));
            let calls = memory.calls;
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, expected);
            assert_eq!(unsafe { crate::drain(id, &mut pcm, &mut spec) }, expected);
            assert_eq!(unsafe { crate::seek(id, 0) }, expected);
            assert_eq!(memory.calls, calls);
            assert!(prefix < 32777);
            failed = true;
            break;
        }
        assert!(failed);
        drop(owner);
        assert_eq!(unsafe { crate::cancel(id) }, INVALID);
        if cancel {
            canceled += 1;
        } else {
            faults += 1;
        }
    }
    assert_eq!((faults, canceled), (15, 3));
    println!(
        "D06_ACTUAL_ABI faults={faults} cancel_after_pcm={canceled} all_original_owners_closed=true"
    );
}

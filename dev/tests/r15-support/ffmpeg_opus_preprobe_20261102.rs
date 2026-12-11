// GPL-3.0-only. Production pre-probe reads, and isolated matched codec state controls.
use super::*;
fn actual_origins() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let expected =
            std::path::PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) }
                as usize;
            assert!((1..path.len()).contains(&n));
            let actual = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(expected.join(name)).unwrap()
            );
            println!("D09_ACTUAL_CODEC_ORIGIN {name} {}", actual.display());
        }
    }
}
struct Memory {
    bytes: Vec<u8>,
    reads: Vec<(u64, usize)>,
    chunk: usize,
    fail: bool,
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
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    m.reads.push((at, cap as usize));
    if m.fail {
        unsafe {
            *cause = 1117;
        }
        return IO;
    }
    if at >= m.bytes.len() as u64 {
        return EOF;
    }
    let n = (cap as usize).min(m.chunk).min(m.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
impl Memory {
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read),
            length: self.bytes.len() as u64,
        }
    }
}
fn head(n: u8, m: u8, map: u8) -> Vec<u8> {
    let mut p = b"OpusHead".to_vec();
    p.extend([1, 1, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 1, n, m, map]);
    p
}
fn page(packet: &[u8]) -> Vec<u8> {
    let laces = packet.len() / 255 + 1;
    let mut p = vec![0; 27 + laces];
    p[..6].copy_from_slice(b"OggS\0\x02");
    p[14..18].copy_from_slice(&123u32.to_le_bytes());
    p[26] = laces as u8;
    p[27..].fill(255);
    p[26 + laces] = (packet.len() % 255) as u8;
    p.extend(packet);
    let table: [u32; 256] = std::array::from_fn(|n| {
        (0..8).fold((n as u32) << 24, |v, _| {
            (v << 1) ^ if v >> 31 != 0 { 0x04c11db7 } else { 0 }
        })
    });
    let crc = p.iter().fold(0u32, |v, &b| {
        (v << 8) ^ table[((v >> 24) as u8 ^ b) as usize]
    });
    p[22..26].copy_from_slice(&crc.to_le_bytes());
    p
}
#[test]
fn d09_actual_preprobe_full_coverage_and_no_audio_reads() {
    let mut cases = 0;
    for (n, m, map) in [
        (1, 0, 0),
        (2, 1, 0),
        (255, 0, 254),
        (255, 0, 255),
        (128, 127, 255),
    ] {
        let packet = head(n, m, map);
        let original = page(&packet);
        let extent = original.len();
        for chunk in [1, 7, 32768] {
            let mut bytes = original.clone();
            bytes.extend(vec![0x93; 100000]);
            let mut memory = Memory {
                bytes,
                reads: vec![],
                chunk,
                fail: false,
            };
            let (h, work, requests) =
                crate::admission::opus_header(memory.source(), crate::backing::Owner::fresh_test()).unwrap();
            assert_eq!((h.streams, h.coupled, h.mapping[0]), (n, m, map));
            assert_eq!(work, extent as u64);
            assert_eq!(requests as usize, memory.reads.len());
            assert!(
                memory
                    .reads
                    .iter()
                    .all(|&(at, cap)| at + cap as u64 <= extent as u64)
            );
            memory.reads.clear();
            let error = match Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO)
            {
                Ok(_) => panic!("family1 gate opened"),
                Err(e) => e,
            };
            assert_eq!(error.status, UNSUPPORTED);
            assert_eq!(error.message, "Opus mapping/runtime qualification pending");
            assert!(
                memory
                    .reads
                    .iter()
                    .all(|&(at, cap)| at + cap as u64 <= extent as u64)
            );
            cases += 1;
        }
    }
    let mut carrier = page(&head(1, 0, 0));
    *carrier.last_mut().unwrap() ^= 1;
    let mut memory = Memory {
        bytes: carrier,
        reads: vec![],
        chunk: 32768,
        fail: false,
    };
    let e = crate::admission::opus_header(memory.source(), crate::backing::Owner::fresh_test()).unwrap_err();
    assert_eq!((e.status, e.message), (INVALID, "Ogg ID page CRC"));
    memory.fail = true;
    let e = crate::admission::opus_header(memory.source(), crate::backing::Owner::fresh_test()).unwrap_err();
    assert_eq!((e.status, e.cause), (IO, 1117));
    println!(
        "D09_NATIVE preprobe_cases={cases} audio_or_tags_reads_before_gate=0 real_source_io=1117"
    );
}
#[test]
fn d09_actual_matched_libopus_legal_encoded_state_initialization() {
    actual_origins();
    // Isolated construction only. This cannot enable a production mapping gate.
    // The selected decoder name is asserted so FFmpeg's alternate Opus decoder
    // cannot accidentally substitute for the exact statically linked libopus.
    unsafe {
        let codec = sys::avcodec_find_decoder(sys::AVCodecID::AV_CODEC_ID_OPUS);
        assert!(!codec.is_null());
        assert_eq!(
            std::ffi::CStr::from_ptr((*codec).name).to_bytes(),
            b"libopus"
        );
        for (n, m, map) in [
            (1, 0, 0),
            (1, 1, 0),
            (2, 0, 1),
            (2, 1, 0),
            (127, 127, 253),
            (128, 127, 254),
            (255, 0, 254),
            (255, 0, 255),
        ] {
            let p = head(n, m, map);
            let h = crate::opus_header::parse(&p, p.len()).unwrap();
            let mut ctx = sys::avcodec_alloc_context3(codec);
            assert!(!ctx.is_null());
            let extra =
                sys::av_mallocz(p.len() + sys::AV_INPUT_BUFFER_PADDING_SIZE as usize).cast::<u8>();
            assert!(!extra.is_null());
            ptr::copy_nonoverlapping(p.as_ptr(), extra, p.len());
            (*ctx).extradata = extra;
            (*ctx).extradata_size = p.len() as i32;
            (*ctx).request_sample_fmt = sys::AVSampleFormat::AV_SAMPLE_FMT_FLT;
            (*ctx).sample_rate = 48000;
            (*ctx).ch_layout.nb_channels = 1;
            assert_eq!(
                sys::avcodec_open2(ctx, codec, ptr::null_mut()),
                0,
                "N={n} M={m} map={map}"
            );
            assert_eq!((*ctx).sample_fmt, sys::AVSampleFormat::AV_SAMPLE_FMT_FLT);
            println!(
                "D09_ACTUAL_LIBOPUS N={n} M={m} map={map} source_derived_state_bytes={}",
                h.state_bytes()
            );
            if (n, m, map) == (255, 0, 255) {
                // Authored Appendix-B self-delimited composition of a real
                // original single-frame packet. Every stream decodes while the
                // sole output is independently required to be exact silence.
                let source=std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap();
                let mut at = 0;
                let mut original = vec![];
                let mut completed = 0;
                'pages: while at < source.len() {
                    let count = source[at + 26] as usize;
                    let laces = &source[at + 27..at + 27 + count];
                    let mut body = at + 27 + count;
                    for &lace in laces {
                        if completed >= 2 {
                            original.extend_from_slice(&source[body..body + lace as usize]);
                        }
                        body += lace as usize;
                        if lace < 255 {
                            completed += 1;
                            if completed == 3 {
                                break 'pages;
                            }
                        }
                    }
                    at = body;
                }
                assert_eq!((original.len(), original[0]), (321, 0xfc));
                let mut encoded = vec![];
                for _ in 0..254 {
                    encoded.push(original[0]);
                    encoded.extend([252, 17]);
                    encoded.extend_from_slice(&original[1..]);
                }
                encoded.extend_from_slice(&original);
                assert_eq!(encoded.len(), 82363);
                let mut packet = sys::av_packet_alloc();
                let mut frame = sys::av_frame_alloc();
                assert!(!packet.is_null() && !frame.is_null());
                assert_eq!(sys::av_new_packet(packet, encoded.len() as i32), 0);
                ptr::copy_nonoverlapping(encoded.as_ptr(), (*packet).data, encoded.len());
                assert_eq!(sys::avcodec_send_packet(ctx, packet), 0);
                assert_eq!(sys::avcodec_receive_frame(ctx, frame), 0);
                assert_eq!(
                    ((*frame).nb_samples, (*frame).ch_layout.nb_channels),
                    (960, 1)
                );
                let pcm = std::slice::from_raw_parts((*frame).data[0].cast::<f32>(), 960);
                assert!(pcm.iter().all(|v| *v == 0.0));
                sys::av_frame_unref(frame);
                sys::avcodec_flush_buffers(ctx);
                // First encoded stream is unused by every output, but a bad
                // TOC/count in it still fails actual libopus packet validation.
                *(*packet).data = 0xff;
                let send = sys::avcodec_send_packet(ctx, packet);
                let receive = if send < 0 {
                    send
                } else {
                    sys::avcodec_receive_frame(ctx, frame)
                };
                assert!(receive < 0, "unused encoded stream was ignored");
                sys::av_packet_free(&mut packet);
                sys::av_frame_free(&mut frame);
                println!(
                    "D09_ACTUAL_UNUSED encoded_streams=255 output_channels=1 silent_map=255 authored_real_packet_composition_bytes=82363 exact_silent_frames=960 malformed_unused_segment_native_error={receive}"
                );
            }
            sys::avcodec_free_context(&mut ctx);
            assert!(ctx.is_null());
        }
    }
}

#[test]
fn d09_existing_family0_preprobe_change_pcm_count_trim_seek_eof() {
    let path=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus");
    let bytes = std::fs::read(path).unwrap();
    let mut memory = Memory {
        bytes,
        reads: vec![],
        chunk: 7,
        fail: false,
    };
    let mut d = Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO).unwrap();
    assert_eq!(
        (
            d.spec.sample_rate,
            d.spec.channels,
            d.spec.speaker_mask,
            d.spec.representation
        ),
        (48000, 2, 3, F32)
    );
    let mut baseline = vec![];
    for target in [0, 1, 311, 312, 16385, 32767, 32768] {
        if target != 0 {
            assert_eq!(d.seek(target).unwrap(), OK);
        }
        let mut got = vec![];
        let mut cursor = target;
        loop {
            let mut out = [f64::from_bits(0x5a5a5a5a5a5a5a5a); 194];
            let mut p = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: out.as_mut_ptr().cast(),
                capacity_bytes: std::mem::size_of_val(&out) as u64,
                frames: 0,
                representation: 0,
                start_frame: 0,
            };
            let mut spec = Spec::default();
            let status = unsafe { d.read(&mut p, &mut spec) }.unwrap();
            assert_eq!(p.start_frame, cursor);
            if status == EOF {
                assert_eq!(p.frames, 0);
                assert_eq!(out[0].to_bits(), 0x5a5a5a5a5a5a5a5a);
                break;
            }
            assert_eq!(status, OK);
            assert!(p.frames > 0);
            assert_eq!(p.representation, F64);
            let n = p.frames as usize * 2;
            assert!(n <= out.len());
            assert!(out[n..].iter().all(|v| v.to_bits() == 0x5a5a5a5a5a5a5a5a));
            for &v in &out[..n] {
                assert!(v.is_finite());
                assert_eq!(f64::from(v as f32).to_bits(), v.to_bits());
            }
            got.extend_from_slice(&out[..n]);
            cursor += u64::from(p.frames);
        }
        assert_eq!(cursor, 32768);
        assert_eq!(d.info.total_frames, 32768);
        assert_eq!(
            d.info.flags & (TRIM_KNOWN | TOTAL_KNOWN | TOTAL_OBSERVED),
            TRIM_KNOWN | TOTAL_KNOWN | TOTAL_OBSERVED
        );
        if target == 0 {
            assert!(got.windows(2).any(|v| v[0] != v[1]));
            baseline = got;
        } else {
            assert_eq!(got, &baseline[target as usize * 2..]);
        }
    }
    assert_eq!(d.seek(32769).unwrap(), INVALID);
    println!(
        "D09_FAMILY0_REGRESSION full_frames=32768 channels=2 native=F32 exact_F64_widening=true suffix_EOF_legs=7 baseline=self_current_decode_not_new_independent_oracle"
    );
}

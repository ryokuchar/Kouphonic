// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::{mem::size_of, path::PathBuf};
#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    delivered: u64,
    cap: usize,
    fault: Option<(u32, bool)>,
    handle: u64,
    inspections: usize,
    reopen_mode: u8,
    cancel_source: Option<Arc<AtomicBool>>,
}
impl Memory {
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            length: self.bytes.len() as u64,
            read_at: Some(read),
        }
    }
}
unsafe extern "C" fn read(
    c: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.calls += 1;
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if at == 0 && cap == 7 {
        m.inspections += 1;
        if m.inspections == 2 && m.reopen_mode != 0 {
            match m.reopen_mode {
                1..=3 => {
                    m.fault = Some((
                        if m.reopen_mode == 2 { CANCELED } else { IO },
                        m.reopen_mode >= 2,
                    ))
                }
                4 => {
                    let at = m.bytes.windows(4).position(|w| w == b"elst").unwrap();
                    m.bytes[at + 12] ^= 1;
                }
                5 => {
                    let sig = [0x15, 0x88];
                    let at = m
                        .bytes
                        .windows(2)
                        .position(|w| w == sig)
                        .expect("original8k mono ASC");
                    m.bytes[at + 1] ^= 4;
                }
                _ => unreachable!(),
            }
        }
    }
    if let Some((status, cancel)) = m.fault {
        if cancel {
            if let Some(cancel) = &m.cancel_source {
                cancel.store(true, Ordering::Release);
            } else {
                assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
            }
        }
        unsafe {
            *cause = 1117;
        }
        return status;
    }
    let Some(left) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if left == 0 {
        return EOF;
    }
    let n = left
        .min(cap as usize)
        .min(if m.cap == 0 { usize::MAX } else { m.cap });
    assert!(n > 0);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    m.delivered += n as u64;
    OK
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn packet() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_REMAINING").unwrap())
}
fn suffix(d: &mut Decoder, expected: &[u8], integer: bool, target: u64, repr: u32) -> f64 {
    let ch = d.spec.channels as usize;
    let total = expected.len() / ch / 4;
    let mut at = target as usize;
    let mut peak = 0.0f64;
    loop {
        let width = if repr == F64 { 8 } else { 4 };
        let mut out = vec![0xa5; 257 * ch * width + 16];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: out.as_mut_ptr(),
            capacity_bytes: (257 * ch * width) as u64,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let result = unsafe { d.read(&mut pcm, &mut spec) }
            .unwrap_or_else(|e| panic!("at{at} target{target} {e:?}"));
        assert_eq!(pcm.start_frame, at as u64);
        assert_eq!(
            (
                spec.sample_rate,
                spec.channels,
                spec.speaker_mask,
                spec.representation,
                spec.valid_bits
            ),
            (
                d.spec.sample_rate,
                d.spec.channels,
                d.spec.speaker_mask,
                d.spec.representation,
                d.spec.valid_bits
            )
        );
        if result == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            break;
        }
        assert_eq!(result, OK);
        assert!(pcm.frames > 0 && pcm.frames <= 257);
        for i in 0..pcm.frames as usize * ch {
            let word = u32::from_le_bytes(
                expected[(at * ch + i) * 4..(at * ch + i + 1) * 4]
                    .try_into()
                    .unwrap(),
            );
            if integer && repr == I32 {
                assert_eq!(
                    u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap()),
                    word
                );
                continue;
            }
            let want = if integer {
                f64::from(word as i32) / 2147483648.0
            } else {
                f64::from(f32::from_bits(word))
            };
            let got = if repr == F64 {
                f64::from_le_bytes(out[i * 8..i * 8 + 8].try_into().unwrap())
            } else {
                f64::from(f32::from_le_bytes(
                    out[i * 4..i * 4 + 4].try_into().unwrap(),
                ))
            };
            assert!(got.is_finite());
            if integer {
                assert_eq!(
                    got.to_bits(),
                    if repr == F64 {
                        want.to_bits()
                    } else {
                        f64::from(want as f32).to_bits()
                    }
                );
            } else {
                peak = peak.max((got - want).abs());
                assert!(
                    (got - want).abs() <= 4e-5,
                    "frame{} ch{} got{got} want{want}",
                    at + i / ch,
                    i % ch
                );
            }
        }
        assert!(
            out[pcm.frames as usize * ch * width..]
                .iter()
                .all(|b| *b == 0xa5)
        );
        at += pcm.frames as usize;
        assert!(at <= total);
    }
    peak
}
#[test]
fn d77_real_apple_multichannel20_32_exact_precision_roles_count_seek_eof() {
    let table = std::fs::read_to_string(packet().join("ALAC_CASES.tsv")).unwrap();
    assert_eq!(table.lines().count(), 24);
    let mut legs = 0;
    for line in table.lines() {
        let c = line.split('\t').collect::<Vec<_>>();
        let bits = c[3].parse::<u32>().unwrap();
        let ch = c[4].parse::<u32>().unwrap();
        let mask = c[5].parse::<u64>().unwrap();
        let n = c[6].parse::<u64>().unwrap();
        let expected = std::fs::read(root().join(c[2])).unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        assert_eq!(
            (
                d.spec.valid_bits,
                d.spec.channels,
                d.spec.speaker_mask,
                d.spec.representation
            ),
            (bits, ch, mask, I32)
        );
        assert_eq!(d.info.total_frames, n);
        for repr in if bits == 20 {
            vec![I32, F32, F64]
        } else {
            vec![I32, F64]
        } {
            for at in [0, 1, n / 2, n - 1, n] {
                d.seek(at)
                    .unwrap_or_else(|e| panic!("{} target{at} {e:?}", c[0]));
                suffix(&mut d, &expected, true, at, repr);
                legs += 1;
            }
        }
    }
    println!(
        "D77_ALAC genuine_Apple20_32_C3through8_programs24 exact_original_I32_F32_when_safe_F64_full_suffix_seek_EOF_legs={legs} official_cookie_and_channel_order=true compressed33_not_enabled=true"
    );
}
#[test]
fn d77_integral_media_origins_beyond1024_independent_pcm_silence_seek_eof() {
    let table = std::fs::read_to_string(packet().join("ORIGIN_CASES.tsv")).unwrap();
    assert_eq!(table.lines().count(), 84);
    let mut legs = 0;
    let mut peak = 0.0f64;
    for line in table.lines() {
        let c = line.split('\t').collect::<Vec<_>>();
        let n = c[8].parse::<u64>().unwrap();
        let silence = c[6].parse::<u64>().unwrap();
        let expected = std::fs::read(root().join(c[2])).unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        assert_eq!(
            d.aac_presentation.unwrap().media_start,
            c[7].parse::<u64>().unwrap()
        );
        assert_eq!(d.info.total_frames, n);
        for repr in [F32, F64] {
            for at in [0, 1, silence, n / 2, n - 1, n] {
                d.seek(at)
                    .unwrap_or_else(|e| panic!("{} target{at} {e:?}", c[0]));
                peak = peak.max(suffix(&mut d, &expected, false, at, repr));
                legs += 1;
            }
        }
    }
    println!(
        "D77_ORIGIN existing6_encodes_derivatives84 beyond1024_F32_exact_widenedF64_full_suffix_silence_seek_EOF_legs={legs} independent_FAAD_peak={peak} unchanged_tolerance4e-5=true native_initial_skip_sole_owner=true"
    );
}

#[test]
fn d77_known_aac_positions_exact_tag_programs_independent_pcm_and_seek() {
    let table = std::fs::read_to_string(packet().join("AAC_ROLE_CASES_FINAL.tsv")).unwrap();
    assert_eq!(table.lines().count(), 8);
    let mut legs = 0;
    let mut peak = 0.0f64;
    for line in table.lines() {
        let c = line.split('\t').collect::<Vec<_>>();
        println!("AAC_ROLE {}", c[0]);
        let expected = std::fs::read(root().join(c[2])).unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        let n = c[6].parse::<u64>().unwrap();
        assert_eq!(
            (d.spec.channels, d.spec.speaker_mask, d.spec.sample_rate),
            (c[3].parse().unwrap(), c[4].parse().unwrap(), 48000)
        );
        assert_eq!(
            d.aac_configuration.unwrap().configuration,
            c[7].parse::<u8>().unwrap()
        );
        for repr in [F32, F64] {
            for at in [0, 1, 4095, 4096, n / 2, n - 1, n] {
                d.seek(at)
                    .unwrap_or_else(|e| panic!("{} target{at} {e:?}", c[0]));
                peak = peak.max(suffix(&mut d, &expected, false, at, repr));
                legs += 1;
            }
        }
    }
    println!(
        "D77_AAC_ROLES genuine_FDK_raw_encodes8_original_ASC_programs8 exact_tag_roles_C3through8_F32_F64_legs={legs} independent_FDK_peak={peak} tolerance4e-5=true ISO_cfg7_strict=true exact_original_ASC_tags=true"
    );
}

fn abi_open(m: &mut Memory) -> (u64, StreamInfo, Spec) {
    let mut id = 0;
    assert_eq!(unsafe { crate::open(&m.source(), MP4, &mut id) }, OK);
    m.handle = id;
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { crate::stream_info(id, &mut info, &mut spec) }, OK);
    (id, info, spec)
}
#[test]
fn d77_new_seek_io_cancel_and_changed_descriptor_are_atomic_sticky_original_close() {
    let mut programs = std::fs::read_to_string(packet().join("AAC_ROLE_CASES_FINAL.tsv"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let alac = std::fs::read_to_string(packet().join("ALAC_CASES.tsv")).unwrap();
    programs.extend(
        alac.lines()
            .filter(|l| l.contains("n8197"))
            .map(str::to_owned),
    );
    let origin = std::fs::read_to_string(packet().join("ORIGIN_CASES.tsv")).unwrap();
    programs.push(
        origin
            .lines()
            .find(|l| l.contains("c1-r8000-s10203-z1023"))
            .unwrap()
            .to_owned(),
    );
    let mut cases = 0;
    for line in programs {
        let c = line.split('\t').collect::<Vec<_>>();
        for mode in 0..4 {
            let mut m = Box::new(Memory {
                bytes: std::fs::read(root().join(c[1])).unwrap(),
                cap: 13,
                ..Default::default()
            });
            let (id, info, mut spec) = abi_open(&mut m);
            let mut bytes = [0u8; 128];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: bytes.as_mut_ptr(),
                capacity_bytes: 128,
                frames: 0,
                start_frame: 0,
                representation: 0,
            };
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
            let cursor = pcm.frames as u64;
            assert!(cursor > 0);
            let expected = match mode {
                0 => {
                    m.fault = Some((IO, false));
                    IO
                }
                1 => {
                    m.fault = Some((CANCELED, true));
                    CANCELED
                }
                2 => {
                    m.fault = Some((IO, true));
                    IO
                }
                _ => {
                    // Equal native rate/count changed original edit descriptor, during actual
                    // reconstruction. First elst media duration is authenticated again.
                    let at = m.bytes.windows(4).position(|w| w == b"elst").unwrap();
                    let v = m.bytes[at + 4];
                    let field = if v == 0 { at + 12 } else { at + 16 };
                    m.bytes[field] ^= 1;
                    INVALID
                }
            };
            assert_eq!(
                unsafe { crate::seek(id, info.total_frames) },
                expected,
                "{} mode{mode}",
                c[0]
            );
            let state = crate::get(id).unwrap();
            let locked = state.state.lock().unwrap();
            let d = locked.decoder.as_ref().unwrap();
            assert_eq!(
                (d.position, d.info.segment_revision),
                (cursor, info.segment_revision)
            );
            let error = locked.error.as_ref().unwrap();
            assert_eq!(error.status, expected);
            if mode < 3 {
                assert_eq!(error.cause, 1117);
            }
            drop(locked);
            drop(state);
            let calls = m.calls;
            bytes.fill(0xa5);
            pcm.frames = 77;
            pcm.start_frame = 88;
            pcm.representation = 99;
            let spec_before = spec;
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, expected);
            assert_eq!(
                (pcm.frames, pcm.start_frame, pcm.representation),
                (77, 88, 99)
            );
            assert!(bytes.iter().all(|b| *b == 0xa5));
            assert_eq!(spec.sample_rate, spec_before.sample_rate);
            assert_eq!(m.calls, calls);
            assert_eq!(unsafe { crate::close(id) }, OK);
            assert_eq!(unsafe { crate::close(id) }, INVALID);
            cases += 1;
        }
    }
    println!(
        "D77_FAILURE actual_reconstruction_after_nonempty_PCM_cases={cases} IO_cancel_completedIO_precedence_changed_edit_unchanged_cursor_revision_sentinels_sticky_no_callbacks_original_close=true"
    );
}
#[test]
fn d77_exact_inline_layout_and_retained_precision_refusal() {
    println!(
        "D77_LAYOUT decoder={} io={} AACconfiguration={} option={} AACedit={} native_side_data={} side_data_kind_limit={}",
        size_of::<Decoder>(),
        size_of::<Io>(),
        size_of::<crate::aac_configuration::Configuration>(),
        size_of::<Option<crate::aac_configuration::Configuration>>(),
        size_of::<crate::mp4_presentation::Aac>(),
        size_of::<sys::AVPacketSideData>(),
        sys::AVPacketSideDataType::AV_PKT_DATA_NB as usize
    );
    println!(
        "D77_ENCLOSING session={} state={} expected_edit_mode={} expected_edit_mode_option={} selected_native_Session_plus_Arc16_and_cancel24={}",
        size_of::<crate::Session>(),
        size_of::<crate::State>(),
        size_of::<(
            i32,
            crate::mp4_presentation::Aac,
            crate::aac_configuration::Configuration
        )>(),
        size_of::<
            Option<(
                i32,
                crate::mp4_presentation::Aac,
                crate::aac_configuration::Configuration
            )>,
        >(),
        size_of::<crate::Session>() + 40
    );
    let table = std::fs::read_to_string(packet().join("ALAC_CASES.tsv")).unwrap();
    let c = table
        .lines()
        .find(|s| s.contains("c8-b32-n8197"))
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    let mut m = Box::new(Memory {
        bytes: std::fs::read(root().join(c[1])).unwrap(),
        ..Default::default()
    });
    let (id, _, mut spec) = abi_open(&mut m);
    let calls = m.calls;
    let mut bytes = [0xa5; 128];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F32,
        data: bytes.as_mut_ptr(),
        capacity_bytes: 128,
        frames: 77,
        start_frame: 88,
        representation: 99,
    };
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, UNSUPPORTED);
    assert_eq!(
        (pcm.frames, pcm.start_frame, pcm.representation),
        (77, 88, 99)
    );
    assert!(bytes.iter().all(|b| *b == 0xa5));
    assert_eq!(m.calls, calls);
    assert_eq!(unsafe { crate::close(id) }, OK);
}

#[test]
fn d77_real_second_constructor_callback_conflict_and_io_fail_before_publication() {
    let table = std::fs::read_to_string(packet().join("ORIGIN_CASES.tsv")).unwrap();
    let c = table
        .lines()
        .find(|l| l.contains("c1-r8000-s10203-z0"))
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    for mode in 1..=5 {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            reopen_mode: mode,
            cancel_source: Some(Arc::clone(&cancel)),
            ..Default::default()
        });
        let e = Decoder::new(m.source(), cancel, MP4)
            .err()
            .expect("actual new callback must fail");
        assert_eq!(m.inspections, 2);
        assert_eq!(
            e.status,
            if mode == 2 {
                CANCELED
            } else if mode <= 3 {
                IO
            } else {
                INVALID
            },
            "mode{mode} {e:?}"
        );
        if mode <= 3 {
            assert_eq!(e.cause, 1117);
        }
    }
    println!(
        "D77_REOPEN actual_second_original_inspection_callback_IO_cancel_IOovercancel_edit_ASC_conflicts5=true no_PCM_or_handle_published=true"
    );
}

#[test]
fn d77_multichannel_native_float_chunk_is_prevalidated_before_any_caller_write() {
    let table = std::fs::read_to_string(packet().join("AAC_ROLE_CASES_FINAL.tsv")).unwrap();
    let mut cases = 0;
    for line in table
        .lines()
        .filter(|l| l.starts_with("cfg3-") || l.starts_with("cfg7-") || l.starts_with("cfg14-"))
    {
        let c = line.split('\t').collect::<Vec<_>>();
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut m = Box::new(Memory {
                bytes: std::fs::read(root().join(c[1])).unwrap(),
                ..Default::default()
            });
            let (id, info, mut spec) = abi_open(&mut m);
            {
                let state = crate::get(id).unwrap();
                let mut locked = state.state.lock().unwrap();
                let d = locked.decoder.as_mut().unwrap();
                assert!(d.next().unwrap());
                // Actual decoded native planar frame, final scalar of the caller's chunk.
                // This is a native-output fault injection, not encoded-NaN conformance.
                let ch = d.spec.channels as usize;
                d.frame.plane_mut::<f32>(ch - 1)[15] = value;
            }
            let calls = m.calls;
            let mut bytes = vec![0xa5; 16 * spec.channels as usize * 8];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: bytes.as_mut_ptr(),
                capacity_bytes: bytes.len() as u64,
                frames: 77,
                start_frame: 88,
                representation: 99,
            };
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
            assert!(bytes.iter().all(|b| *b == 0xa5));
            assert_eq!(
                (pcm.frames, pcm.start_frame, pcm.representation),
                (77, 88, 99)
            );
            {
                let state = crate::get(id).unwrap();
                let locked = state.state.lock().unwrap();
                let d = locked.decoder.as_ref().unwrap();
                assert_eq!(
                    (d.position, d.info.segment_revision),
                    (0, info.segment_revision)
                );
            }
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
            assert_eq!(m.calls, calls);
            assert_eq!(unsafe { crate::close(id) }, OK);
            cases += 1;
        }
    }
    println!(
        "D77_NONFINITE decoded_native_fault_injections9_actual={cases} full_chunk_preflight_unchanged_F64_destination_frames_cursor_revision_sticky_no_callbacks=true encoded_NaN_conformance=false"
    );
}

#[test]
fn d77_constructor_original_and_raw_reopen_charge_all_actual_callback_work() {
    let table = std::fs::read_to_string(packet().join("ORIGIN_CASES.tsv")).unwrap();
    for cap in [0, 1, 13] {
        let c = table
            .lines()
            .find(|l| l.contains("c1-r8000-s10203-z0"))
            .unwrap()
            .split('\t')
            .collect::<Vec<_>>();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            cap,
            ..Default::default()
        });
        let d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4).unwrap();
        assert_eq!(d.io.requests as usize, m.calls);
        assert_eq!(d.io.work, m.delivered);
        assert_eq!(m.inspections, 2);
        println!(
            "D77_WORK callback_cap={cap} charged_requests={} actual_delivered_bytes={} first_original_plus_raw_reopen=true",
            d.io.requests, d.io.work
        );
    }
}

#[test]
fn d77_long_trimmed_tail_packets_are_outside_interval_not_codec_padding() {
    let table = std::fs::read_to_string(packet().join("ORIGIN_LONG_TAIL_CASES.tsv")).unwrap();
    assert_eq!(table.lines().count(), 84);
    let mut legs = 0;
    let mut peak = 0.0f64;
    for line in table.lines() {
        let c = line.split('\t').collect::<Vec<_>>();
        let n = c[8].parse::<u64>().unwrap();
        let silence = c[6].parse::<u64>().unwrap();
        let expected = std::fs::read(root().join(c[2])).unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        assert_eq!(
            d.aac_presentation.unwrap().media_start,
            c[7].parse::<u64>().unwrap()
        );
        assert_eq!(d.info.total_frames, n);
        for repr in [F32, F64] {
            for at in [0, u64::from(n > 0), silence, n / 2, n.saturating_sub(1), n] {
                d.seek(at)
                    .unwrap_or_else(|e| panic!("{} target{at} {e:?}", c[0]));
                peak = peak.max(suffix(&mut d, &expected, false, at, repr));
                legs += 1;
            }
        }
    }
    println!(
        "D77_ORIGIN existing6_encodes_long_tail_derivatives84_including24empty exact_packet_interval_drain_F32_exact_widenedF64_full_suffix_silence_seek_EOF_legs={legs} independent_FAAD_peak={peak} unchanged_tolerance4e-5=true native_initial_skip_sole_owner=true"
    );
}

#[test]
fn d77_raw_packet_ordinal_gaps_fail_before_retained_pcm_publication() {
    let table = std::fs::read_to_string(packet().join("ORIGIN_CASES.tsv")).unwrap();
    let c = table
        .lines()
        .find(|l| l.contains("c1-r8000-s1025-z0"))
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>();
    for duration in [1023u32, 1025] {
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        });
        let at = m.bytes.windows(4).position(|w| w == b"stts").unwrap();
        assert_eq!(
            u32::from_be_bytes(m.bytes[at + 16..at + 20].try_into().unwrap()),
            1024
        );
        m.bytes[at + 16..at + 20].copy_from_slice(&duration.to_be_bytes());
        let (id, info, mut spec) = abi_open(&mut m);
        let mut bytes = [0xa5; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: bytes.as_mut_ptr(),
            capacity_bytes: 128,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        assert!(bytes.iter().all(|b| *b == 0xa5));
        assert_eq!(
            (pcm.frames, pcm.start_frame, pcm.representation),
            (77, 88, 99)
        );
        {
            let state = crate::get(id).unwrap();
            let locked = state.state.lock().unwrap();
            let d = locked.decoder.as_ref().unwrap();
            assert_eq!(
                (d.position, d.info.segment_revision),
                (0, info.segment_revision)
            );
            assert_eq!(
                locked.error.as_ref().unwrap().message,
                "AAC original raw packet ordinal"
            );
        }
        let calls = m.calls;
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        assert_eq!(m.calls, calls);
        assert_eq!(unsafe { crate::close(id) }, OK);
    }
    println!(
        "D77_ORDINAL actual_stts1023_and1025_vs_coded1024_fail_before_first_retained_PCM2=true sticky_sentinels_original_cleanup=true"
    );
}

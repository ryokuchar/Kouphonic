// SPDX-License-Identifier: GPL-3.0-only
// Actual R179 parser behind the serial adapter ABI. Test-only transport gate;
// this does not change release capability, host pins or ordinary provider.
use crate::*;
use std::ffi::c_void;
use std::{mem::size_of, path::PathBuf};

struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    maximum_read: usize,
    chunk: usize,
    handle: u64,
    fail_at: Option<u64>,
    mode: u8,
    record_ranges: bool,
    ranges: Vec<(u64, u32)>,
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.calls += 1;
    m.maximum_read = m.maximum_read.max(cap as usize);
    if m.record_ranges {
        m.ranges.push((at, cap));
    }
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if m.fail_at.is_some_and(|offset| at >= offset) {
        if m.mode >= 2 {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 0xD660_1234;
        }
        return if m.mode == 2 { CANCELED } else { IO };
    }
    if at == m.bytes.len() as u64 {
        return EOF;
    }
    if at > m.bytes.len() as u64 {
        return IO;
    }
    let mut n = (cap as usize).min(m.chunk).min(m.bytes.len() - at as usize);
    if let Some(stop) = m.fail_at {
        n = n.min((stop - at) as usize);
    }
    if n == 0 {
        return IO;
    }
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            maximum_read: 0,
            chunk: 17,
            handle: 0,
            fail_at: None,
            mode: 0,
            record_ranges: false,
            ranges: Vec::new(),
        }
    }
    fn open(&mut self) -> Owner {
        let s = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read_at),
            length: self.bytes.len() as u64,
        };
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&s, AUTO, &mut id) }, OK);
        self.handle = id;
        Owner(id)
    }
}
struct Owner(u64);
impl Drop for Owner {
    fn drop(&mut self) {
        assert_eq!(unsafe { crate::close(self.0) }, OK);
    }
}
fn workspace() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn matrix() -> Vec<Vec<String>> {
    let f = PathBuf::from(std::env::var_os("KOUPHONIC_D_ADTS_PROFILES").unwrap());
    std::fs::read_to_string(f)
        .unwrap()
        .lines()
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}
fn bytes(path: &str) -> Vec<u8> {
    std::fs::read(workspace().join(path)).unwrap()
}
fn facts(id: u64) -> (StreamInfo, Spec) {
    let mut i = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut s = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    let status = unsafe { crate::stream_info(id, &mut i, &mut s) };
    assert_eq!(status, OK, "original open: {:?}", error_facts(id));
    (i, s)
}
fn cursor(id: u64) -> (u64, u64) {
    let s = crate::get(id).unwrap();
    let state = s.state.lock().unwrap();
    let d = state.decoder.as_ref().unwrap();
    (d.position, d.info.segment_revision)
}
fn origins() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let root = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!((1..path.len()).contains(&(n as usize)));
            let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..n as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(root.join(name)).unwrap()
            );
            println!("D73_ACTUAL_NODE {name} {}", actual.display());
        }
    }
}
fn spec_tuple(s: &Spec) -> (u32, u32, u32, u32, u32, u32, u64) {
    (
        s.size,
        s.sample_rate,
        s.channels,
        s.representation,
        s.valid_bits,
        s.reserved,
        s.speaker_mask,
    )
}
fn output(storage: &mut [u64], representation: u32, capacity: usize) -> Pcm {
    Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: representation,
        data: storage.as_mut_ptr().cast(),
        capacity_bytes: capacity as u64,
        frames: 77,
        representation: 99,
        start_frame: 88,
    }
}
fn read_suffix(
    id: u64,
    representation: u32,
    channels: usize,
    start: u64,
    frames: u64,
    native: &[u8],
    reference: &[u8],
) -> f64 {
    let width = if representation == F64 { 8 } else { 4 };
    let stride = channels * width;
    let capacity = 257 * stride;
    let mut storage = vec![0x5A5A_5A5A_5A5A_5A5Au64; capacity.div_ceil(8) + 8];
    let mut pos = start;
    let mut maximum = 0f64;
    loop {
        storage.fill(0x5A5A_5A5A_5A5A_5A5A);
        let mut p = output(&mut storage, representation, capacity);
        let mut s = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { crate::read(id, &mut p, &mut s) };
        assert_eq!(p.start_frame, pos);
        assert_eq!(s.representation, F32);
        assert_eq!(s.valid_bits, 32);
        if status == EOF {
            assert_eq!(p.frames, 0);
            assert_eq!(pos, frames);
            break;
        }
        assert_eq!(status, OK);
        assert!((1..=257).contains(&p.frames));
        assert_eq!(p.representation, representation);
        let used = p.frames as usize * stride;
        let b =
            unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), storage.len() * 8) };
        assert!(b[used..].iter().all(|x| *x == 0x5a));
        for k in 0..p.frames as usize * channels {
            let at = pos as usize * channels + k;
            let expected = f32::from_le_bytes(native[at * 4..at * 4 + 4].try_into().unwrap());
            let actual = if representation == F64 {
                let a = f64::from_le_bytes(b[k * 8..k * 8 + 8].try_into().unwrap());
                assert_eq!(a.to_bits(), f64::from(expected).to_bits());
                a
            } else {
                let a = f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap());
                assert_eq!(a.to_bits(), expected.to_bits());
                f64::from(a)
            };
            let independent = if reference.len() == native.len() {
                f64::from(f32::from_le_bytes(
                    reference[at * 4..at * 4 + 4].try_into().unwrap(),
                ))
            } else {
                f64::from(i16::from_le_bytes(
                    reference[at * 2..at * 2 + 2].try_into().unwrap(),
                )) / 32768.
            };
            maximum = maximum.max((actual - independent).abs());
        }
        pos += u64::from(p.frames);
        assert!(pos <= frames);
    }
    assert!(maximum <= 4e-5, "Independent unchanged budget: {maximum}");
    maximum
}

fn error_facts(id: u64) -> (u32, u64, i32, Vec<u8>) {
    let mut e = ErrorInfo {
        size: size_of::<ErrorInfo>() as u32,
        ..Default::default()
    };
    let mut text = [0u8; 1024];
    assert_eq!(
        unsafe { crate::last_error(id, &mut e, text.as_mut_ptr(), text.len() as u32) },
        OK
    );
    (
        e.status,
        e.source_cause,
        e.native_code,
        text[..e.required_text_bytes as usize].to_vec(),
    )
}
fn sticky(id: u64, m: &Memory, status: u32, expected_cursor: (u64, u64)) {
    let before = error_facts(id);
    let calls = m.calls;
    let mut v = [0x5A5A5A5A5A5A5A5Au64; 128];
    let mut p = output(&mut v, F64, 512);
    let mut s = Spec {
        size: size_of::<Spec>() as u32,
        sample_rate: 123,
        channels: 456,
        ..Default::default()
    };
    let old = spec_tuple(&s);
    assert_eq!(unsafe { crate::read(id, &mut p, &mut s) }, status);
    assert_eq!(unsafe { crate::drain(id, &mut p, &mut s) }, status);
    assert_eq!(unsafe { crate::seek(id, 0) }, status);
    assert_eq!(m.calls, calls);
    assert_eq!(cursor(id), expected_cursor);
    assert_eq!(error_facts(id), before);
    assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
    assert_eq!(spec_tuple(&s), old);
    assert!(v.iter().all(|x| *x == 0x5A5A5A5A5A5A5A5A));
}

#[test]
fn d73_actual_unprotected_profiles_native_f32_exact_f64_independent_seek_count_eof() {
    crate::adts::with_pce_candidate_for_test(|| {
        origins();
        let rows = matrix();
        let mut legs = 0;
        let mut maximum = 0f64;
        let mut absent_pts = 0;
        for row in &rows {
            assert_eq!(row.len(), 8);
            let channels = row[4].parse::<usize>().unwrap();
            let frames = row[5].parse::<u64>().unwrap();
            let rate = row[6].parse::<u32>().unwrap();
            let blocks = row[7].parse::<u64>().unwrap();
            let native = bytes(&row[2]);
            let reference = bytes(&row[3]);
            for representation in [F32, F64] {
                let mut memory = Memory::new(bytes(&row[1]));
                let owner = memory.open();
                let id = owner.0;
                let (i, s) = facts(id);
                assert_eq!((i.container, i.codec), (ADTS, CODEC_AAC_LC));
                assert_eq!(i.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
                assert_eq!(i.total_frames, 0);
                assert_eq!(
                    (s.sample_rate, s.channels, s.speaker_mask),
                    (rate, channels as u32, if channels == 1 { 4 } else { 3 })
                );
                maximum = maximum.max(read_suffix(
                    id,
                    representation,
                    channels,
                    0,
                    frames,
                    &native,
                    &reference,
                ));
                legs += 1;
                let ended = facts(id).0;
                assert_eq!(ended.total_frames, frames);
                assert_eq!(ended.flags & TRIM_KNOWN, 0);
                assert_ne!(ended.flags & TOTAL_OBSERVED, 0);
                let session = crate::get(id).unwrap();
                {
                    let state = session.state.lock().unwrap();
                    let d = state.decoder.as_ref().unwrap();
                    assert_eq!(d.adts_packet_frames, frames / 1024);
                    assert_eq!(d.adts_packet_transports, frames / 1024 / blocks);
                    assert_eq!(d.adts_timeline.decoded_frames(), frames / 1024);
                }
                for target in [0, 1, 1023, 1024, frames - 1, frames] {
                    let old = cursor(id);
                    assert_eq!(
                        unsafe { crate::seek(id, target) },
                        OK,
                        "{} target{target}",
                        row[0]
                    );
                    assert_eq!(cursor(id), (target, old.1 + 1));
                    maximum = maximum.max(read_suffix(
                        id,
                        representation,
                        channels,
                        target,
                        frames,
                        &native,
                        &reference,
                    ));
                    legs += 1;
                }
                if blocks > 1 {
                    absent_pts += 1;
                }
                assert!(memory.maximum_read <= 32768);
                drop(session);
                drop(owner);
                assert_eq!(unsafe { crate::cancel(id) }, INVALID);
            }
        }
        assert_eq!((rows.len(), legs), (24, 336));
        assert_eq!(absent_pts, 12);
        println!(
            "D73_PCM original_carriers=24 native_F32_exact_widened_F64_full_publicseek_suffix_EOF_legs={legs} genuine_grouped_handles={absent_pts} independent_max={maximum} unchanged4e-5=true initial_trim_total_unknown=true original_closes=48"
        );
    });
}

#[test]
fn d73_genuine_pce_borrowed_prefix_exact_extent_and_malformed_controls() {
    crate::adts::with_pce_candidate_for_test(|| {
        let mut carriers = 0;
        let mut splits = 0;
        let mut malformed = 0;
        for row in matrix() {
            let data = bytes(&row[1]);
            let header = crate::adts::header(data[..7].try_into().unwrap()).unwrap();
            if !header.needs_pce() {
                continue;
            }
            let crate::adts::PceRead::Complete(pce) =
                crate::adts::pce_prefix(header, &data[7..header.length()]).unwrap()
            else {
                panic!()
            };
            let used = pce.encoded().len();
            assert!(used <= crate::adts::MAX_PCE_BYTES);
            assert_eq!(pce.encoded(), &data[7..7 + used]);
            // Height-extension comments are semantic/CRC-bearing in the matched
            // reference, unlike ordinary opaque comments. Do not guess FC/FL-FR.
            let mut extension = data.clone();
            assert_eq!(pce.encoded()[6], 13);
            extension[14] = 0xac;
            assert_eq!(
                crate::adts::pce_prefix(header, &extension[7..7 + used])
                    .err()
                    .unwrap()
                    .kind,
                crate::adts::Kind::Unsupported
            );
            assert!(matches!(
                crate::adts::pce_prefix(header, &extension[7..7 + used - 1]).unwrap(),
                crate::adts::PceRead::Need(_)
            ));
            for end in 0..used {
                assert!(
                    matches!(crate::adts::pce_prefix(header,&data[7..7+end]).unwrap(),crate::adts::PceRead::Need(n)if n>end&&n<=used)
                );
                splits += 1;
            }
            let mut framing = crate::adts::Framing::with_pce(data.len() as u64, Some(pce.facts()));
            for (at, b) in data.chunks(1).enumerate() {
                framing.update(at as u64, b).unwrap();
            }
            assert_eq!(
                framing.configuration().unwrap().channels(),
                row[4].parse::<u32>().unwrap()
            );
            assert_eq!(
                framing.finish_at_eof(data.len() as u64).unwrap().samples(),
                row[5].parse::<u64>().unwrap()
            );
            for bit in [7usize * 8, 7 * 8 + 7, 7 * 8 + 9] {
                let mut bad = data.clone();
                bad[bit / 8] ^= 1 << (7 - bit % 8);
                assert!(crate::adts::pce_prefix(header, &bad[7..header.length()]).is_err());
                malformed += 1;
            }
            carriers += 1;
        }
        assert_eq!(carriers, 8);
        println!(
            "D73_PCE genuine_originals={carriers} every_prefix_split_needmore={splits} original_encoded_extent_exact=true malformed_profile_rate_or_leading_element={malformed} max_prefix={} actual_framing_bytes={} timeline_bytes={} PCE_bytes={} Io_bytes={} Decoder_bytes={}",
            crate::adts::MAX_BOOTSTRAP,
            size_of::<crate::adts::Framing>(),
            size_of::<crate::adts::Timeline>(),
            size_of::<crate::adts::Pce>(),
            size_of::<super::Io>(),
            size_of::<super::Decoder>()
        );
    });
}

#[test]
fn d73_grouped_received_pts_remains_native_missing_and_ordinals_are_distinct() {
    crate::adts::with_pce_candidate_for_test(|| {
        let mut present = 0;
        let mut missing = 0;
        let mut cases = 0;
        for row in matrix() {
            let blocks = row[7].parse::<usize>().unwrap();
            if blocks == 1 {
                continue;
            }
            let channels = row[4].parse::<usize>().unwrap();
            let frames = row[5].parse::<u64>().unwrap();
            let rate = row[6].parse::<u64>().unwrap();
            let mut m = Memory::new(bytes(&row[1]));
            m.chunk = 1;
            let owner = m.open();
            let id = owner.0;
            facts(id);
            let mut index = 0;
            loop {
                let mut storage = vec![0u64; 1024 * channels / 2];
                let mut p = output(&mut storage, F32, 1024 * channels * 4);
                let mut spec = Spec {
                    size: size_of::<Spec>() as u32,
                    ..Default::default()
                };
                let status = unsafe { crate::read(id, &mut p, &mut spec) };
                if status == EOF {
                    assert_eq!(index * 1024, frames);
                    break;
                }
                assert_eq!(status, OK);
                assert_eq!((p.frames, p.start_frame), (1024, index * 1024));
                let info = facts(id).0;
                if index as usize % blocks == 0 {
                    assert_eq!(
                        info.raw_pts,
                        (index * 1024 * (crate::adts::CODED_TIMEBASE_DEN as u64 / rate)) as i64
                    );
                    present += 1;
                } else {
                    assert_eq!(info.raw_pts, i64::MIN);
                    missing += 1;
                }
                let session = crate::get(id).unwrap();
                assert_eq!(
                    session
                        .state
                        .lock()
                        .unwrap()
                        .decoder
                        .as_ref()
                        .unwrap()
                        .adts_timeline
                        .decoded_frames(),
                    index + 1
                );
                index += 1;
            }
            drop(owner);
            cases += 1;
        }
        assert_eq!((cases, present, missing), (6, 26, 46));
        println!(
            "D73_NATIVE_PTS genuine_grouped_programs={cases} received_blocks_with_native_PTS={present} received_blocks_with_actual_NOPTS={missing} no_frame_timestamp_substitution=true accepted_original_rawblock_ordinal_count_exact=true onebyte_source_callbacks=true"
        );
    });
}

#[test]
fn d73_valid_maximum_comment_pce_actual_bootstrap_and_independent_eof_seek() {
    crate::adts::with_pce_candidate_for_test(|| {
        let rows = std::fs::read_to_string(
            PathBuf::from(std::env::var_os("KOUPHONIC_D_ADTS_PROFILES").unwrap())
                .with_file_name("MAX_PCE_CASES.tsv"),
        )
        .unwrap();
        let mut cases = 0;
        let mut legs = 0;
        for row in rows.lines() {
            let row: Vec<_> = row.split('\t').collect();
            let channels = row[4].parse::<usize>().unwrap();
            let native = bytes(row[2]);
            let reference = bytes(row[3]);
            assert_eq!(reference.len(), native.len());
            for representation in [F32, F64] {
                let mut m = Memory::new(bytes(row[1]));
                m.chunk = 1;
                let owner = m.open();
                let id = owner.0;
                facts(id);
                {
                    let session = crate::get(id).unwrap();
                    let state = session.state.lock().unwrap();
                    let d = state.decoder.as_ref().unwrap();
                    assert_eq!(d.io.bootstrap_len, 269);
                    assert_eq!(d.adts_pce.unwrap().encoded().len(), 262);
                }
                read_suffix(id, representation, channels, 0, 10240, &native, &reference);
                legs += 1;
                for target in [1, 1023, 10239, 10240] {
                    assert_eq!(unsafe { crate::seek(id, target) }, OK);
                    read_suffix(
                        id,
                        representation,
                        channels,
                        target,
                        10240,
                        &native,
                        &reference,
                    );
                    legs += 1;
                }
                drop(owner);
            }
            cases += 1;
        }
        assert_eq!((cases, legs), (2, 20));
        println!(
            "D73_PCE_MAX valid_comment255_carriers=2 independent_FAAD_native_F32_exact_F64_full_seek_EOF_legs={legs} original_PCE262bytes_within_derived263_bound=true actual_bootstrap269bytes_onebyte_callbacks=true no_new_reference_build=true"
        );
    });
}

#[test]
fn d73_exact_rawblock_protocol_all_rates_variable_grouping_and_invalid_transitions() {
    crate::adts::with_pce_candidate_for_test(|| {
        use crate::adts::{Decoded, Framing, Kind, Timeline};
        fn transport(index: u8, blocks: u8) -> [u8; 8] {
            [
                255,
                241,
                (1 << 6) | (index << 2),
                64,
                1,
                31,
                252 | (blocks - 1),
                0,
            ]
        }
        fn decoded(rate: u32, pts: i64) -> Decoded {
            Decoded {
                samples: 1024,
                pts,
                timebase_num: 1,
                timebase_den: crate::adts::CODED_TIMEBASE_DEN,
                rate,
                channels: 1,
                speaker_mask: 4,
                lc_profile: true,
                native_f32: true,
                skip_side_data: false,
            }
        }
        let rates = [
            96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
        ];
        let mut positive = 0;
        for (index, rate) in rates.into_iter().enumerate() {
            let transports = [
                transport(index as u8, 1),
                transport(index as u8, 4),
                transport(index as u8, 2),
                transport(index as u8, 3),
            ];
            let bytes: Vec<_> = transports.into_iter().flatten().collect();
            let mut f = Framing::new(bytes.len() as u64);
            for (at, b) in bytes.chunks(1).enumerate() {
                f.update(at as u64, b).unwrap();
            }
            assert_eq!((f.completed_frames(), f.completed_transports()), (10, 4));
            let mut t = Timeline::default();
            let mut ordinal = 0;
            for packet in &transports {
                let h = f.packet(packet).unwrap();
                t.stage(&f, h, ordinal).unwrap();
                t.accepted().unwrap();
                for n in 0..h.raw_blocks() {
                    let pts = if n == 0 {
                        (ordinal * 1024 * u64::from(crate::adts::CODED_TIMEBASE_DEN / rate)) as i64
                    } else {
                        i64::MIN
                    };
                    t.observe(&f, decoded(rate, pts)).unwrap();
                    ordinal += 1;
                }
            }
            assert_eq!(t.finish(&mut f, bytes.len() as u64, 10240).unwrap(), 10240);
            positive += 1;
        }
        let data = transport(3, 4);
        let mut f = Framing::new(8);
        f.update(0, &data).unwrap();
        let h = f.packet(&data).unwrap();
        let mut failures = 0;
        let mut t = Timeline::default();
        assert_eq!(
            t.observe(&f, decoded(48000, 0)).unwrap_err().kind,
            Kind::Invalid
        );
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        assert_eq!(
            t.observe(&f, decoded(48000, 0)).unwrap_err().kind,
            Kind::Invalid
        );
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        assert_eq!(t.accepted().unwrap_err().kind, Kind::Invalid);
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        assert_eq!(
            t.observe(&f, decoded(48000, i64::MIN)).unwrap_err().kind,
            Kind::Invalid
        );
        assert_eq!(t.decoded_frames(), 0);
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        t.observe(&f, decoded(48000, 0)).unwrap();
        assert_eq!(t.stage(&f, h, 1).unwrap_err().kind, Kind::Invalid);
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        t.observe(&f, decoded(48000, 0)).unwrap();
        assert_eq!(
            t.observe(&f, decoded(48000, 602113)).unwrap_err().kind,
            Kind::Invalid
        );
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        let mut bad = decoded(48000, 0);
        bad.samples = 4096;
        assert_eq!(t.observe(&f, bad).unwrap_err().kind, Kind::Invalid);
        failures += 1;
        let mut t = Timeline::default();
        t.stage(&f, h, 0).unwrap();
        t.accepted().unwrap();
        t.observe(&f, decoded(48000, 0)).unwrap();
        assert_eq!(t.finish(&mut f, 8, 1024).unwrap_err().kind, Kind::Invalid);
        failures += 1;
        let mut short = Framing::new(8);
        short.update(0, &data[..7]).unwrap();
        assert_eq!(
            Timeline::default().stage(&short, h, 0).unwrap_err().kind,
            Kind::Invalid
        );
        failures += 1;
        assert_eq!((positive, failures), (13, 9));
        println!(
            "D73_PROTOCOL pure_all13_rate_divisibility_variable_1_4_2_3_groups={positive} accepted_ordinal_and_firstPTS_invariants=9 strict_negatives={failures} no_synthetic_AAC_PCM_claim=true"
        );
    });
}

#[test]
fn d73_grouped_transport_boundaries_seek_exact_suffix_and_whole_omissions_are_shorter() {
    crate::adts::with_pce_candidate_for_test(|| {
        let mut legs = 0;
        let mut shorter = 0;
        for row in matrix() {
            if !row[0].starts_with("fdk-") {
                continue;
            }
            let blocks = row[7].parse::<u64>().unwrap();
            let channels = row[4].parse::<usize>().unwrap();
            let frames = row[5].parse::<u64>().unwrap();
            let good = bytes(&row[1]);
            let native = bytes(&row[2]);
            let reference = bytes(&row[3]);
            if blocks > 1 {
                let mut m = Memory::new(good.clone());
                let owner = m.open();
                let id = owner.0;
                facts(id);
                for target in [
                    blocks * 1024 - 1,
                    blocks * 1024,
                    blocks * 1024 + 1,
                    blocks * 2048,
                ] {
                    assert_eq!(unsafe { crate::seek(id, target) }, OK);
                    read_suffix(id, F64, channels, target, frames, &native, &reference);
                    legs += 1;
                }
                drop(owner);
            }
            let mut at = 0;
            let mut last = 0;
            while at < good.len() {
                last = at;
                at += ((usize::from(good[at + 3] & 3)) << 11)
                    | (usize::from(good[at + 4]) << 3)
                    | usize::from(good[at + 5] >> 5);
            }
            let observed = frames - blocks * 1024;
            let mut m = Memory::new(good[..last].to_vec());
            let owner = m.open();
            let id = owner.0;
            assert_eq!(facts(id).0.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
            read_suffix(
                id,
                F64,
                channels,
                0,
                observed,
                &native[..observed as usize * channels * 4],
                &reference[..observed as usize * channels * 2],
            );
            assert_eq!(facts(id).0.total_frames, observed);
            drop(owner);
            shorter += 1;
        }
        assert_eq!((legs, shorter), (24, 8));
        println!(
            "D73_TRANSPORT_BOUNDARIES genuine_grouped_boundary_minus1_exact_plus1_later_F64_suffix_EOF_legs={legs} whole_final_transport_omissions_valid_shorter={shorter} observed_count_not_inferred_corruption=true independent_references_unchanged=true"
        );
    });
}

#[test]
fn d73_pce_and_grouped_id3_footer_views_keep_physical_prefix_and_skip_body() {
    crate::adts::with_pce_candidate_for_test(|| {
        let original_rows = matrix();
        let extra = std::fs::read_to_string(
            PathBuf::from(std::env::var_os("KOUPHONIC_D_ADTS_PROFILES").unwrap())
                .with_file_name("MAX_PCE_CASES.tsv"),
        )
        .unwrap();
        let max: Vec<String> = extra
            .lines()
            .next()
            .unwrap()
            .split('\t')
            .map(str::to_string)
            .collect();
        let grouped = original_rows
            .into_iter()
            .find(|r| r[0] == "fdk-c2-crc0-rdb4")
            .unwrap();
        let mut legs = 0;
        for row in [max, grouped] {
            let channels = row[4].parse::<usize>().unwrap();
            let frames = row[5].parse::<u64>().unwrap();
            let native = bytes(&row[2]);
            let reference = bytes(&row[3]);
            let mut data = b"ID3\x04\x00\x10\x00\x00\x00\x20".to_vec();
            data.extend_from_slice(&[0xd7; 32]);
            data.extend_from_slice(b"3DI\x04\x00\x10\x00\x00\x00\x20");
            assert_eq!(data.len(), 52);
            data.extend_from_slice(&bytes(&row[1]));
            let mut m = Memory::new(data);
            m.record_ranges = true;
            let owner = m.open();
            let id = owner.0;
            facts(id);
            read_suffix(id, F64, channels, 0, frames, &native, &reference);
            legs += 1;
            for target in [1, frames, 0] {
                assert_eq!(unsafe { crate::seek(id, target) }, OK);
                read_suffix(id, F64, channels, target, frames, &native, &reference);
                legs += 1;
            }
            for (at, n) in &m.ranges {
                assert!(
                    *at >= 42 || at + u64::from(*n) <= 10,
                    "opaque body request {at}+{n}"
                );
            }
            let session = crate::get(id).unwrap();
            {
                let state = session.state.lock().unwrap();
                let d = state.decoder.as_ref().unwrap();
                assert_eq!(d.io.view.physical_range(0, 0).unwrap(), 52);
                assert_eq!(d.io.view.logical_length(), (m.bytes.len() - 52) as u64);
            }
            drop(session);
            drop(owner);
        }
        assert_eq!(legs, 8);
        println!(
            "D73_ID3 original_max_comment_PCE_and_group4_programs=2 physical_header_footer_audio_view_F64_full_seek_EOF_legs={legs} no_opaque_body_requests=true source_audio_origin52_exact=true"
        );
    });
}

#[test]
fn d73_real_pce_reopen_comment_conflict_and_new_callback_causes_are_atomic() {
    crate::adts::with_pce_candidate_for_test(|| {
        let row = matrix()
            .into_iter()
            .find(|r| r[0] == "r48000-c2-mpeg4-pce1")
            .unwrap();
        let good = bytes(&row[1]);
        let header = crate::adts::header(good[..7].try_into().unwrap()).unwrap();
        let crate::adts::PceRead::Complete(pce) =
            crate::adts::pce_prefix(header, &good[7..header.length()]).unwrap()
        else {
            panic!()
        };
        let mut cases = 0;
        for mode in [0, 1, 2, 3] {
            let mut m = Memory::new(good.clone());
            let owner = m.open();
            let id = owner.0;
            facts(id);
            let mut storage = [0u64; 512];
            let mut p = output(&mut storage, F64, 1024);
            let mut spec = Spec {
                size: size_of::<Spec>() as u32,
                ..Default::default()
            };
            assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, OK);
            assert!(p.frames > 0);
            let old = cursor(id);
            let calls = m.calls;
            let expected = if mode == 0 {
                let last = 7 + pce.encoded().len() - 1;
                m.bytes[last] ^= 1;
                let crate::adts::PceRead::Complete(changed) =
                    crate::adts::pce_prefix(header, &m.bytes[7..header.length()]).unwrap()
                else {
                    panic!()
                };
                assert_eq!(changed.facts(), pce.facts());
                assert_ne!(changed.encoded(), pce.encoded());
                INVALID
            } else {
                m.fail_at = Some(7);
                m.mode = mode;
                if mode == 2 { CANCELED } else { IO }
            };
            assert_eq!(unsafe { crate::seek(id, 1) }, expected);
            assert!(m.calls > calls);
            assert_eq!(cursor(id), old);
            if mode != 0 {
                assert_eq!(error_facts(id).1, 0xD660_1234);
            }
            sticky(id, &m, expected, old);
            drop(owner);
            assert_eq!(unsafe { crate::cancel(id) }, INVALID);
            cases += 1;
        }
        for mode in [1, 2, 3] {
            let mut m = Memory::new(good.clone());
            let owner = m.open();
            let id = owner.0;
            m.fail_at = Some(7);
            m.mode = mode;
            let mut storage = [0x5a5a5a5a5a5a5a5au64; 128];
            let mut p = output(&mut storage, F64, 512);
            let mut spec = Spec {
                size: size_of::<Spec>() as u32,
                sample_rate: 123,
                ..Default::default()
            };
            let before = spec_tuple(&spec);
            let expected = if mode == 2 { CANCELED } else { IO };
            assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, expected);
            assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
            assert!(storage.iter().all(|v| *v == 0x5a5a5a5a5a5a5a5a));
            assert_eq!(spec_tuple(&spec), before);
            assert!(
                crate::get(id)
                    .unwrap()
                    .state
                    .lock()
                    .unwrap()
                    .decoder
                    .is_none()
            );
            assert_eq!(error_facts(id).1, 0xD660_1234);
            let calls = m.calls;
            assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, expected);
            assert_eq!(unsafe { crate::seek(id, 0) }, expected);
            assert_eq!(m.calls, calls);
            drop(owner);
            cases += 1;
        }
        assert_eq!(cases, 7);
        println!(
            "D73_PCE_ATOMIC valid_same_facts_different_comment_reopen_conflict=1 new_source_fault_callbacks_during_bootstrap_or_seek=6 IO_cancel_IOovercancel=true failed_output_spec_frames_cursor_revision_unchanged=true sticky_cause_no_later_callbacks_original_close=true"
        );
    });
}

#[test]
fn d73_grouped_new_late_io_cancel_and_partial_transport_failure_are_atomic() {
    crate::adts::with_pce_candidate_for_test(|| {
        let row = matrix()
            .into_iter()
            .find(|r| r[0] == "fdk-c2-crc0-rdb4")
            .unwrap();
        let good = bytes(&row[1]);
        let mut cases = 0;
        for mode in [1, 2, 3] {
            let mut m = Memory::new(good.clone());
            let owner = m.open();
            let id = owner.0;
            facts(id);
            let mut storage = [0u64; 512];
            let mut p = output(&mut storage, F64, 1024);
            let mut spec = Spec {
                size: size_of::<Spec>() as u32,
                ..Default::default()
            };
            assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, OK);
            let session = crate::get(id).unwrap();
            let position = session
                .state
                .lock()
                .unwrap()
                .decoder
                .as_ref()
                .unwrap()
                .io
                .position;
            drop(session);
            assert!(position < good.len() as u64);
            m.fail_at = Some(position);
            m.mode = mode;
            let expected = if mode == 2 { CANCELED } else { IO };
            let old_calls = m.calls;
            let mut hit = false;
            for _ in 0..1000 {
                storage.fill(0x5a5a5a5a5a5a5a5a);
                let mut p = output(&mut storage, F64, 1024);
                let old = cursor(id);
                let mut spec = Spec {
                    size: size_of::<Spec>() as u32,
                    sample_rate: 123,
                    ..Default::default()
                };
                let before = spec_tuple(&spec);
                let status = unsafe { crate::read(id, &mut p, &mut spec) };
                if status == OK {
                    continue;
                }
                assert_eq!(status, expected);
                assert!(m.calls > old_calls);
                assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
                assert!(storage.iter().all(|v| *v == 0x5a5a5a5a5a5a5a5a));
                assert_eq!(spec_tuple(&spec), before);
                assert_eq!(error_facts(id).1, 0xD660_1234);
                sticky(id, &m, status, old);
                hit = true;
                break;
            }
            assert!(hit);
            drop(owner);
            cases += 1;
        }
        assert_eq!(cases, 3);
        println!(
            "D73_GROUPED_SOURCE actual_new_late_callbacks=3 accepted_multiblock_prefix=true IO_cancel_IOovercancel=true failure_atomic_sticky_and_original_close=true"
        );
    });
}

#[test]
fn d73_actual_partial_transports_and_inflated_block_counts_fail_atomically() {
    crate::adts::with_pce_candidate_for_test(|| {
        let mut cases = 0;
        let mut prefix_cases = 0;
        for row in matrix() {
            let good = bytes(&row[1]);
            let mut at = 0;
            let mut last = 0;
            while at < good.len() {
                last = at;
                at += ((usize::from(good[at + 3] & 3)) << 11)
                    | (usize::from(good[at + 4]) << 3)
                    | usize::from(good[at + 5] >> 5);
            }
            let mut variants = vec![
                good[..last + 1].to_vec(),
                good[..last + 6].to_vec(),
                good[..last + 7].to_vec(),
                good[..good.len() - 1].to_vec(),
            ];
            if row[7] == "1" {
                let mut inflated = good.clone();
                inflated[6] = (inflated[6] & 252) | 3;
                variants.push(inflated);
            }
            for data in variants {
                let mut m = Memory::new(data);
                let owner = m.open();
                let id = owner.0;
                facts(id);
                let mut prefix = 0;
                let mut hit = false;
                for _ in 0..2000 {
                    let mut storage = [0x5a5a5a5a5a5a5a5au64; 512];
                    let mut p = output(&mut storage, F64, 1024);
                    let mut s = Spec {
                        size: size_of::<Spec>() as u32,
                        sample_rate: 123,
                        channels: 456,
                        ..Default::default()
                    };
                    let spec_before = spec_tuple(&s);
                    let old = cursor(id);
                    let status = unsafe { crate::read(id, &mut p, &mut s) };
                    if status == OK {
                        prefix += u64::from(p.frames);
                        continue;
                    }
                    assert_eq!(
                        status,
                        INVALID,
                        "{} partial/inflated prefix{prefix} cause{:?}",
                        row[0],
                        error_facts(id)
                    );
                    assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
                    assert_eq!(spec_tuple(&s), spec_before);
                    assert!(storage.iter().all(|v| *v == 0x5a5a5a5a5a5a5a5a));
                    sticky(id, &m, status, old);
                    hit = true;
                    break;
                }
                assert!(hit);
                prefix_cases += usize::from(prefix > 0);
                drop(owner);
                cases += 1;
            }
        }
        assert_eq!(cases, 114);
        assert!(prefix_cases > 0);
        println!(
            "D73_TRUNCATION actual_partial_final_transport_or_inflated_rawcount_refusals={cases} after_nonempty_prefix={prefix_cases} unchanged_caller_bytes_frames_spec_cursor_revision=true sticky_original_close_no_later_callbacks=true whole_transport_omission_separate=true"
        );
    });
}

#[test]
fn d73_pce_release_gate_stays_closed_until_original_and_native_join() {
    assert!(!crate::adts::pce_candidate_enabled());
    let row = matrix()
        .into_iter()
        .find(|r| r[0] == "r48000-c1-mpeg4-pce1")
        .unwrap();
    let mut m = Memory::new(bytes(&row[1]));
    let owner = m.open();
    let id = owner.0;
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        sample_rate: 123,
        ..Default::default()
    };
    let before = spec_tuple(&spec);
    assert_eq!(
        unsafe { crate::stream_info(id, &mut info, &mut spec) },
        UNSUPPORTED
    );
    assert_eq!(spec_tuple(&spec), before);
    assert_eq!(m.calls, 1);
    assert!(
        crate::get(id)
            .unwrap()
            .state
            .lock()
            .unwrap()
            .decoder
            .is_none()
    );
    drop(owner);
    for name in ["r7350-c1-mpeg2-pce0", "fdk-c2-crc0-rdb4"] {
        let row = matrix().into_iter().find(|r| r[0] == name).unwrap();
        let mut memory = Memory::new(bytes(&row[1]));
        let owner = memory.open();
        let id = owner.0;
        facts(id);
        let channels = row[4].parse::<usize>().unwrap();
        let frames = row[5].parse::<u64>().unwrap();
        read_suffix(
            id,
            F64,
            channels,
            0,
            frames,
            &bytes(&row[2]),
            &bytes(&row[3]),
        );
        assert!(!crate::adts::pce_candidate_enabled());
        drop(owner);
    }
    crate::adts::with_pce_candidate_for_test(|| assert!(crate::adts::pce_candidate_enabled()));
    assert!(!crate::adts::pce_candidate_enabled());
    println!(
        "D73_PCE_GATE release_closed=true private_test_scope_restores=true before_PCE_body_read_and_codec=true fixed_configuration_MPEG2_7350_and_grouped_release_source_programs=2 original_capture_and_inband_guard_join_required=true"
    );
}

#[test]
fn d73_unclosed_late_pce_coherence_behavior_on_original_r179_is_preserved() {
    crate::adts::with_pce_candidate_for_test(|| {
        let text = std::fs::read_to_string(
            PathBuf::from(std::env::var_os("KOUPHONIC_D_ADTS_PROFILES").unwrap())
                .with_file_name("LATE_PCE_CASES.tsv"),
        )
        .unwrap();
        let mut cases = 0;
        for line in text.lines() {
            let row: Vec<_> = line.split('\t').collect();
            let mut m = Memory::new(bytes(row[1]));
            let owner = m.open();
            let id = owner.0;
            facts(id);
            read_suffix(id, F64, 1, 0, 10240, &bytes(row[2]), &bytes(row[3]));
            drop(owner);
            cases += 1;
        }
        assert_eq!(cases, 2);
        println!(
            "D73_LATE_PCE_DIAGNOSTIC R179_accepts_repeated_same_program_and_late_rate_mismatch=2 first_original_PCE_unchanged=true native_late_fields_not_reauthenticated_by_Rust=true source_coherence_guard_proposal_NOT_executed=true not_positive_qualification_of_mismatch=true PCE_release_remains_closed=true"
        );
    });
}

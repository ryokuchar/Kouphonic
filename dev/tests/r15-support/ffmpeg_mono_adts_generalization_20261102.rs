// GPL-3.0-only. Original integer/independent FAAD2 PCM, real constructors,
// coherent ADTS facts, malformed input and original ABI retirement.
use super::*;
use std::{
    ffi::c_void,
    mem::{size_of, size_of_val},
    path::PathBuf,
};
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    chunk: usize,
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
    let source = unsafe { &mut *context.cast::<Memory>() };
    source.calls += 1;
    source.max_read = source.max_read.max(cap as usize);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if at == source.bytes.len() as u64 {
        return EOF;
    }
    if at > source.bytes.len() as u64 {
        return IO;
    }
    let length = (cap as usize)
        .min(source.chunk)
        .min(source.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(source.bytes.as_ptr().add(at as usize), out, length);
        *actual = length as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            chunk: usize::MAX,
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
fn fixture_root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_D_MONO_ADTS_FIXTURES")
            .expect("Admit the complete D04/D05 fixture manifest first"),
    )
}
fn native_origins() {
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
            let length =
                unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!((1..path.len()).contains(&(length as usize)));
            let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(root.join(name)).unwrap()
            );
            println!("D0405_EXACT_CODEC_ORIGIN {name} {}", actual.display());
        }
    }
}
#[test]
fn d0405_real_profiles_independent_pcm_count_layout_trim_seek_eof() {
    native_origins();
    let root = fixture_root();
    let rows = std::fs::read_to_string(root.join("cases.tsv")).unwrap();
    let mut lossless = 0;
    let mut adts = 0;
    let mut maximum_aac_difference = 0.0f64;
    for row in rows.lines() {
        let columns: Vec<_> = row.split('\t').collect();
        assert_eq!(columns.len(), 9);
        let number = |i: usize| columns[i].parse::<u64>().unwrap();
        let is_adts = columns[0] == "adts";
        let rate = number(3) as u32;
        let channels = number(4) as usize;
        let total = number(6);
        let mut memory = Memory::new(std::fs::read(root.join(columns[1])).unwrap());
        let mut decoder = Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO)
            .unwrap_or_else(|e| panic!("{}: {e:?}", columns[1]));
        assert_eq!(
            (decoder.info.codec, decoder.info.container),
            (number(2) as u32, number(8) as u32),
            "{}",
            columns[1]
        );
        assert_eq!(
            (
                decoder.spec.sample_rate,
                decoder.spec.channels,
                decoder.spec.valid_bits
            ),
            (rate, channels as u32, number(5) as u32)
        );
        assert_eq!(decoder.spec.speaker_mask, if channels == 1 { 4 } else { 3 });
        assert_eq!(decoder.spec.representation, if is_adts { F32 } else { I32 });
        if is_adts {
            assert_eq!(decoder.info.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
            assert_eq!(
                (decoder.info.timebase_num, decoder.info.timebase_den),
                (1, crate::adts::CODED_TIMEBASE_DEN)
            );
        } else {
            assert_eq!(
                decoder.info.flags & (TOTAL_KNOWN | TRIM_KNOWN),
                TOTAL_KNOWN | TRIM_KNOWN
            );
            assert_eq!(decoder.info.total_frames, total);
        }
        let bytes = std::fs::read(root.join(columns[7])).unwrap();
        let integer_oracle: Vec<i32> = if is_adts {
            Vec::new()
        } else {
            bytes
                .chunks_exact(4)
                .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
                .collect()
        };
        let oracle: Vec<f64> = if is_adts {
            bytes
                .chunks_exact(4)
                .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap())))
                .collect()
        } else {
            integer_oracle
                .iter()
                .map(|v| f64::from(*v) / 2147483648.0)
                .collect()
        };
        assert_eq!(oracle.len(), total as usize * channels);
        for (leg, start) in [0, 0, 1, 1023.min(total), 4096.min(total), total - 1, total]
            .into_iter()
            .enumerate()
        {
            if leg != 0 {
                assert_eq!(
                    decoder.seek(start).unwrap(),
                    OK,
                    "{} seek {start}",
                    columns[1]
                );
            }
            let integer = !is_adts && leg % 2 == 0;
            let mut at = start;
            let mut ended = false;
            for _ in 0..10000 {
                let mut integers = [0x5a5a5a5a; 1024];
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
                    .unwrap_or_else(|e| panic!("{} at {at}: {e:?}", columns[1]));
                assert_eq!(pcm.start_frame, at);
                if status == EOF {
                    assert_eq!(pcm.frames, 0);
                    ended = true;
                    break;
                }
                assert_eq!(status, OK);
                assert!((1..=512).contains(&pcm.frames));
                for i in 0..pcm.frames as usize * channels {
                    let index = at as usize * channels + i;
                    if integer {
                        assert_eq!(
                            integers[i], integer_oracle[index],
                            "{} sample {index}",
                            columns[1]
                        );
                    } else if is_adts {
                        let difference = (floats[i] - oracle[index]).abs();
                        maximum_aac_difference = maximum_aac_difference.max(difference);
                        assert!(
                            difference <= 4e-5,
                            "{} sample {index}: native {} independent {} diff {difference}",
                            columns[1],
                            floats[i],
                            oracle[index]
                        );
                    } else {
                        assert_eq!(floats[i], oracle[index], "{} sample {index}", columns[1]);
                    }
                }
                at += u64::from(pcm.frames);
            }
            assert!(ended);
            assert_eq!(at, total);
            assert_eq!(decoder.info.total_frames, total);
            if is_adts {
                assert_eq!(decoder.info.flags & TRIM_KNOWN, 0);
            }
        }
        assert!(memory.max_read <= 32768);
        drop(decoder);
        if is_adts {
            adts += 1;
        } else {
            lossless += 1;
        }
    }
    assert_eq!((lossless, adts), (50, 24));
    println!(
        "D0405_MATRIX lossless={lossless} adts={adts} full_or_suffix_eof_legs=518 maximum_independent_faad_difference={maximum_aac_difference}"
    );
}
fn frame(index: u8, channels: u8, length: usize) -> Vec<u8> {
    assert!((8..=8191).contains(&length));
    let mut out = vec![0; length];
    out[..7].copy_from_slice(&[
        255,
        0xf1,
        (1 << 6) | (index << 2) | (channels >> 2),
        ((channels & 3) << 6) | ((length >> 11) as u8 & 3),
        (length >> 3) as u8,
        ((length & 7) << 5) as u8 | 31,
        0xfc,
    ]);
    out
}
#[test]
fn d0405_framing_all_rates_channels_splits_rational_ticks_and_timeline() {
    let rates = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    for (index, rate) in rates.into_iter().enumerate() {
        for channels in [1u8, 2] {
            let bytes = [
                frame(index as u8, channels, 8),
                frame(index as u8, channels, 17),
                frame(index as u8, channels, 8191),
            ]
            .concat();
            for split in [1usize, 2, 3, 6, 7, 8, 31, 8191, 32768] {
                let mut framing = crate::adts::Framing::new(bytes.len() as u64);
                for (part, data) in bytes.chunks(split).enumerate() {
                    framing.update((part * split) as u64, data).unwrap();
                }
                let configuration = framing.configuration().unwrap();
                assert_eq!(
                    (
                        configuration.rate(),
                        configuration.channels(),
                        configuration.speaker_mask()
                    ),
                    (rate, u32::from(channels), if channels == 1 { 4 } else { 3 })
                );
                assert_eq!(
                    u64::from(rate) * configuration.frame_ticks(),
                    u64::from(crate::adts::CODED_TIMEBASE_DEN) * 1024
                );
                let mut timeline = crate::adts::Timeline::default();
                for n in 0..3 {
                    let packet = frame(index as u8, channels, [8, 17, 8191][n as usize]);
                    timeline
                        .stage(&framing, framing.packet(&packet).unwrap(), n)
                        .unwrap();
                    timeline.accepted().unwrap();
                    timeline
                        .observe(
                            &framing,
                            crate::adts::Decoded {
                                samples: 1024,
                                pts: (n * configuration.frame_ticks()) as i64,
                                timebase_num: 1,
                                timebase_den: crate::adts::CODED_TIMEBASE_DEN,
                                rate,
                                channels: u32::from(channels),
                                speaker_mask: configuration.speaker_mask(),
                                lc_profile: true,
                                native_f32: true,
                                skip_side_data: false,
                            },
                        )
                        .unwrap();
                }
                assert_eq!(
                    timeline
                        .finish(&mut framing, bytes.len() as u64, 3072)
                        .unwrap(),
                    3072
                );
                for packet in [
                    frame(index as u8, channels, 8),
                    frame(index as u8, channels, 8191),
                ] {
                    assert_eq!(
                        crate::adts::packet_header(&packet).unwrap().length(),
                        packet.len()
                    );
                }
            }
        }
    }
}
#[test]
fn d0405_reserved_profiles_configuration_changes_and_native_facts_stay_fenced() {
    use crate::adts::{Decoded, Framing, Kind, Timeline};
    let valid = frame(3, 1, 17);
    let mut bad = Vec::new();
    for index in 13..=15 {
        bad.push((frame(index, 1, 17), Kind::Invalid));
    }
    for channels in [0, 3, 4, 5, 6, 7] {
        bad.push((frame(3, channels, 17), Kind::Unsupported));
    }
    for field in 0..2 {
        let mut bytes = valid.clone();
        if field == 0 {
            bytes[1] &= !1;
        } else {
            bytes[2] &= 0x3f;
        }
        bad.push((bytes, Kind::Unsupported));
    }
    for (bytes, expected) in bad {
        let mut framing = Framing::new(bytes.len() as u64);
        let first = framing.update(0, &bytes).unwrap_err();
        assert_eq!(first.kind, expected);
        assert_eq!(framing.update(0, &valid).unwrap_err(), first);
        assert_eq!(
            framing.finish_at_eof(bytes.len() as u64).unwrap_err(),
            first
        );
    }
    for changed in [frame(4, 1, 17), frame(3, 2, 17)] {
        let mut framing = Framing::new(34);
        framing.update(0, &valid).unwrap();
        assert_eq!(
            framing.update(17, &changed).unwrap_err().kind,
            Kind::Unsupported
        );
    }
    for end in 0..17 {
        let mut framing = Framing::new(17);
        if end != 0 {
            framing.update(0, &valid[..end]).unwrap();
        }
        assert!(framing.finish_at_eof(end as u64).is_err());
    }
    for field in 0..8 {
        let mut framing = Framing::new(17);
        framing.update(0, &valid).unwrap();
        let mut decoded = Decoded {
            samples: 1024,
            pts: 0,
            timebase_num: 1,
            timebase_den: crate::adts::CODED_TIMEBASE_DEN,
            rate: 48000,
            channels: 1,
            speaker_mask: 4,
            lc_profile: true,
            native_f32: true,
            skip_side_data: false,
        };
        match field {
            0 => decoded.rate = 44100,
            1 => decoded.channels = 2,
            2 => decoded.speaker_mask = 1,
            3 => decoded.lc_profile = false,
            4 => decoded.native_f32 = false,
            5 => decoded.skip_side_data = true,
            6 => decoded.samples = 960,
            _ => decoded.pts = 1,
        };
        let mut timeline = Timeline::default();
        timeline
            .stage(&framing, framing.packet(&valid).unwrap(), 0)
            .unwrap();
        timeline.accepted().unwrap();
        assert!(timeline.observe(&framing, decoded).is_err());
        assert!(timeline.finish(&mut framing, 17, 1024).is_err());
    }
}
#[test]
fn d0405_wavpack_every_block_binds_output_channels_precision_and_timeline() {
    let root = fixture_root();
    for bits in [16, 24, 32] {
        for channels in [1, 2] {
            let total = if channels == 1 { 32777 } else { 4099 };
            let bytes =
                std::fs::read(root.join(format!("wavpack-c{channels}-b{bits}-r48000-n{total}.wv")))
                    .unwrap();
            let mut at = 0;
            let mut index = 0u64;
            let mut blocks = 0;
            while bytes.get(at..at + 4) == Some(b"wvpk") {
                let length =
                    u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize + 8;
                let block = &bytes[at..at + length];
                crate::admission::wavpack_packet(
                    block,
                    total,
                    index,
                    bits,
                    channels,
                    u16::from_le_bytes(block[8..10].try_into().unwrap()),
                    48000,
                )
                .unwrap();
                let mut changed = block.to_vec();
                changed[24] ^= 4;
                assert_eq!(
                    crate::admission::wavpack_packet(
                        &changed,
                        total,
                        index,
                        bits,
                        channels,
                        u16::from_le_bytes(block[8..10].try_into().unwrap()),
                        48000
                    )
                    .unwrap_err()
                    .status,
                    INVALID
                );
                let mut changed = block.to_vec();
                changed[24] ^= 1;
                assert!(
                    crate::admission::wavpack_packet(
                        &changed,
                        total,
                        index,
                        bits,
                        channels,
                        u16::from_le_bytes(block[8..10].try_into().unwrap()),
                        48000
                    )
                    .is_err()
                );
                let mut changed = block.to_vec();
                changed[24] |= 8;
                assert!(
                    crate::admission::wavpack_packet(
                        &changed,
                        total,
                        index,
                        bits,
                        channels,
                        u16::from_le_bytes(block[8..10].try_into().unwrap()),
                        48000
                    )
                    .is_err()
                );
                index += u64::from(u32::from_le_bytes(block[20..24].try_into().unwrap()));
                at += length;
                blocks += 1;
            }
            assert!(blocks >= if channels == 1 { 2 } else { 1 });
            assert_eq!(index, total);
        }
    }
}
#[test]
fn d0405_actual_abi_profile_failure_is_sticky_and_original_owner_closes() {
    struct Owner(u64);
    impl Drop for Owner {
        fn drop(&mut self) {
            assert_eq!(unsafe { crate::close(self.0) }, OK);
        }
    }
    let root = fixture_root();
    let good = std::fs::read(root.join("adts-c1-r24000.aac")).unwrap();
    for mode in 0..4 {
        let mut bad = good.clone();
        match mode {
            0 => bad[1] &= !1,
            1 => bad[2] = (bad[2] & !0x3c) | (12 << 2),
            2 => {
                bad[2] &= !1;
                bad[3] &= 0x3f;
            }
            _ => bad[6] |= 1,
        };
        let mut memory = Memory::new(bad);
        let source = memory.source();
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        let owner = Owner(id);
        let mut samples = [0x5a5a5a5au32; 1024];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F32,
            data: samples.as_mut_ptr().cast(),
            capacity_bytes: size_of_val(&samples) as u64,
            frames: 77,
            representation: 0,
            start_frame: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, UNSUPPORTED);
        let calls = memory.calls;
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, UNSUPPORTED);
        assert_eq!(
            unsafe { crate::drain(id, &mut pcm, &mut spec) },
            UNSUPPORTED
        );
        assert_eq!(unsafe { crate::seek(id, 0) }, UNSUPPORTED);
        assert_eq!(memory.calls, calls);
        assert_eq!((pcm.frames, pcm.start_frame), (77, 99));
        assert!(samples.iter().all(|v| *v == 0x5a5a5a5a));
        drop(owner);
    }
}

#[test]
fn d0405_actual_abi_late_wavpack_faults_and_cancel_retire_original_owner() {
    struct Owner(u64);
    impl Drop for Owner {
        fn drop(&mut self) {
            assert_eq!(unsafe { crate::close(self.0) }, OK);
        }
    }
    let root = fixture_root();
    let good = std::fs::read(root.join("wavpack-c1-b32-r48000-n32777.wv")).unwrap();
    let mut blocks = Vec::new();
    let mut at = 0;
    while good.get(at..at + 4) == Some(b"wvpk") {
        blocks.push(at);
        at += u32::from_le_bytes(good[at + 4..at + 8].try_into().unwrap()) as usize + 8;
    }
    assert!(blocks.len() >= 8);
    let late = blocks[blocks.len() - 2];
    assert!(late > 32768, "Exercise a later original callback extent");
    let mut failure_count = 0;
    let mut canceled_count = 0;
    for mode in 0..12 {
        let mut bytes = good.clone();
        let cancel = mode >= 6;
        let expected = if cancel {
            CANCELED
        } else if mode == 2 {
            UNSUPPORTED
        } else if mode == 5 {
            // Truncated payload reaches the native demux failure path, whose
            // existing ABI status is IO; header proof faults remain INVALID.
            IO
        } else {
            INVALID
        };
        if !cancel {
            match mode {
                0 => bytes[late + 24] ^= 4,
                1 => bytes[late + 24] ^= 1,
                2 => bytes[late + 24] |= 8,
                3 => bytes[late + 16] ^= 1,
                4 => bytes[late + 12] ^= 1,
                _ => bytes.truncate(late + 33),
            }
        } else {
            bytes = std::fs::read(root.join(match (mode - 6) / 2 {
                0 => "alac-c1-b24-r48000-n32777.m4a",
                1 => "wavpack-c1-b32-r48000-n32777.wv",
                _ => "adts-c1-r24000.aac",
            }))
            .unwrap();
        }
        let mut memory = Memory::new(bytes);
        let source = memory.source();
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        let owner = Owner(id);
        let mut samples = [0x5a5a5a5au32; 1024];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: 0,
            data: samples.as_mut_ptr().cast(),
            capacity_bytes: size_of_val(&samples) as u64,
            frames: 77,
            representation: 0,
            start_frame: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        if cancel {
            if mode % 2 == 1 {
                assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
                assert!(pcm.frames > 0);
            }
            assert_eq!(unsafe { crate::cancel(id) }, OK);
        }
        let mut frames_before_failure = 0u64;
        let mut failed = false;
        for _ in 0..1000 {
            samples.fill(0x5a5a5a5a);
            pcm.frames = 77;
            pcm.start_frame = 99;
            let status = unsafe { crate::read(id, &mut pcm, &mut spec) };
            if status == OK {
                assert!(!cancel);
                assert_eq!(pcm.start_frame, frames_before_failure);
                frames_before_failure += u64::from(pcm.frames);
                continue;
            }
            assert_eq!(
                status, expected,
                "mode {mode} prefix {frames_before_failure}"
            );
            assert_eq!((pcm.frames, pcm.start_frame), (77, 99));
            assert!(samples.iter().all(|v| *v == 0x5a5a5a5a));
            let calls = memory.calls;
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, expected);
            assert_eq!(unsafe { crate::drain(id, &mut pcm, &mut spec) }, expected);
            assert_eq!(unsafe { crate::seek(id, 0) }, expected);
            assert_eq!(memory.calls, calls);
            assert!(frames_before_failure < 32777);
            failed = true;
            break;
        }
        assert!(
            failed,
            "mode {mode} never reached the expected terminal fault"
        );
        drop(owner);
        assert_eq!(unsafe { crate::cancel(id) }, INVALID);
        if cancel {
            canceled_count += 1;
        } else {
            failure_count += 1;
        }
    }
    assert_eq!((failure_count, canceled_count), (6, 6));
    println!(
        "D0405_LATE_ABI_FAULTS={failure_count} CANCEL_CONTROLS={canceled_count} all_original_owners_closed=true"
    );
}

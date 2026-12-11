// GPL-3.0-only. Selected semantic policy follows global checked edit grammar.
use super::*;
use std::{ffi::c_void, mem::size_of};
struct Memory {
    bytes: Vec<u8>,
    read_bytes: usize,
    reads: usize,
}
unsafe extern "C" fn read(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    _: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.read_bytes += cap as usize;
    m.reads += 1;
    let Some(bytes) = m.bytes.get(at as usize..at as usize + cap as usize) else {
        return IO;
    };
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
        *actual = cap;
    }
    OK
}
impl Memory {
    fn inspect(&mut self) -> Result<Mp4> {
        let source = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read),
            length: self.bytes.len() as u64,
        };
        inspect(source, &AtomicBool::new(false)).map(|(_, mp4, _)| mp4)
    }
}
fn atom(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend(tag);
    out.extend(body);
    out
}
fn header(tag: &[u8; 4], value: u32) -> Vec<u8> {
    let mut body = vec![0; 16];
    body[12..16].copy_from_slice(&value.to_be_bytes());
    atom(tag, &body)
}
fn edits(version: u8, entries: &[(u64, i64, i32)]) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0];
    body.extend((entries.len() as u32).to_be_bytes());
    for &(duration, media, rate) in entries {
        if version == 0 {
            body.extend((duration as u32).to_be_bytes());
            body.extend((media as i32).to_be_bytes());
        } else {
            body.extend(duration.to_be_bytes());
            body.extend(media.to_be_bytes());
        }
        body.extend(rate.to_be_bytes());
    }
    atom(b"elst", &body)
}
fn track(id: u32, edit: &[u8]) -> Vec<u8> {
    atom(
        b"trak",
        &[
            header(b"tkhd", id),
            atom(b"mdia", &header(b"mdhd", 48000)),
            atom(b"edts", edit),
        ]
        .concat(),
    )
}
fn mp4(tracks: &[Vec<u8>]) -> Memory {
    Memory {
        bytes: [
            atom(b"ftyp", b"M4A \0\0\0\0"),
            atom(b"moov", &[header(b"mvhd", 48000), tracks.concat()].concat()),
        ]
        .concat(),
        read_bytes: 0,
        reads: 0,
    }
}
#[test]
fn selected_carrier_bits_ignore_only_checked_nonselected_edit_semantics() {
    for version in [0, 1] {
        for id in [1u32, 0x7fff_ffff, 0x8000_0000, u32::MAX] {
            for selected_edit in [vec![], edits(version, &[(32777, 0, 65536)])] {
                for unrelated in [
                    edits(version, &[(42, 77, 65536)]),
                    edits(version, &[(42, -1, 65536)]),
                    edits(version, &[(42, 0, 0)]),
                    edits(version, &[(1, -1, 65536), (42, 0, 65536)]),
                    edits(version, &[]),
                ] {
                    let selected = track(id, &selected_edit);
                    let other_id = if id == 1 { 2 } else { 1 };
                    let other = track(other_id, &unrelated);
                    for tracks in [
                        [selected.clone(), other.clone()],
                        [other.clone(), selected.clone()],
                    ] {
                        let admitted = mp4(&tracks).inspect().unwrap();
                        assert!(admitted.alac(id as i32).is_ok());
                        assert_eq!(
                            admitted.aac_total(id as i32, 48000).unwrap(),
                            if selected_edit.is_empty() {
                                None
                            } else {
                                Some(32777)
                            }
                        );
                        assert_eq!(
                            admitted.alac(other_id as i32).unwrap_err().status,
                            UNSUPPORTED
                        );
                    }
                }
            }
        }
    }
}
#[test]
fn selected_track_policy_is_not_broadened_by_an_unrelated_good_track() {
    for version in [0, 1] {
        for bad in [
            edits(version, &[]),
            edits(version, &[(42, -1, 65536)]),
            edits(version, &[(42, 0, 0)]),
            edits(version, &[(1, 0, 65536), (42, 0, 65536)]),
        ] {
            let admitted = mp4(&[track(1, &[]), track(2, &bad)]).inspect().unwrap();
            assert_eq!(admitted.alac(2).unwrap_err().status, UNSUPPORTED);
            assert_eq!(
                admitted.aac_total(2, 48000).unwrap_err().status,
                UNSUPPORTED
            );
        }
        let admitted = mp4(&[track(1, &edits(version, &[(42, 1024, 65536)]))])
            .inspect()
            .unwrap();
        assert!(admitted.alac(1).is_err());
        assert_eq!(admitted.aac_total(1, 48000).unwrap(), Some(42));
        let admitted = mp4(&[track(1, &edits(version, &[(42, 1025, 65536)]))])
            .inspect()
            .unwrap();
        // R77 admits this exact integral AAC origin; ALAC still refuses it.
        assert!(admitted.alac(1).is_err());
        assert_eq!(admitted.aac_total(1, 48000).unwrap(), Some(42));
    }
}
#[test]
fn malformed_nonselected_entries_context_duplicates_and_references_still_fail() {
    for version in [0, 1] {
        let good = edits(version, &[(42, 0, 65536)]);
        let mut wrong_count = good.clone();
        wrong_count[12..16].copy_from_slice(&2u32.to_be_bytes());
        let mut suffix = good.clone();
        suffix.push(0);
        let n = suffix.len() as u32;
        suffix[..4].copy_from_slice(&n.to_be_bytes());
        let mut flags = good.clone();
        flags[11] = 1;
        let mut unknown = good.clone();
        unknown[8] = 2;
        for (bad, expected) in [
            (wrong_count, INVALID),
            (suffix, INVALID),
            (flags, UNSUPPORTED),
            (unknown, UNSUPPORTED),
            ([good.clone(), good.clone()].concat(), INVALID),
            (edits(version, &[(42, -2, 65536)]), INVALID),
        ] {
            assert_eq!(
                mp4(&[track(1, &[]), track(2, &bad)])
                    .inspect()
                    .err()
                    .unwrap()
                    .status,
                expected
            );
        }
        let orphan = atom(b"moov", &good);
        let mut memory = Memory {
            bytes: orphan,
            read_bytes: 0,
            reads: 0,
        };
        assert_eq!(memory.inspect().err().unwrap().status, INVALID);
    }
    let external = atom(b"dref", &[0; 20]);
    assert_eq!(
        mp4(&[track(1, &[]), track(2, &external)])
            .inspect()
            .err()
            .unwrap()
            .status,
        UNSUPPORTED
    );
    assert_eq!(
        mp4(&[track(1, &[]), track(1, &[])])
            .inspect()
            .err()
            .unwrap()
            .status,
        INVALID
    );
}
#[test]
fn edit_lists_are_streamed_under_the_original_byte_and_track_budgets() {
    let mut exact_tracks = mp4(&(1..=32).map(|id| track(id, &[])).collect::<Vec<_>>());
    let admitted = exact_tracks.inspect().unwrap();
    assert_eq!(admitted.tracks.len(), 32);
    assert!(admitted.tracks.capacity() <= 32);
    // R21 adds one inline leading-empty duration, not an edit-list allocation.
    assert_eq!(size_of::<Track>(), 40);
    assert_eq!(admitted.tracks.capacity() * size_of::<Track>(), 1280);
    let mut over_tracks = mp4(&(1..=33).map(|id| track(id, &[])).collect::<Vec<_>>());
    assert_eq!(over_tracks.inspect().err().unwrap().status, LIMIT);
    // Even an irrelevant but structurally valid long edit list must be checked
    // through the original admission read budget, never scanned without charge.
    let mut within = mp4(&[
        track(1, &[]),
        track(2, &edits(1, &vec![(1, 0, 65536); 13_000])),
    ]);
    assert!(within.inspect().is_ok());
    assert!(within.read_bytes <= 256 * 1024);
    let remaining = 256 * 1024 - within.read_bytes;
    let extra_entries = (0..=remaining / 20)
        .rev()
        .find(|n| (remaining - n * 20).is_multiple_of(8))
        .unwrap();
    let extra_atoms = (remaining - extra_entries * 20) / 8;
    let mut exact = mp4(&[
        track(1, &[]),
        track(2, &edits(1, &vec![(1, 0, 65536); 13_000 + extra_entries])),
    ]);
    for _ in 0..extra_atoms {
        exact.bytes.extend(atom(b"free", &[]));
    }
    assert!(exact.inspect().is_ok());
    assert_eq!(exact.read_bytes, 256 * 1024);
    let mut over = Memory {
        bytes: [exact.bytes, atom(b"free", &[])].concat(),
        read_bytes: 0,
        reads: 0,
    };
    assert_eq!(over.inspect().err().unwrap().status, LIMIT);
    assert_eq!(over.read_bytes, 256 * 1024);
    let mut excess = mp4(&[
        track(1, &[]),
        track(2, &edits(1, &vec![(1, 0, 65536); 13_108])),
    ]);
    assert_eq!(excess.inspect().err().unwrap().status, LIMIT);
    assert!(excess.read_bytes <= 256 * 1024);
    assert!(excess.reads < 65536);
}

#[test]
fn malformed_nonselected_edit_is_sticky_at_actual_abi_without_pcm_or_later_io() {
    struct Owner(u64);
    impl Drop for Owner {
        fn drop(&mut self) {
            assert_eq!(unsafe { crate::close(self.0) }, OK);
        }
    }
    for version in [0, 1] {
        let mut bad = edits(version, &[(42, 0, 65536)]);
        bad[12..16].copy_from_slice(&2u32.to_be_bytes());
        let mut memory = mp4(&[track(1, &[]), track(2, &bad)]);
        let source = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (&mut memory as *mut Memory).cast(),
            read_at: Some(read),
            length: memory.bytes.len() as u64,
        };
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
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        let calls = memory.reads;
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        assert_eq!(unsafe { crate::drain(id, &mut pcm, &mut spec) }, INVALID);
        assert_eq!(unsafe { crate::seek(id, 0) }, INVALID);
        assert_eq!(memory.reads, calls);
        assert_eq!((pcm.frames, pcm.start_frame), (77, 99));
        assert!(samples.iter().all(|sample| *sample == 0x5a5a5a5a));
        let mut error = ErrorInfo {
            size: size_of::<ErrorInfo>() as u32,
            ..Default::default()
        };
        let mut text = [0; 128];
        assert_eq!(
            unsafe { crate::last_error(id, &mut error, text.as_mut_ptr(), 128) },
            OK
        );
        assert_eq!(error.status, INVALID);
        assert_eq!(
            &text[..error.required_text_bytes as usize],
            b"Edit entry extent"
        );
        drop(owner);
    }
}

#[test]
fn combined_native_selected_tracks_keep_pcm_trim_count_seek_and_eof() {
    use std::sync::Arc;
    let root = std::path::PathBuf::from(
        std::env::var_os("KOUPHONIC_D_MP4_FIXTURES")
            .expect("Run the fresh generated MP4 fixture admission before this test"),
    );
    let cases = std::fs::read_to_string(root.join("cases.tsv")).unwrap();
    let baseline = std::fs::read(
        std::env::var_os("KOUPHONIC_D_AAC_BASELINE")
            .expect("Admit the exact approved-policy7 AAC baseline before this test"),
    )
    .unwrap();
    let baseline: Vec<f64> = baseline
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let mut count = 0;
    let mut maximum_aac_difference = 0.0f64;
    for row in cases.lines() {
        let fields: Vec<_> = row.split('\t').collect();
        assert_eq!(fields.len(), 8);
        let parse = |i: usize| fields[i].parse::<u64>().unwrap();
        let codec = parse(1) as u32;
        let total = parse(5);
        let mut memory = Memory {
            bytes: std::fs::read(root.join(fields[0])).unwrap(),
            read_bytes: 0,
            reads: 0,
        };
        let source = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (&mut memory as *mut Memory).cast(),
            read_at: Some(read),
            length: memory.bytes.len() as u64,
        };
        let mut decoder =
            crate::decode::Decoder::new(source, Arc::new(AtomicBool::new(false)), AUTO)
                .unwrap_or_else(|error| panic!("{}: {error:?}", fields[0]));
        assert_eq!(decoder.info.codec, codec, "{}", fields[0]);
        assert_eq!(decoder.info.stream_index, parse(2) as u32, "{}", fields[0]);
        assert_eq!(
            decoder.info.default_audio_count,
            parse(4) as u32,
            "{}",
            fields[0]
        );
        assert_eq!(
            decoder.info.flags & (TOTAL_KNOWN | TRIM_KNOWN),
            TOTAL_KNOWN | TRIM_KNOWN
        );
        assert_eq!(decoder.info.total_frames, total);
        assert_eq!(
            (
                decoder.spec.sample_rate,
                decoder.spec.channels,
                decoder.spec.speaker_mask
            ),
            (48000, 2, 3)
        );
        assert_eq!(decoder.spec.valid_bits, parse(6) as u32);
        let oracle: Vec<f64> = if codec == CODEC_ALAC {
            (0..total as u32)
                .flat_map(|frame| {
                    (0..2u32).map(move |channel| {
                        let value = frame
                            .wrapping_mul(1664525)
                            .wrapping_add(channel.wrapping_mul(1013904223))
                            .wrapping_add(0x9386a5d7) as i32
                            & !0xffff;
                        f64::from(value) / 2147483648.0
                    })
                })
                .collect()
        } else {
            std::fs::read(root.join(fields[7]))
                .unwrap()
                .chunks_exact(4)
                .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap())))
                .collect()
        };
        assert_eq!(oracle.len(), total as usize * 2);
        for (leg, start) in [0, 0, 1, 1023, 4095, total - 1, total]
            .into_iter()
            .enumerate()
        {
            if leg != 0 {
                assert_eq!(
                    decoder.seek(start).unwrap(),
                    OK,
                    "{} seek {start}",
                    fields[0]
                );
            }
            let mut at = start;
            let mut ended = false;
            for _ in 0..1000 {
                let mut samples = [f64::NAN; 1024];
                let mut pcm = Pcm {
                    size: size_of::<Pcm>() as u32,
                    reserved: F64,
                    data: samples.as_mut_ptr().cast(),
                    capacity_bytes: size_of_val(&samples) as u64,
                    frames: 0,
                    representation: 0,
                    start_frame: 0,
                };
                let mut spec = Spec::default();
                let status = unsafe { decoder.read(&mut pcm, &mut spec) }.unwrap();
                assert_eq!(pcm.start_frame, at);
                if status == EOF {
                    assert_eq!(pcm.frames, 0);
                    ended = true;
                    break;
                }
                assert_eq!(status, OK);
                assert!((1..=512).contains(&pcm.frames));
                for (i, actual) in samples[..pcm.frames as usize * 2].iter().enumerate() {
                    let expected = oracle[at as usize * 2 + i];
                    let difference = (*actual - expected).abs();
                    if codec == CODEC_ALAC {
                        assert_eq!(*actual, expected);
                    } else {
                        // Independently compare the entire presentation, and
                        // retain exact equivalence with the approved tuple too.
                        // This generated source has a quiet origin followed by
                        // distinct nonconstant stereo, avoiding MF's different
                        // startup history on the separately preserved sources.
                        assert_eq!(*actual, baseline[at as usize * 2 + i]);
                        maximum_aac_difference = maximum_aac_difference.max(difference);
                        assert!(
                            difference <= 4e-5,
                            "{} frame {} channel {} native {actual} independent {expected} difference {difference}",
                            fields[0],
                            at + i as u64 / 2,
                            i % 2
                        );
                    }
                }
                at += u64::from(pcm.frames);
            }
            assert!(ended, "{} actual EOF missing", fields[0]);
            assert_eq!(at, total);
        }
        drop(decoder);
        count += 1;
    }
    assert_eq!(count, 36);
    println!(
        "COMBINED_MP4 cases={count} complete_pcm_and_eof_legs=252 max_aac_vs_independent_mf={maximum_aac_difference}"
    );
}

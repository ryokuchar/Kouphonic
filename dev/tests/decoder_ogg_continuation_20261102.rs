// SPDX-License-Identifier: GPL-3.0-only
// Isolated amended proposal witness. Original shared helper ACK remains preserved.
use super::*;
use std::sync::{Arc, Mutex};
use std::{
    io::{self, Cursor, Read as IoRead, Seek, SeekFrom},
    path::PathBuf,
};
use symphonia::core::{
    formats::{FormatOptions, probe::Hint},
    io::{MediaSource, MediaSourceStream},
};
#[path = "decoder_ogg_continuation_support_20261102.rs"]
mod witness_support;

fn root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_D_OGG_R4_FIXTURES").expect("Exact reviewed R4 fixture root"),
    )
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(root().join("fixtures").join(format!("{name}.ogg"))).unwrap()
}
struct Bytes(Vec<u8>);
impl AdmittedSource for Bytes {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"ogg-leaf".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        let at = usize::try_from(at).map_err(|_| io::ErrorKind::InvalidInput)?;
        let end = at
            .checked_add(dst.len())
            .ok_or(io::ErrorKind::InvalidInput)?;
        dst.copy_from_slice(self.0.get(at..end).ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }
}
struct Unseekable(Cursor<Vec<u8>>);
impl IoRead for Unseekable {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}
impl Seek for Unseekable {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
impl MediaSource for Unseekable {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.0.get_ref().len() as u64)
    }
}
#[derive(Debug, PartialEq)]
struct Encoded {
    setup: Vec<u8>,
    packets: Vec<(Vec<u8>, i64, u64, u64, u64)>,
}
fn encoded(b: Vec<u8>) -> std::result::Result<Encoded, String> {
    let m = MediaSourceStream::new(Box::new(Unseekable(Cursor::new(b))), Default::default());
    let mut f = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            m,
            FormatOptions::default(),
            Default::default(),
        )
        .map_err(|e| e.to_string())?;
    let setup = f.tracks()[0]
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .and_then(|a| a.extra_data.clone())
        .map(|x| x.to_vec())
        .unwrap_or_default();
    let mut packets = vec![];
    for _ in 0..10000 {
        match f.next_packet().map_err(|e| e.to_string())? {
            Some(p) => packets.push((
                p.data.to_vec(),
                p.pts.get(),
                p.dur.get(),
                p.trim_start.get(),
                p.trim_end.get(),
            )),
            None => return Ok(Encoded { setup, packets }),
        }
    }
    Err("finite packet loop exhausted".into())
}
fn segment() -> Segment {
    Segment {
        source_generation: 1,
        decode_generation: 1,
        track_segment: 1,
        handoff_ticket: None,
    }
}
fn suffix(d: &mut Decoder, expected: &[f64], start: usize) {
    let ch = d.spec().channels;
    let mut at = start;
    let mut out = vec![0.; 257 * ch];
    for _ in 0..10000 {
        match d
            .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out))
            .unwrap()
        {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame, at as u64);
                for (i, v) in out[..c.frames * ch].iter().enumerate() {
                    assert!(
                        (v - expected[at * ch + i]).abs() <= 4e-5,
                        "sample={} actual={} reference={}",
                        at * ch + i,
                        v,
                        expected[at * ch + i]
                    );
                }
                at += c.frames;
            }
            Read::End(e) => {
                assert_eq!(at * ch, expected.len());
                assert_eq!(e.observed_frames, at as u64);
                return;
            }
        }
    }
    panic!("finite PCM loop exhausted")
}
fn names() -> Vec<(String, String)> {
    let mut v = vec![];
    for stem in ["vorbis-short", "vorbis-stereo", "vorbis-8"] {
        v.push((stem.into(), format!("{stem}-baseline")));
        for target in if stem == "vorbis-8" {
            vec![1, 2]
        } else {
            vec![1]
        } {
            for flag in [0, 1] {
                for count in [0, 1, 4, 255] {
                    v.push((
                        stem.into(),
                        format!("{stem}-split{target}-flag{flag}-n{count}"),
                    ));
                }
            }
        }
        v.push((stem.into(), format!("{stem}-empty-eos")));
    }
    v
}
#[test]
fn seam_actual_pinned_packet_bytes_setup_and_timing_matrix() {
    let baseline = std::env::var_os("OGG_LEAF_BASELINE").is_some();
    let mut defects = 0;
    let mut cases = 0;
    for (stem, name) in names() {
        if name.ends_with("-empty-eos") {
            continue;
        }
        let expected = encoded(fixture(&format!("{stem}-baseline"))).unwrap();
        assert!(!expected.packets.is_empty());
        assert!(!expected.setup.is_empty());
        let actual = encoded(fixture(&name));
        let loss = name.contains("-flag0-") && !name.ends_with("-n0");
        if baseline && loss {
            assert!(
                actual.as_ref().map_or(true, |v| v != &expected),
                "baseline defect absent: {name}"
            );
            defects += 1;
        } else if name.ends_with("-empty-eos") {
            let actual = actual.unwrap();
            assert_eq!(actual.setup, expected.setup);
            assert_eq!(
                actual.packets.iter().map(|p| &p.0).collect::<Vec<_>>(),
                expected.packets.iter().map(|p| &p.0).collect::<Vec<_>>()
            );
            println!(
                "EOS_TRIM_AMBIGUITY {name} baseline_last={:?} empty_last={:?}",
                expected.packets.last().map(|p| (p.1, p.2, p.3, p.4)),
                actual.packets.last().map(|p| (p.1, p.2, p.3, p.4))
            );
        } else {
            let actual = actual.unwrap();
            assert!(actual == expected, "packet or timing mismatch: {name}");
        }
        if name.ends_with("-baseline") {
            let last = expected.packets.last().unwrap();
            println!(
                "UNTRIMMED_FINAL_GRANULE {stem} {}",
                last.1 + last.2 as i64 + last.4 as i64
            );
        }
        cases += 1;
    }
    println!(
        "PACKET_MATRIX cases={cases} baseline_expected_loss={defects} actual_packet_bytes_setup_pts_duration_trim_eof=true"
    );
    assert_eq!(cases, 35);
    assert_eq!(defects, if baseline { 12 } else { 0 });
}
#[test]
fn seam_isolated_core_independent_pcm_count_seek_eof_matrix() {
    let baseline = std::env::var_os("OGG_LEAF_BASELINE").is_some();
    let mut cases = 0;
    let mut legs = 0;
    let mut refusals = 0;
    for (stem, name) in names() {
        if name.ends_with("-empty-eos") {
            continue;
        }
        let b = fixture(&name);
        let expected = std::fs::read(root().join("fixtures").join(format!("{stem}.f64")))
            .unwrap()
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        let opened = Decoder::open(Box::new(Bytes(b)), Cancellation::default(), segment());
        if baseline
            && ((name.contains("-split") && !name.ends_with("-n0")) || name.ends_with("-empty-eos"))
        {
            if let Ok(mut d) = opened {
                let mut out = vec![0.; 257 * d.spec().channels];
                let mut failed = false;
                for _ in 0..10000 {
                    match d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out))
                    {
                        Err(_) => {
                            failed = true;
                            break;
                        }
                        Ok(Read::Chunk(_)) => {}
                        Ok(Read::End(_)) => break,
                    }
                }
                assert!(failed, "baseline unexpectedly reached EOF: {name}");
            }
            refusals += 1;
            continue;
        }
        let mut d = opened.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let ch = d.spec().channels;
        let total = expected.len() / ch;
        assert!(total > 0);
        suffix(&mut d, &expected, 0);
        legs += 1;
        for target in [0, 1, total / 2, total.saturating_sub(1), total] {
            let old = d.segment();
            d.seek(old, target as u64, old.decode_generation + 1)
                .unwrap();
            suffix(&mut d, &expected, target);
            legs += 1;
        }
        cases += 1;
    }
    println!(
        "CORE_MATRIX actual_success_carriers={cases} full_suffix_eof_legs={legs} expected_baseline_refusals={refusals} inherited_independent_absolute_tolerance=4e-5"
    );
    assert_eq!(
        (cases, legs, refusals),
        if baseline { (11, 66, 24) } else { (35, 210, 0) }
    );
}
#[test]
fn shared_helper_reassembles_exact_complete_packets_and_checks_crc() {
    let mut cases = 0;
    for (stem, name) in names() {
        let a = witness_support::reassemble(&fixture(&name)).unwrap();
        let b = witness_support::reassemble(&fixture(&format!("{stem}-baseline"))).unwrap();
        assert_eq!(a, b, "{name}");
        assert!(a.len() > 3);
        cases += 1;
    }
    let p = witness_support::page(4, u64::MAX, 7, 1, &[], &[]).unwrap();
    assert_eq!(p.len(), 27);
    let mut bad = fixture("vorbis-stereo-baseline");
    bad[22] ^= 1;
    assert_eq!(
        witness_support::reassemble(&bad),
        Err(witness_support::WitnessError::Crc)
    );
    println!("SHARED_HELPER exact_packet_carriers={cases} crc_negative=true");
}
#[test]
fn sole_stream_empty_eos_untrimmed_independent_pcm_seek_drain() {
    if std::env::var_os("OGG_LEAF_BASELINE").is_some() {
        return;
    }
    let mut cases = 0;
    let mut legs = 0;
    for stem in ["vorbis-short", "vorbis-stereo", "vorbis-8"] {
        let expected = std::fs::read(root().join("eos-fixtures").join(format!("{stem}.f64")))
            .unwrap()
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        let mut encoded_baseline = None;
        for kind in ["untrimmed", "empty-eos"] {
            let b = std::fs::read(
                root()
                    .join("eos-fixtures")
                    .join(format!("{stem}-{kind}.ogg")),
            )
            .unwrap();
            let packets = encoded(b.clone()).unwrap();
            if let Some(ref baseline) = encoded_baseline {
                assert!(baseline == &packets, "{stem}")
            } else {
                encoded_baseline = Some(packets)
            }
            let mut d =
                Decoder::open(Box::new(Bytes(b)), Cancellation::default(), segment()).unwrap();
            let total = expected.len() / d.spec().channels;
            suffix(&mut d, &expected, 0);
            legs += 1;
            for target in [0, 1, total / 2, total - 1, total] {
                let old = d.segment();
                d.seek(old, target as u64, old.decode_generation + 1)
                    .unwrap();
                suffix(&mut d, &expected, target);
                legs += 1;
            }
            cases += 1;
        }
    }
    assert_eq!((cases, legs), (6, 36));
    println!(
        "EMPTY_EOS independent_carriers={cases} actual_full_suffix_eof_legs={legs} no_new_trim=true"
    );
}
#[test]
fn legal_negative_origin_empty_eos_owns_start_trim_once() {
    if std::env::var_os("OGG_LEAF_BASELINE").is_some() {
        return;
    }
    let mut legs = 0;
    for stem in ["vorbis-short", "vorbis-8"] {
        let b = std::fs::read(
            root()
                .join("origin-eos-fixtures")
                .join(format!("{stem}.ogg")),
        )
        .unwrap();
        assert_eq!(
            witness_support::reassemble(&b).unwrap(),
            witness_support::reassemble(&fixture(&format!("{stem}-baseline"))).unwrap()
        );
        let expected = std::fs::read(
            root()
                .join("origin-eos-fixtures")
                .join(format!("{stem}.f64")),
        )
        .unwrap()
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect::<Vec<_>>();
        let mut d = Decoder::open(Box::new(Bytes(b)), Cancellation::default(), segment()).unwrap();
        let total = expected.len() / d.spec().channels;
        suffix(&mut d, &expected, 0);
        legs += 1;
        for target in [0, 1, total / 2, total - 1, total] {
            let old = d.segment();
            d.seek(old, target as u64, old.decode_generation + 1)
                .unwrap();
            suffix(&mut d, &expected, target);
            legs += 1;
        }
    }
    assert_eq!(legs, 12);
    println!(
        "NEGATIVE_ORIGIN_EOS carriers=2 origins=-127,-111 independent_full_suffix_eof_legs={legs} start_trim_once=true second_audio_packet_flush=true"
    );
}

#[test]
fn negative_origin_admission_rejects_excess_and_third_packet_before_pcm() {
    let baseline = std::env::var_os("OGG_LEAF_BASELINE").is_some();
    let cases = [
        (
            "discard-overlap-plus-one",
            "ogg (vorbis): initial discard exceeds overlap",
        ),
        (
            "third-complete-on-second-packet-page",
            "ogg (vorbis): nonzero origin second packet must end page",
        ),
        (
            "third-starts-on-second-packet-page",
            "ogg (vorbis): nonzero origin second packet must end page",
        ),
    ];
    for (name, expected) in cases {
        let bytes =
            std::fs::read(root().join("negative-fixtures").join(format!("{name}.ogg"))).unwrap();
        // All original complete packet payloads survive the malformed repaging.
        assert_eq!(
            witness_support::reassemble(&bytes).unwrap(),
            witness_support::reassemble(&fixture("vorbis-8-baseline")).unwrap()
        );
        let raw = encoded(bytes.clone());
        if baseline {
            assert!(
                raw.is_ok(),
                "R3 baseline no longer exposes missing guard: {name}"
            );
        } else {
            assert!(raw.unwrap_err().contains(expected), "{name}");
        }
        let (input, state) = mutable(bytes);
        let opened = Decoder::open(input, Cancellation::default(), segment());
        if baseline {
            let mut d = opened.unwrap();
            let mut out = vec![777.; 257 * d.spec().channels];
            let mut published = false;
            for _ in 0..10000 {
                match d
                    .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out))
                    .unwrap()
                {
                    Read::Chunk(c) if c.frames > 0 => {
                        published = true;
                        break;
                    }
                    Read::Chunk(_) => (),
                    Read::End(_) => break,
                }
            }
            assert!(
                published,
                "R3 expected malformed PCM publication absent: {name}"
            );
            drop(d);
        } else {
            let error = match opened {
                Err(e) => e,
                Ok(mut d) => {
                    let old = d.segment();
                    let mut out = vec![777.; 257 * d.spec().channels];
                    let mut error = None;
                    for _ in 0..10000 {
                        match d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)) {
                            Err(e) => {
                                error = Some(e);
                                break;
                            }
                            Ok(Read::Chunk(_)) => panic!("malformed origin published PCM: {name}"),
                            Ok(Read::End(_)) => panic!("malformed origin became clean EOF: {name}"),
                        }
                    }
                    assert_eq!(d.position(), 0);
                    assert_eq!(d.segment(), old);
                    assert!(out.iter().all(|v| *v == 777.));
                    let reads = state.lock().unwrap().reads;
                    assert!(matches!(
                        d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)),
                        Err(Error::Failed)
                    ));
                    let mut callbacks = 0;
                    assert!(matches!(
                        d.with_native(old, 1, |_| { callbacks += 1 }),
                        Err(Error::Failed)
                    ));
                    assert_eq!(callbacks, 0);
                    assert_eq!(state.lock().unwrap().reads, reads);
                    error.expect("missing typed refusal")
                }
            };
            assert!(
                matches!(error,Error::Backend(symphonia::core::errors::Error::DecodeError(message))if message==expected),
                "{name}: {error:?}"
            );
        }
        assert_eq!(state.lock().unwrap().drops, 1);
    }
    println!(
        "ORIGIN_ADMISSION cases=3 baseline_expected_unsafe_publications={} amended_typed_pre_pcm_refusals={} original_retirements=3",
        if baseline { 3 } else { 0 },
        if baseline { 0 } else { 3 }
    );
}
#[derive(Default)]
struct SourceState {
    bytes: Vec<u8>,
    reads: usize,
    read_bytes: usize,
    drops: usize,
    mode: u8,
}
struct MutableSource {
    state: Arc<Mutex<SourceState>>,
    len: u64,
}
impl Drop for MutableSource {
    fn drop(&mut self) {
        self.state.lock().unwrap().drops += 1
    }
}
impl AdmittedSource for MutableSource {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"ogg-leaf-original-owner".to_vec(),
            size: self.len,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.len
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        let mut s = self.state.lock().unwrap();
        s.reads += 1;
        s.read_bytes += out.len();
        if s.mode == 1 || s.mode == 3 {
            cancel.request()
        }
        if s.mode == 2 || s.mode == 3 {
            return Err(io::Error::from_raw_os_error(1117));
        }
        let at = usize::try_from(at).map_err(|_| io::ErrorKind::InvalidInput)?;
        let end = at
            .checked_add(out.len())
            .ok_or(io::ErrorKind::InvalidInput)?;
        out.copy_from_slice(s.bytes.get(at..end).ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }
}
fn mutable(bytes: Vec<u8>) -> (Box<dyn AdmittedSource>, Arc<Mutex<SourceState>>) {
    let len = bytes.len() as u64;
    let state = Arc::new(Mutex::new(SourceState {
        bytes,
        ..Default::default()
    }));
    (
        Box::new(MutableSource {
            state: state.clone(),
            len,
        }),
        state,
    )
}
fn physical_pages(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut at = 0usize;
    let mut out = vec![];
    while at < bytes.len() {
        let n = bytes[at + 26] as usize;
        let end = at
            + 27
            + n
            + bytes[at + 27..at + 27 + n]
                .iter()
                .map(|x| *x as usize)
                .sum::<usize>();
        out.push(bytes[at..end].to_vec());
        at = end
    }
    assert_eq!(at, bytes.len());
    out
}
fn recalc(page: &mut [u8]) {
    page[22..26].fill(0);
    let crc = witness_support::crc(page);
    page[22..26].copy_from_slice(&crc.to_le_bytes())
}
fn reseq(pages: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = vec![];
    for (i, mut p) in pages.into_iter().enumerate() {
        p[18..22].copy_from_slice(&u32::try_from(i).unwrap().to_le_bytes());
        recalc(&mut p);
        out.extend(p)
    }
    out
}
#[test]
fn legal_unfinished_packet_empty_run_hits_existing_header_work_limit() {
    if std::env::var_os("OGG_LEAF_BASELINE").is_some() {
        return;
    }
    let pages = physical_pages(&fixture("vorbis-stereo-split1-flag0-n1"));
    assert_eq!(pages[2].len(), 27);
    let mut many = pages[..2].to_vec();
    many.extend(std::iter::repeat_n(pages[2].clone(), 10000));
    many.extend_from_slice(&pages[3..]);
    let bytes = reseq(many);
    assert!(witness_support::reassemble(&bytes).is_ok());
    let (input, state) = mutable(bytes);
    let result = Decoder::open(input, Cancellation::default(), segment());
    assert!(matches!(
        result,
        Err(Error::Limit("source operation read budget"))
    ));
    let s = state.lock().unwrap();
    assert!(s.read_bytes <= MAX_HEADER_BYTES as usize);
    assert_eq!(s.drops, 1);
    println!(
        "EMPTY_WORK valid_prefix_pending_bytes=255 valid_zero_segment_pages=10000 header_budget={MAX_HEADER_BYTES} actual_requested_bytes={} original_owner_drops={} no_decoded_progress_renewal=true",
        s.read_bytes, s.drops
    );
}
#[test]
fn later_seek_faults_sticky_error_no_pcm_publication_and_original_retirement() {
    if std::env::var_os("OGG_LEAF_BASELINE").is_some() {
        return;
    }
    for mode in 0..9 {
        let bytes = fixture("vorbis-stereo-split1-flag0-n4");
        let pages = physical_pages(&bytes);
        let empty = pages[..2].iter().map(Vec::len).sum::<usize>();
        assert_eq!(pages[2].len(), 27);
        let (input, state) = mutable(bytes);
        let mut d = Decoder::open(input, Cancellation::default(), segment()).unwrap();
        let mut out = vec![0.; 514];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out)),
            Ok(Read::Chunk(_))
        ));
        {
            let mut s = state.lock().unwrap();
            match mode {
                0 => s.bytes[empty + 22] ^= 1,
                1 => {
                    s.bytes[empty + 18] ^= 1;
                    recalc(&mut s.bytes[empty..empty + 27]);
                }
                2 => {
                    s.bytes[empty + 14] ^= 1;
                    recalc(&mut s.bytes[empty..empty + 27]);
                }
                3 => {
                    s.bytes[empty + 6..empty + 14].fill(0);
                    recalc(&mut s.bytes[empty..empty + 27]);
                }
                4 => {
                    s.bytes[empty + 5] = 4;
                    recalc(&mut s.bytes[empty..empty + 27]);
                }
                5 => s.bytes.truncate(empty + 26),
                6 => s.mode = 1,
                7 => s.mode = 2,
                _ => s.mode = 3,
            }
        }
        let position = d.position();
        let old = d.segment();
        let error = d.seek(old, 1, old.decode_generation + 1).unwrap_err();
        match mode {
            0 => assert!(matches!(error, Error::Invalid("Ogg page CRC"))),
            1 => assert!(matches!(error, Error::Invalid("Ogg sequence/continuation"))),
            2 => assert!(matches!(
                error,
                Error::Unsupported("multiplexed Ogg stream")
            )),
            3 => assert!(matches!(error, Error::Invalid("empty Ogg page granule"))),
            4 => assert!(matches!(
                error,
                Error::Invalid("empty Ogg EOS extent/packet")
            )),
            5 => assert!(matches!(error,Error::Io(ref e)if e.kind()==io::ErrorKind::UnexpectedEof)),
            6 => assert!(matches!(error, Error::Canceled)),
            _ => assert!(matches!(error,Error::Io(ref e)if e.raw_os_error()==Some(1117))),
        }
        assert_eq!(d.position(), position);
        assert_eq!(d.segment(), old);
        let reads = state.lock().unwrap().reads;
        out.fill(12345.);
        assert!(matches!(
            d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)),
            Err(Error::Failed)
        ));
        assert!(out.iter().all(|v| *v == 12345.));
        let mut callbacks = 0;
        assert!(matches!(
            d.with_native(old, 1, |_| { callbacks += 1 }),
            Err(Error::Failed)
        ));
        assert_eq!(callbacks, 0);
        assert_eq!(state.lock().unwrap().reads, reads);
        drop(d);
        assert_eq!(state.lock().unwrap().drops, 1);
    }
    println!(
        "LATER_FAULTS cases=9 typed_crc_sequence_serial_granule_pending_eos_short_io_cancel_io_plus_cancel=true unchanged_cursor_generation_destination=true sticky_no_later_io=true original_retirements=9"
    );
}
#[test]
fn final_empty_eos_refuses_pending_packet_and_incorrect_marker_without_chaining() {
    if std::env::var_os("OGG_LEAF_BASELINE").is_some() {
        return;
    }
    for mode in 0..5 {
        let p = physical_pages(&fixture("vorbis-8-split2-flag0-n1"));
        let mut pages = p[..3].to_vec();
        let serial = u32::from_le_bytes(p[0][14..18].try_into().unwrap());
        let mut empty = witness_support::page(
            if mode == 1 { 5 } else { 4 },
            if mode == 2 { 0 } else { u64::MAX },
            serial,
            3,
            &[],
            &[],
        )
        .unwrap();
        if mode == 3 {
            empty[22] ^= 1
        }
        pages.push(empty);
        if mode == 4 {
            pages.push(p[0].clone())
        }
        let bytes = if mode == 3 {
            pages.concat()
        } else {
            reseq(pages)
        };
        let (input, state) = mutable(bytes);
        let opened = Decoder::open(input, Cancellation::default(), segment());
        let error = match opened {
            Err(e) => e,
            Ok(mut d) => {
                let mut out = vec![777.; 257 * d.spec().channels];
                let old = d.segment();
                let mut found = None;
                for _ in 0..10000 {
                    match d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)) {
                        Err(e) => {
                            found = Some(e);
                            break;
                        }
                        Ok(Read::Chunk(_)) => panic!("pending packet published PCM"),
                        Ok(Read::End(_)) => panic!("pending packet became EOF"),
                    }
                }
                assert_eq!(d.position(), 0);
                assert_eq!(d.segment(), old);
                assert!(out.iter().all(|v| *v == 777.));
                found.expect("missing typed error")
            }
        };
        if mode == 2 {
            assert!(matches!(error, Error::Invalid("empty Ogg page granule")))
        } else if mode == 3 {
            assert!(matches!(error, Error::Invalid("Ogg page CRC")))
        } else {
            assert!(matches!(
                error,
                Error::Invalid("empty Ogg EOS extent/packet")
            ))
        }
        assert_eq!(state.lock().unwrap().drops, 1);
    }
    println!(
        "EMPTY_EOS_NEGATIVE cases=5 pending_packet_continued_eos_invalid_granule_crc_trailing=true no_pcm_or_clean_eof=true"
    );
}

#[path = "decoder_ogg_map_owner_20261102.rs"]
mod map_owner;

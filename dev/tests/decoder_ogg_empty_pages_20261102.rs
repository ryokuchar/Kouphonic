// SPDX-License-Identifier: GPL-3.0-only
use super::*;
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("KOUPHONIC_D_OGG_R4_FIXTURES").expect("Exact reviewed R4 fixture root"),
    ).join("fixtures")
}
fn input(b: Vec<u8>) -> Box<dyn AdmittedSource> {
    Box::new(Bytes(b))
}
fn segment() -> Segment {
    Segment {
        source_generation: 1,
        decode_generation: 1,
        track_segment: 1,
        handoff_ticket: None,
    }
}
fn suffix(d: &mut Decoder, oracle: &[f64], at: u64) {
    let ch = d.spec().channels;
    let mut at = at as usize;
    let mut output = vec![0.; 257 * ch];
    for _ in 0..10000 {
        match d
            .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
            .unwrap()
        {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame, at as u64);
                for i in 0..c.frames * ch {
                    assert!(
                        (output[i] - oracle[at * ch + i]).abs() <= 4e-5,
                        "sample {} actual {} ref {}",
                        at * ch + i,
                        output[i],
                        oracle[at * ch + i]
                    );
                }
                at += c.frames;
            }
            Read::End(e) => {
                assert_eq!(at * ch, oracle.len());
                assert_eq!(e.observed_frames, at as u64);
                return;
            }
        }
    }
    panic!("missing EOF")
}
#[test]
fn d16_completed_packet_empty_pages_real_product_pcm_count_seek_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for base in ["vorbis-short", "vorbis-stereo", "vorbis-8"] {
        // The R4 closure preserves the same three original encodings and
        // independent PCM references as the earlier empty-page controls.
        let media = std::fs::read(root().join(format!("{base}-baseline.ogg"))).unwrap();
        let oracle = std::fs::read(root().join(format!("{base}.f64")))
            .unwrap()
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        for pos in [1, 2] {
            for n in [1, 4, 255] {
                println!("D16_CASE base={base} position={pos} empty_pages={n}");
                let (bytes, _) = inject(&media, pos, n);
                let probe = crate::probe(input(bytes.clone()), Cancellation::default()).unwrap();
                let mut d =
                    Decoder::open(input(bytes), Cancellation::default(), segment()).unwrap();
                assert_eq!(d.spec(), &probe.stream);
                let total = oracle.len() / d.spec().channels;
                suffix(&mut d, &oracle, 0);
                legs += 1;
                for target in [0, 1.min(total), total / 2, total.saturating_sub(1), total] {
                    let old = d.segment();
                    d.seek(old, target as u64, old.decode_generation + 1)
                        .unwrap();
                    suffix(&mut d, &oracle, target as u64);
                    legs += 1;
                }
                cases += 1;
            }
        }
    }
    assert_eq!((cases, legs), (18, 108));
    println!(
        "D16_PRODUCT derivatives={cases} independent_encoded_bases=3 full_suffix_EOF_legs={legs}"
    );
}
#[test]
fn d16_exact_empty_page_physical_work_preserves_packet_progress_and_malformed_causes() {
    let pages = (0..4)
        .map(|n| page(n, 0, u64::MAX, &[], &[]))
        .flatten()
        .collect::<Vec<_>>();
    for budget in [107, 108] {
        let mut s = stream(pages.clone());
        s.serial = Some(7);
        s.headers = 3;
        s.access.meter.lock().unwrap().remaining = budget;
        for _ in 0..3 {
            assert_eq!(s.ogg().unwrap().len(), 27);
        }
        let result = s.ogg();
        if budget == 107 {
            assert!(matches!(
                result,
                Err(Error::Limit("source operation read budget"))
            ));
            assert_eq!(s.at, 81);
        } else {
            assert_eq!(result.unwrap().len(), 27);
            assert_eq!(s.at, 108);
        }
        assert_eq!(s.headers, 3);
        assert_eq!(s.packet_len, 0);
        assert!(!s.continuation);
        assert_eq!(s.granule, None);
        assert_eq!(
            s.access.meter.lock().unwrap().bytes,
            if budget == 107 { 81 } else { 108 }
        );
    }
    for mode in 0..8 {
        let mut b = page(0, 0, u64::MAX, &[], &[]);
        match mode {
            0 => b[22] ^= 1,
            1 => b[18] = 1,
            2 => b[14] = 8,
            3 => b[5] = 8,
            4 => {
                b.pop();
            }
            5 => {
                b[5] = 1;
                b[22..26].fill(0);
                let crc = ogg_crc(&b);
                b[22..26].copy_from_slice(&crc.to_le_bytes());
            }
            6 => {
                b[5] = 4;
                b[22..26].fill(0);
                let crc = ogg_crc(&b);
                b[22..26].copy_from_slice(&crc.to_le_bytes());
            }
            _ => {
                b[6..14].fill(0);
                b[22..26].fill(0);
                let crc = ogg_crc(&b);
                b[22..26].copy_from_slice(&crc.to_le_bytes());
            }
        }
        let mut s = stream(b);
        s.serial = Some(7);
        s.headers = 3;
        if mode == 5 {
            // A page without laces carries no packet continuation semantics.
            // Its CRC/serial/sequence/flags are still authenticated above.
            assert_eq!(s.ogg().unwrap().len(), 27);
            assert_eq!(s.at, 27);
            assert_eq!(s.headers, 3);
            assert_eq!(s.granule, None);
            assert!(!s.continuation);
            continue;
        }
        assert!(s.ogg().is_err());
        assert_eq!(s.at, 0);
        assert_eq!(s.headers, 3);
        assert_eq!(s.granule, None);
    }
    println!(
        "D16_WORK exact_physical_boundary=108 cap_minus_one=107 malformed_controls=7 legal_no_packet_continuation_flag=1 no_packet_frame_progress_renewal=true"
    );
}
fn inject(original: &[u8], after_pages: usize, count: usize) -> (Vec<u8>, usize) {
    let mut first = 0;
    for _ in 0..after_pages {
        let lacing_start = first + 27;
        let payload_start = lacing_start + original[first + 26] as usize;
        first = payload_start + original[lacing_start..payload_start]
            .iter()
            .map(|&size| usize::from(size))
            .sum::<usize>();
    }
    let serial = le32(&original[14..]);
    let mut out = original[..first].to_vec();
    for seq in after_pages..after_pages + count {
        let mut empty = page(seq as u32, 0, u64::MAX, &[], &[]);
        empty[14..18].copy_from_slice(&serial.to_le_bytes());
        empty[22..26].fill(0);
        let crc = ogg_crc(&empty);
        empty[22..26].copy_from_slice(&crc.to_le_bytes());
        out.extend(empty);
    }
    let mut at = first;
    while at < original.len() {
        let width = 27 + original[at + 26] as usize;
        let size = width
            + original[at + 27..at + width]
                .iter()
                .map(|n| *n as usize)
                .sum::<usize>();
        let mut p = original[at..at + size].to_vec();
        let seq = le32(&p[18..]);
        p[18..22].copy_from_slice(&(seq + count as u32).to_le_bytes());
        p[22..26].fill(0);
        let crc = ogg_crc(&p);
        p[22..26].copy_from_slice(&crc.to_le_bytes());
        out.extend(p);
        at += size;
    }
    (out, first)
}
#[derive(Default)]
struct State {
    bytes: Vec<u8>,
    reads: usize,
    read_bytes: u64,
    drops: usize,
    mode: u8,
}
struct Mutable {
    state: Arc<Mutex<State>>,
    length: u64,
}
impl Drop for Mutable {
    fn drop(&mut self) {
        self.state.lock().unwrap().drops += 1;
    }
}
impl AdmittedSource for Mutable {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"d16-original-source".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        let mut s = self.state.lock().unwrap();
        s.reads += 1;
        s.read_bytes += out.len() as u64;
        if s.mode >= 2 {
            cancel.request();
        }
        if s.mode == 1 || s.mode == 3 {
            return Err(io::Error::from_raw_os_error(1117));
        }
        out.copy_from_slice(
            s.bytes
                .get(at as usize..at as usize + out.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
#[test]
fn d16_product_empty_work_limit_and_new_seek_faults_preserve_original_owner() {
    let base = std::fs::read(root().join("vorbis-stereo-baseline.ogg")).unwrap();
    let (over, _) = inject(&base, 1, (MAX_HEADER_BYTES / 27) as usize + 1);
    let length = over.len() as u64;
    let state = Arc::new(Mutex::new(State {
        bytes: over,
        ..Default::default()
    }));
    let result = Decoder::open(
        Box::new(Mutable {
            state: state.clone(),
            length,
        }),
        Cancellation::default(),
        segment(),
    );
    assert!(matches!(
        result,
        Err(Error::Limit("source operation read budget"))
    ));
    assert!(state.lock().unwrap().read_bytes <= MAX_HEADER_BYTES);
    assert_eq!(state.lock().unwrap().drops, 1);
    for mode in 0..7 {
        let (bytes, empty) = inject(&base, 1, 1);
        let length = bytes.len() as u64;
        let state = Arc::new(Mutex::new(State {
            bytes,
            ..Default::default()
        }));
        let cancel = Cancellation::default();
        let mut d = Decoder::open(
            Box::new(Mutable {
                state: state.clone(),
                length,
            }),
            cancel,
            segment(),
        )
        .unwrap();
        let mut output = [0.; 1024];
        assert!(matches!(
            d.read(d.segment(), Output::F32(&mut output)),
            Ok(Read::Chunk(_))
        ));
        {
            let mut s = state.lock().unwrap();
            match mode {
                0 => s.bytes[empty + 22] ^= 1,
                1 => s.bytes[empty + 18] ^= 1,
                2 => s.bytes[empty + 14] ^= 1,
                3 => s.bytes.truncate(empty + 26),
                4 => s.mode = 2,
                5 => s.mode = 1,
                _ => s.mode = 3,
            }
        }
        let before = d.position();
        let old = d.segment();
        let error = d.seek(old, 1, old.decode_generation + 1).unwrap_err();
        match mode {
            0 => assert!(matches!(error, Error::Invalid("Ogg page CRC"))),
            1 => assert!(matches!(error, Error::Invalid("Ogg sequence/continuation"))),
            2 => assert!(matches!(
                error,
                Error::Unsupported("multiplexed Ogg stream")
            )),
            3 => {
                assert!(matches!(error,Error::Io(ref e) if e.kind()==io::ErrorKind::UnexpectedEof))
            }
            4 => assert!(matches!(error, Error::Canceled)),
            _ => assert!(matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(1117))),
        }
        assert_eq!(d.position(), before);
        assert_eq!(d.segment(), old);
        let reads = state.lock().unwrap().reads;
        output.fill(f32::from_bits(0x42424242));
        assert!(matches!(
            d.read(old, Output::F32(&mut output)),
            Err(Error::Failed)
        ));
        assert!(output.iter().all(|v| v.to_bits() == 0x42424242));
        let mut consumer = 0;
        assert!(matches!(
            d.with_native(old, 1, |_| {
                consumer += 1;
            }),
            Err(Error::Failed)
        ));
        assert_eq!(consumer, 0);
        assert_eq!(state.lock().unwrap().reads, reads);
        drop(d);
        assert_eq!(state.lock().unwrap().drops, 1);
    }
    println!(
        "D16_PRODUCT_FAILURE header_work_limit={MAX_HEADER_BYTES} seek_faults=7 original_retirements=8 no_after_failure_callbacks=true cursor_generation_sentinels_unchanged=true"
    );
}

// SPDX-License-Identifier: GPL-3.0-only
// Actual core decoder framing, PCM, presentation, precision and reconstruction.
use super::*;
#[path = "decoder_mp3_crc_audio_only_20261102.rs"]
mod audio_only;
#[derive(Default)]
struct Trace {
    reads: usize,
    drops: usize,
}
struct FaultSource {
    bytes: Arc<Vec<u8>>,
    trace: Arc<Mutex<Trace>>,
    fault_from: u64,
    mode: u8,
}
impl Drop for FaultSource {
    fn drop(&mut self) {
        self.trace.lock().unwrap().drops += 1;
    }
}
impl AdmittedSource for FaultSource {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"D08-actual-framing-failure".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        self.trace.lock().unwrap().reads += 1;
        if at >= self.fault_from {
            if self.mode >= 2 {
                cancel.request();
            }
            if self.mode == 1 || self.mode == 3 {
                return Err(io::Error::from_raw_os_error(1117));
            }
        }
        out.copy_from_slice(&self.bytes[at as usize..at as usize + out.len()]);
        Ok(())
    }
}
fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/tests/fixtures/decoder-regressions/mp3-crc")
}
fn rows() -> &'static str {
    include_str!("fixtures/decoder-regressions/mp3-crc/protected.tsv")
}
fn full_suffix(d: &mut Decoder, oracle: &[f32], start: u64, f64: bool, name: &str) {
    let channels = d.spec().channels;
    let total = oracle.len() / channels;
    let mut at = start as usize;
    let mut single = [f32::NAN; 1024];
    let mut double = [f64::NAN; 1024];
    for _ in 0..10000 {
        let result = if f64 {
            d.read_precision(
                d.segment(),
                Precision::ForceF64,
                Output::F64(&mut double[..512 * channels]),
            )
        } else {
            d.read(d.segment(), Output::F32(&mut single[..512 * channels]))
        }
        .unwrap_or_else(|e| panic!("{name} F64={f64} at {at}: {e:?}"));
        match result {
            Read::Chunk(chunk) => {
                assert_eq!(chunk.start_frame, at as u64);
                for i in 0..chunk.frames * channels {
                    let actual = if f64 { double[i] } else { f64::from(single[i]) };
                    assert!(
                        (actual - f64::from(oracle[at * channels + i])).abs() <= 4e-5,
                        "{name} F64={f64} sample {} actual {actual} independent {}",
                        at * channels + i,
                        oracle[at * channels + i]
                    );
                }
                at += chunk.frames;
            }
            Read::End(end) => {
                assert_eq!(at, total, "{name}");
                assert_eq!(end.observed_frames, total as u64);
                return;
            }
        }
    }
    panic!("{name}: missing actual EOF");
}
#[test]
fn d08_protected_real_producer_native_f32_force_f64_count_trim_seek_eof() {
    let root = corpus();
    let mut cases = 0;
    let mut legs = 0;
    for row in rows().lines() {
        let c = row.split('\t').collect::<Vec<_>>();
        let n = |i: usize| c[i].parse::<u64>().unwrap();
        let bytes = Arc::new(std::fs::read(root.join(c[1])).unwrap());
        let oracle = std::fs::read(root.join(c[2]))
            .unwrap()
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        let total = n(3);
        assert_eq!(oracle.len(), total as usize * n(4) as usize);
        assert!(
            oracle.iter().any(|v| v.abs() > 1e-5),
            "nonconstant independent reference required"
        );
        let probe = crate::probe(source(&bytes), Cancellation::default()).unwrap();
        for f64 in [false, true] {
            let mut d = Decoder::open(source(&bytes), Cancellation::default(), segment())
                .unwrap_or_else(|e| panic!("{} open {e:?}", c[0]));
            assert_eq!(d.spec(), &probe.stream);
            assert_eq!(d.spec().channels, n(4) as usize);
            assert_eq!(d.spec().sample_rate, n(5) as u32);
            assert_eq!(d.spec().native, NativeEncoding::F32);
            assert_eq!(
                d.spec().trim,
                Trim::DecoderOwned {
                    leading: n(6),
                    trailing: n(7)
                }
            );
            assert_eq!(d.spec().declared_frames, Some(total));
            full_suffix(&mut d, &oracle, 0, f64, c[0]);
            legs += 1;
            for target in [0, 1, total / 2, total - 1, total] {
                let old = d.segment();
                d.seek(old, target, old.decode_generation + 1)
                    .unwrap_or_else(|e| panic!("{} seek {target} {e:?}", c[0]));
                full_suffix(&mut d, &oracle, target, f64, c[0]);
                legs += 1;
            }
        }
        cases += 1;
    }
    assert_eq!((cases, legs), (111, 1332));
    println!(
        "D08_PRODUCT carriers={cases} F32_F64_full_or_suffix_EOF_legs={legs}"
    );
}
#[test]
fn d08_complete_physical_frame_before_crc_and_mpeg_before_lame_metadata() {
    let root = corpus();
    let mut cuts = 0;
    let mut mpeg = 0;
    let mut lame = 0;
    for row in rows().lines() {
        let c = row.split('\t').collect::<Vec<_>>();
        let good = std::fs::read(root.join(c[1])).unwrap();
        let first = mp3_header(&good[..4]).unwrap().0;
        // A valid CRC prefix cannot admit a physically truncated frame.
        for cut in [38.min(first - 1), first - 1] {
            assert!(matches!(
                complete_framing(good[..cut].to_vec()),
                Err(Error::Invalid("truncated encoded extent"))
            ));
            cuts += 1;
        }
        let mut bad = good.clone();
        bad[4] ^= 1;
        assert!(matches!(
            complete_framing(bad),
            Err(Error::Invalid("MP3 MPEG CRC/header"))
        ));
        mpeg += 1;
        let mut bad = good.clone();
        let crc = c[8].parse::<usize>().unwrap();
        bad[crc] ^= 1;
        assert!(matches!(
            complete_framing(bad),
            Err(Error::Invalid("MP3 LAME tag CRC"))
        ));
        lame += 1;
        let mut bad = good.clone();
        bad[crc] ^= 1;
        bad[4] ^= 1;
        assert!(matches!(
            complete_framing(bad),
            Err(Error::Invalid("MP3 MPEG CRC/header"))
        ));
        // Count mutation is uncovered by MPEG CRC but covered by LAME tag CRC.
        let side = if c[5].parse::<u32>().unwrap() >= 32000 {
            if c[4] == "1" { 17 } else { 32 }
        } else if c[4] == "1" {
            9
        } else {
            17
        };
        let mut bad = good.clone();
        bad[4 + side + 11] ^= 1;
        assert!(matches!(
            complete_framing(bad),
            Err(Error::Invalid("MP3 LAME tag CRC"))
        ));
    }
    assert_eq!((cuts, mpeg, lame), (222, 111, 111));
    println!(
        "D08_ORDER physical_cuts={cuts} MPEG_failures={mpeg} LAME_failures={lame} double_fault_and_metadata_mutations=222"
    );
}
#[test]
fn d08_later_crc_io_cancel_failure_sentinels_sticky_cursor_and_original_cleanup() {
    // Repeat genuine complete coded audio frames, with unknown presentation.
    // This is a negative-work carrier, not an additional independent encoding.
    let original = std::fs::read(corpus().join("fixtures/44100-j-cbr-12289.mp3")).unwrap();
    let metadata = mp3_header(&original[..4]).unwrap().0;
    let audio = &original[metadata..];
    let mut long = audio.repeat(128);
    let mut at = 0;
    while at < 512 * 1024 {
        at += mp3_header(&long[at..at + 4]).unwrap().0;
    }
    let crc_at = at;
    long[crc_at + 4] ^= 1;
    let mut accepted = 0;
    for mode in 0..4 {
        let mut bytes = long.clone();
        if mode != 0 {
            bytes[crc_at + 4] ^= 1;
        }
        let bytes = Arc::new(bytes);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let cancel = Cancellation::default();
        let source = Box::new(FaultSource {
            bytes,
            trace: trace.clone(),
            fault_from: crc_at as u64,
            mode,
        });
        let mut d = Decoder::open(source, cancel.clone(), segment()).unwrap();
        let mut calls = 0;
        loop {
            calls += 1;
            assert!(calls < 10000);
            let before_position = d.position();
            let before_segment = d.segment();
            let mut output = [f32::from_bits(0x42424242); 1024];
            match d.read(d.segment(), Output::F32(&mut output)) {
                Ok(Read::Chunk(chunk)) => {
                    assert!(chunk.frames > 0);
                    accepted += chunk.frames;
                }
                Ok(Read::End(_)) => panic!("must reach actual later fault"),
                Err(error) => {
                    assert!(before_position > 0, "must accept PCM before late failure");
                    match mode {
                        0 => assert!(
                            matches!(error, Error::Invalid("MP3 MPEG CRC/header")),
                            "{error:?}"
                        ),
                        1 | 3 => assert!(
                            matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(1117)),
                            "{error:?}"
                        ),
                        2 => assert!(matches!(error, Error::Canceled), "{error:?}"),
                        _ => unreachable!(),
                    }
                    assert!(output.iter().all(|s| s.to_bits() == 0x42424242));
                    assert_eq!(d.position(), before_position);
                    assert_eq!(d.segment(), before_segment);
                    let reads = trace.lock().unwrap().reads;
                    assert!(matches!(
                        d.read(d.segment(), Output::F32(&mut output)),
                        Err(Error::Failed)
                    ));
                    assert!(matches!(
                        d.seek(d.segment(), 0, d.segment().decode_generation + 1),
                        Err(Error::Failed)
                    ));
                    assert_eq!(trace.lock().unwrap().reads, reads);
                    assert!(output.iter().all(|s| s.to_bits() == 0x42424242));
                    break;
                }
            }
        }
        drop(d);
        assert_eq!(trace.lock().unwrap().drops, 1);
    }
    println!(
        "D08_LATE faults=4 actual_accepted_frames={accepted} original_retirements=4 unchanged_destination_cursor_generation=true no_after_failure_callbacks=true completed_IO_over_cancel=true"
    );
}

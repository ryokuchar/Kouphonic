// GPL-3.0-only. Decoder-only opaque-envelope reads and independent retained
// libsndfile/mpg123 PCM oracles. No metadata reader, file write or device access.
use super::*;

type Calls = Arc<Mutex<Vec<(u64, usize)>>>;
struct Tagged {
    header: [u8; 10],
    end: u64,
    payload: Arc<Vec<u8>>,
    calls: Calls,
    failure: Option<(u64, bool)>,
    armed: Arc<std::sync::atomic::AtomicBool>,
}
impl AdmittedSource for Tagged {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"generated-opaque-mp3-envelope-v1".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.end + self.payload.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.calls.lock().unwrap().push((at, out.len()));
        if let Some((from, canceled)) = self.failure
            && at >= from
            && self.armed.load(std::sync::atomic::Ordering::Acquire)
        {
            if canceled {
                c.request();
                return c.check();
            }
            return Err(io::Error::from_raw_os_error(5));
        }
        c.check()?;
        let end = at
            .checked_add(out.len() as u64)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        if end > self.byte_len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for (i, byte) in out.iter_mut().enumerate() {
            let pos = at + i as u64;
            *byte = if pos < 10 {
                self.header[pos as usize]
            } else if pos < self.end {
                // Deliberately tempting false signatures in opaque padding.
                b"ID3\xff\xfbXingftyp"[(pos % 13) as usize]
            } else {
                self.payload[(pos - self.end) as usize]
            };
        }
        Ok(())
    }
}
fn tagged(payload: Arc<Vec<u8>>, extent: u32, version: u8, flags: u8) -> (Tagged, Calls) {
    let body = extent - 10;
    let mut header = *b"ID3\x04\0\0\0\0\0\0";
    header[3] = version;
    header[5] = flags;
    for i in 0..4 {
        header[6 + i] = ((body >> (7 * (3 - i))) & 127) as u8;
    }
    let calls = Arc::new(Mutex::new(Vec::new()));
    (
        Tagged {
            header,
            end: u64::from(extent),
            payload,
            calls: calls.clone(),
            failure: None,
            armed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        },
        calls,
    )
}
fn fixture(name: &str) -> (Arc<Vec<u8>>, Vec<f32>) {
    let root = std::env::var_os("KOUPHONIC_DECODER_ENVELOPE_FIXTURES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../dev/artifacts/decoder-symphonia-expansion-20261018-r1")
        });
    let sub = if name == "mp3-unknown" {
        "derived-r2"
    } else {
        "fixtures-r2"
    };
    let mut encoded = std::fs::read(root.join(sub).join(format!("{name}.mp3"))).unwrap();
    // Replace only an existing checked leading ID3 envelope. Audio bytes and
    // original independent reference samples remain unchanged.
    if encoded.starts_with(b"ID3") {
        let size = encoded[6..10]
            .iter()
            .fold(0usize, |n, b| (n << 7) | usize::from(*b));
        encoded.drain(..size + 10);
    }
    let bytes = std::fs::read(root.join(sub).join(format!("{name}.f32"))).unwrap();
    let oracle = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    (Arc::new(encoded), oracle)
}
fn segment() -> Segment {
    Segment {
        source_generation: 1,
        decode_generation: 2,
        track_segment: 3,
        handoff_ticket: None,
    }
}
fn no_padding(calls: &Calls, extent: u32) {
    let calls = calls.lock().unwrap();
    assert!(!calls.is_empty());
    assert!(
        calls.iter().all(|(at, len)| {
            *len <= MAX_READ_BYTES && (*at + *len as u64 <= 10 || *at >= u64::from(extent))
        }),
        "decoder read opaque tag body: {calls:?}"
    );
}
fn suffix(d: &mut Decoder, oracle: &[f32], start: u64) {
    let channels = d.spec().channels;
    let total = oracle.len() / channels;
    let mut at = start as usize;
    let mut pcm = [f32::NAN; 1024];
    for _ in 0..100_000 {
        match d
            .read(d.segment(), Output::F32(&mut pcm[..512 * channels]))
            .unwrap()
        {
            Read::End(e) => {
                assert_eq!(at, total);
                assert_eq!(e.observed_frames, total as u64);
                assert!(matches!(
                    d.read(d.segment(), Output::F32(&mut pcm[..channels])),
                    Ok(Read::End(_))
                ));
                return;
            }
            Read::Chunk(chunk) => {
                assert_eq!(chunk.start_frame, at as u64);
                assert!((1..=512).contains(&chunk.frames));
                for (i, actual) in pcm[..chunk.frames * channels].iter().enumerate() {
                    let expected = oracle[at * channels + i];
                    assert!(
                        (*actual - expected).abs() <= 4e-5,
                        "sample {}, actual {actual}, independent {expected}",
                        at * channels + i
                    );
                }
                at += chunk.frames;
            }
        }
    }
    panic!("nonempty MP3 did not reach actual EOF");
}
#[test]
fn large_id3_probe_play_pcm_trim_count_seek_and_eof() {
    for name in [
        "mp3-cbr",
        "mp3-vbr",
        "mp3-mpeg2",
        "mp3-mpeg25",
        "mp3-unknown",
    ] {
        let (encoded, oracle) = fixture(name);
        let (small, _) = tagged(encoded.clone(), 10, 3, 0);
        let baseline = crate::probe(Box::new(small), Cancellation::default()).unwrap();
        for version in [2, 3, 4] {
            for extent in [262_143, 262_144, 262_145, 4_194_317] {
                let (source, calls) = tagged(encoded.clone(), extent, version, 0);
                let probe = crate::probe(Box::new(source), Cancellation::default()).unwrap();
                assert_eq!(probe.stream, baseline.stream);
                no_padding(&calls, extent);
                assert!(
                    calls
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(_, len)| *len)
                        .sum::<usize>()
                        < MAX_HEADER_BYTES as usize
                );
                let (source, calls) = tagged(encoded.clone(), extent, version, 0);
                let mut d =
                    Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
                assert_eq!(d.spec(), &baseline.stream);
                suffix(&mut d, &oracle, 0);
                let total = (oracle.len() / d.spec().channels) as u64;
                for target in [0, 1, 575, 1151, total - 1, total] {
                    let old = d.segment();
                    d.seek(old, target, old.decode_generation + 1).unwrap();
                    suffix(&mut d, &oracle, target);
                }
                no_padding(&calls, extent);
            }
        }
    }
}
#[test]
fn id3_versions_reserved_flags_footer_and_physical_extent_remain_checked() {
    let (encoded, _) = fixture("mp3-cbr");
    for (version, flags, valid) in [
        (2, 0xc0, true),
        (3, 0xe0, true),
        (4, 0xe0, true),
        (2, 0x20, false),
        (3, 0x10, false),
        (4, 1, false),
        (4, 0x10, false),
        (1, 0, false),
    ] {
        let (source, _) = tagged(encoded.clone(), 1_048_576, version, flags);
        assert_eq!(
            crate::probe(Box::new(source), Cancellation::default()).is_ok(),
            valid
        );
        let (source, _) = tagged(encoded.clone(), 1_048_576, version, flags);
        assert_eq!(
            Decoder::open(Box::new(source), Cancellation::default(), segment()).is_ok(),
            valid
        );
    }
    for mode in 0..3 {
        let (mut source, _) = tagged(encoded.clone(), 1_048_576, 3, 0);
        if mode == 0 {
            source.header[6] |= 128;
        }
        if mode == 1 {
            source.header[6..10].fill(127);
        }
        if mode == 2 {
            source.payload = Arc::new(Vec::new());
        }
        assert!(crate::probe(Box::new(source), Cancellation::default()).is_err());
    }
}
#[test]
fn id3_boundary_io_and_cancellation_keep_original_error_and_retire_failed_seek() {
    let (encoded, oracle) = fixture("mp3-cbr");
    for canceled in [false, true] {
        for probing in [false, true] {
            let (mut source, calls) = tagged(encoded.clone(), 1_048_576, 3, 0);
            source.failure = Some((source.end, canceled));
            source
                .armed
                .store(true, std::sync::atomic::Ordering::Release);
            let result = if probing {
                crate::probe(Box::new(source), Cancellation::default()).map(|_| ())
            } else {
                Decoder::open(Box::new(source), Cancellation::default(), segment()).map(|_| ())
            };
            let error = result.unwrap_err();
            assert!(if canceled {
                matches!(error, Error::Canceled)
            } else {
                matches!(error, Error::Io(e) if e.raw_os_error() == Some(5))
            });
            no_padding(&calls, 1_048_576);
        }
        let (mut source, calls) = tagged(encoded.clone(), 1_048_576, 3, 0);
        source.failure = Some((source.end, canceled));
        let armed = source.armed.clone();
        let mut d = Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
        suffix(&mut d, &oracle, 0);
        let old = d.segment();
        let cursor = d.position();
        armed.store(true, std::sync::atomic::Ordering::Release);
        let error = d.seek(old, 0, old.decode_generation + 1).unwrap_err();
        assert!(if canceled {
            matches!(error, Error::Canceled)
        } else {
            matches!(error, Error::Io(e) if e.raw_os_error() == Some(5))
        });
        let before = calls.lock().unwrap().len();
        let mut sentinels = [999.0; 4];
        assert!(matches!(
            d.read(old, Output::F32(&mut sentinels)),
            Err(Error::Failed)
        ));
        assert!(matches!(
            d.seek(old, 0, old.decode_generation + 1),
            Err(Error::Failed)
        ));
        assert_eq!(sentinels, [999.0; 4]);
        assert_eq!((d.segment(), d.position()), (old, cursor));
        assert_eq!(calls.lock().unwrap().len(), before);
        no_padding(&calls, 1_048_576);
    }
}

#[path = "decoder_id3_footer_mp3_20261102.rs"]
mod footer_acquisition;

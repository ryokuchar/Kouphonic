// GPL-3.0-only. Bounded windows, exact sequential regression + independent FFmpeg oracle.
use kouphonic_decoder_core::*;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read as _, Seek as _, SeekFrom},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

struct Source {
    file: File,
    len: u64,
    reads: Arc<AtomicU64>,
    cancel_at: Arc<AtomicU64>,
    fail_at: Arc<AtomicU64>,
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"generated-late-position".to_vec(),
            size: self.len,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.len
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        assert!(out.len() <= MAX_READ_BYTES);
        let count = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        if count == self.fail_at.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source replacement witness",
            ));
        }
        self.file.seek(SeekFrom::Start(at))?;
        self.file.read_exact(out)?;
        if count == self.cancel_at.load(Ordering::SeqCst) {
            c.request();
        }
        c.check()
    }
}
fn root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_LATE_FIXTURES")
            .expect("explicit generated fixture admission required"),
    )
}
fn open(
    name: &str,
) -> (
    Decoder,
    Cancellation,
    Arc<AtomicU64>,
    Arc<AtomicU64>,
    Arc<AtomicU64>,
) {
    let file = File::open(root().join(name)).unwrap();
    let len = file.metadata().unwrap().len();
    let reads = Arc::new(AtomicU64::new(0));
    let cancel_at = Arc::new(AtomicU64::new(u64::MAX));
    let fail_at = Arc::new(AtomicU64::new(u64::MAX));
    let c = Cancellation::default();
    let source = Source {
        file,
        len,
        reads: reads.clone(),
        cancel_at: cancel_at.clone(),
        fail_at: fail_at.clone(),
    };
    (
        Decoder::open(
            Box::new(source),
            c.clone(),
            Segment {
                source_generation: 1,
                decode_generation: 0,
                track_segment: 1,
                handoff_ticket: None,
            },
        )
        .unwrap(),
        c,
        reads,
        cancel_at,
        fail_at,
    )
}
fn window(d: &mut Decoder, count: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let start = d.position();
    while out.len() / 2 < count {
        let n = (count - out.len() / 2).min(256);
        if let NativeRead::End(e) = d
            .with_native(d.segment(), n, |input| {
                assert_eq!(input.chunk.start_frame, start + out.len() as u64 / 2);
                let NativePcm::F32(p) = input.samples else {
                    panic!("expected float")
                };
                for (&left, &right) in p[0].iter().zip(p[1]).take(input.chunk.frames) {
                    out.push(left);
                    out.push(right);
                }
            })
            .unwrap()
        {
            assert_eq!(e.observed_frames, d.position());
            break;
        }
    }
    out
}
#[test]
fn long_compressed_windows_eof_repeated_reconstruction_and_work() {
    for (name, file, rate) in [
        ("mp3-cbr", "mp3-cbr.mp3", 44100u64),
        ("mp3-low", "mp3-low.mp3", 8000),
        ("mp3-vbr", "mp3-vbr.mp3", 8000),
        ("vorbis", "vorbis.ogg", 8000),
    ] {
        let (mut d, _, reads, _, _) = open(file);
        let targets = [
            0,
            8388607,
            8388608,
            8388609,
            rate * 300,
            rate * 600,
            rate * 1800,
        ];
        let mut refs: BTreeMap<u64, Vec<f32>> =
            targets.into_iter().map(|t| (t, Vec::new())).collect();
        let mut tail = Vec::new();
        // Keep only fixed windows: no whole-track PCM allocation in this harness.
        loop {
            let start = d.position();
            if matches!(
                d.with_native(d.segment(), 4096, |input| {
                    let NativePcm::F32(p) = input.samples else {
                        panic!()
                    };
                    tail = vec![p[0][input.chunk.frames - 1], p[1][input.chunk.frames - 1]];
                    for (&t, v) in &mut refs {
                        let a = start.max(t);
                        let b = (start + input.chunk.frames as u64).min(t + 256);
                        for i in a..b {
                            v.push(p[0][(i - start) as usize]);
                            v.push(p[1][(i - start) as usize]);
                        }
                    }
                })
                .unwrap(),
                NativeRead::End(_)
            ) {
                break;
            }
        }
        let total = d.position();
        assert!(total > rate * 1800);
        for &t in &targets {
            let raw = std::fs::read(root().join(format!("{name}-{t}.f32"))).unwrap();
            let oracle: Vec<f32> = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|x| f32::from_le_bytes(*x))
                .collect();
            assert_eq!(oracle.len(), 512);
            assert_eq!(refs[&t].len(), 512);
            let error = refs[&t]
                .iter()
                .zip(&oracle)
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            assert!(error <= 4e-5, "{name} independent error {error}");
        }
        for t in targets
            .into_iter()
            .chain([total, total - 1, 0, rate * 1800])
        {
            let before = d.work();
            let count = reads.load(Ordering::SeqCst);
            let clock = Instant::now();
            let old = d.segment();
            let receipt = d.seek(old, t, old.decode_generation + 1).unwrap();
            assert_eq!(receipt.requested_frame, t);
            assert_eq!(d.position(), t);
            let elapsed = clock.elapsed();
            let samples = window(&mut d, 256);
            if let Some(reference) = refs.get(&t) {
                assert_eq!(&samples, reference, "{name} exact sequential window {t}");
            }
            if t == total {
                assert!(samples.is_empty());
            }
            if t == total - 1 {
                assert_eq!(samples, tail);
            }
            println!(
                "late {name} frame={t} seconds={:.6} bytes={} packets={} requests={}",
                elapsed.as_secs_f64(),
                d.work().source_view_bytes - before.source_view_bytes,
                d.work().packets - before.packets,
                reads.load(Ordering::SeqCst) - count
            );
        }
    }
}
#[test]
fn late_replay_cancel_and_changed_source_are_terminal_without_cursor_commit() {
    for fail in [false, true] {
        let (mut d, _, reads, cancel_at, fail_at) = open("mp3-cbr.mp3");
        let _ = window(&mut d, 17);
        let old = d.segment();
        let position = d.position();
        if fail {
            fail_at.store(reads.load(Ordering::SeqCst) + 40, Ordering::SeqCst);
        } else {
            cancel_at.store(reads.load(Ordering::SeqCst) + 40, Ordering::SeqCst);
        }
        let clock = Instant::now();
        let error = d.seek(old, 44100 * 1800, 1).unwrap_err();
        if fail {
            assert!(matches!(error, Error::Io(_)));
        } else {
            assert!(matches!(error, Error::Canceled));
        }
        assert_eq!(d.position(), position);
        assert_eq!(d.segment(), old);
        let before = reads.load(Ordering::SeqCst);
        assert!(d.with_native(old, 256, |_| panic!()).is_err());
        assert_eq!(reads.load(Ordering::SeqCst), before);
        println!(
            "failure changed={fail} seconds={:.6}",
            clock.elapsed().as_secs_f64()
        );
    }
}

#[test]
fn changed_source_identity_during_replay_cannot_publish_success() {
    struct Changing {
        source: Source,
        change_at: Arc<AtomicU64>,
    }
    impl AdmittedSource for Changing {
        fn identity(&self) -> SourceIdentity {
            let mut identity = self.source.identity();
            if self.source.reads.load(Ordering::SeqCst) >= self.change_at.load(Ordering::SeqCst) {
                identity.modification_ns += 1;
            }
            identity
        }
        fn byte_len(&self) -> u64 {
            self.source.byte_len()
        }
        fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
            self.source.read_exact_at(at, out, c)
        }
    }
    let file = File::open(root().join("mp3-cbr.mp3")).unwrap();
    let len = file.metadata().unwrap().len();
    let reads = Arc::new(AtomicU64::new(0));
    let change_at = Arc::new(AtomicU64::new(u64::MAX));
    let source = Source {
        file,
        len,
        reads: reads.clone(),
        cancel_at: Arc::new(AtomicU64::new(u64::MAX)),
        fail_at: Arc::new(AtomicU64::new(u64::MAX)),
    };
    let old = Segment {
        source_generation: 1,
        decode_generation: 0,
        track_segment: 1,
        handoff_ticket: None,
    };
    let mut d = Decoder::open(
        Box::new(Changing {
            source,
            change_at: change_at.clone(),
        }),
        Cancellation::default(),
        old,
    )
    .unwrap();
    change_at.store(reads.load(Ordering::SeqCst) + 40, Ordering::SeqCst);
    assert!(matches!(
        d.seek(old, 8388609, 1),
        Err(Error::Invalid("changed source identity during seek"))
    ));
    assert_eq!(d.position(), 0);
    assert_eq!(d.segment(), old);
    let count = reads.load(Ordering::SeqCst);
    assert!(d.with_native(old, 256, |_| panic!()).is_err());
    assert_eq!(reads.load(Ordering::SeqCst), count);
}

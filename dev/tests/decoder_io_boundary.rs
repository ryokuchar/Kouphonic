// GPL-3.0-only. Generated read-only inputs; extends the scout's 24-scenario design.
use kouphonic_decoder_core::*;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, Debug)]
enum Mode {
    Io,
    Cancel,
    IoCancel,
    SuccessCancel,
    Interrupted,
    RequestedInterrupted,
    OtherCancel,
    PartialEofCancel,
}
struct Control {
    calls: AtomicUsize,
    trigger: AtomicUsize,
    mode: Mode,
}
struct Source {
    bytes: Vec<u8>,
    control: Arc<Control>,
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"generated-io-boundary".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &Cancellation,
    ) -> io::Result<()> {
        let call = self.control.calls.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(dst.len() <= MAX_READ_BYTES);
        if call == self.control.trigger.load(Ordering::SeqCst) {
            let mode = self.control.mode;
            if !matches!(mode, Mode::Io | Mode::Interrupted) {
                cancel.request();
            }
            match mode {
                Mode::Io | Mode::IoCancel => return Err(io::Error::from_raw_os_error(5)),
                Mode::Cancel => return cancel.check(),
                Mode::Interrupted | Mode::RequestedInterrupted => {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Mode::OtherCancel => return Err(io::Error::other("original source failure")),
                Mode::PartialEofCancel => {
                    let n = dst.len() / 2;
                    dst[..n].copy_from_slice(&self.bytes[offset as usize..offset as usize + n]);
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Mode::SuccessCancel => {}
            }
        }
        let bytes = self
            .bytes
            .get(offset as usize..offset as usize + dst.len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        dst.copy_from_slice(bytes);
        Ok(())
    }
}
fn wave() -> Vec<u8> {
    let n = 400_000u32;
    let mut b = b"RIFF".to_vec();
    b.extend((n + 36).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(192000u32.to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(n.to_le_bytes());
    b.resize(44 + n as usize, 0);
    b
}
fn aiff() -> Vec<u8> {
    let n = 400_000u32;
    let mut b = b"FORM".to_vec();
    b.extend((46 + n).to_be_bytes());
    b.extend(b"AIFFCOMM");
    b.extend(18u32.to_be_bytes());
    b.extend(2u16.to_be_bytes());
    b.extend((n / 4).to_be_bytes());
    b.extend(16u16.to_be_bytes());
    b.extend([0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]);
    b.extend(b"SSND");
    b.extend((n + 8).to_be_bytes());
    b.extend([0; 8]);
    b.resize(54 + n as usize, 0);
    b
}
fn rf64() -> Vec<u8> {
    let w = wave();
    let mut b = b"RF64".to_vec();
    b.extend(u32::MAX.to_le_bytes());
    b.extend(b"WAVEds64");
    b.extend(28u32.to_le_bytes());
    b.extend((w.len() as u64 + 28).to_le_bytes());
    b.extend(400_000u64.to_le_bytes());
    b.extend(100_000u64.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(&w[12..40]);
    b.extend(u32::MAX.to_le_bytes());
    b.extend(&w[44..]);
    b
}
fn formats() -> [(&'static str, Vec<u8>); 3] {
    [("wave", wave()), ("aiff", aiff()), ("rf64", rf64())]
}
fn segment() -> Segment {
    Segment {
        source_generation: 1,
        decode_generation: 1,
        track_segment: 1,
        handoff_ticket: None,
    }
}
fn source(bytes: Vec<u8>, mode: Mode, trigger: usize) -> (Box<dyn AdmittedSource>, Arc<Control>) {
    let control = Arc::new(Control {
        calls: AtomicUsize::new(0),
        trigger: AtomicUsize::new(trigger),
        mode,
    });
    (
        Box::new(Source {
            bytes,
            control: control.clone(),
        }),
        control,
    )
}
fn assert_error(e: &Error, mode: Mode) {
    let correct = match mode {
        Mode::Io | Mode::IoCancel => matches!(e, Error::Io(e) if e.raw_os_error() == Some(5)),
        Mode::Cancel | Mode::SuccessCancel | Mode::RequestedInterrupted => {
            matches!(e, Error::Canceled)
        }
        Mode::Interrupted => matches!(e, Error::Io(e) if e.kind() == io::ErrorKind::Interrupted),
        Mode::OtherCancel => {
            matches!(e, Error::Io(e) if e.to_string() == "original source failure")
        }
        Mode::PartialEofCancel => {
            matches!(e, Error::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof)
        }
    };
    assert!(correct, "{mode:?}: {e:?}");
    if matches!(e, Error::Io(_)) {
        assert!(std::error::Error::source(e).is_some());
    }
}
fn failed_read(d: &mut Decoder) -> Error {
    let mut dst = [0.; 1024];
    for _ in 0..1000 {
        let before = d.position();
        match d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst)) {
            Err(e) => {
                assert_eq!(d.position(), before);
                return e;
            }
            Ok(Read::End(_)) => panic!("source failure must precede EOF"),
            Ok(_) => {}
        }
    }
    panic!("injection not reached")
}
fn sticky(d: &mut Decoder, c: &Control) {
    let calls = c.calls.load(Ordering::SeqCst);
    let mut dst = [0.; 1024];
    assert!(matches!(
        d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst)),
        Err(Error::Failed)
    ));
    assert!(matches!(d.seek(segment(), 0, 2), Err(Error::Failed)));
    assert_eq!(calls, c.calls.load(Ordering::SeqCst));
}

// Maintained successor to the frozen expansion baseline's former cancellation
// convention: only Interrupted + a requested token denotes canceled source I/O.
fn maintained_mp3_failure(mode: Mode) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2/mp3-cbr.mp3",
    );
    let (src, control) = source(std::fs::read(path).unwrap(), mode, usize::MAX);
    let token = Cancellation::default();
    let mut d = Decoder::open(src, token.clone(), segment()).unwrap();
    control
        .trigger
        .store(control.calls.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
    let error = failed_read(&mut d);
    assert!(token.is_requested());
    assert_error(&error, mode);
    sticky(&mut d, &control);
}

#[test]
fn maintained_mp3_interrupted_requested_cancellation_is_canceled_and_sticky() {
    maintained_mp3_failure(Mode::RequestedInterrupted);
}

#[test]
fn maintained_mp3_other_error_precedes_requested_cancellation_and_is_sticky() {
    maintained_mp3_failure(Mode::OtherCancel);
}
#[test]
fn sniff_header_stream_completed_error_precedence() {
    let mut legs = 0;
    for (format, bytes) in formats() {
        for phase in ["sniff", "probe-header", "open-header", "stream"] {
            for mode in [
                Mode::Io,
                Mode::Cancel,
                Mode::IoCancel,
                Mode::SuccessCancel,
                Mode::Interrupted,
                Mode::OtherCancel,
                Mode::PartialEofCancel,
            ] {
                let (src, control) = source(
                    bytes.clone(),
                    mode,
                    match phase {
                        "sniff" => 1,
                        "stream" => usize::MAX,
                        _ => 2,
                    },
                );
                let token = Cancellation::default();
                let e = match phase {
                    "sniff" | "probe-header" => probe(src, token.clone()).expect_err("injection"),
                    "open-header" => Decoder::open(src, token.clone(), segment())
                        .err()
                        .expect("injection"),
                    _ => {
                        let mut d = Decoder::open(src, token.clone(), segment()).unwrap();
                        control
                            .trigger
                            .store(control.calls.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
                        let e = failed_read(&mut d);
                        sticky(&mut d, &control);
                        e
                    }
                };
                assert_error(&e, mode);
                assert_eq!(
                    token.is_requested(),
                    !matches!(mode, Mode::Io | Mode::Interrupted)
                );
                println!("{format} {phase} {mode:?}: {e:?}");
                legs += 1;
            }
        }
    }
    assert_eq!(legs, 84);
}
#[test]
fn seek_reconstruction_preserves_completed_errors_and_generation() {
    for (format, bytes) in formats() {
        for mode in [
            Mode::IoCancel,
            Mode::Cancel,
            Mode::SuccessCancel,
            Mode::Interrupted,
            Mode::PartialEofCancel,
        ] {
            let (src, control) = source(bytes.clone(), mode, usize::MAX);
            let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
            control
                .trigger
                .store(control.calls.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
            let e = d.seek(segment(), 90_000, 2).unwrap_err();
            assert_error(&e, mode);
            assert_eq!(d.position(), 0);
            assert_eq!(d.segment(), segment());
            sticky(&mut d, &control);
            println!("{format} seek {mode:?}: {e:?}");
        }
    }
}
#[test]
fn pre_cancellation_stale_and_wrong_output_do_no_source_io() {
    for (_, bytes) in formats() {
        let token = Cancellation::default();
        token.request();
        let (src, c) = source(bytes.clone(), Mode::IoCancel, 1);
        assert!(matches!(
            Decoder::open(src, token, segment()),
            Err(Error::Canceled)
        ));
        assert_eq!(c.calls.load(Ordering::SeqCst), 0);
        let (src, c) = source(bytes, Mode::IoCancel, usize::MAX);
        let token = Cancellation::default();
        let mut d = Decoder::open(src, token.clone(), segment()).unwrap();
        let calls = c.calls.load(Ordering::SeqCst);
        let mut dst = [0.; 1024];
        let mut old = segment();
        old.decode_generation += 1;
        assert!(matches!(
            d.read_precision(old, Precision::ForceF64, Output::F64(&mut dst)),
            Err(Error::StaleGeneration)
        ));
        assert!(matches!(
            d.read_precision(segment(), Precision::ForceF64, Output::F32(&mut [0.; 2])),
            Err(Error::WrongOutput)
        ));
        token.request();
        assert!(matches!(
            d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst)),
            Err(Error::Canceled)
        ));
        assert_eq!(c.calls.load(Ordering::SeqCst), calls);
        assert_eq!(d.position(), 0);
    }
}
#[test]
fn successful_reads_reach_repeatable_eof_without_retries_or_extra_io() {
    for (_, bytes) in formats() {
        let (src, c) = source(bytes, Mode::Io, usize::MAX);
        let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
        let mut dst = [1.; 1024];
        let mut frames = 0;
        loop {
            match d
                .read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst))
                .unwrap()
            {
                Read::Chunk(chunk) => {
                    frames += chunk.frames;
                    assert!(dst[..chunk.frames * 2].iter().all(|v| *v == 0.));
                }
                Read::End(end) => {
                    assert_eq!(end.observed_frames, 100_000);
                    break;
                }
            }
        }
        assert_eq!(frames, 100_000);
        let calls = c.calls.load(Ordering::SeqCst);
        assert!(matches!(
            d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst))
                .unwrap(),
            Read::End(_)
        ));
        assert_eq!(calls, c.calls.load(Ordering::SeqCst));
    }
}

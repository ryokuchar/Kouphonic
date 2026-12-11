// GPL-3.0-only. Private deterministic cancellation at the actual AIFF commit fence.
use super::*;
use std::{
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};

thread_local! { static CANCEL_BEFORE_COMMIT: Cell<bool> = const { Cell::new(false) }; }
pub(super) fn before_commit(cancel: &Cancellation) {
    if CANCEL_BEFORE_COMMIT.replace(false) {
        cancel.request();
    }
}

#[test]
fn compressed_final_discard_cancellation_preserves_cursor_and_terminal_owner() {
    struct Memory(Vec<u8>);
    impl AdmittedSource for Memory {
        fn identity(&self) -> SourceIdentity {
            SourceIdentity {
                object_key: b"compressed-commit-fence".to_vec(),
                size: self.byte_len(),
                modification_ns: 1,
            }
        }
        fn byte_len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
            c.check()?;
            out.copy_from_slice(&self.0[at as usize..at as usize + out.len()]);
            Ok(())
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2/mp3-cbr.mp3",
    );
    let segment = Segment {
        source_generation: 1,
        decode_generation: 4,
        track_segment: 1,
        handoff_ticket: None,
    };
    let mut d = Expanded::open(
        Box::new(Memory(std::fs::read(path).unwrap())),
        Cancellation::default(),
        segment,
    )
    .unwrap();
    CANCEL_BEFORE_COMMIT.set(true);
    assert!(matches!(d.seek(segment, 73, 5), Err(Error::Canceled)));
    assert_eq!(d.cursor, 0);
    assert_eq!(d.segment, segment);
    assert!(d.work().packets > 0);
    let mut out = [f32::NAN; 2];
    assert!(matches!(
        d.read(segment, Output::F32(&mut out), Representation::F32),
        Err(Error::Failed)
    ));
    assert!(out.iter().all(|x| x.is_nan()));
}
struct Source {
    header: Vec<u8>,
    reads: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"aiff-publication-fence".to_vec(),
            size: self.byte_len(),
            modification_ns: 9,
        }
    }
    fn byte_len(&self) -> u64 {
        54 + 10_000_001 * 4
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        for (i, b) in dst.iter_mut().enumerate() {
            *b = self.header.get(at as usize + i).copied().unwrap_or(0);
        }
        Ok(())
    }
}
#[test]
fn post_decode_cancellation_preserves_cursor_generation_and_terminal_owner() {
    let total = 10_000_001u32;
    let mut header = b"FORM".to_vec();
    header.extend((46 + total * 4).to_be_bytes());
    header.extend(b"AIFFCOMM");
    header.extend(18u32.to_be_bytes());
    header.extend(2u16.to_be_bytes());
    header.extend(total.to_be_bytes());
    header.extend(16u16.to_be_bytes());
    header.extend([0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]);
    header.extend(b"SSND");
    header.extend((total * 4 + 8).to_be_bytes());
    header.extend([0; 8]);
    let reads = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let cancel = Cancellation::default();
    let segment = Segment {
        source_generation: 2,
        decode_generation: 3,
        track_segment: 4,
        handoff_ticket: Some(5),
    };
    let mut d = Expanded::open(
        Box::new(Source {
            header,
            reads: reads.clone(),
            drops: drops.clone(),
        }),
        cancel,
        segment,
    )
    .unwrap();
    CANCEL_BEFORE_COMMIT.set(true);
    assert!(matches!(
        d.seek(segment, 9_000_001, 4),
        Err(Error::Canceled)
    ));
    // Eager PCM decode completed; cancellation must still prevent publication.
    assert_eq!(d.work().packets, 1);
    assert_eq!(d.cursor, 0);
    assert_eq!(d.segment, segment);
    let before = reads.load(Ordering::SeqCst);
    let mut out = [0x5a5a5a5a; 2];
    assert!(matches!(
        d.read(segment, Output::I32(&mut out), Representation::I32),
        Err(Error::Failed)
    ));
    assert_eq!(out, [0x5a5a5a5a; 2]);
    assert!(matches!(d.seek(segment, 0, 4), Err(Error::Failed)));
    assert_eq!(reads.load(Ordering::SeqCst), before);
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(d);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

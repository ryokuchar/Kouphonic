// GPL-3.0-only. Review-directed production-path allocation/diagnostic controls.
use super::*;
struct Memory {
    bytes: Vec<u8>,
    calls: Vec<(u64, u32)>,
    fail: bool,
}
impl Memory {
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
unsafe extern "C" fn read_at(
    c: *mut std::ffi::c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.calls.push((at, cap));
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if m.fail {
        unsafe {
            *cause = 1117;
        }
        return IO;
    }
    if at >= m.bytes.len() as u64 {
        return EOF;
    }
    let n = (cap as usize).min(m.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
fn original() -> Memory {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    Memory{bytes:std::fs::read(root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap(),calls:vec![],fail:false}
}
#[test]
fn s1a_closeout_io_and_close_failure_keep_both_protected_diagnostics() {
    let mut m = original();
    m.fail = true;
    let slot = Box::leak(Box::new(slot::Slot::new()));
    let id = slot.begin_with_payload(m.source(), OGG).unwrap();
    assert_eq!(
        slot.serial(id, |owner, state| {
            state.decoder = Some(Decoder::with_owner(state.source, owner, state.kind)?);
            Ok(OK)
        }),
        IO
    );
    let original = slot.diagnostic(id).unwrap();
    let first = original.fault.unwrap();
    assert_eq!((first.status, first.cause, first.native), (IO, 1117, 0));
    assert!(!first.message.is_empty());
    assert!(original.cleanup.is_none());
    let held = decode::allocate_test_io(slot.owner(id)).unwrap();
    assert_eq!(slot.close(id), POISONED);
    let terminal = slot.diagnostic(id).unwrap();
    let retained = terminal.fault.unwrap();
    assert_eq!(
        (
            retained.status,
            retained.cause,
            retained.native,
            retained.message,
            terminal.integrity
        ),
        (
            first.status,
            first.cause,
            first.native,
            first.message,
            original.integrity
        )
    );
    assert_eq!(terminal.cleanup.unwrap().status, POISONED);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.counts().count, 1);
    drop(held);
    assert_eq!(slot.counts().count, 0);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.begin_with_payload(m.source(), OGG), Err(BUSY));
    let duplicate = slot.diagnostic(id).unwrap();
    assert_eq!(duplicate.fault.unwrap().cause, 1117);
    assert_eq!(
        duplicate.cleanup.unwrap().message,
        terminal.cleanup.unwrap().message
    );
    println!(
        "S1A_CLOSEOUT_DIAGNOSTIC original_status=6 source_cause=1117 native=0 original_text_retained=true integrity_retained=true cleanup_status=10 duplicate_no_free=true Slot={}",
        size_of::<slot::Slot>()
    );
}
#[test]
fn s1a_closeout_constructor_io_null_and_real_overlap_scratch_null_are_failure_atomic() {
    let mut m = original();
    let mut id = 0;
    assert_eq!(unsafe { open(&m.source(), OGG, &mut id) }, OK);
    let mut data = [0xa5u8; 512];
    let mut p = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: 0,
        data: data.as_mut_ptr(),
        capacity_bytes: data.len() as u64,
        frames: 77,
        representation: 99,
        start_frame: 123,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        sample_rate: 888,
        ..Default::default()
    };
    let frame_before = decode::frame_allocation_attempts();
    backing::FAIL_SITE.with(|v| v.set(1));
    assert_eq!(unsafe { read(id, &mut p, &mut spec) }, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), frame_before + 1);
    assert!(m.calls.is_empty());
    let refused = backing::FAILED_COUNTS.with(|v| v.borrow_mut().take().unwrap());
    assert_eq!(
        (refused.bytes, refused.count, refused.pending),
        (decode::io_layout().size(), 1, 1)
    );
    assert_eq!(
        (
            OWNER.counts().bytes,
            OWNER.counts().count,
            OWNER.counts().pending
        ),
        (0, 0, 0)
    );
    assert_eq!(OWNER.test_publication(id).unwrap(), None);
    assert!(data.iter().all(|&v| v == 0xa5));
    assert_eq!(
        (p.frames, p.representation, p.start_frame, spec.sample_rate),
        (77, 99, 123, 888)
    );
    assert_eq!(unsafe { read(id, &mut p, &mut spec) }, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), frame_before + 1);
    assert_eq!(unsafe { close(id) }, OK);
    let mut next = 0;
    assert_eq!(unsafe { open(&m.source(), OGG, &mut next) }, OK);
    assert_ne!(next, id);
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { stream_info(next, &mut info, &mut spec) }, OK);
    let recognition = m.calls[..2].to_vec();
    assert_eq!(unsafe { read(next, &mut p, &mut spec) }, OK);
    assert!(p.frames > 0);
    let published = OWNER.test_publication(next).unwrap().unwrap();
    assert!(published.0 > 0);
    let calls = m.calls.len();
    let frames = decode::frame_allocation_attempts();
    backing::FAIL_SITE.with(|v| v.set(2));
    assert_eq!(unsafe { seek(next, 0) }, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), frames + 1);
    let failed = backing::FAILED_COUNTS.with(|v| v.borrow_mut().take().unwrap());
    assert_eq!(
        (failed.bytes, failed.count, failed.pending),
        (backing::component_grant().unwrap(), 3, 1)
    );
    assert_eq!(m.calls[calls..], recognition);
    assert_eq!(OWNER.test_publication(next).unwrap(), Some(published));
    assert_eq!(
        (
            OWNER.counts().bytes,
            OWNER.counts().count,
            OWNER.counts().pending
        ),
        (decode::io_layout().size(), 1, 0)
    );
    data.fill(0xa5);
    p.frames = 77;
    p.start_frame = 123;
    assert_eq!(unsafe { read(next, &mut p, &mut spec) }, LIMIT);
    assert_eq!(p.frames, 77);
    assert_eq!(p.start_frame, 123);
    assert!(data.iter().all(|&v| v == 0xa5));
    assert_eq!(unsafe { close(next) }, OK);
    assert_eq!(
        (
            OWNER.counts().bytes,
            OWNER.counts().count,
            OWNER.counts().pending
        ),
        (0, 0, 0)
    );
    println!(
        "S1A_CLOSEOUT_REFUSALS Io_after_actual_Frame=true Io_pending_peak=1 scratch_actual_reconstruction_pending_peak=3 scratch_requested_peak={} source_reads_after_scratch_refusal=0 candidate_not_published=true original_position_revision_retained=true original_close_zero=true",
        failed.bytes
    );
}

use super::*;
#[test]
fn s1a_layout() {
    println!(
        "S1a Io={} align={} Slot={} State={} grant={} stack={:?}",
        decode::io_layout().size(),
        decode::io_layout().align(),
        size_of::<slot::Slot>(),
        size_of::<State>(),
        backing::component_grant().unwrap(),
        admission::stack_layout()
    );
    assert_eq!(
        backing::component_grant(),
        Some(2 * decode::io_layout().size() + 32768)
    );
}

struct Memory {
    bytes: Vec<u8>,
    trace: Vec<(u64, u32)>,
    cap: u32,
    fail: bool,
}
impl Memory {
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read_memory),
            length: self.bytes.len() as u64,
        }
    }
}
unsafe extern "C" fn read_memory(
    c: *mut std::ffi::c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.trace.push((at, cap));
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
    let n = (cap.min(m.cap) as usize).min(m.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
fn empty_source() -> Source {
    Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: ptr::null_mut(),
        read_at: Some(read_memory),
        length: 0,
    }
}
fn slot() -> &'static slot::Slot {
    Box::leak(Box::new(slot::Slot::new()))
}

#[test]
fn s1a_actual_two_io_scratch_overlap_null_refusal_and_post_free_credit() {
    let slot = slot();
    let id = slot.begin_with_payload(empty_source(), OGG).unwrap();
    let owner = slot.owner(id);
    let old = decode::allocate_test_io(owner).unwrap();
    let new = decode::allocate_test_io(owner).unwrap();
    assert_eq!(decode::allocate_test_io(owner).err().unwrap().status, LIMIT);
    let scratch = backing::Backing::new([0u8; 32768], owner, backing::Site::Scratch).unwrap();
    assert_eq!(slot.counts().bytes, backing::component_grant().unwrap());
    assert_eq!(slot.counts().count, 3);
    assert_eq!(
        backing::Backing::new([0u8; 32768], owner, backing::Site::Scratch)
            .err()
            .unwrap()
            .status,
        LIMIT
    );
    backing::AFTER_DEALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(|c| {
            assert_eq!(c.count, 3);
            assert_eq!(c.bytes, backing::component_grant().unwrap());
        }))
    });
    drop(scratch);
    assert_eq!(slot.counts().bytes, 2 * decode::io_layout().size());
    backing::FAIL_ALLOC.with(|h| h.set(true));
    assert_eq!(
        backing::Backing::new([0u8; 32768], owner, backing::Site::Scratch)
            .err()
            .unwrap()
            .status,
        LIMIT
    );
    assert_eq!(slot.counts().pending, 0);
    assert_eq!(slot.counts().count, 2);
    drop(new);
    drop(old);
    assert_eq!(slot.counts().bytes, 0);
    assert_eq!(slot.close(id), OK);
    let next = slot.begin_with_payload(empty_source(), OGG).unwrap();
    assert_ne!(next, id);
    assert_eq!(decode::allocate_test_io(owner).err().unwrap().status, LIMIT);
    assert_eq!(slot.close(id), INVALID);
    assert_eq!(slot.close(next), OK);
}

#[test]
fn s1a_cleanup_failure_terminal_snapshot_and_duplicate_do_not_repeat_free() {
    let slot = slot();
    let id = slot.begin_with_payload(empty_source(), OGG).unwrap();
    let owner = slot.owner(id);
    let backing = decode::allocate_test_io(owner).unwrap();
    assert_eq!(slot.close(id), POISONED); // Real outstanding permit prevents success/reuse.
    assert_eq!(slot.counts().count, 1);
    assert_eq!(slot.diagnostic(id).unwrap().cleanup.unwrap().status, POISONED);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.begin_with_payload(empty_source(), OGG), Err(BUSY));
    drop(backing); // Credit only after the original actual deallocation, never reopens a pinned generation.
    assert_eq!(slot.counts().count, 0);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.begin_with_payload(empty_source(), OGG), Err(BUSY));
}

#[test]
fn s1a_work_cancel_error_snapshot_busy_original_join_and_panic_cleanup() {
    use std::sync::mpsc;
    let slot = slot();
    let id = slot.begin_with_payload(empty_source(), WAV).unwrap();
    let (entered, ready) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        slot.serial(id, |_, _| {
            entered.send(()).unwrap();
            resume.recv().unwrap();
            Err(Fault {
                status: IO,
                cause: 1117,
                native: -5,
                message: "Original failure",
            })
        })
    });
    ready
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert_eq!(slot.diagnostic(id).err(), Some(BUSY));
    assert_eq!(slot.close(id), BUSY);
    assert_eq!(slot.cancel(id), OK);
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), IO);
    let e = slot.diagnostic(id).unwrap().fault.unwrap();
    assert_eq!(
        (e.status, e.cause, e.native, e.message),
        (IO, 1117, -5, "Original failure")
    );
    assert_eq!(slot.close(id), OK);
    let next = slot.begin_with_payload(empty_source(), WAV).unwrap();
    assert_eq!(
        slot.serial(next, |owner, _| {
            let _b = decode::allocate_test_io(owner).unwrap();
            panic!("injected worker panic")
        }),
        INTERNAL
    );
    assert_eq!(slot.counts().bytes, 0);
    assert_eq!(slot.serial(next, |_, _| Ok(OK)), POISONED);
    assert_eq!(slot.close(next), OK);
}

#[test]
fn s1a_real_opus_reconstruction_normal_worker_stack() {
    // std::thread::spawn default worker stack, with no RUST_MIN_STACK override.
    std::thread::spawn(|| {
        let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
        let bytes=std::fs::read(root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap();
        let mut m=Memory {bytes,trace:vec![],cap:u32::MAX,fail:false};let slot=slot();let id=slot.begin_with_payload(m.source(),OGG).unwrap();
        assert_eq!(slot.serial(id,|owner,state| {state.decoder=Some(Decoder::with_owner(state.source,owner,state.kind)?);Ok(OK)}),OK);
        assert_eq!(slot.counts().count,1);
        assert_eq!(slot.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(0)),OK);
        let c=slot.counts();assert_eq!(c.peak_bytes,backing::component_grant().unwrap());assert_eq!(c.peak_count,3);assert_eq!(c.count,1);
        m.fail=true;
        assert_eq!(slot.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(0)),IO);
        assert_eq!(slot.counts().count,1);assert_eq!(slot.close(id),OK);assert_eq!(slot.counts().bytes,0);
        println!("S1A_REAL_OPUS two_Io_plus_scratch={} peak_count=3 failed_replacement_cleanup=true original_close=true default_worker_stack=true calls={}",c.peak_bytes,m.trace.len());
    }).join().unwrap();
}

thread_local! {
    static STACK: std::cell::RefCell<(Vec<usize>,usize,usize,usize)> = const { std::cell::RefCell::new((Vec::new(),0,usize::MAX,0)) };
}
pub(crate) struct StackProbe<'a>(&'a u8);
impl<'a> StackProbe<'a> {
    pub fn enter(anchor: &'a u8) -> Self {
        STACK.with(|s| {
            let mut s = s.borrow_mut();
            s.0.push(anchor as *const u8 as usize);
            s.1 = s.1.max(s.0.len());
            s.2 = s.2.min(anchor as *const u8 as usize);
            s.3 = s.3.max(anchor as *const u8 as usize);
        });
        Self(anchor)
    }
}
impl Drop for StackProbe<'_> {
    fn drop(&mut self) {
        let _ = self.0;
        STACK.with(|s| {
            s.borrow_mut().0.pop();
        });
    }
}
#[test]
fn s1a_aac_two_call_reopen_fixed_summary_on_normal_worker_stack() {
    std::thread::spawn(|| {
        let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
        let packet=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining");
        let path=packet.join("origin-fixtures-r1/origin-c1-r8000-s10203-z0.m4a");
        let mut m=Memory {bytes:std::fs::read(path).unwrap(),trace:vec![],cap:u32::MAX,fail:false};
        let slot=slot();let id=slot.begin_with_payload(m.source(),MP4).unwrap();
        assert_eq!(slot.serial(id,|owner,state| {state.decoder=Some(Decoder::with_owner(state.source,owner,state.kind)?);Ok(OK)}),OK);
        let (depth,span)=STACK.with(|s| {let s=s.borrow();assert!(s.0.is_empty());(s.1,s.3-s.2)});
        assert_eq!(depth,2);assert!(span>=admission::stack_layout().0);
        assert_eq!(slot.counts().peak_count,1);assert_eq!((slot.counts().frames.count,slot.counts().frames.peak_count),(1,1));assert_eq!(slot.close(id),OK);assert_eq!(slot.counts().bytes,0);assert!(slot.counts().frames.retired());
        println!("S1A_AAC_STACK constructor_depth={depth} actual_anchor_span={span} Mp4={} Reader={} conservative_simultaneous_summaries={} default_worker_stack=true no_caller_frame_retirement_inferred=true",admission::stack_layout().0,admission::stack_layout().1,2*admission::stack_layout().0);
        // New independent-review leg: original retirement must win before any
        // replacement constructor entry, and the remaining owners still retire.
        STACK.with(|s|*s.borrow_mut()=(Vec::new(),0,usize::MAX,0));
        let mut m=Memory {bytes:std::fs::read(packet.join("origin-fixtures-r1/origin-c1-r8000-s10203-z0.m4a")).unwrap(),trace:vec![],cap:u32::MAX,fail:false};
        let failed=super::s1a_tests::slot();let failed_id=failed.begin_with_payload(m.source(),MP4).unwrap();
        let publication=failed.test_publication(failed_id).unwrap();
        let frees=crate::format_root::NATIVE_FREE_CALLS.with(|v|v.get());
        crate::format_root::REFUSE_CREDIT.with(|v|v.set(true));
        assert_eq!(failed.serial(failed_id,|owner,state| {state.decoder=Some(Decoder::with_owner(state.source,owner,state.kind)?);Ok(OK)}),POISONED);
        let rejected_depth=STACK.with(|s|{let s=s.borrow();assert!(s.0.is_empty());s.1});
        assert_eq!(rejected_depth,1,"replacement constructor must not be entered");
        assert_eq!(failed.test_publication(failed_id).unwrap(),publication);
        let c=failed.counts();
        assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
        assert!(c.frames.retired()&&c.md5.retired()&&c.avio.retired()&&c.buffers.retired());
        assert_eq!((c.format.bytes,c.format.count,c.format.pending),(592,1,0));
        assert_eq!(crate::format_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);
        let reads=m.trace.len();
        assert_eq!(failed.serial(failed_id,|_,_|Ok(OK)),POISONED);assert_eq!(m.trace.len(),reads);
        assert_eq!(failed.close(failed_id),POISONED);assert_eq!(failed.close(failed_id),POISONED);
        let d=failed.diagnostic(failed_id).unwrap();assert_eq!(d.fault.unwrap().status,POISONED);
        assert_eq!(d.fault.unwrap().message,"Format root credit invariant");assert_eq!(d.cleanup.unwrap().status,POISONED);
        let c=failed.counts();assert_eq!((c.format.bytes,c.format.count,c.format.pending),(592,1,0));
        assert!(c.frames.retired()&&c.md5.retired()&&c.avio.retired()&&c.buffers.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
        assert_eq!(crate::format_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);
        assert!(failed.begin_with_payload(m.source(),MP4).is_err());
        println!("AAC_REOPEN_CREDIT_REFUSAL original_POISONED_message_preserved=true constructor_depth1_no_replacement=true caller_publication_unchanged=true old_native_free_once=true sole_Format592_count1_pending0_after_close=true no_repeat_free_or_io=true");

    }).join().unwrap();
}

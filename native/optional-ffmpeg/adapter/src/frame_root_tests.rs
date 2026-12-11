// GPL-3.0-only. Actual adapter/FFmpeg root and public-path controls; no endpoint.
use super::*;
use frame_root::FrameRoot;
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
}
impl Memory {
    fn original() -> Self {
        let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
        Self { bytes: std::fs::read(root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap(), calls: 0 }
    }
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
    m.calls += 1;
    unsafe {
        *actual = 0;
        *cause = 0;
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
fn slot() -> &'static slot::Slot {
    Box::leak(Box::new(slot::Slot::new()))
}
fn construct(slot: &'static slot::Slot, id: u64) -> u32 {
    slot.serial(id, |owner, state| {
        state.decoder = Some(Decoder::with_owner(state.source, owner, state.kind)?);
        Ok(OK)
    })
}
#[test]
fn frame_root_fixed_request_count_null_rollback_original_free_and_stale_generation() {
    let mut m = Memory::original();
    let slot = slot();
    let id = slot.begin_with_payload(m.source(), OGG).unwrap();
    let owner = slot.owner(id);
    assert_eq!(frame_root::root_bytes(), 416);
    let a = FrameRoot::new(owner).unwrap();
    frame_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = slot.counts().frames;
            assert_eq!((c.bytes, c.count, c.pending), (832, 2, 1));
        }))
    });
    let b = FrameRoot::new(owner).unwrap();
    let attempts = decode::frame_allocation_attempts();
    assert_eq!(FrameRoot::new(owner).err().unwrap().status, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), attempts); // refusal precedes native call.
    frame_root::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(
                (slot.counts().frames.bytes, slot.counts().frames.count),
                (832, 2)
            );
        }))
    });
    drop(b);
    decode::fail_next_frame_allocation();
    assert_eq!(FrameRoot::new(owner).err().unwrap().status, LIMIT);
    assert_eq!(
        (
            slot.counts().frames.bytes,
            slot.counts().frames.count,
            slot.counts().frames.pending
        ),
        (416, 1, 0)
    );
    drop(a);
    assert!(slot.counts().frames.retired());
    assert_eq!(slot.close(id), OK);
    let next = slot.begin_with_payload(m.source(), OGG).unwrap();
    let attempts = decode::frame_allocation_attempts();
    assert_eq!(FrameRoot::new(owner).err().unwrap().status, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), attempts);
    assert_eq!(slot.close(next), OK);
    assert_eq!(m.calls, 0);
    println!(
        "FRAME_ROOT request=416 max_count=2 max_requested=832 no_header=true stale_and_third_refused_before_native=true null_rollback=true post_native_free_credit=true Slot={} State={} Io={} rust_grant={}",
        size_of::<slot::Slot>(),
        size_of::<State>(),
        decode::io_layout().size(),
        backing::component_grant().unwrap()
    );
}
#[test]
fn frame_root_public_null_preserves_sentinels_sticky_error_and_no_source_callback() {
    let mut m = Memory::original();
    let mut id = 0;
    assert_eq!(unsafe { open(&m.source(), OGG, &mut id) }, OK);
    frame_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| {
            let c = OWNER.counts().frames;
            assert_eq!((c.bytes, c.count, c.pending), (416, 1, 1));
            assert_eq!(OWNER.counts().count, 0);
        }))
    });
    decode::fail_next_frame_allocation();
    let mut bytes = [0xa5; 512];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: 0,
        data: bytes.as_mut_ptr(),
        capacity_bytes: 512,
        frames: 77,
        representation: 99,
        start_frame: 123,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        sample_rate: 888,
        ..Default::default()
    };
    assert_eq!(unsafe { read(id, &mut pcm, &mut spec) }, LIMIT);
    assert!(OWNER.counts().frames.retired());
    assert_eq!(OWNER.counts().count, 0);
    assert_eq!(m.calls, 0);
    assert!(bytes.iter().all(|&v| v == 0xa5));
    assert_eq!(
        (
            pcm.frames,
            pcm.representation,
            pcm.start_frame,
            spec.sample_rate
        ),
        (77, 99, 123, 888)
    );
    let attempts = decode::frame_allocation_attempts();
    assert_eq!(unsafe { read(id, &mut pcm, &mut spec) }, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), attempts);
    assert_eq!(unsafe { close(id) }, OK);
}
#[test]
fn frame_root_real_reconstruction_counts_old_and_new_and_refused_candidate_cleanup() {
    std::thread::spawn(|| {
        let mut m = Memory::original(); let slot = slot(); let id = slot.begin_with_payload(m.source(),OGG).unwrap();
        assert_eq!(construct(slot,id),OK); assert_eq!(slot.counts().frames.count,1);
        assert_eq!(slot.serial(id,|_,s|s.decoder.as_mut().unwrap().seek(0)),OK);
        let c = slot.counts(); assert_eq!((c.frames.peak_bytes,c.frames.peak_count,c.frames.count),(832,2,1));
        assert_eq!((c.peak_bytes,c.peak_count),(backing::component_grant().unwrap(),3));
        let publication = slot.test_publication(id).unwrap();
        backing::FAIL_SITE.with(|v|v.set(2));
        assert_eq!(slot.serial(id,|_,s|s.decoder.as_mut().unwrap().seek(0)),LIMIT);
        let refused = backing::FAILED_COUNTS.with(|v|v.borrow_mut().take().unwrap());
        assert_eq!((refused.frames.bytes,refused.frames.count,refused.frames.pending),(832,2,0));
        assert_eq!((refused.bytes,refused.count,refused.pending),(backing::component_grant().unwrap(),3,1));
        assert_eq!(slot.test_publication(id).unwrap(),publication);
        assert_eq!((slot.counts().frames.bytes,slot.counts().frames.count,slot.counts().frames.pending),(416,1,0));
        assert_eq!(slot.counts().count,1); assert_eq!(slot.close(id),OK);
        assert!(slot.counts().frames.retired()); assert_eq!(slot.counts().count,0);
        println!("FRAME_ROOT real_Opus_seek old_plus_candidate=832/count2 simultaneous_rust_peak=34656/count3 scratch_null_candidate_retired=true publication_preserved=true default_worker_stack=true");
    }).join().unwrap();
}
#[test]
fn frame_root_actual_close_holds_credit_until_free_return_and_pins_credit_failure() {
    // Original close worker owns and joins its fixture; observer panic releases first.
    struct Join {
        release: Option<std::sync::mpsc::Sender<()>>,
        thread: Option<std::thread::JoinHandle<u32>>,
    }
    impl Drop for Join {
        fn drop(&mut self) {
            if let Some(s) = self.release.take() {
                let _ = s.send(());
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
    for fail in [false, true] {
        let mut m = Memory::original();
        let slot = slot();
        let id = slot.begin_with_payload(m.source(), OGG).unwrap();
        assert_eq!(construct(slot, id), OK);
        let (entered, observe) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            frame_root::REFUSE_CREDIT.with(|v| v.set(fail));
            frame_root::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    entered.send(()).unwrap();
                    resume.recv().unwrap();
                }))
            });
            slot.close(id)
        });
        let mut join = Join {
            release: Some(release),
            thread: Some(thread),
        };
        observe
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert_eq!(
            (slot.counts().frames.bytes, slot.counts().frames.count),
            (416, 1)
        );
        assert_eq!(slot.close(id), BUSY);
        assert_eq!(slot.begin_with_payload(m.source(), OGG), Err(BUSY));
        join.release.take().unwrap().send(()).unwrap();
        assert_eq!(
            join.thread.take().unwrap().join().unwrap(),
            if fail { POISONED } else { OK }
        );
        if fail {
            assert_eq!(
                (slot.counts().frames.bytes, slot.counts().frames.count),
                (416, 1)
            );
            let frees = frame_root::FREES.with(|v| v.get());
            assert_eq!(slot.close(id), POISONED);
            assert_eq!(frame_root::FREES.with(|v| v.get()), frees);
            assert_eq!(slot.begin_with_payload(m.source(), OGG), Err(BUSY));
            assert_eq!(
                slot.diagnostic(id).unwrap().cleanup.unwrap().status,
                POISONED
            );
        } else {
            assert!(slot.counts().frames.retired());
            assert_eq!(slot.close(id), OK);
            let next = slot.begin_with_payload(m.source(), OGG).unwrap();
            assert_eq!(slot.close(next), OK);
        }
    }
}
#[test]
fn frame_root_nonzero_native_root_prevents_close_and_reuse_even_when_rust_is_zero() {
    let mut m = Memory::original();
    let slot = slot();
    let id = slot.begin_with_payload(m.source(), OGG).unwrap();
    let root = FrameRoot::new(slot.owner(id)).unwrap();
    assert_eq!(slot.counts().count, 0);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.begin_with_payload(m.source(), OGG), Err(BUSY));
    drop(root);
    assert!(slot.counts().frames.retired());
    assert_eq!(slot.close(id), POISONED);
}

#[test]
fn frame_root_public_count_refusal_precedes_native_constructor() {
    let mut m = Memory::original();
    let mut id = 0;
    assert_eq!(unsafe { open(&m.source(), OGG, &mut id) }, OK);
    let a = FrameRoot::new(OWNER.owner(id)).unwrap();
    let b = FrameRoot::new(OWNER.owner(id)).unwrap();
    let calls = decode::frame_allocation_attempts();
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { stream_info(id, &mut info, &mut spec) }, LIMIT);
    assert_eq!(decode::frame_allocation_attempts(), calls);
    assert_eq!(m.calls, 0);
    assert_eq!(OWNER.test_publication(id).unwrap(), None);
    drop(b);
    drop(a);
    assert_eq!(unsafe { close(id) }, OK);
    assert!(OWNER.counts().frames.retired());
}

#[test]
fn frame_root_qualified_indexed_alac_keeps_one_root_and_original_nonzero_seek_oracle() {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let base=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/alac-fixtures-r1");
    let mut m = Memory {
        bytes: std::fs::read(base.join("alac-c3-b32-n8197.m4a")).unwrap(),
        calls: 0,
    };
    let oracle = std::fs::read(base.join("alac-c3-b32-n8197.i32")).unwrap();
    let mut id = 0;
    assert_eq!(unsafe { open(&m.source(), MP4, &mut id) }, OK);
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { stream_info(id, &mut info, &mut spec) }, OK);
    let revision = info.segment_revision;
    assert_eq!(unsafe { seek(id, 4097) }, OK);
    assert_eq!(unsafe { stream_info(id, &mut info, &mut spec) }, OK);
    assert_eq!(info.segment_revision, revision + 1);
    let mut data = [0i32; 3072];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: 0,
        data: data.as_mut_ptr().cast(),
        capacity_bytes: std::mem::size_of_val(&data) as u64,
        frames: 0,
        representation: 0,
        start_frame: 0,
    };
    let mut frames = 4097u64;
    let mut eof = false;
    for _ in 0..32 {
        let status = unsafe { read(id, &mut pcm, &mut spec) };
        if status == EOF {
            assert_eq!((pcm.frames, pcm.start_frame), (0, 8197));
            eof = true;
            break;
        }
        assert_eq!(status, OK);
        assert_eq!(pcm.start_frame, frames);
        assert_eq!(pcm.representation, I32);
        assert_eq!((spec.channels, spec.valid_bits), (3, 32));
        assert!(pcm.frames > 0);
        let samples = pcm.frames as usize * 3;
        let actual = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), samples * 4) };
        let start = frames as usize * 12;
        assert_eq!(actual, &oracle[start..start + samples * 4]);
        frames += u64::from(pcm.frames);
    }
    assert!(eof);
    assert_eq!(frames, 8197);
    assert_eq!(
        (
            OWNER.counts().frames.peak_count,
            OWNER.counts().frames.count
        ),
        (1, 1)
    );
    assert_eq!(unsafe { close(id) }, OK);
    assert!(OWNER.counts().frames.retired());
    println!(
        "FRAME_ROOT indexed_ALAC32_C3 root_peak=1 seek4097 exact_original_suffix_frames=4100 samples=12300 EOF8197=true"
    );
}

#[test]
fn frame_root_allocated_then_commit_invariant_refusal_frees_once_and_pins_original_pending_ticket()
{
    let mut m = Memory::original();
    let slot = slot();
    let id = slot.begin_with_payload(m.source(), OGG).unwrap();
    let attempts = decode::frame_allocation_attempts();
    let frees = frame_root::UNCOMMITTED_FREES.with(|v| v.get());
    frame_root::AFTER_UNCOMMITTED_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = slot.counts();
            assert_eq!(
                (c.frames.bytes, c.frames.count, c.frames.pending),
                (416, 1, 1)
            );
            assert!(c.faulted);
            assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        }))
    });
    frame_root::REFUSE_COMMIT.with(|v| v.set(true));
    assert_eq!(construct(slot, id), POISONED);
    assert_eq!(decode::frame_allocation_attempts(), attempts + 1);
    assert_eq!(frame_root::UNCOMMITTED_FREES.with(|v| v.get()), frees + 1);
    assert_eq!(m.calls, 0);
    assert_eq!(slot.test_publication(id).unwrap(), None);
    let e = slot.diagnostic(id).unwrap().fault.unwrap();
    assert_eq!(
        (e.status, e.message),
        (POISONED, "Frame root commit invariant")
    );
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(frame_root::UNCOMMITTED_FREES.with(|v| v.get()), frees + 1);
    assert_eq!(slot.begin_with_payload(m.source(), OGG), Err(BUSY));
    let c = slot.counts();
    assert_eq!(
        (c.frames.bytes, c.frames.count, c.frames.pending),
        (416, 1, 1)
    );
    assert_eq!(
        slot.diagnostic(id).unwrap().fault.unwrap().message,
        e.message
    );
    println!(
        "FRAME_COMMIT_REFUSAL actual_nonnull_constructor=true original_native_destructor_returned=true native_free_count=1 typed_zero=true pending_native416_count1_pending1_retained=true no_publication=true duplicate_no_free=true original_generation_pinned=true"
    );
}

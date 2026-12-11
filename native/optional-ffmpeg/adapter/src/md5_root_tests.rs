// GPL-3.0-only. Actual MD5 ownership and generated FLAC constructor/read/seek controls.
use super::*;
use md5_root::Md5Root;
pub(super) struct Memory {
    pub(super) bytes: Vec<u8>,
    pub(super) calls: usize,
}
impl Memory {
    pub(super) fn original() -> Self {
        let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
        Self{bytes:std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac")).unwrap(),calls:0}
    }
    pub(super) fn source(&mut self) -> Source {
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
pub(super) fn slot() -> &'static slot::Slot {
    Box::leak(Box::new(slot::Slot::new()))
}
pub(super) fn construct(s: &'static slot::Slot, id: u64) -> u32 {
    s.serial(id, |o, state| {
        state.decoder = Some(Decoder::with_owner(state.source, o, state.kind)?);
        Ok(OK)
    })
}
pub(super) fn oracle() -> Vec<u8> {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.i32")).unwrap()
}
pub(super) fn decode_suffix(
    s: &'static slot::Slot,
    id: u64,
    mut at: u64,
    oracle: &[u8],
) -> Result<u64, (u32, u64)> {
    let mut data = [0i32; 512];
    let mut p = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: 0,
        data: data.as_mut_ptr().cast(),
        capacity_bytes: 2048,
        frames: 0,
        representation: 0,
        start_frame: 0,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    for _ in 0..64 {
        let status = s.serial(id, |_, state| unsafe {
            state.decoder.as_mut().unwrap().read(&mut p, &mut spec)
        });
        if status == EOF {
            assert_eq!((p.frames, p.start_frame), (0, 8197));
            return Ok(at);
        }
        if status != OK {
            return Err((status, at));
        }
        assert!(p.frames > 0);
        assert_eq!(
            (
                p.start_frame,
                p.representation,
                spec.channels,
                spec.valid_bits
            ),
            (at, I32, 1, 16)
        );
        let bytes = unsafe {
            std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), p.frames as usize * 4)
        };
        assert_eq!(
            bytes,
            &oracle[at as usize * 4..(at + p.frames as u64) as usize * 4]
        );
        at += p.frames as u64;
    }
    panic!("No explicit EOF");
}
#[test]
fn md5_direct_grant_null_original_free_stale_and_commit_refusal() {
    let mut m = Memory::original();
    let s = slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    let owner = s.owner(id);
    assert_eq!(md5_root::root_bytes(), 88);
    let a = Md5Root::new(owner).unwrap();
    md5_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = s.counts().md5;
            assert_eq!((c.bytes, c.count, c.pending), (176, 2, 1));
        }))
    });
    let b = Md5Root::new(owner).unwrap();
    assert_eq!(Md5Root::new(owner).err().unwrap().status, LIMIT);
    md5_root::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().md5.bytes, 176);
        }))
    });
    drop(b);
    md5_root::FAIL_ALLOC.with(|v| v.set(true));
    assert_eq!(Md5Root::new(owner).err().unwrap().status, LIMIT);
    assert_eq!(
        (
            s.counts().md5.bytes,
            s.counts().md5.count,
            s.counts().md5.pending
        ),
        (88, 1, 0)
    );
    drop(a);
    assert!(s.counts().md5.retired());
    assert_eq!(s.close(id), OK);
    let next = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(Md5Root::new(owner).err().unwrap().status, LIMIT);
    assert_eq!(s.close(next), OK);
    let s = slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    let frees = md5_root::FREES.with(|v| v.get());
    md5_root::REFUSE_COMMIT.with(|v| v.set(true));
    assert_eq!(
        s.serial(id, |o, _| {
            let _x = Md5Root::new(o)?;
            Ok(OK)
        }),
        POISONED
    );
    assert_eq!(md5_root::FREES.with(|v| v.get()), frees + 1);
    assert_eq!(
        (
            s.counts().md5.bytes,
            s.counts().md5.count,
            s.counts().md5.pending
        ),
        (88, 1, 1)
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(md5_root::FREES.with(|v| v.get()), frees + 1);
    assert_eq!(s.begin_with_payload(m.source(), FLAC), Err(BUSY));
    assert_eq!(m.calls, 0);
    println!(
        "MD5_ROOT native_size=88 grant=176/count2 normal_Slot={} State={} Io={} Rust_grant={} null_rollback=true post_free_credit=true stale_and_count_refusal=true allocated_commit_refusal_one_free=true",
        size_of::<slot::Slot>(),
        size_of::<State>(),
        decode::io_layout().size(),
        backing::component_grant().unwrap()
    );
}
#[test]
fn md5_actual_constructor_null_preserves_publication_and_retires_native_roots() {
    let mut m = Memory::original();
    let mut id = 0;
    assert_eq!(unsafe { open(&m.source(), FLAC, &mut id) }, OK);
    md5_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| {
            let c = OWNER.counts();
            assert_eq!(
                (
                    c.md5.bytes,
                    c.md5.count,
                    c.md5.pending,
                    c.frames.count,
                    c.count
                ),
                (88, 1, 1, 1, 1)
            );
        }))
    });
    md5_root::FAIL_ALLOC.with(|v| v.set(true));
    let mut bytes = [0xa5u8; 512];
    let mut p = Pcm {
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
    assert_eq!(unsafe { read(id, &mut p, &mut spec) }, LIMIT);
    assert!(m.calls > 0);
    let calls = m.calls;
    assert_eq!(OWNER.test_publication(id).unwrap(), None);
    assert_eq!(
        (p.frames, p.start_frame, p.representation, spec.sample_rate),
        (0, 123, 99, 888)
    );
    assert!(bytes.iter().all(|&v| v == 0xa5));
    assert!(OWNER.counts().md5.retired() && OWNER.counts().frames.retired());
    assert_eq!(OWNER.counts().count, 0);
    assert_eq!(unsafe { read(id, &mut p, &mut spec) }, LIMIT);
    assert_eq!(m.calls, calls);
    assert_eq!(unsafe { close(id) }, OK);
}
#[test]
fn md5_real_flac_full_pcm_verified_absent_and_mismatch_remain_qualified() {
    let raw = oracle();
    let mut m = Memory::original();
    let s = slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(construct(s, id), OK);
    assert_eq!(s.counts().md5.count, 1);
    assert_eq!(decode_suffix(s, id, 0, &raw), Ok(8197));
    assert_eq!(s.diagnostic(id).unwrap().integrity, INTEGRITY_VERIFIED);
    assert!(s.counts().md5.retired());
    assert_eq!(s.close(id), OK);
    let mut m = Memory::original();
    m.bytes[26..42].fill(0);
    let s = slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(construct(s, id), OK);
    assert_eq!(decode_suffix(s, id, 0, &raw), Ok(8197));
    assert_eq!(s.diagnostic(id).unwrap().integrity, INTEGRITY_ABSENT);
    assert_eq!(s.counts().md5.peak_count, 0);
    assert_eq!(s.close(id), OK);
    let mut m = Memory::original();
    m.bytes[26] ^= 1;
    let s = slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(construct(s, id), OK);
    assert_eq!(decode_suffix(s, id, 0, &raw), Err((INVALID, 8197)));
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status, INVALID);
    assert_eq!(s.diagnostic(id).unwrap().integrity, INTEGRITY_MISMATCH);
    assert!(s.counts().md5.retired());
    assert_eq!(s.close(id), OK);
    println!(
        "MD5_PCM 8197_frames_original_I32_oracle_exact=true actual_EOF_verified=true absent_zero_requests=true mismatch_INVALID_and_original_free=true"
    );
}
#[test]
fn md5_real_reconstruction_old_new_overlap_and_null_failure_are_atomic() {
    std::thread::spawn(||{
 let raw=oracle();let mut m=Memory::original();let s=slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(construct(s,id),OK);
 md5_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=s.counts();assert_eq!((c.md5.bytes,c.md5.count,c.md5.pending,c.frames.count,c.count),(176,2,1,2,2));})));
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);assert_eq!((s.counts().md5.peak_bytes,s.counts().md5.peak_count),(176,2));assert!(s.counts().md5.retired());assert_eq!(decode_suffix(s,id,4097,&raw),Ok(8197));assert_eq!(s.diagnostic(id).unwrap().integrity,INTEGRITY_INCOMPLETE);assert_eq!(s.close(id),OK);
 let mut m=Memory::original();let s=slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(construct(s,id),OK);let publication=s.test_publication(id).unwrap();md5_root::FAIL_ALLOC.with(|v|v.set(true));assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),LIMIT);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!((s.counts().md5.bytes,s.counts().md5.count,s.counts().md5.pending),(88,1,0));assert_eq!(s.counts().frames.count,1);assert_eq!(s.counts().count,1);assert_eq!(s.close(id),OK);assert!(s.counts().md5.retired());
 println!("MD5_RECONSTRUCTION actual_old_new_peak=176/count2 new_preroll_abandons_hash=true suffix4100_frames_original_oracle=true failed_candidate_preserves_position_revision=true default_worker_stack=true");
 }).join().unwrap();
}
#[test]
fn md5_reconstruction_abandon_credit_refusal_keeps_publication_and_failed_charge() {
    std::thread::spawn(|| {
        let mut m = Memory::original();
        let s = slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        assert_eq!(construct(s, id), OK);
        let mut data = [0i32; 512];
        let mut pcm = Pcm { size: size_of::<Pcm>() as u32, reserved: 0,
            data: data.as_mut_ptr().cast(), capacity_bytes: 2048, frames: 0,
            representation: 0, start_frame: 0 };
        let mut spec = Spec { size: size_of::<Spec>() as u32, ..Default::default() };
        assert_eq!(s.serial(id, |_, state| unsafe {
            state.decoder.as_mut().unwrap().read(&mut pcm, &mut spec)
        }), OK);
        assert_eq!(pcm.frames, 512);
        let publication = s.test_publication(id).unwrap();
        let freed = md5_root::FREES.with(|v| v.get());
        md5_root::AFTER_FREE.with(|h| *h.borrow_mut() = Some(Box::new(move || {
            let c = s.counts();
            assert_eq!((c.md5.bytes, c.md5.count, c.md5.pending), (176, 2, 0));
            assert_eq!((c.count, c.frames.count), (2, 2));
        })));
        md5_root::REFUSE_CREDIT.with(|v| v.set(true));
        assert_eq!(s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)), POISONED);
        assert_eq!(s.test_publication(id).unwrap(), publication);
        // Candidate native/context/Io/Frame owners retired; old residuals and
        // the actually freed candidate's failed MD5 ticket remain charged.
        let c = s.counts();
        assert_eq!((c.count, c.frames.count), (1, 1));
        assert!(c.avio.retired());
        assert_eq!((c.md5.bytes, c.md5.count, c.md5.pending), (176, 2, 0));
        assert_eq!(md5_root::FREES.with(|v| v.get()), freed + 1);
        let calls = m.calls;
        assert_eq!(s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(0)), POISONED);
        assert_eq!(m.calls, calls);
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        assert!(c.frames.retired());
        assert_eq!((c.md5.bytes, c.md5.count, c.md5.pending), (88, 1, 0));
        assert_eq!(md5_root::FREES.with(|v| v.get()), freed + 2);
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status, POISONED);
        assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status, POISONED);
        assert!(s.begin_with_payload(m.source(), FLAC).is_err());
        println!("MD5_ABANDON_REFUSAL actual_seek4097_after512 unchanged_position_revision=true candidate_cleanup=true old_residuals_then_close=true sole_failed_MD5_88_count1_retained=true no_repeat_free_or_io=true");
    }).join().unwrap();
}
#[test]
fn md5_work_credit_failure_is_sticky_and_preserves_original_mismatch() {
    for mismatch in [false, true] {
        let mut m = Memory::original();
        let s = slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        let before = md5_root::FREES.with(|v| v.get());
        let expected = if mismatch {
            [1; 16]
        } else {
            [
                0xd4, 0x1d, 0x8c, 0xd9, 0x8f, 0, 0xb2, 4, 0xe9, 0x80, 9, 0x98, 0xec, 0xf8, 0x42,
                0x7e,
            ]
        };
        let status = s.serial(id, |o, _| {
            let mut h = integrity::Integrity::with_owner(expected, 16, o)?;
            md5_root::REFUSE_CREDIT.with(|v| v.set(true));
            h.finish(0, 1)?;
            Ok(OK)
        });
        assert_eq!(status, if mismatch { INVALID } else { POISONED });
        assert_eq!(s.counts().count, 0);
        assert!(s.counts().frames.retired());
        assert_eq!(
            (
                s.counts().md5.bytes,
                s.counts().md5.count,
                s.counts().md5.pending
            ),
            (88, 1, 0)
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status, status);
        assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status, POISONED);
        assert_eq!(md5_root::FREES.with(|v| v.get()), before + 1);
    }
}

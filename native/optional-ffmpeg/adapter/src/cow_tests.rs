// GPL-3.0-only. Selected actual pool data, cached lifetime and retained nonce controls.
use super::*;
fn memory() -> md5_root_tests::Memory {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let mut m = md5_root_tests::Memory::original();
    m.bytes=std::fs::read(root.join("dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus")).unwrap();
    m
}
struct Close(&'static slot::Slot, u64);
impl Drop for Close {
    fn drop(&mut self) {
        let _ = self.0.close(self.1);
    }
}
struct ResetLimit;
impl Drop for ResetLimit {
    fn drop(&mut self) {
        unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }
    }
}
fn setup() -> (md5_root_tests::Memory, &'static slot::Slot, u64) {
    let mut m = memory();
    let s = md5_root_tests::slot();
    let id = s.begin_with_payload(m.source(), OGG).unwrap();
    // Moving Memory would invalidate its callback pointer. Caller must rebind before construction.
    (m, s, id)
}
fn open(m: &mut md5_root_tests::Memory, s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, state| {
            state.source = m.source();
            Ok(OK)
        }),
        OK
    );
    assert_eq!(md5_root_tests::construct(s, id), OK);
}
fn read(s: &'static slot::Slot, id: u64, capacity: usize) -> (u32, Pcm, Vec<f64>) {
    let mut data = vec![0f64; capacity * 3];
    let mut p = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: data.as_mut_ptr().cast(),
        capacity_bytes: (data.len() * 8) as u64,
        frames: 0,
        representation: 0,
        start_frame: 0,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    let status = s.serial(id, |_, state| unsafe {
        state.decoder.as_mut().unwrap().read(&mut p, &mut spec)
    });
    data.truncate(p.frames as usize * 3);
    (status, p, data)
}

use buffer_refs as br;
struct Ref(*mut ffmpeg_sys_next::AVBufferRef);
impl Ref {
    fn release(&mut self) {
        unsafe { ffmpeg_sys_next::av_buffer_unref(&mut self.0) }
    }
}
impl Drop for Ref {
    fn drop(&mut self) {
        self.release();
    }
}
fn original(s: &'static slot::Slot, id: u64) -> *mut ffmpeg_sys_next::AVBufferRef {
    let mut b = std::ptr::null_mut();
    assert_eq!(
        s.serial(id, |_, st| {
            unsafe {
                b = (*st.decoder.as_mut().unwrap().test_frame_ptr()).buf[0];
            }
            Ok(OK)
        }),
        OK
    );
    assert!(!b.is_null());
    b
}
fn clone_ref(b: *mut ffmpeg_sys_next::AVBufferRef) -> Ref {
    let r = unsafe { ffmpeg_sys_next::av_buffer_ref(b) };
    assert!(!r.is_null());
    Ref(r)
}
fn counters(s: &'static slot::Slot) -> (usize, usize) {
    let p = s.counts().opus_pools;
    (
        p.pools
            .iter()
            .flat_map(|p| p.buffers.iter())
            .map(|t| t.counts.bytes)
            .sum(),
        p.pools
            .iter()
            .flat_map(|p| p.refs.iter())
            .map(|t| t.counts.bytes)
            .sum(),
    )
}
fn unref_frame(s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, st| {
            unsafe {
                ffmpeg_sys_next::av_frame_unref(st.decoder.as_mut().unwrap().test_frame_ptr())
            };
            Ok(OK)
        }),
        OK
    );
}
fn retire_parent(s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, st| st
            .decoder
            .as_mut()
            .unwrap()
            .test_retire_parent()
            .map(|_| OK)),
        OK
    );
}

fn frame_ptr(s: &'static slot::Slot, id: u64) -> *mut ffmpeg_sys_next::AVFrame {
    let mut f = std::ptr::null_mut();
    assert_eq!(
        s.serial(id, |_, st| {
            f = unsafe { st.decoder.as_mut().unwrap().test_frame_ptr() };
            Ok(OK)
        }),
        OK
    );
    f
}
fn force(s: &'static slot::Slot, id: u64) -> u32 {
    s.serial(id, |_, st| {
        st.decoder.as_mut().unwrap().owned_frame_cow().map(|_| OK)
    })
}
#[test]
fn cow_layout_actual_frame_full_and_seek_pcm() {
    cow::sizes().unwrap();
    assert_eq!(size_of::<slot::Slot>(), 5592);
    assert_eq!(size_of::<opus_pool::Pools>(), 2624);
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let raw=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-opus-state-r1/provider-c3-same-kernel.f64")).unwrap();
    for start in [0, 4097] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        if start != 0 {
            assert_eq!(read(s, id, 64).0, OK);
            assert_eq!(
                s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(start)),
                OK
            );
        }
        let mut at = start;
        let (status, p, data) = read(s, id, 64);
        assert_eq!(status, OK);
        assert_eq!(p.start_frame, at);
        assert_eq!(
            unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) },
            &raw[at as usize * 24..(at + p.frames as u64) as usize * 24]
        );
        at += p.frames as u64;
        let before = s.test_publication(id).unwrap();
        assert_eq!(force(s, id), OK);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.counts().opus_pools.cow_counts(), (69120, 1, 0));
        loop {
            let (status, p, data) = read(s, id, 1024);
            if status == EOF {
                assert_eq!((p.frames, p.start_frame), (0, 32777));
                break;
            }
            assert_eq!(status, OK);
            assert_eq!(p.start_frame, at);
            assert_eq!(
                unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) },
                &raw[at as usize * 24..(at + p.frames as u64) as usize * 24]
            );
            at += p.frames as u64;
        }
        assert_eq!(at, 32777);
        assert_eq!(s.close(id), OK);
        assert!(s.counts().opus_pools.retired());
    }
    println!(
        "COW_FRAME full32777_suffix28680_after_actual_selected_frame_COW_exact=true view_offset_preserved=true no_position_revision_publication=true"
    );
}
#[test]
fn cow_late_successor_lifetime_and_refused_credit() {
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let b = original(s, id);
        let mut a = clone_ref(b);
        retire_parent(s, id);
        unref_frame(s, id);
        let mut z = clone_ref(a.0);
        let bytes = unsafe { std::slice::from_raw_parts((*a.0).data, (*a.0).size) }.to_vec();
        assert_eq!(
            unsafe { ffmpeg_sys_next::av_buffer_make_writable(&mut a.0) },
            0
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts((*a.0).data, (*a.0).size) },
            bytes
        );
        assert!(unsafe { ffmpeg_sys_next::av_buffer_get_opaque(a.0) }.is_null());
        z.release();
        assert_eq!(s.counts().opus_pools.all_counts(), (0, 0, 0));
        assert_eq!(counters(s), (88, 64));
        assert_eq!(s.counts().opus_pools.cow_counts(), (69120, 1, 0));
        // Nested COW derives from a surviving COW Buffer after every original pool owner retired.
        let mut nested = clone_ref(a.0);
        assert_eq!(
            unsafe { ffmpeg_sys_next::av_buffer_make_writable(&mut nested.0) },
            0
        );
        assert_eq!(s.counts().opus_pools.cow_counts(), (138240, 2, 0));
        a.release();
        assert_eq!(s.counts().opus_pools.cow_counts(), (69120, 1, 0));
        if refuse {
            cow::REFUSE_CREDIT.with(|v| v.set(true));
        }
        cow::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts();
                assert!(c.codec.retired() && c.common.retired() && c.frame_pool.retired());
                assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
                assert_eq!(counters(s), (88, 0));
                assert_eq!(c.opus_pools.cow_counts(), (69120, 1, 0));
                assert_eq!(c.frames.bytes, 416);
            }))
        });
        nested.release();
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.opus_pools.cow_counts(),
            if refuse { (69120, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(c.opus_pools.reference_counts(), (0, 0, 0));
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "COW_LIFETIME actual_late_and_nested_COW_after_parent_and_original_pool_retired=true default_opaque_NULL_preserved=true final_data_free_before_credit=true sole69120_refusal=true"
    );
}
#[test]
fn cow_native_null_reserve_rollback_and_allocated_commit_failure() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        let original_ptr = original(s, id);
        let frame_ptr = frame_ptr(s, id);
        let reset = ResetLimit;
        if mode == 0 {
            cow::REFUSE_RESERVE.with(|v| v.set(true));
        }
        if mode == 1 || mode == 2 {
            cow::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
            });
            cow::AFTER_NULL.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe {
                    ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
                }))
            });
            if mode == 2 {
                cow::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        }
        if mode == 3 {
            cow::REFUSE_COMMIT.with(|v| v.set(true));
            cow::AFTER_PENDING_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    assert_eq!(s.counts().opus_pools.cow_counts(), (69120, 1, 1));
                    assert_eq!(s.counts().opus_pools.cow_pending_frees, 0);
                }))
            })
        }
        assert_eq!(force(s, id), if mode == 3 { POISONED } else { LIMIT });
        drop(reset);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(unsafe { (*frame_ptr).buf[0] }, original_ptr);
        if mode == 1 || mode == 2 {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(
            s.counts().opus_pools.cow_counts(),
            if mode >= 2 { (69120, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(s.counts().opus_pools.reference_counts(), (0, 0, 0));
    }
    println!(
        "COW_FAILURE original_handle_content_and_publication_preserved=true actual_malloc_NULL=true allocated_commit_free_pending_pin=true native_work_preserved_over_rollback_failure=true"
    );
}
#[test]
fn cow_control_failure_temporary_fifth_reference_and_realloc_boundary() {
    for site in [14, 15] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            assert_eq!(read(s, id, 64).0, OK);
            let before = s.test_publication(id).unwrap();
            let old = original(s, id);
            let frame_ptr = frame_ptr(s, id);
            let reset = ResetLimit;
            if mode == 0 {
                br::REFUSE_RESERVE.with(|v| v.set(site));
            }
            if mode == 1 || mode == 2 {
                br::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
                    ))
                });
                br::AFTER_NULL.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                    ))
                });
                if mode == 2 {
                    br::REFUSE_ROLLBACK.with(|v| v.set(site));
                }
            }
            if mode == 3 {
                br::REFUSE_COMMIT.with(|v| v.set(site));
            }
            assert_eq!(force(s, id), if mode == 3 { POISONED } else { LIMIT });
            drop(reset);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(unsafe { (*frame_ptr).buf[0] }, old);
            assert_eq!(s.counts().opus_pools.cow_counts(), (0, 0, 0));
            if mode == 1 || mode == 2 {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            assert_eq!(
                s.counts().opus_pools.reference_counts(),
                if mode >= 2 {
                    (if site == 14 { 88 } else { 64 }, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
        }
    }
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let b = original(s, id);
    let mut a = clone_ref(b);
    let mut z = clone_ref(b);
    let mut q = clone_ref(b);
    br::AFTER_COMMIT.with(|h| {
        *h.borrow_mut() = Some((
            15,
            Box::new(move || {
                assert_eq!(counters(s).1, 5 * 64);
            }),
        ))
    });
    assert_eq!(
        unsafe { ffmpeg_sys_next::av_buffer_make_writable(&mut a.0) },
        0
    );
    assert_eq!(counters(s).1, 4 * 64);
    assert_eq!(s.counts().opus_pools.cow_counts(), (69120, 1, 0));
    // Existing copy-realloc is deliberately not admitted. It transfers the original unbound successor handle first and retires the old owned reference by return.
    let old = unsafe { std::slice::from_raw_parts((*a.0).data, 32) }.to_vec();
    assert_eq!(
        unsafe { ffmpeg_sys_next::av_buffer_realloc(&mut a.0, 1024) },
        0
    );
    assert_eq!(unsafe { std::slice::from_raw_parts((*a.0).data, 32) }, old);
    assert_eq!(s.counts().opus_pools.cow_counts(), (0, 0, 0));
    a.release();
    z.release();
    q.release();
    assert_eq!(s.close(id), OK);
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let b = original(s, id);
        let held = vec![clone_ref(b), clone_ref(b), clone_ref(b)];
        assert!(unsafe { ffmpeg_sys_next::av_buffer_ref(b) }.is_null());
        assert_eq!(counters(s).1, 4 * 64);
        drop(held);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "COW_CONTROLS native_root14_ref15_failures_no_publication=true temporary_fifth_reference_then_four_stable=true normal_clone_limit_four_preserved=true realloc_successor_explicitly_unadmitted_owned_old_freed=true"
    );
}
#[test]
fn cow_failed_reconstruction_credit_preserves_publication() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(force(s, id), OK);
    let before = s.test_publication(id).unwrap();
    cow::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert_eq!(c.opus_pools.cow_counts(), (69120, 1, 0));
    assert_eq!(c.opus_pools.reference_counts(), (0, 0, 0));
    assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
}
#[test]
fn cow_stale_callbacks_epoch_panic_and_primary_cleanup_priority() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(force(s, id), OK);
    let old = s.counts().common.nonce;
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let o = owner.unwrap();
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for action in [2, 3, 4, 5, 6, 99] {
        for (g, n) in [(id, old), (id + 1, before.common.nonce)] {
            assert_eq!(
                unsafe {
                    common_root::event(raw, g, n, before.common.parent, 13, action, 0, 69120)
                },
                POISONED
            );
            assert_eq!(s.counts(), before);
        }
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for epoch in [false, true] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            {
                let mut c = o.ledger.0.lock().unwrap();
                let p = &mut c.opus_pools.pools[0];
                p.nonce = 1;
                p.parent = 0x2000;
                p.cow[0] = opus_pool::Ticket::reserve(69120);
                p.cow[0].status = 2;
                p.cow[0].pointer = 0x1000;
                p.cow[0].counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            cow::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    let mut c = o.ledger.0.lock().unwrap();
                    if epoch {
                        c.generation += 1;
                    } else {
                        c.opus_pools.pools[0].nonce = 2;
                    }
                    *copy.lock().unwrap() = Some(*c);
                    drop(c);
                    if panic {
                        panic!("injected stale COW panic");
                    }
                }))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe { common_root::event(raw, o.generation, 1, 0x2000, 13, 6, 0x1000, 69120) },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
    for cleanup in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        if cleanup {
            assert_eq!(force(s, id), OK);
            cow::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| panic!("injected COW cleanup panic")))
            });
        } else {
            cow::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| panic!("injected COW reserve panic")))
            });
            assert_eq!(force(s, id), POISONED);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(
                s.diagnostic(id).unwrap().fault.unwrap().message,
                "COW callback panic"
            );
        }
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!(c.opus_pools.cow_counts(), (69120, 1, usize::from(!cleanup)));
        assert_eq!(c.opus_pools.reference_counts(), (0, 0, 0));
        if cleanup {
            assert!(c.opus_pools.primary.is_none());
            assert_eq!(
                c.opus_pools.retirement.unwrap().message,
                "COW callback panic"
            );
        }
    }
}

#[test]
fn cow_request_and_row_capacity_bounds() {
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let b = original(s, id);
        let mut view = clone_ref(b);
        let old = view.0;
        let size = unsafe { (*view.0).size };
        unsafe {
            (*view.0).size = cow::MAX_REQUEST + 1;
        }
        assert!(unsafe { ffmpeg_sys_next::av_buffer_make_writable(&mut view.0) } < 0);
        unsafe {
            (*view.0).size = size;
        }
        assert_eq!(view.0, old);
        assert_eq!(s.counts().opus_pools.cow_counts(), (0, 0, 0));
        assert_eq!(
            (
                s.counts().opus_pools.cow_creates,
                s.counts().opus_pools.cow_peak_bytes
            ),
            (0, 0)
        );
        view.release();
        assert_eq!(s.close(id), OK);
    }
    // Scalar callback controls of the exact row/grant predicate. Fake backing keys
    // are not native allocation/free evidence.
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let b = unsafe { (*original(s, id)).buffer } as usize;
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let o = owner.unwrap();
    let c = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    let n = c.common.nonce;
    let parent = c.common.parent;
    for bytes in [1, cow::MAX_REQUEST] {
        assert_eq!(
            unsafe { common_root::event(raw, id, n, parent, 13, 2, b, bytes) },
            OK
        );
        assert_eq!(
            unsafe { common_root::event(raw, id, n, parent, 13, 3, 0x1000, bytes) },
            OK
        );
        assert_eq!(s.counts().opus_pools.cow_counts(), (bytes, 1, 0));
        assert_eq!(
            unsafe { common_root::event(raw, id, n, parent, 13, 6, 0x1000, bytes) },
            OK
        );
    }
    for i in 0..5 {
        assert_eq!(
            unsafe { common_root::event(raw, id, n, parent, 13, 2, b, cow::MAX_REQUEST) },
            OK
        );
        assert_eq!(
            unsafe {
                common_root::event(
                    raw,
                    id,
                    n,
                    parent,
                    13,
                    3,
                    0x1000 + i * 0x1000,
                    cow::MAX_REQUEST,
                )
            },
            OK
        );
    }
    assert_eq!(
        s.counts().opus_pools.cow_counts(),
        (5 * cow::MAX_REQUEST, 5, 0)
    );
    assert_eq!(
        unsafe { common_root::event(raw, id, n, parent, 13, 2, b, cow::MAX_REQUEST) },
        LIMIT
    );
    assert_eq!(
        s.counts().opus_pools.cow_counts(),
        (5 * cow::MAX_REQUEST, 5, 0)
    );
    for i in 0..5 {
        assert_eq!(
            unsafe {
                common_root::event(
                    raw,
                    id,
                    n,
                    parent,
                    13,
                    6,
                    0x1000 + i * 0x1000,
                    cow::MAX_REQUEST,
                )
            },
            OK
        );
    }
    assert_eq!(s.close(id), OK);
    println!(
        "COW_BOUNDS native_oversize_guard_no_allocation=true callback_only_min_max_five_rows_and_sixth_refusal=true no_native_capacity_peak_claim=true"
    );
}

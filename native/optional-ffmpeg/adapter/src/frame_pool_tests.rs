// GPL-3.0-only. Selected actual pool data, cached lifetime and retained nonce controls.
use super::*;
use opus_pool as pool;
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

use frame_pool as fp;
struct Ref(*mut std::ffi::c_void);
impl Ref {
    fn release(&mut self) {
        unsafe { fp::av_refstruct_unref(&mut self.0) }
    }
}
impl Drop for Ref {
    fn drop(&mut self) {
        self.release();
    }
}
#[test]
fn frame_pool_layout_and_actual_reference_retention() {
    fp::sizes().unwrap();
    assert_eq!(size_of::<slot::Slot>(), 3848);
    assert_eq!(size_of::<fp::FramePool>(), 88);
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert!(s.counts().frame_pool.retired());
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.counts();
        assert_eq!(
            (
                before.frame_pool.ticket.counts.bytes,
                before.frame_pool.ticket.counts.count,
                before.frame_pool.ticket.counts.pending,
                before.frame_pool.creates
            ),
            (208, 1, 0, 1)
        );
        let mut held = Ref(std::ptr::null_mut());
        assert_eq!(
            s.serial(id, |_, state| {
                held.0 = state.decoder.as_mut().unwrap().test_frame_pool_ref();
                Ok(OK)
            }),
            OK
        );
        assert!(!held.0.is_null());
        assert_eq!(held.0 as usize - before.frame_pool.ticket.pointer, 64);
        assert_eq!(unsafe { fp::av_refstruct_exclusive(held.0) }, 0);
        assert_eq!(
            s.serial(id, |_, state| state
                .decoder
                .as_mut()
                .unwrap()
                .test_retire_parent()
                .map(|_| OK)),
            OK
        );
        assert_eq!(unsafe { fp::av_refstruct_exclusive(held.0) }, 1);
        let c = s.counts();
        assert!(
            c.codec.retired() && c.common.retired() && c.opus.retired() && c.opus_control.retired()
        );
        assert_eq!((c.frame_pool.creates, c.frame_pool.frees), (1, 0));
        assert_eq!(c.frame_pool.ticket.counts.bytes, 208);
        assert_eq!(
            s.serial(id, |_, state| {
                unsafe {
                    ffmpeg_sys_next::av_frame_unref(
                        state.decoder.as_mut().unwrap().test_frame_ptr(),
                    );
                }
                Ok(OK)
            }),
            OK
        );
        assert_eq!(s.counts().opus_pools.all_counts(), (69368, 4, 0));
        if refuse {
            fp::REFUSE_CREDIT.with(|v| v.set(true));
        }
        fp::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts();
                assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
                assert_eq!(
                    (c.frame_pool.ticket.counts.bytes, c.frame_pool.frees),
                    (208, 0)
                );
                assert!(c.codec.retired() && c.common.retired());
                assert_eq!(c.frames.bytes, 416);
            }))
        });
        held.release();
        assert!(held.0.is_null());
        assert_eq!(
            (s.counts().frame_pool.creates, s.counts().frame_pool.frees),
            (1, 1)
        );
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let after = s.counts();
        assert_eq!(
            (
                after.frame_pool.ticket.counts.bytes,
                after.frame_pool.ticket.counts.count,
                after.frame_pool.ticket.counts.pending
            ),
            (if refuse { 208 } else { 0 }, usize::from(refuse), 0)
        );
        assert_eq!(after.opus_pools.all_counts(), (0, 0, 0));
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), after);
    }
    println!(
        "FRAME_POOL_LAYOUT header40_offset64_payload104_footer40_request208=true Slot3848_state88=true actual_ref_retains_after_parent=true cached_children_not_retired_until_final_unref=true actual_free_before_credit_and_sole208_refusal=true"
    );
}
#[test]
fn frame_pool_actual_reserve_native_null_rollback_and_commit_refusal() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        let reset = ResetLimit;
        if mode == 0 {
            fp::REFUSE_RESERVE.with(|v| v.set(true));
        }
        if mode == 1 || mode == 2 {
            fp::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
            });
            fp::AFTER_NULL.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe {
                    ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
                }))
            });
            if mode == 2 {
                fp::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        }
        if mode == 3 {
            fp::REFUSE_COMMIT.with(|v| v.set(true));
            fp::AFTER_PENDING_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    let c = s.counts();
                    assert_eq!(
                        (
                            c.frame_pool.ticket.counts.bytes,
                            c.frame_pool.ticket.counts.count,
                            c.frame_pool.ticket.counts.pending
                        ),
                        (208, 1, 1)
                    );
                    assert_eq!(c.opus_pools.pending_frees, 0);
                    assert_eq!(c.frame_pool.creates, 0);
                    assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
                }))
            });
        }
        let (status, _, _) = read(s, id, 64);
        drop(reset);
        assert_eq!(status, if mode == 3 { POISONED } else { LIMIT });
        assert_eq!(s.test_publication(id).unwrap(), before);
        if mode == 1 || mode == 2 {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            assert!(s.counts().opus_pools.primary.is_none());
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            (
                c.frame_pool.ticket.counts.bytes,
                c.frame_pool.ticket.counts.count,
                c.frame_pool.ticket.counts.pending
            ),
            if mode >= 2 { (208, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
        assert_eq!(c.opus_pools.pending_frees, u64::from(mode == 3));
        assert!(
            c.codec.retired()
                && c.common.counts.retired()
                && c.common.children.retired()
                && c.frames.retired()
                && c.format.retired()
                && c.buffers.retired()
                && c.avio.retired()
        );
        assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
}
#[test]
fn frame_pool_normal_free_and_refused_retirement_before_replacement() {
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        let nonce = s.counts().common.nonce;
        if refuse {
            fp::REFUSE_CREDIT.with(|v| v.set(true));
        }
        fp::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts();
                assert_eq!(c.frame_pool.ticket.counts.bytes, 208);
                assert_eq!(c.codec.bytes, 864);
                assert_eq!(c.opus_pools.all_counts(), (69368, 4, 0));
                assert_eq!(c.frames.bytes, 416);
            }))
        });
        assert_eq!(
            s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
            if refuse { POISONED } else { OK }
        );
        if refuse {
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(s.counts().common.nonce, nonce);
            assert_eq!(s.counts().common.opens, 1);
            assert_eq!(
                s.diagnostic(id).unwrap().fault.unwrap().message,
                "FramePool credit invariant"
            );
        } else {
            assert_ne!(s.counts().common.nonce, nonce);
            assert_eq!(
                s.test_publication(id).unwrap(),
                Some((4097, before.unwrap().1 + 1))
            );
            assert_eq!(
                (s.counts().frame_pool.creates, s.counts().frame_pool.frees),
                (2, 1)
            );
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
        assert_eq!(
            (
                c.frame_pool.ticket.counts.bytes,
                c.frame_pool.ticket.counts.count,
                c.frame_pool.ticket.counts.pending
            ),
            if refuse { (208, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "FRAME_POOL_RECONSTRUCTION singleton_before_replacement=true old_frame_and_child_pools_can_outlive_containing_root=true refused_old_credit_no_candidate_or_publication=true sole208_after_close=true"
    );
}
#[test]
fn frame_pool_stale_and_post_hook_panic_preserve_successor() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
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
        s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for action in [2, 3, 4, 5, 6, 99] {
        for (g, n) in [(id, old), (id + 1, before.common.nonce)] {
            assert_eq!(
                unsafe { common_root::event(raw, g, n, before.common.parent, 10, action, 0, 208) },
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
                c.frame_pool.nonce = 1;
                c.frame_pool.parent = 0x2000;
                c.frame_pool.ticket = pool::Ticket::reserve(208);
                c.frame_pool.ticket.counts.pending = 0;
                c.frame_pool.ticket.status = 2;
                c.frame_pool.ticket.pointer = 0x1000;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            fp::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    let mut c = o.ledger.0.lock().unwrap();
                    if epoch {
                        c.generation += 1;
                    } else {
                        c.frame_pool.nonce = 2;
                    }
                    *copy.lock().unwrap() = Some(*c);
                    drop(c);
                    if panic {
                        panic!("injected stale FramePool panic");
                    }
                }))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe { common_root::event(raw, o.generation, 1, 0x2000, 10, 6, 0x1000, 208) },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
}
#[test]
fn frame_pool_primary_and_cleanup_callback_panics() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let before = s.test_publication(id).unwrap();
    fp::BEFORE_ALLOC
        .with(|h| *h.borrow_mut() = Some(Box::new(|| panic!("injected FramePool reserve panic"))));
    assert_eq!(read(s, id, 64).0, POISONED);
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "FramePool callback panic"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(
        (
            s.counts().frame_pool.ticket.counts.bytes,
            s.counts().frame_pool.ticket.counts.pending
        ),
        (208, 1)
    );
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    fp::AFTER_FREE
        .with(|h| *h.borrow_mut() = Some(Box::new(|| panic!("injected FramePool cleanup panic"))));
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert!(c.opus_pools.primary.is_none());
    assert_eq!(
        c.opus_pools.retirement.unwrap().message,
        "FramePool callback panic"
    );
    assert_eq!(
        (
            c.frame_pool.ticket.counts.bytes,
            c.frame_pool.ticket.counts.pending
        ),
        (208, 0)
    );
    assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
}

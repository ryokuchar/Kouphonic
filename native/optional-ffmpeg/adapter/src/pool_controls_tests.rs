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

use pool_controls as pc;
#[test]
fn pool_controls_layout() {
    pc::sizes().unwrap();
    assert_eq!(
        (pc::ROOT, pc::ENTRY, pc::GRANT, pc::TOTAL),
        (112, 88, 576, 737952)
    );
    assert_eq!(size_of::<slot::Slot>(), 3760);
    println!(
        "POOL_CONTROLS_LAYOUT base72_owned112_entry88_cap40_input48=true Slot={} Pools={} Pool={} State={} Io={}",
        size_of::<slot::Slot>(),
        size_of::<pool::Pools>(),
        size_of::<pool::Pool>(),
        size_of::<State>(),
        size_of::<decode::Io>()
    );
}
#[test]
fn pool_controls_actual_cache_reuse_and_root_last_free() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 1024).0, OK);
    let a = s.counts().opus_pools;
    assert_eq!(a.controls_counts(), (200, 2, 0));
    assert_eq!(a.all_counts(), (69368, 4, 0));
    let root = a.pools[0].root.pointer;
    let entry = a.pools[0].entries[0].pointer;
    let data = a.pools[0].data[0].pointer;
    assert_eq!(read(s, id, 1024).0, OK);
    let b = s.counts().opus_pools;
    assert_eq!((b.root_creates, b.entry_creates, b.creates), (1, 1, 1));
    assert_eq!(
        (
            b.pools[0].root.pointer,
            b.pools[0].entries[0].pointer,
            b.pools[0].data[0].pointer
        ),
        (root, entry, data)
    );
    assert_eq!((b.root_frees, b.entry_frees, b.frees), (0, 0, 0));
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let first = order.clone();
    pool::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some((
            7,
            Box::new(move || {
                first.lock().unwrap().push(7);
                let x = first.clone();
                pc::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        9,
                        Box::new(move || {
                            x.lock().unwrap().push(9);
                            assert_eq!(s.counts().opus_pools.counts(), (48, 1, 0));
                            let x = x.clone();
                            pool::AFTER_FREE.with(|h| {
                                *h.borrow_mut() = Some((
                                    6,
                                    Box::new(move || {
                                        x.lock().unwrap().push(6);
                                        let x = x.clone();
                                        pc::AFTER_FREE.with(|h| {
                                            *h.borrow_mut() = Some((
                                                8,
                                                Box::new(move || {
                                                    x.lock().unwrap().push(8);
                                                    let c = s.counts();
                                                    assert_eq!(c.opus_pools.counts(), (0, 0, 0));
                                                    assert_eq!(
                                                        c.opus_pools.controls_counts(),
                                                        (112, 1, 0)
                                                    );
                                                    assert_eq!(
                                                        (
                                                            c.codec.bytes,
                                                            c.common.counts.bytes,
                                                            c.frames.bytes,
                                                            c.bytes
                                                        ),
                                                        (0, 0, 416, 0)
                                                    );
                                                }),
                                            ))
                                        });
                                    }),
                                ))
                            });
                        }),
                    ))
                });
            }),
        ))
    });
    assert_eq!(s.close(id), OK);
    assert_eq!(*order.lock().unwrap(), vec![7, 9, 6, 8]);
    assert_eq!(s.counts().opus_pools.all_counts(), (0, 0, 0));
    println!(
        "POOL_CONTROL_CACHE actual_cached_entry_reused_without_realloc=true actual_free_order_data7_entry9_opaque6_root8=true root_outlives_opaque_parent_Rust=true"
    );
}
#[test]
fn pool_controls_actual_reserve_malloc_null_rollback_and_commit_failure() {
    for site in [8, 9] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            let before = s.test_publication(id).unwrap();
            let reset = ResetLimit;
            if mode == 0 {
                pc::REFUSE_RESERVE.with(|v| v.set(site));
            }
            if mode == 1 || mode == 2 {
                pc::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
                    ))
                });
                pc::AFTER_NULL.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                    ))
                });
                if mode == 2 {
                    pc::REFUSE_ROLLBACK.with(|v| v.set(site));
                }
            }
            if mode == 3 {
                pc::REFUSE_COMMIT.with(|v| v.set(site));
                pc::AFTER_PENDING_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            let p = s.counts().opus_pools;
                            let x = p.pools.iter().find(|p| p.nonce != 0).unwrap();
                            let t = if site == 8 { x.root } else { x.entries[0] };
                            assert_eq!(
                                (t.counts.bytes, t.counts.count, t.counts.pending),
                                (if site == 8 { 112 } else { 88 }, 1, 1)
                            );
                            assert_eq!(p.pending_frees, 0);
                        }),
                    ))
                });
            }
            let (status, _, _) = read(s, id, 64);
            drop(reset);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(status, if mode == 3 { POISONED } else { LIMIT });
            if mode == 1 || mode == 2 {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
                assert!(s.counts().opus_pools.primary.is_none());
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(c.opus_pools.counts(), (0, 0, 0));
            assert_eq!(
                c.opus_pools.controls_counts(),
                if mode >= 2 {
                    (if site == 8 { 112 } else { 88 }, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!(c.opus_pools.pending_frees, u64::from(mode == 3));
            assert!(
                c.codec.retired()
                    && c.frames.retired()
                    && c.opus.retired()
                    && c.opus_control.retired()
                    && c.format.retired()
                    && c.avio.retired()
                    && c.buffers.retired()
            );
            assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    println!(
        "POOL_CONTROL_FAILURE root_and_entry_reserve_actual_av_malloc_NULL_rollback_refusal_commit_refusal=true no_publication=true native_ENOMEM_preserved=true sole112_or88_pending_after_close=true"
    );
}
#[test]
fn pool_controls_actual_free_credit_refusal_and_reconstruct_no_publication() {
    for site in [8, 9] {
        for fail in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            assert_eq!(read(s, id, 64).0, OK);
            if fail {
                pc::REFUSE_CREDIT.with(|v| v.set(site));
            }
            pc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert_eq!(
                            c.opus_pools.counts(),
                            if site == 8 { (0, 0, 0) } else { (48, 1, 0) }
                        );
                        assert_eq!(
                            (
                                c.codec.bytes,
                                c.common.counts.bytes,
                                c.frames.bytes,
                                c.bytes
                            ),
                            (0, 0, 416, 0)
                        );
                    }),
                ))
            });
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(c.opus_pools.counts(), (0, 0, 0));
            assert_eq!(
                c.opus_pools.controls_counts(),
                if fail {
                    (if site == 8 { 112 } else { 88 }, 1, 0)
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!((c.opus_pools.root_frees, c.opus_pools.entry_frees), (1, 1));
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    for site in [8, 9] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        pc::REFUSE_CREDIT.with(|v| v.set(site));
        assert_eq!(
            s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        let p = s.counts().opus_pools;
        assert_eq!(
            (p.root_creates, p.root_frees, p.entry_creates, p.entry_frees),
            (2, 2, 2, 2)
        );
        assert_eq!(p.counts(), (0, 0, 0));
        assert_eq!(
            p.controls_counts(),
            (if site == 8 { 112 } else { 88 }, 1, 0)
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts().opus_pools.controls_counts(), p.controls_counts());
    }
    println!(
        "POOL_CONTROL_CREDIT sole112_or88_after_native_free_refusal=true old_root_after_opaque_retirement=true failed_seek_publication_preserved_candidate_cleanup=true"
    );
}
#[test]
fn pool_controls_stale_generation_nonce_and_post_hook_panic_readonly() {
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
    for site in [8, 9] {
        for action in [2, 3, 4, 5, 6, 8, 99] {
            for (g, n) in [(id, old), (id + 1, before.common.nonce)] {
                assert_eq!(
                    unsafe {
                        common_root::event(
                            raw,
                            g,
                            n,
                            before.common.parent,
                            site,
                            action,
                            0,
                            if site == 8 { 112 } else { 88 },
                        )
                    },
                    POISONED
                );
                assert_eq!(s.counts(), before);
            }
        }
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for site in [8, 9] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            {
                let mut c = o.ledger.0.lock().unwrap();
                let p = &mut c.opus_pools.pools[0];
                p.nonce = 1;
                p.parent = 0x2000;
                let t = if site == 8 {
                    &mut p.root
                } else {
                    &mut p.entries[0]
                };
                *t = pool::Ticket::reserve(if site == 8 { 112 } else { 88 });
                t.status = 2;
                t.counts.pending = 0;
                t.pointer = 0x1000;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            pc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let mut c = o.ledger.0.lock().unwrap();
                        c.opus_pools.pools[0].nonce = 2;
                        *copy.lock().unwrap() = Some(*c);
                        drop(c);
                        if panic {
                            panic!("injected stale pool-control panic");
                        }
                    }),
                ))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe {
                    common_root::event(
                        raw,
                        o.generation,
                        1,
                        0x2000,
                        site,
                        6,
                        0x1000,
                        if site == 8 { 112 } else { 88 },
                    )
                },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
}

#[test]
fn pool_controls_work_and_post_free_callback_panic_classification() {
    for site in [8, 9] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        pc::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((
                site,
                Box::new(|| panic!("injected pool-control reserve panic")),
            ))
        });
        assert_eq!(read(s, id, 64).0, POISONED);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            "Opus pool callback panic"
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts().opus_pools.counts(), (0, 0, 0));
        assert_eq!(
            s.counts().opus_pools.controls_counts(),
            (if site == 8 { 112 } else { 88 }, 1, 1)
        );
    }
    for site in [8, 9] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        pc::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some((
                site,
                Box::new(|| panic!("injected pool-control cleanup panic")),
            ))
        });
        assert_eq!(s.close(id), POISONED);
        let p = s.counts().opus_pools;
        assert!(p.primary.is_none());
        assert_eq!(p.retirement.unwrap().message, "Opus pool callback panic");
        assert_eq!(p.counts(), (0, 0, 0));
        assert_eq!(
            p.controls_counts(),
            (if site == 8 { 112 } else { 88 }, 1, 0)
        );
    }
}

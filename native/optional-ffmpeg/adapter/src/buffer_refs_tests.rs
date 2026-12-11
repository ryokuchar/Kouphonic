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
#[test]
fn buffer_refs_layout_clones_final_retention_and_credit_refusal() {
    br::sizes().unwrap();
    assert_eq!(size_of::<slot::Slot>(), 4552);
    assert_eq!(size_of::<opus_pool::Pools>(), 1584);
    for site in [11, 12] {
        for refuse in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            assert_eq!(read(s, id, 64).0, OK);
            assert_eq!(counters(s), (88, 64));
            let b = original(s, id);
            let mut a = clone_ref(b);
            let mut z = clone_ref(b);
            assert_eq!(unsafe { ffmpeg_sys_next::av_buffer_get_ref_count(b) }, 3);
            assert_eq!(counters(s), (88, 192));
            retire_parent(s, id);
            assert!(
                s.counts().codec.retired()
                    && s.counts().common.retired()
                    && s.counts().frame_pool.retired()
            );
            unref_frame(s, id);
            assert_eq!(counters(s), (88, 128));
            // A real clone uses surviving Buffer ancestry, never the retired parent.
            let mut late = clone_ref(a.0);
            assert_eq!(counters(s), (88, 192));
            a.release();
            z.release();
            assert_eq!(counters(s), (88, 64));
            if refuse {
                br::REFUSE_CREDIT.with(|v| v.set(site));
            }
            br::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert!(c.codec.retired() && c.common.retired() && c.frame_pool.retired());
                        assert_eq!(c.frames.bytes, 416);
                        if site == 11 {
                            assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
                            assert_eq!(counters(s), (88, 0));
                        } else {
                            assert_eq!(counters(s), (88, 64));
                            assert!(c.opus_pools.all_counts().0 > 0);
                        }
                    }),
                ))
            });
            late.release();
            assert!(late.0.is_null());
            assert_eq!(s.close(id), if refuse { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.opus_pools.reference_counts(),
                if refuse {
                    (if site == 11 { 88 } else { 64 }, 1, 0)
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!(c.opus_pools.all_counts(), (0, 0, 0));
            assert_eq!(s.close(id), if refuse { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    println!(
        "BUFFER_REFS public48_24_owned88_64_Entry88=true actual_clones_and_late_parent_retired_clone=true actual_free_before_credit=true sole88_or64_refusal=true"
    );
}
#[test]
fn buffer_refs_cached_entry_clones_without_second_Buffer_charge() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let before = s.counts().opus_pools;
    let data = before.pools[0].data[0].pointer;
    let entry = before.pools[0].entries[0].pointer;
    let mut seen = false;
    for _ in 0..100 {
        assert_eq!(read(s, id, 64).0, OK);
        if s.counts().opus_pools.buffer_frees > 0 && counters(s) == (0, 64) {
            seen = true;
            break;
        }
    }
    assert!(seen);
    let p = s.counts().opus_pools;
    assert_eq!(p.pools[0].data[0].pointer, data);
    assert_eq!(p.pools[0].entries[0].pointer, entry);
    let b = original(s, id);
    assert_eq!(unsafe { (*b).buffer } as usize, entry + 40);
    let mut a = clone_ref(b);
    assert_eq!(counters(s), (0, 128));
    retire_parent(s, id);
    unref_frame(s, id);
    assert_eq!(counters(s), (0, 64));
    a.release();
    assert_eq!(s.close(id), OK);
    assert_eq!(s.counts().opus_pools.reference_counts(), (0, 0, 0));
    println!(
        "BUFFER_REFS_CACHE embedded_48_counted_once_in_Entry88=true same_data_entry_reused=true owned_reference_clones_survive_parent=true"
    );
}
#[test]
fn buffer_refs_native_failures_and_pending_commit_refusal() {
    for site in [11, 12] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            let before = s.test_publication(id).unwrap();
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
                br::AFTER_PENDING_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            let c = s.counts();
                            assert_eq!(c.opus_pools.reference_counts().2, 1);
                        }),
                    ))
                });
            }
            assert_eq!(read(s, id, 64).0, if mode == 3 { POISONED } else { LIMIT });
            drop(reset);
            assert_eq!(s.test_publication(id).unwrap(), before);
            if mode == 1 || mode == 2 {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            assert_eq!(s.counts().opus_pools.all_counts(), (0, 0, 0));
            assert_eq!(
                s.counts().opus_pools.reference_counts(),
                if mode >= 2 {
                    (if site == 11 { 88 } else { 64 }, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
        }
    }
    println!(
        "BUFFER_REFS_FAILURE actual_malloc_NULL=true rollback_and_allocated_commit_refusal=true pending_sole88_or64=true no_publication=true"
    );
}
#[test]
fn buffer_refs_clone_limit_NULL_and_unbound_COW_transfer() {
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let b = original(s, id);
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(clone_ref(b));
        }
        let before = s.test_publication(id).unwrap();
        assert!(unsafe { ffmpeg_sys_next::av_buffer_ref(b) }.is_null());
        assert_eq!(unsafe { ffmpeg_sys_next::av_buffer_get_ref_count(b) }, 4);
        assert_eq!(counters(s), (88, 256));
        assert_eq!(s.test_publication(id).unwrap(), before);
        drop(held);
        assert_eq!(s.close(id), OK);
    }
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let b = original(s, id);
        let _limit = ResetLimit;
        br::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((12, Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })))
        });
        br::AFTER_NULL.with(|h| {
            *h.borrow_mut() = Some((
                12,
                Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
            ))
        });
        assert!(unsafe { ffmpeg_sys_next::av_buffer_ref(b) }.is_null());
        assert_eq!(unsafe { ffmpeg_sys_next::av_buffer_get_ref_count(b) }, 1);
        assert_eq!(counters(s), (88, 64));
        let mut copy = clone_ref(b);
        let old = copy.0;
        let bytes = unsafe { std::slice::from_raw_parts((*copy.0).data, (*copy.0).size) }.to_vec();
        assert_eq!(
            unsafe { ffmpeg_sys_next::av_buffer_make_writable(&mut copy.0) },
            0
        );
        assert_ne!(copy.0, old);
        assert_eq!(
            unsafe { std::slice::from_raw_parts((*copy.0).data, (*copy.0).size) },
            bytes
        );
        assert_eq!(counters(s), (88, 64));
        copy.release();
        assert_eq!(counters(s), (88, 64));
        assert_eq!(read(s, id, 64).0, OK);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "BUFFER_REFS_CLONES four_per_pool_limit_enforced=true actual_clone_NULL_no_refcount_increment=true COW_original_owned_handle_retired_before_unbound_transfer=true COW_payload_outside_admission=true"
    );
}
#[test]
fn buffer_refs_failed_old_credit_blocks_seek_publication() {
    for site in [11, 12] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        br::REFUSE_CREDIT.with(|v| v.set(site));
        assert_eq!(
            s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().opus_pools.reference_counts(),
            (if site == 11 { 88 } else { 64 }, 1, 0)
        );
        assert_eq!(s.counts().opus_pools.all_counts(), (0, 0, 0));
    }
}
#[test]
fn buffer_refs_stale_generation_nonce_and_callback_panics() {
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
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for site in [11, 12] {
        for action in [2, 3, 4, 5, 6, 99] {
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
                            if site == 11 { 88 } else { 64 },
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
    for site in [11, 12] {
        for cleanup in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            if cleanup {
                assert_eq!(read(s, id, 64).0, OK);
                br::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| panic!("injected Buffer/ref cleanup panic")),
                    ))
                });
            } else {
                br::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| panic!("injected Buffer/ref reserve panic")),
                    ))
                });
                assert_eq!(read(s, id, 64).0, POISONED);
                assert_eq!(
                    s.diagnostic(id).unwrap().fault.unwrap().message,
                    "Buffer/ref callback panic"
                );
            }
            assert_eq!(s.close(id), POISONED);
            let c = s.counts();
            assert_eq!(
                c.opus_pools.reference_counts(),
                (if site == 11 { 88 } else { 64 }, 1, usize::from(!cleanup))
            );
            if cleanup {
                assert!(c.opus_pools.primary.is_none());
                assert_eq!(
                    c.opus_pools.retirement.unwrap().message,
                    "Buffer/ref callback panic"
                );
            }
        }
    }
}

#[test]
fn buffer_refs_post_hook_epoch_and_panic_preserve_successor() {
    for site in [11, 12] {
        for epoch in [false, true] {
            for panic in [false, true] {
                let o = backing::Owner::fresh_test();
                {
                    let mut c = o.ledger.0.lock().unwrap();
                    let p = &mut c.opus_pools.pools[0];
                    p.nonce = 1;
                    p.parent = 0x2000;
                    let t = if site == 11 {
                        &mut p.buffers[0]
                    } else {
                        &mut p.refs[0]
                    };
                    *t = opus_pool::Ticket::reserve(if site == 11 { 88 } else { 64 });
                    t.status = 2;
                    t.pointer = 0x1000;
                    t.counts.pending = 0;
                }
                let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                let copy = expected.clone();
                br::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            let mut c = o.ledger.0.lock().unwrap();
                            if epoch {
                                c.generation += 1;
                            } else {
                                c.opus_pools.pools[0].nonce = 2;
                            }
                            *copy.lock().unwrap() = Some(*c);
                            drop(c);
                            if panic {
                                panic!("injected stale Buffer/ref panic");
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
                            if site == 11 { 88 } else { 64 },
                        )
                    },
                    POISONED
                );
                assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
                assert!(!o.ledger.0.is_poisoned());
            }
        }
    }
}

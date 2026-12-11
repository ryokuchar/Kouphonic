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
#[test]
fn opus_pool_layout_and_source_formula() {
    pool::sizes().unwrap();
    assert_eq!(pool::GRANT, 737376);
    println!(
        "OPUS_POOL_LAYOUT Slot={} State={} Io={} Pools={} Pool={} Ticket={} owner48_max184320_two_owners_two_data_each_grant737376=true",
        size_of::<slot::Slot>(),
        size_of::<State>(),
        size_of::<decode::Io>(),
        size_of::<pool::Pools>(),
        size_of::<pool::Pool>(),
        size_of::<pool::Ticket>()
    );
}
#[test]
fn opus_pool_actual_cached_data_and_original_free_credit() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert!(s.counts().opus_pools.retired());
    let (status, _, _) = read(s, id, 1024);
    assert_eq!(status, OK);
    let a = s.counts().opus_pools;
    assert_eq!((a.owner_creates, a.creates, a.frees), (1, 1, 0));
    assert_eq!(a.counts(), (48 + 69120, 2, 0));
    // Explicit unref returns the actual data to the native free list, not to the allocator.
    assert_eq!(
        s.serial(id, |_, state| {
            unsafe {
                ffmpeg_sys_next::av_frame_unref(state.decoder.as_mut().unwrap().test_frame_ptr());
            }
            Ok(OK)
        }),
        OK
    );
    assert_eq!(s.counts().opus_pools, a); // cached payload and owner remain charged.
    pool::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some((
            7,
            Box::new(move || {
                let c = s.counts();
                assert_eq!(c.opus_pools.counts(), (48 + 69120, 2, 0));
                assert_eq!(c.opus_pools.frees, 0);
                assert_eq!(c.codec.bytes, 864);
            }),
        ))
    });
    assert_eq!(s.close(id), OK);
    let c = s.counts();
    assert!(c.opus_pools.retired());
    assert_eq!(
        (
            c.opus_pools.creates,
            c.opus_pools.frees,
            c.opus_pools.owner_frees
        ),
        (1, 1, 1)
    );
    println!(
        "OPUS_POOL_CACHE return_to_pool_not_credit=true actual_native_data_free_before_credit=true owner_lives_through_entry_free=true"
    );
}
#[test]
fn opus_pool_actual_failures_pending_and_original_work_error() {
    for site in [6, 7] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            let publication = s.test_publication(id).unwrap();
            let reset = ResetLimit;
            if mode == 0 {
                pool::REFUSE_RESERVE.with(|v| v.set(site));
            }
            if mode == 1 || mode == 2 {
                pool::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
                    ))
                });
                pool::AFTER_NULL.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                    ))
                });
                if mode == 2 {
                    pool::REFUSE_ROLLBACK.with(|v| v.set(site));
                }
            }
            if mode == 3 {
                pool::REFUSE_COMMIT.with(|v| v.set(site));
                pool::AFTER_PENDING_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            let c = s.counts();
                            let p = c.opus_pools.pools.iter().find(|p| p.nonce != 0).unwrap();
                            let t = if site == 6 { p.owner } else { p.data[0] };
                            assert_eq!(
                                (t.counts.bytes, t.counts.count, t.counts.pending),
                                (if site == 6 { 48 } else { 69120 }, 1, 1)
                            );
                            assert_eq!(c.opus_pools.pending_frees, 0);
                        }),
                    ))
                });
            }
            let (status, _, _) = read(s, id, 64);
            drop(reset);
            assert_eq!(s.test_publication(id).unwrap(), publication);
            assert_eq!(
                status,
                match mode {
                    0 | 1 | 2 => LIMIT,
                    _ => POISONED,
                }
            );
            let diagnostic = s.diagnostic(id).unwrap().fault.unwrap();
            if mode == 1 || mode == 2 {
                assert_eq!(diagnostic.native, -12);
                assert!(s.counts().opus_pools.primary.is_none());
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.opus_pools.counts(),
                if mode >= 2 {
                    (if site == 6 { 48 } else { 69120 }, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!(c.opus_pools.pending_frees, u64::from(mode == 3));
            assert!(c.common.retired() || c.faulted);
            assert!(
                c.codec.retired()
                    && c.opus.retired()
                    && c.opus_control.retired()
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
    println!(
        "OPUS_POOL_FAILURE owner_and_payload_reserve_actual_av_malloc_NULL_rollback_commit_refusal=true ENOMEM_primary_retained=true publication_unchanged=true sole_pending_charge_after_close=true"
    );
}
#[test]
fn opus_pool_actual_credit_refusal_and_sole_charge() {
    for site in [6, 7] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        pool::REFUSE_CREDIT.with(|v| v.set(site));
        pool::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some((
                site,
                Box::new(move || {
                    let p = s.counts().opus_pools;
                    assert_eq!(if site == 6 { p.owner_frees } else { p.frees }, 0);
                }),
            ))
        });
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!(
            c.opus_pools.counts(),
            (if site == 6 { 48 } else { 69120 }, 1, 0)
        );
        assert_eq!((c.opus_pools.frees, c.opus_pools.owner_frees), (1, 1));
        assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        assert!(
            c.codec.retired()
                && c.common.counts.retired()
                && c.common.children.retired()
                && c.opus.retired()
                && c.frames.retired()
                && c.format.retired()
                && c.avio.retired()
                && c.buffers.retired()
        );
        assert_eq!(
            s.diagnostic(id).unwrap().cleanup.unwrap().message,
            "Opus pool credit invariant"
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts(), c);
    }
    println!(
        "OPUS_POOL_CREDIT sole48_or69120_after_actual_free_refusal=true no_duplicate_free=true all_other_tickets_retired=true"
    );
}
#[test]
fn opus_pool_reconstruction_overlap_and_failed_old_credit_no_publication() {
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let old = s.counts().common.nonce;
        let publication = s.test_publication(id).unwrap();
        pool::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((
                7,
                Box::new(move || {
                    let c = s.counts();
                    let p = c.opus_pools;
                    assert_eq!(p.owner_creates, 2);
                    assert_ne!(c.common.nonce, old);
                    assert_eq!(
                        p.pools.iter().filter(|p| !p.owner.counts.retired()).count(),
                        2
                    );
                    assert_eq!(p.pools.iter().filter(|p| p.nonce == old).count(), 1);
                    assert_eq!(p.counts(), (2 * (48 + 69120), 4, 1));
                    assert_eq!(c.codec.count, 1);
                }),
            ))
        });
        if refuse {
            pool::REFUSE_CREDIT.with(|v| v.set(7));
        }
        assert_eq!(
            s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
            if refuse { POISONED } else { OK }
        );
        let c = s.counts();
        assert_eq!((c.opus_pools.owner_creates, c.opus_pools.creates), (2, 2));
        assert_eq!(c.opus_pools.peak_owner_count, 2);
        assert_eq!(c.opus_pools.peak_data_count, 2);
        if refuse {
            assert_eq!(s.test_publication(id).unwrap(), publication);
            assert_eq!(c.opus_pools.counts(), (69120, 1, 0));
            assert_eq!((c.opus_pools.owner_frees, c.opus_pools.frees), (2, 2));
            assert!(c.codec.retired() && c.frames.count == 1);
            assert_eq!(
                s.diagnostic(id).unwrap().fault.unwrap().message,
                "Opus pool credit invariant"
            );
        } else {
            assert_eq!(
                s.test_publication(id).unwrap(),
                Some((4097, publication.unwrap().1 + 1))
            );
            assert_eq!(c.opus_pools.counts(), (48 + 69120, 2, 0));
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(
            s.counts().opus_pools.counts(),
            if refuse { (69120, 1, 0) } else { (0, 0, 0) }
        );
    }
    println!(
        "OPUS_POOL_RECONSTRUCT old_pool_after_parent_retirement=true old_nonce_credits_joined=true two_owners_overlap=true failed_old_credit_no_cursor_revision_publication=true candidate_cleanup_and_sole69120=true"
    );
}
#[test]
fn opus_pool_exact_full_and_seek_suffix_same_kernel_reference() {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let raw=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-opus-state-r1/provider-c3-same-kernel.f64")).unwrap();
    for start in [0, 4097] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        if start != 0 {
            assert_eq!(read(s, id, 64).0, OK);
            assert_eq!(
                s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(start)),
                OK
            );
        }
        let mut at = start;
        loop {
            let (status, p, data) = read(s, id, 1024);
            if status == EOF {
                assert_eq!((p.frames, p.start_frame), (0, 32777));
                break;
            }
            assert_eq!(status, OK);
            assert_eq!((p.start_frame, p.representation), (at, F64));
            let bytes =
                unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) };
            assert_eq!(
                bytes,
                &raw[at as usize * 24..(at + p.frames as u64) as usize * 24]
            );
            at += p.frames as u64;
        }
        assert_eq!(at, 32777);
        assert!(s.counts().opus_pools.peak_data_count <= 2);
        assert_eq!(s.close(id), OK);
        assert!(s.counts().opus_pools.retired());
    }
    println!(
        "OPUS_POOL_PCM full32777_suffix28680_after_seek4097_exact_accepted_same_kernel=true explicit_EOF=true"
    );
}
#[test]
fn opus_pool_stale_callbacks_and_panic_cannot_mutate_successor() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let o = owner.unwrap();
    let old = s.counts().common.nonce;
    assert_eq!(
        s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    let parent = before.common.parent;
    for site in [6, 7] {
        for action in [2, 3, 4, 5, 6, 8, 99] {
            for (g, n) in [(id, old), (id + 1, before.common.nonce)] {
                assert_eq!(
                    unsafe {
                        common_root::event(
                            raw,
                            g,
                            n,
                            parent,
                            site,
                            action,
                            0,
                            if site == 6 { 48 } else { 69120 },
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
    // Synthetic epoch handoff in the exact post-free callback; both return and
    // unwind must leave the complete replacement ledger unchanged.
    for epoch in [false, true] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            {
                let mut c = o.ledger.0.lock().unwrap();
                let p = &mut c.opus_pools.pools[0];
                p.nonce = 1;
                p.parent = 0x2000;
                p.shape = 69120;
                p.owner = pool::Ticket {
                    counts: codec_root::CodecCounts {
                        bytes: 48,
                        count: 1,
                        pending: 0,
                        peak_bytes: 48,
                        peak_count: 1,
                    },
                    pointer: 0x1000,
                    status: 2,
                };
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            pool::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    6,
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
                            panic!("injected stale pool callback panic");
                        }
                    }),
                ))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe { common_root::event(raw, o.generation, 1, 0x2000, 6, 6, 0x1000, 48) },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
}

#[test]
fn opus_pool_actual_ref_and_entry_allocation_failure_after_data_commit() {
    for limit in [1, 70] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let reset = ResetLimit;
        pool::AFTER_COMMIT.with(|h| {
            *h.borrow_mut() = Some((
                7,
                Box::new(move || unsafe { ffmpeg_sys_next::av_max_alloc(limit) }),
            ))
        });
        pool::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some((
                7,
                Box::new(move || {
                    let p = s.counts().opus_pools;
                    assert_eq!((p.creates, p.frees, p.counts()), (1, 0, (48 + 69120, 2, 0)));
                    unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }
                }),
            ))
        });
        let (status, _, _) = read(s, id, 64);
        drop(reset);
        assert_eq!(status, LIMIT);
        let p = s.counts().opus_pools;
        assert_eq!((p.creates, p.frees, p.counts()), (1, 1, (48, 1, 0)));
        assert!(p.primary.is_none() && p.retirement.is_none());
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        assert_eq!(s.close(id), OK);
        assert!(s.counts().opus_pools.retired());
    }
    println!(
        "OPUS_POOL_CONSTRUCTOR_FAILURE actual_data_committed_before_AVBuffer_or_pool_entry_failure=true custom_free_once_credit_after_free=true native_ENOMEM_preserved=true"
    );
}
#[test]
fn opus_pool_callback_panics_preserve_primary_and_cleanup() {
    for site in [6, 7] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        pool::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((
                site,
                Box::new(|| panic!("injected pool reserve callback panic")),
            ))
        });
        assert_eq!(read(s, id, 64).0, POISONED);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            "Opus pool callback panic"
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().opus_pools.counts(),
            (if site == 6 { 48 } else { 69120 }, 1, 1)
        );
    }
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    pool::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some((
            7,
            Box::new(|| panic!("injected pool cleanup callback panic")),
        ))
    });
    assert_eq!(s.close(id), POISONED);
    let p = s.counts().opus_pools;
    assert!(p.primary.is_none());
    assert_eq!(p.retirement.unwrap().message, "Opus pool callback panic");
    assert_eq!(p.counts(), (69120, 1, 0));
}

#[test]
fn opus_pool_pure_source_shapes_capacity_and_old_live_nonce_reserve_readonly() {
    for channels in 1..=8 {
        let o = backing::Owner::fresh_test();
        let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
        let bytes = 5760 * 4 * usize::from(channels);
        {
            let mut c = o.ledger.0.lock().unwrap();
            c.common.phase = 3;
            c.common.nonce = 1;
            c.common.parent = 0x2000;
            c.opus.expected = Some(crate::opus_header::Header {
                version: 1,
                channels,
                family: 1,
                streams: 1,
                coupled: 0,
                mapping: [0; 8],
                pre_skip: 0,
                gain: 0,
                packet_bytes: 22,
            });
        }
        let call = |n, site, action, ptr, size| unsafe {
            common_root::event(raw, o.generation, n, 0x2000, site, action, ptr, size)
        };
        assert_eq!(call(1, 6, 2, bytes, 48), OK);
        assert_eq!(call(1, 6, 3, 0x1000, 48), OK);
        for pointer in [0x3000, 0x4000] {
            assert_eq!(call(1, 7, 2, 0, bytes), OK);
            assert_eq!(call(1, 7, 3, pointer, bytes), OK);
        }
        let before = o.ledger.counts();
        assert_eq!(call(1, 7, 2, 0, bytes), LIMIT);
        assert_eq!(
            o.ledger.counts().opus_pools.counts(),
            before.opus_pools.counts()
        );
        assert_eq!(o.ledger.counts().opus_pools.creates, 2);
        // A retained old pool is a cleanup capability, never a permit to allocate in
        // the successor. Both generations use the same ledger and numeric parent.
        {
            let mut c = o.ledger.0.lock().unwrap();
            c.common.nonce = 2;
        }
        let before = o.ledger.counts();
        for action in [2, 3, 8, 99] {
            for site in [6, 7] {
                assert_eq!(
                    call(1, site, action, 0, if site == 6 { 48 } else { bytes }),
                    POISONED
                );
                assert_eq!(o.ledger.counts(), before);
            }
        }
        for pointer in [0x3000, 0x4000] {
            assert_eq!(call(1, 7, 6, pointer, bytes), OK);
        }
        assert_eq!(call(1, 6, 6, 0x1000, 48), OK);
        assert!(o.ledger.counts().opus_pools.retired());
    }
    println!(
        "OPUS_POOL_PURE channels1_to8_exact_shape=true per_pool_third_entry_refused_before_allocation=true retained_old_nonce_allocations_and_unknown_events_readonly=true retained_old_nonce_exact_credits_allowed=true"
    );
}

#[test]
fn opus_pool_repair_native_guard_preserves_primary_without_pool_allocation_or_publication(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);let before=s.test_publication(id).unwrap();assert!(s.counts().opus_pools.retired());
 assert_eq!(s.serial(id,|_,state|{state.decoder.as_mut().unwrap().test_force_opus_pool_native_shape();Ok(OK)}),OK);
 let(status,_,data)=read(s,id,64);let c=s.counts();let e=s.diagnostic(id).unwrap().fault.unwrap();println!("POOL_NATIVE_GUARD status={} native={} message={} counts={:?} creates={} owner_creates={} peak={}",status,e.native,e.message,c.opus_pools.counts(),c.opus_pools.creates,c.opus_pools.owner_creates,c.opus_pools.peak_bytes);
 assert_eq!(s.test_publication(id).unwrap(),before);assert!(data.is_empty());assert_eq!(c.opus_pools.counts(),(0,0,0));assert_eq!((c.opus_pools.creates,c.opus_pools.owner_creates,c.opus_pools.peak_bytes),(0,0,0));assert_eq!((status,e.status,e.native,e.message),(POISONED,POISONED,0,"Opus pool native shape"));assert!(c.opus_pools.retirement.is_none());assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().opus_pools.counts(),(0,0,0));
}

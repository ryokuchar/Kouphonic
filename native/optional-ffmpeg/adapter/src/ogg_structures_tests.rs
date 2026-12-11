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

use ffmpeg_next::codec::packet::{Mut, Ref};
use ogg_controls as oc;
fn packet(s: &'static slot::Slot, id: u64) -> *mut ffmpeg_sys_next::AVPacket {
    let mut p = std::ptr::null_mut();
    assert_eq!(
        s.serial(id, |_, st| {
            p = unsafe { st.decoder.as_mut().unwrap().test_packet_ptr() };
            Ok(OK)
        }),
        OK
    );
    p
}
fn fetch(s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, st| st
            .decoder
            .as_mut()
            .unwrap()
            .test_packet_read()
            .map(|_| OK)),
        OK
    );
}
fn clone_packet(p: *const ffmpeg_sys_next::AVPacket) -> ffmpeg_next::Packet {
    let mut q = ffmpeg_next::Packet::empty();
    assert_eq!(
        unsafe { ffmpeg_sys_next::av_packet_ref(q.as_mut_ptr(), p) },
        0
    );
    q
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

fn fmt(s: &'static slot::Slot, id: u64) -> *mut ffmpeg_sys_next::AVFormatContext {
    let mut p = std::ptr::null_mut();
    assert_eq!(
        s.serial(id, |_, st| {
            p = st.decoder.as_mut().unwrap().assembly_ptr();
            Ok(OK)
        }),
        OK
    );
    p
}
fn control(s: &'static slot::Slot, id: u64, action: u32) -> u32 {
    s.serial(id, |_, st| {
        st.decoder
            .as_mut()
            .unwrap()
            .assembly_control(action, std::ptr::null_mut())
            .map(|_| OK)
    })
}
fn view(p: *mut ffmpeg_sys_next::AVFormatContext) -> [u32; 8] {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        unsafe { ogg_assembly::kp_ogg_assembly_control_v1(p, 0, v.as_mut_ptr()) },
        0
    );
    v
}

unsafe extern "C" {
    fn kp_ogg_readout_control_v1(f: *mut ffmpeg_sys_next::AVFormatContext, size: u32) -> i32;
}

use ogg_structures as os;
fn rebind(m: &mut md5_root_tests::Memory, s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, st| {
            st.source = m.source();
            Ok(OK)
        }),
        OK
    );
}
fn null_next(site: u32) {
    os::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some((
            site,
            Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
        ))
    });
    os::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some((
            site,
            Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
        ))
    });
}
fn array_failure(m: usize) {
    if m == 0 {
        os::REFUSE_RESERVE.with(|v| v.set(26));
    } else if matches!(m, 1 | 2 | 5) {
        null_next(26);
        if m == 2 {
            os::REFUSE_ROLLBACK.with(|v| v.set(26));
        }
        if m == 5 {
            os::REFUSE_CONSUME.with(|v| v.set(26));
        }
    } else if m == 3 {
        os::REFUSE_COMMIT.with(|v| v.set(26));
    } else {
        os::REFUSE_CONSUME.with(|v| v.set(26));
    }
}
#[test]
fn ogg_structures_layout_ordinary_array_and_close() {
    os::sizes().unwrap();
    assert_eq!(size_of::<os::Structures>(), 496);
    assert_eq!(size_of::<slot::Slot>(), 9944);
    assert_eq!(os::GRANT, 2336);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(unsafe { (*(*fmt(s, id)).pb).seekable }, 0);
    assert_eq!(s.counts().ogg_structures.counts(26), (448, 1, 0));
    assert_eq!(s.counts().ogg_structures.counts(27), (0, 0, 0));
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    let c = s.counts().ogg_structures;
    assert!(c.retired());
    assert_eq!(
        (
            c.counters[0].creates,
            c.counters[0].frees,
            c.counters[0].consumes
        ),
        (1, 1, 0)
    );
    println!(
        "OGG_STRUCTURES_LAYOUT measured_native448_480_prefix32=true actual_array_only_on_nonseekable_ordinary_open=true ledger496_Slot9944_grant2336=true"
    );
}
#[test]
fn ogg_structures_array_constructor_failure_and_pending_retention() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        rebind(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            os::REFUSE_RESERVE.with(|v| v.set(26));
        } else if mode < 3 {
            null_next(26);
            if mode == 2 {
                os::REFUSE_ROLLBACK.with(|v| v.set(26));
            }
        } else {
            os::REFUSE_COMMIT.with(|v| v.set(26));
        }
        assert_eq!(
            md5_root_tests::construct(s, id),
            if mode == 3 { POISONED } else { LIMIT }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.ogg_structures.counts(26),
            if mode >= 2 { (448, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.ogg_structures.counts(27), (0, 0, 0));
        assert!(c.ogg_controls.retired() && c.assembly.retired());
        assert_eq!(
            c.ogg_structures.counters[0].pending_frees,
            u64::from(mode == 3)
        );
        let after = c;
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), after);
    }
    println!(
        "OGG_STRUCTURES_ARRAY_FAILURE actual_realloc_NULL_reserve_rollback_allocated_commit=true native_ENOMEM_priority_no_publication=true sole448_pending_retained=true"
    );
}
#[test]
fn ogg_structures_state_constructor_failure_and_pending_retention() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            os::REFUSE_RESERVE.with(|v| v.set(27));
        } else if mode < 3 {
            null_next(27);
            if mode == 2 {
                os::REFUSE_ROLLBACK.with(|v| v.set(27));
            }
        } else {
            os::REFUSE_COMMIT.with(|v| v.set(27));
        }
        assert_eq!(control(s, id, 2), if mode == 3 { POISONED } else { LIMIT });
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.counts().ogg_structures.counts(26), (448, 1, 0));
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.ogg_structures.counts(27),
            if mode >= 2 { (480, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.ogg_structures.counts(26), (0, 0, 0));
        assert!(c.ogg_controls.retired() && c.assembly.retired());
        assert_eq!(
            c.ogg_structures.counters[1].pending_frees,
            u64::from(mode == 3)
        );
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_STRUCTURES_STATE_FAILURE actual_malloc_NULL_reserve_rollback_allocated_commit=true native_ENOMEM_priority_no_publication=true sole480_pending_retained=true"
    );
}
#[test]
fn ogg_structures_restore_cycles_inplace_phase_and_constructor_overlap() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let original_private = s.counts().ogg_controls.rows[1];
    let inplace = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..12 {
        assert_eq!(control(s, id, 2), OK);
        assert_eq!(s.counts().ogg_structures.counts(27), (480, 1, 0));
        let copy = inplace.clone();
        os::AFTER_COMMIT.with(|h| {
            *h.borrow_mut() = Some((
                26,
                Box::new(move || {
                    let c = s.counts().ogg_structures;
                    assert_eq!(c.counts(26), (896, 2, 0));
                    let old = c.rows[..2].iter().find(|r| r.ticket.status == 4).unwrap();
                    let next = c.rows[..2].iter().find(|r| r.ticket.status == 2).unwrap();
                    if old.ticket.pointer == next.ticket.pointer {
                        copy.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }),
            ))
        });
        assert_eq!(control(s, id, 3), OK);
        assert_eq!(s.counts().ogg_structures.counts(26), (448, 1, 0));
        assert_eq!(s.counts().ogg_structures.counts(27), (0, 0, 0));
        assert_eq!(s.counts().ogg_controls.rows[1], original_private);
    }
    assert!(inplace.load(std::sync::atomic::Ordering::Relaxed) > 0);
    assert_eq!(s.counts().ogg_structures.counters[0].consumes, 12);
    assert_eq!(s.close(id), OK);
    assert!(s.counts().ogg_structures.retired());
    println!(
        "OGG_STRUCTURES_RESTORE actual12_reallocp_transfers=true observed_inplace{}=true consumed_original_phase4_unambiguous_across_row_swaps=true shared_private_not_counted_again=true",
        inplace.load(std::sync::atomic::Ordering::Relaxed)
    );
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(control(s, id, 2), OK);
    assert_eq!(control(s, id, 2), OK);
    let before = s.test_publication(id).unwrap();
    assert_eq!(control(s, id, 2), LIMIT);
    assert_eq!(s.test_publication(id).unwrap(), before);
    let c = s.counts();
    assert_eq!(c.ogg_structures.counts(27), (960, 2, 0));
    assert_eq!(c.ogg_structures.counters[1].peak_count, 3);
    assert_eq!(c.ogg_structures.counters[1].peak_bytes, 1440);
    assert_eq!(c.ogg_structures.counters[0].peak_count, 2);
    assert_eq!(c.assembly.counts().1, 3);
    assert_eq!(s.close(id), OK);
    assert!(s.counts().ogg_structures.retired() && s.counts().assembly.retired());
    println!(
        "OGG_STRUCTURES_OVERLAP actual_two_stable_plus_third_constructor_states=true two_array_requests_during_cleanup_realloc=true containing_state_includes_inline448_once=true"
    );
}
#[test]
fn ogg_structures_restore_actual_reallocp_NULL_commit_and_consumption_failures() {
    for mode in 0..6 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        assert_eq!(control(s, id, 2), OK);
        let before = s.test_publication(id).unwrap();
        array_failure(mode);
        assert_eq!(
            control(s, id, 3),
            if matches!(mode, 3 | 4) {
                POISONED
            } else {
                LIMIT
            }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2 | 5) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.counts().ogg_structures.counts(27), (0, 0, 0));
        assert_eq!(s.counts().ogg_controls.counts(24), (0, 0, 0));
        assert!(s.counts().assembly.retired());
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.ogg_structures.counts(26),
            if matches!(mode, 2 | 3) {
                (448, 1, 1)
            } else if mode >= 4 {
                (448, 1, 0)
            } else {
                (0, 0, 0)
            }
        );
        assert_eq!(c.ogg_structures.counters[0].consumes, u64::from(mode != 0));
        assert_eq!(
            c.ogg_structures.counters[0].pending_frees,
            u64::from(mode == 3)
        );
        assert_eq!(
            c.ogg_structures.counters[0].frees,
            u64::from(matches!(mode, 0 | 4))
        );
        assert!(c.ogg_controls.retired() && c.assembly.retired());
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_STRUCTURES_REALLOCP actual_native_NULL_destroys_original=true reserve_refusal_explicit_free_is_separate=true allocated_commit_refusal_destination_freed_original_retired_pending448=true consumption_refusal_destination_freed_sole448=true native_ENOMEM_kept_over_cleanup_failure=true no_publication_no_second_free=true"
    );
}
#[test]
fn ogg_structures_prior_assembly_NULL_keeps_native_error_over_restore_cleanup() {
    for mode in 0..3 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        ogg_assembly::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
        });
        ogg_assembly::AFTER_NULL.with(|h| {
            *h.borrow_mut() = Some(Box::new(|| unsafe {
                ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
            }))
        });
        if mode == 0 {
            os::REFUSE_CREDIT.with(|v| v.set(27));
        } else if mode == 1 {
            os::REFUSE_COMMIT.with(|v| v.set(26));
        } else {
            os::REFUSE_CONSUME.with(|v| v.set(26));
        }
        assert_eq!(control(s, id, 2), LIMIT);
        assert!(ogg_assembly::AFTER_NULL.with(|h| h.borrow().is_none()));
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        assert!(s.counts().packet.primary.is_none());
        assert!(s.counts().packet.retirement.is_some());
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        assert_eq!(
            c.ogg_structures.counts(26),
            if mode == 1 {
                (448, 1, 1)
            } else if mode == 2 {
                (448, 1, 0)
            } else {
                (0, 0, 0)
            }
        );
        assert_eq!(
            c.ogg_structures.counts(27),
            if mode == 0 { (480, 1, 0) } else { (0, 0, 0) }
        );
        assert!(c.ogg_controls.retired() && c.assembly.retired());
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_STRUCTURES_PRIOR_ERROR actual_saved_copy_assembly_NULL_then_array_commit_consume_or_state_credit_refusal=true native_minus12_primary_cleanup_separate=true no_publication_sole448_or480_conservative_charge=true"
    );
}
#[test]
fn ogg_structures_close_retention_and_old_seek_fences() {
    for site in [26, 27] {
        for refuse in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            if site == 27 {
                assert_eq!(control(s, id, 2), OK);
            }
            let bytes = if site == 26 { 448 } else { 480 };
            os::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert_eq!(c.ogg_structures.counts(site), (bytes, 1, 0));
                        assert_eq!(c.format.bytes, 632);
                        assert_eq!(c.ogg_controls.counts(23), (40, 1, 0));
                        if site == 27 {
                            assert_eq!(c.ogg_structures.counts(26), (448, 1, 0));
                        } else {
                            assert_eq!(c.ogg_structures.counts(27), (0, 0, 0));
                        }
                    }),
                ))
            });
            if refuse {
                os::REFUSE_CREDIT.with(|v| v.set(site));
            }
            assert_eq!(s.close(id), if refuse { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.ogg_structures.counts(site),
                if refuse { (bytes, 1, 0) } else { (0, 0, 0) }
            );
            assert_eq!(
                c.ogg_structures.counts(if site == 26 { 27 } else { 26 }),
                (0, 0, 0)
            );
            assert_eq!(s.close(id), if refuse { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        if site == 27 {
            assert_eq!(control(s, id, 2), OK);
        }
        let before = s.test_publication(id).unwrap();
        let binds = s.counts().packet.bindings;
        os::REFUSE_CREDIT.with(|v| v.set(site));
        assert_eq!(
            s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.counts().packet.bindings, binds);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            if site == 26 {
                "Ogg stream array credit invariant"
            } else {
                "Ogg saved state credit invariant"
            }
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().ogg_structures.counts(site),
            (if site == 26 { 448 } else { 480 }, 1, 0)
        );
    }
    println!(
        "OGG_STRUCTURES_RETIRE actual_free_pre_credit_original_format_held=true success_release_or_sole448_480_pin=true repeated_close_no_free=true old_seek_failure_original_POISONED_no_replacement_no_position_revision_publication=true"
    );
}
#[test]
fn ogg_structures_stale_callbacks_and_panic_isolation() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let c = s.counts();
    let n = c.packet.current_nonce;
    let parent = c.packet.rows.iter().find(|r| r.nonce == n).unwrap().parent;
    let o = s.owner(id);
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    for site in [26, 27] {
        for a in [2, 3, 4, 5, 6, 7, 8, 10, 258, 259, 263, 99] {
            assert_eq!(
                unsafe {
                    os::event(
                        raw,
                        id,
                        n,
                        parent,
                        site,
                        a,
                        0,
                        if site == 26 { 448 } else { 480 },
                    )
                },
                POISONED
            );
            assert_eq!(s.counts(), before);
        }
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for site in [26, 27] {
        for action in if site == 26 {
            vec![6, 7, 263]
        } else {
            vec![6, 10]
        } {
            for epoch in [false, true] {
                for panic in [false, true] {
                    let o = backing::Owner::fresh_test();
                    let bytes = if site == 26 { 448 } else { 480 };
                    {
                        let mut c = o.ledger.0.lock().unwrap();
                        c.packet.current_nonce = 1;
                        c.packet.rows[0].nonce = 1;
                        c.packet.rows[0].parent = 0x2000;
                        c.packet.rows[0].phase = 1;
                        let row = &mut c.ogg_structures.rows[if site == 26 { 0 } else { 2 }];
                        row.nonce = 1;
                        row.parent = 0x2000;
                        row.ticket = opus_pool::Ticket::reserve(bytes);
                        row.ticket.status = if action & 255 == 7 { 4 } else { 2 };
                        row.ticket.pointer = 0x1000;
                        row.ticket.counts.pending = 0;
                    }
                    let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                    let copy = expected.clone();
                    let hook = Box::new(move || {
                        let mut c = o.ledger.0.lock().unwrap();
                        if epoch {
                            c.generation += 1;
                        } else {
                            c.packet.current_nonce = 2;
                            c.packet.rows[0].nonce = 2;
                            c.ogg_structures.rows[if site == 26 { 0 } else { 2 }].nonce = 2;
                        }
                        *copy.lock().unwrap() = Some(*c);
                        drop(c);
                        if panic {
                            panic!("stale Ogg structures after native return");
                        }
                    });
                    if action & 255 == 7 {
                        os::AFTER_CONSUME.with(|h| *h.borrow_mut() = Some((site, hook)));
                    } else {
                        os::AFTER_FREE.with(|h| *h.borrow_mut() = Some((site, hook)));
                    }
                    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
                    assert_eq!(
                        unsafe {
                            os::event(raw, o.generation, 1, 0x2000, site, action, 0x1000, bytes)
                        },
                        POISONED
                    );
                    assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
                    assert!(!o.ledger.0.is_poisoned());
                }
            }
        }
    }
    for site in [26, 27] {
        for after in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            let bytes = if site == 26 { 448 } else { 480 };
            if after || site == 27 {
                open(&mut m, s, id);
            } else {
                rebind(&mut m, s, id);
            }
            if after {
                if site == 27 {
                    assert_eq!(control(s, id, 2), OK);
                }
                os::AFTER_FREE.with(|h| {
                    *h.borrow_mut() =
                        Some((site, Box::new(|| panic!("Ogg structures cleanup panic"))))
                });
                assert_eq!(s.close(id), POISONED);
                assert!(s.counts().packet.primary.is_none());
                assert_eq!(s.counts().ogg_structures.counts(site), (bytes, 1, 0));
            } else {
                os::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() =
                        Some((site, Box::new(|| panic!("Ogg structures reserve panic"))))
                });
                assert_eq!(
                    if site == 26 {
                        md5_root_tests::construct(s, id)
                    } else {
                        control(s, id, 2)
                    },
                    POISONED
                );
                assert_eq!(s.close(id), POISONED);
                assert_eq!(s.counts().ogg_structures.counts(site), (bytes, 1, 1));
            }
        }
    }
    for site in [26, 27] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        if site == 27 {
            open(&mut m, s, id);
        } else {
            rebind(&mut m, s, id);
        }
        let before = s.test_publication(id).unwrap();
        os::AFTER_COMMIT.with(|h| {
            *h.borrow_mut() = Some((
                site,
                Box::new(|| panic!("Ogg structures allocated commit panic")),
            ))
        });
        assert_eq!(
            if site == 26 {
                md5_root_tests::construct(s, id)
            } else {
                control(s, id, 2)
            },
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!(
            c.ogg_structures.counts(site),
            (if site == 26 { 448 } else { 480 }, 1, 0)
        );
        assert_eq!(
            c.ogg_structures.counters[(site - 26) as usize].pending_frees,
            1
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_STRUCTURES_STALE actual_successor_usable=true scalar_generation_nonce_posthook_panic_no_successor_mutation=true callbacks_only_concurrency_unclaimed=true matching_reserve_primary_cleanup_postreturn_panic_separate=true"
    );
}

#[test]
fn ogg_structures_saved_views_full_and_seek_pcm() {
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
        let before = s.counts().ogg_controls;
        for a in [2, 2, 3, 3] {
            assert_eq!(control(s, id, a), OK);
        }
        assert_eq!(s.counts().ogg_controls, before);
        let mut at = start;
        loop {
            let (status, p, data) = read(s, id, 1024);
            if status == EOF {
                assert_eq!((p.frames, p.start_frame), (0, 32777));
                break;
            }
            assert_eq!(status, OK);
            assert_eq!(p.start_frame, at);
            let bytes =
                unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 8) };
            assert_eq!(
                bytes,
                &raw[at as usize * 24..(at + p.frames as u64) as usize * 24]
            );
            at += p.frames as u64;
        }
        assert_eq!(at, 32777);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "OGG_STRUCTURES_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

#[test]
fn ogg_restore_priority_assembly_credit_refusal_stays_primary() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(control(s, id, 2), OK);
    let before = s.test_publication(id).unwrap();
    assert_eq!(s.counts().assembly.counts(), (130742, 2, 0));
    ogg_assembly::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().assembly.counts(), (130742, 2, 0));
            assert_eq!(s.counts().assembly.frees, 0);
        }))
    });
    ogg_assembly::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(control(s, id, 3), POISONED);
    assert_eq!(s.test_publication(id).unwrap(), before);
    let d = s.diagnostic(id).unwrap().fault.unwrap();
    assert_eq!(d.status, POISONED);
    assert_eq!(d.native, 0);
    assert_eq!(d.message, "Ogg assembly credit invariant");
    assert_eq!(
        s.counts().packet.primary.unwrap(),
        s.counts().packet.retirement.unwrap()
    );
    assert_eq!(s.counts().ogg_structures.counters[0].consumes, 0);
    assert_eq!(s.counts().ogg_structures.counters[0].creates, 1);
    assert_eq!(s.counts().ogg_structures.counters[0].frees, 1);
    assert!(s.counts().ogg_structures.retired());
    let frees = s.counts().assembly.frees;
    assert_eq!(frees, 2);
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert_eq!(c.assembly.counts(), (65371, 1, 0));
    assert_eq!(c.assembly.frees, frees);
    assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
    assert!(c.frames.retired(), "frames retained: {:?}", c.frames);
    assert!(c.md5.retired(), "md5 retained: {:?}", c.md5);
    assert!(c.avio.retired(), "avio retained: {:?}", c.avio);
    assert!(c.buffers.retired(), "buffers retained: {:?}", c.buffers);
    assert!(c.format.retired(), "format retained: {:?}", c.format);
    assert!(c.codec.retired(), "codec retained: {:?}", c.codec);
    assert!(c.opus.retired(), "opus retained: {:?}", c.opus);
    assert!(c.opus_control.retired(), "opus_control retained: {:?}", c.opus_control);
    assert!(c.common.counts.retired() && c.common.children.retired());
    assert_eq!((c.common.phase, c.common.pointer, c.common.status), (6, 0, 0));
    assert_eq!((c.common.creates, c.common.frees), (1, 1));
    assert!(c.opus_pools.retired(), "opus_pools retained: {:?}", c.opus_pools);
    assert!(c.frame_pool.retired(), "frame_pool retained: {:?}", c.frame_pool);
    assert!(c.packet.retired(), "packet retained: {:?}", c.packet);
    assert!(c.ogg_controls.retired(), "ogg_controls retained: {:?}", c.ogg_controls);
    assert!(c.ogg_structures.retired(), "ogg_structures retained: {:?}", c.ogg_structures);
    let d = s.diagnostic(id).unwrap();
    assert_eq!(d.fault.unwrap().message, "Ogg assembly credit invariant");
    assert_eq!(d.cleanup.unwrap().message, "Ogg assembly credit invariant");
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    println!(
        "OGG_RESTORE_PRIORITY earlier_actual_assembly_free_credit_POISONED_preserved=true no_array_reallocation_after_fault=true publication_unchanged=true sole65371_after_close=true two_distinct_original_assembly_frees_no_additional_close_or_repeat_free=true"
    );
}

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

use packet_properties as pp;
fn add(s: &'static slot::Slot, id: u64, ty: ffmpeg_sys_next::AVPacketSideDataType) -> u32 {
    s.serial(id, |_, st| unsafe {
        st.decoder
            .as_mut()
            .unwrap()
            .packet_property_control(ty, 1)
            .map(|_| OK)
    })
}
fn null_array() {
    pp::BEFORE_ALLOC
        .with(|h| *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })));
    pp::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
        }))
    });
}
fn clear(p: *mut ffmpeg_sys_next::AVPacket) {
    unsafe { ffmpeg_sys_next::av_packet_free_side_data(p) }
}
#[test]
fn packet_properties_native_growth_inplace_and_logical_remove() {
    pp::sizes().unwrap();
    assert_eq!(size_of::<pp::Arrays>(), 1496);
    assert_eq!(size_of::<slot::Slot>(), 13136);
    assert_eq!((pp::REQUEST_MAX, pp::GRANT), (960, 19200));
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
    let inplace = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..6 {
        if unsafe { (*p).side_data_elems } == 1 {
            assert_eq!(
                add(
                    s,
                    id,
                    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA
                ),
                OK
            );
        }
        assert_eq!(
            add(
                s,
                id,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_METADATA_UPDATE
            ),
            OK
        );
        assert_eq!(s.counts().packet_properties.counts(), (72, 1, 0));
        unsafe {
            ffmpeg_sys_next::av_packet_side_data_remove(
                (*p).side_data,
                &mut (*p).side_data_elems,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_METADATA_UPDATE,
            )
        };
        assert_eq!(unsafe { (*p).side_data_elems }, 2);
        assert_eq!(s.counts().packet_properties.counts(), (72, 1, 0));
        let count = inplace.clone();
        pp::AFTER_COMMIT.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts().packet_properties;
                assert_eq!(c.counts(), (144, 2, 0));
                let old = c.rows.iter().find(|r| r.ticket.status == 4).unwrap();
                let next = c.rows.iter().find(|r| r.ticket.status == 2).unwrap();
                if old.ticket.pointer == next.ticket.pointer {
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }))
        });
        assert_eq!(
            add(
                s,
                id,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_METADATA_UPDATE
            ),
            OK
        );
        unsafe {
            ffmpeg_sys_next::av_packet_side_data_remove(
                (*p).side_data,
                &mut (*p).side_data_elems,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_METADATA_UPDATE,
            )
        };
    }
    assert!(inplace.load(std::sync::atomic::Ordering::Relaxed) > 0);
    let before = s.counts().packet_properties;
    assert_eq!(before.counts(), (72, 1, 0));
    pp::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().packet_properties.counts(), (72, 1, 0));
            assert_eq!(unsafe { (*p).side_data_elems }, 0);
            assert!(unsafe { (*p).side_data }.is_null());
        }))
    });
    clear(p);
    assert!(s.counts().packet_properties.retired());
    assert_eq!(s.counts().packet_properties.frees, before.frees + 1);
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_PROPERTIES_GROWTH measured_entry24_types40_max960_ledger1496_Slot13136=true actual24_48_72_realloc_and_six_same_size_inplace{}=true old_phase4_successor_phase2_unambiguous=true logical_remove_keeps_original72_until_actual_free=true payloads_unadmitted=true",
        inplace.load(std::sync::atomic::Ordering::Relaxed)
    );
}
#[test]
fn packet_properties_constructor_and_growth_failure() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            pp::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 3 {
            null_array();
            if mode == 2 {
                pp::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        } else {
            pp::REFUSE_COMMIT.with(|v| v.set(true));
        }
        assert_eq!(read(s, id, 64).0, if mode == 3 { POISONED } else { LIMIT });
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(
            s.counts().packet_properties.counts(),
            if mode >= 2 { (24, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(
            s.counts().packet_properties.pending_frees,
            u64::from(mode == 3)
        );
        let c = s.counts();
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    for mode in 0..5 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            pp::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 3 {
            null_array();
            if mode == 2 {
                pp::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        } else if mode == 3 {
            pp::REFUSE_COMMIT.with(|v| v.set(true));
        } else {
            pp::REFUSE_CONSUME.with(|v| v.set(true));
        }
        assert_eq!(
            add(
                s,
                id,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA
            ),
            if mode >= 3 { POISONED } else { LIMIT }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        if mode < 3 {
            assert_eq!(unsafe { (*p).side_data_elems }, 1);
        } else {
            assert!(unsafe { (*p).side_data }.is_null());
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.packet_properties.counts(),
            if matches!(mode, 2 | 3) {
                (48, 1, 1)
            } else if mode == 4 {
                (24, 1, 0)
            } else {
                (0, 0, 0)
            }
        );
        assert_eq!(c.packet_properties.pending_frees, u64::from(mode == 3));
        assert_eq!(c.packet_properties.consumes, u64::from(mode >= 3));
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "PACKET_PROPERTIES_FAILURE actual_initial_and_growth_av_realloc_NULL_preserves_old=true reserve_separate_rollback_native_minus12_priority=true allocated_commit_refusal_frees_destination_retires_old_pending48=true consumed_credit_refusal_frees_destination_sole24=true no_publication_repeat_close_stable=true"
    );
}
#[test]
fn packet_properties_prior_native_null_and_blocked_next_work() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    let _reset = ResetLimit;
    open(&mut m, s, id);
    fetch(s, id);
    let before = s.test_publication(id).unwrap();
    null_array();
    assert_eq!(
        add(
            s,
            id,
            ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA
        ),
        LIMIT
    );
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
    assert_eq!(s.test_publication(id).unwrap(), before);
    pp::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert_eq!(c.packet_properties.counts(), (24, 1, 0));
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
    assert_eq!(
        s.diagnostic(id).unwrap().cleanup.unwrap().message,
        "Packet properties credit invariant"
    );

    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let before = s.test_publication(id).unwrap();
    pp::REFUSE_CREDIT.with(|v| v.set(true));
    clear(p);
    assert_eq!(read(s, id, 64).0, POISONED);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet properties credit invariant"
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
    println!(
        "PACKET_PROPERTIES_PRIORITY actual_growth_NULL_then_final_credit_refusal_keeps_native_minus12=true otherwise_successful_free_refusal_blocks_next_original_data_allocation_with_original_POISONED=true sole24_no_publication_no_second_free=true"
    );
}
#[test]
fn packet_properties_move_cow_and_retired_parent() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let original = s.counts().packet_properties;
    let clone = clone_packet(p);
    assert_eq!(s.counts().packet_properties, original);
    assert_eq!(
        s.serial(id, |_, st| st
            .decoder
            .as_mut()
            .unwrap()
            .owned_packet_cow()
            .map(|_| OK)),
        OK
    );
    drop(clone);
    assert_eq!(s.counts().packet_properties, original);
    let mut held = ffmpeg_next::Packet::empty();
    unsafe { ffmpeg_sys_next::av_packet_move_ref(held.as_mut_ptr(), p) };
    let oldn = s.counts().packet.current_nonce;
    retire_parent(s, id);
    assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
    assert_eq!(s.counts().format.bytes, 0);
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(0)),
        OK
    );
    let now = s.counts();
    assert_ne!(now.packet.current_nonce, oldn);
    let current: Vec<_> = now
        .packet_properties
        .rows
        .iter()
        .filter(|r| r.nonce == now.packet.current_nonce)
        .copied()
        .collect();
    drop(held);
    let after = s.counts();
    assert_eq!(
        after
            .packet_properties
            .rows
            .iter()
            .filter(|r| r.nonce == now.packet.current_nonce)
            .copied()
            .collect::<Vec<_>>(),
        current
    );
    assert!(after.packet_properties.nonce_retired(oldn));
    assert_eq!(s.close(id), OK);
    assert!(s.counts().packet_properties.retired());
    println!(
        "PACKET_PROPERTIES_LIFETIME original_table_survives_packet_move_COW_and_format_parent_retirement=true property_only_deep_copy_array_not_charged=true old_lineage_final_free_does_not_mutate_successor_rows=true"
    );
}
#[test]
fn packet_properties_old_seek_refusal_and_native_shape_guard() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let before = s.test_publication(id).unwrap();
    let n = s.counts().packet.current_nonce;
    pp::REFUSE_CREDIT_NONCE.with(|v| v.set(n));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet properties credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
    let c = s.counts();
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    clear(p);
    let before = s.test_publication(id).unwrap();
    let table = s.counts().packet_properties;
    assert_eq!(
        s.serial(id, |_, _| {
            unsafe {
                (*p).side_data_elems = 41;
                let code = ffmpeg_sys_next::av_packet_add_side_data(
                    p,
                    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                    std::ptr::null_mut(),
                    0,
                );
                (*p).side_data_elems = 0;
                assert!(code < 0);
            }
            Err(s.counts().packet.primary.unwrap())
        }),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.counts().packet_properties, table);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet properties shape invariant"
    );
    assert_eq!(s.close(id), POISONED);
    println!(
        "PACKET_PROPERTIES_FENCE old_array_retirement_after_candidate_construction_before_publication_POISONED_sole24=true actual_native_invalid_count_guard_before_array_lookup_no_allocation_or_publication=true"
    );
}
fn fake() -> (backing::Owner, u64, usize) {
    let o = backing::Owner::fresh_test();
    let n = 1;
    let parent = 0x2000;
    {
        let mut c = o.ledger.0.lock().unwrap();
        c.packet.current_nonce = n;
        c.packet.rows[0].nonce = n;
        c.packet.rows[0].parent = parent;
        c.packet.rows[0].phase = 1;
        c.packet.rows[0].refs[0] = opus_pool::Ticket::reserve(64);
        c.packet.rows[0].refs[0].status = 2;
        c.packet.rows[0].refs[0].counts.pending = 0;
    }
    (o, n, parent)
}
#[test]
fn packet_properties_stale_panic_and_grant() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let c = s.counts();
    let n = c.packet.current_nonce;
    let parent = c.packet.rows.iter().find(|r| r.nonce == n).unwrap().parent;
    let o = s.owner(id);
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(0)),
        OK
    );
    let before = s.counts();
    for action in [2, 3, 4, 5, 6, 7, 8, 9, 263, 99] {
        assert_eq!(
            unsafe { pp::event(raw, id, n, parent, action, 0, 24) },
            POISONED
        );
        assert_eq!(s.counts(), before);
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for epoch in [false, true] {
        for panic in [false, true] {
            let (o, n, parent) = fake();
            {
                let mut c = o.ledger.0.lock().unwrap();
                c.packet_properties.rows[0] = pp::Row {
                    ticket: opus_pool::Ticket::reserve(24),
                    nonce: n,
                    parent,
                };
                let t = &mut c.packet_properties.rows[0].ticket;
                t.status = 2;
                t.pointer = 0x1000;
                t.counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            pp::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    let mut c = o.ledger.0.lock().unwrap();
                    if epoch {
                        c.generation += 1;
                    } else {
                        c.packet.current_nonce = 2;
                    }
                    *copy.lock().unwrap() = Some(*c);
                    drop(c);
                    if panic {
                        panic!("stale Packet array after free");
                    }
                }))
            });
            assert_eq!(
                unsafe {
                    pp::event(
                        (o.ledger as *const backing::Ledger).cast_mut().cast(),
                        o.generation,
                        n,
                        parent,
                        6,
                        0x1000,
                        24,
                    )
                },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
    let (o, n, parent) = fake();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for j in 0..9 {
        assert_eq!(
            unsafe { pp::event(raw, o.generation, n, parent, 2, 0, 24) },
            0
        );
        assert_eq!(
            unsafe { pp::event(raw, o.generation, n, parent, 3, 0x1000 + j * 0x100, 24) },
            0
        );
    }
    let before = o.ledger.counts().packet_properties;
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 2, 0, 24) },
        LIMIT
    );
    assert_eq!(o.ledger.counts().packet_properties, before);
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 2, 0x1000, 960) },
        0
    );
    assert_eq!(o.ledger.counts().packet_properties.counts(), (1176, 10, 1));
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 3, 0x9000, 960) },
        0
    );
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 7, 0x1000, 24) },
        0
    );
    assert_eq!(o.ledger.counts().packet_properties.counts(), (1152, 9, 0));
    for phase in [0, 1, 2] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        if phase == 2 {
            fetch(s, id);
            pp::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| panic!("Packet array cleanup panic")))
            });
            assert_eq!(s.close(id), POISONED);
            assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
            assert!(s.counts().packet.primary.is_none());
        } else {
            let h = Box::new(|| panic!("Packet array work panic"));
            if phase == 0 {
                pp::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some(h));
            } else {
                pp::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some(h));
            }
            let before = s.test_publication(id).unwrap();
            assert_eq!(read(s, id, 64).0, POISONED);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(s.close(id), POISONED);
            assert_eq!(
                s.counts().packet_properties.counts(),
                (24, 1, usize::from(phase == 0))
            );
            assert_eq!(
                s.counts().packet_properties.pending_frees,
                u64::from(phase == 1)
            );
        }
    }
    println!(
        "PACKET_PROPERTIES_STALE actual_successor_usable=true generation_nonce_posthook_panic_no_successor_mutation=true callback_quota9_stable_plus_moving1_max960=true matching_reserve_commit_primary_postreturn_cleanup_panic_retained=true native_concurrency_unclaimed=true"
    );
}

#[test]
fn packet_properties_full_and_seek_pcm() {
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
        "PACKET_PROPERTIES_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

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
use packet_skip as ps;
fn copy(s: &'static slot::Slot, id: u64, q: &mut ffmpeg_next::Packet) -> u32 {
    s.serial(id, |_, st| unsafe {
        st.decoder
            .as_mut()
            .unwrap()
            .packet_ref_control(q.as_mut_ptr())
            .map(|_| OK)
    })
}
fn clear(p: *mut ffmpeg_sys_next::AVPacket) {
    unsafe { ffmpeg_sys_next::av_packet_free_side_data(p) }
}
fn sd(p: *const ffmpeg_sys_next::AVPacket) -> (*mut u8, usize) {
    let mut len = 0;
    let data = unsafe {
        ffmpeg_sys_next::av_packet_get_side_data(
            p,
            ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
            &mut len,
        )
    };
    assert!(!data.is_null());
    (data, len)
}
fn null_payload() {
    ps::BEFORE_ALLOC
        .with(|h| *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })));
    ps::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
        }))
    });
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
#[test]
fn packet_copies_actual_prebuffer_nested_shortened_and_final_lifetime() {
    pp::sizes().unwrap();
    ps::sizes().unwrap();
    assert_eq!(
        (
            size_of::<pp::Arrays>(),
            size_of::<ps::Payloads>(),
            size_of::<slot::Slot>()
        ),
        (1792, 1648, 13584)
    );
    assert_eq!((pp::GRANT, ps::GRANT), (23040, 1628));
    for len in [0, 4, 10] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        assert_eq!(
            unsafe {
                ffmpeg_sys_next::av_packet_shrink_side_data(
                    p,
                    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                    len,
                )
            },
            0
        );
        let mut q = ffmpeg_next::Packet::empty();
        let dst = q.as_mut_ptr() as usize;
        packet_payload::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((
                18,
                Box::new(move || {
                    assert!(unsafe { (*(dst as *mut ffmpeg_sys_next::AVPacket)).buf }.is_null());
                    assert_eq!(s.counts().packet_properties.counts(), (48, 2, 0));
                    assert_eq!(s.counts().packet_skip.counts(), (74 + len + 64, 2, 0));
                }),
            ))
        });
        assert_eq!(copy(s, id, &mut q), OK);
        let (d, size) = sd(q.as_ptr());
        let (src, _) = sd(p);
        assert_eq!(size, len);
        assert_ne!(d, src);
        assert_eq!(unsafe { std::slice::from_raw_parts(d, len) }, unsafe {
            std::slice::from_raw_parts(src, len)
        });
        assert!(
            unsafe { std::slice::from_raw_parts(d.add(len), 64) }
                .iter()
                .all(|x| *x == 0)
        );
        let nested = clone_packet(q.as_ptr());
        assert_eq!(s.counts().packet_skip.counts(), (74 + 2 * (len + 64), 3, 0));
        drop(q);
        clear(p);
        assert_eq!(s.counts().packet_skip.counts(), (len + 64, 1, 0));
        assert_eq!(s.counts().packet_properties.counts(), (24, 1, 0));
        drop(nested);
        assert!(s.counts().packet_skip.retired());
        assert!(s.counts().packet_properties.retired());
        assert_eq!(s.close(id), OK);
    }
    println!(
        "PACKET_COPIES_LIFETIME actual_arrays_and_payload_before_destination_buf_reference=true distinct_deep_copy_and_zero_padding=true original74_copied64_68_74_and_nested_copy=true original_first_retirement_then_final_copy_credit=true ledger1792_1648_Slot13584_grant23040_plus1628=true"
    );
}
#[test]
fn packet_copies_payload_failure_preserves_original_and_publication() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let original = sd(p);
        let before = s.test_publication(id).unwrap();
        let mut q = ffmpeg_next::Packet::empty();
        if mode == 0 {
            ps::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 3 {
            null_payload();
            if mode == 2 {
                ps::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        } else {
            ps::REFUSE_COMMIT.with(|v| v.set(true));
        }
        assert_eq!(
            copy(s, id, &mut q),
            if mode == 3 { POISONED } else { LIMIT }
        );
        assert_eq!(sd(p), original);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert!(unsafe { (*q.as_ptr()).buf }.is_null());
        assert!(unsafe { (*q.as_ptr()).side_data }.is_null());
        drop(q);
        if matches!(mode, 1 | 2) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.packet_skip.counts(),
            if mode >= 2 { (74, 1, 1) } else { (0, 0, 0) }
        );
        let _ = s.close(id);
        assert_eq!(s.counts(), c);
    }
    println!(
        "PACKET_COPIES_PAYLOAD reserve_vs_real_malloc_NULL=true rollback_native_minus12_primary=true allocated_commit_free_pending74=true original_source_and_position_revision_unchanged_destination_empty_no_second_free=true"
    );
}
#[test]
fn packet_copies_array_failure_and_growth_cleanup() {
    for mode in 0..5 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let original = sd(p);
        let before = s.test_publication(id).unwrap();
        let mut q = ffmpeg_next::Packet::empty();
        if mode == 0 {
            pp::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 4 {
            null_array();
            if mode == 2 {
                pp::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
            if mode == 3 {
                ps::REFUSE_CREDIT.with(|v| v.set(true));
            }
        } else {
            pp::REFUSE_COMMIT.with(|v| v.set(true));
        }
        assert_eq!(
            copy(s, id, &mut q),
            if mode == 4 { POISONED } else { LIMIT }
        );
        assert_eq!(sd(p), original);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert!(unsafe { (*q.as_ptr()).side_data }.is_null());
        drop(q);
        if matches!(mode, 1 | 2 | 3) {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        let _ = s.close(id);
        assert_eq!(
            s.counts().packet_properties.counts(),
            if matches!(mode, 2 | 4) {
                (24, 1, 1)
            } else {
                (0, 0, 0)
            }
        );
        assert_eq!(
            s.counts().packet_skip.counts(),
            if mode == 3 { (74, 1, 0) } else { (0, 0, 0) }
        );
        let c = s.counts();
        let _ = s.close(id);
        assert_eq!(s.counts(), c);
    }
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    assert_eq!(
        s.serial(id, |_, st| unsafe {
            st.decoder
                .as_mut()
                .unwrap()
                .packet_property_control(
                    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA,
                    1,
                )
                .map(|_| OK)
        }),
        OK
    );
    let before = s.test_publication(id).unwrap();
    pp::AFTER_COMMIT
        .with(|h| *h.borrow_mut() = Some(Box::new(|| pp::REFUSE_COMMIT.with(|v| v.set(true)))));
    let mut q = ffmpeg_next::Packet::empty();
    assert_eq!(copy(s, id, &mut q), POISONED);
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert!(unsafe { (*q.as_ptr()).side_data }.is_null());
    drop(q);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_properties.counts(), (48, 1, 1));
    assert!(s.counts().packet_skip.retired());
    println!(
        "PACKET_COPIES_ARRAY actual_initial_realloc_NULL_after_payload_commit_frees_copy_native_minus12_priority_with_refused_cleanup=true rollback_commit_pending24=true second_entry_growth_commit_failure_frees_copied_skip_pins48=true no_publication_second_free=true"
    );
}
#[test]
fn packet_copies_late_reference_null_and_cleanup_priority() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        fetch(s, id);
        let before = s.test_publication(id).unwrap();
        packet_payload::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some((
                18,
                Box::new(move || {
                    assert_eq!(s.counts().packet_properties.counts(), (48, 2, 0));
                    assert_eq!(s.counts().packet_skip.counts(), (148, 2, 0));
                    unsafe { ffmpeg_sys_next::av_max_alloc(1) }
                }),
            ))
        });
        packet_payload::AFTER_NULL.with(|h| {
            *h.borrow_mut() = Some((
                18,
                Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
            ))
        });
        if mode == 1 {
            ps::REFUSE_CREDIT.with(|v| v.set(true));
        } else if mode == 2 {
            pp::REFUSE_CREDIT.with(|v| v.set(true));
        } else if mode == 3 {
            packet_payload::REFUSE_ROLLBACK.with(|v| v.set(18));
        }
        let mut q = ffmpeg_next::Packet::empty();
        assert_eq!(copy(s, id, &mut q), LIMIT);
        assert!(unsafe { (*q.as_ptr()).buf }.is_null());
        assert!(unsafe { (*q.as_ptr()).side_data }.is_null());
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        drop(q);
        assert_eq!(s.close(id), if mode == 0 { OK } else { POISONED });
        assert_eq!(
            s.counts().packet_skip.counts(),
            if mode == 1 { (74, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(
            s.counts().packet_properties.counts(),
            if mode == 2 { (24, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(
            s.counts().packet.counts(18),
            if mode == 3 { (64, 1, 1) } else { (0, 0, 0) }
        );
        let c = s.counts();
        let _ = s.close(id);
        assert_eq!(s.counts(), c);
    }
    println!(
        "PACKET_COPIES_REFERENCE actual_ref_malloc_NULL_after_both_property_owners_committed_before_buf_publication=true explicit_source_cleanup_native_minus12_primary=true refused_cleanup_sole74_or24_or_ref_pending64=true no_second_free=true"
    );
}
#[test]
fn packet_copies_retired_parent_move_cow_and_nested_ancestry() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let mut q = ffmpeg_next::Packet::empty();
    assert_eq!(copy(s, id, &mut q), OK);
    clear(p);
    assert_eq!(
        unsafe { ffmpeg_sys_next::av_packet_make_writable(q.as_mut_ptr()) },
        0
    );
    let n = s.counts().packet.current_nonce;
    retire_parent(s, id);
    let nested = clone_packet(q.as_ptr());
    drop(q);
    assert_eq!(s.counts().format.bytes, 0);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(0)),
        OK
    );
    let now = s.counts();
    let sr: Vec<_> = now
        .packet_skip
        .rows
        .iter()
        .filter(|r| r.nonce == now.packet.current_nonce)
        .copied()
        .collect();
    let ar: Vec<_> = now
        .packet_properties
        .rows
        .iter()
        .filter(|r| r.nonce == now.packet.current_nonce)
        .copied()
        .collect();
    drop(nested);
    let c = s.counts();
    assert!(c.packet_skip.nonce_retired(n));
    assert!(c.packet_properties.nonce_retired(n));
    assert_eq!(
        c.packet_skip
            .rows
            .iter()
            .filter(|r| r.nonce == now.packet.current_nonce)
            .copied()
            .collect::<Vec<_>>(),
        sr
    );
    assert_eq!(
        c.packet_properties
            .rows
            .iter()
            .filter(|r| r.nonce == now.packet.current_nonce)
            .copied()
            .collect::<Vec<_>>(),
        ar
    );
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_COPIES_ANCESTRY actual_copy_COW_and_late_nested_ref_after_format_retirement=true old_copy_final_free_preserves_new_lineage=true"
    );
}
#[test]
fn packet_copies_standalone_unbound_compatibility_and_shape_guard() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let before = s.counts();
    let mut q = ffmpeg_next::Packet::empty();
    assert_eq!(
        unsafe { ffmpeg_sys_next::av_packet_copy_props(q.as_mut_ptr(), p) },
        0
    );
    assert!(unsafe { (*q.as_ptr()).buf }.is_null());
    assert_eq!(s.counts().packet_properties.counts(), (48,2,0));
    assert_eq!(s.counts().packet_skip.counts(), (148,2,0));
    let r = clone_packet(q.as_ptr());
    drop(r);
    drop(q);
    assert_eq!(s.counts().packet_properties.counts(),before.packet_properties.counts());
    assert_eq!(s.counts().packet_skip.counts(),before.packet_skip.counts());
    let before = s.counts(); // Completed admitted copy changed lifetime counters.
    let pub_before = s.test_publication(id).unwrap();
    let mut q = ffmpeg_next::Packet::empty();
    let code = s.serial(id, |_, st| {
        let elems = unsafe { (*p).side_data_elems };
        unsafe {
            (*p).side_data_elems = 2;
        }
        let result = unsafe {
            st.decoder
                .as_mut()
                .unwrap()
                .packet_ref_control(q.as_mut_ptr())
        };
        unsafe {
            (*p).side_data_elems = elems;
        }
        result.map(|_| OK)
    });
    assert_eq!(code, POISONED);
    assert_eq!(s.test_publication(id).unwrap(), pub_before);
    assert_eq!(s.counts().packet_properties, before.packet_properties);
    assert_eq!(s.counts().packet_skip, before.packet_skip);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet properties shape invariant"
    );
    drop(q);
    assert_eq!(s.close(id), POISONED);
    println!(
        "PACKET_COPIES_COMPAT selected_source_standalone_copy_now_admitted_property_only_source_ref_remains_unadmitted=true exact_source_array_capacity_guard_before_copy_no_allocation_or_publication=true"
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
fn packet_copies_scalar_overlap_stale_and_actual_copy_panics() {
    let (o, n, parent) = fake();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for j in 0..10 {
        assert_eq!(
            unsafe { pp::event(raw, o.generation, n, parent, 2, 0, 24) },
            0
        );
        assert_eq!(
            unsafe { pp::event(raw, o.generation, n, parent, 3, 0x1000 + j * 0x100, 24) },
            0
        );
    }
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 12, 0, 24) },
        0
    );
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 3, 0x8000, 24) },
        0
    );
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 12, 0x8000, 960) },
        0
    );
    assert_eq!(o.ledger.counts().packet_properties.counts(), (1224, 12, 1));
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 3, 0x9000, 960) },
        0
    );
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 7, 0x8000, 24) },
        0
    );
    assert_eq!(o.ledger.counts().packet_properties.counts(), (1200, 11, 0));
    assert_eq!(
        unsafe { pp::event(raw, o.generation, n, parent, 12, 0, 24) },
        LIMIT
    );
    let (o, n, parent) = fake();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for j in 0..10 {
        assert_eq!(
            unsafe { ps::event(raw, o.generation, n, parent, 2, 0, 74) },
            0
        );
        assert_eq!(
            unsafe { ps::event(raw, o.generation, n, parent, 3, 0x1000 + j * 0x100, 74) },
            0
        );
    }
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 12, 0, 64) },
        0
    );
    assert_eq!(o.ledger.counts().packet_skip.counts(), (804, 11, 1));
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 3, 0x9000, 64) },
        0
    );
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 6, 0x1000, 74) },
        0
    );
    assert_eq!(o.ledger.counts().packet_skip.counts(), (730, 10, 0));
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
    for a in [2, 3, 4, 5, 6, 8, 10, 12] {
        assert_eq!(unsafe { ps::event(raw, id, n, parent, a, 0, 64) }, POISONED);
        assert_eq!(unsafe { pp::event(raw, id, n, parent, a, 0, 24) }, POISONED);
        assert_eq!(s.counts(), before);
    }
    assert_eq!(s.close(id), OK);
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let before = s.test_publication(id).unwrap();
        let h = Box::new(|| panic!("copied property work panic"));
        match mode {
            0 => ps::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some(h)),
            1 => ps::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some(h)),
            2 => pp::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some(h)),
            _ => pp::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some(h)),
        }
        let mut q = ffmpeg_next::Packet::empty();
        assert_eq!(copy(s, id, &mut q), POISONED);
        assert_eq!(s.test_publication(id).unwrap(), before);
        drop(q);
        assert_eq!(s.close(id), POISONED);
        if mode < 2 {
            assert_eq!(
                s.counts().packet_skip.counts(),
                (74, 1, usize::from(mode == 0))
            );
        } else {
            assert_eq!(
                s.counts().packet_properties.counts(),
                (24, 1, usize::from(mode == 2))
            );
        }
    }
    println!(
        "PACKET_COPIES_QUOTA scalar10_stable_plus_copy1_plus_array_realloc1=true payload10_plus_copy1_request64_74=true native_max_pressure_not_claimed=true stale_copy_action_no_successor_mutation=true actual_copy_reserve_commit_panics_original_unchanged_conservative_charge=true"
    );
}

#[test]
fn packet_copies_full_and_seek_pcm() {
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
        "PACKET_COPIES_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

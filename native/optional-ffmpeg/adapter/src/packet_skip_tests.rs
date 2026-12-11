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

use packet_skip as ps;
fn replace(s: &'static slot::Slot, id: u64) -> u32 {
    s.serial(id, |_, st| unsafe {
        st.decoder
            .as_mut()
            .unwrap()
            .packet_property_control(
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                10,
            )
            .map(|_| OK)
    })
}
fn clear(p: *mut ffmpeg_sys_next::AVPacket) {
    unsafe { ffmpeg_sys_next::av_packet_free_side_data(p) }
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
fn data(p: *mut ffmpeg_sys_next::AVPacket) -> *mut u8 {
    let mut size = 0;
    let d = unsafe {
        ffmpeg_sys_next::av_packet_get_side_data(
            p,
            ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
            &mut size,
        )
    };
    assert_eq!(size, 10);
    assert!(!d.is_null());
    d
}
#[test]
fn packet_skip_actual_request_replace_shrink_and_final_free() {
    ps::sizes().unwrap();
    assert_eq!(
        (
            size_of::<ps::Payloads>(),
            size_of::<slot::Slot>(),
            ps::GRANT
        ),
        (1496, 13136, 1480)
    );
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let original = data(p);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    assert!(
        unsafe { std::slice::from_raw_parts(original.add(10), 64) }
            .iter()
            .all(|x| *x == 0)
    );
    let frees = s.counts().packet_skip.frees;
    ps::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().packet_skip.counts(), (148, 2, 1))
        }))
    });
    ps::AFTER_COMMIT.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().packet_skip.counts(), (148, 2, 0))
        }))
    });
    assert_eq!(replace(s, id), OK);
    assert_ne!(data(p), original);
    assert_eq!(s.counts().packet_skip.frees, frees + 1);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    assert_eq!(
        unsafe {
            ffmpeg_sys_next::av_packet_shrink_side_data(
                p,
                ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                4,
            )
        },
        0
    );
    ps::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0))
        }))
    });
    clear(p);
    assert!(s.counts().packet_skip.retired());
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_SKIP_LIFETIME request10_padding64_zeroed=true replacement_precharge148_actual_old_free_then_credit=true logical_shrink4_keeps_original74=true final_free_precredit74=true"
    );
}
#[test]
fn packet_skip_real_null_reserve_commit_and_rollback() {
    for replacement in [false, true] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            let _reset = ResetLimit;
            open(&mut m, s, id);
            let p = if replacement {
                fetch(s, id);
                Some(packet(s, id))
            } else {
                None
            };
            let old = p.map(data);
            let before = s.test_publication(id).unwrap();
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
            let status = if replacement {
                replace(s, id)
            } else {
                read(s, id, 64).0
            };
            assert_eq!(status, if mode == 3 { POISONED } else { LIMIT });
            assert_eq!(s.test_publication(id).unwrap(), before);
            if let Some(p) = p {
                assert_eq!(data(p), old.unwrap());
            }
            if matches!(mode, 1 | 2) {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.packet_skip.counts(),
                if mode >= 2 { (74, 1, 1) } else { (0, 0, 0) }
            );
            assert_eq!(c.packet_skip.pending_frees, u64::from(mode == 3));
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    println!(
        "PACKET_SKIP_FAILURE initial_and_replacement_real_av_mallocz_NULL_preserve_old=true reserve_vs_NULL_separate_native_minus12_priority=true commit_free_pending74_rollback_pending74=true no_publication_no_second_free=true"
    );
}
#[test]
fn packet_skip_array_failures_and_prior_native_error() {
    for mode in 0..3 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if mode < 2 {
            packet_properties::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
            });
            packet_properties::AFTER_NULL.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe {
                    ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
                }))
            });
        } else {
            packet_properties::REFUSE_COMMIT.with(|v| v.set(true));
        }
        if mode == 1 {
            ps::REFUSE_CREDIT.with(|v| v.set(true));
        }
        assert_eq!(read(s, id, 64).0, if mode == 2 { POISONED } else { LIMIT });
        assert_eq!(s.test_publication(id).unwrap(), before);
        if mode < 2 {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode == 0 { OK } else { POISONED });
        assert_eq!(
            s.counts().packet_skip.counts(),
            if mode == 1 { (74, 1, 0) } else { (0, 0, 0) }
        );
        if mode == 1 {
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            assert_eq!(
                s.diagnostic(id).unwrap().cleanup.unwrap().message,
                "Packet skip credit invariant"
            );
        }
        let c = s.counts();
        let _ = s.close(id);
        assert_eq!(s.counts(), c);
    }
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    packet_properties::REFUSE_COMMIT.with(|v| v.set(true));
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
        POISONED
    );
    assert!(unsafe { (*p).side_data }.is_null());
    assert!(s.counts().packet_skip.retired());
    assert_eq!(s.close(id), POISONED);
    println!(
        "PACKET_SKIP_ARRAY actual_array_NULL_after_payload_commit_free_and_native_minus12_primary_with_credit_refusal=true allocated_array_commit_refusal_frees_original_skip_backing=true"
    );
}
#[test]
fn packet_skip_refused_replacement_and_seek_publication() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let old = data(p);
    let before = s.test_publication(id).unwrap();
    ps::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(replace(s, id), POISONED);
    assert_ne!(data(p), old);
    assert_eq!(s.counts().packet_skip.counts(), (148, 2, 0));
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet skip credit invariant"
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    let c = s.counts();
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let before = s.test_publication(id).unwrap();
    let n = s.counts().packet.current_nonce;
    ps::REFUSE_CREDIT_NONCE.with(|v| v.set(n));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet skip credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    println!(
        "PACKET_SKIP_FENCE replacement_transfers_new_owner_before_failure_no_double_free=true old_credit_refusal_original_POISONED=true seek_candidate_cleanup_no_position_revision_publication_sole74=true"
    );
}
#[test]
fn packet_skip_move_cow_copy_and_parent_retirement() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let original = s.counts().packet_skip;
    let clone = clone_packet(p);
    assert_eq!(s.counts().packet_skip, original);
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
    assert_eq!(s.counts().packet_skip, original);
    let mut held = ffmpeg_next::Packet::empty();
    unsafe { ffmpeg_sys_next::av_packet_move_ref(held.as_mut_ptr(), p) };
    let n = s.counts().packet.current_nonce;
    retire_parent(s, id);
    assert_eq!(s.counts().packet_skip.counts(), (74, 1, 0));
    assert_eq!(s.counts().format.bytes, 0);
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(0)),
        OK
    );
    let now = s.counts();
    let successor: Vec<_> = now
        .packet_skip
        .rows
        .iter()
        .filter(|r| r.nonce == now.packet.current_nonce)
        .copied()
        .collect();
    drop(held);
    let after = s.counts();
    assert_eq!(
        after
            .packet_skip
            .rows
            .iter()
            .filter(|r| r.nonce == now.packet.current_nonce)
            .copied()
            .collect::<Vec<_>>(),
        successor
    );
    assert!(after.packet_skip.nonce_retired(n));
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_SKIP_ANCESTRY actual_move_COW_and_retired_format_survive=true copied_payload_not_charged=true late_old_free_preserves_successor=true"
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
fn packet_skip_stale_panic_and_grant() {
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
    for a in [2, 3, 4, 5, 6, 8, 10, 99] {
        assert_eq!(unsafe { ps::event(raw, id, n, parent, a, 0, 74) }, POISONED);
        assert_eq!(s.counts(), before);
    }
    assert_eq!(s.close(id), OK);
    for epoch in [false, true] {
        for panic in [false, true] {
            let (o, n, parent) = fake();
            {
                let mut c = o.ledger.0.lock().unwrap();
                c.packet_skip.rows[0] = ps::Row {
                    ticket: opus_pool::Ticket::reserve(74),
                    nonce: n,
                    parent,
                };
                let t = &mut c.packet_skip.rows[0].ticket;
                t.status = 2;
                t.pointer = 0x1000;
                t.counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            ps::AFTER_FREE.with(|h| {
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
                        panic!("stale skip credit");
                    }
                }))
            });
            assert_eq!(
                unsafe {
                    ps::event(
                        (o.ledger as *const backing::Ledger).cast_mut().cast(),
                        o.generation,
                        n,
                        parent,
                        6,
                        0x1000,
                        74,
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
            unsafe { ps::event(raw, o.generation, n, parent, 2, 0, 74) },
            0
        );
        assert_eq!(
            unsafe { ps::event(raw, o.generation, n, parent, 3, 0x1000 + j * 0x100, 74) },
            0
        );
    }
    let before = o.ledger.counts().packet_skip;
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 2, 0, 74) },
        LIMIT
    );
    assert_eq!(o.ledger.counts().packet_skip, before);
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 2, 0x1000, 74) },
        0
    );
    assert_eq!(o.ledger.counts().packet_skip.counts(), (740, 10, 1));
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 3, 0x9000, 74) },
        0
    );
    assert_eq!(
        unsafe { ps::event(raw, o.generation, n, parent, 6, 0x1000, 74) },
        0
    );
    assert_eq!(o.ledger.counts().packet_skip.counts(), (666, 9, 0));
    for phase in [0, 1, 2] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if phase == 2 {
            fetch(s, id);
            ps::AFTER_FREE
                .with(|h| *h.borrow_mut() = Some(Box::new(|| panic!("skip cleanup panic"))));
            assert_eq!(s.close(id), POISONED);
            assert!(s.counts().packet.primary.is_none());
        } else {
            let h = Box::new(|| panic!("skip work panic"));
            if phase == 0 {
                ps::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some(h));
            } else {
                ps::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some(h));
            }
            assert_eq!(read(s, id, 64).0, POISONED);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(s.close(id), POISONED);
        }
        assert_eq!(
            s.counts().packet_skip.counts(),
            (74, 1, usize::from(phase == 0))
        );
    }
    println!(
        "PACKET_SKIP_STALE actual_old_generation_and_nonce_refuse=true posthook_stale_panic_no_successor_mutation=true scalar9_stable_plus_replacement1_request74=true matching_work_vs_cleanup_panics_conservative=true native_concurrency_unclaimed=true"
    );
}

#[test]
fn packet_skip_full_and_seek_pcm() {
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
        "PACKET_SKIP_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

#[test]
fn packet_skip_native_shape_guard_and_ownerless_boundary() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    clear(p);
    let before = s.test_publication(id).unwrap();
    let c = s.counts().packet_skip;
    assert_eq!(
        s.serial(id, |_, st| {
            unsafe {
                (*p).side_data_elems = 41;
            }
            let result = unsafe {
                st.decoder.as_mut().unwrap().packet_property_control(
                    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                    10,
                )
            };
            unsafe {
                (*p).side_data_elems = 0;
            }
            result.map(|_| OK)
        }),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.counts().packet_skip, c);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Packet properties shape invariant"
    );
    assert_eq!(s.close(id), POISONED);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let c = s.counts().packet_skip;
    unsafe {
        ffmpeg_sys_next::av_packet_side_data_remove(
            (*p).side_data,
            &mut (*p).side_data_elems,
            ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
        )
    };
    assert_eq!(s.counts().packet_skip, c);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet_skip, c);
    let c = s.counts();
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    println!(
        "PACKET_SKIP_BOUNDARY actual_native_shape41_rejected_before_scan_or_reserve_no_publication=true ownerless_generic_removal_unadmitted_conservative74_retention_no_fabricated_credit_or_second_free=true"
    );
}

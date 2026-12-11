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

#[test]
fn ogg_controls_layout_ordinary_nonseekable_root_and_private() {
    oc::sizes().unwrap();
    assert_eq!(size_of::<oc::Controls>(), 288);
    assert_eq!(size_of::<slot::Slot>(), 9448);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(unsafe { (*(*fmt(s, id)).pb).seekable }, 0);
    assert_eq!(s.counts().ogg_controls.counts(23), (40, 1, 0));
    assert_eq!(s.counts().ogg_controls.counts(24), (16, 1, 0));
    assert_eq!(s.counts().ogg_controls.counters[0].creates, 1);
    assert_eq!(s.counts().ogg_controls.counters[1].creates, 1);
    assert_eq!(s.close(id), OK);
    assert!(s.counts().ogg_controls.retired());
    println!(
        "OGG_CONTROLS_LAYOUT actual_root40_private16_singletons=true Controls288_Slot9448=true Ogg_AVIO_seekable_zero=true"
    );
}
#[test]
fn ogg_controls_initial_failures_and_pending_retention() {
    for site in [23, 24] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            assert_eq!(
                s.serial(id, |_, st| {
                    st.source = m.source();
                    Ok(OK)
                }),
                OK
            );
            let before = s.test_publication(id).unwrap();
            let _reset = ResetLimit;
            if mode == 0 {
                oc::REFUSE_RESERVE.with(|v| v.set(site));
            } else if mode == 1 || mode == 2 {
                oc::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
                    ))
                });
                oc::AFTER_NULL.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                    ))
                });
                if mode == 2 {
                    oc::REFUSE_ROLLBACK.with(|v| v.set(site));
                }
            } else {
                oc::REFUSE_COMMIT.with(|v| v.set(site));
                oc::AFTER_PENDING_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            assert_eq!(s.counts().ogg_controls.counts(site).2, 1);
                            assert_eq!(
                                s.counts().ogg_controls.counters[(site - 23) as usize]
                                    .pending_frees,
                                0
                            );
                        }),
                    ))
                });
            }
            assert_eq!(
                md5_root_tests::construct(s, id),
                if mode == 3 { POISONED } else { LIMIT }
            );
            assert_eq!(s.test_publication(id).unwrap(), before);
            if mode == 1 || mode == 2 {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.ogg_controls.counts(site),
                if mode >= 2 {
                    (if site == 23 { 40 } else { 16 }, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!(
                c.ogg_controls.counts(if site == 23 { 24 } else { 23 }),
                (0, 0, 0)
            );
            assert!(c.assembly.retired());
        }
    }
    println!(
        "OGG_CONTROLS_FAILURE actual_root_private_malloc_NULL_reserve_rollback_allocated_commit=true no_publication=true native_ENOMEM_priority=true sole40_or16_pending_pin=true"
    );
}
#[test]
fn ogg_controls_saved_state_shares_private_and_close_once() {
    for restore in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let before = s.counts().ogg_controls;
        assert_eq!(control(s, id, 2), OK);
        assert_eq!(control(s, id, 2), OK);
        assert_eq!(s.counts().ogg_controls, before);
        if restore {
            assert_eq!(control(s, id, 3), OK);
            assert_eq!(control(s, id, 3), OK);
            assert_eq!(s.counts().ogg_controls, before);
        }
        assert_eq!(s.close(id), OK);
        let c = s.counts().ogg_controls;
        assert!(c.retired());
        for v in c.counters[..2].iter() {
            assert_eq!((v.creates, v.frees, v.pending_frees), (1, 1, 0));
        }
    }
    println!(
        "OGG_CONTROLS_SAVED actual_two_saved_states_share_original_private_pointer_ticket=true restore_no_new_private_charge=true normal_or_saved_close_free_once=true"
    );
}
#[test]
fn ogg_controls_actual_final_free_credit_and_duplicate_close() {
    for site in [23, 24] {
        for fail in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            let bytes = if site == 23 { 40 } else { 16 };
            if fail {
                oc::REFUSE_CREDIT.with(|v| v.set(site));
            }
            oc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert_eq!(c.ogg_controls.counts(site), (bytes, 1, 0));
                        assert_eq!(c.format.bytes, 632);
                        if site == 23 {
                            assert_eq!(c.ogg_controls.counts(24), (0, 0, 0));
                        } else {
                            assert_eq!(c.ogg_controls.counts(23), (40, 1, 0));
                        }
                    }),
                ))
            });
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.ogg_controls.counts(site),
                if fail { (bytes, 1, 0) } else { (0, 0, 0) }
            );
            assert_eq!(
                c.ogg_controls.counts(if site == 23 { 24 } else { 23 }),
                (0, 0, 0)
            );
            assert!(c.assembly.retired());
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    println!(
        "OGG_CONTROLS_FINAL actual_free_then_credit=true sole40_or16_admitted_charge_pin=true original_free_count_once_no_duplicate_close_free=true"
    );
}
#[test]
fn ogg_controls_failed_old_retirement_prevents_seek_replacement() {
    for site in [23, 24] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        assert_eq!(read(s, id, 64).0, OK);
        let before = s.test_publication(id).unwrap();
        let binds = s.counts().packet.bindings;
        oc::REFUSE_CREDIT.with(|v| v.set(site));
        assert_eq!(
            s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.counts().packet.bindings, binds);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            if site == 23 {
                "Ogg root credit invariant"
            } else {
                "Ogg private credit invariant"
            }
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().ogg_controls.counts(site),
            (if site == 23 { 40 } else { 16 }, 1, 0)
        );
        assert!(s.counts().assembly.retired());
    }
    println!(
        "OGG_CONTROLS_SEEK failed_original_credit_POISONED_diagnostic_preserved=true no_replacement_binding_no_position_revision_publication=true sole40_or16_pin=true"
    );
}
#[test]
fn ogg_controls_restore_array_failure_retires_private_but_preserves_root() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(control(s, id, 2), OK);
    let _reset = ResetLimit;
    ogg_assembly::AFTER_FREE
        .with(|h| *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })));
    assert_eq!(control(s, id, 3), LIMIT);
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
    assert_eq!(s.counts().ogg_controls.counts(24), (0, 0, 0));
    assert_eq!(s.counts().ogg_controls.counts(23), (40, 1, 0));
    assert_eq!(s.counts().ogg_controls.counters[1].frees, 1);
    assert_eq!(s.close(id), OK);
    assert!(s.counts().ogg_controls.retired());
    println!(
        "OGG_CONTROLS_RESTORE actual_av_reallocp_array_failure_private_free_once_root_survives_until_actual_final_free=true"
    );
}
#[test]
fn ogg_controls_unknown_query_stale_identity_and_panic_guards() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let old = s.counts().packet.current_nonce;
    let parent = s
        .counts()
        .packet
        .rows
        .iter()
        .find(|r| r.nonce == old)
        .unwrap()
        .parent;
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let o = owner.unwrap();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    let before = s.counts();
    for site in [23, 24] {
        assert_eq!(
            unsafe {
                oc::event(
                    raw,
                    id,
                    old,
                    parent,
                    site,
                    8,
                    0x1000,
                    if site == 23 { 40 } else { 16 },
                )
            },
            LIMIT
        );
        assert_eq!(s.counts(), before);
        let row = before.ogg_controls.rows[(site - 23) as usize];
        assert_eq!(
            unsafe {
                oc::event(
                    raw,
                    id,
                    old,
                    parent,
                    site,
                    8,
                    row.ticket.pointer,
                    row.ticket.counts.bytes,
                )
            },
            OK
        );
        assert_eq!(s.counts(), before);
    }
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    for site in [23, 24] {
        for a in [2, 3, 4, 5, 6, 8, 99] {
            assert_eq!(
                unsafe {
                    oc::event(
                        raw,
                        id,
                        old,
                        parent,
                        site,
                        a,
                        0,
                        if site == 23 { 40 } else { 16 },
                    )
                },
                POISONED
            );
            assert_eq!(s.counts(), before);
        }
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for site in [23, 24] {
        for epoch in [false, true] {
            for panic in [false, true] {
                let o = backing::Owner::fresh_test();
                let bytes = if site == 23 { 40 } else { 16 };
                {
                    let mut c = o.ledger.0.lock().unwrap();
                    let row = &mut c.ogg_controls.rows[(site - 23) as usize];
                    row.nonce = 1;
                    row.parent = 0x2000;
                    row.ticket = opus_pool::Ticket::reserve(bytes);
                    row.ticket.status = 2;
                    row.ticket.pointer = 0x1000;
                    row.ticket.counts.pending = 0;
                }
                let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                let copy = expected.clone();
                oc::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
                            let mut c = o.ledger.0.lock().unwrap();
                            if epoch {
                                c.generation += 1;
                            } else {
                                c.ogg_controls.rows[(site - 23) as usize].nonce = 2;
                                c.packet.rows[0].nonce = 2;
                                c.packet.rows[0].parent = 0x2000;
                                c.packet.rows[0].phase = 1;
                                c.packet.current_nonce = 2;
                            }
                            *copy.lock().unwrap() = Some(*c);
                            drop(c);
                            if panic {
                                panic!("stale Ogg control callback panic");
                            }
                        }),
                    ))
                });
                let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
                assert_eq!(
                    unsafe { oc::event(raw, o.generation, 1, 0x2000, site, 6, 0x1000, bytes) },
                    POISONED
                );
                assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
                assert!(!o.ledger.0.is_poisoned());
            }
        }
    }
    for site in [23, 24] {
        for cleanup in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            if cleanup {
                open(&mut m, s, id);
                oc::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((site, Box::new(|| panic!("Ogg control cleanup panic"))))
                });
            } else {
                assert_eq!(
                    s.serial(id, |_, st| {
                        st.source = m.source();
                        Ok(OK)
                    }),
                    OK
                );
                oc::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((site, Box::new(|| panic!("Ogg control reserve panic"))))
                });
                let before = s.test_publication(id).unwrap();
                assert_eq!(md5_root_tests::construct(s, id), POISONED);
                assert_eq!(s.test_publication(id).unwrap(), before);
            }
            assert_eq!(s.close(id), POISONED);
            assert_eq!(
                s.counts().ogg_controls.counts(site),
                (if site == 23 { 40 } else { 16 }, 1, usize::from(!cleanup))
            );
        }
    }
}
#[test]
fn ogg_controls_saved_views_preserve_full_and_seek_pcm() {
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
        "OGG_CONTROLS_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

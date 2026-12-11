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
#[test]
fn ogg_readout_actual_ordinary_layout_and_post_free_order() {
    oc::sizes().unwrap();
    assert_eq!(size_of::<oc::Controls>(), 288);
    assert_eq!(size_of::<slot::Slot>(), 9448);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    oc::AFTER_COMMIT.with(|h| {
        *h.borrow_mut() = Some((
            25,
            Box::new(move || {
                let c = s.counts();
                assert_eq!(c.ogg_controls.counts(25), (24, 1, 0));
                assert_eq!(c.ogg_controls.counters[2].creates, 1);
            }),
        ))
    });
    oc::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some((
            25,
            Box::new(move || {
                let c = s.counts();
                assert_eq!(c.ogg_controls.counts(25), (24, 1, 0));
                assert_eq!(c.ogg_controls.counters[2].frees, 0);
                assert_eq!(c.ogg_controls.counts(23), (40, 1, 0));
                assert_eq!(c.assembly.counts(), (65371, 1, 0));
                assert_eq!(c.format.bytes, 632);
            }),
        ))
    });
    open(&mut m, s, id);
    assert_eq!(unsafe { (*(*fmt(s, id)).pb).seekable }, 0);
    assert_eq!(s.counts().ogg_controls.counts(25), (0, 0, 0));
    assert_eq!(
        (
            s.counts().ogg_controls.counters[2].creates,
            s.counts().ogg_controls.counters[2].frees
        ),
        (1, 1)
    );
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    println!(
        "OGG_READOUT_ORDINARY actual_original_page24_alloc_copy_free_before_credit=true root40_format632_assembly65371_live=true Controls288_Slot9448=true current_seekability0=true"
    );
}
#[test]
fn ogg_readout_initial_failures_actual_NULL_and_pending_commit() {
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
            oc::REFUSE_RESERVE.with(|v| v.set(25));
        } else if mode < 3 {
            oc::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() =
                    Some((25, Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })))
            });
            oc::AFTER_NULL.with(|h| {
                *h.borrow_mut() = Some((
                    25,
                    Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                ))
            });
            if mode == 2 {
                oc::REFUSE_ROLLBACK.with(|v| v.set(25));
            }
        } else {
            oc::REFUSE_COMMIT.with(|v| v.set(25));
            oc::AFTER_PENDING_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    25,
                    Box::new(move || {
                        assert_eq!(s.counts().ogg_controls.counts(25), (24, 1, 1));
                        assert_eq!(s.counts().ogg_controls.counters[2].pending_frees, 0);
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
            c.ogg_controls.counts(25),
            if mode >= 2 { (24, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.ogg_controls.counts(23), (0, 0, 0));
        assert_eq!(c.ogg_controls.counts(24), (0, 0, 0));
        assert!(c.assembly.retired());
        assert_eq!(
            c.ogg_controls.counters[2].pending_frees,
            u64::from(mode == 3)
        );
    }
    println!(
        "OGG_READOUT_FAILURE reserve_real_native_NULL_rollback_allocated_commit=true native_ENOMEM_priority_no_publication=true sole24_pending_pin=true"
    );
}
#[test]
fn ogg_readout_initial_credit_refusal_abandons_candidate_once() {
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
    oc::REFUSE_CREDIT.with(|v| v.set(25));
    assert_eq!(md5_root_tests::construct(s, id), POISONED);
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Ogg readout credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert_eq!(c.ogg_controls.counts(25), (24, 1, 0));
    assert_eq!(c.ogg_controls.counters[2].frees, 1);
    assert!(c.assembly.retired());
    assert_eq!(c.ogg_controls.counts(23), (0, 0, 0));
    assert_eq!(c.ogg_controls.counts(24), (0, 0, 0));
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    println!(
        "OGG_READOUT_CREDIT actual_free_refused_credit_POISONED=true unchanged_position_revision_no_candidate_publication=true sole24_live_charge_original_free_once=true"
    );
}
#[test]
fn ogg_readout_native_zero_maximum_and_oversize_grant() {
    for bytes in [0, 65025, 65026] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let p = fmt(s, id);
        let before = s.test_publication(id).unwrap();
        let c = s.counts().ogg_controls.counters[2];
        let status = unsafe { kp_ogg_readout_control_v1(p, bytes) };
        assert_eq!(status, if bytes > 65025 { -12 } else { 0 });
        let v = s.counts().ogg_controls;
        assert_eq!(v.counts(25), (0, 0, 0));
        assert_eq!(v.counters[2].creates, c.creates + u64::from(bytes <= 65025));
        assert_eq!(v.counters[2].frees, c.frees + u64::from(bytes <= 65025));
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "OGG_READOUT_BOUND actual_native_zero_and65025_alloc_free=true 65026_reserve_refused_without_allocation=true requested_bytes_not_RAM=true"
    );
}
#[test]
fn ogg_readout_stale_binding_and_panic_are_guarded() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let c = s.counts();
    let n = c.packet.current_nonce;
    let parent = c.packet.rows.iter().find(|r| r.nonce == n).unwrap().parent;
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let raw = (owner.unwrap().ledger as *const backing::Ledger)
        .cast_mut()
        .cast();
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    for action in [2, 3, 4, 5, 6, 7, 8, 99] {
        assert_eq!(
            unsafe { oc::event(raw, id, n, parent, 25, action, 0, 24) },
            POISONED
        );
        assert_eq!(s.counts(), before);
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for epoch in [false, true] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            {
                let mut c = o.ledger.0.lock().unwrap();
                let row = &mut c.ogg_controls.rows[2];
                row.nonce = 1;
                row.parent = 0x2000;
                row.ticket = opus_pool::Ticket::reserve(24);
                row.ticket.status = 2;
                row.ticket.pointer = 0x1000;
                row.ticket.counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            oc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    25,
                    Box::new(move || {
                        let mut c = o.ledger.0.lock().unwrap();
                        if epoch {
                            c.generation += 1;
                        } else {
                            c.ogg_controls.rows[2].nonce = 2;
                            c.packet.rows[0].nonce = 2;
                            c.packet.rows[0].parent = 0x2000;
                            c.packet.rows[0].phase = 1;
                            c.packet.current_nonce = 2;
                        }
                        *copy.lock().unwrap() = Some(*c);
                        drop(c);
                        if panic {
                            panic!("stale readout panic");
                        }
                    }),
                ))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe { oc::event(raw, o.generation, 1, 0x2000, 25, 6, 0x1000, 24) },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
    for cleanup in [false, true] {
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
        if cleanup {
            oc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((25, Box::new(|| panic!("readout cleanup panic"))))
            });
        } else {
            oc::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some((25, Box::new(|| panic!("readout reserve panic"))))
            });
        }
        assert_eq!(
            md5_root_tests::construct(s, id),
            if cleanup { LIMIT } else { POISONED }
        );
        if cleanup {
            let d = s.diagnostic(id).unwrap();
            assert_eq!(d.fault.unwrap().native, -12);
            assert_eq!(
                s.counts().packet.retirement.unwrap().message,
                "Ogg readout callback panic"
            );
        }
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().ogg_controls.counts(25),
            (24, 1, usize::from(!cleanup))
        );
    }
    println!(
        "OGG_READOUT_STALE actual_successor_usable=true callback_only_generation_nonce_posthook_panic_no_successor_mutation=true matching_panic_conservative_charge=true"
    );
}

#[test]
fn ogg_readout_full_and_seek_pcm() {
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
        "OGG_READOUT_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

#[test]
fn ogg_readout_assembly_null_then_readout_credit_preserves_native_error() {
    for refused in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        assert_eq!(
            s.serial(id, |_, st| {
                st.source = m.source();
                Ok(OK)
            }),
            OK
        );
        let before = s.test_publication(id).unwrap();
        ogg_assembly::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
        });
        ogg_assembly::AFTER_NULL.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) };
                assert_eq!(s.counts().assembly.counts(), (65371, 1, 1));
                assert_eq!(s.counts().ogg_controls.counts(25), (24, 1, 0));
            }))
        });
        if refused {
            oc::REFUSE_CREDIT.with(|v| v.set(25));
        }
        oc::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some((
                25,
                Box::new(move || {
                    assert_eq!(s.counts().assembly.counts(), (0, 0, 0));
                    assert_eq!(s.counts().ogg_controls.counts(25), (24, 1, 0));
                    assert_eq!(s.counts().ogg_controls.counters[2].frees, 0);
                }),
            ))
        });
        assert_eq!(md5_root_tests::construct(s, id), LIMIT);
        assert!(ogg_assembly::AFTER_NULL.with(|h| h.borrow().is_none()));
        assert_eq!(s.test_publication(id).unwrap(), before);
        let d = s.diagnostic(id).unwrap();
        assert_eq!(d.fault.unwrap().native, -12);
        assert_eq!(d.fault.unwrap().status, LIMIT);
        assert!(s.counts().packet.primary.is_none());
        if refused {
            assert_eq!(
                s.counts().packet.retirement.unwrap().message,
                "Ogg readout credit invariant"
            );
        } else {
            assert!(s.counts().packet.retirement.is_none());
        }
        assert_eq!(s.close(id), if refused { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        if refused {
            assert_eq!(
                s.diagnostic(id).unwrap().cleanup.unwrap().message,
                "Ogg readout credit invariant"
            );
        }
        assert_eq!(
            c.ogg_controls.counts(25),
            if refused { (24, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(c.ogg_controls.counters[2].frees, 1);
        assert_eq!(c.ogg_controls.counters[2].creates, 1);
        assert_eq!(c.ogg_controls.counters[2].pending_frees, 0);
        assert_eq!(c.ogg_controls.counts(23), (0, 0, 0));
        assert_eq!(c.ogg_controls.counts(24), (0, 0, 0));
        assert!(c.assembly.retired());
        assert_eq!(c.assembly.creates, 0);
        assert_eq!(c.bytes, 0);
        assert_eq!((c.count, c.pending), (0, 0));
        assert!(
            c.frames.retired()
                && c.md5.retired()
                && c.avio.retired()
                && c.buffers.retired()
                && c.format.retired()
                && c.codec.retired()
                && c.opus.retired()
                && c.opus_control.retired()
                && c.common.retired()
                && c.opus_pools.retired()
                && c.frame_pool.retired()
                && c.packet.retired()
        );
        assert_eq!(c.format.bytes, 0);
        assert_eq!(s.close(id), if refused { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_READOUT_PRIOR_ERROR actual_native_assembly_malloc_NULL=true native_ENOMEM_minus12_primary=true readout_credit_retirement_separate=true publication_unchanged=true sole24_after_repeated_close_without_another_free=true"
    );
}

#[test]
fn ogg_readout_error_cleanup_callback_stale_and_panic_guarded() {
    for epoch in [false, true] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            {
                let mut c = o.ledger.0.lock().unwrap();
                let row = &mut c.ogg_controls.rows[2];
                row.nonce = 1;
                row.parent = 0x2000;
                row.ticket = opus_pool::Ticket::reserve(24);
                row.ticket.status = 2;
                row.ticket.pointer = 0x1000;
                row.ticket.counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            oc::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    25,
                    Box::new(move || {
                        let mut c = o.ledger.0.lock().unwrap();
                        if epoch {
                            c.generation += 1;
                        } else {
                            c.ogg_controls.rows[2].nonce = 2;
                            c.packet.rows[0].nonce = 2;
                            c.packet.rows[0].parent = 0x2000;
                            c.packet.rows[0].phase = 1;
                            c.packet.current_nonce = 2;
                        }
                        *copy.lock().unwrap() = Some(*c);
                        drop(c);
                        if panic {
                            panic!("stale prior-error readout cleanup panic");
                        }
                    }),
                ))
            });
            let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
            assert_eq!(
                unsafe { oc::event(raw, o.generation, 1, 0x2000, 25, 7, 0x1000, 24) },
                POISONED
            );
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
    let o = backing::Owner::fresh_test();
    {
        let mut c = o.ledger.0.lock().unwrap();
        let row = &mut c.ogg_controls.rows[2];
        row.nonce = 1;
        row.parent = 0x2000;
        row.ticket = opus_pool::Ticket::reserve(24);
        row.ticket.status = 2;
        row.ticket.pointer = 0x1000;
        row.ticket.counts.pending = 0;
    }
    oc::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some((
            25,
            Box::new(|| panic!("matching prior-error readout cleanup panic")),
        ))
    });
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    assert_eq!(
        unsafe { oc::event(raw, o.generation, 1, 0x2000, 25, 7, 0x1000, 24) },
        POISONED
    );
    let c = o.ledger.counts();
    assert!(c.packet.primary.is_none());
    assert_eq!(
        c.packet.retirement.unwrap().message,
        "Ogg readout callback panic"
    );
    assert_eq!(c.ogg_controls.counts(25), (24, 1, 0));
    assert!(!o.ledger.0.is_poisoned());
    println!(
        "OGG_READOUT_ERROR_CALLBACK action7_generation_nonce_posthook_panic_successor_unchanged=true matching_panic_cleanup_only=true callback_only_no_native_free_claim=true"
    );
}

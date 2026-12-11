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

fn rebind(m: &mut md5_root_tests::Memory, s: &'static slot::Slot, id: u64) {
    assert_eq!(
        s.serial(id, |_, st| {
            st.source = m.source();
            Ok(OK)
        }),
        OK
    );
}
fn null_extra() {
    oc::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some((28, Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })))
    });
    oc::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some((
            28,
            Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
        ))
    });
}
#[test]
fn ogg_extradata_original_header_padding_and_retirement() {
    oc::sizes().unwrap();
    assert_eq!(size_of::<oc::Controls>(), 384);
    assert_eq!(size_of::<slot::Slot>(), 10040);
    assert_eq!(oc::EXTRADATA, 65089);
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let f = fmt(s, id);
        let p = unsafe { (*(*(*f).streams)).codecpar };
        let size = unsafe { (*p).extradata_size as usize };
        let original = unsafe { (*p).extradata as usize };
        assert_eq!(size, 24);
        assert_eq!(s.counts().ogg_controls.counts(28), (size + 64, 1, 0));
        assert_eq!(s.counts().ogg_controls.rows[3].ticket.pointer, original);
        assert!(
            unsafe { std::slice::from_raw_parts((*p).extradata.add(size), 64) }
                .iter()
                .all(|b| *b == 0)
        );
        assert_eq!(read(s, id, 64).0, OK);
        oc::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some((
                28,
                Box::new(move || {
                    let c = s.counts();
                    assert_eq!(c.ogg_controls.counts(28), (size + 64, 1, 0));
                    assert_eq!(c.format.bytes, 632);
                    assert_eq!(c.ogg_controls.counts(23), (40, 1, 0));
                    assert!(c.ogg_structures.retired() && c.assembly.retired());
                    assert_eq!(c.ogg_controls.counters[3].frees, 0);
                }),
            ))
        });
        if refuse {
            oc::REFUSE_CREDIT.with(|v| v.set(28));
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.ogg_controls.counts(28),
            if refuse { (size + 64, 1, 0) } else { (0, 0, 0) }
        );
        for site in [23, 24, 25] {
            assert_eq!(c.ogg_controls.counts(site), (0, 0, 0));
        }
        assert!(c.ogg_structures.retired() && c.assembly.retired());
        assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        assert_eq!(c.ogg_controls.counters[3].frees, 1);
        if refuse {
            assert_eq!(
                s.diagnostic(id).unwrap().cleanup.unwrap().message,
                "Ogg original extradata credit invariant"
            );
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_EXTRADATA_ORIGINAL actual_header24_plus64_zero_padding=true measured_getter_max65089_count1_ledger384_Slot10040=true original_format_and_root_held_after_actual_free_pre_credit=true release_or_sole88_pin_no_second_free=true codec_copies_and_properties_unclaimed=true"
    );
}
#[test]
fn ogg_extradata_constructor_failure_priority() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        rebind(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            oc::REFUSE_RESERVE.with(|v| v.set(28));
        } else if mode < 3 {
            null_extra();
            if mode == 2 {
                oc::REFUSE_ROLLBACK.with(|v| v.set(28));
            }
        } else {
            oc::REFUSE_COMMIT.with(|v| v.set(28));
        }
        assert_eq!(
            md5_root_tests::construct(s, id),
            if mode == 3 { POISONED } else { LIMIT }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert!(oc::AFTER_NULL.with(|h| h.borrow().is_none()));
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        if mode == 3 {
            assert_eq!(
                s.diagnostic(id).unwrap().fault.unwrap().message,
                "Ogg original extradata commit invariant"
            );
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.ogg_controls.counts(28),
            if mode >= 2 { (88, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(
            c.ogg_controls.counters[3].pending_frees,
            u64::from(mode == 3)
        );
        for site in [23, 24, 25] {
            assert_eq!(c.ogg_controls.counts(site), (0, 0, 0));
        }
        assert!(c.assembly.retired() && c.ogg_structures.retired());
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "OGG_EXTRADATA_FAILURE actual_native_malloc_NULL_reserve_rollback_allocated_commit=true genuine_native_minus12_primary_cleanup_separate=true no_publication_pending88_and_no_second_free=true"
    );
}
#[test]
fn ogg_extradata_old_retirement_fences_seek() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let before = s.test_publication(id).unwrap();
    let binds = s.counts().packet.bindings;
    oc::REFUSE_CREDIT.with(|v| v.set(28));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.counts().packet.bindings, binds);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Ogg original extradata credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().ogg_controls.counts(28), (88, 1, 0));
    assert_eq!(s.counts().ogg_controls.counters[3].frees, 1);
    println!(
        "OGG_EXTRADATA_SEEK original_POISONED_no_replacement_no_position_revision_publication=true sole88_one_actual_free=true"
    );
}
#[test]
fn ogg_extradata_stale_and_panic_guards() {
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
    for action in [2, 3, 4, 5, 6, 7, 8, 9, 99] {
        assert_eq!(
            unsafe { oc::event(raw, id, n, parent, 28, action, 0, 88) },
            POISONED
        );
        assert_eq!(s.counts(), before);
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for action in [6, 9] {
        for epoch in [false, true] {
            for panic in [false, true] {
                let o = backing::Owner::fresh_test();
                {
                    let mut c = o.ledger.0.lock().unwrap();
                    c.packet.current_nonce = 1;
                    c.packet.rows[0].nonce = 1;
                    c.packet.rows[0].parent = 0x2000;
                    c.packet.rows[0].phase = 1;
                    let row = &mut c.ogg_controls.rows[3];
                    row.nonce = 1;
                    row.parent = 0x2000;
                    row.ticket = opus_pool::Ticket::reserve(88);
                    row.ticket.status = 2;
                    row.ticket.pointer = 0x1000;
                    row.ticket.counts.pending = 0;
                }
                let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                let copy = expected.clone();
                oc::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        28,
                        Box::new(move || {
                            let mut c = o.ledger.0.lock().unwrap();
                            if epoch {
                                c.generation += 1;
                            } else {
                                c.packet.current_nonce = 2;
                                c.packet.rows[0].nonce = 2;
                            }
                            *copy.lock().unwrap() = Some(*c);
                            drop(c);
                            if panic {
                                panic!("stale original extradata after native return");
                            }
                        }),
                    ))
                });
                let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
                assert_eq!(
                    unsafe { oc::event(raw, o.generation, 1, 0x2000, 28, action, 0x1000, 88) },
                    POISONED
                );
                assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
                assert!(!o.ledger.0.is_poisoned());
            }
        }
    }
    for phase in [0, 1, 2] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        if phase == 2 {
            open(&mut m, s, id);
            oc::AFTER_FREE.with(|h| {
                *h.borrow_mut() =
                    Some((28, Box::new(|| panic!("original extradata cleanup panic"))))
            });
            assert_eq!(s.close(id), POISONED);
            assert!(s.counts().packet.primary.is_none());
            assert_eq!(s.counts().ogg_controls.counts(28), (88, 1, 0));
        } else {
            rebind(&mut m, s, id);
            let h = Box::new(|| panic!("original extradata work panic"));
            if phase == 0 {
                oc::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some((28, h)));
            } else {
                oc::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some((28, h)));
            }
            let before = s.test_publication(id).unwrap();
            assert_eq!(md5_root_tests::construct(s, id), POISONED);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(s.close(id), POISONED);
            assert_eq!(
                s.counts().ogg_controls.counts(28),
                (88, 1, usize::from(phase == 0))
            );
            assert_eq!(
                s.counts().ogg_controls.counters[3].pending_frees,
                u64::from(phase == 1)
            );
        }
    }
    println!(
        "OGG_EXTRADATA_GUARDS actual_sought_successor_usable=true stale_generation_nonce_posthook_panic_no_successor_mutation=true callback_only_concurrency_unclaimed=true work_panic_primary_postreturn_cleanup_separate=true"
    );
}

#[test]
fn ogg_extradata_full_and_seek_pcm() {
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
        "OGG_EXTRADATA_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

#[test]
fn ogg_extradata_prior_native_null_keeps_primary() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    let _reset = ResetLimit;
    open(&mut m, s, id);
    let before = s.test_publication(id).unwrap();
    ogg_assembly::BEFORE_ALLOC
        .with(|h| *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })));
    ogg_assembly::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
        }))
    });
    assert_eq!(control(s, id, 2), LIMIT);
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
    oc::REFUSE_CREDIT.with(|v| v.set(28));
    assert_eq!(s.close(id), POISONED);
    let c = s.counts();
    assert_eq!(c.ogg_controls.counts(28), (88, 1, 0));
    assert_eq!(c.ogg_controls.counters[3].frees, 1);
    let d = s.diagnostic(id).unwrap();
    assert_eq!(d.fault.unwrap().native, -12);
    assert_eq!(
        d.cleanup.unwrap().message,
        "Ogg original extradata credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts(), c);
    println!(
        "OGG_EXTRADATA_PRIOR actual_save_assembly_malloc_NULL_then_final_extradata_credit_refusal=true native_minus12_primary_cleanup_separate=true sole88_no_second_free=true"
    );
}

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
use packet_payload as pk;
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

fn operation(q: &mut ffmpeg_next::Packet, kind: u32) -> i32 {
    unsafe {
        match kind {
            0 => ffmpeg_sys_next::av_packet_make_writable(q.as_mut_ptr()),
            1 => ffmpeg_sys_next::av_grow_packet(q.as_mut_ptr(), 16),
            2 => {
                let p = q.as_mut_ptr();
                let result = ffmpeg_sys_next::av_buffer_make_writable(&mut (*p).buf);
                if result == 0 {
                    (*p).data = (*(*p).buf).data;
                }
                result
            }
            _ => {
                let p = q.as_mut_ptr();
                let size = (*(*p).buf).size;
                let result = ffmpeg_sys_next::av_buffer_realloc(&mut (*p).buf, size + 16);
                if result == 0 {
                    (*p).data = (*(*p).buf).data;
                }
                result
            }
        }
    }
}
#[test]
fn packet_successor_actual_writable_grow_buffer_paths_and_late_nested_lifetime() {
    pk::sizes().unwrap();
    assert_eq!(pk::MAX_SUCCESSOR, 4456516);
    assert_eq!(pk::GRANT, 80220024);
    assert_eq!(size_of::<pk::Packets>(), 3304);
    assert_eq!(size_of::<slot::Slot>(), 8904);
    for kind in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let bytes = unsafe { (*p).size as usize };
        let original = unsafe { std::slice::from_raw_parts((*p).data, bytes) }.to_vec();
        let mut q = clone_packet(p);
        assert_eq!(operation(&mut q, kind), 0);
        assert_eq!(&q.data().unwrap()[..bytes], original);
        assert_eq!(s.counts().packet.counts(19).1, 1);
        assert_eq!(s.counts().packet.counts(18), (128, 2, 0));
        assert!(unsafe { ffmpeg_sys_next::av_buffer_get_opaque((*q.as_ptr()).buf) }.is_null());
        retire_parent(s, id);
        unsafe { ffmpeg_sys_next::av_packet_unref(p) };
        let mut late = clone_packet(q.as_ptr());
        assert_eq!(operation(&mut late, 0), 0);
        assert_eq!(&late.data().unwrap()[..bytes], original);
        drop(q);
        assert_eq!(s.counts().packet.counts(16), (0, 0, 0));
        assert_eq!(s.counts().packet.counts(19).1, 1);
        drop(late);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "PACKET_SUCCESSOR actual_Packet_writable_grow_Buffer_writable_copy_realloc=true late_nested_after_format_codec_retirement=true original_payload_preserved=true containing88_64_opaque_NULL=true"
    );
}
#[test]
fn packet_successor_constructor_failures_original_handle_and_pending_charge() {
    for kind in 0..4 {
        for site in [19, 17, 21] {
            for mode in 0..4 {
                let (mut m, s, id) = setup();
                let _close = Close(s, id);
                open(&mut m, s, id);
                fetch(s, id);
                let before = s.test_publication(id).unwrap();
                let mut q = clone_packet(packet(s, id));
                let original =
                    unsafe { ((*q.as_ptr()).buf, (*q.as_ptr()).data, (*q.as_ptr()).size) };
                let original_bytes = q.data().unwrap().to_vec();
                let request = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let copy = request.clone();
                let _reset = ResetLimit;
                pk::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        19,
                        Box::new(move || {
                            copy.store(
                                s.counts().packet.counts(19).0,
                                std::sync::atomic::Ordering::SeqCst,
                            );
                            if site == 19 && (mode == 1 || mode == 2) {
                                unsafe { ffmpeg_sys_next::av_max_alloc(1) }
                            }
                        }),
                    ))
                });
                if mode == 0 {
                    pk::REFUSE_RESERVE.with(|v| v.set(site));
                }
                if mode == 1 || mode == 2 {
                    if site != 19 {
                        pk::BEFORE_ALLOC.with(|h| {
                            *h.borrow_mut() = Some((
                                site,
                                Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }),
                            ))
                        });
                    }
                    pk::AFTER_NULL.with(|h| {
                        *h.borrow_mut() = Some((
                            site,
                            Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024) }),
                        ))
                    });
                    if mode == 2 {
                        pk::REFUSE_ROLLBACK.with(|v| v.set(site));
                    }
                }
                if mode == 3 {
                    pk::REFUSE_COMMIT.with(|v| v.set(site));
                    pk::AFTER_PENDING_FREE.with(|h| {
                        *h.borrow_mut() = Some((
                            site,
                            Box::new(move || {
                                assert_eq!(s.counts().packet.counts(site).2, 1);
                                assert_eq!(s.counts().packet.pending_frees, 0);
                            }),
                        ))
                    })
                }
                assert_eq!(operation(&mut q, kind), -12);
                assert_eq!(
                    unsafe { ((*q.as_ptr()).buf, (*q.as_ptr()).data, (*q.as_ptr()).size) },
                    original
                );
                assert_eq!(q.data().unwrap(), original_bytes);
                assert_eq!(s.test_publication(id).unwrap(), before);
                drop(q);
                assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
                let bytes = match site {
                    19 => request.load(std::sync::atomic::Ordering::SeqCst),
                    17 => 88,
                    _ => 64,
                };
                assert_eq!(
                    s.counts().packet.all_counts(),
                    if mode >= 2 { (bytes, 1, 1) } else { (0, 0, 0) }
                );
            }
        }
    }
    println!(
        "PACKET_SUCCESSOR_FAILURE four_actual_operations_data19_Buffer17_Ref21_reserve_actual_NULL_rollback_commit=true unchanged_original_handle_bytes_and_publication=true actual_destination_free_pending_pin=true"
    );
}
#[test]
fn packet_successor_final_credits_and_old_seek_refusal() {
    for site in [19, 17, 18] {
        for fail in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            fetch(s, id);
            let p = packet(s, id);
            let mut q = clone_packet(p);
            assert_eq!(operation(&mut q, 0), 0);
            retire_parent(s, id);
            unsafe { ffmpeg_sys_next::av_packet_unref(p) };
            assert_eq!(s.counts().packet.counts(16), (0, 0, 0));
            if fail {
                pk::REFUSE_CREDIT.with(|v| v.set(site));
            }
            pk::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert!(c.format.retired() && c.codec.retired());
                        assert_eq!(c.packet.current_nonce, 0);
                        assert_eq!(c.packet.counts(site).1, 1);
                    }),
                ))
            });
            drop(q);
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.packet.all_counts(),
                if fail {
                    (
                        match site {
                            19 => 930,
                            17 => 88,
                            _ => 64,
                        },
                        1,
                        0,
                    )
                } else {
                    (0, 0, 0)
                }
            );
            assert_eq!(s.close(id), if fail { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let q = clone_packet(p);
    assert_eq!(unsafe { ffmpeg_sys_next::av_packet_make_writable(p) }, 0);
    drop(q);
    assert_eq!(s.counts().packet.counts(16), (0, 0, 0));
    let old = s.counts().packet.current_nonce;
    let before = s.test_publication(id).unwrap();
    pk::REFUSE_CREDIT.with(|v| v.set(19));
    pk::REFUSE_CREDIT_NONCE.with(|v| v.set(old));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet.all_counts(), (930, 1, 0));
    println!(
        "PACKET_SUCCESSOR_RETIRE actual_post_free_sole930_or88_or64_pin=true parent_retired=true duplicate_close_no_second_free=true old_credit_refusal_no_seek_publication_candidate_clean=true"
    );
}
#[test]
fn packet_successor_eight_stable_nine_actual_overlap_and_original_limits() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let original = packet(s, id);
    let mut held: Vec<_> = (0..7).map(|_| clone_packet(original)).collect();
    let mut ninth = ffmpeg_next::Packet::empty();
    assert!(unsafe { ffmpeg_sys_next::av_packet_ref(ninth.as_mut_ptr(), original) } < 0);
    assert_eq!(s.counts().packet.counts(18), (8 * 64, 8, 0));
    for q in &mut held {
        assert_eq!(operation(q, 0), 0);
    }
    assert_eq!(s.counts().packet.data_counts().1, 8);
    pk::AFTER_COMMIT.with(|h| {
        *h.borrow_mut() = Some((
            21,
            Box::new(move || {
                let c = s.counts();
                assert_eq!(c.packet.counts(18).1, 9);
                assert_eq!(c.packet.counts(17).1, 9);
                assert_eq!(c.packet.data_counts().1, 9);
            }),
        ))
    });
    assert_eq!(operation(&mut held[0], 3), 0);
    assert_eq!(s.counts().packet.counts(18).1, 8);
    assert_eq!(s.counts().packet.data_counts().1, 8);
    drop(held);
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_SUCCESSOR_CAPACITY actual_eight_stable_payloads_and_nine_data_Buffer_refs_during_copy_realloc=true normal_clone_ninth_still_refused=true"
    );
}
#[test]
fn packet_successor_actual_max_grow_padding_and_oversize_preservation() {
    for oversize in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let mut q = clone_packet(packet(s, id));
        let before = unsafe { ((*q.as_ptr()).buf, (*q.as_ptr()).data, (*q.as_ptr()).size) };
        let original = q.data().unwrap().to_vec();
        let grow = pk::MAX_PAYLOAD - before.2 as usize + usize::from(oversize);
        let code = unsafe { ffmpeg_sys_next::av_grow_packet(q.as_mut_ptr(), grow as i32) };
        if oversize {
            assert_eq!(code, -12);
            assert_eq!(
                unsafe { ((*q.as_ptr()).buf, (*q.as_ptr()).data, (*q.as_ptr()).size) },
                before
            );
            assert_eq!(s.counts().packet.counts(19), (0, 0, 0));
            assert_eq!(s.counts().packet.primary.unwrap().message, "Packet limit");
        } else {
            assert_eq!(code, 0);
            assert_eq!(q.size(), pk::MAX_PAYLOAD);
            assert_eq!(s.counts().packet.counts(19), (pk::MAX_SUCCESSOR, 1, 0));
            assert_eq!(&q.data().unwrap()[..original.len()], original);
            assert!(
                unsafe { std::slice::from_raw_parts((*q.as_ptr()).data.add(q.size()), 64) }
                    .iter()
                    .all(|v| *v == 0)
            );
        }
        drop(q);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "PACKET_SUCCESSOR_BOUNDS actual4MiB_grow_request4456516_including_padding_and_sixteenth_capacity=true oversize_no_allocation_no_handle_change=true"
    );
}
#[test]
fn packet_successor_stale_and_panic_do_not_mutate_successor() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let mut q = clone_packet(packet(s, id));
    assert_eq!(operation(&mut q, 0), 0);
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
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for site in [19, 21] {
        for action in [2, 3, 4, 5, 6, 99] {
            assert_eq!(
                unsafe {
                    pk::event(
                        raw,
                        id,
                        old,
                        parent,
                        site,
                        action,
                        0,
                        if site == 19 { 930 } else { 64 },
                    )
                },
                POISONED
            );
            assert_eq!(s.counts(), before);
        }
    }
    let mut late = clone_packet(q.as_ptr());
    assert_eq!(operation(&mut late, 0), 0);
    drop(late);
    drop(q);
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);

    // Scalar handoffs use no native backing: mutation and panic recheck the same identity guard.
    for site in [19, 21] {
        for epoch in [false, true] {
            for panic in [false, true] {
                let o = backing::Owner::fresh_test();
                let bytes = if site == 19 { 930 } else { 64 };
                let action = if site == 19 { 6 } else { 4 };
                {
                    let mut c = o.ledger.0.lock().unwrap();
                    let r = &mut c.packet.rows[0];
                    r.nonce = 1;
                    r.parent = 0x2000;
                    r.phase = 0;
                    if site == 19 {
                        r.data_sites[0] = 19;
                        r.data[0] = opus_pool::Ticket::reserve(bytes);
                        r.data[0].status = 2;
                        r.data[0].pointer = 0x1000;
                        r.data[0].counts.pending = 0;
                    } else {
                        r.refs[0] = opus_pool::Ticket::reserve(bytes);
                    }
                }
                let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                let copy = expected.clone();
                let hook: Box<dyn FnOnce()> = Box::new(move || {
                    let mut c = o.ledger.0.lock().unwrap();
                    if epoch {
                        c.generation += 1;
                    } else {
                        c.packet.rows[0].nonce = 2;
                        c.packet.rows[0].phase = 1;
                        c.packet.current_nonce = 2;
                    }
                    *copy.lock().unwrap() = Some(*c);
                    drop(c);
                    if panic {
                        panic!("stale Packet successor handoff panic");
                    }
                });
                if site == 19 {
                    pk::AFTER_FREE.with(|h| *h.borrow_mut() = Some((site, hook)));
                } else {
                    pk::AFTER_NULL.with(|h| *h.borrow_mut() = Some((site, hook)));
                }
                let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
                assert_eq!(
                    unsafe {
                        pk::event(
                            raw,
                            o.generation,
                            1,
                            0x2000,
                            site,
                            action,
                            if site == 19 { 0x1000 } else { 0 },
                            bytes,
                        )
                    },
                    POISONED
                );
                assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
                assert!(!o.ledger.0.is_poisoned());
            }
        }
    }
    for cleanup in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        if cleanup {
            pk::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((19, Box::new(|| panic!("Packet successor cleanup panic"))))
            });
        } else {
            pk::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some((19, Box::new(|| panic!("Packet successor reserve panic"))))
            });
        }
        let before = s.test_publication(id).unwrap();
        pk::FORCE_SUCCESSOR.with(|v| v.set(true));
        let (status, p, _) = read(s, id, 64);
        pk::FORCE_SUCCESSOR.with(|v| v.set(false));
        if !cleanup {
            assert_eq!(status, POISONED);
            assert_eq!(p.frames, 0);
            assert_eq!(s.test_publication(id).unwrap(), before);
        }
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().packet.all_counts(),
            (930, 1, usize::from(!cleanup))
        );
    }
}
#[test]
fn packet_successor_forced_actual_packet_copy_preserves_full_and_seek_pcm() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            pk::FORCE_SUCCESSOR.with(|v| v.set(false));
        }
    }
    let _reset = Reset;
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let raw=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-opus-state-r1/provider-c3-same-kernel.f64")).unwrap();
    for start in [0, 4097] {
        pk::FORCE_SUCCESSOR.with(|v| v.set(true));
        pk::FORCE_SEEN.with(|v| v.set(0));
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
        assert!(pk::FORCE_SEEN.with(|v| v.get()) > 30);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "PACKET_SUCCESSOR_PCM explicit_test_forced_Packet_writable_before_decode_full32777_suffix28680_exact_same_kernel_EOF=true ordinary_playback_not_forced=true"
    );
}

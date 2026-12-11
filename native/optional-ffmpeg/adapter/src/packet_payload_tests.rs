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
#[test]
fn packet_payload_layout_normal_path_and_padding() {
    pk::sizes().unwrap();
    assert_eq!(size_of::<pk::Packets>(), 3304);
    assert_eq!(size_of::<slot::Slot>(), 8904);
    assert_eq!(size_of::<crate::State>(), 1528);
    assert_eq!(format_root::root_bytes(), 632);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(s.counts().packet.bindings, 1);
    assert_ne!(s.counts().packet.current_nonce, 0);
    assert_eq!(s.counts().packet.all_counts(), (0, 0, 0));
    fetch(s, id);
    let p = packet(s, id);
    let bytes = unsafe { (*p).size as usize + 64 };
    assert!(bytes >= 64 && bytes <= pk::MAX_REQUEST);
    assert_eq!(s.counts().packet.counts(16), (bytes, 1, 0));
    assert_eq!(s.counts().packet.counts(17), (88, 1, 0));
    assert_eq!(s.counts().packet.counts(18), (64, 1, 0));
    assert!(
        unsafe { std::slice::from_raw_parts((*p).data.add((*p).size as usize), 64) }
            .iter()
            .all(|b| *b == 0)
    );
    assert!(unsafe { ffmpeg_sys_next::av_buffer_get_opaque((*p).buf) }.is_null());
    assert_eq!(s.close(id), OK);
    assert!(s.counts().packet.retired());
    println!(
        "PACKET_LAYOUT Format632_FFFormat584_cap40_offset544=true Slot8904_State1528_PacketLedger3304=true first_actual_request{bytes}_padding64=true before_open_binding=true"
    );
}
#[test]
fn packet_payload_late_clones_move_and_three_credit_refusals() {
    for site in [16, 17, 18] {
        for refused in [false, true] {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            fetch(s, id);
            let original = packet(s, id);
            let size = unsafe { (*original).size as usize };
            let bytes = size + 64;
            let data = unsafe { std::slice::from_raw_parts((*original).data, size) }.to_vec();
            let q = clone_packet(original);
            retire_parent(s, id);
            assert!(s.counts().format.retired() && s.counts().codec.retired());
            assert_eq!(s.counts().packet.current_nonce, 0);
            unsafe { ffmpeg_sys_next::av_packet_unref(original) };
            let mut late = clone_packet(q.as_ptr());
            let mut moved = ffmpeg_next::Packet::empty();
            let before = s.counts();
            unsafe {
                ffmpeg_sys_next::av_packet_move_ref(moved.as_mut_ptr(), late.as_mut_ptr());
            }
            assert_eq!(s.counts(), before);
            assert!(unsafe { (*late.as_ptr()).buf }.is_null());
            assert_eq!(moved.data().unwrap(), data);
            drop(q);
            drop(late);
            assert_eq!(s.counts().packet.counts(18), (64, 1, 0));
            if refused {
                pk::REFUSE_CREDIT.with(|v| v.set(site));
            }
            pk::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((
                    site,
                    Box::new(move || {
                        let c = s.counts();
                        assert_eq!(c.packet.current_nonce, 0);
                        assert!(c.format.retired() && c.codec.retired());
                        match site {
                            16 => {
                                assert_eq!(c.packet.counts(16), (bytes, 1, 0));
                                assert_eq!(c.packet.counts(18), (0, 0, 0));
                            }
                            17 => {
                                assert_eq!(c.packet.counts(16), (0, 0, 0));
                                assert_eq!(c.packet.counts(17), (88, 1, 0));
                            }
                            _ => {
                                assert_eq!(c.packet.counts(18), (64, 1, 0));
                                assert_eq!(c.packet.counts(16), (bytes, 1, 0));
                            }
                        }
                    }),
                ))
            });
            drop(moved);
            assert_eq!(s.close(id), if refused { POISONED } else { OK });
            let c = s.counts();
            assert_eq!(
                c.packet.all_counts(),
                if refused {
                    (
                        match site {
                            16 => bytes,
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
            assert_eq!(s.close(id), if refused { POISONED } else { OK });
            assert_eq!(s.counts(), c);
        }
    }
    println!(
        "PACKET_LIFETIME actual_late_AVPacket_refs_and_move_after_format_parent_retirement=true padding_and_payload_preserved=true actual_free_before_credit=true sole_data_or88_or64_pin=true no_duplicate_free=true"
    );
}
#[test]
fn packet_payload_native_failures_preserve_work_and_publication() {
    for site in [16, 17, 18] {
        for mode in 0..4 {
            let (mut m, s, id) = setup();
            let _close = Close(s, id);
            open(&mut m, s, id);
            let before = s.test_publication(id).unwrap();
            let actual = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let copy = actual.clone();
            let reset = ResetLimit;
            if site == 16 && mode != 0 {
                pk::BEFORE_ALLOC.with(|h| {
                    *h.borrow_mut() = Some((
                        16,
                        Box::new(move || {
                            copy.store(
                                s.counts().packet.counts(16).0,
                                std::sync::atomic::Ordering::SeqCst,
                            );
                            if mode == 1 || mode == 2 {
                                unsafe { ffmpeg_sys_next::av_max_alloc(1) }
                            }
                        }),
                    ))
                });
            } else if site != 16 {
                pk::AFTER_COMMIT.with(|h| {
                    *h.borrow_mut() = Some((
                        16,
                        Box::new(move || {
                            copy.store(
                                s.counts().packet.counts(16).0,
                                std::sync::atomic::Ordering::SeqCst,
                            );
                        }),
                    ))
                })
            }
            if mode == 0 {
                pk::REFUSE_RESERVE.with(|v| v.set(site));
            }
            if mode == 1 || mode == 2 {
                if site != 16 {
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
            let (status, p, _) = read(s, id, 64);
            drop(reset);
            assert_eq!(status, if mode == 3 { POISONED } else { LIMIT });
            assert_eq!(p.frames, 0);
            assert_eq!(s.test_publication(id).unwrap(), before);
            if mode == 1 || mode == 2 {
                assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
            }
            assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
            let expected = match site {
                16 => actual.load(std::sync::atomic::Ordering::SeqCst),
                17 => 88,
                _ => 64,
            };
            assert_eq!(
                s.counts().packet.all_counts(),
                if mode >= 2 {
                    (expected, 1, 1)
                } else {
                    (0, 0, 0)
                }
            );
        }
    }
    println!(
        "PACKET_FAILURE actual_av_realloc_NULL_and_control_malloc_NULL=true original_consumer_publication_unchanged=true native_ENOMEM_primary_over_cleanup=true allocated_commit_free_pending_pin=true"
    );
}
#[test]
fn packet_payload_old_credit_fences_seek_publication() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let bytes = s.counts().packet.counts(16).0;
    let old = s.counts().packet.current_nonce;
    let before = s.test_publication(id).unwrap();
    pk::REFUSE_CREDIT.with(|v| v.set(16));
    pk::REFUSE_CREDIT_NONCE.with(|v| v.set(old));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().packet.all_counts(), (bytes, 1, 0));
    assert_eq!(s.counts().packet.current_nonce, 0);
}
#[test]
fn packet_payload_stale_retained_nonce_and_panic_handoff() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let q = clone_packet(packet(s, id));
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
    for site in [16, 17, 18] {
        for action in [2, 3, 4, 5, 6, 99] {
            for (g, n) in [(id, old), (id + 1, before.packet.current_nonce)] {
                assert_eq!(
                    unsafe {
                        pk::event(
                            raw,
                            g,
                            n,
                            parent,
                            site,
                            action,
                            0,
                            if site == 16 {
                                128
                            } else if site == 17 {
                                88
                            } else {
                                64
                            },
                        )
                    },
                    POISONED
                );
                assert_eq!(s.counts(), before);
            }
        }
    }
    let late = clone_packet(q.as_ptr());
    drop(late);
    drop(q);
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for site in [16, 17, 18] {
        for epoch in [false, true] {
            for panic in [false, true] {
                let o = backing::Owner::fresh_test();
                let bytes = if site == 16 {
                    128
                } else if site == 17 {
                    88
                } else {
                    64
                };
                {
                    let mut c = o.ledger.0.lock().unwrap();
                    let r = &mut c.packet.rows[0];
                    r.nonce = 1;
                    r.parent = 0x2000;
                    r.phase = 0;
                    if site==16 {r.data_sites[0]=16;}
                    if site==16{r.data_sites[0]=16;}
                    let t = match site {
                        16 => &mut r.data[0],
                        17 => &mut r.buffers[0],
                        _ => &mut r.refs[0],
                    };
                    *t = opus_pool::Ticket::reserve(bytes);
                    t.status = 2;
                    t.pointer = 0x1000;
                    t.counts.pending = 0;
                }
                let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
                let copy = expected.clone();
                pk::AFTER_FREE.with(|h| {
                    *h.borrow_mut() = Some((
                        site,
                        Box::new(move || {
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
                                panic!("injected stale Packet panic");
                            }
                        }),
                    ))
                });
                let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
                assert_eq!(
                    unsafe { pk::event(raw, o.generation, 1, 0x2000, site, 6, 0x1000, bytes) },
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
        let actual = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let copy = actual.clone();
        if cleanup {
            pk::AFTER_COMMIT.with(|h| {
                *h.borrow_mut() = Some((
                    16,
                    Box::new(move || {
                        copy.store(
                            s.counts().packet.counts(16).0,
                            std::sync::atomic::Ordering::SeqCst,
                        );
                    }),
                ))
            });
            pk::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some((16, Box::new(|| panic!("injected Packet cleanup panic"))))
            });
        } else {
            pk::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some((
                    16,
                    Box::new(move || {
                        copy.store(
                            s.counts().packet.counts(16).0,
                            std::sync::atomic::Ordering::SeqCst,
                        );
                        panic!("injected Packet reserve panic");
                    }),
                ))
            });
        }
        let before = s.test_publication(id).unwrap();
        assert_eq!(read(s, id, 64).0, POISONED);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.close(id), POISONED);
        let c = s.counts();
        assert_eq!(
            c.packet.all_counts(),
            (
                actual.load(std::sync::atomic::Ordering::SeqCst),
                1,
                usize::from(!cleanup)
            )
        );
        if cleanup {
            assert!(c.packet.primary.is_none());
            assert_eq!(
                c.packet.retirement.unwrap().message,
                "Packet callback panic"
            );
        }
    }
}
unsafe extern "C" {
    fn kp_av_new_packet_owned_v1(
        p: *mut ffmpeg_sys_next::AVPacket,
        size: i32,
        input: *const pk::Input,
    ) -> i32;
}
#[test]
fn packet_payload_size_reference_capacity_and_callback_row_bounds() {
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        let mut owner = None;
        assert_eq!(
            s.serial(id, |o, _| {
                owner = Some(o);
                Ok(OK)
            }),
            OK
        );
        let o = owner.unwrap();
        let row = s
            .counts()
            .packet
            .rows
            .iter()
            .find(|r| r.phase == 1)
            .copied()
            .unwrap();
        let input = pk::Input {
            size: 48,
            version: 1,
            event: Some(pk::event),
            ledger: (o.ledger as *const backing::Ledger).cast_mut().cast(),
            generation: id,
            nonce: row.nonce,
            parent: row.parent,
        };
        let mut p = ffmpeg_next::Packet::empty();
        assert!(
            unsafe {
                kp_av_new_packet_owned_v1(p.as_mut_ptr(), pk::MAX_PAYLOAD as i32 + 1, &input)
            } < 0
        );
        assert_eq!(s.counts().packet.all_counts(), (0, 0, 0));
        assert_eq!(s.counts().packet.data_creates, 0);
        assert_eq!(s.counts().packet.primary.unwrap().message, "Packet limit");
        assert_eq!(s.close(id), OK);
    }
    {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let original = packet(s, id);
        let mut held = Vec::new();
        for _ in 0..7 {
            held.push(clone_packet(original));
        }
        let mut ninth = ffmpeg_next::Packet::empty();
        assert!(unsafe { ffmpeg_sys_next::av_packet_ref(ninth.as_mut_ptr(), original) } < 0);
        assert!(unsafe { (*ninth.as_ptr()).buf }.is_null());
        assert_eq!(s.counts().packet.counts(18), (8 * 64, 8, 0));
        drop(held);
        assert_eq!(s.close(id), OK);
    }
    // Scalar callback-only request and row predicates; fake pointers are not native allocations/free evidence.
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let mut owner = None;
    assert_eq!(
        s.serial(id, |o, _| {
            owner = Some(o);
            Ok(OK)
        }),
        OK
    );
    let o = owner.unwrap();
    let r = s
        .counts()
        .packet
        .rows
        .iter()
        .find(|r| r.phase == 1)
        .copied()
        .unwrap();
    let raw = (o.ledger as *const backing::Ledger).cast_mut().cast();
    for bytes in [64, pk::MAX_REQUEST] {
        assert_eq!(
            unsafe { pk::event(raw, id, r.nonce, r.parent, 16, 2, 0, bytes) },
            OK
        );
        assert_eq!(
            unsafe { pk::event(raw, id, r.nonce, r.parent, 16, 3, 0x1000, bytes) },
            OK
        );
        assert_eq!(
            unsafe { pk::event(raw, id, r.nonce, r.parent, 16, 6, 0x1000, bytes) },
            OK
        );
    }
    for i in 0..2 {
        assert_eq!(
            unsafe { pk::event(raw, id, r.nonce, r.parent, 16, 2, 0, pk::MAX_REQUEST) },
            OK
        );
        assert_eq!(
            unsafe {
                pk::event(
                    raw,
                    id,
                    r.nonce,
                    r.parent,
                    16,
                    3,
                    0x1000 + i * 0x1000,
                    pk::MAX_REQUEST,
                )
            },
            OK
        );
    }
    assert_eq!(
        unsafe { pk::event(raw, id, r.nonce, r.parent, 16, 2, 0, pk::MAX_REQUEST) },
        LIMIT
    );
    for i in 0..2 {
        assert_eq!(
            unsafe {
                pk::event(
                    raw,
                    id,
                    r.nonce,
                    r.parent,
                    16,
                    6,
                    0x1000 + i * 0x1000,
                    pk::MAX_REQUEST,
                )
            },
            OK
        );
    }
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_BOUNDS actual_oversize_before_allocation=true actual_eight_refs_ninth_refusal=true scalar_callback_only_min_max_two_payload_rows_third_refusal=true"
    );
}
#[test]
fn packet_payload_owned_growth_and_writable_successor_boundary() {
    for writable in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let original = packet(s, id);
        let bytes = unsafe { (*original).size as usize };
        let data = unsafe { std::slice::from_raw_parts((*original).data, bytes) }.to_vec();
        let mut q = clone_packet(original);
        if writable {
            assert_eq!(
                unsafe { ffmpeg_sys_next::av_packet_make_writable(q.as_mut_ptr()) },
                0
            );
        } else {
            assert_eq!(
                unsafe { ffmpeg_sys_next::av_grow_packet(q.as_mut_ptr(), 16) },
                0
            );
        }
        assert_eq!(&q.data().unwrap()[..bytes], &data);
        assert_eq!(s.counts().packet.counts(16), (bytes + 64, 1, 0));
        assert_eq!(s.counts().packet.counts(18), (128, 2, 0));
        assert_eq!(s.counts().packet.counts(19).1,1);
        drop(q);
        assert_eq!(s.close(id), OK);
    }
    println!(
        "PACKET_BOUNDARY writable_and_growth_successors_owned=true original_owned_reference_retired_by_return=true payload_bytes_preserved=true"
    );
}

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

use codec_extradata as ce;
fn null_copy() {
    ce::BEFORE_ALLOC
        .with(|h| *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) })));
    ce::AFTER_NULL.with(|h| {
        *h.borrow_mut() = Some(Box::new(|| unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
        }))
    });
}
#[test]
fn codec_extradata_actual_copy_overlap_and_final_retirement() {
    assert_eq!(size_of::<ce::Copies>(), 104);
    assert_eq!(size_of::<slot::Slot>(), 10144);
    assert_eq!(ce::REQUEST_MAX, 65089);
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let expected = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = expected.clone();
        ce::AFTER_COMMIT.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts();
                assert_eq!(c.codec_extradata.counts(), (88, 1, 0));
                assert_eq!(c.ogg_controls.counts(28), (88, 1, 0));
                assert_ne!(
                    c.codec_extradata.ticket.pointer,
                    c.ogg_controls.rows[3].ticket.pointer
                );
                let ptr = c.codec_extradata.ticket.pointer as *const u8;
                assert_eq!(unsafe { std::slice::from_raw_parts(ptr, 24) }, unsafe {
                    std::slice::from_raw_parts(
                        c.ogg_controls.rows[3].ticket.pointer as *const u8,
                        24,
                    )
                });
                assert!(
                    unsafe { std::slice::from_raw_parts(ptr.add(24), 64) }
                        .iter()
                        .all(|x| *x == 0)
                );
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
            }))
        });
        open(&mut m, s, id);
        assert!(expected.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(read(s, id, 64).0, OK);
        ce::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = s.counts();
                assert_eq!(c.codec_extradata.counts(), (88, 1, 0));
                assert_eq!(c.codec_extradata.frees, 0);
                assert_eq!(c.codec.bytes, 864);
                assert_eq!(c.format.bytes, 632);
                assert_eq!(c.ogg_controls.counts(28), (88, 1, 0));
            }))
        });
        if refuse {
            ce::REFUSE_CREDIT.with(|v| v.set(true));
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.codec_extradata.counts(),
            if refuse { (88, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(c.codec_extradata.frees, 1);
        assert!(c.ogg_controls.retired() && c.ogg_structures.retired() && c.assembly.retired());
        assert_eq!((c.bytes, c.count, c.pending), (0, 0, 0));
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "CODEC_EXTRADATA_LIFETIME original88_and_distinct_copy88_simultaneously_live=true all64_padding_bytes_zero=true NativeContext_destructor_return_before_copy_credit_before_codec864_credit=true success_or_sole88_pin_repeat_close_no_free=true ledger104_Slot10144=true"
    );
}
#[test]
fn codec_extradata_constructor_failure_priority() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        rebind(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            ce::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 3 {
            null_copy();
            if mode == 2 {
                ce::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        } else {
            ce::REFUSE_COMMIT.with(|v| v.set(true));
        }
        assert_eq!(
            md5_root_tests::construct(s, id),
            if mode == 3 { POISONED } else { LIMIT }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        if matches!(mode, 1 | 2) {
            assert!(ce::AFTER_NULL.with(|h| h.borrow().is_none()));
            assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        }
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.codec_extradata.counts(),
            if mode >= 2 { (88, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.codec_extradata.pending_frees, u64::from(mode == 3));
        assert_eq!(c.codec_extradata.frees, 0);
        assert!(c.codec.retired() && c.ogg_controls.retired());
        assert_eq!(s.close(id), if mode >= 2 { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "CODEC_EXTRADATA_FAILURE actual_parameters_copy_malloc_NULL_separate_from_reserve=true rollback_refusal_native_minus12_primary=true allocated_commit_refusal_actual_destination_free_pending88=true no_publication_no_second_free=true"
    );
}
#[test]
fn codec_extradata_native_tail_null_after_allocated_copy() {
    for refuse in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        rebind(&mut m, s, id);
        let before = s.test_publication(id).unwrap();
        ce::BEFORE_CALL.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || unsafe {
                let x = s.counts().codec_extradata;
                let f = x.format as *mut ffmpeg_sys_next::AVFormatContext;
                let p = (*(*(*f).streams)).codecpar;
                assert_eq!(
                    (*p).ch_layout.order,
                    ffmpeg_sys_next::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                );
                assert!((*p).coded_side_data.is_null());
                let data = Box::into_raw(Box::new(ffmpeg_sys_next::AVPacketSideData {
                    data: Box::into_raw(Box::new([0u8; 1024])).cast::<u8>(),
                    size: 1024,
                    type_: ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                }));
                (*p).coded_side_data = data;
                (*p).nb_coded_side_data = 1;
                ffmpeg_sys_next::av_max_alloc(100);
            }))
        });
        ce::AFTER_CALL.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || unsafe {
                let x = s.counts().codec_extradata;
                let ctx = x.codec as *mut ffmpeg_sys_next::AVCodecContext;
                let observed = (
                    !(*ctx).extradata.is_null(),
                    (*ctx).extradata_size,
                    x.counts(),
                );
                let f = x.format as *mut ffmpeg_sys_next::AVFormatContext;
                let p = (*(*(*f).streams)).codecpar;
                let input = Box::from_raw((*p).coded_side_data);
                (*p).coded_side_data = std::ptr::null_mut();
                (*p).nb_coded_side_data = 0;
                drop(Box::from_raw(input.data.cast::<[u8; 1024]>()));
                drop(input);
                ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024);
                assert_eq!(observed, (true, 24, (88, 1, 1)));
            }))
        });
        if refuse {
            ce::REFUSE_COMMIT.with(|v| v.set(true));
        }
        assert_eq!(md5_root_tests::construct(s, id), LIMIT);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native, -12);
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        let c = s.counts();
        assert_eq!(
            c.codec_extradata.counts(),
            if refuse { (88, 1, 1) } else { (0, 0, 0) }
        );
        assert_eq!(c.codec_extradata.pending_frees, u64::from(refuse));
        assert_eq!(c.codec_extradata.frees, u64::from(!refuse));
        if refuse {
            assert_eq!(
                s.diagnostic(id).unwrap().cleanup.unwrap().message,
                "Codec extradata commit invariant"
            );
        }
        assert_eq!(s.close(id), if refuse { POISONED } else { OK });
        assert_eq!(s.counts(), c);
    }
    println!(
        "CODEC_EXTRADATA_NATIVE_TAIL actual_property_tail_malloc_NULL_after_copy88=true original_native_minus12_primary_even_if_copy_commit_refused=true prior_context_explicit=true borrowed_injected_input_restored_before_native_cleanup=true property_backing_not_admitted=true"
    );
}
#[test]
fn codec_extradata_consuming_context_error_and_seek_fence() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    rebind(&mut m, s, id);
    codec_root::REFUSE_AUDIO_CONVERSION.with(|v| v.set(true));
    assert_ne!(md5_root_tests::construct(s, id), OK);
    assert!(s.counts().codec_extradata.retired());
    assert_eq!(
        (
            s.counts().codec_extradata.creates,
            s.counts().codec_extradata.frees
        ),
        (1, 1)
    );
    assert_eq!(s.close(id), OK);
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    assert_eq!(read(s, id, 64).0, OK);
    let before = s.test_publication(id).unwrap();
    let binds = s.counts().packet.bindings;
    ce::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        POISONED
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(s.counts().packet.bindings, binds);
    assert_eq!(
        s.diagnostic(id).unwrap().fault.unwrap().message,
        "Codec extradata credit invariant"
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.counts().codec_extradata.counts(), (88, 1, 0));
    assert_eq!(s.counts().codec_extradata.frees, 1);
    println!(
        "CODEC_EXTRADATA_CONSUMING public_audio_type_error_actual_Context_destruction_credits_copy=true refused_old_copy_credit_POISONED_before_seek_replacement_or_publication=true sole88=true"
    );
}
#[test]
fn codec_extradata_stale_and_panic_isolation() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    let x = s.counts().codec_extradata;
    let b = ce::Binding {
        generation: id,
        nonce: x.nonce,
        format: x.format,
        codec: x.codec,
    };
    let o = s.owner(id);
    assert_eq!(
        s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
        OK
    );
    let before = s.counts();
    for action in [2, 3, 4, 5, 6, 259, 261, 99] {
        assert_eq!(
            ce::event(o.ledger, b, action, x.ticket.pointer, 88),
            POISONED
        );
        assert_eq!(s.counts(), before);
    }
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    for epoch in [false, true] {
        for panic in [false, true] {
            let o = backing::Owner::fresh_test();
            let b = ce::Binding {
                generation: o.generation,
                nonce: 1,
                format: 0x2000,
                codec: 0x3000,
            };
            {
                let mut c = o.ledger.0.lock().unwrap();
                c.codec.bytes = 864;
                c.codec.count = 1;
                c.packet.current_nonce = 1;
                c.packet.rows[0].nonce = 1;
                c.packet.rows[0].parent = b.format;
                c.packet.rows[0].phase = 1;
                c.codec_extradata = ce::Copies {
                    ticket: opus_pool::Ticket::reserve(88),
                    nonce: 1,
                    format: b.format,
                    codec: b.codec,
                    ..ce::Copies::ZERO
                };
                c.codec_extradata.ticket.status = 2;
                c.codec_extradata.ticket.pointer = 0x1000;
                c.codec_extradata.ticket.counts.pending = 0;
            }
            let expected = std::sync::Arc::new(std::sync::Mutex::new(None));
            let copy = expected.clone();
            ce::AFTER_FREE.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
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
                        panic!("stale codec copy after native destructor");
                    }
                }))
            });
            assert_eq!(ce::event(o.ledger, b, 6, 0x1000, 88), POISONED);
            assert_eq!(o.ledger.counts(), expected.lock().unwrap().unwrap());
            assert!(!o.ledger.0.is_poisoned());
        }
    }
    for phase in [0, 1, 2] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        if phase == 2 {
            open(&mut m, s, id);
            ce::AFTER_FREE
                .with(|h| *h.borrow_mut() = Some(Box::new(|| panic!("codec copy cleanup panic"))));
            assert_eq!(s.close(id), POISONED);
            assert!(s.counts().packet.primary.is_none());
            assert_eq!(s.counts().codec_extradata.counts(), (88, 1, 0));
        } else {
            rebind(&mut m, s, id);
            let h = Box::new(|| panic!("codec copy work panic"));
            if phase == 0 {
                ce::BEFORE_ALLOC.with(|v| *v.borrow_mut() = Some(h));
            } else {
                ce::AFTER_COMMIT.with(|v| *v.borrow_mut() = Some(h));
            }
            let before = s.test_publication(id).unwrap();
            assert_eq!(md5_root_tests::construct(s, id), POISONED);
            assert_eq!(s.test_publication(id).unwrap(), before);
            assert_eq!(s.close(id), POISONED);
            assert_eq!(
                s.counts().codec_extradata.counts(),
                (88, 1, usize::from(phase == 0))
            );
            assert_eq!(
                s.counts().codec_extradata.pending_frees,
                u64::from(phase == 1)
            );
        }
    }
    println!(
        "CODEC_EXTRADATA_STALE actual_sought_successor_usable=true stale_generation_nonce_posthook_panic_no_successor_mutation=true matching_reserve_commit_primary_postreturn_cleanup_panic_conservative=true callback_only_concurrency=true"
    );
}
fn page_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &byte in bytes {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x80000000 != 0 { 0x04c11db7 } else { 0 };
        }
    }
    crc
}
#[test]
fn codec_extradata_family0_logical_shortening_keeps_original_request() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    m.bytes=std::fs::read(root.join("dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c2-n32777-q960-canonical.opus")).unwrap();
    assert_eq!((m.bytes[26], m.bytes[27], m.bytes[46]), (1, 23, 1));
    m.bytes.splice(47..51, [7u8; 5]);
    m.bytes[46] = 0;
    m.bytes[27] = 24;
    m.bytes[36] = 2;
    m.bytes[22..26].fill(0);
    let crc = page_crc(&m.bytes[..52]);
    m.bytes[22..26].copy_from_slice(&crc.to_le_bytes());
    open(&mut m, s, id);
    let c = s.counts();
    assert_eq!(c.ogg_controls.counts(28), (88, 1, 0));
    assert_eq!(c.codec_extradata.counts(), (88, 1, 0));
    let ctx = c.codec_extradata.codec as *const ffmpeg_sys_next::AVCodecContext;
    assert_eq!(unsafe { (*ctx).extradata_size }, 19);
    assert!(
        unsafe { std::slice::from_raw_parts((*ctx).extradata.add(19), 64) }
            .iter()
            .all(|x| *x == 0)
    );
    assert_eq!(read(s, id, 64).0, OK);
    assert_eq!(s.close(id), OK);
    assert_eq!(s.counts().codec_extradata.frees, 1);
    println!(
        "CODEC_EXTRADATA_FAMILY0 actual_compatible_version2_extended24_header=true copied_request88_retained_after_logical19_canonicalization=true zero_padding_decode_and_final_free=true"
    );
}

#[test]
fn codec_extradata_full_and_seek_pcm() {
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
        "CODEC_EXTRADATA_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

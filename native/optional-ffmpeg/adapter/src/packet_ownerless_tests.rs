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
unsafe extern "C" {
    fn kp_packet_properties_registry_probe_v1(
        p: *const std::ffi::c_void,
        out: *mut [u64; 10],
    ) -> i32;
    fn kp_packet_properties_registry_cleanup_v1(
        p: *mut ffmpeg_sys_next::AVPacket,
        mode: u32,
    ) -> i32;
}
fn registry() -> [u64; 8] {
    let mut v = [64, 1, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        unsafe { pp::kp_packet_properties_registry_view_v1(&mut v) },
        0
    );
    v
}
fn probe(p: *const ffmpeg_sys_next::AVPacketSideData) -> [u64; 10] {
    let mut v = [80, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        unsafe { kp_packet_properties_registry_probe_v1(p.cast(), &mut v) },
        0
    );
    v
}
fn remove(p: *mut ffmpeg_sys_next::AVPacket, ty: ffmpeg_sys_next::AVPacketSideDataType) {
    unsafe {
        ffmpeg_sys_next::av_packet_side_data_remove((*p).side_data, &mut (*p).side_data_elems, ty)
    }
}
fn free(p: *mut ffmpeg_sys_next::AVPacket) {
    unsafe {
        ffmpeg_sys_next::av_packet_side_data_free(&mut (*p).side_data, &mut (*p).side_data_elems)
    }
}
fn generic_new(
    p: *mut ffmpeg_sys_next::AVPacket,
    ty: ffmpeg_sys_next::AVPacketSideDataType,
    size: usize,
) -> *mut ffmpeg_sys_next::AVPacketSideData {
    unsafe {
        ffmpeg_sys_next::av_packet_side_data_new(
            &mut (*p).side_data,
            &mut (*p).side_data_elems,
            ty,
            size,
            0,
        )
    }
}
const SKIP: ffmpeg_sys_next::AVPacketSideDataType =
    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES;
const EXTRA: ffmpeg_sys_next::AVPacketSideDataType =
    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA;
const META: ffmpeg_sys_next::AVPacketSideDataType =
    ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_METADATA_UPDATE;
fn arm(p: *mut ffmpeg_sys_next::AVPacket, mode: u32) {
    assert_eq!(
        unsafe { kp_packet_properties_registry_cleanup_v1(p, mode) },
        0
    );
}
#[test]
fn packet_ownerless_remove_compaction_original_copy_and_final_free() {
    pp::sizes().unwrap();
    assert_eq!(size_of::<slot::Slot>(), 13584);
    assert_eq!(&registry()[2..6], &[0, 0, 0, 0]);
    for copied in [false, true] {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let original = packet(s, id);
        let mut q = if copied {
            Some(clone_packet(original))
        } else {
            None
        };
        let p = if let Some(q) = q.as_mut() {
            unsafe { ffmpeg_sys_next::av_packet_free_side_data(original) };
            q.as_mut_ptr()
        } else {
            original
        };
        assert!(!generic_new(p, EXTRA, 1).is_null());
        assert!(!generic_new(p, META, 2).is_null());
        let array = unsafe { (*p).side_data };
        let last = unsafe { *array.add(2) };
        let before = probe(array);
        assert_eq!(before[2..4], [1, 72]);
        let f = s.counts().packet_skip.frees;
        remove(p, SKIP);
        assert_eq!(unsafe { (*p).side_data_elems }, 2);
        assert_eq!(unsafe { (*array).type_ }, last.type_);
        assert_eq!(unsafe { (*array).data }, last.data);
        assert_eq!(unsafe { (*array).size }, last.size);
        assert!(s.counts().packet_skip.retired());
        assert_eq!(s.counts().packet_skip.frees, f + 1);
        assert_eq!(s.counts().packet_properties.counts(), (72, 1, 0));
        assert_eq!(probe(array), before);
        let c = s.counts();
        remove(p, SKIP);
        assert_eq!(s.counts(), c);
        free(p);
        assert!(unsafe { (*p).side_data }.is_null());
        assert_eq!(unsafe { (*p).side_data_elems }, 0);
        assert_eq!(probe(array)[2], 0);
        assert!(s.counts().packet_properties.retired());
        drop(q);
        assert_eq!(s.close(id), OK);
        assert_eq!(registry()[2], 0);
    }
    println!(
        "PACKET_OWNERLESS_REMOVE actual_original_and_copied_skip_free_credit=true original_reverse_remove_last_entry_compaction_preserved=true repeat_absent_remove_no_free=true logical2_keeps_original72_until_generic_array_free=true membership_cleared=true Slot13584_native_static1744=true"
    );
}
#[test]
fn packet_ownerless_detached_retired_growth_and_external_replace() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let old = probe(unsafe { (*p).side_data });
    unsafe {
        ffmpeg_sys_next::av_buffer_unref(&mut (*p).buf);
        (*p).data = std::ptr::null_mut();
        (*p).size = 0;
    }
    retire_parent(s, id);
    assert_eq!(s.counts().packet.counts(18), (0, 0, 0));
    assert_eq!(s.counts().format.bytes, 0);
    let item = generic_new(p, META, 6);
    assert!(!item.is_null());
    assert!(
        unsafe { std::slice::from_raw_parts((*item).data.add(6), 64) }
            .iter()
            .all(|x| *x == 0)
    );
    let now = probe(unsafe { (*p).side_data });
    assert_eq!(now[3], 48);
    assert_ne!(now[4], old[4]);
    let mut inplace = 0;
    for _ in 0..6 {
        let at = unsafe { (*p).side_data };
        let serial = probe(at)[4];
        remove(p, META);
        assert!(!generic_new(p, META, 6).is_null());
        let next = unsafe { (*p).side_data };
        if at == next {
            inplace += 1;
        }
        assert_ne!(probe(next)[4], serial);
        assert_eq!(s.counts().packet_properties.counts(), (48, 1, 0));
    }
    let foreign = unsafe { ffmpeg_sys_next::av_malloc(74) }.cast::<u8>();
    assert!(!foreign.is_null());
    unsafe {
        std::ptr::write_bytes(foreign, 123, 10);
        std::ptr::write_bytes(foreign.add(10), 0, 64);
    }
    assert!(
        !unsafe {
            ffmpeg_sys_next::av_packet_side_data_add(
                &mut (*p).side_data,
                &mut (*p).side_data_elems,
                SKIP,
                foreign.cast(),
                10,
                99,
            )
        }
        .is_null()
    );
    assert!(s.counts().packet_skip.retired());
    free(p);
    assert!(s.counts().packet_properties.retired());
    assert_eq!(registry()[2], 0);
    assert_eq!(s.close(id), OK);
    println!(
        "PACKET_OWNERLESS_DETACHED no_buffer_or_format_authority_needed_for_existing_array_resize_and_free=true generic_av_realloc_array_bridge_and_original_padding_semantics=true six_same_size_reallocs_inplace{}=true serial_changes_even_same_address=true external_replacement_new_payload_unadmitted_original_skip_credited=true",
        inplace
    );
}
#[test]
fn packet_ownerless_credit_refusal_and_work_publication() {
    for mode in 0..3 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let before = s.test_publication(id).unwrap();
        if mode == 2 {
            pp::REFUSE_CREDIT.with(|v| v.set(true));
        } else {
            ps::REFUSE_CREDIT.with(|v| v.set(true));
        }
        if mode == 0 {
            remove(p, SKIP);
            assert_eq!(registry()[2], 1);
        } else {
            free(p);
            assert_eq!(registry()[2], 0);
        }
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(read(s, id, 64).0, POISONED);
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            if mode == 2 {
                "Packet properties credit invariant"
            } else {
                "Packet skip credit invariant"
            }
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            s.counts().packet_skip.counts(),
            if mode == 2 { (0, 0, 0) } else { (74, 1, 0) }
        );
        assert_eq!(
            s.counts().packet_properties.counts(),
            if mode == 2 { (24, 1, 0) } else { (0, 0, 0) }
        );
        assert_eq!(registry()[2], 0);
        let c = s.counts();
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts(), c);
    }
    println!(
        "PACKET_OWNERLESS_REFUSAL actual_remove_free_payload_and_array_credit_faults=true exact_original_POISONED_blocks_later_work_no_position_revision_publication=true sole74_or24_retained_original_membership_cleared_no_repeat_free=true"
    );
}
#[test]
fn packet_ownerless_generic_realloc_failure_membership() {
    for mode in 0..5 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        let _reset = ResetLimit;
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let old = unsafe { (*p).side_data };
        let member = probe(old);
        let before = s.test_publication(id).unwrap();
        if mode == 0 {
            pp::REFUSE_RESERVE.with(|v| v.set(true));
        } else if mode < 3 {
            pp::BEFORE_ALLOC.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe { ffmpeg_sys_next::av_max_alloc(1) }))
            });
            pp::AFTER_NULL.with(|h| {
                *h.borrow_mut() = Some(Box::new(|| unsafe {
                    ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024)
                }))
            });
            if mode == 2 {
                pp::REFUSE_ROLLBACK.with(|v| v.set(true));
            }
        } else if mode == 3 {
            pp::REFUSE_COMMIT.with(|v| v.set(true));
        } else {
            pp::REFUSE_CONSUME.with(|v| v.set(true));
        }
        assert!(generic_new(p, META, 1).is_null());
        assert_eq!(s.test_publication(id).unwrap(), before);
        if mode < 3 {
            assert_eq!(unsafe { (*p).side_data }, old);
            assert_eq!(probe(old), member);
            assert_eq!(registry()[2], 1);
        } else {
            assert!(unsafe { (*p).side_data }.is_null());
            assert_eq!(registry()[2], 0);
        }
        let _ = s.close(id);
        assert_eq!(registry()[2], 0);
        assert_eq!(
            s.counts().packet_properties.counts(),
            if matches!(mode, 2 | 3) {
                (48, 1, 1)
            } else if mode == 4 {
                (24, 1, 0)
            } else {
                (0, 0, 0)
            }
        );
        let c = s.counts();
        let _ = s.close(id);
        assert_eq!(s.counts(), c);
    }
    println!(
        "PACKET_OWNERLESS_REALLOC original_preserved_on_reserve_refusal_and_actual_realloc_array_NULL=true registry_pending_rolled_back_original_serial_restored=true commit_and_consumed_credit_failure_clear_actual_membership_and_pin48_or24=true no_second_free=true"
    );
}
struct Fixture {
    m: Box<md5_root_tests::Memory>,
    s: &'static slot::Slot,
    id: u64,
}
impl Fixture {
    fn new() -> Self {
        let mut m = Box::new(memory());
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), OGG).unwrap();
        open(&mut m, s, id);
        Self { m, s, id }
    }
    fn fetch(&mut self) {
        fetch(self.s, self.id)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.s.close(self.id);
    }
}
#[test]
fn packet_ownerless_global_capacity_and_cross_ledger_identity() {
    assert_eq!(registry()[2], 0);
    let mut held: Vec<_> = (0..24)
        .map(|_| {
            let mut f = Fixture::new();
            f.fetch();
            f
        })
        .collect();
    assert_eq!(&registry()[2..6], &[24, 0, 0, 24]);
    let before = registry()[6];
    for rollback in [false, true] {
        let f = Fixture::new();
        let pub_before = f.s.test_publication(f.id).unwrap();
        if rollback {
            pp::REFUSE_ROLLBACK.with(|v| v.set(true));
        }
        assert_eq!(read(f.s, f.id, 64).0, LIMIT);
        assert_eq!(f.s.test_publication(f.id).unwrap(), pub_before);
        assert_eq!(
            f.s.diagnostic(f.id).unwrap().fault.unwrap().message,
            "Packet property registry grant"
        );
        assert_eq!(
            f.s.counts().packet_properties.counts(),
            if rollback { (24, 1, 1) } else { (0, 0, 0) }
        );
        assert!(f.s.counts().packet_skip.retired());
        assert_eq!(registry()[6], before);
        assert_eq!(f.s.close(f.id), if rollback { POISONED } else { OK });
        assert_eq!(registry()[2], 24);
    }
    let last_counts = held[23].s.counts();
    let old = held[0].s.counts().packet.current_nonce;
    free(packet(held[0].s, held[0].id));
    assert_eq!(registry()[2], 23);
    let mut replacement = Fixture::new();
    replacement.fetch();
    assert_eq!(registry()[2], 24);
    assert_eq!(held[23].s.counts(), last_counts);
    assert_eq!(held[0].s.counts().packet.current_nonce, old);
    drop(replacement);
    held.clear();
    assert_eq!(registry()[2], 0);
    println!(
        "PACKET_OWNERLESS_CAPACITY actual24_independent_live_arrays_fill_one_tuple_global_registry=true 25th_refused_before_native_realloc_and_rollback_pending24_control=true failed_source_not_published=true other_ledger_rows_unchanged_freed_slot_reusable=true not_two_full_ledger_or_same_context_concurrency_admission=true"
    );
}
#[test]
fn packet_ownerless_foreign_paths_and_invalid_selected_count() {
    let (mut m, s, id) = setup();
    let _close = Close(s, id);
    open(&mut m, s, id);
    fetch(s, id);
    let p = packet(s, id);
    let counts = s.counts();
    let mut foreign = std::ptr::null_mut();
    let mut len = 0;
    assert!(
        !unsafe { ffmpeg_sys_next::av_packet_side_data_new(&mut foreign, &mut len, META, 9, 0) }
            .is_null()
    );
    assert_eq!(probe(foreign)[2], 0);
    assert_eq!(probe(std::ptr::without_provenance(0xDEADBEEF))[2], 0);
    assert_eq!(s.counts(), counts);
    unsafe {
        ffmpeg_sys_next::av_packet_side_data_remove(foreign, &mut len, META);
        ffmpeg_sys_next::av_packet_side_data_free(&mut foreign, &mut len);
    }
    assert!(foreign.is_null());
    assert_eq!(len, 0);
    assert_eq!(s.counts(), counts);
    let member = probe(unsafe { (*p).side_data });
    unsafe {
        (*p).side_data_elems = 2;
    }
    free(p);
    assert_eq!(probe(unsafe { (*p).side_data }), member);
    assert_eq!(unsafe { (*p).side_data_elems }, 2);
    assert_eq!(s.counts().packet_properties, counts.packet_properties);
    assert_eq!(s.counts().packet_skip, counts.packet_skip);
    unsafe {
        (*p).side_data_elems = 1;
    }
    assert_eq!(s.close(id), POISONED);
    assert_eq!(registry()[2], 0);
    println!(
        "PACKET_OWNERLESS_FOREIGN valid_unbound_new_remove_free_unchanged_no_admitted_rows=true numeric_invalid_probe_no_prefix_read_or_successor_write=true selected_invalid_logical_capacity_rejected_before_dereference_or_free=true"
    );
}
struct ThreadHold {
    release: Option<std::sync::mpsc::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl ThreadHold {
    fn finish(mut self) {
        let _ = self.release.take().unwrap().send(());
        self.worker.take().unwrap().join().unwrap();
    }
}
impl Drop for ThreadHold {
    fn drop(&mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.worker.take() {
            let _ = j.join();
        }
    }
}
#[test]
fn packet_ownerless_independent_ledger_progress_during_callback_hold() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut f = Fixture::new();
        f.fetch();
        let p = packet(f.s, f.id);
        ps::AFTER_FREE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                assert_eq!(&registry()[2..6], &[1, 0, 1, 0]);
                tx.send(()).unwrap();
                resume.recv().unwrap();
            }))
        });
        free(p);
        assert_eq!(f.s.close(f.id), OK);
    });
    let held = ThreadHold {
        release: Some(release),
        worker: Some(worker),
    };
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    let mut peer = Fixture::new();
    peer.fetch();
    assert_eq!(&registry()[2..6], &[2, 0, 1, 1]);
    free(packet(peer.s, peer.id));
    assert_eq!(registry()[2], 1);
    assert_eq!(peer.s.close(peer.id), OK);
    held.finish();
    assert_eq!(registry()[2], 0);
    println!(
        "PACKET_OWNERLESS_LOCK actual_free_callback_hold_has_consuming_row=true independent_ledger_alloc_free_progresses_no_registry_mutex_across_callback=true release_and_original_worker_join_before_fixture_drop=true same_context_native_concurrency_unclaimed=true"
    );
}
#[test]
fn packet_ownerless_old_seek_credit_fences_candidate() {
    for mode in 0..3 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        let n = s.counts().packet.current_nonce;
        let before = s.test_publication(id).unwrap();
        arm(p, if mode == 0 { 2 } else { 1 });
        if mode == 2 {
            pp::REFUSE_CREDIT_NONCE.with(|v| v.set(n));
        } else {
            ps::REFUSE_CREDIT_NONCE.with(|v| v.set(n));
        }
        assert_eq!(
            s.serial(id, |_, st| st.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            if mode == 2 {
                "Packet properties credit invariant"
            } else {
                "Packet skip credit invariant"
            }
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(registry()[2], 0);
        assert_eq!(
            s.counts().packet_skip.counts(),
            if mode == 2 { (0, 0, 0) } else { (74, 1, 0) }
        );
        assert_eq!(
            s.counts().packet_properties.counts(),
            if mode == 2 { (24, 1, 0) } else { (0, 0, 0) }
        );
    }
    println!(
        "PACKET_OWNERLESS_SEEK actual_ownerless_remove_free_old_credit_refusal_after_candidate_construction=true unchanged_position_revision_candidate_cleaned_sole74_or24=true physical_registry_empty_no_repeat_free=true"
    );
}

#[test]
fn packet_ownerless_full_and_seek_pcm() {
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
        assert_eq!(registry()[2], 0);
    }
    println!(
        "PACKET_OWNERLESS_PCM shared_saved_private_views_full32777_suffix28680_exact_accepted_same_kernel_EOF=true current_nonseekable_only=true"
    );
}

#[test]
fn packet_registered_capacity_guard_absent_add_new_preserves_one_entry() {
    for mode in 0..4 {
        let (mut m, s, id) = setup();
        let _close = Close(s, id);
        open(&mut m, s, id);
        fetch(s, id);
        let p = packet(s, id);
        // The selected-new skip lookup needs a source whose sole type is META,
        // so SKIP is absent before that earlier pre-scan as well.
        if mode == 3 {
            remove(p, SKIP);
            let item = generic_new(p, META, 1);
            assert!(!item.is_null());
            unsafe {
                *(*item).data = 0x5A;
            }
        }
        let array = unsafe { (*p).side_data };
        let entry = unsafe { *array };
        let payload = unsafe { std::slice::from_raw_parts(entry.data, entry.size + 64) }.to_vec();
        let member = probe(array);
        let table = s.counts().packet_properties;
        let backing = s.counts().packet_skip;
        let global = registry();
        let publication = s.test_publication(id).unwrap();
        assert_eq!(unsafe { (*p).side_data_elems }, 1);
        assert_eq!(&member[2..4], &[1, 24]);
        let target = if mode == 3 { SKIP } else { META };
        assert_ne!(entry.type_, target);
        let supplied = if matches!(mode, 0 | 2) {
            let p = unsafe { ffmpeg_sys_next::av_malloc(67) }.cast::<u8>();
            assert!(!p.is_null());
            unsafe {
                std::ptr::write_bytes(p, 0x6D, 67);
            }
            p
        } else {
            std::ptr::null_mut()
        };
        unsafe {
            (*p).side_data_elems = 2;
        }
        match mode {
            0 => assert!(
                unsafe {
                    ffmpeg_sys_next::av_packet_side_data_add(
                        &mut (*p).side_data,
                        &mut (*p).side_data_elems,
                        target,
                        supplied.cast(),
                        3,
                        0,
                    )
                }
                .is_null()
            ),
            1 => assert!(generic_new(p, target, 3).is_null()),
            2 => assert_eq!(
                unsafe { ffmpeg_sys_next::av_packet_add_side_data(p, target, supplied, 3) },
                -22
            ),
            _ => assert!(
                unsafe { ffmpeg_sys_next::av_packet_new_side_data(p, target, 10) }.is_null()
            ),
        }
        // Caller-supplied add data is still the caller's live allocation on
        // rejection. Generic new's original temporary backing is freed by its
        // existing failure branch; no selected ticket or table is reserved.
        if !supplied.is_null() {
            assert!(
                unsafe { std::slice::from_raw_parts(supplied, 67) }
                    .iter()
                    .all(|x| *x == 0x6D)
            );
            unsafe {
                ffmpeg_sys_next::av_free(supplied.cast());
            }
        }
        assert_eq!(unsafe { (*p).side_data }, array);
        assert_eq!(unsafe { (*p).side_data_elems }, 2);
        assert_eq!(unsafe { (*array).data }, entry.data);
        assert_eq!(unsafe { (*array).size }, entry.size);
        assert_eq!(unsafe { (*array).type_ }, entry.type_);
        assert_eq!(
            unsafe { std::slice::from_raw_parts(entry.data, entry.size + 64) },
            payload.as_slice()
        );
        assert_eq!(probe(array), member);
        assert_eq!(registry(), global);
        assert_eq!(s.counts().packet_properties, table);
        assert_eq!(s.counts().packet_skip, backing);
        assert_eq!(s.test_publication(id).unwrap(), publication);
        let fault = s.counts().packet.primary.unwrap();
        assert_eq!(fault.status, POISONED);
        assert_eq!(fault.message, "Packet properties shape invariant");
        // Restore only the deliberately malformed fixture count for valid
        // native cleanup; the application never repairs an invalid caller.
        unsafe {
            (*p).side_data_elems = 1;
        }
        assert_eq!(read(s, id, 64).0, POISONED);
        assert_eq!(s.test_publication(id).unwrap(), publication);
        assert_eq!(
            s.diagnostic(id).unwrap().fault.unwrap().message,
            "Packet properties shape invariant"
        );
        assert_eq!(s.close(id), POISONED);
        assert!(s.counts().packet_properties.retired());
        assert!(s.counts().packet_skip.retired());
        assert_eq!(registry()[2], 0);
        let final_counts = s.counts();
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts(), final_counts);
    }
    println!(
        "PACKET_REGISTERED_CAPACITY actual_one_entry24_logical2_absent_type_generic_add_and_new_rejected_before_scan=true related_Packet_add_and_selected_new_skip_lookup_guarded=true pointer_count_entry_payload_original_request_registry_serial_and_charges_unchanged=true supplied_add_backing_retained_by_caller=true original_POISONED_no_publication_valid_cleanup_once=true"
    );
}

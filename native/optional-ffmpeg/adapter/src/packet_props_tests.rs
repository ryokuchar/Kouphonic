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
            .packet_props_control(q.as_mut_ptr())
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
fn packet_props_payload_failure_preserves_original_and_publication() {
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
        "PACKET_PROPS_PAYLOAD reserve_vs_real_malloc_NULL=true rollback_native_minus12_primary=true allocated_commit_free_pending74=true original_source_and_position_revision_unchanged_destination_empty_no_second_free=true"
    );
}
#[test]
fn packet_props_array_failure_and_growth_cleanup() {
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
        "PACKET_PROPS_ARRAY actual_initial_realloc_NULL_after_payload_commit_frees_copy_native_minus12_priority_with_refused_cleanup=true rollback_commit_pending24=true second_entry_growth_commit_failure_frees_copied_skip_pins48=true no_publication_second_free=true"
    );
}

#[test]
fn packet_props_production_last_props_registered_without_destination_buffer(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);
 let before=s.counts();assert_eq!(read(s,id,64).0,OK);
 let mut last=std::ptr::null();assert_eq!(s.serial(id,|_,st|{last=st.decoder.as_mut().unwrap().test_last_props();Ok(OK)}),OK);
 assert!(!last.is_null());unsafe{assert!((*last).buf.is_null());assert!((*last).side_data_elems>0);}
 let c=s.counts();assert!(c.packet_properties.copy_reserves>before.packet_properties.copy_reserves);assert!(c.packet_skip.copy_reserves>before.packet_skip.copy_reserves);
 let array=unsafe{(*last).side_data}as usize;let data=unsafe{(*(*last).side_data).data}as usize;
 assert!(c.packet_properties.rows.iter().any(|r|r.ticket.status==2&&r.ticket.pointer==array));assert!(c.packet_skip.rows.iter().any(|r|r.ticket.status==2&&r.ticket.pointer==data));
 assert_eq!(s.close(id),OK);assert!(s.counts().packet_properties.retired());assert!(s.counts().packet_skip.retired());
 println!("PACKET_PROPS_PRODUCTION ordinary_decode_extract_packet_props_actual_last_pkt_props_buf_NULL_registered_array_and_payload=true final_native_codec_cleanup_joins_both=true");
}
#[test]
fn packet_props_detached_shortened_original_first_and_property_only_foreign_copy(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);
 unsafe{(*(*p).side_data).size=4;}let mut q=ffmpeg_next::Packet::empty();assert_eq!(copy(s,id,&mut q),OK);
 assert!(unsafe{(*q.as_ptr()).buf}.is_null());assert_ne!(sd(q.as_ptr()),sd(p));
 assert_eq!(s.counts().packet_skip.counts(),(142,2,0));
 // A selected property-only source does not gain new constructor authority.
 let c=s.counts();let mut foreign=ffmpeg_next::Packet::empty();assert_eq!(unsafe{ffmpeg_sys_next::av_packet_copy_props(foreign.as_mut_ptr(),q.as_ptr())},0);assert_eq!(s.counts(),c);drop(foreign);assert_eq!(s.counts(),c);
 clear(p);retire_parent(s,id);assert_eq!(s.counts().packet_skip.counts(),(68,1,0));assert_eq!(s.counts().packet_properties.counts(),(24,1,0));
 drop(q);assert!(s.counts().packet_skip.retired());assert!(s.counts().packet_properties.retired());assert_eq!(s.close(id),OK);
 println!("PACKET_PROPS_DETACHED selected_source_exact_deep_copy_request68_zero_padding_no_destination_buf=true original_buffer_format_codec_retire_before_property_only_copy=true foreign_property_only_source_remains_unadmitted=true");
}
#[test]
fn packet_props_actual_capacity_includes_property_only_stable_and_copy_growth_overlap(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);
 let mut held=Vec::new();for _ in 0..10{let mut q=ffmpeg_next::Packet::empty();assert_eq!(copy(s,id,&mut q),OK);held.push(q);}
 assert_eq!(s.counts().packet_properties.counts(),(264,11,0));assert_eq!(s.counts().packet_skip.counts(),(814,11,0));
 let q=held[0].as_mut_ptr();unsafe{let p=ffmpeg_sys_next::av_packet_new_side_data(q,ffmpeg_sys_next::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA,1);assert!(!p.is_null());*p=0x55;}
 assert_eq!(s.counts().packet_properties.peak_count,12);let original_packet=packet(s,id);let original=sd(original_packet);let before=s.test_publication(id).unwrap();let mut refused=ffmpeg_next::Packet::empty();assert_eq!(copy(s,id,&mut refused),LIMIT);assert_eq!(sd(original_packet),original);assert_eq!(s.test_publication(id).unwrap(),before);assert!(unsafe{(*refused.as_ptr()).side_data}.is_null());
 drop(refused);drop(held);let _=s.close(id);assert!(s.counts().packet_properties.retired());assert!(s.counts().packet_skip.retired());
 println!("PACKET_PROPS_CAPACITY actual_source_plus10_property_only_copies11_payloads=true table_growth_peak12=true next_copy_refused_before_allocation_publication_unchanged=true global24_bounded_separately=true");
}
#[test]
fn packet_props_invalid_registered_source_capacity_preserves_destination(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let before=s.counts();let publication=s.test_publication(id).unwrap();let mut q=ffmpeg_next::Packet::empty();unsafe{(*q.as_mut_ptr()).pts=12345;(*p).side_data_elems=2;}
 assert_eq!(copy(s,id,&mut q),POISONED);assert_eq!(unsafe{(*q.as_ptr()).pts},12345);assert!(unsafe{(*q.as_ptr()).side_data}.is_null());assert_eq!(s.counts().packet_properties,before.packet_properties);assert_eq!(s.counts().packet_skip,before.packet_skip);assert_eq!(s.test_publication(id).unwrap(),publication);unsafe{(*p).side_data_elems=1;}drop(q);assert_eq!(s.close(id),POISONED);
 println!("PACKET_PROPS_SHAPE actual_source_one_entry_count2_rejected_before_destination_fields_or_scan=true charges_and_publication_preserved=true");
}
#[test]
fn packet_props_post_parent_free_credit_refusal_pins_exact_original_once(){
 for payload in [true,false]{let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut q=ffmpeg_next::Packet::empty();assert_eq!(copy(s,id,&mut q),OK);clear(p);retire_parent(s,id);let publication=s.test_publication(id).unwrap();if payload{ps::REFUSE_CREDIT.with(|v|v.set(true));}else{pp::REFUSE_CREDIT.with(|v|v.set(true));}drop(q);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().packet_skip.counts(),if payload{(74,1,0)}else{(0,0,0)});assert_eq!(s.counts().packet_properties.counts(),if payload{(0,0,0)}else{(24,1,0)});let c=s.counts();assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);}
 println!("PACKET_PROPS_RETIRE actual_property_only_final_free_after_parent_retirement=true refused_credit_pins_sole74_or24_no_repeat_free=true");
}

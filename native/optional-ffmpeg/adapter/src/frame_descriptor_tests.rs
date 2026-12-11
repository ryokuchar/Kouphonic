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

use frame_descriptor as fd;
fn registry()->[u64;8]{let mut v=[64,1,0,0,0,0,0,0];assert_eq!(unsafe{fd::kp_frame_property_view_v1(&mut v)},0);v}
fn frame()->ffmpeg_next::frame::Audio{let f=ffmpeg_next::frame::Audio::empty();assert!(!unsafe{f.as_ptr()}.is_null());f}
fn descriptor(s:&'static slot::Slot,id:u64,f:&mut ffmpeg_next::frame::Audio)->u32{let p=unsafe{f.as_mut_ptr()};s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().frame_descriptor_control(p)}.map(|_|OK))}
#[test]
fn frame_descriptor_production_mapping_allocates_and_removes_actual_descriptor(){
 fd::sizes().unwrap();assert_eq!(size_of::<fd::Payloads>(),352);assert_eq!(size_of::<slot::Slot>(),30632);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);let before=s.counts();
 fd::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));assert_eq!(&registry()[2..6],&[1,1,0,0]);})));
 fd::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));assert_eq!(registry()[2],0);})));
 assert_eq!(read(s,id,64).0,OK);let c=s.counts();assert!(c.frame_descriptor.creates>before.frame_descriptor.creates);assert!(c.frame_descriptor.frees>before.frame_descriptor.frees);assert!(c.frame_descriptor.retired());assert_eq!(s.close(id),OK);
 println!("FRAME_DESCRIPTOR_PRODUCTION ordinary_last_pkt_props_to_Frame_skip_map_actual40_malloc_and_discard_samples_remove=true pending_native_membership_at_commit_empty_after_actual_free_before_credit=true descriptor_array_and_backing_are_separate_tickets=true");
}
#[test]
fn frame_descriptor_retired_ancestors_and_new_lineage_preserve_exact_owner(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let old=s.counts().packet.current_nonce;clear(p);retire_parent(s,id);assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));assert!(s.counts().packet_properties.retired());assert!(s.counts().packet_skip.retired());
 assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),OK);let now=s.counts();assert_ne!(now.packet.current_nonce,old);assert!(now.frame_descriptor.rows.iter().any(|r|r.nonce==old&&r.ticket.status==2));let original=now.packet_properties;drop(f);assert!(s.counts().frame_descriptor.nonce_retired(old));assert_eq!(s.counts().packet_properties,original);assert_eq!(s.counts().packet.current_nonce,now.packet.current_nonce);assert_eq!(s.close(id),OK);
 println!("FRAME_DESCRIPTOR_ANCESTRY actual_descriptor_outlives_source_buffer_properties_codec_format=true old_namespace_not_reused_until_descriptor_credit=true old_free_preserves_new_lineage=true");
}
#[test]
fn frame_descriptor_actual_constructor_failures_and_panics(){
 for mode in 0..6{let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let source=sd(p);let publication=s.test_publication(id).unwrap();let mut f=frame();
 match mode{0=>fd::REFUSE_RESERVE.with(|v|v.set(true)),1|2=>{fd::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(39)})));if mode==2{fd::REFUSE_ROLLBACK.with(|v|v.set(true));}},3=>fd::REFUSE_COMMIT.with(|v|v.set(true)),4=>fd::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("descriptor reserve panic")))),_=>fd::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("descriptor commit panic"))))}
 let status=descriptor(s,id,&mut f);unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};assert_eq!(status,if mode>=3{POISONED}else{LIMIT});assert_eq!(sd(p),source);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},0);assert_eq!(registry()[2],0);drop(f);if matches!(mode,1|2){assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-12);}let _=s.close(id);let c=s.counts();assert_eq!(c.frame_descriptor.counts(),if matches!(mode,2|3|4){(40,1,1)}else if mode>=5{(40,1,0)}else{(0,0,0)});let _=s.close(id);assert_eq!(s.counts(),c);
 }
 println!("FRAME_DESCRIPTOR_FAILURE reserve_vs_actual_descriptor_malloc_NULL_after_buffer_and_table=true rollback_commit_panics_keep_exact_pending_or_committed40=true native_minus12_primary=true no_publication_repeat_free=true");
}
#[test]
fn frame_descriptor_two_per_lineage_and_four_global_roots(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();let mut q=frame();assert_eq!(descriptor(s,id,&mut f),OK);assert_eq!(descriptor(s,id,&mut q),OK);assert_eq!(s.counts().frame_descriptor.counts(),(80,2,0));let before=sd(p);let mut refused=frame();assert_eq!(descriptor(s,id,&mut refused),LIMIT);assert_eq!(sd(p),before);assert_eq!(s.counts().frame_descriptor.counts(),(80,2,0));drop(refused);drop(f);drop(q);let _=s.close(id);assert_eq!(registry()[2],0);
 let mut held=Vec::new();for _ in 0..4{let mut m=Box::new(memory());let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);held.push((m,s,id,f));}assert_eq!(&registry()[2..6],&[4,0,0,4]);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),LIMIT);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().message,"Frame descriptor registry grant");assert!(s.counts().frame_descriptor.retired());assert_eq!(s.counts().frame_descriptor.replacement_reserves,1);assert_eq!(s.counts().frame_descriptor.frees,0);drop(f);let _=s.close(id);let serial=registry()[6];let(first_m,first_s,first_id,first_f)=held.remove(0);drop(first_f);assert_eq!(first_s.close(first_id),OK);drop(first_m);assert_eq!(registry()[2],3);for(m,s,id,f)in held{drop(f);assert_eq!(s.close(id),OK);drop(m);}assert_eq!(registry()[2],0);assert_eq!(registry()[6],serial);
 println!("FRAME_DESCRIPTOR_CAPACITY actual_two_per_lineage_and_four_independent_live_native_descriptors=true fifth_refused_before_descriptor_allocator_pending_reserve_cancelled_no_fake_NULL_or_free=true global_not_two_full_lineage_concurrency=true");
}
#[test]
fn frame_descriptor_foreign_clone_and_generic_remove_compatibility(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let before=s.counts();let mut foreign=frame();unsafe{assert!(!ffmpeg_sys_next::av_frame_new_side_data(foreign.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_SKIP_SAMPLES,10).is_null());}drop(foreign);assert_eq!(s.counts(),before);
 let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let c=s.counts();let mut clone=frame();assert_eq!(unsafe{ffmpeg_sys_next::av_frame_copy_props(clone.as_mut_ptr(),f.as_ptr())},0);drop(clone);assert_eq!(s.counts(),c);
 unsafe{ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_SKIP_SAMPLES);}assert!(s.counts().frame_descriptor.retired());let mut expected=s.counts();assert_eq!(expected.frame_array.counts(),(8,1,0));expected.frame_array.rows=[crate::frame_array::Row::ZERO;crate::frame_array::ROWS];expected.frame_array.frees+=1;drop(f);assert_eq!(s.counts(),expected);assert_eq!(s.close(id),OK);
 println!("FRAME_DESCRIPTOR_COMPAT foreign_constructor_and_Frame_copy_props_descriptors_unadmitted=true selected_original_generic_remove_credits40_once_pointer_table_remains_original=true");
}
#[test]
fn frame_descriptor_credit_refusal_after_parent_retirement_and_stale_capabilities(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let c=s.counts();let row=*c.frame_descriptor.rows.iter().find(|r|r.ticket.status==2).unwrap();let raw=(s.owner(id).ledger as *const backing::Ledger).cast_mut().cast();for(g,n,parent)in[(c.generation+1,row.nonce,row.parent),(c.generation,row.nonce+1,row.parent),(c.generation,row.nonce,row.parent+8)]{assert_eq!(unsafe{fd::event(raw,g,n,parent,2,0,40)},POISONED);assert_eq!(s.counts(),c);}
 clear(p);retire_parent(s,id);fd::REFUSE_CREDIT.with(|v|v.set(true));drop(f);assert_eq!(registry()[2],0);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));let c=s.counts();assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);
 println!("FRAME_DESCRIPTOR_RETIRE actual_post_parent_entry_free_refused_credit_pins_sole40_no_second_free=true stale_generation_nonce_parent_no_successor_writes=true");
}

#[test]
fn frame_descriptor_retirement_priority_actual_packet_reserve_preserves_original(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);
 struct Held(*mut ffmpeg_sys_next::AVBufferRef);impl Drop for Held{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_buffer_unref(&mut self.0)}}}
 let held=Held(unsafe{ffmpeg_sys_next::av_buffer_ref((*p).buf)});assert!(!held.0.is_null());assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_is_writable((*p).buf)},0);
 let publication=s.test_publication(id).unwrap();let original_buf=unsafe{(*p).buf};let original_data=unsafe{(*p).data};let original_size=unsafe{(*p).size};let original_props=sd(p);
 fd::REFUSE_CREDIT.with(|v|v.set(true));drop(f);let refused=s.counts();let fault=refused.packet.retirement.unwrap();assert_eq!(fault.status,POISONED);assert_eq!(fault.message,"Frame descriptor credit invariant");assert!(refused.frame_descriptor.retirement_failed);assert!(refused.packet.primary.is_none());assert_eq!(refused.frame_descriptor.counts(),(40,1,0));assert_eq!(registry()[2],0);
 let mut code=0;let status=s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().test_packet_writable_priority(&mut code)}.map(|_|OK));assert_eq!(code,-12);let actual=s.diagnostic(id).unwrap().fault.unwrap();assert_eq!(actual,fault);assert_eq!(status,POISONED);assert_eq!(s.counts().packet.primary,Some(fault));assert_eq!(s.test_publication(id).unwrap(),publication);
 assert_eq!(unsafe{(*p).buf},original_buf);assert_eq!(unsafe{(*p).data},original_data);assert_eq!(unsafe{(*p).size},original_size);assert_eq!(sd(p),original_props);let mut expected=refused.packet;expected.primary=Some(fault);assert_eq!(s.counts().packet,expected);assert_eq!(s.counts().frame_descriptor,refused.frame_descriptor);
 assert_eq!(read(s,id,64).0,POISONED);assert_eq!(s.diagnostic(id).unwrap().fault,Some(fault));assert_eq!(s.test_publication(id).unwrap(),publication);drop(held);assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.frame_descriptor.counts(),(40,1,0));assert!(c.packet.retired());assert!(c.packet_properties.retired());assert!(c.packet_skip.retired());assert_eq!(registry()[2],0);assert_eq!(s.diagnostic(id).unwrap().fault,Some(fault));assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);
 println!("FRAME_DESCRIPTOR_PRIORITY actual_descriptor_free_refused40_credit_then_real_Packet_make_writable_site19_reserve_returns_native_minus12=true original_descriptor_fault_POISONED_preserved=true packet_allocation_and_properties_unchanged_no_publication=true final_sole40_no_repeat_free=true");
}

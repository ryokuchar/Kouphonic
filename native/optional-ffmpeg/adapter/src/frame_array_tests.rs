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
fn descriptor_registry()->[u64;8]{let mut v=[64,1,0,0,0,0,0,0];assert_eq!(unsafe{fd::kp_frame_property_view_v1(&mut v)},0);v}
fn frame()->ffmpeg_next::frame::Audio{let f=ffmpeg_next::frame::Audio::empty();assert!(!unsafe{f.as_ptr()}.is_null());f}
fn descriptor(s:&'static slot::Slot,id:u64,f:&mut ffmpeg_next::frame::Audio)->u32{let p=unsafe{f.as_mut_ptr()};s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().frame_descriptor_control(p)}.map(|_|OK))}

use frame_array as fa;
fn array_registry()->[u64;8]{let mut v=[64,1,0,0,0,0,0,0];assert_eq!(unsafe{fa::kp_frame_array_view_v1(&mut v)},0);v}
fn array(s:&'static slot::Slot,id:u64,f:&mut ffmpeg_next::frame::Audio)->u32{let p=unsafe{f.as_mut_ptr()};s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().frame_array_control(p)}.map(|_|OK))}
fn remove(f:&mut ffmpeg_next::frame::Audio){unsafe{ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_SKIP_SAMPLES)}}
#[test]
fn frame_array_production_initial_request_and_retained_empty_capacity(){
 fa::sizes().unwrap();assert_eq!(size_of::<fa::Arrays>(),496);assert_eq!(size_of::<slot::Slot>(),30632);let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_array.counts(),(8,1,0));assert_eq!(&array_registry()[2..6],&[1,1,0,0]);})));assert_eq!(read(s,id,64).0,OK);assert!(s.counts().frame_array.creates>0);assert_eq!(s.close(id),OK);assert!(s.counts().frame_array.retired());assert_eq!(array_registry()[2],0);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let table=unsafe{(*f.as_ptr()).side_data};remove(&mut f);assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},0);assert_eq!(unsafe{(*f.as_ptr()).side_data},table);assert!(s.counts().frame_descriptor.retired());assert_eq!(s.counts().frame_array.counts(),(8,1,0));drop(f);assert!(s.counts().frame_array.retired());assert_eq!(s.close(id),OK);
 println!("FRAME_ARRAY_PRODUCTION actual_selected_side_data_map_realloc_array_request8=true descriptor_remove_keeps_original_array8_until_actual_Frame_free=true no_logical_count_credit=true");
}
#[test]
fn frame_array_same_size_realloc_tracks_original_and_successor_serial(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);let mut in_place=0;for _ in 0..6{let p=unsafe{(*f.as_ptr()).side_data};let serial=array_registry()[6];fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_array.counts(),(16,2,0));assert_eq!(&array_registry()[2..6],&[2,1,1,0]);})));assert_eq!(array(s,id,&mut f),OK);if unsafe{(*f.as_ptr()).side_data}==p{in_place+=1;}assert!(array_registry()[6]>serial);assert_eq!(s.counts().frame_array.counts(),(8,1,0));assert_eq!(&array_registry()[2..6],&[1,0,0,1]);}assert_eq!(s.counts().frame_array.consumes,6);drop(f);assert!(s.counts().frame_array.retired());assert_eq!(s.close(id),OK);println!("FRAME_ARRAY_REALLOC six_actual_same8_reallocs_new_serial_original_consumed_once=true in_place_observed{} native_and_Rust_old_new_phases_distinct=true",in_place);
}
#[test]
fn frame_array_constructor_and_same_size_failure_cleanup(){
 for existing in [false,true]{for mode in 0..6{let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let mut f=frame();if existing{assert_eq!(array(s,id,&mut f),OK);}let p=unsafe{(*f.as_ptr()).side_data};let publication=s.test_publication(id).unwrap();match mode{0=>fa::REFUSE_RESERVE.with(|v|v.set(true)),1|2=>{fa::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(7)})));if mode==2{fa::REFUSE_ROLLBACK.with(|v|v.set(true));}},3=>fa::REFUSE_COMMIT.with(|v|v.set(true)),4=>fa::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("array reserve panic")))),_=>fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("array commit panic"))))}let code=array(s,id,&mut f);unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};assert_eq!(code,if mode>=3{POISONED}else{LIMIT});assert_eq!(s.test_publication(id).unwrap(),publication);if mode<3||mode==4{assert_eq!(unsafe{(*f.as_ptr()).side_data},p);}else{assert!(unsafe{(*f.as_ptr()).side_data}.is_null());}if matches!(mode,1|2){assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-12);}drop(f);let _=s.close(id);assert_eq!(array_registry()[2],0);let c=s.counts();assert_eq!(c.frame_array.counts(),if matches!(mode,2|3|4){(8,1,1)}else if mode==5{(8,1,0)}else{(0,0,0)});let _=s.close(id);assert_eq!(s.counts(),c);}}
 println!("FRAME_ARRAY_FAILURE initial_and_existing_actual_realloc_NULL_preserve_original=true refused_rollback_restores_old_ticket_and_keeps_only_pending8=true reserve_commit_panics_and_allocated_commit_free_keep_exact8_no_repeat_free=true");
}
#[test]
fn frame_array_larger_successor_transfers_out_and_preserves_failure_semantics(){
 for refuse in [false,true]{let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);
 let first=unsafe{*(*f.as_ptr()).side_data};let second=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)};assert!(!second.is_null());assert_eq!(s.counts().frame_array.counts(),(16,1,0));let before=s.counts();if refuse{fa::REFUSE_CONSUME.with(|v|v.set(true));}
 let p=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_A53_CC,1)};assert_eq!(p.is_null(),refuse);assert_eq!(array_registry()[2],0);assert_eq!(s.counts().frame_array.counts(),if refuse{(16,1,0)}else{(0,0,0)});assert_eq!(s.counts().frame_array.consumes,before.frame_array.consumes+1);assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},if refuse{2}else{3});assert_eq!(unsafe{*(*f.as_ptr()).side_data},first);assert_eq!(unsafe{*(*f.as_ptr()).side_data.add(1)},second);drop(f);let _=s.close(id);let c=s.counts();assert_eq!(c.frame_array.frees,0);assert_eq!(c.frame_array.counts(),if refuse{(16,1,0)}else{(0,0,0)});let _=s.close(id);assert_eq!(s.counts(),c);}
 let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);assert!(!unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)}.is_null());let table=unsafe{(*f.as_ptr()).side_data};let before=s.counts().frame_array;let mut buf=unsafe{ffmpeg_sys_next::av_buffer_alloc(1)};assert!(!buf.is_null());unsafe{ffmpeg_sys_next::av_max_alloc(23)};let p=unsafe{ffmpeg_sys_next::av_frame_new_side_data_from_buf(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_A53_CC,buf)};unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};assert!(p.is_null());assert_eq!(unsafe{(*f.as_ptr()).side_data},table);assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},2);assert_eq!(s.counts().frame_array,before);unsafe{ffmpeg_sys_next::av_buffer_unref(&mut buf)};drop(f);assert_eq!(s.close(id),OK);
 println!("FRAME_ARRAY_TRANSFER actual_larger24_realloc_retires_original16_only_successor_unadmitted=true real_NULL_keeps_original_and_caller_buffer=true consumed_credit_refusal_preserves_both_entries_no_repeat_free=true");
}
#[test]
fn frame_array_retired_source_authority_and_native_capacity_guard(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);let old=s.counts().packet.current_nonce;clear(p);retire_parent(s,id);assert!(s.counts().packet_properties.retired());assert!(s.counts().frame_descriptor.retired());assert_eq!(s.counts().frame_array.counts(),(8,1,0));assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),OK);let now=s.counts();assert_ne!(now.packet.current_nonce,old);let new_rows=now.frame_array.rows.iter().filter(|r|r.nonce==now.packet.current_nonce).copied().collect::<Vec<_>>();drop(f);assert!(s.counts().frame_array.nonce_retired(old));assert_eq!(s.counts().frame_array.rows.iter().filter(|r|r.nonce==now.packet.current_nonce).copied().collect::<Vec<_>>(),new_rows);assert_eq!(s.close(id),OK);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);let table=unsafe{(*f.as_ptr()).side_data};let before=s.counts().frame_array;unsafe{(*f.as_mut_ptr()).nb_side_data=2;ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD);}assert_eq!(unsafe{(*f.as_ptr()).side_data},table);assert_eq!(s.counts().frame_array,before);assert_eq!(s.counts().packet.primary.unwrap().message,"Frame array shape invariant");unsafe{(*f.as_mut_ptr()).nb_side_data=0;}drop(f);assert_eq!(s.close(id),POISONED);assert_eq!(array_registry()[2],0);
 println!("FRAME_ARRAY_ANCESTRY array_only_authority_after_descriptor_Packet_codec_format_retirement=true old_free_preserves_new_lineage=true registered_one_entry_count2_rejected_before_scan_no_prefix_dereference=true");
}
#[test]
fn frame_array_capacity_foreign_paths_and_followon_Packet_error_priority(){
 let mut held=Vec::new();for _ in 0..6{let mut m=Box::new(memory());let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);held.push((m,s,id,f));}assert_eq!(&array_registry()[2..6],&[6,0,0,6]);let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),LIMIT);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().message,"Frame array registry grant");assert!(s.counts().frame_array.retired());assert_eq!(s.counts().frame_array.frees,0);drop(f);let _=s.close(id);for(m,s,id,f)in held{drop(f);let _=s.close(id);drop(m);}assert_eq!(array_registry()[2],0);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);let mut reference=unsafe{ffmpeg_sys_next::av_buffer_ref((*p).buf)};assert!(!reference.is_null());let publication=s.test_publication(id).unwrap();fa::REFUSE_CREDIT.with(|v|v.set(true));drop(f);assert_eq!(s.counts().frame_array.counts(),(8,1,0));let fault=s.counts().packet.retirement.unwrap();let mut native=0;assert_eq!(s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().test_packet_writable_priority(&mut native)}.map(|_|OK)),POISONED);assert_eq!(native,-12);assert_eq!(s.diagnostic(id).unwrap().fault,Some(fault));assert_eq!(s.test_publication(id).unwrap(),publication);unsafe{ffmpeg_sys_next::av_buffer_unref(&mut reference)};assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.frame_array.counts(),(8,1,0));assert!(c.frame_descriptor.retired());assert_eq!(array_registry()[2],0);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);
 println!("FRAME_ARRAY_CAPACITY six_actual_native_tables_seventh_refused_and_pending_cancelled_no_allocator=true actual_array_free_refused8_then_actual_Packet_reserve_preserves_original_fault=true sole8_no_repeat_free=true");
}


#[test]
fn frame_array_retired_parent_final_ticket_transfer_with_unadmitted_descriptor(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let packet=packet(s,id);let mut f=frame();assert_eq!(array(s,id,&mut f),OK);
 let first=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)};assert!(!first.is_null());unsafe{*(*first).data=0x5a;}
 let second=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_A53_CC,1)};assert!(!second.is_null());assert_eq!(s.counts().frame_array.counts(),(16,1,0));assert!(s.counts().frame_descriptor.retired());assert_eq!(descriptor_registry()[2],0);
 unsafe{ffmpeg_sys_next::av_packet_unref(packet);}retire_parent(s,id);let c=s.counts();assert!(c.packet.retired());assert!(c.packet_properties.retired());assert!(c.packet_skip.retired());assert!(c.frame_descriptor.retired());assert!(c.codec.retired());assert!(c.format.retired());assert_eq!(c.frame_array.counts(),(16,1,0));let row=*c.frame_array.rows.iter().find(|r|r.ticket.status==2).unwrap();let raw=(s.owner(id).ledger as *const backing::Ledger).cast_mut().cast();
 for(g,n,parent)in[(c.generation+1,row.nonce,row.parent),(c.generation,row.nonce+1,row.parent),(c.generation,row.nonce,row.parent+8)]{assert_eq!(unsafe{fa::event(raw,g,n,parent,12,row.ticket.pointer,16)},POISONED);assert_eq!(s.counts(),c);}
 let publication=s.test_publication(id).unwrap();let third=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_PANSCAN,1)};assert!(!third.is_null(),"successful final-ticket transfer must acknowledge consumed original16");assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},3);assert_eq!(unsafe{*(*f.as_ptr()).side_data},first);assert_eq!(unsafe{*(*f.as_ptr()).side_data.add(1)},second);assert_eq!(unsafe{*(*first).data},0x5a);assert_eq!(array_registry()[2],0);assert_eq!(descriptor_registry()[2],0);let after=s.counts();assert!(after.frame_array.retired());assert!(after.frame_descriptor.retired());assert_eq!(after.frame_array.consumes,c.frame_array.consumes+1);assert_eq!(after.frame_array.frees,c.frame_array.frees);assert!(!after.faulted);assert_eq!(after.packet.primary,None);assert_eq!(after.packet.retirement,None);assert_eq!(s.test_publication(id).unwrap(),publication);
 for action in [12,7,6]{assert_eq!(unsafe{fa::event(raw,c.generation,row.nonce,row.parent,action,row.ticket.pointer,16)},POISONED);assert_eq!(s.counts(),after);}drop(f);assert_eq!(s.close(id),OK);let closed=s.counts();assert_eq!(closed.frame_array.consumes,after.frame_array.consumes);assert_eq!(closed.frame_array.frees,after.frame_array.frees);assert_eq!(s.close(id),OK);assert_eq!(s.counts(),closed);
 println!("FRAME_ARRAY_FINAL_TRANSFER retired_parent_only_array16_ticket=true unadmitted_descriptors_and_successor24=true original_two_entries_preserved=true stale_and_replayed_identity_no_mutation=true no_repeat_credit_or_free=true");
}

#[test]
fn frame_array_terminal_credit_revalidates_identity_after_callback_hold() {
    // Synthetic callback-only control: no native allocation or physical free is implied.
    for action in [6, 12] {
        for changed in 0..3 {
            let l = std::sync::Arc::new(backing::Ledger::new());
            {
                let mut c = l.0.lock().unwrap();
                c.generation = 7;
                c.packet.rows[0].nonce = 11;
                c.packet.rows[0].parent = 0x2000;
                let mut ticket = opus_pool::Ticket::reserve(8);
                ticket.pointer = 0x1000;
                ticket.status = 2;
                ticket.counts.pending = 0;
                c.frame_array.rows[0] = fa::Row { ticket, nonce: 11, parent: 0x2000 };
            }
            let mut expected = l.counts();
            if action == 12 { expected.frame_array.rows[0].ticket.status = 4; }
            match changed {
                0 => expected.generation += 1,
                1 => expected.packet.rows[0].nonce += 1,
                _ => expected.packet.rows[0].parent += 8,
            }
            let held = l.clone();
            let hook: Box<dyn FnOnce()> = Box::new(move || {
                let mut c = held.0.lock().unwrap();
                match changed {
                    0 => c.generation += 1,
                    1 => c.packet.rows[0].nonce += 1,
                    _ => c.packet.rows[0].parent += 8,
                }
            });
            if action == 6 { fa::AFTER_FREE.with(|h| *h.borrow_mut() = Some(hook)); }
            else { fa::AFTER_CONSUME.with(|h| *h.borrow_mut() = Some(hook)); }
            let raw = std::sync::Arc::as_ptr(&l).cast_mut().cast();
            assert_eq!(unsafe { fa::event(raw, 7, 11, 0x2000, action, 0x1000, 8) }, POISONED);
            assert_eq!(l.counts(), expected);
        }
    }
    println!("FRAME_ARRAY_STALE_HOLD callback_only_generation_nonce_parent_change_after_hold_rejected_before_credit_for_free_and_transfer=true no_charge_or_fault_mutation=true");
}

#[test]
fn frame_array_successor_actual_growth_same16_shrink8_and_capacity(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let first=unsafe{*(*f.as_ptr()).side_data};let first_data=unsafe{std::slice::from_raw_parts((*first).data,(*first).size).to_vec()};let before=s.counts().frame_array;let serial=array_registry()[6];
 fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_array.counts(),(24,2,0));assert_eq!(&array_registry()[2..6],&[2,1,1,0]);})));
 let second=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)};assert!(!second.is_null());assert_eq!(s.counts().frame_array.counts(),(16,1,0));assert_eq!(s.counts().frame_array.consumes,before.consumes+1);assert!(array_registry()[6]>serial);assert_eq!(array_registry()[7],448);assert_eq!(unsafe{*(*f.as_ptr()).side_data},first);assert_eq!(unsafe{std::slice::from_raw_parts((*first).data,(*first).size)},first_data);assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));
 let table=unsafe{(*f.as_ptr()).side_data};unsafe{ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD);}assert_eq!(unsafe{(*f.as_ptr()).side_data},table);assert_eq!(s.counts().frame_array.counts(),(16,1,0));
 fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().frame_array.counts(),(32,2,0));})));
 assert!(!unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)}.is_null());assert_eq!(s.counts().frame_array.counts(),(16,1,0));
 remove(&mut f);unsafe{ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD);}assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},0);assert_eq!(s.counts().frame_array.counts(),(16,1,0));assert!(s.counts().frame_descriptor.retired());assert_eq!(array(s,id,&mut f),OK);assert_eq!(s.counts().frame_array.counts(),(8,1,0));assert_eq!(s.counts().frame_array.consumes,before.consumes+3);assert_eq!(s.counts().frame_array.peak_bytes,32);drop(f);assert!(s.counts().frame_array.retired());assert_eq!(s.close(id),OK);
 // Capacity belongs to the physical request, rather than the new global maximum.
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);assert!(!unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)}.is_null());let before=s.counts().frame_array;let table=unsafe{(*f.as_ptr()).side_data};unsafe{(*f.as_mut_ptr()).nb_side_data=3;ffmpeg_sys_next::av_frame_remove_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_PANSCAN);}assert_eq!(s.counts().frame_array,before);assert_eq!(unsafe{(*f.as_ptr()).side_data},table);assert_eq!(s.counts().packet.primary.unwrap().message,"Frame array shape invariant");unsafe{(*f.as_mut_ptr()).nb_side_data=2;}drop(f);assert_eq!(s.close(id),POISONED);assert!(s.counts().frame_array.retired());assert_eq!(array_registry()[2],0);
 println!("FRAME_ARRAY_SUCCESSOR actual8_to16_same16_and_shrink8_realloc=true original_descriptor_data_and_capacity_preserved=true overlap24_and32_charged=true malformed_count3_on_capacity16_rejected_before_scan=true");
}
#[test]
fn frame_array_successor_nonempty_growth_failures_preserve_original_entries(){
 for mode in 0..7{let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let first=unsafe{*(*f.as_ptr()).side_data};let data=unsafe{std::slice::from_raw_parts((*first).data,(*first).size).to_vec()};let table=unsafe{(*f.as_ptr()).side_data};let before=s.counts().frame_array;let publication=s.test_publication(id).unwrap();
 match mode{0=>fa::REFUSE_RESERVE.with(|v|v.set(true)),1|2=>{fa::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(15)})));fa::AFTER_NULL.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)})));if mode==2{fa::REFUSE_ROLLBACK.with(|v|v.set(true));}},3=>fa::REFUSE_COMMIT.with(|v|v.set(true)),4=>fa::REFUSE_CONSUME.with(|v|v.set(true)),5=>fa::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("successor reserve panic")))),_=>fa::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("successor commit panic"))))}
 let next=unsafe{ffmpeg_sys_next::av_frame_new_side_data(f.as_mut_ptr(),ffmpeg_sys_next::AVFrameSideDataType::AV_FRAME_DATA_AFD,1)};unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};assert!(next.is_null());assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},1);assert!(!unsafe{(*f.as_ptr()).side_data}.is_null());assert_eq!(unsafe{*(*f.as_ptr()).side_data},first);assert_eq!(unsafe{std::slice::from_raw_parts((*first).data,(*first).size)},data);assert_eq!(s.counts().frame_descriptor.counts(),(40,1,0));assert_eq!(descriptor_registry()[2],1);assert_eq!(s.test_publication(id).unwrap(),publication);
 if mode<3||mode==5{assert_eq!(unsafe{(*f.as_ptr()).side_data},table);}let expected=match mode{0|1=>(8,1,0),2|5=>(24,2,1),3=>(16,1,1),4=>(24,2,0),_=>(16,1,0)};assert_eq!(s.counts().frame_array.counts(),expected,"mode{mode}");if mode==3{assert_eq!(&array_registry()[2..6],&[1,1,0,0]);assert_eq!(s.counts().packet.primary.unwrap().message,"Frame array commit invariant");}if mode==4{assert_eq!(&array_registry()[2..6],&[1,0,0,1]);assert_eq!(s.counts().packet.primary.unwrap().message,"Frame array consumed credit invariant");}
 assert_eq!(s.counts().frame_array.consumes,before.consumes+u64::from(matches!(mode,3|4|6)));drop(f);let _=s.close(id);let closed=s.counts();let expected=match mode{2|3|5=>(16,1,1),4=>(8,1,0),_=>(0,0,0)};assert_eq!(closed.frame_array.counts(),expected,"closed mode{mode}");assert!(closed.frame_descriptor.retired());assert_eq!(descriptor_registry()[2],0);assert_eq!(array_registry()[2],0);if mode==3{assert_eq!(closed.frame_array.pending_frees,before.pending_frees+1);}let _=s.close(id);assert_eq!(s.counts(),closed);
 }
 println!("FRAME_ARRAY_SUCCESSOR_FAILURE nonempty_original_entries_preserved_on_real_NULL_reserve_rollback_commit_consume_and_panics=true failed_allocated16_membership_until_actual_cleanup_then_pending16_pin=true refused_consumed8_plus_live16_until_cleanup_then_sole8_pin=true no_repeat_free=true");
}

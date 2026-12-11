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

use frame_backing as fb;
fn counts(s:&'static slot::Slot)->[(usize,usize,usize);3]{let c=s.counts();[c.frame_backing.counts(33),c.frame_backing.counts(34),c.frame_backing.counts(35)]}
fn buffer(f:&ffmpeg_next::frame::Audio)->*mut ffmpeg_sys_next::AVBufferRef{unsafe{(**(*f.as_ptr()).side_data).buf}}
struct Held(*mut ffmpeg_sys_next::AVBufferRef);
impl Drop for Held{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_buffer_unref(&mut self.0)}}}
fn detached(s:&'static slot::Slot,id:u64)->[Held;2]{let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let one=Held(unsafe{ffmpeg_sys_next::av_buffer_ref(buffer(&f))});assert!(!one.0.is_null());drop(f);let two=Held(unsafe{ffmpeg_sys_next::av_buffer_ref(one.0)});assert!(!two.0.is_null());[one,two]}
#[test]
fn frame_backing_production_actual_payload_buffer_reference(){
 fb::sizes().unwrap();assert_eq!(size_of::<fb::Backings>(),1568);assert_eq!(size_of::<slot::Slot>(),30632);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);let observed=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));let seen=observed.clone();fb::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some((35,Box::new(move||{assert_eq!(counts(s),[(10,1,0),(88,1,0),(64,1,0)]);seen.store(true,std::sync::atomic::Ordering::SeqCst);})))) ;assert_eq!(read(s,id,64).0,OK);assert!(observed.load(std::sync::atomic::Ordering::SeqCst));assert!(s.counts().frame_backing.counters.iter().all(|c|c.creates>0));assert_eq!(s.close(id),OK);assert!(s.counts().frame_backing.retired());for c in s.counts().frame_backing.counters{assert_eq!(c.creates,c.frees);}
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let source=sd(packet(s,id));let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);assert_eq!(counts(s),[(10,1,0),(88,1,0),(64,1,0)]);assert_eq!(unsafe{(*buffer(&f)).size},10);assert!(unsafe{ffmpeg_sys_next::av_buffer_get_opaque(buffer(&f))}.is_null());assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_is_writable(buffer(&f))},1);assert_eq!(unsafe{std::slice::from_raw_parts((*buffer(&f)).data,10)},unsafe{std::slice::from_raw_parts(source.0,10)});drop(f);assert!(s.counts().frame_backing.retired());assert_eq!(s.close(id),OK);
 println!("FRAME_BACKING_PRODUCTION ordinary_selected_decode_executed_actual_data10_Buffer88_reference64=true allocation_order_data_Buffer_reference_then_array_descriptor=true public_layout_default_free_opaque_unchanged=true no_forced_production_copy=true");
}
#[test]
fn frame_backing_actual_constructor_failures_and_panics(){
 for site in [33,34,35]{for mode in 0..6{let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let mut f=frame();let before=s.test_publication(id).unwrap();let bytes=[10usize,88,64][(site-33)as usize];
 match mode{0=>fb::REFUSE_RESERVE.with(|v|v.set(site)),1|2=>{fb::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some((site,Box::new(move||unsafe{ffmpeg_sys_next::av_max_alloc(bytes-1)}))));fb::AFTER_NULL.with(|h|*h.borrow_mut()=Some((site,Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}))));if mode==2{fb::REFUSE_ROLLBACK.with(|v|v.set(site));}},3=>fb::REFUSE_COMMIT.with(|v|v.set(site)),4=>fb::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some((site,Box::new(||panic!("backing reserve panic"))))),_=>fb::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some((site,Box::new(||panic!("backing commit panic")))))}
 let code=descriptor(s,id,&mut f);unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};assert_eq!(code,if mode>=3{POISONED}else{LIMIT},"site{site} mode{mode}");assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(unsafe{(*f.as_ptr()).nb_side_data},0);assert!(unsafe{(*f.as_ptr()).side_data}.is_null());assert!(s.counts().frame_descriptor.retired());assert!(s.counts().frame_array.retired());if matches!(mode,1|2){assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-12);}
 drop(f);let _=s.close(id);let c=s.counts();let mut expected=[(0,0,0);3];if mode>=2{expected[(site-33)as usize]=(bytes,1,usize::from(mode!=5));}assert_eq!(counts(s),expected,"closed site{site} mode{mode}");if mode==3||mode==5{assert_eq!(c.frame_backing.counters[(site-33)as usize].pending_frees,1);}let _=s.close(id);assert_eq!(s.counts(),c);
 }}println!("FRAME_BACKING_FAILURE all_three_actual_malloc_sites_NULL_and_reserve_rollback_commit_panics=true native_minus12_priority_on_real_NULL=true exact_failed10_or88_or64_only_retained_no_repeat_free=true no_publication=true");
}
#[test]
fn frame_backing_six_roots_twelve_refs_two_retired_and_live_lineages(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let old=s.counts().packet.current_nonce;let mut held=Vec::new();for _ in 0..3{held.extend(detached(s,id));}assert_eq!(counts(s),[(30,3,0),(264,3,0),(384,6,0)]);assert!(s.counts().frame_descriptor.retired());assert!(s.counts().frame_array.retired());unsafe{ffmpeg_sys_next::av_packet_unref(packet(s,id));}retire_parent(s,id);assert!(s.counts().packet.retired());assert!(s.counts().packet_properties.retired());assert!(s.counts().packet_skip.retired());
 assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),OK);fetch(s,id);let current=s.counts().packet.current_nonce;assert_ne!(old,current);for _ in 0..3{held.extend(detached(s,id));}assert_eq!(counts(s),[(60,6,0),(528,6,0),(768,12,0)]);let before=s.counts().frame_backing;let mut fourth=frame();assert_eq!(descriptor(s,id,&mut fourth),LIMIT);assert_eq!(s.counts().frame_backing,before);assert!(unsafe{(*fourth.as_ptr()).side_data}.is_null());drop(fourth);let extra=unsafe{ffmpeg_sys_next::av_buffer_ref(held.last().unwrap().0)};assert!(extra.is_null());assert_eq!(s.counts().frame_backing,before);
 let new_rows=before.rows.iter().filter(|r|r.nonce==current).copied().collect::<Vec<_>>();for h in held.drain(..6){drop(h);}assert!(s.counts().frame_backing.nonce_retired(old));assert_eq!(s.counts().frame_backing.rows.iter().filter(|r|r.nonce==current).copied().collect::<Vec<_>>(),new_rows);drop(held);let _=s.close(id);assert!(s.counts().frame_backing.retired());
 println!("FRAME_BACKING_PRESSURE actual_two_lineages_three_roots_and_six_refs_each_request_total1356=true old_payloads_and_refs_survive_parent_retirement_and_new_namespace=true fourth_root_and_third_ref_refused_before_allocator=true old_final_credit_preserves_live_new_rows=true");
}
#[test]
fn frame_backing_generic_cow_and_realloc_successors_unadmitted(){
 let(mut m,s,id)=setup();let _close=Close(s,id);let _reset=ResetLimit;open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let data=unsafe{std::slice::from_raw_parts((*buffer(&f)).data,10).to_vec()};let mut q=Held(unsafe{ffmpeg_sys_next::av_buffer_ref(buffer(&f))});assert!(!q.0.is_null());let original=q.0;let before=s.counts().frame_backing;unsafe{ffmpeg_sys_next::av_max_alloc(1);}assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_make_writable(&mut q.0)},-12);unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024);}assert_eq!(q.0,original);assert_eq!(s.counts().frame_backing,before);assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_make_writable(&mut q.0)},0);assert_eq!(counts(s),[(10,1,0),(88,1,0),(64,1,0)]);assert_eq!(unsafe{std::slice::from_raw_parts((*q.0).data,10)},data);assert!(unsafe{ffmpeg_sys_next::av_buffer_get_opaque(q.0)}.is_null());drop(q);
 let mut q=Held(unsafe{ffmpeg_sys_next::av_buffer_ref(buffer(&f))});let original=q.0;let before=s.counts().frame_backing;unsafe{ffmpeg_sys_next::av_max_alloc(19);}assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_realloc(&mut q.0,20)},-12);unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024);}assert_eq!(q.0,original);assert_eq!(s.counts().frame_backing,before);assert_eq!(unsafe{ffmpeg_sys_next::av_buffer_realloc(&mut q.0,20)},0);assert_eq!(unsafe{(*q.0).size},20);assert_eq!(unsafe{std::slice::from_raw_parts((*q.0).data,10)},data);assert_eq!(counts(s),[(10,1,0),(88,1,0),(64,1,0)]);assert_eq!(s.counts().frame_backing.counters[0].creates,1);drop(q);drop(f);assert!(s.counts().frame_backing.retired());assert_eq!(s.close(id),OK);
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);unsafe{let sd=*(*f.as_mut_ptr()).side_data;(*(*sd).buf).data=(*(*sd).buf).data.add(2);(*(*sd).buf).size=8;(*sd).data=(*(*sd).buf).data;(*sd).size=8;}assert_eq!(counts(s),[(10,1,0),(88,1,0),(64,1,0)]);fb::AFTER_FREE.with(|h|*h.borrow_mut()=Some((33,Box::new(move||{assert_eq!(s.counts().frame_backing.counts(33),(10,1,0));}))));drop(f);assert!(s.counts().frame_backing.retired());assert_eq!(s.close(id),OK);
 println!("FRAME_BACKING_TRANSFER actual_generic_COW_and_realloc_NULL_preserve_original_owned_ref_and_data=true success_copies_then_retires_original_reference_only_new_origin_unadmitted=true original_request10_retained=true");
}
#[test]
fn frame_backing_stale_identity_and_post_hold_credit_guard(){
 let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let c=s.counts();let row=*c.frame_backing.rows.iter().find(|r|!r.retired()).unwrap();let raw=(s.owner(id).ledger as *const backing::Ledger).cast_mut().cast();for site in [33,34,35]{let ticket=match site{33=>row.data,34=>row.buffer,_=>row.refs.iter().copied().find(|t|t.status==2).unwrap()};for(g,n,parent)in[(c.generation+1,row.nonce,row.parent),(c.generation,row.nonce+1,row.parent),(c.generation,row.nonce,row.parent+8)]{assert_eq!(unsafe{fb::event(raw,g,n,parent,site,6,ticket.pointer,ticket.counts.bytes)},POISONED);assert_eq!(s.counts(),c);}
 for changed in 0..3{let l=std::sync::Arc::new(backing::Ledger(std::sync::Mutex::new(c),crate::aac_tx::Family::new(),crate::reqopt_native::Storage::new()));let held=l.clone();let i=c.packet.rows.iter().position(|r|r.nonce==row.nonce&&r.parent==row.parent).unwrap();let mut expected=c;match changed{0=>expected.generation+=1,1=>expected.packet.rows[i].nonce+=1,_=>expected.packet.rows[i].parent+=8};fb::AFTER_FREE.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{let mut c=held.0.lock().unwrap();match changed{0=>c.generation+=1,1=>c.packet.rows[i].nonce+=1,_=>c.packet.rows[i].parent+=8}}))));assert_eq!(unsafe{fb::event(std::sync::Arc::as_ptr(&l).cast_mut().cast(),c.generation,row.nonce,row.parent,site,6,ticket.pointer,ticket.counts.bytes)},POISONED);assert_eq!(l.counts(),expected);}}
 drop(f);assert_eq!(s.close(id),OK);println!("FRAME_BACKING_STALE incoming_generation_nonce_parent_reject_without_mutation=true synthetic_all_three_post_free_hold_identity_changes_reject_before_credit=true");
}
#[test]
fn frame_backing_credit_failure_then_actual_packet_reserve_priority(){
 for site in [33,34,35]{let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fetch(s,id);let p=packet(s,id);let mut f=frame();assert_eq!(descriptor(s,id,&mut f),OK);let held=Held(unsafe{ffmpeg_sys_next::av_buffer_ref((*p).buf)});assert!(!held.0.is_null());let publication=s.test_publication(id).unwrap();fb::REFUSE_CREDIT.with(|v|v.set(site));drop(f);let fault=s.counts().packet.retirement.unwrap();assert!(fault.message.starts_with("Frame backing"));let mut native=0;assert_eq!(s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().test_packet_writable_priority(&mut native)}.map(|_|OK)),POISONED);assert_eq!(native,-12);assert_eq!(s.diagnostic(id).unwrap().fault,Some(fault));assert_eq!(s.test_publication(id).unwrap(),publication);drop(held);assert_eq!(s.close(id),POISONED);let c=s.counts();let mut expected=[(0,0,0);3];expected[(site-33)as usize]=([10,88,64][(site-33)as usize],1,0);assert_eq!(counts(s),expected);assert!(c.frame_array.retired());assert!(c.frame_descriptor.retired());assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);}
 println!("FRAME_BACKING_PRIORITY actual_selected_property_free_refused10_or88_or64_then_actual_Packet_reserve_native_minus12_preserves_original_fault=true no_publication_or_repeat_free=true");
}
#[test]
fn frame_backing_ordinary_read_retirement_fault_fences_publication(){
 for site in [33,34,35]{let(mut m,s,id)=setup();let _close=Close(s,id);open(&mut m,s,id);fb::REFUSE_CREDIT.with(|v|v.set(site));let mut failed=false;for _ in 0..40{let before=s.test_publication(id).unwrap();let(status,_,_)=read(s,id,64);if status==OK{continue;}assert_eq!(status,POISONED);assert_eq!(s.test_publication(id).unwrap(),before);let fault=s.counts().packet.retirement.unwrap();assert_eq!(s.diagnostic(id).unwrap().fault,Some(fault));let counts=s.counts();assert_eq!(read(s,id,64).0,POISONED);assert_eq!(s.counts(),counts);failed=true;break;}assert!(failed,"ordinary skip backing credit injection reached site{site}");assert_eq!(s.close(id),POISONED);let c=s.counts();let mut expected=[(0,0,0);3];expected[(site-33)as usize]=([10,88,64][(site-33)as usize],1,0);assert_eq!(counts(s),expected);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);}
 println!("FRAME_BACKING_PUBLICATION ordinary_unforced_decode_actual_final_free_refusal_preserves_original_fault_and_failed_call_position_revision=true sticky_rejection_no_later_native_work=true");
}

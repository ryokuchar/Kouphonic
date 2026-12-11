//! Opaque external source lifecycle; original C6 and final checks retained.
use kouphonic_ffmpeg_abi::*;
use std::{cell::Cell,sync::{Mutex,atomic::{AtomicU64,Ordering}},mem::{size_of,align_of}};
#[derive(Clone,Copy)]struct Binding{host:HostSourceV1,source:Source,id:u64}
thread_local!{static HOST:Cell<Option<Binding>>=const{Cell::new(None)};}
struct Ticket{nonce:u64,binding:Binding,closed:Option<crate::source_final::ClosedSource>}
static TICKET:Mutex<Option<Ticket>>=Mutex::new(None);
static NEXT:AtomicU64=AtomicU64::new(0);
static ACTIVE:AtomicU64=AtomicU64::new(0);
pub(crate) const fn static_bytes()->usize{size_of::<Mutex<Option<Ticket>>>()+size_of::<AtomicU64>()*2}
pub(crate) const fn tls_payload_bytes()->usize{size_of::<Cell<Option<Binding>>>()}
pub(crate) fn blocks_reuse()->bool{ACTIVE.load(Ordering::Acquire)!=0}
fn base()->Api{unsafe{crate::source_publication::same_link_playback_api()}}
fn validate(id:u64,action:u32)->Result<Binding,u32>{
 let b=HOST.with(Cell::get).filter(|b|b.id==id&&ACTIVE.load(Ordering::Acquire)==id).ok_or(POISONED)?;
 if matches!(action,2|3|6)&&b.host.kind!=1{return Err(POISONED);}
 let status=unsafe{b.host.validate.unwrap()(b.host.context,&b.source,action)};if status==OK{Ok(b)}else{Err(status)}
}
unsafe extern "C" fn open(host:*const HostSourceV1,source:*const Source,kind:u32,out:*mut u64)->u32{crate::boundary(||{
 if host.is_null()||source.is_null()||out.is_null()||host as usize%align_of::<HostSourceV1>()!=0||source as usize%align_of::<Source>()!=0||out as usize%8!=0{return INVALID;}
 let h=unsafe{*host};let s=unsafe{*source};if h.size!=32||h.version!=1||h.context.is_null()||h.validate.is_none()||h.kind>1||h.reserved!=0{return INVALID;}
 if blocks_reuse(){return BUSY;}
 // ACTIVE clears only after the original final proof and native release. A
 // finalizer on another thread can leave nonowning metadata in this old TLS.
 HOST.with(|v|v.set(None));
 let status=unsafe{h.validate.unwrap()(h.context,&s,0)};if status!=OK{return status;}
 let status=unsafe{base().open.unwrap()(source,kind,out)};if status==OK{let id=unsafe{*out};ACTIVE.store(id,Ordering::Release);HOST.with(|v|v.set(Some(Binding{host:h,source:s,id})));if h.kind==1{crate::native_heap::task_open(id,crate::reqopt_authority::current_thread());}}status
})}
unsafe extern "C" fn denied_open(_s:*const Source,_k:u32,_o:*mut u64)->u32{POISONED}
unsafe extern "C" fn seek(id:u64,frame:u64)->u32{crate::boundary(||match validate(id,6){Ok(_)=>unsafe{base().seek.unwrap()(id,frame)},Err(e)=>e})}
unsafe extern "C" fn info(id:u64,i:*mut StreamInfo,s:*mut Spec)->u32{crate::boundary(||match validate(id,1){Ok(_)=>unsafe{base().stream_info.unwrap()(id,i,s)},Err(e)=>e})}
unsafe extern "C" fn read(id:u64,p:*mut Pcm,s:*mut Spec)->u32{crate::boundary(||match validate(id,2){Ok(_)=>unsafe{base().read.unwrap()(id,p,s)},Err(e)=>e})}
unsafe extern "C" fn drain(id:u64,p:*mut Pcm,s:*mut Spec)->u32{crate::boundary(||match validate(id,3){Ok(_)=>unsafe{base().drain.unwrap()(id,p,s)},Err(e)=>e})}
unsafe extern "C" fn close(id:u64)->u32{crate::boundary(||match validate(id,4){Ok(_)=>unsafe{base().close.unwrap()(id)},Err(e)=>e})}
unsafe extern "C" fn closed(id:u64,source:*const Source,out:*mut u64)->u32{crate::boundary(||{
 if source.is_null()||out.is_null()||source as usize%align_of::<Source>()!=0||out as usize%8!=0{return INVALID;}
 let s=unsafe{*source};let Ok(b)=validate(id,5)else{return POISONED};if !same(s,b.source)||!crate::OWNER.external_closed_identity(id,s){return POISONED;}
 let Ok(mut slot)=TICKET.lock()else{return POISONED};if slot.is_some(){return BUSY;}
 let nonce=match NEXT.fetch_update(Ordering::AcqRel,Ordering::Acquire,|v|v.checked_add(1)){Ok(v)=>v+1,Err(_)=>return LIMIT};
 let closed=if crate::OWNER.external_view().0==0{None}else{match crate::OWNER.closed_source_receipt(id,s){Ok(c)=>Some(c),Err(e)=>return e}};
 *slot=Some(Ticket{nonce,binding:b,closed});unsafe{*out=nonce};OK
})}
fn same(a:Source,b:Source)->bool{a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))}
unsafe extern "C" fn release(nonce:u64,host:*const HostFinalV1)->u32{crate::boundary(||{
 if host.is_null()||host as usize%align_of::<HostFinalV1>()!=0{return INVALID;}
 let host=unsafe{*host};if host.size!=24||host.version!=1||host.context.is_null()||host.consume.is_none(){return INVALID;}
 let Ok(mut slot)=TICKET.lock()else{return POISONED};let Some(t)=slot.as_ref().filter(|t|t.nonce==nonce)else{return POISONED};let b=t.binding;
 if ACTIVE.load(Ordering::Acquire)!=b.id||!crate::OWNER.external_closed_identity(b.id,b.source)||!crate::native_heap::source_retired(b.id){return POISONED;}
 let challenge=FinalChallengeV1{size:64,version:1,ticket:nonce,native_id:b.id,source:b.source,host_context:b.host.context};
 let status=unsafe{host.consume.unwrap()(host.context,&challenge)};if status!=OK{return status;}
 let status=if let Some(c)=&t.closed{c.slot.release_original_source(c.id,c.key,c.thread)}else{OK};
 if status==OK{if b.host.kind==1&&!crate::native_heap::task_close(b.id){return POISONED;}slot.take();ACTIVE.store(0,Ordering::Release);HOST.with(|v|v.set(None));}status
})}
unsafe extern "C" fn state(out:*mut LifecycleStateV1)->u32{crate::boundary(||{
 if out.is_null()||out as usize%align_of::<LifecycleStateV1>()!=0{return INVALID;}
 let (rc,work,generation)=crate::OWNER.external_view();let ticket=match TICKET.lock(){Ok(v)=>v.as_ref().map_or(0,|t|t.nonce),Err(_)=>return POISONED};
 let value=LifecycleStateV1{size:120,version:1,rc,work,generation,ticket,layout:crate::reqopt_source_authority_layout().map(|v|v as u64),extra_static_bytes:static_bytes()as u64};unsafe{*out=value};OK
})}
/// # Safety
/// Valid disjoint aligned caller storage and trusted original host owners. Host
/// callbacks must retain live opaque contexts and consume actual typed receipts.
/// No numerical, production, resource or arbitrary-pointer safety is conferred.
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_ffmpeg_lifecycle_v1(version:u32,bytes:u32,out:*mut LifecycleV1)->u32{crate::boundary(||{
 if version!=1||bytes!=120||out.is_null()||out as usize%align_of::<LifecycleV1>()!=0{return INVALID;}
 let mut api=base();api.open=Some(denied_open);api.seek=Some(seek);api.stream_info=Some(info);api.read=Some(read);api.drain=Some(drain);api.close=Some(close);
 unsafe{*out=LifecycleV1{size:120,version:1,api,open_source:Some(open),closed:Some(closed),release:Some(release),state:Some(state)}};OK
})}

// GPL-3.0-only. Same-link scoped metadata initialization. No external ABI grant.
use crate::{backing::{Ledger,Owner},decode::{Decoder,Fault},reqopt_authority as a,State};
use kouphonic_ffmpeg_abi::*;
use std::{cell::Cell,mem::size_of};
#[derive(Clone,Copy)]struct Key{source:Source,kind:u32,id:u64,ledger:usize}
thread_local!{static ATTACHED:Cell<Option<Key>>=const{Cell::new(None)};static INFO:Cell<Option<Key>>=const{Cell::new(None)};}
pub(crate) const fn tls_payload_bytes()->usize{2*size_of::<Cell<Option<Key>>>()}
fn same(a:Source,b:Source)->bool{a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&
    matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))}
fn key(o:Owner,s:Source,kind:u32)->bool{INFO.with(|v|v.get().is_some_and(|k|k.id==o.generation&&k.ledger==o.ledger as *const Ledger as usize&&k.kind==kind&&same(k.source,s)))}
pub(crate) fn permits(l:&Ledger,g:u64,f:a::Family)->bool{INFO.with(|v|v.get().is_some_and(|k|
    k.ledger==l as *const Ledger as usize&&k.id==g&&f.key.generation==g&&f.work==a::COMPLETE&&f.rc_mask==63&&f.adapter_closed==0&&
    f.thread==a::current_thread()&&f.rust_thread==Some(std::thread::current().id())&&f.borrow_live==0&&
    f.primary.or(f.accounting).or(f.retirement).is_none()&&f.key.context==k.source.context as usize&&
    f.key.read_at==k.source.read_at.map_or(0,|f|f as usize)&&f.key.flags==k.source.flags&&f.key.length==k.source.length&&f.key.kind==k.kind))}
pub(crate) fn initialize(o:Owner,s:Source,kind:u32)->Result<Decoder,Fault>{
    if !key(o,s,kind){return Decoder::with_owner(s,o,kind);}
    let cap=a::attach(o.ledger,o.generation,s,kind)?;crate::reqopt_c6::prepare(o,s,kind,cap)
}
pub(crate) fn validate(o:Owner,state:&mut State)->Result<(),Fault>{
    if !key(o,state.source,state.kind){return Ok(());}
    let cap={let c=o.ledger.0.lock().map_err(|_|Fault::new(POISONED,"Metadata publication mutex"))?;
        if !permits(o.ledger,o.generation,c.reqopt){return Err(Fault::new(POISONED,"Original metadata Work incomplete"));}a::cap(o.ledger,c.reqopt)};
    state.decoder.as_mut().ok_or(Fault::new(POISONED,"Original metadata decoder absent"))?.reqopt_c6_validate(&cap)?;Ok(())
}
unsafe extern "C" fn open(source:*const Source,kind:u32,out:*mut u64)->u32{
    if ATTACHED.with(|v|v.get().is_some()){if !out.is_null(){unsafe{*out=0;}}return BUSY;}
    let status=unsafe{crate::open(source,kind,out)};
    if status==OK{ATTACHED.with(|v|v.set(Some(Key{source:unsafe{*source},kind,id:unsafe{*out},ledger:crate::OWNER.publication_ledger()})));}status
}
struct Scope;impl Drop for Scope{fn drop(&mut self){INFO.with(|v|v.set(None));}}
unsafe extern "C" fn info(id:u64,out:*mut StreamInfo,spec:*mut Spec)->u32{
    let Some(key)=ATTACHED.with(Cell::get).filter(|k|k.id==id)else{return POISONED};
    if INFO.with(|v|v.get().is_some()){return BUSY;}
    INFO.with(|v|v.set(Some(key)));let _scope=Scope;unsafe{crate::stream_info(id,out,spec)}
}
unsafe extern "C" fn close(id:u64)->u32{
    let status=unsafe{crate::close(id)};if status==OK{ATTACHED.with(|v|{if v.get().is_some_and(|k|k.id==id){v.set(None);}});}status
}
/// # Safety
/// Trusted same-Rust-link original source owner only. No startup, module,
/// product, resource or external DLL admission is conferred by this table.
/// Caller owns serial source/inspection/task lifetime and final close receipts.
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
pub unsafe fn same_link_metadata_api()->Api{
    let mut api=Api::default();assert_eq!(unsafe{crate::kp_ffmpeg_get_api(ABI_VERSION,size_of::<Api>()as u32,&mut api)},OK);
    api.open=Some(open);api.close=Some(close);api.stream_info=Some(info);api
}

#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
unsafe extern "C" fn playback_read(id:u64,p:*mut Pcm,s:*mut Spec)->u32{scoped(id,||unsafe{crate::read(id,p,s)})}
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
unsafe extern "C" fn playback_drain(id:u64,p:*mut Pcm,s:*mut Spec)->u32{scoped(id,||unsafe{crate::drain(id,p,s)})}
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
fn scoped(id:u64,f:impl FnOnce()->u32)->u32{
 let Some(key)=ATTACHED.with(Cell::get).filter(|k|k.id==id)else{return POISONED};
 if INFO.with(|v|v.get().is_some()){return BUSY;}
 INFO.with(|v|v.set(Some(key)));let _scope=Scope;f()
}
/// # Safety
/// Same exact original source/module and serial owner requirements as metadata.
/// Additional host/task/native-source destruction and output lease proof remain
/// caller obligations. One exact initial anchor is available before PCM;
/// startup/resource/ordinary admission and broader seek qualification are absent.
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
pub unsafe fn same_link_playback_api()->Api{
 let mut api=unsafe{same_link_metadata_api()};api.read=Some(playback_read);api.drain=Some(playback_drain);api.seek=Some(playback_seek);api
}
pub(crate) fn validate_decoder(o:Owner,s:Source,kind:u32,d:&mut Decoder)->Result<(),Fault>{
 if !key(o,s,kind){return Ok(());}
 let cap={let c=o.ledger.0.lock().map_err(|_|Fault::new(POISONED,"PCM publication mutex"))?;
  if !permits(o.ledger,o.generation,c.reqopt){return Err(Fault::new(POISONED,"Original PCM Work incomplete"));}a::cap(o.ledger,c.reqopt)};
 d.reqopt_c6_validate(&cap)?;Ok(())
}

// The host seek protocol destroys the old source Box/task and opens a fresh
// native source before requesting one anchor. No completed C6 is reset, and
// no replacement constructor borrows authority from an earlier incarnation.
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
unsafe extern "C" fn playback_seek(id:u64,target:u64)->u32{scoped(id,||crate::boundary(||crate::serial(id,|owner,state|{
 if state.decoder.is_none(){return Ok(kouphonic_ffmpeg_abi::INVALID);}
 validate(owner,state)?;
 state.decoder.as_mut().unwrap().reqopt_initial_seek(target)
}))) }

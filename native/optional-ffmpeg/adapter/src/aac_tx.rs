//! GPL-3.0-only. Actual selected floating AAC-LC transform family on common/element authority.
#![allow(dead_code)]
pub mod abi;
pub(super) mod model;
pub mod protocol;
use crate::{backing::{Counts,Ledger,Owner},decode::Fault};
use abi::{CommonInput,Event,Reply,Source};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::{ffi::c_void,sync::Mutex,mem::size_of};
pub const REQUEST_GRANT:usize=protocol::GRANT;
pub const METADATA_GRANT:usize=size_of::<protocol::State>()+size_of::<protocol::Ledger>();
pub struct MetadataOwner(std::mem::ManuallyDrop<Box<protocol::Ledger>>);
impl std::ops::Deref for MetadataOwner{type Target=protocol::Ledger;fn deref(&self)->&Self::Target{&self.0}}
const ALLOCATOR:protocol::Allocation=protocol::Allocation{allocate:crate::native_heap::allocate,deallocate:crate::native_heap::deallocate};
impl Drop for MetadataOwner{fn drop(&mut self){unsafe{protocol::dispose_allocated(std::mem::ManuallyDrop::take(&mut self.0),ALLOCATOR);}}}
pub struct Family(pub Mutex<Option<MetadataOwner>>);
impl Family{pub const fn new()->Self{Self(Mutex::new(None))}pub fn retired(&self)->bool{self.0.lock().unwrap_or_else(|p|p.into_inner()).is_none()}}
unsafe extern "C"{pub fn kp_avcodec_open2_owned_v2(c:*mut ffmpeg_sys_next::AVCodecContext,codec:*const ffmpeg_sys_next::AVCodec,options:*mut *mut ffmpeg_sys_next::AVDictionary,input:*const CommonInput)->i32;fn kp_codec_common_sizes_v2(out:*mut[u32;8])->i32;fn kpt_sizes(out:*mut u32,count:u32);}
pub fn sizes()->Result<(),Fault>{let mut c=[32,2,0,0,0,0,0,0];let mut tx=[0;30];unsafe{kpt_sizes(tx.as_mut_ptr(),30)};if unsafe{kp_codec_common_sizes_v2(&mut c)}!=0||c!=[32,2,248,152,416,104,48,40]||tx[..13]!=[48,88,16,24,24,32,208,80,120,96,40,96,80]||tx[19..21]!=[320,160]||size_of::<protocol::State>()!=891776{return Err(Fault::new(POISONED,"AAC TX matched private layout"));}Ok(())}
pub fn issue(o:Owner,input:crate::common_root::Input)->Result<CommonInput,Fault>{
 sizes()?;let c=o.ledger.0.lock().unwrap_or_else(|p|p.into_inner());
 if c.generation!=o.generation||c.faulted||c.common.phase!=1||c.common.nonce!=input.nonce{return Err(Fault::new(POISONED,"AAC TX selected common authority"));}
 let mut family=o.ledger.1.0.lock().unwrap_or_else(|p|p.into_inner());if family.is_some(){return Err(Fault::new(POISONED,"AAC TX predecessor not retired"));}
 let source=Source{size:48,version:2,callback:Some(event),ledger:input.ledger,generation:input.generation,nonce:input.nonce,parent:c.common.parent};
 let allocated=unsafe{protocol::Ledger::try_new_in(2,source,ALLOCATOR)}.map_err(|site|match site{
  protocol::MetadataAllocationError::Layout=>Fault::new(POISONED,"AAC TX metadata layout"),
  protocol::MetadataAllocationError::State=>Fault::new(LIMIT,"AAC TX state allocation"),
  protocol::MetadataAllocationError::Controller=>Fault::new(LIMIT,"AAC TX controller allocation"),
 })?;
 *family=Some(MetadataOwner(std::mem::ManuallyDrop::new(allocated)));
 #[cfg(test)] NEXT.with(|v|{if let Some(control)=v.borrow_mut().take(){family.as_ref().unwrap().set_controls(control);}});
 Ok(CommonInput{size:48,version:2,common:input.event,tx:Some(event),ledger:input.ledger,generation:input.generation,nonce:input.nonce})
}
pub fn phase_locked(l:&Ledger,phase:u32){if let Some(p)=l.1.0.lock().unwrap_or_else(|x|x.into_inner()).as_ref(){p.phase(if phase==3{3}else if phase==2{2}else{4});}}
pub fn element_commit(l:&Ledger,c:&Counts,slot:usize,pointer:usize)->bool{
 let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());let Some(p)=family.as_ref()else{return true};
 let mut s=p.state.lock().unwrap_or_else(|p|p.into_inner());let source=s.header.source;
 if !crate::common_root::matches(c,source.generation,source.nonce,source.parent)||slot>=256||pointer==0||s.elements.slots[slot]!=0||s.roots[9+slot*2..11+slot*2].iter().any(|r|r.state!=0){return false;}
 let Some(id)=s.elements.next.checked_add(1).filter(|x|*x!=0)else{return false};s.elements.next=id;s.elements.slots[slot]=id;p.element_pointers.lock().unwrap()[slot]=pointer;true
}
pub fn element_retire(l:&Ledger,slot:usize,pointer:usize)->bool{
 let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());let Some(p)=family.as_ref()else{return true};let mut s=p.state.lock().unwrap_or_else(|p|p.into_inner());
 if slot>=256||s.roots[9+slot*2..11+slot*2].iter().any(|r|r.state!=0)||p.element_pointers.lock().unwrap()[slot]!=pointer{return false;}
 s.elements.slots[slot]=0;p.element_pointers.lock().unwrap()[slot]=0;true
}
pub fn parent_freed(l:&Ledger)->bool{let mut family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());if family.as_ref().is_some_and(|p|!p.clean()){return false;}*family=None;crate::native_heap::healthy()}
pub fn count(l:&Ledger,kind:u32)->usize{let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());family.as_ref().map_or(0,|p|p.state.lock().unwrap().tickets.iter().filter(|t|t.state!=0&&t.kind==kind).count())}
pub fn fault(l:&Ledger,cleanup:bool)->Option<Fault>{let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());let p=family.as_ref()?;let s=p.state.lock().unwrap_or_else(|p|p.into_inner());let record=if s.header.operation_result.origin==1&&!cleanup{return None}else if s.header.primary.fault.is_some(){s.header.primary}else{s.header.retirement};record.fault.map(|f|Fault{status:POISONED,cause:f.cause,native:f.native,message:"AAC TX ownership"})}
unsafe extern "C" fn event(raw:*mut c_void,input:*const Event,output:*mut Reply)->u32{
 if raw.is_null()||input.is_null()||output.is_null(){return 1;}let e=unsafe{*input};unsafe{output.write(Reply{size:80,version:2,status:1,..Reply::default()})};
 let l=unsafe{&*raw.cast::<Ledger>()};std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,e,output))).unwrap_or(1)
}
fn bound(c:&Counts,e:&Event)->bool{e.size==208&&e.version==2&&crate::common_root::matches(c,e.generation,e.nonce,e.parent)}
fn process(l:&Ledger,e:Event,output:*mut Reply)->u32{
 // Work and cleanup use one exact original ledger. A retained family is never replaced on failure.
 let mut c=l.0.lock().unwrap_or_else(|p|p.into_inner());if !bound(&c,&e){return 1;}
 let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());let Some(p)=family.as_ref()else{return 1};
 if matches!(e.action,1|2|4|6|9|18|21|22)&&(c.faulted||!matches!(c.common.phase,2|3)){return 1;}
 if e.action==22{
  if !matches!(e.role,10|11)||e.pointer==0||e.tree!=0||e.array!=0||e.occupant!=0||e.attempt!=0||e.serial!=0||e.predecessor!=0||e.logical!=0||e.physical!=0||e.flags!=0{return 1;}
  let Some(slot)=c.aac_elements.rows.iter().position(|t|t.status==2&&t.pointer==e.pointer&&t.counts.bytes==crate::aac_elements::REQUEST)else{return 1};
  let s=p.state.lock().unwrap();let id=s.elements.slots[slot];if id==0||p.element_pointers.lock().unwrap()[slot]!=e.pointer{return 1;}
  unsafe{output.write(Reply{size:80,version:2,serial:id,tree:slot as u64,..Reply::default()})};return 0;
 }
 if e.action==protocol::ROOT_BEGIN&&e.role>=10{
  if e.start_nb>=256{return 1;}let t=c.aac_elements.rows[e.start_nb as usize];if t.status!=2||t.pointer!=e.pointer||t.counts.bytes!=crate::aac_elements::REQUEST{return 1;}
 }
 #[cfg(feature="backend-verification")]
 if e.action==protocol::CREDIT{
  let stamp={let s=p.state.lock().unwrap();if s.validate_common(&e).and_then(|_|s.precheck(&e)).is_err(){return 1;}s.stamp(&e)};
  drop(family);drop(c);
  let refused=crate::s1a_verification::after_stream_objects_free(e.generation,97+e.kind);
  c=l.0.lock().unwrap_or_else(|p|p.into_inner());if !bound(&c,&e){return 1;}
  let family=l.1.0.lock().unwrap_or_else(|p|p.into_inner());let Some(p)=family.as_ref()else{return 1};
  {let s=p.state.lock().unwrap();if !s.stable(&e,stamp)||s.precheck(&e).is_err(){return 1;}}
  if refused{p.set_controls(protocol::Controls{refuse_action:protocol::CREDIT,refuse_kind:e.kind,..protocol::Controls::default()});}
  return dispatch_locked(&mut c,p,e,output);
 }
 dispatch_locked(&mut c,p,e,output)
}
fn dispatch_locked(c:&mut Counts,p:&protocol::Ledger,e:Event,output:*mut Reply)->u32{
 let code=unsafe{protocol::callback((p as *const protocol::Ledger).cast_mut().cast(),&e,output)};
 let s=p.state.lock().unwrap_or_else(|p|p.into_inner());if s.header.flags!=0{
  c.faulted=true;let f=s.header.primary.fault.or(s.header.retirement.fault);if let Some(f)=f{let fault=Fault{status:POISONED,cause:f.cause,native:f.native,message:"AAC TX ownership"};
   if e.action==protocol::CALL_END&&e.parent_attempt==0&&unsafe{(*output).result.origin}==2{c.common.primary.get_or_insert(fault);}
   if matches!(e.action,protocol::CREDIT|protocol::ROLLBACK){c.common.retirement.get_or_insert(fault);c.first_codec_retirement.get_or_insert(fault);}
  }
 }
 #[cfg(test)] if code==0&&e.action==protocol::RESERVE{NULL_KIND.with(|v|{if v.get()==e.kind{v.set(0);unsafe{ffmpeg_sys_next::av_max_alloc(1);}}});}
 code
}
#[cfg(test)]std::thread_local!{pub static NEXT:std::cell::RefCell<Option<protocol::Controls>>=const{std::cell::RefCell::new(None)};pub static NULL_KIND:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};}


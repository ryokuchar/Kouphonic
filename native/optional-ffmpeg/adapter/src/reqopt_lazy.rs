// GPL-3.0-only. Explicit real Slot lazy Open; never an ordinary dispatch caller.
use crate::{backing::{Owner,Ledger},decode::{Decoder,Fault},reqopt_authority as a,reqopt_native as n};
use a::Cap;use kouphonic_ffmpeg_abi::{Source,OK,LIMIT,POISONED,UNSUPPORTED};
pub type Selected=(i32,crate::mp4_presentation::Aac,crate::aac_configuration::Configuration);
#[derive(Clone,Copy)]pub struct Ref{pub owner:Owner,pub canonical:Cap,pub mode:u32}
// Read-only observations recover the same underlying fields as Counts consumers.
// Keep each original observation separate; no mutex guard escapes into callbacks.
fn read<T:Copy>(l:&Ledger,project:impl FnOnce(&crate::backing::Counts)->T)->T{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());project(&c)}
fn err(s:&'static str)->Fault{Fault::new(POISONED,s)}
pub(super) fn charge(r:Ref)->Result<(),Fault>{crate::reqopt_work::charge(r.owner.ledger,crate::reqopt_work::GUARD)?;let b=a::borrow(r.owner.ledger,&r.canonical)?;let code=a::consume(r.owner.ledger,&b,8,4096);let end=a::returned(r.owner.ledger,&b);if code!=OK||end!=OK{return Err(Fault::new(if code==LIMIT{LIMIT}else{POISONED},"Source constructor control allowance"));}Ok(())}
fn check(r:Ref,s:Source)->Result<(),Fault>{crate::reqopt_work::charge(r.owner.ledger,crate::reqopt_work::GUARD)?;let c=r.owner.ledger.0.lock().map_err(|_|err("Source constructor mutex"))?;let f=c.reqopt;if s.size!=std::mem::size_of::<Source>()as u32||!a::matches(r.owner.ledger,c.generation,f,&r.canonical)||f.thread!=a::current_thread()||(s.context as usize,s.length,s.read_at.map(|p|p as usize).unwrap_or(0),s.flags)!=(f.key.context,f.key.length,f.key.read_at,f.key.flags){return Err(err("Original lazy source changed"));}Ok(())}
pub fn bind(r:Ref,s:Source,raw:Option<Selected>,parent:*mut ffmpeg_sys_next::AVFormatContext)->Result<(),Fault>{
 check(r,s)?;let l=r.owner.ledger;
 {let c=l.0.lock().map_err(|_|err("Positive source binding mutex"))?;let f=c.reqopt;let d=c.format_default;
  if c.faulted||parent.is_null()||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||d.parent!=parent as usize||d.phase!=3||!d.work_done||d.nonce==0||d.primary.or(d.retirement).is_some()||f.positive_active!=0{return Err(err("Actual positive Format/default authority"));}
  if f.constructors==0{if raw.is_some(){return Err(err("First source constructor literal forbidden"));}}
  else if f.constructors!=1||f.positive_ended!=1||raw.is_none()||raw!=f.selected||d.nonce<=f.default_nonce{return Err(err("Second source constructor binding"));}
 }
 charge(r)?;
 let positive={let mut c=l.0.lock().map_err(|_|err("Positive source commit mutex"))?;let serial=c.reqopt.positive_serial.checked_add(1).ok_or(err("Positive constructor exhausted"))?;c.reqopt.positive_serial=serial;c.reqopt.positive_active=1;c.reqopt.constructors+=1;c.reqopt.default_nonce=c.format_default.nonce;c.reqopt.parent=parent as usize;a::positive_cap(l,c.reqopt)};
 if read(l,|c|c.reqopt.constructors)==2{n::initialize(l,positive)?;n::bootstrap(l)?;if r.mode==1{crate::reqopt_payload::flow(l,parent.cast())?;return Err(Fault::new(UNSUPPORTED,"Owned payload lifecycle complete; native open remains gated"));}if r.mode==2{crate::reqopt_payload::activate(l)?;n::advance(l,2)?;crate::reqopt_payload::call(l,1,0,0,crate::reqopt_payload::empty())?;}}Ok(())
}
pub fn first_retired(r:Ref,s:Source,expected:Selected)->Result<(),Fault>{
 check(r,s)?;let l=r.owner.ledger;{let c=l.0.lock().map_err(|_|err("First source retirement mutex"))?;if c.reqopt.constructors!=1||c.reqopt.positive_active!=1||!a::final_components(l,&c){return Err(err("Original source constructor not retired"));}}
 charge(r)?;let mut c=l.0.lock().map_err(|_|err("First source END mutex"))?;c.reqopt.positive_active=0;c.reqopt.positive_ended|=1;c.reqopt.selected=Some(expected);Ok(())
}
pub(super) fn end_current(r:Ref)->Result<(),Fault>{crate::reqopt_work::charge(r.owner.ledger,crate::reqopt_work::CLEANUP)?;let l=r.owner.ledger;let mut c=l.0.lock().map_err(|_|err("Positive source END mutex"))?;if c.reqopt.positive_active==0{return Ok(());}if !a::final_components(l,&c)||!c.reqopt_native.retired(){return Err(c.first_codec_retirement.or(c.format_default.retirement).or(c.format_url.retirement).unwrap_or(err("Positive source cleanup retained")));}let count=c.reqopt.constructors;c.reqopt.positive_ended|=1<<(count-1);c.reqopt.positive_active=0;Ok(())}
pub fn prepare(o:Owner,s:Source,kind:u32,cap:Cap)->Fault{prepare_inner(o,s,kind,cap,0)}
pub fn prepare_owned(o:Owner,s:Source,kind:u32,cap:Cap)->Fault{prepare_inner(o,s,kind,cap,1)}
pub fn prepare_native(o:Owner,s:Source,kind:u32,cap:Cap)->Fault{prepare_inner(o,s,kind,cap,2)}
fn prepare_inner(o:Owner,s:Source,kind:u32,cap:Cap,mode:u32)->Fault{
 let r=Ref{owner:o,canonical:cap,mode};let l=o.ledger;
 let setup=(||{l.0.lock().map_err(|_|err("Control-work reserve mutex"))?.reqopt.control.reserve()?;crate::reqopt_work::charge(l,crate::reqopt_work::TERMINAL)?;if a::request(&cap,15,0,0,2672,804608,1).0!=OK||a::request(&cap,18,1,1,160,81920,2).0!=OK{return Err(err("Source Work prepayment/begin"));}charge(r)?;Ok(())})();
 if let Err(e)=setup{let _=a::fail(l,&cap,e);return e;}
 let result=Decoder::reqopt_source(s,o,kind,r);
 let mut primary=match result{Err(e)=>Some(e),Ok(d)=>d.reqopt_retire().err()};
 #[cfg(test)]n::BEFORE_LATE.with(|h|{if let Some(h)=h.borrow_mut().take(){h(l);}});
 if mode==2{if let Err(e)=crate::reqopt_payload::cleanup(l){l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt.retirement.get_or_insert(e);primary.get_or_insert(e);}}
 let (initialized,phase)=read(l,|c|(c.reqopt_native.initialized,c.reqopt_native.current.phase));
 if primary.is_none()&&initialized!=0&&phase==n::LIVE{if let Err(e)=n::probe(l){primary.get_or_insert(e);}}
 if let Err(e)=n::finish(l){l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt.retirement.get_or_insert(e);primary.get_or_insert(e);}
 if let Err(e)=end_current(r){l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt.retirement.get_or_insert(e);primary.get_or_insert(e);}
 if mode==2&&primary.is_none()&&read(l,|c|c.reqopt.block)==8&&read(l,|c|c.reqopt.positive_active)==0{let sequence=read(l,|c|c.reqopt.sequence)+1;if a::request(&cap,18,8,2,0,0,sequence).0!=0{primary=Some(err("Original block8 END"));}}
 let primary=primary.unwrap_or(Fault::new(UNSUPPORTED,"Owned corridor incomplete; provisional decoder retired"));
 let _=crate::reqopt_work::charge(l,crate::reqopt_work::CLEANUP);let _=a::fail(l,&cap,primary);primary
}

#[cfg(test)]mod preparation_projection_tests{use super::*;include!("preparation_projection_tests.rs");}

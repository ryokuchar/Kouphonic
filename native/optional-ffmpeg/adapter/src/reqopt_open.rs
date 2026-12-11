// GPL-3.0-only. Test-only original Open lifetime; never a production credential.
use crate::{backing::Owner,decode::Fault,format_root::FormatRoot};
use kouphonic_ffmpeg_abi::{Source,POISONED,LIMIT};
use crate::reqopt_runtime as r;
use std::sync::atomic::{AtomicU64,Ordering};
pub type Selected=(i32,crate::mp4_presentation::Aac,crate::aac_configuration::Configuration);
static EPOCH:AtomicU64=AtomicU64::new(0);
fn error(s:&'static str)->Fault{Fault::new(POISONED,s)}
pub struct OpenGuard {
 source:Source,owner:Owner,pub epoch:u64,pub constructors:u32,pub positive_ends:u32,pub begins:u32,pub ends:u32,pub prepays:u32,
 pub remaining_ops:u64,pub remaining_bytes:u64,pub actual_ops:u64,pub actual_bytes:u64,
 pub old_nonce:u64,pub current_nonce:u64,pub first_ended:bool,pub selected:Option<Selected>,
 pub native:Option<r::Fixture>,pub pinned:bool,pub failed:bool,pub settled:bool,
 pub page_null:bool,pub refuse_ack:bool,pub exhaust_probe:bool,pub probe_limit:bool,pub trace:Vec<&'static str>,
}
impl OpenGuard {
 pub fn new(source:Source,owner:Owner)->Result<Self,Fault>{
  if source.context.is_null()||source.read_at.is_none()||source.flags!=0||source.length==0||owner.generation==0{return Err(error("Open source authority"));}
  let epoch=EPOCH.fetch_update(Ordering::AcqRel,Ordering::Acquire,|v|v.checked_add(1)).map_err(|_|error("Open epoch exhausted"))?+1;
  let mut s=Self{source,owner,epoch,constructors:0,positive_ends:0,begins:1,ends:0,prepays:1,remaining_ops:160,remaining_bytes:81920,actual_ops:0,actual_bytes:0,old_nonce:0,current_nonce:0,first_ended:false,selected:None,native:None,pinned:false,failed:false,settled:false,page_null:false,refuse_ack:false,exhaust_probe:false,probe_limit:false,trace:vec!["PREPAY","BEGIN1"]};
  s.charge()?;Ok(s)
 }
 pub fn check_source(&self,s:Source,o:Owner)->Result<(),Fault>{
  if s.size!=self.source.size||s.flags!=self.source.flags||s.context!=self.source.context||s.length!=self.source.length||s.read_at.map(|f|f as usize)!=self.source.read_at.map(|f|f as usize)||
   !std::ptr::eq(o.ledger,self.owner.ledger)||!std::ptr::eq(o.cancel,self.owner.cancel)||o.generation!=self.owner.generation||o.ledger.counts().generation!=o.generation{return Err(error("Changed Open source capability"));}Ok(())
 }
 fn charge(&mut self)->Result<(),Fault>{
  let ops=self.remaining_ops.checked_sub(8).ok_or(Fault::new(LIMIT,"Preparatory block1 operations"))?;
  let bytes=self.remaining_bytes.checked_sub(4096).ok_or(Fault::new(LIMIT,"Preparatory block1 bytes"))?;
  self.remaining_ops=ops;self.remaining_bytes=bytes;self.actual_ops+=8;self.actual_bytes+=4096;Ok(())
 }
 pub fn bind(&mut self,s:Source,o:Owner,selected:Option<Selected>,p:*mut ffmpeg_sys_next::AVFormatContext)->Result<(),Fault>{
  self.check_source(s,o)?;let c=o.ledger.counts();let f=c.format_default;
  if self.settled||self.pinned||c.faulted||p.is_null()||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||f.parent!=p as usize||f.phase!=3||!f.work_done||f.nonce==0||f.primary.or(f.retirement).is_some(){return Err(error("Open positive Format/default binding"));}
  if self.constructors==0 {if selected.is_some(){return Err(error("First constructor must have no literal"));}}
  else if self.constructors!=1||!self.first_ended||selected.is_none()||selected!=self.selected||f.nonce<=self.current_nonce{return Err(error("Open second constructor authority"));}
  self.charge()?;self.old_nonce=self.current_nonce;self.current_nonce=f.nonce;self.constructors+=1;self.trace.push(if self.constructors==1{"BIND1"}else{"BIND2"});
  if self.constructors==2 {
   let mut fixture=r::Fixture::new_bound(self.epoch,f.nonce,o.generation,s.context as usize as u64,1,self.remaining_ops,self.remaining_bytes,self.actual_ops,self.actual_bytes);
   if self.page_null{unsafe{ffmpeg_sys_next::av_max_alloc(1)}}
   let out=fixture.bootstrap();if self.page_null{unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}
   self.trace.push("PAGE_BOOTSTRAP1");self.native=Some(fixture);
   if out.status!=r::OK||out.native_code<0{return Err(Fault{status:if out.native_code<0||out.status==r::LIMIT{LIMIT}else{POISONED},cause:0,native:out.native_code,message:"Preparatory page bootstrap"});}
  }
  Ok(())
 }
 pub fn first_retired(&mut self,s:Source,o:Owner,selected:Selected)->Result<(),Fault>{
  self.check_source(s,o)?;let c=o.ledger.counts();
  if self.constructors!=1||self.first_ended||self.native.is_some()||c.faulted||!c.format.retired()||!c.format_default.retired()||!c.format_packets.retired()||!c.codec.retired()||c.bytes!=0||c.count!=0||c.pending!=0{return Err(error("Original first constructor not actually retired"));}
  self.charge()?;self.first_ended=true;self.positive_ends+=1;self.selected=Some(selected);self.trace.push("ACTUAL_RETIRE1");self.trace.push("CONSTRUCTOR_END1");Ok(())
 }
 pub fn settle(&mut self,success:bool)->Result<(),Fault>{
  if self.settled{return Err(error("Open cannot settle twice"));}self.failed=!success;
  if let Some(f)=self.native.as_mut(){
   let s=f.snapshot().0;
   if s.phase==r::LIVE {
    let report=f.probe(s.page.root.pointer as usize);self.trace.push("LATER_FRAME1");
    if report.status!=r::OK||report.end_status!=r::OK{self.pinned=true;}
    if self.exhaust_probe {let after=f.snapshot().0;let report=f.probe(after.page.root.pointer as usize);self.probe_limit=report.status==r::LIMIT&&report.end_status==r::OK;}
    if self.refuse_ack{f.fault(r::ACK,r::Injection::Refuse);}
    let out=f.finish();self.trace.push("LATER_FINISH1");if out.status!=r::OK{self.pinned=true;}
   }
   let after=f.snapshot().0;let st=f.diag();self.remaining_ops=after.remaining_ops;self.remaining_bytes=after.remaining_bytes;self.actual_ops=after.work.actual_ops;self.actual_bytes=after.work.actual_bytes;
   if after.borrow_active!=0||after.page.root.request!=0||after.pinned!=0||st.local_fault!=0{self.pinned=true;}
  }
  let c=self.owner.ledger.counts();if c.faulted{self.pinned=true;}
  if !success&&(!c.format.retired()||!c.format_default.retired()){self.pinned=true;}
  if self.pinned{self.trace.push("PINNED");return Err(error("Preparatory Open retained original debt"));}
  self.positive_ends=self.constructors;self.trace.push("CONSTRUCTOR_END_CURRENT");self.ends=1;self.settled=true;self.trace.push("END1_SLICE_ONLY");
  // No WORK_COMPLETE exists: payload/URL/blocks2..8 remain unimplemented.
  Ok(())
 }
}

//! Original application task, callback and File ownership across the C boundary.
//! Failure retains the actual owners and poisons this runtime; it never grants
//! replacement work from a close status or a thread-join observation alone.
use super::*;
use crate::decoder_provider::entry_retirement::*;
use crate::playback::session::serial::{TaskBinding,TaskRetirementPermit,NativeDecoderRetirementPermit,ExternalTaskWitness,NativeDecoderReservation};
use kouphonic_ffmpeg_host::{lifecycle as host,source_final::ClosedCallback};
use std::{cell::RefCell,mem::ManuallyDrop,thread::ThreadId};

struct Authority { source:abi::Source, thread:ThreadId, task:Option<ExternalTaskWitness> }
static AUTHORITY:Mutex<Option<ManuallyDrop<Box<Authority>>>>=Mutex::new(None);
thread_local! {static REFUSED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
static REFUSED_CONTEXT:u8=0;
fn same(a:abi::Source,b:abi::Source)->bool { a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&matches!((a.read_at,b.read_at),(Some(x),Some(y)) if std::ptr::fn_addr_eq(x,y)) }
unsafe extern "C" fn refused(_: *mut c_void,_:*const abi::Source,_:u32)->u32 {abi::LIMIT}
unsafe extern "C" fn validate(context:*mut c_void,source:*const abi::Source,action:u32)->u32 {
 catch_unwind(AssertUnwindSafe(||{
  if context.is_null()||source.is_null(){return abi::INVALID;}
  let a=unsafe{&*context.cast::<Authority>()};
  if a.thread!=std::thread::current().id()||!same(a.source,unsafe{*source})||a.task.as_ref().is_some_and(|t|!t.valid_for(action)){abi::POISONED}else{abi::OK}
 })).unwrap_or(abi::INTERNAL)
}
pub(super) fn bind_callback(source:abi::Source,callback:&Callback) {
 let task=LOCAL.with(|l|{let l=l.borrow();match l.intent {None=>Ok(None),Some(id)=>{
  let t=l.tracks.iter().flatten().find(|t|t.segment.identity==id).ok_or(())?;
  let b=l.binding.as_ref().ok_or(())?;
  b.external_witness(&t.segment,callback.source.transport_cancel.as_ref().ok_or(())?).map(Some).map_err(|_|())
 }}});
 let Ok(task)=task else{REFUSED.with(|v|v.set(true));return;};
 let mut storage=Vec::<Authority>::new();
 if storage.try_reserve_exact(1).is_err()||storage.capacity()!=1 {REFUSED.with(|v|v.set(true));return;}
 storage.push(Authority{source,thread:std::thread::current().id(),task});
 // Exactly one reserved stable element; converting it to a scalar allocates nothing.
 let payload=unsafe{Box::from_raw(Box::into_raw(storage.into_boxed_slice())as *mut Authority)};
 let mut slot=AUTHORITY.lock().unwrap_or_else(|e|e.into_inner());
 if slot.is_some(){REFUSED.with(|v|v.set(true));return;}*slot=Some(ManuallyDrop::new(payload));
}
pub(super) fn descriptor()->abi::HostSourceV1 {
 if REFUSED.with(|v|v.get()){return abi::HostSourceV1{size:32,version:1,context:(&REFUSED_CONTEXT as *const u8).cast_mut().cast(),validate:Some(refused),kind:0,reserved:0};}
 let slot=AUTHORITY.lock().unwrap_or_else(|e|e.into_inner());let a=slot.as_ref().expect("Original source authority");
 abi::HostSourceV1{size:32,version:1,context:(&***a as *const Authority).cast_mut().cast(),validate:Some(validate),kind:u32::from(a.task.is_some()),reserved:0}
}
pub(super) fn released(context:*mut c_void) {
 if context==(&REFUSED_CONTEXT as *const u8).cast_mut().cast(){REFUSED.with(|v|v.set(false));return;}
 let mut slot=AUTHORITY.lock().unwrap_or_else(|e|e.into_inner());
 if let Some(a)=slot.as_mut() {if (&***a as *const Authority).cast_mut().cast::<c_void>()==context{drop(unsafe{ManuallyDrop::take(a)});slot.take();}}
}
struct Payload { _callback:Box<Callback>, _runtime:Arc<OptionalRuntime> }
struct Track {segment:worker::Segment,observation:IdentifiedSource,runtime:Arc<OptionalRuntime>,reservation:Option<EntryCleanupReservation>,token:Option<DetachedCallbackToken>,closed:Option<DetachedClosed<Payload>>,file:Option<Arc<std::fs::File>>,receipt:Option<host::ClosedSource>,id:u64,done:bool}
struct Frame {id:u64,source:abi::Source,intent:Option<pcm::Identity>}
#[derive(Default)]struct Local {binding:Option<TaskBinding>,intent:Option<pcm::Identity>,frame:Option<Frame>,tracks:[Option<Track>;2],failed:bool}
thread_local! {static LOCAL:RefCell<Local>=RefCell::new(Local::default());}
pub(crate) fn enter(binding:TaskBinding) {LOCAL.with(|l|{let mut l=l.borrow_mut();if l.failed||l.frame.is_some()||l.tracks.iter().flatten().any(|t|!t.done){l.failed=true;return;}l.tracks=[None,None];l.binding=Some(binding);});}
pub(crate) struct Scope(Option<pcm::Identity>);
impl Drop for Scope {fn drop(&mut self){LOCAL.with(|l|l.borrow_mut().intent=self.0);}}
pub(super) fn registered_scope(s:&worker::Segment)->Scope {Scope(LOCAL.with(|l|l.borrow_mut().intent.replace(s.identity)))}
pub(crate) struct SourceOpening {outer:NativeDecoderReservation,reservation:Option<EntryCleanupReservation>,observation:IdentifiedSource}
impl SourceOpening {
 pub(crate) fn begin<A:AuthorityTrait+'static>(provider:&mut DecoderProvider<A>,s:&worker::Segment,cancel:&transport::Cancellation)->Result<Self> {
  let outer=LOCAL.with(|l|{let l=l.borrow();let b=l.binding.as_ref().ok_or_else(stale)?;if l.failed||!b.source_bound(s)||!b.owns_transport(cancel){return Err(stale());}b.reserve_native_decoder(source_resources::clone_segment(s)?).map_err(|_|failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Native decoder owner reservation refused"))})?;
  let observation=source_resources::clone_observation(&provider.entry(s)?.inspected.observation)?;
  let reservation=provider.reserve_entry_cleanup(s)?;
  Ok(Self{outer,reservation:Some(reservation),observation})
 }
 pub(crate) fn file(&self)->Result<Arc<std::fs::File>> {Ok(Arc::new(import_source::open_verified_overlapped(&self.observation).map_err(io_error)?))}
 pub(crate) fn install<A:AuthorityTrait>(mut self,provider:&DecoderProvider<A>,s:&worker::Segment,inner:Box<dyn worker::Source>)->Result<Box<dyn worker::Source>> {
  let segment=source_resources::clone_segment(s)?;
  LOCAL.with(|l|{let mut l=l.borrow_mut();let slot=l.tracks.iter_mut().find(|t|t.as_ref().is_none_or(|t|t.done)).ok_or_else(stale)?;*slot=Some(Track{segment,observation:self.observation,runtime:provider.runtime.clone(),reservation:self.reservation.take(),token:None,closed:None,file:None,receipt:None,id:0,done:false});Ok(())})?;
  self.outer.install(inner).map_err(|_|stale())
 }
}
// Avoid shadowing the provider Authority trait with the stable native context.
use super::super::Authority as AuthorityTrait;
pub(super) fn opened(id:u64,source:abi::Source,file:&Arc<std::fs::File>)->Result<()> {LOCAL.with(|l|{
 let mut l=l.borrow_mut();if l.frame.is_some(){return Err(stale());}let intent=l.intent;
 if let Some(identity)=intent {let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;
  t.id=id;let reservation=t.reservation.take().ok_or_else(stale)?;
  t.token=Some(match reservation.bind_detached(source,id,file,&t.observation){Ok(v)=>v,Err(e)=>{std::mem::forget(e.original);return Err(e.error);}});
 }l.frame=Some(Frame{id,source,intent});Ok(())
})}
struct InspectionEnd;
pub(super) fn closed(id:u64,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()> {
 let Some(callback)=callback else{return Ok(())};
 let result=(||{
  let frame=LOCAL.with(|l|l.borrow_mut().frame.take()).ok_or_else(stale)?;
  if frame.id!=id{std::mem::forget(callback);return Err(stale());}
  let receipt=match host::closed(id,frame.source){Ok(r)=>r,Err(_)=>{std::mem::forget(callback);return Err(stale());}};
  let file=callback.source.file.clone();
  // Native destruction and synchronous callback return already succeeded.
  let original=unsafe{ClosedCallback::from_closed_original(Payload{_callback:callback,_runtime:runtime.clone()},frame.source,id,&file)};
  if let Some(identity)=frame.intent {LOCAL.with(|l|{let mut l=l.borrow_mut();let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;
   let Some(token)=t.token.take() else{std::mem::forget((original,file,receipt));return Err(stale());};
   t.closed=Some(match token.bind_closed(original){Ok(c)=>c,Err(e)=>{std::mem::forget((e.original,file,receipt));return Err(e.error);}});t.file=Some(file);t.receipt=Some(receipt);Ok(())})
  }else{
   let retired=original.retire_on_original().map_err(|v|{std::mem::forget((v,file.clone()));stale()})?;
   let before=retired.retire_file(file).map_err(|v|{std::mem::forget(v);stale()})?;
   // Actual synchronous inspection has returned; original callback/File are gone.
   let proof=unsafe{before.finish_original_inspection(InspectionEnd)}.map_err(|_|stale())?;
   if receipt.release(proof)!=abi::OK{return Err(stale());}Ok(())
  }
 })();if result.is_err(){runtime.poisoned.store(true,Ordering::Release);LOCAL.with(|l|l.borrow_mut().failed=true);}result
}
pub(super) fn closed_registered(s:&worker::Segment,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()> {
 if callback.is_none(){return Ok(());}let id=LOCAL.with(|l|l.borrow().frame.as_ref().filter(|f|f.intent==Some(s.identity)).map(|f|f.id)).ok_or_else(stale)?;closed(id,callback,runtime)
}
pub(crate) fn decoder_destroyed(permit:NativeDecoderRetirementPermit) {
 LOCAL.with(|l|{let mut l=l.borrow_mut();let result=(||{
  let index=l.tracks.iter().position(|t|t.as_ref().is_some_and(|t|t.segment.identity==permit.identity())).ok_or_else(stale)?;
  let t=l.tracks[index].as_ref().unwrap();if !l.binding.as_ref().is_some_and(|b|permit.authorizes(b,&t.segment)){return Err(stale());}
  let t=l.tracks[index].as_mut().unwrap();if t.id==0{drop(t.reservation.take());t.done=true;return Ok(());}
  let closed=t.closed.take().ok_or_else(stale)?;let file=t.file.take().ok_or_else(stale)?;
  let (before,entry)=closed.retire_native(file).map_err(|e|{std::mem::forget(e.original);e.error})?;
  // This private permit is minted only after original inner decoder Box Drop.
  let proof=unsafe{before.finish_original_decoder(permit)}.map_err(|v|{std::mem::forget(v);stale()})?;
  if t.receipt.take().ok_or_else(stale)?.release(proof)!=abi::OK{std::mem::forget(entry);return Err(stale());}
  drop(entry);t.done=true;Ok(())
 })();if result.is_err(){l.failed=true;for t in l.tracks.iter().flatten(){t.runtime.poisoned.store(true,Ordering::Release);}}
 });
}
pub(crate) fn finish(permit:Option<TaskRetirementPermit>)->bool {LOCAL.with(|l|{
 let mut l=l.borrow_mut();let has_native=l.tracks.iter().any(Option::is_some);
 let safe=!l.failed&&l.frame.is_none()&&l.tracks.iter().flatten().all(|t|t.done)&&(!has_native||permit.is_some());
 if safe{l.tracks=[None,None];l.binding.take();}else{for t in l.tracks.iter().flatten(){t.runtime.poisoned.store(true,Ordering::Release);}let tracks=std::mem::take(&mut l.tracks);let binding=l.binding.take();std::mem::forget((tracks,binding));l.failed=true;}safe
})}

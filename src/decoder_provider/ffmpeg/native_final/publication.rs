//! GPL-3.0-only. Scoped ordinary metadata initialization and two-source attachment controls.
use super::*;
use crate::{metadata::technical,playback::session as s};
use crate::decoder_provider::entry_retirement::*;
use s::serial::{TaskBinding,TaskRetirementPermit};
use std::{cell::RefCell,sync::Condvar};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
static READS:AtomicUsize=AtomicUsize::new(0);static IOS:AtomicUsize=AtomicUsize::new(0);
struct Control{path:PathBuf,mode:String,leg:AtomicUsize,facts:Mutex<Option<technical::Facts>>,events:Mutex<Vec<serde_json::Value>>}
#[derive(Clone,Copy)]enum Intent{Probe,Registered(pcm::Identity)}
struct Frame{id:u64,source:abi::Source,intent:Intent}
struct Tracked{segment:worker::Segment,reservation:Option<EntryCleanupReservation>,token:Option<EntryCallbackToken>,
    closed:Option<RegisteredClosedCallback<Payload>>,receipt:Option<ClosedSource>,id:u64}
struct Local{binding:Option<TaskBinding>,last:Option<TaskBinding>,intent:Intent,frame:Option<Frame>,tracked:[Option<Tracked>;2]}
impl Default for Local{fn default()->Self{Self{binding:None,last:None,intent:Intent::Probe,frame:None,tracked:[None,None]}}}
thread_local!{static LOCAL:RefCell<Local>=RefCell::new(Local::default());}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
fn mode(m:&str)->bool{CONTROL.get().is_some_and(|c|c.mode==m&&c.leg.load(Ordering::Acquire)==1)}
fn event(v:serde_json::Value){if let Some(c)=CONTROL.get(){c.events.lock().unwrap().push(v);}}
pub(crate) fn observed_read(){if active(){let n=READS.fetch_add(1,Ordering::Relaxed);
    if mode("init-cancel-during-open")&&LOCAL.with(|l|l.borrow().frame.as_ref().is_some_and(|f|matches!(f.intent,Intent::Registered(_))))&&n%80==9{
        LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().request_cancel().unwrap());
    }
}}
pub(crate) fn completed_io(){if active(){IOS.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn enter(binding:TaskBinding){if active(){LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.tracked.iter().all(Option::is_none));l.last=l.binding.take();l.binding=Some(binding);});}}
pub(crate) fn pending(id:pcm::Identity)->bool{active()&&LOCAL.with(|l|l.borrow().tracked.iter().flatten().any(|t|t.segment.identity==id))}
pub(crate) struct Scope{old:Option<Intent>}
impl Drop for Scope{fn drop(&mut self){if let Some(old)=self.old{LOCAL.with(|l|l.borrow_mut().intent=old);}}}
pub(crate) fn inspection_scope()->Scope{let old=if active(){Some(LOCAL.with(|l|{let mut l=l.borrow_mut();let old=l.intent;l.intent=Intent::Probe;old}))}else{None};Scope{old}}
pub(crate) fn registered_scope(s:&worker::Segment)->Scope{let old=if active(){Some(LOCAL.with(|l|{let mut l=l.borrow_mut();let old=l.intent;l.intent=Intent::Registered(s.identity);old}))}else{None};Scope{old}}
pub(crate) fn registered<A:Authority+'static>(owner:&s::source::Owner<A>,segment:&worker::Segment)->s::Result<()>{
    if !active(){return Ok(());}
    if (mode("init-pair-release")||rollback_disposition().is_some())&&segment.identity.source_generation==1101{
        event(serde_json::json!({"event":"registered_without_native_escrow","source":1101}));return Ok(());
    }
    let reservation=owner.with_final_provider(|p|p.reserve_entry_cleanup(segment))?;
    LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.binding.as_ref().unwrap().source_bound(segment));
        let slot=l.tracked.iter_mut().find(|p|p.is_none()).expect("Bounded two-source escrow");
        *slot=Some(Tracked{segment:segment.clone(),reservation:Some(reservation),token:None,closed:None,receipt:None,id:0});});
    event(serde_json::json!({"event":"registered","source":segment.identity.source_generation,"segment":segment.identity.segment}));Ok(())
}
pub(crate) fn opened(id:u64,source:abi::Source,file:&Arc<std::fs::File>)->Result<()>{
    LOCAL.with(|l|{let mut l=l.borrow_mut();if l.frame.is_some(){return Err(stale());}let intent=l.intent;
        if let Intent::Registered(identity)=intent{
            let t=l.tracked.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;
            let original=t.reservation.take().ok_or_else(stale)?;
            t.token=Some(match original.bind_original(source,id,file){Ok(t)=>t,Err(r)=>{std::mem::forget(r.original);return Err(stale());}});t.id=id;
        }
        l.frame=Some(Frame{id,source,intent});
        if matches!(intent,Intent::Registered(_))&&mode("init-before-info"){
            l.binding.as_ref().unwrap().request_cancel().unwrap();
            return Err(failure(transport::SourceFault::Canceled,Cause::Canceled,"Injected early Opening refusal after original native-open accounting"));
        }
        Ok(())
    })
}
struct InspectionEnd{_id:u64,_thread:std::thread::ThreadId}
pub(crate) fn closed(id:u64,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()>{
    let Some(callback)=callback else{return Ok(())};
    let frame=LOCAL.with(|l|l.borrow_mut().frame.take()).ok_or_else(stale)?;
    if frame.id!=id{std::mem::forget((callback,frame));return Err(stale());}
    if native::view().0==0&&matches!(frame.intent,Intent::Probe){drop(callback);return Ok(());}
    let receipt=if native::view().0==0{None}else{Some(match native::closed_receipt(id,frame.source){Ok(r)=>r,Err(_)=>{std::mem::forget(callback);return Err(stale());}})};
    let file=callback.source.file.clone();
    // SAFETY: original known native close, synchronous I/O returned; actual
    // destruction below additionally authenticates thread and original File.
    let original=unsafe{kouphonic_ffmpeg_host::source_final::ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime},frame.source,id,&file)};
    match frame.intent{
        Intent::Probe=>{
            let retired=match original.retire_on_original(){Ok(v)=>v,Err(v)=>{std::mem::forget((v,file,receipt));return Err(stale());}};
            let before=match retired.retire_file(file){Ok(v)=>v,Err(v)=>{std::mem::forget((v,receipt));return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original inspection File aliases retained"));}};
            // SAFETY: this synchronous inspection owns its original native File
            // exclusively, and its exact callback/File destructors returned.
            // The separate registration handle cannot revive that allocation.
            let host=unsafe{before.finish_original_inspection(InspectionEnd{_id:id,_thread:std::thread::current().id()})}.ok().unwrap();
            assert_eq!(receipt.unwrap().release(host),abi::OK);assert!(native_reservation::snapshot().is_none());
            event(serde_json::json!({"event":"ordinary_probe_closed","native_id":id,"Rc":native::view().0}));Ok(())
        },
        Intent::Registered(identity)=>{drop(file);LOCAL.with(|l|{let mut l=l.borrow_mut();let t=l.tracked.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;
            t.closed=Some(match t.token.take().unwrap().bind_closed(original){Ok(v)=>v,Err(r)=>{std::mem::forget((r.original,receipt));return Err(stale());}});t.receipt=receipt;Ok(())})}
    }
}
pub(crate) fn closed_registered(segment:&worker::Segment,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()>{
    if callback.is_none(){return Ok(());}
    let id=LOCAL.with(|l|l.borrow().frame.as_ref().filter(|f|matches!(f.intent,Intent::Registered(i)if i==segment.identity)).map(|f|f.id)).ok_or_else(stale)?;
    closed(id,callback,runtime)
}
pub(crate) fn open<A:Authority+'static>(provider:&mut DecoderProvider<A>,s:&worker::Segment,cancel:transport::Cancellation)->Result<Box<dyn worker::Source>>{
    use transport::worker::Provider;
    provider.runtime.safe_admission()?;provider.validate(s).map_err(|f|failure(f,Cause::Stale,"Original source binding refused"))?;
    LOCAL.with(|l|assert!(l.borrow().binding.as_ref().unwrap().owns_transport(&cancel)));
    if cancel.is_requested(){return Err(failure(transport::SourceFault::Canceled,Cause::Canceled,"Source canceled before open"));}
    provider.active.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).map_err(|_|stale())?;let permit=Permit(provider.active.clone());let e=provider.entry(s)?;
    let source=io::FileSource::new(e.inspected.file.clone(),e.inspected.observation.clone(),Some(cancel.clone())).map_err(io_error)?;
    open_source_with_pce(source,SourceBinding{runtime:provider.runtime.clone(),segment:s.clone(),facts:e.inspected.optional.ok_or_else(stale)?,cancel,
        authority:provider.authority.clone(),diagnostic:e.diagnostic.clone(),completion:e.completion.clone(),optional_completion:e.optional_completion.clone(),header_gain:e.header_gain.clone(),
        expected_header_gain:e.inspected.header_gain.clone(),expected_origin:e.inspected.opus_origin,expected_adts:e.inspected.adts_origin,
        format:OptionalFormat::Mp4Audio,permit},e.inspected.adts_pce)
}
pub(crate) fn finish<A:Authority+'static>(owner:&s::source::Owner<A>,permit:Option<TaskRetirementPermit>)->bool{
    let (binding,mut tracked)=LOCAL.with(|l|{let mut l=l.borrow_mut();(l.binding.take().unwrap(),std::mem::replace(&mut l.tracked,[None,None]))});
    let Some(permit)=permit else{std::mem::forget((binding,tracked));return false;};let mut safe=true;
    for slot in tracked.iter_mut(){let Some(t)=slot.as_mut()else{continue;};
        assert!(permit.authorizes(&binding,&t.segment));
        let mut wrong=t.segment.clone();wrong.decode_generation+=1;assert!(!permit.authorizes(&binding,&wrong));
        wrong=t.segment.clone();wrong.query_revision+=1;assert!(!permit.authorizes(&binding,&wrong));
        wrong=t.segment.clone();wrong.membership_revision+=1;assert!(!permit.authorizes(&binding,&wrong));
        wrong=t.segment.clone();wrong.identity.stream+=1;assert!(!permit.authorizes(&binding,&wrong));
        wrong=t.segment.clone();wrong.identity.spec_revision+=1;assert!(!permit.authorizes(&binding,&wrong));
        wrong=t.segment.clone();wrong.identity.source_generation+=1;assert!(!permit.authorizes(&binding,&wrong));
        std::thread::scope(|scope|assert!(scope.spawn(||!permit.authorizes(&binding,&t.segment)).join().unwrap()));
        LOCAL.with(|l|{if let Some(old)=l.borrow().last.as_ref(){assert!(!permit.authorizes(old,&t.segment));}});
        let source_permit=match permit.derive_source(&binding,&t.segment){Ok(p)=>p,Err(_)=>{safe=false;break;}};
        assert!(!permit.authorizes(&binding,&t.segment));assert!(permit.derive_source(&binding,&t.segment).is_err()); // one source issuance, no replay
        event(serde_json::json!({"event":"source_permit_checked","source":t.segment.identity.source_generation,"full_stamp_identity_thread_and_replay":true}));
        if let Some(closed)=t.closed.take(){
            let retired=match closed.retire_on_original(){Ok(v)=>v,Err(_)=>{safe=false;break;}};
            let before=owner.with_final_provider(|p|p.unregister_retired_callback(t.segment.identity,retired));
            let before=match before{Ok(v)=>v,Err(e)=>{std::mem::forget(e.original);safe=false;break;}};
            assert!(owner.complete_task_binding(t.segment.identity));
            // SAFETY: original completed Task and this registered source's
            // one-use derivation authenticate full root/stamp/identity/thread.
            // Exact callback/Entry/File are physically gone; modules stay pinned.
            let host=unsafe{before.finish_original_task(source_permit)}.ok().unwrap();
            if let Some(receipt)=t.receipt.take(){assert_eq!(receipt.release(host),abi::OK);}else{drop(host);assert_eq!(native::view().0,0);}
        }else if t.id==0{
            drop(t.reservation.take());
            if owner.with_final_provider(|p|p.unregister_original_entry(t.segment.identity)).is_err(){safe=false;break;}
            assert!(owner.complete_task_binding(t.segment.identity));drop(source_permit);
        }else{std::mem::forget(source_permit);safe=false;break;}
        event(serde_json::json!({"event":"source_task_retired","source":t.segment.identity.source_generation,"native_id":t.id,"Rc":native::view().0}));
    }
    if !safe{std::mem::forget((tracked,binding));}else{LOCAL.with(|l|l.borrow_mut().binding=Some(binding));}safe
}
pub(crate) fn third_requested()->bool{mode("init-third")}
pub(crate) fn third_refused(){event(serde_json::json!({"event":"third_refused_before_admission"}));}
pub(crate) fn task_layout(active:usize,rollback:usize){if active>0&&self::active(){event(serde_json::json!({"event":"task_layout","Active_inline":active,"AdmissionRollback_inline":rollback}));}}
pub(crate) fn pair_requested()->bool{rollback_disposition().is_some()||mode("init-pair")||mode("init-pair-release")||mode("init-third")||mode("init-successor-refused")||mode("init-successor-sql-refused")||mode("init-successor-inspect-refused")||mode("init-successor-unwind")}
pub(crate) fn successor_input(s:&worker::Segment)->s::Result<s::engine::Input>{let c=CONTROL.get().unwrap();let mut settings=crate::settings::audio::AudioSettings::default();settings.config.force_f64=true;
    let mut stamp=Stamp{source_generation:s.identity.source_generation+1000,session:s.identity.session,output_epoch:s.identity.output_epoch,device_generation:s.identity.device_generation,
        settings_revision:s.identity.settings_revision,track_segment:s.identity.segment+1000,handoff_ticket:0,decode_generation:s.decode_generation+1000,membership_revision:s.membership_revision,query_revision:s.query_revision+1};
    if mode("init-successor-refused"){stamp.settings_revision+=1;}
    Ok(s::engine::Input{track:if mode("init-successor-sql-refused"){999}else{1},observation:import_source::identify(&c.path).map_err(|_|s::Fault::InvalidRequest)?,facts:c.facts.lock().unwrap().as_ref().unwrap().clone(),
        request:s::Request{stamp,settings,target:None,gain:0.01,muted:false}})
}
pub(crate) fn before_successor_inspection(){
    if mode("init-successor-inspect-refused"){LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().request_cancel().unwrap());}
    if mode("init-successor-unwind"){panic!("Injected successor unwind after actual SQL admission before inspection");}
}
pub(crate) fn admission_requested(stamp:Stamp){if active(){event(serde_json::json!({"event":"admission_requested","source":stamp.source_generation,"epoch":stamp.output_epoch}));}}
pub(crate) fn admission_finished(stamp:Stamp,final_task:bool,owners:[usize;4],authority:usize){if active(){event(serde_json::json!({"event":"admission_finished","source":stamp.source_generation,"epoch":stamp.output_epoch,"final_task":final_task,"Entries":owners[0],"Shared":owners[1],"wrappers":owners[2],"SQL_captures":owners[3],"Authority":authority}));}}
pub(crate) fn naturally_released(identity:pcm::Identity){if active(){event(serde_json::json!({"event":"naturally_released","source":identity.source_generation}));}}
pub(crate) fn paired(segment:&worker::Segment){event(serde_json::json!({"event":"successor_attached","source":segment.identity.source_generation,"segment":segment.identity.segment}));}
pub(crate) fn metadata_observed(id:u64,api:abi::Api,info:abi::StreamInfo,spec:abi::Spec){
    let registered=LOCAL.with(|l|l.borrow().frame.as_ref().is_some_and(|f|f.id==id&&matches!(f.intent,Intent::Registered(_))));
    event(serde_json::json!({"event":"metadata_published","native_id":id,"registered":registered,"rate":spec.sample_rate,"mask":spec.speaker_mask,"total":info.total_frames,"codec":info.codec}));
    if registered&&mode("init-gates"){
        fn sentinels()->(abi::StreamInfo,abi::Spec){(abi::StreamInfo{size:size_of::<abi::StreamInfo>()as u32,total_frames:0x12345678,..Default::default()},abi::Spec{size:size_of::<abi::Spec>()as u32,sample_rate:12345,..Default::default()})}
        let(mut i,mut s)=sentinels();assert_ne!(unsafe{api.stream_info.unwrap()(id+1,&mut i,&mut s)},abi::OK);assert_eq!(i.total_frames,0x12345678);assert_eq!(s.sample_rate,12345);
        std::thread::scope(|scope|{scope.spawn(||{let(mut i,mut s)=sentinels();assert_ne!(unsafe{api.stream_info.unwrap()(id,&mut i,&mut s)},abi::OK);assert_eq!(i.total_frames,0x12345678);assert_eq!(s.sample_rate,12345);}).join().unwrap();});
        let mut external=abi::Api::default();assert_eq!(unsafe{kouphonic_ffmpeg_adapter::kp_ffmpeg_get_api(abi::ABI_VERSION,size_of::<abi::Api>()as u32,&mut external)},abi::OK);
        let(mut i,mut s)=sentinels();let result=unsafe{external.stream_info.unwrap()(id,&mut i,&mut s)};assert_ne!(result,abi::OK);assert_eq!(i.total_frames,0x12345678);assert_eq!(s.sample_rate,12345);
        event(serde_json::json!({"event":"metadata_gates","foreign_id_refused":true,"foreign_thread_refused":true,"external_table_refused":true,"sentinels_unchanged":true,"external_status":result}));
    }
    if registered&&mode("init-cancel-after-info"){LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().request_cancel().unwrap());}
    if registered&&mode("init-native-unwind"){panic!("Injected ordinary native initialization unwind after actual metadata publication");}
}
fn runtime()->Arc<OptionalRuntime>{
    // Original process imports remain pinned; this is NOT startup/policy admission.
    let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_metadata_api()};let mut caps=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};
    assert_eq!(unsafe{api.capabilities.unwrap()(&mut caps)},abi::OK);
    Arc::new(OptionalRuntime{api:Some(api),capabilities:caps,set_id:"same-link ordinary metadata corridor".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:None})
}
#[derive(Default)]struct Signal{flag:Mutex<bool>,wake:Condvar}
impl transport::Wake for Signal{fn wake(&self)->transport::Result<()>{*self.flag.lock().unwrap()=true;self.wake.notify_all();Ok(())}}
impl s::Signal for Signal{fn wait(&self,ms:u32)->transport::Result<bool>{let mut flag=self.flag.lock().unwrap();if !*flag{flag=self.wake.wait_timeout(flag,std::time::Duration::from_millis(u64::from(ms))).unwrap().0;}let value=*flag;*flag=false;Ok(value)}}
fn signals()->s::Signals{s::Signals{decoder:Arc::new(Signal::default()),output:Arc::new(Signal::default())}}
struct Output{owner:std::thread::ThreadId}
struct Factory;
impl transport::Device for Output{
 fn clock(&mut self)->transport::Result<(u64,u64)>{assert_eq!(self.owner,std::thread::current().id());Ok((0,48000))}
 fn write(&mut self,_:usize,_:&[u8])->transport::Result<()>{panic!("No ordinary PCM may be published")}
 fn halt(&mut self)->transport::Result<()>{assert_eq!(self.owner,std::thread::current().id());Ok(())}
}
impl s::Output for Output{
 fn start(&mut self)->transport::Result<()>{panic!("No ordinary output Start allowed")}
 fn available(&mut self)->transport::Result<usize>{Ok(512)}
 fn wait(&mut self,_:u32)->transport::Result<bool>{std::thread::yield_now();Ok(true)}
 fn close(self)->transport::Result<()>{assert_eq!(self.owner,std::thread::current().id());
  if mode("init-output-close-failure"){Err(transport::Error::Device(-91))}else{Ok(())}}
}
impl s::OutputFactory for Factory{
 type Device=Output;
 fn open(self,spec:pcm::StreamSpec,settings:crate::settings::audio::AudioSettings,_:&s::Cancellation)->std::result::Result<s::Opened<Output>,s::OpenFailure>{
  let(_,preferences)=settings.config.negotiation().unwrap();let decision=policy::shared_decision(policy::EndpointKey{id:"task original deterministic output".into(),generation:9},
   policy::Source{rate:spec.rate,layout:spec.layout,native:spec.native},preferences,policy::Tuple::new(48000,3,pcm::Encoding::Float64,policy::HeaderForm::Extensible).unwrap().wire()).unwrap();
  Ok(s::Opened{device:Output{owner:std::thread::current().id()},decision,buffer_frames:512,period_frames:128})
 }
}

pub fn run(path:&Path,name:&str)->serde_json::Value{
 assert!(!cfg!(test));assert!(matches!(name,"init-rollback-consumed-clean"|"init-rollback-discarded-clean"|"init-rollback-consumed-fail"|"init-rollback-discarded-fail"|"init-rollback-consumed-sticky"|"init-rollback-discarded-sticky"|"init-single"|"init-before-info"|"init-pair"|"init-pair-release"|"init-third"|"init-successor-refused"|"init-successor-sql-refused"|"init-successor-inspect-refused"|"init-successor-unwind"|"init-gates"|"init-cancel-during-open"|"init-cancel-after-info"|"init-native-unwind"|"init-output-close-failure"));
 let origins=original_module_origins();let c=Arc::new(Control{path:path.into(),mode:name.into(),leg:AtomicUsize::new(0),facts:Mutex::new(None),events:Mutex::new(Vec::new())});assert!(CONTROL.set(c.clone()).is_ok());
 let root=std::env::current_exe().unwrap().parent().unwrap().join("initialization-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let mut library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start_with_output::<Factory>(library.playback_authority(),runtime()).unwrap();
 library.install_technical_probe(engine.handle().probe()).unwrap();let request=library.try_import_source(crate::worker::SourceKind::File,path).unwrap();
 until(||{let p=library.import_progress();p.request_id==request&&p.retired});let progress=library.import_progress();assert_eq!(progress.committed,1,"{progress:?}");assert_eq!(progress.errors,0,"{progress:?}");
 library.try_source(crate::query::TrackId::new(1).unwrap(),1).unwrap();let mut facts=None;
 until(||{if let Some(crate::worker::LibraryResult::Source{source,..})=library.try_result(){facts=source.map(|s|s.technical.as_ref().clone());}facts.is_some()});let facts=facts.unwrap();*c.facts.lock().unwrap()=Some(facts.clone());
 let mut reports=Vec::new();let mut ports=Vec::new();
 let fatal=(name.starts_with("init-rollback-")&&!name.ends_with("-clean"))||matches!(name,"init-successor-unwind"|"init-native-unwind"|"init-output-close-failure");
 for leg in 1..=if fatal{1}else{2}{c.leg.store(leg,Ordering::Release);let epoch=100+leg as u64;let mut settings=crate::settings::audio::AudioSettings::default();settings.config.force_f64=true;
  let input=s::engine::Input{track:1,observation:import_source::identify(path).unwrap(),facts:facts.clone(),request:s::Request{stamp:Stamp{source_generation:epoch,session:7,output_epoch:epoch,device_generation:9,
   settings_revision:settings.revision,track_segment:epoch,handoff_ticket:0,decode_generation:epoch,membership_revision:library.database_generation(),query_revision:23},settings,target:None,gain:0.01,muted:false}};
  let mut port=engine.handle().start(input,Factory,signals()).unwrap().port;let mut report=None;until(||{report=port.poll_retirement().unwrap();report.is_some()});let report=report.unwrap();
  assert_eq!(report.reusable(),!fatal,"{report:?}");assert!(port.output_owner_joined());assert!(!port.applied()&&port.take_ready().is_none());assert_eq!(report.submissions.content,0);assert_eq!(native::view().0,if matches!(name,"init-native-unwind"|"init-output-close-failure"){6}else{0});
  reports.push(format!("{report:?}"));ports.push(port);
 }
 if !fatal{assert!(!engine.finished());}let joined=engine.join();assert_eq!(joined,!fatal);drop(ports);library.shutdown().unwrap();
 serde_json::json!({"mode":name,"cfg_test":false,"reports":reports,"events":c.events.lock().unwrap().clone(),"actual_callback_reads":READS.load(Ordering::Acquire),"actual_IO_completions":IOS.load(Ordering::Acquire),
  "Rc_final":native::view().0,"same_worker_reuse":!fatal,"persistent_join":joined,"module_origins":origins,"ordinary_metadata_initialization":true,"external_admission":false,"PCM_publication":false,
  "attachment_layout":s::serial::attachment_layout(),"source_wrapper_bytes":SOURCE_BOX_BYTES,"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout()})
}

fn rollback_mode()->bool{CONTROL.get().is_some_and(|c|c.mode.starts_with("init-rollback-")&&c.leg.load(Ordering::Acquire)==1)}
pub(crate) fn rollback_disposition()->Option<bool>{if !rollback_mode(){return None;}Some(CONTROL.get().unwrap().mode.contains("-consumed-"))}
fn stamp_value(stamp:Stamp)->String{format!("{stamp:?}")}
fn segment_stamp(s:&worker::Segment)->Stamp{Stamp{source_generation:s.identity.source_generation,session:s.identity.session,output_epoch:s.identity.output_epoch,device_generation:s.identity.device_generation,settings_revision:s.identity.settings_revision,track_segment:s.identity.segment,handoff_ticket:s.identity.handoff_ticket,decode_generation:s.decode_generation,membership_revision:s.membership_revision,query_revision:s.query_revision}}
pub(crate) fn disposition_admission(id:pcm::Identity,consumed:bool,actual:Option<Stamp>,owners:[usize;4],authority:usize)->bool{
 if !rollback_mode()||id.source_generation!=1101{return false;}
 assert_eq!(rollback_disposition(),Some(consumed));let actual=actual.expect("Actual noninitial B SQL binding");
 let row=LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().observed_source_stamp(id));assert_eq!(row,Some(actual));
 event(serde_json::json!({"event":"disposition_handler","source":id.source_generation,"consumed":consumed,"stamp":stamp_value(actual),"bound_row":true,"Entries":owners[0],"Shared":owners[1],"SQL_captures":owners[3],"Authority":authority}));
 !CONTROL.get().unwrap().mode.ends_with("-clean")
}
pub(crate) fn disposition_returned(segment:&worker::Segment,failed:bool,admission_safe:bool){
 if !rollback_mode(){return;}let expected=segment_stamp(segment);let row=LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().observed_source_stamp(segment.identity));
 assert_eq!(failed,!CONTROL.get().unwrap().mode.ends_with("-clean"));assert_eq!(row,failed.then_some(expected));assert_eq!(admission_safe,!failed);
 event(serde_json::json!({"event":"disposition_returned","failed":failed,"row_retained":row.is_some(),"admission_safe":admission_safe,"stamp":stamp_value(expected)}));
}
pub(crate) fn finalization_stamps(stamps:[Option<Stamp>;2]){if rollback_mode(){event(serde_json::json!({"event":"post_join_stamps","stamps":stamps.into_iter().flatten().map(stamp_value).collect::<Vec<_>>()}));}}
pub(crate) fn rollback_attempt(stamp:Stamp,final_task:bool,owners:[usize;4],authority:usize)->bool{
 if !rollback_mode()||final_task||stamp.source_generation!=1101{return false;}
 let refuse=CONTROL.get().unwrap().mode.ends_with("-sticky");
 event(serde_json::json!({"event":"post_join_B_rollback","stamp":stamp_value(stamp),"refused":refuse,"Entries":owners[0],"Shared":owners[1],"SQL_captures":owners[3],"Authority":authority}));refuse
}
pub(crate) fn cleanup_attempted(id:pcm::Identity){if rollback_mode(){event(serde_json::json!({"event":"other_source_cleanup_attempted","source":id.source_generation}));}}

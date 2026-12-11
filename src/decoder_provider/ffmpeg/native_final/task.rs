//! GPL-3.0-only. Real Engine/Task/Port/output co-owners; no ordinary PCM dispatch.
use super::*;
use crate::{metadata::technical,playback::session as s};
use crate::decoder_provider::entry_retirement::*;
use s::serial::{TaskBinding,TaskRetirementPermit};
use std::{cell::RefCell,sync::{Condvar,Weak}};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
static READS:AtomicUsize=AtomicUsize::new(0);static IOS:AtomicUsize=AtomicUsize::new(0);
struct Control{path:PathBuf,mode:String,leg:AtomicUsize,close_waiting:AtomicBool,close_release:AtomicBool,state:Mutex<Vec<serde_json::Value>>,finished:Mutex<Vec<serde_json::Value>>}
struct Pending{segment:worker::Segment,reservation:Option<EntryCleanupReservation>,token:Option<EntryCallbackToken>,
    runtime:Arc<OptionalRuntime>,source:Option<abi::Source>,id:u64,closed:Option<RegisteredClosedCallback<Payload>>,receipt:Option<ClosedSource>,file_weak:Option<Weak<std::fs::File>>}
#[derive(Default)]struct Local{binding:Option<TaskBinding>,last:Option<TaskBinding>,pending:Option<Pending>}
thread_local!{static LOCAL:RefCell<Local>=RefCell::new(Local::default());}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
fn mode(name:&str)->bool{CONTROL.get().is_some_and(|c|c.leg.load(Ordering::Acquire)==1&&c.mode==name)}
pub(crate) fn observed_read(){if active(){let prior=READS.fetch_add(1,Ordering::Relaxed);
    if mode("task-cancel-during-c6")&&prior==9{request_original_cancel();}
}}
pub(crate) fn completed_io(){if active(){IOS.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn admission_finished(stamp:Stamp,owners:[usize;4],authority_bindings:usize){
    if let Some(c)=CONTROL.get(){c.finished.lock().unwrap().push(serde_json::json!({"epoch":stamp.output_epoch,"registered_Entry_count":owners[0],
        "Shared_binding_count":owners[1],"active_source_wrappers":owners[2],"live_SQL_captures":owners[3],"private_Authority_bindings":authority_bindings}));}
}
pub(crate) fn enter(binding:TaskBinding){if !active(){return;}LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.pending.is_none());l.last=l.binding.take();l.binding=Some(binding);});}
pub(crate) fn pending(id:pcm::Identity)->bool{active()&&LOCAL.with(|l|l.borrow().pending.as_ref().is_some_and(|p|p.segment.identity==id))}
fn request_original_cancel(){LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().request_cancel().unwrap());}
fn expected()->OptionalFacts{OptionalFacts{seek_supported:true,container:abi::MP4,codec:abi::CODEC_AAC_LC,profile:1,stream_index:0,stream_count:1,default_audio_count:1,
    native:pcm::NativeSample::F32,rate:8000,mask:4,exact_total:Some(37),trim_known:true,timebase:pcm::Rational::new(1,8000).unwrap()}}
fn stream()->technical::Stream{serde_json::from_str(include_str!("../../../../dev/diagnostics/support/native_task_stream.json")).unwrap()}
pub(crate) fn inspect(observation:import_source::IdentifiedSource,cancel:decode::Cancellation)->Result<Inspection>{
    if mode("task-inspect-refused"){return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Injected task inspection refusal before registration"));}
    let mut i=crate::decoder_provider::inspect(observation,cancel)?;
    if !matches!(i.availability,Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)){return Err(stale());}
    i.spec=Some(expected().spec()?);i.optional=Some(expected());i.availability=Availability::OptionalFfmpeg(OptionalFormat::Mp4Audio);Ok(i)
}
pub(crate) fn open<A:Authority+'static>(provider:&mut DecoderProvider<A>,segment:&worker::Segment,cancel:transport::Cancellation)->Result<Box<dyn worker::Source>>{
    use transport::worker::Provider;
    provider.runtime.safe_admission()?;provider.validate(segment).map_err(|f|failure(f,Cause::Stale,"Original task source rejected"))?;
    LOCAL.with(|l|assert!(l.borrow().binding.as_ref().unwrap().owns_transport(&cancel)));
    if mode("task-cancel-before-open"){request_original_cancel();}
    if cancel.is_requested(){return Err(failure(transport::SourceFault::Canceled,Cause::Canceled,"Original task canceled before native acquisition"));}
    let reservation=provider.reserve_entry_cleanup(segment)?;
    LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.pending.is_none());l.pending=Some(Pending{segment:segment.clone(),reservation:Some(reservation),token:None,
        runtime:provider.runtime.clone(),source:None,id:0,closed:None,receipt:None,file_weak:None});});
    if mode("task-before-native"){return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Injected refusal after reservation before native acquisition"));}
    provider.active.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).map_err(|_|stale())?;
    let permit=Permit(provider.active.clone());let e=provider.entry(segment)?;
    let io=io::FileSource::new(e.inspected.file.clone(),e.inspected.observation.clone(),Some(cancel.clone())).map_err(io_error)?;
    let guard=SourceGuard::new(segment.clone(),cancel,provider.authority.clone(),e.diagnostic.clone());
    let runtime=provider.runtime.clone();let api=runtime.require()?;
    let mut opening=Opening::allocate(runtime.clone(),api,io,guard.local_cancel().clone(),None,None,native_reservation::Kind::Mp4)?;
    let src=opening.original_source();let status=unsafe{api.open.unwrap()(&src,abi::AUTO,&mut opening.id)};let id=opening.id;
    if id!=0{opening.callback.as_mut().unwrap().resources()?.native_opened(id).map_err(reservation_error)?;}
    if status!=abi::OK||id==0{return Err(failure(transport::SourceFault::Internal,Cause::Backend,"Diagnostic lazy open failed"));}
    LOCAL.with(|l|{let mut l=l.borrow_mut();let p=l.pending.as_mut().unwrap();p.id=id;p.source=Some(src);
        let reservation=p.reservation.take().unwrap();p.token=Some(match reservation.bind_original(src,id,&opening.callback.as_ref().unwrap().source.file){Ok(v)=>v,Err(_)=>panic!("Original task reservation mismatch")});
        if mode("task-file-weak"){p.file_weak=Some(Arc::downgrade(&opening.callback.as_ref().unwrap().source.file));}
    });
    opening.callback.as_mut().unwrap().resources()?.begin_initialization().map_err(reservation_error)?;
    let status=native::prepare_existing(id);
    if status!=abi::OK{
        let primary=Session::native_error(api,id,status).bridge();
        // Retain the primary native/cancel result. Known original close can be
        // escrowed for the actual task boundary; failed close stays poisoned.
        if opening.close().is_ok(){closed(segment,opening.callback.take())?;}
        return Err(primary);
    }
    let(info,spec)=native::completed_facts(id).unwrap();
    let mut capabilities=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};assert_eq!(unsafe{api.capabilities.unwrap()(&mut capabilities)},abi::OK);
    let facts=OptionalFacts::from_abi(info,spec,&OptionalRuntime{api:Some(api),capabilities,set_id:"explicit task C6 facts".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:None})?;
    assert_eq!(facts,expected());assert_eq!(facts.spec()?,segment.spec);
    if mode("task-early-closed"){
        opening.close()?;closed(segment,opening.callback.take())?;
        return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Injected refusal after exact original close before source adoption"));
    }
    opening.callback.as_mut().unwrap().resources()?.selected(facts.codec,facts.mask.count_ones()as usize,4).map_err(reservation_error)?;
    let value=FfmpegSource{runtime,session:Some(Session::adopt_opening(opening,facts,info,None)),pending:None,guard,facts,
        storage:Storage::new(segment)?,completion:e.completion.clone(),optional_completion:e.optional_completion.clone(),header_gain:e.header_gain.clone(),
        expected_header_gain:None,expected_origin:None,expected_adts:None,expected_pce:None,format:OptionalFormat::Mp4Audio,cursor:0,sought:false,_permit:permit};
    if mode("task-cancel-after-c6"){request_original_cancel();}
    if mode("task-unwind"){panic!("Injected actual task unwind after original native source construction");}
    if mode("task-native-debt"){native::retained_open_debt();}
    Ok(Box::new(value))
}
pub(crate) fn closed(segment:&worker::Segment,callback:Option<Box<Callback>>)->Result<()>{
    let Some(callback)=callback else{return Ok(())};
    LOCAL.with(|l|{let mut l=l.borrow_mut();let p=l.pending.as_mut().ok_or_else(stale)?;if p.segment.identity!=segment.identity{return Err(stale());}
        let src=p.source.unwrap();let receipt=native::closed_receipt(p.id,src).map_err(|_|stale())?;let file=callback.source.file.clone();
        // SAFETY: exact original completed native close; source/guard teardown
        // and task/output quiescence are required before payload destruction.
        let closed=unsafe{kouphonic_ffmpeg_host::source_final::ClosedCallback::from_closed_original(Payload{callback,_runtime:p.runtime.clone()},src,p.id,&file)};
        drop(file);let token=p.token.take().unwrap();p.closed=Some(match token.bind_closed(closed){Ok(v)=>v,Err(_)=>panic!("Task callback changed")});p.receipt=Some(receipt);Ok(())
    })
}
/// Called only by the actual Task boundary, after real output join/finalization.
pub(crate) fn finish<A:Authority+'static>(owner:&s::source::Owner<A>,permit:Option<TaskRetirementPermit>)->bool{
    if !active(){drop(permit);return true;}
    let (binding,mut pending)=LOCAL.with(|l|{let mut l=l.borrow_mut();(l.binding.take().unwrap(),l.pending.take())});
    let permit_present=permit.is_some();let stamp=binding.stamp();let worker=format!("{:?}",std::thread::current().id());let mut safe=false;let mut alias_refused=false;let mut wrong_binding=false;let mut wrong_thread=false;
    if let Some(p)=pending.as_mut(){
        if let Some(permit)=permit.as_ref(){
            assert!(permit.authorizes(&binding,&p.segment));
            if CONTROL.get().unwrap().mode=="task-wrong-binding"{LOCAL.with(|l|{if let Some(old)=l.borrow().last.as_ref(){assert!(!permit.authorizes(old,&p.segment));wrong_binding=true;}});}
            if mode("task-wrong-thread"){std::thread::scope(|scope|{assert!(scope.spawn(||!permit.authorizes(&binding,&p.segment)).join().unwrap());});wrong_thread=true;}
        }
        if permit.is_some(){
            if p.id==0{
                drop(p.reservation.take());safe=owner.with_final_provider(|provider|provider.unregister(p.segment.identity).is_ok())&&owner.complete_task_binding(p.segment.identity);
            }else if let Some(closed)=p.closed.take(){
                let retired=match closed.retire_on_original(){Ok(v)=>v,Err(_)=>panic!("Task source left original thread")};
                assert!(native_reservation::snapshot().is_none());assert_eq!(native::view().0,6);
                let before=owner.with_final_provider(|provider|match provider.unregister_retired_callback(p.segment.identity,retired){
                    Ok(v)=>v,Err(e)=>{assert!(mode("task-file-weak"));alias_refused=true;assert_eq!(exclusive_error(&CONTROL.get().unwrap().path),Some(32));
                        p.file_weak.take();match provider.unregister_retired_callback(p.segment.identity,e.original){Ok(v)=>v,Err(_)=>panic!("Same original task retry failed")}}
                });
                assert!(owner.complete_task_binding(p.segment.identity));assert!(exclusive(&CONTROL.get().unwrap().path));assert_eq!(native::view().0,6);
                if !mode("task-abandoned"){
                    // SAFETY: private non-Clone actual Task permit authenticated
                    // above to the exact task root/full Segment. Actual output
                    // joined/finalized; source wrapper/guard/leases and original
                    // callback/File are gone. Port/Engine roots are signal-only.
                    let host=unsafe{before.finish_original_task(permit.unwrap())}.ok().unwrap();
                    assert_eq!(p.receipt.take().unwrap().release(host),abi::OK);safe=true;
                }
            }
        }
    }else{safe=permit.is_some();}
    let result=serde_json::json!({"epoch":stamp.output_epoch,"worker":worker,"source_bound":pending.is_some(),"native_id":pending.as_ref().map_or(0,|p|p.id),
        "permit_present":permit_present,"safe":safe,"Rc_final":native::view().0,
        "File_closed":exclusive(&CONTROL.get().unwrap().path),"File_alias_refused_original_retry":alias_refused,
        "foreign_task_binding_refused":wrong_binding,"foreign_thread_permit_refused":wrong_thread,
        "callback_reads_total":READS.load(Ordering::Acquire),"IO_completions_total":IOS.load(Ordering::Acquire)});
    CONTROL.get().unwrap().state.lock().unwrap().push(result);
    if safe{LOCAL.with(|l|l.borrow_mut().binding=Some(binding));drop(pending);}else{std::mem::forget((binding,pending));}
    safe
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
  if mode("task-hold-output"){let c=CONTROL.get().unwrap();c.close_waiting.store(true,Ordering::Release);until(||c.close_release.load(Ordering::Acquire));}
  if mode("task-output-close-failure"){return Err(transport::Error::Device(-91));}Ok(())}
}
impl s::OutputFactory for Factory{
 type Device=Output;
 fn open(self,spec:pcm::StreamSpec,settings:crate::settings::audio::AudioSettings,_:&s::Cancellation)->std::result::Result<s::Opened<Output>,s::OpenFailure>{
  let(_,preferences)=settings.config.negotiation().unwrap();let decision=policy::shared_decision(policy::EndpointKey{id:"task original deterministic output".into(),generation:9},
   policy::Source{rate:spec.rate,layout:spec.layout,native:spec.native},preferences,policy::Tuple::new(48000,3,pcm::Encoding::Float64,policy::HeaderForm::Extensible).unwrap().wire()).unwrap();
  Ok(s::Opened{device:Output{owner:std::thread::current().id()},decision,buffer_frames:512,period_frames:128})
 }
}
struct Probe;
impl technical::Probe for Probe{fn probe(&self,source:&import_source::IdentifiedSource,cancel:&AtomicBool)->std::result::Result<technical::Facts,technical::ProbeError>{
 if cancel.load(Ordering::Acquire){return Err(technical::ProbeError::Canceled);}technical::Facts::new(source,stream())}}
pub fn run(path:&Path,name:&str)->serde_json::Value{
 assert!(!cfg!(test));assert!(matches!(name,"task-clean"|"task-hold-output"|"task-before-native"|"task-early-closed"|"task-unwind"|"task-native-debt"|
 "task-cancel-before-open"|"task-cancel-after-c6"|"task-cancel-during-c6"|"task-output-close-failure"|"task-file-weak"|"task-wrong-binding"|"task-wrong-thread"|"task-abandoned"|"task-admission-refused"|"task-inspect-refused"));
 let origins=original_module_origins();let c=Arc::new(Control{path:path.into(),mode:name.into(),leg:AtomicUsize::new(1),close_waiting:AtomicBool::new(false),close_release:AtomicBool::new(false),state:Mutex::new(Vec::new()),finished:Mutex::new(Vec::new())});assert!(CONTROL.set(c.clone()).is_ok());
 let installation=std::env::current_exe().unwrap().parent().unwrap().join("task-install");std::fs::create_dir(&installation).unwrap();let exe=installation.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let mut library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();library.install_technical_probe(Arc::new(Probe)).unwrap();
 let import=library.try_import_source(crate::worker::SourceKind::File,path).unwrap();until(||{let p=library.import_progress();p.request_id==import&&p.retired});assert_eq!(library.import_progress().committed,1);assert_eq!(library.import_progress().errors,0);
 let facts=technical::Facts::new(&import_source::identify(path).unwrap(),stream()).unwrap();let mut engine=crate::playback::app_engine::start_with_output::<Factory>(library.playback_authority(),diagnostic_runtime()).unwrap();
 let fatal=matches!(name,"task-unwind"|"task-native-debt"|"task-output-close-failure"|"task-abandoned");let mut reports=Vec::new();let mut ports=Vec::new();let mut held=false;
 for leg in 1..=if fatal{1}else{2}{c.leg.store(leg,Ordering::Release);let epoch=100+leg as u64;let mut settings=crate::settings::audio::AudioSettings::default();settings.config.force_f64=true;
  let input=s::engine::Input{track:if name=="task-admission-refused"&&leg==1{999}else{1},observation:import_source::identify(path).unwrap(),facts:facts.clone(),request:s::Request{
   stamp:Stamp{source_generation:epoch,session:7,output_epoch:epoch,device_generation:9,settings_revision:settings.revision,track_segment:epoch,handoff_ticket:0,decode_generation:epoch,membership_revision:library.database_generation(),query_revision:23},settings,target:None,gain:0.01,muted:false}};
  let mut port=engine.handle().start(input,Factory,signals()).unwrap().port;
  if name=="task-hold-output"&&leg==1{until(||c.close_waiting.load(Ordering::Acquire));assert_eq!(native::view().0,6);assert!(!exclusive(path));assert!(port.poll_retirement().unwrap().is_none());held=true;c.close_release.store(true,Ordering::Release);}
  let mut retirement=None;until(||{retirement=port.poll_retirement().unwrap();retirement.is_some()});let retirement=retirement.unwrap();assert!(!port.applied()&&port.take_ready().is_none());assert_eq!(retirement.submissions.content,0);
  assert_eq!(retirement.reusable(),!fatal,"{retirement:?}");assert_eq!(native::view().0,if fatal{6}else{0});if !fatal{assert!(!engine.finished());}
  reports.push(serde_json::json!({"leg":leg,"retirement":format!("{retirement:?}"),"original_output_joined":port.output_owner_joined(),"reusable":retirement.reusable(),"persistent_worker_alive":!engine.finished()}));ports.push(port);
 }
 let observations=c.state.lock().unwrap().clone();if !fatal{assert_eq!(observations.len(),2);assert_eq!(observations[0]["worker"],observations[1]["worker"]);assert!(!engine.finished());}
 let alive=!engine.finished();let joined=engine.join();assert_eq!(joined,!fatal);drop(ports);library.shutdown().unwrap();
 serde_json::json!({"mode":name,"cfg_test":false,"reports":reports,"task_observations":observations,"admission_finish_observations":c.finished.lock().unwrap().clone(),"persistent_alive_before_shutdown":alive,"original_persistent_join":joined,
  "held_output_join_refused_early_retirement":held,"Rc_final":native::view().0,"module_origins":origins,"ordinary_dispatch":false,"external_DLL_ABI":false,
  "same_worker_reuse":!fatal,"Ports_retained_through_reuse":true,"TaskBinding_inline":size_of::<TaskBinding>(),"TaskPermit_inline":size_of::<TaskRetirementPermit>(),"source_wrapper_bytes":SOURCE_BOX_BYTES,"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout()})
}

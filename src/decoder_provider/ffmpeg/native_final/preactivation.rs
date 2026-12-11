//! GPL-3.0-only. Explicit C6 adoption into real source owners, private SQL Authority.
//! No ordinary info/read/seek publication or per-task/external ABI grant.
use super::*;
use crate::{metadata::technical,decoder_provider::entry_retirement::*,playback::typed_transport::worker::Provider};
use kouphonic_ffmpeg_host::source_final::{ClosedCallback,RetiredBeforeJoin};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
static ROOTS:AtomicBool=AtomicBool::new(false);
static READS:AtomicUsize=AtomicUsize::new(0);
static IOS:AtomicUsize=AtomicUsize::new(0);
pub(crate) fn observed_read(){if active(){READS.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn completed_io(){if active(){IOS.fetch_add(1,Ordering::Relaxed);}}
struct Control{path:PathBuf,mode:String,state:Mutex<Observation>}
struct Observation{facts:Option<technical::Facts>,sql_ready:bool,mutate:bool,mutated:bool,ready:bool,
    before:Option<RetiredBeforeJoin>,receipt:Option<ClosedSource>,result:serde_json::Value}
pub(crate) enum BindingEvent{Bind(technical::Facts,Stamp),Revoke}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
pub(crate) fn roots_done(value:bool){ROOTS.store(value,Ordering::Release);}
fn stamp()->Stamp{Stamp{source_generation:11,session:7,output_epoch:5,device_generation:9,settings_revision:13,
    track_segment:17,handoff_ticket:0,decode_generation:47,membership_revision:19,query_revision:23}}
fn decision(spec:pcm::StreamSpec)->policy::Decision{
    let mut settings=crate::settings::audio::AudioSettings::default();settings.config.force_f64=true;
    let(_,preferences)=settings.config.negotiation().unwrap();
    policy::shared_decision(policy::EndpointKey{id:"source lifetime no-device control".into(),generation:9},
        policy::Source{rate:spec.rate,layout:spec.layout,native:spec.native},preferences,
        policy::Tuple::new(spec.rate,spec.layout.mask(),pcm::Encoding::Float64,policy::HeaderForm::Extensible).unwrap().wire()).unwrap()
}
struct Probe(technical::Facts);
impl technical::Probe for Probe{
    fn probe(&self,source:&import_source::IdentifiedSource,cancel:&AtomicBool)->std::result::Result<technical::Facts,technical::ProbeError>{
        if cancel.load(Ordering::Acquire){return Err(technical::ProbeError::Canceled);}
        if !self.0.matches(source){return Err(technical::ProbeError::SourceChanged);}
        Ok(self.0.clone())
    }
}
/// Called on the actual original App Engine worker with its SAME private owner.
pub(crate) fn original_worker<A:Authority+'static>(owner:&crate::playback::session::source::Owner<A>,mut binding:impl FnMut(BindingEvent)){
    let c=CONTROL.get().unwrap();let mode=c.mode.as_str();let runtime=owner.runtime_for_finalization();let api=runtime.require().unwrap();
    let observation=import_source::identify(&c.path).unwrap();let mut inspected=crate::decoder_provider::inspect(observation,decode::Cancellation::default()).unwrap();
    assert!(matches!(inspected.availability,Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)));
    // Both cancellation allocations are original from before the first callback.
    let control=transport::Control::source_final_control(5);let cancel=control.cancellation(5);let local=decode::Cancellation::default();
    let io=io::FileSource::new(inspected.file.clone(),inspected.observation.clone(),Some(cancel.clone())).unwrap();
    let mut opening=Opening::allocate(runtime.clone(),api,io,local.clone(),None,None,native_reservation::Kind::Mp4).unwrap();
    let src=opening.original_source();assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut opening.id)},abi::OK);let id=opening.id;
    opening.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();
    opening.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();assert_eq!(native::prepare_existing(id),abi::OK);
    let(info,spec)=native::completed_facts(id).unwrap();let mut capabilities=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};
    assert_eq!(unsafe{api.capabilities.unwrap()(&mut capabilities)},abi::OK);
    let facts=OptionalFacts::from_abi(info,spec,&OptionalRuntime{api:Some(api),capabilities,set_id:"C6 completed facts".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:None}).unwrap();
    inspected.spec=Some(facts.spec().unwrap());inspected.optional=Some(facts);inspected.availability=Availability::OptionalFfmpeg(OptionalFormat::Mp4Audio);
    let technical=crate::playback::session::source::facts(&inspected.observation,&inspected).unwrap();
    c.state.lock().unwrap().facts=Some(technical.clone());until(||c.state.lock().unwrap().sql_ready);
    binding(BindingEvent::Bind(technical,stamp()));
    owner.with_final_provider(|provider|{
        let segment=provider.register(inspected,stamp(),decision(facts.spec().unwrap())).unwrap();let identity=segment.identity;
        if mode=="pre-reserve-revoked"{binding(BindingEvent::Revoke);assert!(provider.reserve_entry_cleanup(&segment).is_err());
            assert!(opening.close().is_ok());std::mem::forget((opening,local,cancel,control));
            let mut state=c.state.lock().unwrap();state.ready=true;state.result=serde_json::json!({"reservation_refused":true,"authority_restored":false,"source_created":false});return;}
        let reservation=provider.reserve_entry_cleanup(&segment).unwrap();assert!(provider.reserve_entry_cleanup(&segment).is_err());
        assert!(provider.unregister(identity).is_err());
        if mode=="pre-before-source-revoked"{binding(BindingEvent::Revoke);assert!(provider.validate(&segment).is_err());}
        let token=if mode=="pre-wrong-source"{let mut wrong=src;wrong.length+=1;
            let reservation=reservation.bind_original(wrong,id,&opening.callback.as_ref().unwrap().source.file).err().unwrap().original;
            match reservation.bind_original(src,id,&opening.callback.as_ref().unwrap().source.file){Ok(v)=>v,Err(_)=>panic!("Original reservation not returned")}
        }else{match reservation.bind_original(src,id,&opening.callback.as_ref().unwrap().source.file){Ok(v)=>v,Err(_)=>panic!("Original reservation failed")}};
        let mut file_weak=if mode=="pre-file-weak"{Some(Arc::downgrade(&opening.callback.as_ref().unwrap().source.file))}else{None};
        let mut local_alias=if mode=="pre-local-alias"{Some(local.clone())}else{None};
        let mut transport_alias=if mode=="pre-transport-alias"{Some(cancel.clone())}else{None};
        let entry=provider.entry(&segment).unwrap();
        let mut marker_weak=if mode=="pre-marker-weak"{Some(Arc::downgrade(&entry.diagnostic))}else{None};
        let mut opening=Some(opening);
        let mut value=if mode=="pre-unwind"{None}else{
            provider.active.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).unwrap();
            let permit=Permit(provider.active.clone());let e=provider.entry(&segment).unwrap();
            let guard=SourceGuard::with_local_cancel(segment.clone(),cancel.clone(),local.clone(),provider.authority.clone(),e.diagnostic.clone());
            opening.as_mut().unwrap().callback.as_mut().unwrap().resources().unwrap().selected(facts.codec,facts.mask.count_ones()as usize,if facts.native==pcm::NativeSample::F64{8}else{4}).unwrap();
            let session=Session::adopt_opening(opening.take().unwrap(),facts,info,None);
            Some(FfmpegSource{runtime:runtime.clone(),session:Some(session),pending:None,guard,facts,
                storage:Storage::new(&segment).unwrap(),completion:e.completion.clone(),optional_completion:e.optional_completion.clone(),
                header_gain:e.header_gain.clone(),expected_header_gain:None,expected_origin:None,expected_adts:None,expected_pce:None,
                format:OptionalFormat::Mp4Audio,cursor:0,sought:false,_permit:permit})
        };
        // A live source/guard always prevents a second reservation and unregister.
        if value.is_some(){assert!(provider.reserve_entry_cleanup(&segment).is_err());assert!(provider.unregister(identity).is_err());}
        let mut guard_rejected=false;let mut guard_cause=None;
        if let Some(source)=value.as_mut(){
            let callback=source.session.as_ref().unwrap().callback.as_ref().unwrap();
            assert!(callback.source.transport_cancel.as_ref().unwrap().same_original(&cancel));
            // Foreign allocation with equal epoch cannot impersonate the token.
            let foreign=transport::Control::source_final_control(5).cancellation(5);assert!(!cancel.same_original(&foreign));drop(foreign);
            if mode=="pre-sql-revoked"{c.state.lock().unwrap().mutate=true;until(||c.state.lock().unwrap().mutated);}
            if mode=="pre-canceled"{control.request(6).unwrap();assert!(cancel.is_requested());}
            let checked=source.guard();
            guard_rejected=matches!(mode,"pre-before-source-revoked"|"pre-sql-revoked"|"pre-canceled");
            assert_eq!(checked.is_err(),guard_rejected);
            guard_cause=checked.err().map(|e|format!("{:?}",e.diagnostic.cause));
            if mode=="pre-canceled"{assert!(source.guard.local_cancel().is_requested());}
        }
        if mode=="pre-native-debt"{native::retained_open_debt();}
        // Exact same native/terminal retirement helper as Source::retire;
        // carry the closed callback until all source/guard aliases disappear.
        let callback=if let Some(source)=value.as_mut(){source.retire_closed_callback()}
            else{let opening=opening.as_mut().unwrap();opening.close().map(|()|opening.callback.take()).map_err(|e|e.fault)};
        let callback=match callback{Ok(callback)=>callback,Err(_)=>{
            assert_eq!(mode,"pre-native-debt");std::mem::forget((opening,value,token,local,cancel,control));
            binding(BindingEvent::Revoke);let mut state=c.state.lock().unwrap();state.ready=true;
            state.result=serde_json::json!({"native_debt_retained":true,"entry_removed":false,"callback_retired":false});return;
        }};
        let receipt=native::closed_receipt(id,src).unwrap();let mut callback=callback.unwrap();
        drop(opening);drop(value);drop(local);drop(cancel);drop(control);
        let mut local_refused=false;let mut transport_refused=false;
        if local_alias.is_some(){assert!(!callback.cancel.final_lifetime_exclusive());local_refused=true;local_alias.take();}
        if transport_alias.is_some(){assert!(!callback.source.transport_cancel.as_mut().unwrap().final_lifetime_exclusive());transport_refused=true;transport_alias.take();}
        assert!(callback.cancel.final_lifetime_exclusive());assert!(callback.source.transport_cancel.as_mut().unwrap().final_lifetime_exclusive());
        let file=callback.source.file.clone();
        // SAFETY: same actual closed Session callback; source/guard/permit dropped,
        // completed synchronous I/O and both cancellation backings exclusive.
        // Original process import fence survives callback destruction and join.
        let closed=unsafe{ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime.clone()},src,id,&file)};drop(file);
        let bound=match token.bind_closed(closed){Ok(v)=>v,Err(_)=>panic!("Saved cleanup did not match")};
        let retired=match bound.retire_on_original(){Ok(v)=>v,Err(_)=>panic!("Original thread changed")};
        assert!(native_reservation::snapshot().is_none());assert_eq!(native::view().0,6);
        let mut alias_refused=false;
        let before=match provider.unregister_retired_callback(identity,retired){Ok(v)=>v,Err(e)=>{
            assert!(matches!(mode,"pre-file-weak"|"pre-marker-weak"));assert_eq!(exclusive_error(&c.path),Some(32));
            file_weak.take();marker_weak.take();alias_refused=true;
            match provider.unregister_retired_callback(identity,e.original){Ok(v)=>v,Err(_)=>panic!("Original retry failed")}
        }};
        assert!(provider.entries.iter().all(Option::is_none));assert!(exclusive(&c.path));assert_eq!(native::view().0,6);
        binding(BindingEvent::Revoke);
        let mut state=c.state.lock().unwrap();state.before=Some(before);state.receipt=Some(receipt);state.ready=true;
        state.result=serde_json::json!({"cleanup_reserved_before_SourceGuard":true,"source_created":mode!="pre-unwind",
            "original_Session_adopted_from_C6_Opening":mode!="pre-unwind","guard_rejected":guard_rejected,"guard_cause":guard_cause,
            "authority_restored":false,"callback_retired":true,"entry_removed":true,"File_closed_before_join":true,
            "transport_same_allocation_epoch":true,"foreign_transport_refused":true,"transport_alias_refused":transport_refused,
            "local_alias_refused":local_refused,"entry_alias_refused_original_retry":alias_refused,
            "unwind_before_source":mode=="pre-unwind","wrong_source_refused_original_retry":mode=="pre-wrong-source"});
        drop(state);if mode=="pre-worker-panic"{panic!("Expected original worker panic after retirement");}
    });
}
pub fn run(path:&Path,mode:&str)->serde_json::Value{
    assert!(!cfg!(test));assert!(matches!(mode,"pre-clean"|"pre-before-source-revoked"|"pre-sql-revoked"|"pre-canceled"|
        "pre-transport-alias"|"pre-local-alias"|"pre-file-weak"|"pre-marker-weak"|"pre-unwind"|"pre-native-debt"|
        "pre-reserve-revoked"|"pre-wrong-source"|"pre-foreign-join"|"pre-worker-panic"));
    let origins=original_module_origins();let c=Arc::new(Control{path:path.to_owned(),mode:mode.into(),state:Mutex::new(Observation{
        facts:None,sql_ready:false,mutate:false,mutated:false,ready:false,before:None,receipt:None,result:serde_json::Value::Null})});
    assert!(CONTROL.set(c.clone()).is_ok());let installation=std::env::current_exe().unwrap().parent().unwrap().join("preactivation-install");
    std::fs::create_dir(&installation).unwrap();let exe=installation.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation identity").unwrap();
    let paths=crate::storage::AppPaths::from_executable(&exe).unwrap();let mut library=crate::worker::LibraryWorker::start(paths).unwrap();
    let mut engine=crate::playback::app_engine::start(library.playback_authority(),diagnostic_runtime()).unwrap();
    until(||c.state.lock().unwrap().facts.is_some());let facts=c.state.lock().unwrap().facts.clone().unwrap();
    library.install_technical_probe(Arc::new(Probe(facts.clone()))).unwrap();
    let request=library.try_import_source(crate::worker::SourceKind::File,path).unwrap();
    until(||{let p=library.import_progress();p.request_id==request&&p.retired});let progress=library.import_progress();
    assert_eq!(progress.errors,0);assert_eq!(progress.committed,1);
    let track=crate::query::TrackId::new(1).unwrap();let proof=library.playback_authority();assert!(proof.check(track,&facts).is_ok());
    let mut wrong=facts.clone();wrong.stream.spec_revision+=1;assert!(proof.check(track,&wrong).is_err());
    c.state.lock().unwrap().sql_ready=true;
    until(||{
        let mutate=c.state.lock().unwrap().mutate;
        if mutate&&!c.state.lock().unwrap().mutated{
            library.try_remove_source(crate::worker::SourceId::new(1).unwrap(),Some(track),70).unwrap();
            let mut result=None;until(||{result=library.poll_source_result();result.is_some()});result.unwrap().result.unwrap();
            assert!(proof.check(track,&facts).is_err());c.state.lock().unwrap().mutated=true;
        }
        c.state.lock().unwrap().ready
    });
    assert_eq!(native::view().0,6);let file_closed=exclusive(path);let mut foreign=false;
    if mode=="pre-foreign-join"{let join=OriginalJoin::join(std::thread::spawn(||true));let mut state=c.state.lock().unwrap();
        let before=state.before.take().unwrap();state.before=Some(join.finish_pre_retired(before).err().unwrap());foreign=true;}
    let api=native::api();let mut id=999;let source=abi::Source{size:size_of::<abi::Source>()as u32,flags:0,context:std::ptr::null_mut(),length:0,read_at:Some(read_at)};
    assert_eq!(unsafe{api.open.unwrap()(&source,abi::AUTO,&mut id)},abi::BUSY);assert_eq!(id,0);
    engine.request_close();until(||engine.finished());assert_eq!(native::view().0,6);let join=engine.join_original_source().unwrap();let clean=join.clean();
    let mut state=c.state.lock().unwrap();let mut released=false;
    if let Some(before)=state.before.take(){match join.finish_pre_retired(before){Ok(host)=>{
        assert!(ROOTS.load(Ordering::Acquire));assert_eq!(state.receipt.take().unwrap().release(host),abi::OK);released=true;
    },Err(before)=>state.before=Some(before)}}
    let expected=!matches!(mode,"pre-native-debt"|"pre-reserve-revoked"|"pre-worker-panic");assert_eq!(released,expected);
    assert_eq!(native::view().0,if expected{0}else{6});let result=state.result.clone();drop(state);let sql_queries=proof.proof_queries();
    drop(proof);library.shutdown().unwrap();
    serde_json::json!({"mode":mode,"cfg_test":false,"result":result,"SQL_import_committed":progress.committed,
        "SQL_proof_queries":sql_queries,"SQL_wrong_facts_refused":true,"SQL_membership_removed":mode=="pre-sql-revoked",
        "actual_private_Authority_binding":true,"File_closed_before_join":file_closed,"Rc_before_join":6,"Rc_final":native::view().0,
        "original_join_clean":clean,"foreign_join_refused":foreign,"original_family_retired":ROOTS.load(Ordering::Acquire),
        "ordinary_dispatch":false,"per_task_retirement_permit":false,"external_DLL_ABI":false,"module_origins":origins,
        "adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),"source_wrapper_bytes":SOURCE_BOX_BYTES,"actual_callback_reads":READS.load(Ordering::Acquire),"actual_IO_completions":IOS.load(Ordering::Acquire)})
}

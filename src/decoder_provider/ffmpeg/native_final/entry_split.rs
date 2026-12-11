//! Registered provider Entry + same native callback/File, not a SQL admission.
use super::*;
use crate::decoder_provider::entry_retirement::*;
use crate::playback::typed_transport::worker::Provider;
use kouphonic_ffmpeg_host::source_final::{ClosedCallback,RetiredBeforeJoin};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
static ROOTS:AtomicBool=AtomicBool::new(false);
static READ:AtomicUsize=AtomicUsize::new(0);
static IO:AtomicUsize=AtomicUsize::new(0);
struct Control{path:PathBuf,mode:String,state:Mutex<Observation>}
struct Observation{ready:bool,before:Option<RetiredBeforeJoin>,receipt:Option<ClosedSource>,facts:serde_json::Value}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
pub(crate) fn observed_read(){if active(){READ.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn completed_io(){if active(){IO.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn roots_done(value:bool){ROOTS.store(value,Ordering::Release);}
struct StrictAuthority{valid:Arc<AtomicBool>,bound:Option<pcm::Identity>,rate:u32,mask:u32}
impl Authority for StrictAuthority{
    fn validate(&mut self,s:&worker::Segment)->Result<()>{
        if !self.valid.load(Ordering::Acquire)||s.identity.source==0||s.spec.rate!=self.rate||s.spec.layout.mask()!=self.mask||
            s.identity.source_generation!=11||s.identity.session!=7||s.identity.output_epoch!=5||s.identity.device_generation!=9||
            s.identity.settings_revision!=13||s.identity.segment!=17||s.decode_generation!=47||s.membership_revision!=19||s.query_revision!=23||
            self.bound.is_some_and(|i|i!=s.identity){return Err(stale());}
        self.bound.get_or_insert(s.identity);Ok(())
    }
}
fn decision(spec:pcm::StreamSpec)->policy::Decision{
    policy::shared_decision(policy::EndpointKey{id:"registered-retirement-no-device".into(),generation:9},
        policy::Source{rate:spec.rate,layout:spec.layout,native:spec.native},
        policy::Preferences{precision:pcm::PrecisionPolicy::ForceF64,..Default::default()},
        policy::Tuple::new(spec.rate,spec.layout.mask(),pcm::Encoding::Float64,policy::HeaderForm::Extensible).unwrap().wire()).unwrap()
}
fn stamp()->Stamp{Stamp{source_generation:11,session:7,output_epoch:5,device_generation:9,settings_revision:13,
    track_segment:17,handoff_ticket:0,decode_generation:47,membership_revision:19,query_revision:23}}
fn caps_runtime(api:abi::Api)->OptionalRuntime{
    let mut capabilities=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};
    assert_eq!(unsafe{api.capabilities.unwrap()(&mut capabilities)},abi::OK);
    OptionalRuntime{api:Some(api),capabilities,set_id:"completed C6 diagnostic facts only".into(),unavailable:String::new(),
        poisoned:AtomicBool::new(false),header_policy:None}
}
pub(crate) fn original_worker<A:Authority+'static>(owner:&crate::playback::session::source::Owner<A>){
    let c=CONTROL.get().unwrap();let runtime=owner.runtime_for_finalization();let api=runtime.require().unwrap();
    // Recognition and the callback borrow the SAME verified File allocation.
    let observation=import_source::identify(&c.path).unwrap();let mut inspected=crate::decoder_provider::inspect(observation,decode::Cancellation::default()).unwrap();
    assert!(matches!(inspected.availability,Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)));
    let source=io::FileSource::new(inspected.file.clone(),inspected.observation.clone(),None).unwrap();
    let mut opening=Opening::allocate(runtime.clone(),api,source,decode::Cancellation::default(),None,None,native_reservation::Kind::Mp4).unwrap();
    let src=opening.original_source();assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut opening.id)},abi::OK);let id=opening.id;
    opening.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();
    opening.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();assert_eq!(native::prepare_existing(id),abi::OK);
    let(info,spec)=native::completed_facts(id).unwrap();let facts=OptionalFacts::from_abi(info,spec,&caps_runtime(api)).unwrap();
    inspected.spec=Some(facts.spec().unwrap());inspected.optional=Some(facts);inspected.availability=Availability::OptionalFfmpeg(OptionalFormat::Mp4Audio);
    let valid=Arc::new(AtomicBool::new(true));let mut provider=DecoderProvider::with_runtime(StrictAuthority{valid:valid.clone(),bound:None,rate:spec.sample_rate,mask:spec.speaker_mask as u32},runtime.clone());
    let segment=provider.register(inspected,stamp(),decision(facts.spec().unwrap())).unwrap();let identity=segment.identity;
    let mut bind_revoked=false;
    if c.mode=="registered-bind-revoked"{valid.store(false,Ordering::Release);
        bind_revoked=provider.bind_entry_callback(&segment,src,id,&opening.callback.as_ref().unwrap().source.file).is_err();assert!(bind_revoked);
        // No original cleanup token was granted before revocation. Do not
        // restore authority to obtain one; retain the known original owners.
        assert!(opening.close().is_ok());assert!(provider.unregister(identity).is_err());
        std::mem::forget((provider,opening));let mut out=c.state.lock().unwrap();out.ready=true;
        out.facts=serde_json::json!({"native_close":0,"callback_retired":false,"entry_removed":false,
            "bind_revocation_refused":true,"authority_restored":false,"ordinary_unregister_refused":true});return;
    }
    let token=provider.bind_entry_callback(&segment,src,id,&opening.callback.as_ref().unwrap().source.file).unwrap();
    assert!(provider.bind_entry_callback(&segment,src,id,&opening.callback.as_ref().unwrap().source.file).is_err());
    let ordinary_before=provider.unregister(identity).is_err();assert!(ordinary_before);
    let mut lease=if c.mode=="registered-lease"{Some(provider.pin(&segment).unwrap())}else{None};
    let mut file_strong=if c.mode=="registered-file-strong"{Some(opening.callback.as_ref().unwrap().source.file.clone())}else{None};
    let mut file_weak=if c.mode=="registered-file-weak"{Some(Arc::downgrade(&opening.callback.as_ref().unwrap().source.file))}else{None};
    let mut marker_weak=if c.mode=="registered-marker-weak"{Some(Arc::downgrade(&provider.entries.iter().flatten().find(|e|e.segment.identity==identity).unwrap().diagnostic))}else{None};
    let mut completion=if c.mode=="registered-completion"{Some(provider.entries.iter().flatten().find(|e|e.segment.identity==identity).unwrap().completion.clone())}else{None};
    let mut cancel_owner=if c.mode=="registered-cancel"{Some(opening.callback.as_ref().unwrap().cancel.clone())}else{None};
    if c.mode=="registered-native-debt"{native::retained_open_debt();}
    if opening.close().is_err(){
        assert_eq!(c.mode,"registered-native-debt");assert!(provider.unregister(identity).is_err());std::mem::forget((provider,token));
        let mut out=c.state.lock().unwrap();out.ready=true;out.facts=serde_json::json!({"native_close":10,"callback_retired":false,"entry_removed":false,"ordinary_unregister_refused":true});return;
    }
    let receipt=native::closed_receipt(id,src).unwrap();let mut callback=opening.callback.take().unwrap();
    let mut cancel_refused=false;
    if cancel_owner.is_some(){assert!(!callback.cancel.final_lifetime_exclusive());assert_eq!(native::view().0,6);
        assert!(provider.unregister(identity).is_err());cancel_refused=true;cancel_owner.take();}
    assert!(callback.cancel.final_lifetime_exclusive());
    // The original source has no transport token; the shared Entry File is the
    // intentional remaining alias. No source decoder/I/O frame survives close.
    assert!(callback.source.transport_cancel.is_none());
    let callback_file=callback.source.file.clone();
    // SAFETY: same original closed Callback/Source/File/event/reservation. The
    // process import fence remains alive; File finality is separately certified.
    let closed=unsafe{ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime},src,id,&callback_file)};drop(callback_file);
    let registered=match token.bind_closed(closed){Ok(v)=>v,Err(_)=>panic!("Original Entry/callback token did not bind")};
    let mut thread_refused=false;
    let registered=if c.mode=="registered-wrong-thread"{
        let original=std::thread::spawn(move||match registered.retire_on_original(){Err(original)=>original,Ok(_)=>panic!("Foreign callback destruction granted")}).join().unwrap();
        assert_eq!(exclusive_error(&c.path),Some(32));assert_eq!(native::view().0,6);thread_refused=true;original
    }else{registered};
    let retired=match registered.retire_on_original(){Ok(v)=>v,Err(_)=>panic!("Original callback thread changed")};
    assert!(native_reservation::snapshot().is_none());
    // Callback and its event/token are now physically gone; Entry still holds
    // its original File and ordinary unregister still sees the protected marker.
    assert_eq!(exclusive_error(&c.path),Some(32));assert_eq!(native::view().0,6);
    let ordinary_after=provider.unregister(identity).is_err();assert!(ordinary_after);
    let mut retired=retired;let mut stale_refused=false;let mut owner_refused=false;
    if c.mode=="registered-wrong-identity"{
        let mut wrong=identity;wrong.source_generation+=1;
        retired=provider.unregister_retired_callback(wrong,retired).err().unwrap().original;stale_refused=true;
    }
    if c.mode=="registered-wrong-owner"{
        let mut other=DecoderProvider::with_runtime(StrictAuthority{valid:valid.clone(),bound:None,rate:spec.sample_rate,mask:spec.speaker_mask as u32},diagnostic_runtime());
        retired=other.unregister_retired_callback(identity,retired).err().unwrap().original;owner_refused=true;
    }
    let mut revoked_cleanup=false;
    if c.mode=="registered-authority-revoked"{valid.store(false,Ordering::Release);assert!(provider.validate(&segment).is_err());revoked_cleanup=true;}
    let mut alias_refused=false;
    let before=match provider.unregister_retired_callback(identity,retired){
        Ok(v)=>v,
        Err(refused)=>{assert!(matches!(c.mode.as_str(),"registered-lease"|"registered-file-strong"|"registered-file-weak"|"registered-marker-weak"|"registered-completion"),"{}",refused.error.diagnostic.detail);
            assert!(provider.entries.iter().flatten().any(|e|e.segment.identity==identity));assert_eq!(exclusive_error(&c.path),Some(32));assert_eq!(native::view().0,6);
            lease.take();file_strong.take();file_weak.take();marker_weak.take();completion.take();alias_refused=true;
            match provider.unregister_retired_callback(identity,refused.original){Ok(v)=>v,Err(e)=>panic!("Same original retirement retry: {}",e.error.diagnostic.detail)}
        }
    };
    assert!(provider.entries.iter().all(Option::is_none));assert!(exclusive(&c.path));assert_eq!(native::view().0,6);drop(provider);
    let mut out=c.state.lock().unwrap();out.ready=true;out.before=Some(before);out.receipt=Some(receipt);
    out.facts=serde_json::json!({"native_close":0,"callback_retired":true,"entry_removed":true,"File_closed_before_join":true,
        "native_token_returned_before_join":true,"ordinary_before_refused":ordinary_before,"ordinary_after_refused":ordinary_after,
        "alias_refused_and_original_retry":alias_refused,"stale_identity_refused":stale_refused,"wrong_owner_refused":owner_refused,
        "cancellation_owner_refused":cancel_refused,"wrong_callback_thread_refused":thread_refused,
        "bind_revocation_refused":bind_revoked,"saved_cleanup_after_revocation":revoked_cleanup,"same_File_allocation":true});
    drop(out);if c.mode=="registered-worker-panic"{panic!("Expected original worker panic after Entry/File retirement");}
}
pub fn run(path:&Path,mode:&str)->serde_json::Value{
    assert!(!cfg!(test));assert!(matches!(mode,"registered-clean"|"registered-lease"|"registered-file-strong"|"registered-file-weak"|
        "registered-marker-weak"|"registered-completion"|"registered-wrong-identity"|"registered-wrong-owner"|"registered-authority-revoked"|
        "registered-bind-revoked"|"registered-native-debt"|"registered-foreign-join"|"registered-abandoned"|"registered-worker-panic"|
        "registered-cancel"|"registered-wrong-thread"));
    let origins=original_module_origins();let c=Arc::new(Control{path:path.to_owned(),mode:mode.into(),state:Mutex::new(Observation{ready:false,before:None,receipt:None,facts:serde_json::Value::Null})});
    assert!(CONTROL.set(c.clone()).is_ok());let installation=std::env::current_exe().unwrap().parent().unwrap().join("entry-split-install");std::fs::create_dir(&installation).unwrap();
    let exe=installation.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation identity").unwrap();let paths=crate::storage::AppPaths::from_executable(&exe).unwrap();
    let mut library=crate::worker::LibraryWorker::start(paths).unwrap();let mut engine=crate::playback::app_engine::start(library.playback_authority(),diagnostic_runtime()).unwrap();
    until(||c.state.lock().unwrap().ready);assert_eq!(native::view().0,6);
    let file_before=exclusive(path);assert_eq!(file_before,!matches!(mode,"registered-native-debt"|"registered-bind-revoked"));
    let mut foreign=false;
    if mode=="registered-foreign-join"{let join=OriginalJoin::join(std::thread::spawn(||true));let mut out=c.state.lock().unwrap();
        match join.finish_pre_retired(out.before.take().unwrap()){Err(before)=>{out.before=Some(before);foreign=true},Ok(_)=>panic!("Foreign join granted release")};}
    // Physical callback/File retirement and host token return grant no reuse.
    let api=native::api();let src=abi::Source{size:size_of::<abi::Source>()as u32,flags:0,context:std::ptr::null_mut(),read_at:Some(read_at),length:0};let mut id=0;
    assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut id)},abi::BUSY);assert_eq!(id,0);
    engine.request_close();until(||engine.finished());assert_eq!(native::view().0,6);
    let join=engine.join_original_source().unwrap();let clean=join.clean();let mut out=c.state.lock().unwrap();let mut released=false;
    if mode!="registered-abandoned"{if let Some(before)=out.before.take(){match join.finish_pre_retired(before){
        Ok(host)=>{assert!(ROOTS.load(Ordering::Acquire));assert_eq!(out.receipt.take().unwrap().release(host),abi::OK);released=true;},
        Err(before)=>out.before=Some(before),
    }}}
    let expected=!matches!(mode,"registered-native-debt"|"registered-bind-revoked"|"registered-abandoned"|"registered-worker-panic");assert_eq!(released,expected);assert_eq!(native::view().0,if expected{0}else{6});
    let facts=out.facts.clone();drop(out);library.shutdown().unwrap();
    serde_json::json!({"mode":mode,"cfg_test":false,"observations":facts,"actual_reads":READ.load(Ordering::Acquire),"actual_completed_IO":IO.load(Ordering::Acquire),
        "File_closed_before_join":file_before,"Rc_before_join":6,"Rc_final":native::view().0,"original_join_clean":clean,
        "original_private_Engine_roots_retired":ROOTS.load(Ordering::Acquire),"foreign_join_refused":foreign,"module_origins":origins,
        "adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),"ordinary_admission":false,"external_DLL_ABI_binding":false,
        "SQL_transport_source_binding":false,"registered_provider_authority":"strict diagnostic authority; actual register/bind/unregister"})
}

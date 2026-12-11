//! Normal application startup/provider/tasks with a deterministic endpoint.
//! Ordinary smoke needs no diagnostic feature; optional structural processing
//! observers expose no native mutation/numerical permit helper or physical output.
pub use kouphonic::{pcm,playback,settings};
use std::{path::Path,sync::{Arc,atomic::Ordering},time::{Duration,Instant}};
#[path="support/application_native_output.rs"]mod output;
fn until(mut done:impl FnMut()->bool){let deadline=Instant::now()+Duration::from_secs(20);while !done(){assert!(Instant::now()<deadline,"Application owner did not finish");std::thread::sleep(Duration::from_millis(1));}}
fn import(library:&kouphonic::worker::LibraryWorker,path:&Path,track:i64)->kouphonic::worker::LibrarySource{
 let id=library.try_import_source(kouphonic::worker::SourceKind::File,path).unwrap();until(||{let p=library.import_progress();p.request_id==id&&p.retired});assert_eq!(library.import_progress().committed,1);assert_eq!(library.import_progress().errors,0);
 library.try_source(kouphonic::query::TrackId::new(track).unwrap(),31).unwrap();let mut source=None;until(||{if let Some(kouphonic::worker::LibraryResult::Source{source:s,..})=library.try_result(){source=s;}source.is_some()});source.unwrap()
}
static FAIL_CLOSE:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
fn output_close_error()->Option<playback::typed_transport::Error>{FAIL_CLOSE.load(Ordering::Acquire).then_some(playback::typed_transport::Error::Device(-95))}
#[path="support/application_codecs.rs"]mod codecs;
#[path="support/application_native_heap.rs"]mod native_heap;
fn main(){
 #[cfg(feature="application-integration-controls")]
 if std::env::args().nth(1).as_deref()==Some("opus-wait-timeout"){return multichannel::timeout_check();}
 #[cfg(feature="application-integration-controls")]
 if std::env::args().nth(1).as_deref()==Some("opus-multichannel"){return multichannel::run();}
 if matches!(std::env::args().nth(1).as_deref(),Some("dll-oom"|"dll-c-oom")){return native_heap::run();}
 if std::env::args().nth(1).as_deref()==Some("limits"){return limits();}
 if std::env::args().nth(1).as_deref()==Some("codecs"){return codecs::run();}
 #[cfg(feature="application-integration-controls")]
 if std::env::args().nth(1).as_deref()==Some("opus-processing"){return opus_processing::run();}
 #[cfg(feature="application-integration-controls")]
 if std::env::args().nth(1).as_deref()==Some("opus-resume"){return opus_resume::run();}
 #[cfg(feature="application-integration-controls")]
 if std::env::args().nth(1).as_deref()==Some("opus-coordinator"){return coordinator::run();}
 if std::env::args().nth(1).as_deref()==Some("opus")||std::env::args().nth(1).as_deref()==Some("opus-policy"){return opus();}
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available(),"{}",runtime.unavailable_reason());assert_eq!(runtime.production_mask(),31);assert_eq!(runtime.header_gain_policy().unwrap().policy_revision.get(),1008);
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));let packet=workspace.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-external-seek-r1");
 let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(packet.join("CONTINUATION_INPUTS_V2.json")).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("smoke-install-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();
 let mut engine=playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime.clone()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();
 let sources=[import(&library,&workspace.join(inputs[0]["media"]["path"].as_str().unwrap()),1),import(&library,&workspace.join(inputs[1]["media"]["path"].as_str().unwrap()),2)];
 let trace=Arc::new(output::Trace::default());trace.buffer_frames.store(64,Ordering::Release);trace.rate.store(8000,Ordering::Release);let sink=trace.clone();
 let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();
 let force_f64=std::env::args().nth(1).as_deref()!=Some("adaptive");
 let mut settings=settings::audio::AudioSettings::default();settings.config.force_f64=force_f64;player.capture_settings(settings).unwrap();player.set_gain(0.5).unwrap();
 let format=|frames|playback::decoder::DecoderFormat{sample_rate:8000,channels:1,bits_per_sample:32,total_frames:frames};
 if std::env::args().nth(1).as_deref()==Some("failure"){
  FAIL_CLOSE.store(true,Ordering::Release);let g=player.play_source(&sources[1],format(2011),library.database_generation(),44).unwrap();until(||{let s=player.snapshot();s.generation==g&&s.worker_completed});assert!(player.snapshot().failure.is_some());assert!(!runtime.available());assert!(player.resume().is_err());
  drop(player);let joined=engine.join();assert!(!joined);library.shutdown().unwrap();
  println!("{}",serde_json::json!({"normal_provider_and_task":true,"failed_output_close_refuses_reuse":true,"persistent_join":joined,"runtime_poisoned":!runtime.available(),"physical_output":false}));return;
 }
 let oracle=|index:usize|{let bytes=std::fs::read(workspace.join(inputs[index]["oracle"]["path"].as_str().unwrap())).unwrap();bytes.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))*0.5).collect::<Vec<_>>()};
 let b=oracle(1);let mut checks=Vec::new();
 for target in [1024,2011]{
  trace.freeze_consumption.store(true,Ordering::Release);let old=player.play_source(&sources[1],format(2011),library.database_generation(),41).unwrap();
  until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==old&&s.state==playback::device::DeviceState::Playing&&s.submitted_content_frames>0});assert!(player.snapshot().seek_available);
  let generation=player.seek(target).unwrap();trace.freeze_consumption.store(false,Ordering::Release);
  until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==generation&&s.worker_completed});
  let s=player.snapshot();assert_eq!(s.state,playback::device::DeviceState::Ended);assert!(s.output_stop_acknowledged);assert_eq!(s.submitted_content_frames,2011-target);assert_eq!(s.played_position_frames,2011);
  let sessions=trace.sessions.lock().unwrap();let out=sessions.last().unwrap().lock().unwrap();assert!(out.closed);let expected=&b[target as usize..];assert!(out.samples.len()>=expected.len());let error=out.samples.iter().zip(expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max);assert!(error<=2e-5);checks.push(serde_json::json!({"seek":target,"content":s.submitted_content_frames,"error":error}));
 }
 // Actual cancellation/ordered task retirement, followed by replay on the same worker.
 trace.freeze_consumption.store(true,Ordering::Release);let g=player.play_source(&sources[1],format(2011),library.database_generation(),42).unwrap();until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?}");s.generation==g&&s.submitted_content_frames>0});let stopped=player.stop().unwrap();until(||{let s=player.snapshot();s.generation==stopped&&s.worker_completed});assert_eq!(player.snapshot().state,playback::device::DeviceState::Stopped);trace.freeze_consumption.store(false,Ordering::Release);
 let g=player.resume().unwrap();until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==g&&s.worker_completed});assert_eq!(player.snapshot().submitted_content_frames,2011);
 player.enable_continuous();let g=player.play_source(&sources[0],format(37),library.database_generation(),43).unwrap();let next=player.queue_successor(Some(&sources[1]),library.database_generation(),43).unwrap().unwrap();let mut final_sent=false;
 until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());if s.source_session==next&&player.needs_successor()&&!final_sent{player.queue_successor(None,0,0).unwrap();final_sent=true;}s.generation==g&&s.worker_completed});let s=player.snapshot();assert_eq!(s.state,playback::device::DeviceState::Ended);assert_eq!(s.submitted_content_frames,2048);assert!(s.output_stop_acknowledged&&final_sent);
 let expected:Vec<_>=oracle(0).into_iter().chain(b).collect();{let sessions=trace.sessions.lock().unwrap();let out=sessions.last().unwrap().lock().unwrap();assert!(out.closed&&out.samples.len()>=expected.len());let error=out.samples.iter().zip(&expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max);assert!(error<=2e-5);checks.push(serde_json::json!({"automatic_next_content":s.submitted_content_frames,"error":error}));}
 drop(player);let joined=engine.join();assert!(joined);library.shutdown().unwrap();assert!(runtime.available());
 println!("{}",serde_json::json!({"normal_application":true,"ForceF64":force_f64,"diagnostic_features":false,"checks":checks,"stop_replay":true,"persistent_join":joined,"native_set":runtime.set_id(),"physical_output":false}));
}
fn limits(){
 use kouphonic_ffmpeg_abi as a;
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available(),"{}",runtime.unavailable_reason());
 let value=kouphonic_ffmpeg_host::lifecycle::runtime_limits();
 let typed=kouphonic_ffmpeg_host::lifecycle::native_heap().unwrap();let shared=kouphonic_ffmpeg_host::lifecycle::shared_heap().unwrap();
 kouphonic_ffmpeg_host::storage_policy::validate(value,typed,shared).unwrap();
 let mut bad=shared;bad.static_bytes+=1;assert!(kouphonic_ffmpeg_host::storage_policy::validate(value,typed,bad).is_err());
 let mut bad=typed;bad.static_bytes+=1;assert!(kouphonic_ffmpeg_host::storage_policy::validate(value,bad,shared).is_err());
 let mut bad=shared;bad.c_bytes+=1;assert!(kouphonic_ffmpeg_host::storage_policy::validate(value,typed,bad).is_err());

 let changes:[fn(&mut a::NativeRuntimeLimitsV1);15]=[
  |v|v.size+=1,|v|v.version+=1,|v|v.adapter_static_bytes+=1,|v|v.lifecycle_static_bytes+=1,
  |v|v.publication_tls_payload_bytes+=1,|v|v.lifecycle_tls_payload_bytes+=1,
  |v|v.per_allocation_bytes+=1,|v|v.metadata_bytes+=1,|v|v.metadata_items+=1,
  |v|v.metadata_depth+=1,|v|v.source_slots+=1,|v|v.flags=0,|v|v.flags=2,|v|v.typed_source_grant_bytes+=1,
  |v|*v=Default::default(),
 ];
 for change in changes{let mut changed=value;change(&mut changed);assert!(kouphonic_ffmpeg_host::source_boundary::validate_runtime_limits(changed).is_err());}
 let requests=[(0,80),(2,80),(1,0),(1,79),(1,81)];
 for(version,bytes)in requests{let mut out=value;assert_eq!(kouphonic_ffmpeg_host::lifecycle::runtime_limits_request(version,bytes,&mut out),a::INVALID);assert_eq!(out,value);}
 let mut out=a::NativeRuntimeLimitsV1::default();assert_eq!(kouphonic_ffmpeg_host::lifecycle::runtime_limits_request(1,80,&mut out),a::OK);assert_eq!(out,value);
 println!("{}",serde_json::json!({"policy":runtime.header_gain_policy().unwrap().policy_revision.get(),"runtime_limits_flags":value.flags,"joined_native_storage_policy":kouphonic_ffmpeg_host::storage_policy::accounting(),"joined_static_mismatch_refusals":3,"native_static_singleton_components":value.adapter_static_bytes+value.lifecycle_static_bytes,"adapter_static":value.adapter_static_bytes,"lifecycle_static":value.lifecycle_static_bytes,"publication_TLS_payload_per_calling_thread":value.publication_tls_payload_bytes,"lifecycle_TLS_payload_per_calling_thread":value.lifecycle_tls_payload_bytes,"typed_source_grant":value.typed_source_grant_bytes,"native_per_allocation_limit":value.per_allocation_bytes,"encoded_metadata_limit":value.metadata_bytes,"metadata_items":value.metadata_items,"metadata_depth":value.metadata_depth,"source_slots":value.source_slots,"limit_or_geometry_mismatch_refusals":changes.len(),"invalid_C_requests_unchanged":requests.len(),"complete_native_or_process_memory":false,"physical_output":false}));
}
#[cfg(feature="application-integration-controls")]
#[path="support/application_opus_coordinator.rs"]mod coordinator;
#[cfg(feature="application-integration-controls")]
#[path="support/application_opus_resume.rs"]mod opus_resume;
#[cfg(feature="application-integration-controls")]
#[path="support/application_opus_processing.rs"]mod opus_processing;
#[cfg(feature="application-integration-controls")]
#[path="support/application_opus_multichannel.rs"]mod multichannel;
fn opus(){
 let policy_mode=std::env::args().nth(1).as_deref()==Some("opus-policy");
 #[cfg(not(feature="application-integration-controls"))]assert!(!policy_mode,"Policy controls require the explicit structural-observer feature");
 let runtime=unsafe{kouphonic::decoder_provider::OptionalRuntime::initialize_opus_qualification_startup()};assert!(runtime.available(),"{}",runtime.unavailable_reason());assert_eq!(runtime.header_gain_policy().unwrap().policy_revision.get(),1001);
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));let packet=workspace.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-external-seek-r1");
 let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(if policy_mode{workspace.join("dev/research/application-opus-r128-inputs/inputs.json")}else{packet.join("OPUS_GAIN_INPUTS.json")}).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("opus-install-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime.clone()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();
 eprintln!("Opus qualification: importing generated inputs");
 let sources:Vec<_>=inputs["fixtures"].as_array().unwrap().iter().enumerate().map(|(i,row)|import(&library,&if policy_mode{workspace.join(row["path"].as_str().unwrap())}else{packet.join(row["path"].as_str().unwrap())},1+i as i64)).collect();
 eprintln!("Opus qualification: generated inputs admitted");
 let trace=Arc::new(output::Trace::default());trace.rate.store(48000,Ordering::Release);trace.buffer_frames.store(256,Ordering::Release);let sink=trace.clone();let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();
 // Leave headroom below the existing final wire clipping policy so the
 // complete output ratio measures decoder gain rather than final saturation.
 player.set_gain(0.125).unwrap();
 #[cfg(feature="application-integration-controls")]if policy_mode{kouphonic::application_processing_controls::enable(&player);}
 let mut checks=Vec::new();let mut baseline:Option<Vec<f64>>=None;
 for force_f64 in [true,false]{
  #[cfg(feature="application-integration-controls")]
  let profile = policy_mode.then(|| {
   let (profile, intent) = kouphonic::application_processing_controls::capture(!force_f64, if force_f64 { 1 } else { 2 });
   player.capture_initial_dsp_intent(intent, false).unwrap();
   (profile, intent)
  });
  let mut settings=settings::audio::AudioSettings::default();settings.config.force_f64=force_f64;settings.revision=if force_f64{1}else{2};player.capture_settings(settings).unwrap();
  for (index,source) in sources.iter().enumerate(){let guard_seek=index==0&&force_f64;if guard_seek{trace.freeze_consumption.store(true,Ordering::Release);}
   eprintln!("Opus qualification: start force_f64={force_f64} fixture={index} policy={policy_mode}");
   #[cfg(feature="application-integration-controls")]
   let mut ready_count=0;
   #[cfg(not(feature="application-integration-controls"))]
   let ready_count=0;
   #[cfg(feature="application-integration-controls")]let mut observer=profile.as_ref().map(|(p,i)|kouphonic::application_processing_controls::Observer::new(p.clone(),*i));
   let generation=player.play_source(source,playback::decoder::DecoderFormat{sample_rate:48000,channels:2,bits_per_sample:32,total_frames:32768},library.database_generation(),51+index as u64).unwrap();
   if guard_seek{
    assert!(!player.snapshot().seek_available);
    until(||{let s=player.snapshot();
    #[cfg(feature="application-integration-controls")]if let Some(o)=&mut observer{ready_count+=o.observe(&player,inputs["fixtures"][index]["gain_q8"].as_i64().unwrap()as i16);}
    assert!(s.failure.is_none(),"{s:?}");s.state==playback::device::DeviceState::Playing&&s.submitted_content_frames>0});
    let before=player.snapshot();assert!(!before.seek_available);let sessions=trace.sessions.lock().unwrap().len();
    for target in [0,1024]{assert!(matches!(player.seek(target),Err(playback::device::DeviceControlError::SeekUnavailable)));}
    assert!(matches!(player.resume(),Err(playback::device::DeviceControlError::SeekUnavailable)));
    let after=player.snapshot();assert_eq!((after.generation,after.source_session,after.requested_position_frames),(before.generation,before.source_session,before.requested_position_frames));assert_eq!(after.state,playback::device::DeviceState::Playing);assert!(!after.worker_completed&&after.failure.is_none());assert_eq!(trace.sessions.lock().unwrap().len(),sessions);assert!(!trace.sessions.lock().unwrap().last().unwrap().lock().unwrap().closed);
    trace.freeze_consumption.store(false,Ordering::Release);
   }
   until(||{let s=player.snapshot();
    #[cfg(feature="application-integration-controls")]if let Some(o)=&mut observer{ready_count+=o.observe(&player,inputs["fixtures"][index]["gain_q8"].as_i64().unwrap()as i16);}
    assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==generation&&s.worker_completed});if policy_mode{assert_eq!(ready_count,1);}
   #[cfg(feature="application-integration-controls")]if let Some(o)=&observer{assert!(o.writes>0,"Actual successful content-write observation required");}let s=player.snapshot();assert!(!s.seek_available);assert_eq!(s.state,playback::device::DeviceState::Ended);assert_eq!(s.submitted_content_frames,32768);assert_eq!(s.played_position_frames,32768);assert!(s.output_stop_acknowledged);
   let sessions=trace.sessions.lock().unwrap();let out=sessions.last().unwrap().lock().unwrap();assert_eq!(out.revision, settings.revision);assert!(out.closed&&out.samples.len()>=65536);assert!(out.samples[65536..].iter().all(|x|*x==0.0));let samples=&out.samples[..65536];assert!(samples.iter().all(|x|x.is_finite()));let peak=samples.iter().map(|x|x.abs()).fold(0.0f64,f64::max);assert!(peak<0.95,"Gain control reached final wire saturation");
   if baseline.is_none(){assert!(samples.iter().any(|x|x.abs()>0.01));baseline=Some(samples.to_vec());}
   let ratio=inputs["fixtures"][index]["expected_gain_linear"].as_f64().unwrap();let error=samples.iter().zip(baseline.as_ref().unwrap()).map(|(a,b)|(a-b*ratio).abs()).fold(0.0f64,f64::max);assert!(error<=2e-6,"Opus once-only header gain error {error}");
   let processing_writes={#[cfg(feature="application-integration-controls")]{observer.as_ref().map_or(0,|o|o.writes)}#[cfg(not(feature="application-integration-controls"))]{0}};
   checks.push(serde_json::json!({"processing_writes":processing_writes,"gain_q8":inputs["fixtures"][index]["gain_q8"],"ForceF64":force_f64,"frames":32768,"max_abs_error":error,"allowed_abs_error":2e-6,"output_closed":out.closed,"peak":peak,"master_gain":0.125,"processing":if policy_mode{if force_f64{"ReplayGain Disabled"}else{"Top-level bypass"}}else{"Unconfigured"},"actual_ready_joins":ready_count}));
  }
 }
 drop(player);let joined=engine.join();assert!(joined);library.shutdown().unwrap();assert!(runtime.available());
 println!("{}",serde_json::json!({"normal_provider_and_task":true,"unsupported_seek_preserves_playback":true,"explicit_qualification_startup":true,"ordinary_Opus_admission":false,"header_policy_revision":1001,"ordinary_header_policy_admitted":false,"Disabled_bypass_controls":policy_mode,"checks":checks,"persistent_join":joined,"physical_output":false}));
}



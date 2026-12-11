//! Actual DevicePlayback seek on original tasks; deterministic output only.
use super::*;
static HOLD:AtomicBool=AtomicBool::new(false);
static CANCEL:AtomicBool=AtomicBool::new(false);
static READ_ID:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
pub(super) fn selected(mode:&str)->bool{matches!(mode,"cont-seek"|"cont-seek-adaptive"|"cont-seek-cancel")}
pub(super) fn hold()->bool{HOLD.load(Ordering::Acquire)}
pub(super) fn metadata(id:u64,api:abi::Api,info:abi::StreamInfo){
 if !CONTROL.get().is_some_and(|c|selected(&c.mode)){return;}
 assert_eq!(info.segment_revision,1);
 assert_ne!(unsafe{api.seek.unwrap()(id+1,0)},abi::OK);
 std::thread::scope(|scope|assert_ne!(scope.spawn(move||unsafe{api.seek.unwrap()(id,0)}).join().unwrap(),abi::OK));
 assert_eq!(unsafe{api.seek.unwrap()(id,info.total_frames+1)},abi::INVALID);
 let mut i=abi::StreamInfo{size:80,..Default::default()};let mut s=abi::Spec{size:32,..Default::default()};assert_eq!(unsafe{api.stream_info.unwrap()(id,&mut i,&mut s)},abi::OK);assert_eq!(i.segment_revision,1);assert_eq!(i.total_frames,info.total_frames);
 event(serde_json::json!({"event":"seek_request_guards","native_id":id,"wrong_id_and_thread_refused":true,"out_of_range_nonmutating":true,"revision":i.segment_revision}));
 if CANCEL.swap(false,Ordering::AcqRel){assert_eq!(unsafe{api.cancel.unwrap()(id)},abi::OK);event(serde_json::json!({"event":"actual_native_cancel_before_seek","native_id":id}));}
}
pub(crate) fn anchored(id:u64,api:abi::Api,target:u64,revision:u64){
 if !CONTROL.get().is_some_and(|c|selected(&c.mode)){return;}
 assert_eq!(revision,2);assert_eq!(unsafe{api.seek.unwrap()(id,0)},abi::UNSUPPORTED);
 let mut i=abi::StreamInfo{size:80,..Default::default()};let mut s=abi::Spec{size:32,..Default::default()};assert_eq!(unsafe{api.stream_info.unwrap()(id,&mut i,&mut s)},abi::OK);assert_eq!(i.segment_revision,revision);
 event(serde_json::json!({"event":"initial_seek_committed","native_id":id,"target":target,"revision":revision,"repeated_anchor_refused_without_poison":true}));
}
pub(crate) fn after_read(id:u64,api:abi::Api,revision:u64,frames:u32){
 if frames==0||!CONTROL.get().is_some_and(|c|selected(&c.mode))||READ_ID.swap(id,Ordering::AcqRel)==id{return;}
 assert_eq!(unsafe{api.seek.unwrap()(id,0)},abi::UNSUPPORTED);
 let mut i=abi::StreamInfo{size:80,..Default::default()};let mut s=abi::Spec{size:32,..Default::default()};assert_eq!(unsafe{api.stream_info.unwrap()(id,&mut i,&mut s)},abi::OK);assert_eq!(i.segment_revision,revision);
 event(serde_json::json!({"event":"seek_after_PCM_refused","native_id":id,"revision_unchanged":revision}));
}
pub(super) fn run(library:crate::worker::LibraryWorker,mut engine:s::engine::Engine<output::Factory>,mut player:playback::device::DevicePlayback<output::Factory>,sources:[crate::worker::LibrarySource;2],control:Arc<Control>,manifest:&serde_json::Value,workspace:&Path)->serde_json::Value{
 let bytes=std::fs::read(workspace.join(manifest[1]["oracle"]["path"].as_str().unwrap())).unwrap();let oracle:Vec<f64>=bytes.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))*0.5).collect();assert_eq!(oracle.len(),2011);assert!(oracle.iter().any(|x|*x!=0.0));
 let cancel=control.mode=="cont-seek-cancel";let targets:Vec<u64>=if cancel{vec![1024]}else{vec![0,1,17,511,1024,2010,2011]};let mut cases=Vec::new();
 for (index,target) in targets.into_iter().enumerate(){
  control.leg.store(index+1,Ordering::Release);HOLD.store(true,Ordering::Release);control.trace.freeze_consumption.store(true,Ordering::Release);
  let old=player.play_source(&sources[1],playback::decoder::DecoderFormat{sample_rate:8000,channels:1,bits_per_sample:32,total_frames:2011},library.database_generation(),101+index as u64).unwrap();
  until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==old&&s.state==playback::device::DeviceState::Playing&&s.submitted_content_frames>0&&!s.worker_completed});
  let before=player.snapshot();assert!(before.seek_available);let first_session=control.trace.sessions.lock().unwrap().len();assert!(first_session>0);
  HOLD.store(false,Ordering::Release);if cancel{CANCEL.store(true,Ordering::Release);}
  let generation=player.seek(target).unwrap();assert_ne!(generation,old);let mut result=None;
  until(||{let s=player.snapshot();assert_eq!(s.generation,generation);if !cancel{assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());}if s.worker_completed{result=Some(s);}result.is_some()});let end=result.unwrap();
  if cancel{assert!(matches!(end.state,playback::device::DeviceState::Stopped|playback::device::DeviceState::Error));assert_eq!(end.submitted_content_frames,0);}else{
   assert_eq!(end.state,playback::device::DeviceState::Ended);assert!(end.output_stop_acknowledged);assert_eq!(end.played_position_frames,2011);assert_eq!(end.submitted_content_frames,2011-target);
  }
  let sessions=control.trace.sessions.lock().unwrap();assert_eq!(sessions.len(),first_session+1);let stats=sessions.last().unwrap().lock().unwrap();let expected=&oracle[target as usize..];
  let error=if cancel{assert!(stats.samples.is_empty());None}else{assert!(stats.samples.len()>=expected.len());assert!(stats.samples[expected.len()..].iter().all(|x|*x==0.0));let error=stats.samples[..expected.len()].iter().zip(expected).map(|(a,b)|{assert!(a.is_finite());(a-b).abs()}).fold(0.0f64,f64::max);assert!(error<=2e-5,"seek suffix error {error}");Some(error)};
  cases.push(serde_json::json!({"target":target,"old_generation":old,"new_generation":generation,"advertised_before_seek":before.seek_available,"old_content_before_seek":before.submitted_content_frames,"submitted_content":end.submitted_content_frames,"played_position":end.played_position_frames,"state":format!("{:?}",end.state),"output_ack":end.output_stop_acknowledged,"worker_completed":end.worker_completed,"expected_failure":cancel,"max_abs_error":error,"allowed_abs_error":2e-5,"output_closed":stats.closed,"detail":player.failure_detail().map(|s|s.to_string())}));drop(stats);drop(sessions);
 }
 if cancel{
  control.leg.store(2,Ordering::Release);let generation=player.play_source(&sources[1],playback::decoder::DecoderFormat{sample_rate:8000,channels:1,bits_per_sample:32,total_frames:2011},library.database_generation(),202).unwrap();let mut end=None;
  until(||{let s=player.snapshot();assert_eq!(s.generation,generation);assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());if s.worker_completed{end=Some(s);}end.is_some()});assert_eq!(end.unwrap().submitted_content_frames,2011);event(serde_json::json!({"event":"seek_cancel_same_worker_recovery","content":2011}));
 }
 drop(player);let joined=engine.join();assert!(joined);library.shutdown().unwrap();assert_eq!(native::view().0,0);
 serde_json::json!({"mode":control.mode,"cases":cases,"events":control.events.lock().unwrap().clone(),"persistent_join":joined,"Rc_final":native::view().0,"actual_callback_reads":control.reads.load(Ordering::Acquire),"actual_IO_completions":control.ios.load(Ordering::Acquire),"external_lifecycle":true,"qualified_scope":"Fresh original MP4 AAC-LC source, one exact anchor before PCM; actual host replacement owns subsequent seeks","ordinary_admission":false,"resource_admission":false,"physical_output":false})
}

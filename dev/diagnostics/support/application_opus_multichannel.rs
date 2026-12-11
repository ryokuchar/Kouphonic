//! Bounded original Application startup/filter and pause/recovery controls.
//! Same-P offline DSP trajectory is integration evidence, not a DSP oracle.
use kouphonic::{application as a,application_processing_controls as controls,eq_contract as c,
 playback::{self,device::DeviceState as State},processing::eq as p,settings,pcm};
use std::{path::Path,sync::{Arc,atomic::Ordering},time::{Duration,Instant}};
use controls::output;
// Own the real Application even on a diagnostic assertion/timeout. Joining is
// deliberately not given a fabricated driver deadline or detached replacement.
struct AppOwner{app:Option<a::Application>,joined:Option<Arc<std::sync::atomic::AtomicBool>>}
impl AppOwner{
 fn new(app:a::Application)->Self{Self{app:Some(app),joined:None}}
 fn join(mut self)->Result<(),a::ApplicationCloseError>{let result=self.app.take().unwrap().join();if let Some(joined)=&self.joined{joined.store(result.is_ok(),Ordering::Release);}result}
}
impl std::ops::Deref for AppOwner{type Target=a::Application;fn deref(&self)->&Self::Target{self.app.as_ref().unwrap()}}
impl Drop for AppOwner{fn drop(&mut self){if let Some(app)=self.app.take(){let result=app.join();if let Some(joined)=&self.joined{joined.store(result.is_ok(),Ordering::Release);}if let Err(error)=result{eprintln!("Diagnostic Application cleanup: {error}");}}}}
fn wait(app:&a::Application,label:&str,mut done:impl FnMut(&a::ApplicationSnapshot)->bool)->a::ApplicationSnapshot{
 wait_with(app,label,Duration::from_secs(30),||app.snapshot(),&mut done)
}
fn wait_with(app:&a::Application,label:&str,timeout:Duration,mut snapshot:impl FnMut()->Option<a::ApplicationSnapshot>,mut done:impl FnMut(&a::ApplicationSnapshot)->bool)->a::ApplicationSnapshot{
 let deadline=Instant::now()+timeout;let mut last=None;loop{
  // None can mean persistent contention or poison. It cannot suspend timeout.
  if Instant::now()>=deadline{app.request_close();panic!("{label}: diagnostic timeout; last snapshot={last:?}");}
  if let Some(s)=snapshot(){if done(&s){return s;}last=Some(s);}
  std::thread::sleep(Duration::from_millis(1));
 }
}
pub fn timeout_check(){
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available());
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("diagnostic-timeout-{}",std::process::id()));std::fs::create_dir(&root).unwrap();
 for unavailable in [true,false]{
  let install=root.join(format!("unavailable-{unavailable}"));std::fs::create_dir(&install).unwrap();let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
  let joined=Arc::new(std::sync::atomic::AtomicBool::new(false));let witness=joined.clone();let start=Instant::now();
  let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
   let trace=Arc::new(output::Trace::default());let mut owner=AppOwner::new(controls::start_coordinator(paths,trace).unwrap());owner.joined=Some(witness);
   wait_with(&owner,"expected timeout control",Duration::from_millis(10),||if unavailable{None}else{Some(a::ApplicationSnapshot::default())},|_|false);
  }));
  assert!(result.is_err());assert!(joined.load(Ordering::Acquire),"Original Application did not join during timeout unwind");assert!(start.elapsed()<Duration::from_secs(20));assert!(runtime.available());
 }
 println!("{}",serde_json::json!({"diagnostic_timeout_controls":2,"persistent_None_expires":true,"present_but_unsettled_expires":true,"timeout_requests_close":true,"original_Application_joins":true,"physical_output":false,"cleanup_has_no_driver_deadline":true}));
}
fn expected(raw:&[f64],layout:pcm::Layout,precision:pcm::Precision)->Vec<f64>{
 let channels=layout.channels();let matrix=match precision{pcm::Precision::F32=>p::MatrixBasis::from_matrix(&pcm::Matrix::<f32>::new(layout,layout,pcm::IncludeLfe::Off).unwrap(),48000,48000),pcm::Precision::F64=>p::MatrixBasis::from_matrix(&pcm::Matrix::<f64>::new(layout,layout,pcm::IncludeLfe::Off).unwrap(),48000,48000)}.unwrap();
 let bands=[p::BandSpec{id:1,frequency_hz:1000.0,gain_db:3.0,q:0.707}];
 let mut compiler=p::DspCompiler::new(p::DspCompiler::CACHE_BYTES).unwrap();
 let bank=compiler.compile(p::CompileRequest{profile:p::ProfileDspSpec{enabled:true,bands:&bands,suppress_boosts:false},gain:p::GainInput{requested_db:-2.0,peak:p::PeakInput::Unknown},rate:48000,precision,matrix,basis:p::InputBasis{source:1,header_policy:1,matrix:1,src:1},horizon:256},||false).unwrap();
 let mut state=p::DspState::new(&bank);let mut values=Vec::with_capacity(raw.len());
 for block in raw.chunks(256*channels){match precision{
  pcm::Precision::F64=>{let mut out=vec![0.0;block.len()];state.process_f64(&bank,block,&mut out).unwrap();values.extend(out);},
  pcm::Precision::F32=>{let input:Vec<_>=block.iter().map(|x|*x as f32).collect();let mut out=vec![0.0;block.len()];state.process_f32(&bank,&input,&mut out).unwrap();values.extend(out.into_iter().map(f64::from));}
 }}
 let master=if precision==pcm::Precision::F32{0.08f32 as f64}else{0.08};let ramp=p::prepare_output_gain_ramp(precision,0.0,master,std::num::NonZeroU32::new(960).unwrap()).unwrap();
 for(i,value)in values.iter_mut().enumerate(){let gain=ramp.target_at(((i/channels+1)as u32).min(960)).unwrap();*value=match precision{pcm::Precision::F64=>*value*gain,pcm::Precision::F32=>f64::from(*value as f32*gain as f32)};}values
}
fn check(out:&output::Stats,expected:&[f64],samples:usize)->f64{
 assert!(out.closed&&out.samples.len()>=samples&&expected.len()>=samples);
 assert!(out.samples.iter().all(|v|v.is_finite()&&v.abs()<0.95));
 let error=out.samples[..samples].iter().zip(expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max);
 assert!(error<=2e-6,"Application filter error {error}");error
}
fn resume(app:&a::Application){let s=app.snapshot().unwrap();let ticket=app.try_play_pause(false,s.transport_epoch,None).unwrap();let s=wait(app,"Resume",|s|s.transport_settled(ticket));assert_eq!(s.transport_ack.unwrap().outcome,a::TransportOutcome::Accepted,"{:?}",s.error);}
pub fn run(){
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available());assert_eq!(runtime.header_gain_policy().unwrap().policy_revision.get(),1008);
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(std::env::args().nth(2).unwrap()).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("multichannel-processing-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let mut checks=Vec::new();
 let headers=std::env::args().nth(3).as_deref()==Some("headers");
 for channels in [1usize,3,8]{let id=if headers{match channels{1=>"map-c1-mixed",3=>"minor-c3-v2-e333",8=>"map-c8-mixed",_=>unreachable!()}.to_string()}else{format!("canonical-c{channels}-gain1536")};let row=inputs.as_array().unwrap().iter().find(|r|r["id"].as_str()==Some(&id)).unwrap();
  let raw_bytes=std::fs::read(workspace.join(row["oracle"]["path"].as_str().unwrap())).unwrap();assert_eq!(kouphonic_ffmpeg_host::hash(&raw_bytes).unwrap(),row["oracle"]["sha256"].as_str().unwrap());let raw:Vec<_>=raw_bytes.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))).collect();let layout=pcm::Layout::from_mask([4,3,7,0x33,0x37,0x3f,0x70f,0x63f][channels-1]).unwrap();
  for force in [false,true]{
   let install=root.join(format!("c{channels}-{force}"));std::fs::create_dir(&install).unwrap();let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();let mut saved=settings::Settings::default();saved.volume_percent=8;saved.audio.config.force_f64=force;
   let mut profile=c::EqDocument::default().active_profile().unwrap().clone();profile.rg_mode=c::ReplayGainMode::Disabled;profile.preamp_without_db=c::PreampDb::new(-2.0).unwrap();profile.enabled=true;profile.points=c::BoundedVec::new(vec![c::EqPoint{id:c::PointId::new(1).unwrap(),frequency_hz:c::FrequencyHz::new(1000.0).unwrap(),gain_db:c::PointGainDb::new(3.0).unwrap(),q:c::QualityFactor::new(0.707).unwrap()}]).unwrap();saved.eq.profiles=c::BoundedVec::new(vec![profile]).unwrap();saved.eq.next_point_id=c::PointId::new(2).unwrap();settings::save_settings(&paths,&saved).unwrap();
   let trace=Arc::new(output::Trace::default());trace.rate.store(48000,Ordering::Release);trace.buffer_frames.store(256,Ordering::Release);trace.capture_samples.store(1048576,Ordering::Release);let app=AppOwner::new(controls::start_coordinator(paths,trace.clone()).unwrap());wait(&app,"Ready",|s|s.state==a::ApplicationState::Ready&&!s.queues.busy);
   app.try_command(a::Command::ImportSource{kind:kouphonic::worker::SourceKind::File,path:workspace.join(row["media"]["path"].as_str().unwrap())}).unwrap();wait(&app,"Import",|s|s.count==1&&s.import.retired&&!s.queues.busy);
   trace.consumption_ceiling.store(1024,Ordering::Release);let ticket=app.try_queue_command(a::QueueCommand::PlayRow(kouphonic::query::TrackId::new(1).unwrap())).unwrap();
   let first=wait(&app,"Filtered playback",|s|s.queues.acknowledgment.is_some_and(|v|v.ticket==ticket&&v.outcome==a::QueueOutcome::Completed)&&s.playback.as_ref().is_some_and(|p|p.played_position_frames==1024)&&s.eq.processing_applied.is_some()&&!s.queues.busy);
   assert_eq!(first.eq.processing_applied_key.as_ref().unwrap().header_policy.unwrap().policy_revision.get(),1008);let intent=first.eq.admitted_intent;assert!(intent.is_some());assert_eq!(first.eq.gains.applied().unwrap().facts().selection().requested_db,-2.0);
   app.try_command(a::Command::Pause).unwrap();wait(&app,"Pause",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Paused&&p.worker_completed&&p.played_position_frames==1024)&&!s.queues.busy);
   trace.consumption_ceiling.store(0,Ordering::Release);trace.notification_after.store(512,Ordering::Release);resume(&app);
   wait(&app,"Synthetic device loss",|s|s.playback.as_ref().is_some_and(|p|p.state==State::DeviceLost&&p.worker_completed&&p.played_position_frames==1536)&&!s.queues.busy);resume(&app);
   let end=wait(&app,"Recovered EOF",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Ended&&p.worker_completed)&&!s.queues.busy);assert_eq!(end.eq.admitted_intent,intent);assert_eq!(end.eq.processing_applied.unwrap().intent(),intent.unwrap());let s=end.playback.as_ref().unwrap();assert_eq!(s.played_position_frames,32777);assert_eq!(s.submitted_content_frames,32777-1536);assert!(s.output_stop_acknowledged);
   let mut max_error=0.0f64;{let sessions=trace.sessions.lock().unwrap();assert_eq!(sessions.len(),3);for(index,origin,frames)in [(0,0,1024),(1,1024,512),(2,1536,32777-1536)]{let out=sessions[index].lock().unwrap();let reference=expected(&raw[origin*channels..],layout,out.precision);max_error=max_error.max(check(&out,&reference,frames*channels));}}
   app.join().unwrap();assert!(runtime.available());checks.push(serde_json::json!({"id":id,"channels":channels,"ForceF64":force,"header_gain_q8":if headers{0}else{1536},"additional_preamp_db":-2,"filter_hz":1000,"filter_db":3,"pause_origin":1024,"recovery_origin":1536,"error":max_error,"same_admitted_intent":true,"original_Application_join":true}));
  }
 }
 let heap=kouphonic_ffmpeg_host::lifecycle::shared_heap().unwrap();assert_eq!((heap.live_bytes,heap.pending_bytes,heap.active_task,heap.flags),(0,0,0,0));assert_eq!(heap.commits,heap.credits);
 println!("{}",serde_json::json!({"policy":1008,"checks":checks,"synthetic_device_notifications":true,"physical_output":false,"native_peak_requested":heap.peak_reserved,"balanced_commits":heap.commits,"same_P_reference_not_independent_DSP_oracle":true}));
}

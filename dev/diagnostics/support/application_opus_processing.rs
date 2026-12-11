//! Current processing/restore integration, original owners, synthetic output.
//! The offline trajectory uses the same certified P kernel: integration evidence,
//! not an independent mathematical proof or physical resource measurement.
use kouphonic::{application as a,application_processing_controls as controls,eq_contract as c,
 playback::{self,device::DeviceState as State},processing::eq as p,settings};
use std::{path::Path,sync::{Arc,atomic::Ordering},time::{Duration,Instant}};
use controls::output;
fn wait(app:&a::Application,label:&str,mut done:impl FnMut(&a::ApplicationSnapshot)->bool)->a::ApplicationSnapshot{
 let deadline=Instant::now()+Duration::from_secs(30);loop{if let Some(s)=app.snapshot(){if done(&s){return s;}assert!(Instant::now()<deadline,"{label}: error={:?} playback={:?} dsp={:?} operation={:?} applied={:?}",s.error,s.playback,s.eq.dsp,s.eq.processing_operation,s.eq.processing_applied);}std::thread::sleep(Duration::from_millis(1));}
}
fn until(mut done:impl FnMut()->bool){let end=Instant::now()+Duration::from_secs(25);while !done(){assert!(Instant::now()<end);std::thread::sleep(Duration::from_millis(1));}}
fn command(app:&a::Application,v:a::Command){app.try_command(v).unwrap();}
fn trace()->Arc<output::Trace>{let t=Arc::new(output::Trace::default());t.rate.store(48000,Ordering::Release);t.buffer_frames.store(256,Ordering::Release);t}
fn play(app:&a::Application,index:usize){let ticket=app.try_queue_command(a::QueueCommand::PlayRow(kouphonic::query::TrackId::new(index as i64+1).unwrap())).unwrap();wait(app,"Queue start",|s|s.queues.acknowledgment.is_some_and(|a|{if a.ticket==ticket{assert_eq!(a.outcome,a::QueueOutcome::Completed,"{:?}",s.error);true}else{false}})&&!s.queues.busy);}
fn resume(app:&a::Application){let s=app.snapshot().unwrap();let ticket=app.try_play_pause(false,s.transport_epoch,None).unwrap();let s=wait(app,"Resume",|s|s.transport_settled(ticket));assert_eq!(s.transport_ack.unwrap().outcome,a::TransportOutcome::Accepted,"{:?}",s.error);}
fn profile(filtered:bool,suppression:bool)->c::EqProfile{
 let mut p=c::EqDocument::default().active_profile().unwrap().clone();p.rg_mode=c::ReplayGainMode::Track;p.target_loudness=c::TargetLoudness::Minus18Lufs;p.preamp_applied_db=c::PreampDb::new(0.0).unwrap();p.enabled=filtered;p.suppress_boosts=suppression;
 if filtered{p.points=c::BoundedVec::new(vec![c::EqPoint{id:c::PointId::new(1).unwrap(),frequency_hz:c::FrequencyHz::new(1000.0).unwrap(),gain_db:c::PointGainDb::new(3.0).unwrap(),q:c::QualityFactor::new(0.707).unwrap()}]).unwrap();}p
}
fn expected(raw:&[f64],profile:&c::EqProfile,precision:kouphonic::pcm::Precision)->Vec<f64>{
 trajectory(raw,profile,precision,5.0+profile.preamp_applied_db.get(),0)
}
fn trajectory(raw:&[f64],profile:&c::EqProfile,precision:kouphonic::pcm::Precision,requested_db:f64,output_origin:usize)->Vec<f64>{
 segment(raw,profile,precision,requested_db,output_origin,None).0
}
type History=(p::CompiledDsp,p::DspState,p::GainTarget);
fn segment(raw:&[f64],profile:&c::EqProfile,precision:kouphonic::pcm::Precision,requested_db:f64,output_origin:usize,previous:Option<History>)->(Vec<f64>,History){
 let stereo=kouphonic::pcm::Conventional::Stereo.layout();
 let matrix=match precision{kouphonic::pcm::Precision::F32=>p::MatrixBasis::from_matrix(&kouphonic::pcm::Matrix::<f32>::new(stereo,stereo,kouphonic::pcm::IncludeLfe::Off).unwrap(),48000,48000),kouphonic::pcm::Precision::F64=>p::MatrixBasis::from_matrix(&kouphonic::pcm::Matrix::<f64>::new(stereo,stereo,kouphonic::pcm::IncludeLfe::Off).unwrap(),48000,48000)}.unwrap();
 let bands:Vec<_>=profile.points.as_slice().iter().map(|b|p::BandSpec{id:b.id.get(),frequency_hz:b.frequency_hz.get(),gain_db:b.gain_db.get(),q:b.q.get()}).collect();
 let mut compiler=p::DspCompiler::new(p::DspCompiler::CACHE_BYTES).unwrap();
 let bank=compiler.compile(p::CompileRequest{profile:p::ProfileDspSpec{enabled:profile.enabled,bands:&bands,suppress_boosts:profile.suppress_boosts},gain:p::GainInput{requested_db,peak:p::PeakInput::Unknown},rate:48000,precision,matrix,basis:p::InputBasis{source:1,header_policy:1,matrix:1,src:1},horizon:256},||false).unwrap();
 let mut state=p::DspState::new(&bank);let mut ramp=None;let mut actual=bank.gain_target();
 if let Some((old,history,target))=previous{
  if old.state_compatible(&bank){state=history;}
  let from=bank.project_source_gain(&target).unwrap();let plan=p::prepare_gain_ramp(&bank,&from,&bank.gain_target(),std::num::NonZeroU32::new(960).unwrap()).unwrap();actual=plan.target_at((raw.len()/2).min(960)as u32).unwrap();ramp=Some(plan);
 }
 let mut values=Vec::with_capacity(raw.len());let mut at=0;while at<raw.len()/2{
  let frames=(raw.len()/2-at).min(256).min(if ramp.is_some()&&at<960{960-at}else{256});let block=&raw[at*2..(at+frames)*2];
  match precision{
   kouphonic::pcm::Precision::F64=>{let mut out=vec![0.0;block.len()];if let Some(plan)=&ramp{if at<960{state.process_gain_ramp_f64(&bank,plan,at as u32,block,&mut out).unwrap();}else{state.process_gain_target_f64(&bank,&actual,block,&mut out).unwrap();}}else{state.process_f64(&bank,block,&mut out).unwrap();}values.extend(out);},
   kouphonic::pcm::Precision::F32=>{let input:Vec<_>=block.iter().map(|x|*x as f32).collect();let mut out=vec![0.0;block.len()];if let Some(plan)=&ramp{if at<960{state.process_gain_ramp_f32(&bank,plan,at as u32,&input,&mut out).unwrap();}else{state.process_gain_target_f32(&bank,&actual,&input,&mut out).unwrap();}}else{state.process_f32(&bank,&input,&mut out).unwrap();}values.extend(out.into_iter().map(f64::from));}
  }at+=frames;
 }
 let master=if precision==kouphonic::pcm::Precision::F32{0.08f32 as f64}else{0.08};let curve=p::prepare_output_gain_ramp(precision,0.0,master,std::num::NonZeroU32::new(960).unwrap()).unwrap();
 for(i,value)in values.iter_mut().enumerate(){let gain=curve.target_at(((output_origin+i/2+1)as u32).min(960)).unwrap();*value=match precision{kouphonic::pcm::Precision::F64=>*value*gain,kouphonic::pcm::Precision::F32=>f64::from(*value as f32*gain as f32)};}(values,(bank,state,actual))
}
fn compare(stats:&output::Stats,expected:&[f64],frames:usize)->f64{
 assert!(stats.closed&&stats.samples.len()>=frames*2);let error=stats.samples[..frames*2].iter().zip(expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max);assert!(error<=2e-6,"PCM integration error {error}");assert!(stats.samples.iter().all(|v|v.is_finite()&&v.abs()<0.95));error
}
fn applied(s:&a::ApplicationSnapshot,profile:&c::EqProfile){
 let write=s.eq.processing_applied.unwrap();assert_eq!(s.eq.admitted_intent,Some(write.intent()));assert!(write.content().content_output().frames>0);assert!(matches!(write.phase(),c::ProcessingSpanPhase::SettledNewOnly(_)),"Final receipt {write:?}; playback {:?}",s.playback);
 assert_eq!(s.eq.processing_applied_key.as_ref().unwrap().header_policy.unwrap().policy_revision.get(),1006);
 let gain=s.eq.gains.applied().unwrap();assert_eq!(gain.facts().selection().requested_db,5.0+profile.preamp_applied_db.get());assert!(matches!(gain.facts().selection().selected,Some(c::SelectedGain{scheme:c::GainScheme::R128,..})));assert!(gain.accepted_span().is_some());
 if profile.enabled{assert!(s.eq.coefficients.applied().unwrap().accepted_span().is_some());}
}
pub fn run(){
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available());assert_eq!(runtime.header_gain_policy().unwrap().policy_revision.get(),1006);assert_eq!(runtime.production_mask(),31);
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(workspace.join("dev/research/application-opus-r128-inputs/inputs.json")).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("opus-processing-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
 let library=kouphonic::worker::LibraryWorker::start(paths).unwrap();let mut engine=playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime.clone()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();let mut sources=Vec::new();
 for(index,row)in inputs["fixtures"].as_array().unwrap().iter().enumerate(){let ticket=library.try_import_source(kouphonic::worker::SourceKind::File,&workspace.join(row["path"].as_str().unwrap())).unwrap();until(||{let p=library.import_progress();p.request_id==ticket&&p.retired});assert_eq!(library.import_progress().errors,0);library.try_source(kouphonic::query::TrackId::new(index as i64+1).unwrap(),91).unwrap();let mut found=None;until(||{if let Some(kouphonic::worker::LibraryResult::Source{source,..})=library.try_result(){found=source;}found.is_some()});sources.push(found.unwrap());}
 let gates:Vec<&str>=Vec::new();
 let capability=controls::observe_seek(engine.handle().probe(),&sources[0]);let t=trace();let sink=t.clone();let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();player.set_gain(0.125).unwrap();let mut raw=Vec::new();
 for source in &sources{let generation=player.play_source(source,playback::decoder::DecoderFormat{sample_rate:48000,channels:2,bits_per_sample:32,total_frames:32768},library.database_generation(),92).unwrap();until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?}");s.generation==generation&&s.worker_completed});raw.push(t.sessions.lock().unwrap().last().unwrap().lock().unwrap().samples[..65536].iter().map(|v|v/0.125).collect::<Vec<_>>());}
 drop(player);assert!(engine.join());capability.assert_closed();library.shutdown().unwrap();assert!(runtime.available());let mut checks=Vec::new();
 let mixed_only=std::env::args().nth(2).as_deref()==Some("mixed");
 if !mixed_only{for force in [true,false]{for(filtered,suppression)in [(false,false),(true,false),(true,true)]{
  let install=root.join(format!("{force}-{filtered}-{suppression}"));std::fs::create_dir(&install).unwrap();let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();let profile=profile(filtered,suppression);let mut saved=settings::Settings::default();saved.volume_percent=8;saved.audio.config.force_f64=force;saved.eq.profiles=c::BoundedVec::new(vec![profile.clone()]).unwrap();saved.eq.next_point_id=c::PointId::new(2).unwrap();settings::save_settings(&paths,&saved).unwrap();let t=trace();let app=controls::start_coordinator(paths.clone(),t.clone()).unwrap();wait(&app,"Ready",|s|s.state==a::ApplicationState::Ready&&!s.queues.busy);
  for(index,row)in inputs["fixtures"].as_array().unwrap().iter().enumerate(){command(&app,a::Command::ImportSource{kind:kouphonic::worker::SourceKind::File,path:workspace.join(row["path"].as_str().unwrap())});wait(&app,"Import",|s|s.count==index as u64+1&&s.import.retired&&!s.queues.busy);}
  for(index,raw)in raw.iter().enumerate(){eprintln!("Processing force={force} filter={filtered} suppress={suppression} gain={index}");let first=t.sessions.lock().unwrap().len();play(&app,index);let end=wait(&app,"EOF",|s|{assert!(s.playback.as_ref().is_none_or(|p|p.failure.is_none()),"{:?}",s.error);s.playback.as_ref().is_some_and(|p|p.state==State::Ended&&p.worker_completed)&&!s.queues.busy});applied(&end,&profile);let sessions=t.sessions.lock().unwrap();assert_eq!(sessions.len(),first+1);let out=sessions[first].lock().unwrap();let expected=expected(raw,&profile,out.precision);let error=compare(&out,&expected,32768);checks.push(serde_json::json!({"ForceF64":force,"filter":filtered,"suppression":suppression,"gain_q8":inputs["fixtures"][index]["gain_q8"],"frames":32768,"max_abs_error":error}));}
  // A real live scalar edit inside the active filtered profile, followed by
  // a fresh process-equivalent launch restore at a nonzero consumed cursor.
  if filtered&&!suppression{
   t.consumption_ceiling.store(1024,Ordering::Release);play(&app,0);let before=wait(&app,"Live origin",|s|s.playback.as_ref().is_some_and(|p|p.played_position_frames==1024)&&s.eq.processing_applied.is_some());let id=profile.id;let token=app.try_eq_action(c::ProfileAction::SetPreamp{profile:id,branch:c::PreampBranch::Applied,value:c::PreampDb::new(-2.0).unwrap()},before.eq.saved.revision).unwrap();let persisted=wait(&app,"Saved live",|s|s.eq.operations.iter().flatten().any(|o|o.token==token&&o.phase==a::EqOperationPhase::Saved));t.consumption_ceiling.store(4096,Ordering::Release);
   let live=wait(&app,"Live Applied",|s|s.eq.processing_applied.is_some_and(|w|w.intent().stamp().document==persisted.eq.saved.revision&&matches!(w.phase(),c::ProcessingSpanPhase::SettledNewOnly(_)))&&s.playback.as_ref().is_some_and(|p|p.played_position_frames==4096));let mut changed=profile.clone();changed.preamp_applied_db=c::PreampDb::new(-2.0).unwrap();applied(&live,&changed);command(&app,a::Command::Pause);wait(&app,"Paused cursor",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Paused&&p.worker_completed&&p.played_position_frames==4096)&&!s.queues.busy);app.join().unwrap();assert!(runtime.available());
   let t=trace();t.notification_after.store(512,Ordering::Release);
   let fresh=controls::start_coordinator(paths.clone(),t.clone()).unwrap();
   let restored=wait(&fresh,"Qualified nonzero launch",|s|s.state==a::ApplicationState::Ready&&!s.queues.busy&&s.playback.as_ref().is_some_and(|p|p.position_frames==4096&&p.state==State::Stopped&&p.requested_position_frames.is_none()));
   assert!(restored.error.is_none(),"{:?}",restored.error);{let sessions=t.sessions.lock().unwrap();assert_eq!(sessions.len(),1);let out=sessions[0].lock().unwrap();assert_eq!(out.starts,0);assert!(out.writes.is_empty()&&out.samples.is_empty(),"Default launch must remain silent");}assert!(restored.eq.processing_applied.is_none());
   resume(&fresh);let lost=wait(&fresh,"Nonneutral device loss",|s|s.playback.as_ref().is_some_and(|p|p.state==State::DeviceLost&&p.worker_completed)&&!s.queues.busy);assert_eq!(lost.playback.as_ref().unwrap().played_position_frames,4608);let admitted=lost.eq.admitted_intent;
   t.consumption_ceiling.store(1024,Ordering::Release);resume(&fresh);let recovered=wait(&fresh,"Nonneutral recovery",|s|s.playback.as_ref().is_some_and(|p|p.played_position_frames==5632)&&s.eq.processing_applied.is_some_and(|w|Some(w.intent())==admitted));applied(&recovered,&changed);command(&fresh,a::Command::Pause);wait(&fresh,"Recovered pause",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Paused&&p.worker_completed)&&!s.queues.busy);
   let mut error=0.0f64;{let sessions=t.sessions.lock().unwrap();assert_eq!(sessions.len(),3);{let prepared=sessions[0].lock().unwrap();assert!(prepared.closed&&prepared.starts==0&&prepared.writes.is_empty());}for(index,origin,frames)in [(1,4096,512),(2,4608,1024)]{let out=sessions[index].lock().unwrap();error=error.max(compare(&out,&expected(&raw[0][origin*2..],&changed,out.precision),frames));}}
   fresh.join().unwrap();assert!(runtime.available());
   let mut saved=settings::load_settings(&paths).unwrap();saved.playback.launch_autoplay=true;settings::save_settings(&paths,&saved).unwrap();let t=trace();let auto=controls::start_coordinator(paths,t.clone()).unwrap();let end=wait(&auto,"Nonzero launch autoplay EOF",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Ended&&p.worker_completed)&&!s.queues.busy);applied(&end,&changed);assert_eq!(end.playback.as_ref().unwrap().submitted_content_frames,32768-5632);{let sessions=t.sessions.lock().unwrap();assert_eq!(sessions.len(),1);let out=sessions[0].lock().unwrap();error=error.max(compare(&out,&expected(&raw[0][5632*2..],&changed,out.precision),32768-5632));}auto.join().unwrap();assert!(runtime.available());
   checks.push(serde_json::json!({"ForceF64":force,"live_filtered_scalar_edit":true,"fresh_nonzero_restore":4096,"recovery_origin":4608,"launch_autoplay_origin":5632,"restored_error":error}));
  }else{app.join().unwrap();assert!(runtime.available());}
 }}}
 // Native Opus -> core WAV -> native Opus. B has no R128 tag/header; resolve
 // its scalar from its own source. The deliberately short B can exhaust before
 // C is primed, invoking the existing admitted-intent drain/restart fallback.
 for force in [true,false]{
  let install=root.join(format!("mixed-{force}"));std::fs::create_dir(&install).unwrap();let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();let profile=profile(true,false);let mut saved=settings::Settings::default();saved.volume_percent=8;saved.audio.config.force_f64=force;saved.eq.profiles=c::BoundedVec::new(vec![profile.clone()]).unwrap();saved.eq.next_point_id=c::PointId::new(2).unwrap();settings::save_settings(&paths,&saved).unwrap();let t=trace();let app=controls::start_coordinator(paths,t.clone()).unwrap();wait(&app,"Mixed ready",|s|s.state==a::ApplicationState::Ready&&!s.queues.busy);
  let wave=workspace.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures/wav-f32.wav");for(index,path)in [workspace.join(inputs["fixtures"][0]["path"].as_str().unwrap()),wave.clone(),workspace.join(inputs["fixtures"][1]["path"].as_str().unwrap())].into_iter().enumerate(){command(&app,a::Command::ImportSource{kind:kouphonic::worker::SourceKind::File,path});wait(&app,"Mixed import",|s|s.count==index as u64+1&&s.import.retired&&!s.queues.busy);}
  let queue=|command|{let ticket=app.try_queue_command(command).unwrap();wait(&app,"Mixed queue",|s|s.queues.acknowledgment.is_some_and(|a|{if a.ticket==ticket{assert_eq!(a.outcome,a::QueueOutcome::Completed,"{:?}",s.error);true}else{false}})&&!s.queues.busy);};
  queue(a::QueueCommand::Create(kouphonic::collections::CollectionName::new("Mixed processing").unwrap()));for track in 1..=3{let s=wait(&app,"Mixed catalog",|s|s.queues.rows.iter().any(|r|r.name.as_ref()=="Mixed processing"));let stamp=s.queues.rows.iter().find(|r|r.name.as_ref()=="Mixed processing").unwrap().stamp;queue(a::QueueCommand::Append{stamp,track:kouphonic::query::TrackId::new(track).unwrap()});wait(&app,"Mixed refreshed identity",|s|s.queues.rows.iter().any(|r|r.name.as_ref()=="Mixed processing"&&r.stamp!=stamp)&&!s.queues.busy);}
  let s=app.snapshot().unwrap();let stamp=s.queues.rows.iter().find(|r|r.name.as_ref()=="Mixed processing").unwrap().stamp;let kouphonic::collections::CollectionId::Queue(id)=stamp.id else{panic!()};queue(a::QueueCommand::Select(id));command(&app,a::Command::Play);
  let end=wait(&app,"Mixed EOF and final processing receipt",|s| {
   assert!(s.playback.as_ref().is_none_or(|p|p.failure.is_none()),"{:?}",s.error);
   !s.queues.busy && s.playback.as_ref().is_some_and(|p| {
    p.state==State::Ended && p.worker_completed && s.eq.processing_applied.is_some_and(|w| {
     w.content().identity().source_generation==p.source_session
       && matches!(w.phase(),c::ProcessingSpanPhase::SettledNewOnly(_))
    })
   })
  });applied(&end,&profile);
  let bytes=std::fs::read(wave).unwrap();let data=bytes.windows(4).position(|b|b==b"data").unwrap();let length=u32::from_le_bytes(bytes[data+4..data+8].try_into().unwrap())as usize;let wave:Vec<_>=bytes[data+8..data+8+length].chunks_exact(4).map(|b|f64::from(f32::from_le_bytes(b.try_into().unwrap()))).collect();let frames=32768+wave.len()/2+32768;
  let sessions=t.sessions.lock().unwrap();
  let started:Vec<_>=sessions.iter().filter(|s|s.lock().unwrap().starts>0).collect();
  assert!((1..=3).contains(&started.len()));
  for session in sessions.iter().filter(|s|s.lock().unwrap().starts==0){let out=session.lock().unwrap();assert!(out.closed&&out.writes.is_empty()&&out.samples.is_empty());}
  let inputs=[raw[0].as_slice(),wave.as_slice(),raw[1].as_slice()];let gains=[5.0,0.0,5.0];
  let mut matched=None;for groups in [vec![3],vec![2,1],vec![1,2],vec![1,1,1]]{
   if groups.len()!=started.len(){continue;}let mut source=0;let mut error=0.0f64;let mut valid=true;
   for(session,count)in started.iter().zip(&groups){let out=session.lock().unwrap();let mut expected=Vec::new();let mut previous=None;for _ in 0..*count{let(values,next)=segment(inputs[source],&profile,out.precision,gains[source],expected.len()/2,previous);expected.extend(values);previous=Some(next);source+=1;}
    if !out.closed||out.samples.len()<expected.len()||out.samples[expected.len()..].iter().any(|v|*v!=0.0)||out.samples.iter().any(|v|!v.is_finite()||v.abs()>=0.95){valid=false;break;}
    error=error.max(out.samples.iter().zip(&expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max));
   }
   eprintln!("Mixed force={force} groups={groups:?} valid={valid} error={error}");
   if valid&&error<=2e-6{assert!(matched.is_none(),"Ambiguous source partition");matched=Some((groups,error));}
  }
  if matched.is_none(){for(index,session)in started.iter().enumerate(){let out=session.lock().unwrap();std::fs::write(install.join(format!("mixed-actual-{index}.f64")),out.samples.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>()).unwrap();}
   for(groups,name)in [(vec![2,1],"ab-c"),(vec![1,2],"a-bc")]{if groups.len()!=started.len(){continue;}let mut source=0;for(index,(session,count))in started.iter().zip(groups).enumerate(){let out=session.lock().unwrap();let mut values=Vec::new();let mut previous=None;for _ in 0..count{let(part,next)=segment(inputs[source],&profile,out.precision,gains[source],values.len()/2,previous);values.extend(part);previous=Some(next);source+=1;}std::fs::write(install.join(format!("mixed-expected-{name}-{index}.f64")),values.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>()).unwrap();}}
   eprintln!("Mixed failure PCM retained in {}",install.display());
  }
  let(groups,error)=matched.expect("Every source must match exactly once, with compatible IIR history, actual source-gain ramps and an actual output-origin master ramp");drop(started);drop(sessions);app.join().unwrap();assert!(runtime.available());checks.push(serde_json::json!({"ForceF64":force,"mixed_source_exchange":"native Opus / core F32 WAV / native Opus","sources_per_started_output":groups,"frames":frames,"max_abs_error":error}));
 }
 println!("{}",serde_json::json!({"policy":1006,"ordinary_Opus_admission":true,"physical_output":false,"capability_changed_source_foreign_family_cancel_closed_refused":true,"gated_native_families":gates,"checks":checks,"resource_accounting":a::Application::eq_requested_resource_accounting(),"clean_original_joins":true}));
}

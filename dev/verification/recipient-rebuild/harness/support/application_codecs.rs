//! Original application engine/facade with a deterministic endpoint. Synthetic inputs only.
use super::*;
struct InspectOnly;
impl kouphonic::decoder_provider::Authority for InspectOnly {
 fn validate(&mut self,_:&playback::typed_transport::worker::Segment)->kouphonic::decoder_provider::Result<()>{panic!("Inspection-only diagnostic cannot validate playback")}
}
fn bytes(root:&Path,row:&serde_json::Value)->Vec<u8>{
 let b=std::fs::read(root.join(row["path"].as_str().unwrap())).unwrap();
 assert_eq!(b.len()as u64,row["bytes"].as_u64().unwrap());
 assert_eq!(kouphonic_ffmpeg_host::hash(&b).unwrap(),row["sha256"].as_str().unwrap().to_uppercase());b
}
fn import_metadata_boundary(library:&kouphonic::worker::LibraryWorker,path:&Path,track:i64)->kouphonic::worker::LibrarySource {
 let ticket=library.try_import_source(kouphonic::worker::SourceKind::File,path).unwrap();until(||{let p=library.import_progress();p.request_id==ticket&&p.retired});
 let progress=library.import_progress();assert_eq!(progress.committed,1);assert_eq!(progress.errors,1);assert!(matches!(progress.last_issue,kouphonic::import::ImportIssue::Metadata));
 library.try_source(kouphonic::query::TrackId::new(track).unwrap(),31).unwrap();let mut found=None;until(||{if let Some(kouphonic::worker::LibraryResult::Source{source,..})=library.try_result(){found=source;}found.is_some()});found.unwrap()
}
pub fn run(){
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available(),"{}",runtime.unavailable_reason());
 assert_eq!(runtime.production_mask(),31);assert_eq!(runtime.header_gain_policy().unwrap().policy_revision.get(),super::expected::revision());super::expected::check(&runtime);let loaded=super::expected::loaded(std::env::current_exe().unwrap().parent().unwrap());
 let workspace_path=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_PROFILE_FIXTURES").expect("Explicit mapped fixture root"));let workspace=workspace_path.as_path();let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(std::env::args().nth(2).expect("codec manifest")).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("codec-install-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let mut library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();
 if std::env::args().nth(3).as_deref()==Some("probe"){
  let mut provider=kouphonic::decoder_provider::DecoderProvider::with_runtime(InspectOnly,runtime.clone());
  for row in inputs.as_array().unwrap(){let observation=kouphonic::import_source::identify(&workspace.join(row["media"]["path"].as_str().unwrap())).unwrap();let result=provider.inspect(observation,kouphonic_decoder_core::Cancellation::default());eprintln!("{} {:?}",row["id"],result.as_ref().map(|x|x.optional_technical()));}
  drop(provider);library.shutdown().unwrap();return;
 }
 let mut engine=playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime.clone()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();
 let trace=Arc::new(output::Trace::default());trace.buffer_frames.store(256,Ordering::Release);trace.capture_samples.store(1048576,Ordering::Release);let sink=trace.clone();
 let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();
 player.set_gain(0.125).unwrap();let mut checks=Vec::new();let mut track=0;
 for(index,row)in inputs.as_array().unwrap().iter().enumerate(){
  bytes(workspace,&row["media"]);
  if row["refusal"].as_bool()==Some(true){
   let sessions=trace.sessions.lock().unwrap().len();let observation=kouphonic::import_source::identify(&workspace.join(row["media"]["path"].as_str().unwrap())).unwrap();
   let result=kouphonic::metadata::technical::Probe::probe(engine.handle().probe().as_ref(),&observation,&std::sync::atomic::AtomicBool::new(false));
   let expected=if row["expected"].as_str()==Some("Unsupported"){kouphonic::metadata::technical::ProbeError::Unsupported}else{kouphonic::metadata::technical::ProbeError::Limit};assert_eq!(result,Err(expected),"Original refusal must match");assert_eq!(trace.sessions.lock().unwrap().len(),sessions);assert!(runtime.available());
   checks.push(serde_json::json!({"id":row["id"],"original_probe_refusal_before_output":format!("{:?}",expected)}));continue;
  }
  let raw=bytes(workspace,&row["oracle"]);let repr=row["repr"].as_str().unwrap();
  let oracle:Vec<f64>=match repr{"I32"=>raw.as_chunks::<4>().0.iter().map(|b|i32::from_le_bytes(*b)as f64/2147483648.0*0.125).collect(),"S16"=>raw.as_chunks::<2>().0.iter().map(|b|i16::from_le_bytes(*b)as f64/32768.0*0.125).collect(),_=>raw.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))*0.125).collect()};
  let independent=row.get("independent_s16").map(|r|{let b=bytes(workspace,r);b.as_chunks::<2>().0.iter().map(|x|i16::from_le_bytes(*x)as f64/32768.0*0.125).collect::<Vec<_>>()});
  let rate=row["rate"].as_u64().unwrap()as u32;let channels=row["channels"].as_u64().unwrap()as usize;let frames=(oracle.len()/channels)as u64;assert_eq!(oracle.len(),frames as usize*channels);assert!(frames>0,"Nonempty independent PCM required");assert!(if row["expected_all_zero"].as_bool()==Some(true){oracle.iter().all(|x|*x==0.0)}else{oracle.iter().any(|x|*x!=0.0)},"Exact declared silence/nonzero stimulus required");
  track+=1;let path=workspace.join(row["media"]["path"].as_str().unwrap());let metadata_limit=row["metadata_limit_expected"].as_bool()==Some(true);let source=if metadata_limit{import_metadata_boundary(&library,&path,track)}else{import(&library,&path,track)};trace.rate.store(rate as usize,Ordering::Release);
  let format=playback::decoder::DecoderFormat{sample_rate:rate,channels:channels as u16,bits_per_sample:row["bits"].as_u64().unwrap()as u16,total_frames:frames};
  for force in [false,true]{
   let mut settings=settings::audio::AudioSettings::default();settings.config.force_f64=force;settings.revision=if force{2}else{1};player.capture_settings(settings).unwrap();
   let targets:Vec<u64>=row.get("targets").map_or_else(||vec![0,frames/2,frames],|v|v.as_array().unwrap().iter().map(|n|n.as_u64().unwrap()).collect());
   for target in targets{
    assert!(target<=frames);
    eprintln!("codec {} ForceF64={force} target={target}",row["id"]);
    trace.freeze_consumption.store(target!=0,Ordering::Release);
    let first=player.play_source(&source,format,library.database_generation(),900+index as u64).unwrap();
    let generation=if target!=0{
     until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==first&&s.state==playback::device::DeviceState::Playing&&s.submitted_content_frames>0});assert!(player.snapshot().seek_available);
     let g=player.seek(target).unwrap();trace.freeze_consumption.store(false,Ordering::Release);g
    }else{first};
    until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==generation&&s.worker_completed});let snapshot=player.snapshot();
    assert_eq!(snapshot.state,playback::device::DeviceState::Ended);assert_eq!(snapshot.submitted_content_frames,frames-target);assert_eq!(snapshot.position_frames,frames);if target==frames{assert_eq!(snapshot.played_position_frames,0);assert!(!snapshot.clock_available);}else{assert_eq!(snapshot.played_position_frames,frames);}assert!(snapshot.output_stop_acknowledged);
    let sessions=trace.sessions.lock().unwrap();let out=sessions.last().unwrap().lock().unwrap();assert!(out.closed);
    // Model the selected P multiplication and documented final wire clipping.
    // Integer source normalization remains exact before the selected P stage.
    let expected:Vec<f64>=oracle[target as usize*channels..].iter().map(|v|{
     let p=if out.precision==pcm::Precision::F32{f64::from(*v as f32)}else{*v};p.clamp(-1.0,1.0)
    }).collect();assert!(out.samples.len()>=expected.len());assert!(out.samples[expected.len()..].iter().all(|x|*x==0.0));
    let error=if expected.is_empty(){0.0}else{
     assert!(out.samples.len()>=expected.len());assert!(out.samples[expected.len()..].iter().all(|x|*x==0.0));
     out.samples.iter().zip(&expected).map(|(a,b)|{assert!(a.is_finite());(a-b).abs()}).fold(0.0f64,f64::max)
    };
    // D09 limits describe raw PCM. Output gain scales the absolute limit;
    // relative RMS is dimensionless and must also pass, including at the tail.
    let tolerance=row["tolerance"].as_f64().unwrap()*row["criterion_gain"].as_f64().unwrap_or(1.0);
    let relative_rms=row.get("relative_rms").map(|limit|{
     let difference=out.samples.iter().zip(&expected).map(|(a,b)|(a-b)*(a-b)).sum::<f64>();
     let energy=expected.iter().map(|x|x*x).sum::<f64>();
     let measured=if energy>0.0{(difference/energy).sqrt()}else if difference==0.0{0.0}else{f64::INFINITY};
     (measured,limit.as_f64().unwrap())
    });
    let passed=error<=tolerance&&relative_rms.is_none_or(|(actual,limit)|actual<=limit);
    if !passed{std::fs::write(root.join("failed-actual.f64"),out.samples.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>()).unwrap();std::fs::write(root.join("failed-expected.f64"),expected.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>()).unwrap();eprintln!("Failure PCM {}",root.display());}
    assert!(passed,"{} error={error} tolerance={tolerance} relative_RMS={relative_rms:?}",row["id"]);
    let independent_error=independent.as_ref().map(|reference|{assert_eq!(reference.len(),oracle.len());let expected=&reference[target as usize*channels..];let error=out.samples.iter().zip(expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max);assert!(error<=5e-6,"Independent FAAD error {error}; existing raw criterion4e-5 scaled by master1/8");error});
    checks.push(serde_json::json!({"id":row["id"],"ForceF64":force,"target":target,"frames":frames-target,"error":error,"tolerance":tolerance,"relative_RMS_and_limit":relative_rms,"precision":format!("{:?}",out.precision),"independent_FAAD_error":independent_error,"library_metadata_limit_preserved":metadata_limit}));
   }
  }
 }
 drop(player);assert!(engine.join());library.shutdown().unwrap();assert!(runtime.available());
 let shared=kouphonic_ffmpeg_host::lifecycle::shared_heap().unwrap();let typed=kouphonic_ffmpeg_host::lifecycle::native_heap().unwrap();
 assert_eq!((shared.live_bytes,shared.pending_bytes,shared.active_task,shared.flags),(0,0,0,0));assert_eq!(shared.commits,shared.credits);
 assert_eq!((typed.live_bytes,typed.pending_bytes,typed.active_task_source,typed.flags),(0,0,0,0));assert_eq!(typed.allocations,typed.frees);assert_eq!(typed.task_opens,typed.task_closes);
 println!("{}",serde_json::json!({"policy":super::expected::revision(),"loaded_modules":loaded,"native_license_reporting":super::expected::licenses(),"recipient_version":super::expected::version(),"normal_startup":true,"original_application_owners":true,"checks":checks,"physical_output":false,"native_shared_heap":{"peak_requested":shared.peak_reserved,"commits":shared.commits,"credits":shared.credits,"live_bytes":shared.live_bytes,"pending_bytes":shared.pending_bytes,"limit":shared.limit_bytes},"native_typed_heap":{"live_bytes":typed.live_bytes,"pending_bytes":typed.pending_bytes,"active_task_source":typed.active_task_source,"allocations":typed.allocations,"frees":typed.frees,"peak_requested":typed.peak_reserved_bytes,"task_opens":typed.task_opens,"task_closes":typed.task_closes},"complete_native_memory_qualification":false}));
}

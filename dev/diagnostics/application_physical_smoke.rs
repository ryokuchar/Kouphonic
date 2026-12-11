//! GPL-3.0-only. Prepared normal native-output check. --plan opens no endpoint.
//! --run-shared-silent uses app gain zero and the original WASAPI Shared owners.
#[cfg(feature="application-integration-controls")]
fn main(){eprintln!("Physical check requires default features; synthetic output is compiled in this image");std::process::exit(2);}
#[cfg(not(feature="application-integration-controls"))]
fn main(){if let Err(e)=physical::run(){eprintln!("{e}");std::process::exit(1);}}
#[cfg(all(not(feature="application-integration-controls"), feature="native-output-controls"))]
#[path="support/application_physical_recovery.rs"]mod recovery;
#[cfg(not(feature="application-integration-controls"))]
mod physical{
use kouphonic::{playback,settings};
use std::{path::{Path,PathBuf},time::{Duration,Instant},io::Write};
#[derive(Clone)]pub(super) struct Case{pub(super) id:String,path:PathBuf,hash:String,pub(super) rate:u32,pub(super) channels:u16,pub(super) bits:u16,pub(super) frames:u64}
fn cases()->Result<Vec<Case>,String>{
 let root=Path::new(env!("CARGO_MANIFEST_DIR"));
 let rows:serde_json::Value=serde_json::from_slice(&std::fs::read(root.join("dev/target/application-working/codec-resource-focus-r1.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 let mut cases=Vec::new();
 for row in rows.as_array().ok_or("Codec rows")?.iter().filter(|r|r["refusal"]!=true){
  let channels=row["channels"].as_u64().ok_or("Channels")? as u16;
  if !(1..=8).contains(&channels){return Err("Channels outside selected source bound".into());}
  let width=if row["repr"]=="F64"{8}else{4};
  let bytes=row["oracle"]["bytes"].as_u64().ok_or("Oracle extent")?;
  if bytes%(u64::from(channels)*width)!=0{return Err("Oracle frame extent".into());}
  cases.push(Case{id:row["id"].as_str().ok_or("ID")?.into(),path:root.join(row["media"]["path"].as_str().ok_or("Media")?),hash:row["media"]["sha256"].as_str().ok_or("Media hash")?.into(),rate:row["rate"].as_u64().ok_or("Rate")? as u32,channels,bits:row["bits"].as_u64().ok_or("Bits")? as u16,frames:bytes/(u64::from(channels)*width)});
 }
 let opus:serde_json::Value=serde_json::from_slice(&std::fs::read(root.join("dev/research/application-opus-r128-inputs/inputs.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 let row=&opus["fixtures"][0];
 cases.push(Case{id:"qualified-stereo-opus-gain0-preskip120".into(),path:root.join(row["path"].as_str().ok_or("Opus media")?),hash:row["sha256"].as_str().ok_or("Opus hash")?.into(),rate:48000,channels:2,bits:32,frames:32768});
 if cases.len()!=5{return Err("Expected four selected native codecs and one qualified Opus slice".into());}
 for c in &cases{let data=std::fs::read(&c.path).map_err(|e|e.to_string())?;if kouphonic_ffmpeg_host::hash(&data)?.to_uppercase()!=c.hash.to_uppercase(){return Err(format!("Synthetic input identity differs: {}",c.id));}}
 Ok(cases)
}
fn mp4_aac_case()->Result<Vec<Case>,String>{
 let root=Path::new(env!("CARGO_MANIFEST_DIR"));
 let manifest=root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-external-seek-r1/CONTINUATION_INPUTS_V2.json");
 let rows:serde_json::Value=serde_json::from_slice(&std::fs::read(manifest).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;let row=&rows[1];
 let path=root.join(row["media"]["path"].as_str().ok_or("MP4 AAC media")?);let hash=row["media"]["sha256"].as_str().ok_or("MP4 AAC hash")?.to_uppercase();
 if kouphonic_ffmpeg_host::hash(&std::fs::read(&path).map_err(|e|e.to_string())?)?!=hash{return Err("MP4 AAC input identity differs".into());}
 Ok(vec![Case{id:"qualified-mp4-aac-lc-mono-2011".into(),path,hash,rate:8000,channels:1,bits:32,frames:2011}])
}
fn opus_cases()->Result<Vec<Case>,String>{
 let root=Path::new(env!("CARGO_MANIFEST_DIR"));let rows:serde_json::Value=serde_json::from_slice(&std::fs::read(root.join("dev/target/application-working/opus-headers-r1/COHORT_INPUTS.json")).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 ["map-c1-mixed","minor-c3-v2-e333","map-c8-mixed"].into_iter().map(|id|{
  let row=rows.as_array().ok_or("Opus rows")?.iter().find(|r|r["id"].as_str()==Some(id)).ok_or("Opus case missing")?;
  let channels=row["channels"].as_u64().ok_or("Opus channels")? as u16;let frames=row["oracle"]["bytes"].as_u64().ok_or("Opus reference extent")?/(4*u64::from(channels));let path=root.join(row["media"]["path"].as_str().ok_or("Opus media")?);let hash=row["media"]["sha256"].as_str().ok_or("Opus hash")?.to_uppercase();
  if kouphonic_ffmpeg_host::hash(&std::fs::read(&path).map_err(|e|e.to_string())?)?!=hash{return Err("Opus physical input hash differs".into());}
  Ok(Case{id:id.into(),path,hash,rate:48000,channels,bits:32,frames})
 }).collect()
}
pub(super) fn until(mut done:impl FnMut()->bool)->Result<(),String>{let start=Instant::now();while !done(){if start.elapsed()>Duration::from_secs(30){return Err("Observation window expired; original owners must still stop and join".into());}std::thread::sleep(Duration::from_millis(5));}Ok(())}
pub(super) fn import(library:&kouphonic::worker::LibraryWorker,c:&Case,index:usize)->Result<kouphonic::worker::LibrarySource,String>{
 let id=library.try_import_source(kouphonic::worker::SourceKind::File,&c.path).map_err(|e|format!("{e:?}"))?;
 until(||{let p=library.import_progress();p.request_id==id&&p.retired})?;
 let progress=library.import_progress();if progress.committed!=1||progress.errors!=0{return Err(format!("Synthetic import failed: {progress:?}"));}
 library.try_source(kouphonic::query::TrackId::new(index as i64+1).map_err(|e|format!("{e:?}"))?,31).map_err(|e|format!("{e:?}"))?;
 let mut source=None;until(||{if let Some(kouphonic::worker::LibraryResult::Source{source:s,..})=library.try_result(){source=s;}source.is_some()})?;source.ok_or("Source absent".into())
}
fn stream(cases:&[Case],runtime:std::sync::Arc<kouphonic::decoder_provider::OptionalRuntime>,root:&Path,exclusive:bool)->Result<serde_json::Value,String>{
 if exclusive { let (endpoint,active)=endpoint_sessions()?; if active!=0{return Ok(serde_json::json!({"passed":true,"skipped":true,"reason":"Competing active sessions; no Exclusive acquisition attempted","active_sessions":active,"endpoint_sha256":kouphonic_ffmpeg_host::hash(endpoint.as_bytes())?}));} }
 let install=root.join(format!("physical-install-{}",std::process::id()));std::fs::create_dir(&install).map_err(|e|e.to_string())?;
 let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"Synthetic verification installation").map_err(|e|e.to_string())?;
 let library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 let mut engine=playback::app_engine::start(library.playback_authority(),runtime.clone()).map_err(|e|e.to_string())?;
 library.install_technical_probe(engine.handle().probe()).map_err(|e|format!("{e:?}"))?;
 let mut rows=Vec::new();
 let result=(||{
  let mut player=playback::device::DevicePlayback::new_for_application(engine.handle(),playback::device::OpenRequest{mode:playback::device::OutputMode::Shared,endpoint:playback::device::EndpointPolicy::Default,exclusive_format:None}).map_err(|e|format!("{e:?}"))?;
  player.set_gain(0.0).map_err(|e|format!("{e:?}"))?;
  for (index,c) in cases.iter().enumerate(){
   let source=import(&library,c,index)?;
   for force in [false,true]{
    let mut settings=settings::audio::AudioSettings::default();settings.revision=1+u64::from(force);settings.config.force_f64=force;
    if exclusive {settings.config.mode=settings::audio::AudioMode::Exclusive;if force {settings.config.exclusive_rate=settings::audio::ExclusiveRatePolicy::Fixed;settings.config.fixed_rate_hz=48000;settings.config.exclusive_encoding=settings::audio::OutputEncoding::Pcm32;}}
    player.capture_settings(settings).map_err(|e|format!("{e:?}"))?;
    let format=playback::decoder::DecoderFormat{sample_rate:c.rate,channels:c.channels,bits_per_sample:c.bits,total_frames:c.frames};
    let generation=player.play_source(&source,format,library.database_generation(),700+index as u64).map_err(|e|format!("{e:?}"))?;
    let mut output=None;
    if let Err(e)=until(||{let s=player.snapshot();if let Some(info)=&s.output{output=Some(format!("{info:?}"));}s.generation==generation&&s.worker_completed}){rows.push(serde_json::json!({"input":c.id,"ForceF64":force,"observation_timeout":true,"last_snapshot":format!("{:?}",player.snapshot()),"actual_output":output}));let _=player.stop();return Err(e);}
    let s=player.snapshot();
    rows.push(serde_json::json!({"input":c.id,"ForceF64":force,"generation":generation,"final":format!("{s:?}"),"actual_output":output,"failure_detail":format!("{:?}",player.failure_detail())}));
    if s.failure.is_some()||s.teardown_failure.is_some()||s.submitted_content_frames==0||s.played_position_frames!=c.frames||!s.output_stop_acknowledged||s.state!=playback::device::DeviceState::Ended||s.output.as_ref().is_none_or(|o|o.actual_mode!=if exclusive{playback::device::OutputMode::Exclusive}else{playback::device::OutputMode::Shared}){return Err(format!("Physical task did not complete cleanly in requested mode: {s:?}; {:?}",player.failure_detail()));}
   }
  }
  drop(player);Ok::<_,String>(())
 })();
 let joined=engine.join();let library_result=library.shutdown().map_err(|e|e.to_string());
 Ok(serde_json::json!({"passed":result.is_ok()&&joined&&library_result.is_ok(),"rows":rows,"primary_error":result.err(),"original_engine_joined":joined,"library_joined":library_result.is_ok(),"library_error":library_result.err(),"silent_app_gain":0.0,"physical_WASAPI_attempted":true,"listening_or_acoustic_qualification":false}))
}
pub(super) fn endpoint_sessions()->Result<(String,u32),String>{
 playback::session::native::active_sessions(None,1).map_err(|e|format!("{e:?}"))
}
pub fn run()->Result<(),String>{
 let args:Vec<_>=std::env::args().skip(1).collect();let execute=match args.as_slice(){[mode]if mode=="--plan"=>false,[mode]if matches!(mode.as_str(),"--run-shared-silent"|"--run-shared-silent-opus"|"--run-shared-silent-mp4-aac"|"--run-exclusive-silent"|"--run-recovery-silent")=>true,_=>return Err("Expected --plan or an explicit silent Shared/Exclusive/recovery mode".into())};
 #[cfg(not(feature="native-output-controls"))]if args[0]=="--run-recovery-silent"{return Err("Recovery injection requires explicit native-output-controls; real output remains selected".into());}
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();if !runtime.available(){return Err(runtime.unavailable_reason().into());}
 let root=std::env::current_exe().map_err(|e|e.to_string())?.parent().ok_or("Executable root")?.to_path_buf();let mut cases=if args[0]=="--run-shared-silent-opus"{opus_cases()?}else if args[0]=="--run-shared-silent-mp4-aac"{mp4_aac_case()?}else{cases()?};
 let exclusive=args[0]=="--run-exclusive-silent";if exclusive||args[0]=="--run-recovery-silent"{cases.retain(|c|c.id=="qualified-stereo-opus-gain0-preskip120");}
 let inputs:Vec<_>=cases.iter().map(|c|serde_json::json!({"id":c.id,"sha256":c.hash,"rate":c.rate,"channels":c.channels,"bits":c.bits,"frames":c.frames})).collect();
 let result=if execute{
 #[cfg(feature="native-output-controls")]if args[0]=="--run-recovery-silent"{super::recovery::stream(&cases[0],runtime,&root)}else{stream(&cases,runtime,&root,exclusive)}
 #[cfg(not(feature="native-output-controls"))]stream(&cases,runtime,&root,exclusive)
 }else{Ok(serde_json::Value::Null)};
 let report=serde_json::json!({"mode":args[0],"normal_startup":true,"synthetic_inputs":inputs,"precisions":["Adaptive","ForceF64"],"endpoint":"current default render endpoint","requested_mode":if exclusive{"Exclusive"}else if args[0]=="--run-recovery-silent"{"Shared and eligible Exclusive"}else{"Shared"},"application_gain":0.0,"audio_endpoint_opened_by_plan":false,"physical_execution_requested":execute,"result":result.as_ref().ok(),"error":result.as_ref().err(),"native_storage":kouphonic_ffmpeg_host::storage_policy::accounting(),"normal_application_fixed_root_accounting":kouphonic::application::Application::eq_requested_resource_accounting(),"Exclusive_requested":exclusive||args[0]=="--run-recovery-silent","direct_callback_handler_injection_requested":args[0]=="--run-recovery-silent","native_output_controls_compiled":cfg!(feature="native-output-controls"),"synthetic_output_compiled":false,"Windows_notification_delivery_tested":false,"whole_process_memory_or_acoustics_qualified":false});
 let output=root.join(format!("physical-{}-{}.json",args[0].trim_start_matches("--"),std::process::id()));
 let mut f=std::fs::OpenOptions::new().create_new(true).write(true).open(&output).map_err(|e|e.to_string())?;f.write_all(&serde_json::to_vec_pretty(&report).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
 println!("{}",output.display());if result.as_ref().is_ok_and(|r|!execute||r["passed"]==true){Ok(())}else{Err("Physical check failed; retained report owns partial rows and cleanup results".into())}
}
}

//! GPL-3.0-only. Real output owners, direct callback-handler injection only.
use crate::physical::{Case, import, until, endpoint_sessions};
use kouphonic::{playback::{self,device::{DevicePlayback,DeviceState as State,EndpointPolicy},app_engine::{NativeFactory,NotificationControl,NotificationEvent as Event}},settings::audio::*};
use std::{path::Path,sync::Arc,time::{Duration,Instant}};
fn err(e:impl std::fmt::Debug)->String{format!("{e:?}")}
pub fn stream(c:&Case,runtime:Arc<kouphonic::decoder_provider::OptionalRuntime>,root:&Path)->Result<serde_json::Value,String>{
 let install=root.join(format!("recovery-install-{}",std::process::id()));std::fs::create_dir(&install).map_err(err)?;
 let exe=install.join("Kouphonic.exe");std::fs::write(&exe,b"Synthetic verification installation").map_err(err)?;
 let mut library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).map_err(err)?).map_err(err)?;
 let mut engine=playback::app_engine::start(library.playback_authority(),runtime.clone()).map_err(err)?;
 library.install_technical_probe(engine.handle().probe()).map_err(err)?;
 let mut rows=Vec::new();let mut skips=Vec::new();
 let result=(||{
 let source=import(&library,c,0)?;
 for (index,event,pinned,exclusive,force) in [
  (0,Event::Removed,false,false,false),(1,Event::Format,false,false,true),
  (2,Event::Default,false,false,false),(3,Event::Removed,true,false,true),
  (4,Event::Removed,false,true,false),(5,Event::Format,false,true,true),
 ]{
  let (endpoint,active)=endpoint_sessions()?;
  if exclusive&&active!=0{skips.push(serde_json::json!({"case":index,"active_sessions":active,"reason":"Competing sessions; Exclusive not acquired"}));continue;}
  let control=Arc::new(NotificationControl::default());let hook=control.clone();
  let policy=if pinned{EndpointPolicy::Pinned(endpoint)}else{EndpointPolicy::Default};
  let mut player=DevicePlayback::with_output_factory(engine.handle(),policy,Box::new(move|endpoint,generation|NativeFactory::with_notification_control(match endpoint{EndpointPolicy::Default=>None,EndpointPolicy::Pinned(id)=>Some(id.clone())},generation,hook.clone()).map_err(Into::into))).map_err(err)?;
  player.set_gain(0.0).map_err(err)?;
  let mut settings=AudioSettings::default();settings.revision=1+index;settings.config.force_f64=force;
  if exclusive{settings.config.mode=AudioMode::Exclusive;settings.config.exclusive_rate=ExclusiveRatePolicy::Fixed;settings.config.fixed_rate_hz=48000;settings.config.exclusive_encoding=OutputEncoding::Pcm32;}
  player.capture_settings(settings).map_err(err)?;
  let format=playback::decoder::DecoderFormat{sample_rate:c.rate,channels:c.channels,bits_per_sample:c.bits,total_frames:c.frames};
  let generation=player.play_source(&source,format,library.database_generation(),800+index).map_err(err)?;
  let case_result=(||{
   until(||{let s=player.snapshot();s.failure.is_some()||(s.generation==generation&&s.played_position_frames>=1024)})?;
   let before=player.snapshot();if before.failure.is_some()||before.state!=State::Playing||before.played_position_frames>=c.frames{return Err(format!("No active consumed prefix: {before:?}; {:?}",player.failure_detail()));}
   let binding=control.binding().ok_or("Original monitor absent")?;
   if control.fire(binding,Event::Unrelated).map_err(err)?{return Err("Unrelated endpoint fenced output".into());}
   if pinned&&control.fire(binding,Event::Default).map_err(err)?{return Err("Pinned output followed another default".into());}
   if !control.fire(binding,event).map_err(err)?{return Err("Selected callback failed to fence output".into());}
   until(||{let s=player.snapshot();s.worker_completed&&s.output_stop_acknowledged})?;
   let lost=player.snapshot();let loss_detail=player.failure_detail();
   if lost.state!=State::DeviceLost||lost.failure!=Some(playback::device::DeviceFailure::Native(playback::device::NativeError::DeviceLost))||lost.teardown_failure.is_some()||lost.played_position_frames==0||lost.played_position_frames>=c.frames||control.binding().is_some(){return Err(format!("Loss did not retire original owners: {lost:?}; {:?}",player.failure_detail()));}
   // A bounded observation of explicit-retry policy, not an owner receipt.
   let idle=Instant::now();while idle.elapsed()<Duration::from_millis(60){let s=player.snapshot();if s.generation!=generation||s.state!=State::DeviceLost||control.binding().is_some(){return Err("Unexpected automatic output reacquisition".into());}std::thread::sleep(Duration::from_millis(5));}
   if control.fire(binding,Event::Removed).is_ok(){return Err("Retired notification binding remained usable".into());}
   let resumed=player.resume().map_err(err)?;let mut actual=None;
   until(||{let s=player.snapshot();if s.output.is_some(){actual=s.output.clone();}s.generation==resumed&&s.worker_completed})?;
   let end=player.snapshot();
   let expected_mode=if exclusive{playback::device::OutputMode::Exclusive}else{playback::device::OutputMode::Shared};
   if end.state!=State::Ended||end.failure.is_some()||end.teardown_failure.is_some()||!end.output_stop_acknowledged||end.played_position_frames!=c.frames||end.submitted_content_frames!=c.frames-lost.played_position_frames||actual.as_ref().is_none_or(|o|o.actual_mode!=expected_mode)||control.binding().is_some(){return Err(format!("Explicit anchored recovery failed: {end:?}; {:?}",player.failure_detail()));}
   Ok(serde_json::json!({"case":index,"event":format!("{event:?}"),"pinned":pinned,"Exclusive":exclusive,"ForceF64":force,"before":format!("{before:?}"),"lost":format!("{lost:?}"),"loss_detail":format!("{loss_detail:?}"),"recovery_origin":lost.played_position_frames,"final":format!("{end:?}"),"actual_recovered_output":format!("{actual:?}"),"stale_binding_refused":true,"no_auto_resume_observation_ms":60,"unrelated_ignored":true,"pinned_default_ignored":pinned}))
  })();
  if case_result.is_err(){let _=player.stop();}
  rows.push(serde_json::json!({"case":index,"result":case_result.as_ref().ok(),"error":case_result.as_ref().err(),"last":format!("{:?}",player.snapshot())}));
  drop(player);case_result?;
 }
 Ok::<_,String>(())})();
 let joined=engine.join();let lib=library.shutdown().map_err(err);
 Ok(serde_json::json!({"passed":result.is_ok()&&joined&&lib.is_ok(),"rows":rows,"skips":skips,"primary_error":result.err(),"original_engine_joined":joined,"library_joined":lib.is_ok(),"library_error":lib.err(),"physical_WASAPI":true,"direct_callback_handler_injection":true,"Windows_notification_delivery_or_unplug_test":false,"system_devices_or_volume_changed":false,"silent_app_gain":0.0}))
}

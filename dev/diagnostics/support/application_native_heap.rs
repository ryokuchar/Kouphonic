//! Loaded native DLL, real task/source/output owners and deny-only heap budgets.
use super::*;
use kouphonic_ffmpeg_host::lifecycle as native;
fn heap()->kouphonic_ffmpeg_abi::NativeHeapV1{native::native_heap().unwrap()}
fn idle(h:kouphonic_ffmpeg_abi::NativeHeapV1){assert_eq!((h.live_bytes,h.pending_bytes,h.live_count,h.pending_count,h.active_task_source,h.flags),(0,0,0,0,0,0),"{h:?}");assert_eq!(h.allocations,h.frees,"{h:?}");assert_eq!(h.task_opens,h.task_closes,"{h:?}");}
pub fn run(){
 let c_heap=std::env::args().nth(1).as_deref()==Some("dll-c-oom");
 let limit:u64=std::env::args().nth(2).expect("metadata budget").parse().unwrap();let skip:u32=std::env::args().nth(3).unwrap_or_else(||"0".into()).parse().unwrap();assert!(if c_heap{matches!(limit,0|4096)}else{matches!(limit,0|891776)});assert!(skip<=1);
 unsafe{playback::runtime::initialize()};let runtime=playback::runtime::get();assert!(runtime.available(),"{}",runtime.unavailable_reason());
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));let packet=workspace.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-external-seek-r1");
 let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(packet.join("CONTINUATION_INPUTS_V2.json")).unwrap()).unwrap();
 let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("native-heap-install-{}",std::process::id()));std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
 let library=kouphonic::worker::LibraryWorker::start(kouphonic::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime.clone()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();
 let sources=[import(&library,&workspace.join(inputs[0]["media"]["path"].as_str().unwrap()),1),import(&library,&workspace.join(inputs[1]["media"]["path"].as_str().unwrap()),2)];
 let trace=Arc::new(output::Trace::default());trace.rate.store(8000,Ordering::Release);trace.buffer_frames.store(64,Ordering::Release);let sink=trace.clone();
 let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();
 let mut settings=settings::audio::AudioSettings::default();settings.config.force_f64=true;player.capture_settings(settings).unwrap();player.set_gain(0.5).unwrap();
 let format=|frames|playback::decoder::DecoderFormat{sample_rate:8000,channels:1,bits_per_sample:32,total_frames:frames};
 let before=heap();idle(before);let shared_before=native::shared_heap().unwrap();
 let budget=|bytes,skip|if c_heap{native::c_budget(bytes,skip)}else{native::metadata_budget(bytes,skip)};
 let full=if c_heap{255856598}else{895128};
 assert_eq!(budget(full+1,0),kouphonic_ffmpeg_abi::INVALID);assert_eq!(budget(0,2),kouphonic_ffmpeg_abi::INVALID);assert_eq!(heap(),before);assert_eq!(native::shared_heap().unwrap(),shared_before);
 assert_eq!(budget(limit,skip),kouphonic_ffmpeg_abi::OK);
 if skip!=0{let g=player.play_source(&sources[0],format(37),library.database_generation(),800).unwrap();until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==g&&s.worker_completed});assert_eq!(player.snapshot().submitted_content_frames,37);idle(heap());}
 let failed_index=trace.sessions.lock().unwrap().len();let generation=player.play_source(&sources[skip as usize],format(if skip==0{37}else{2011}),library.database_generation(),801).unwrap();
 until(||{let s=player.snapshot();s.generation==generation&&s.worker_completed});let failed=player.snapshot();eprintln!("Loaded native budget failure {failed:?} {:?} heap={:?}",player.failure_detail(),heap());
 assert!(failed.failure.is_some());assert_eq!(failed.submitted_content_frames,0);
 assert_eq!(failed.failure,Some(playback::device::DeviceFailure::Source(playback::PlaybackFailure::Limit)));
 let refused=heap();idle(refused);let shared_refused=native::shared_heap().unwrap();
 let (failed_source,fault_thread)=if c_heap{assert!(shared_refused.refusals>shared_before.refusals);assert_eq!(shared_refused.last_refused_group,0);assert_eq!((shared_refused.live_bytes,shared_refused.pending_bytes,shared_refused.active_task),(shared_before.live_bytes,0,0));(shared_refused.last_refused_source,refused.last_task_thread)}else{assert_eq!(refused.refusals,before.refusals+1);assert_eq!(refused.fault_thread,refused.last_task_thread);(refused.last_refused_source,refused.fault_thread)};
 assert_ne!(failed_source,0);assert_ne!(fault_thread,0);
 {let sessions=trace.sessions.lock().unwrap();for session in &sessions[failed_index..]{let out=session.lock().unwrap();assert!(out.closed);assert_eq!((out.starts,out.submitted,out.consumed),(0,0,0));}}
 assert!(runtime.available());assert_eq!(budget(full,0),kouphonic_ffmpeg_abi::OK);
 let generation=player.play_source(&sources[1],format(2011),library.database_generation(),802).unwrap();until(||{let s=player.snapshot();assert!(s.failure.is_none(),"{s:?} {:?}",player.failure_detail());s.generation==generation&&s.worker_completed});assert_eq!(player.snapshot().submitted_content_frames,2011);
 let oracle=std::fs::read(workspace.join(inputs[1]["oracle"]["path"].as_str().unwrap())).unwrap();let expected:Vec<_>=oracle.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))*0.5).collect();
 let error={let sessions=trace.sessions.lock().unwrap();let out=sessions.last().unwrap().lock().unwrap();assert!(out.closed&&out.samples.len()>=expected.len());out.samples.iter().zip(&expected).map(|(a,b)|(a-b).abs()).fold(0.0f64,f64::max)};assert!(error<=2e-5);
 let recovered=heap();idle(recovered);assert_eq!(recovered.last_task_thread,fault_thread);assert_eq!(recovered.task_opens,before.task_opens+u64::from(skip)+2);assert_eq!(recovered.refusals,refused.refusals);
 let shared_recovered=native::shared_heap().unwrap();assert_eq!((shared_recovered.live_bytes,shared_recovered.pending_bytes,shared_recovered.active_task),(shared_before.live_bytes,0,0));assert_eq!(shared_recovered.commits-shared_before.commits,shared_recovered.credits-shared_before.credits);
 drop(player);assert!(engine.join());library.shutdown().unwrap();idle(heap());assert!(runtime.available());
 println!("{}",serde_json::json!({"C_heap_budget":c_heap,"task_budget":limit,"shared_heap":format!("{shared_recovered:?}"),"preceding_successful_tasks":skip,"failed_task":if skip==0{"A"}else{"B"},"failed_source_id":failed_source,"original_worker_thread":fault_thread,"failed_content_frames":failed.submitted_content_frames,"recovered_frames":2011,"recovery_error":error,"task_opens":recovered.task_opens-before.task_opens,"task_closes":recovered.task_closes-before.task_closes,"admitted_Rust_native_heap_limit":recovered.limit_bytes,"peak_reserved_bytes":recovered.peak_reserved_bytes,"heap_static_bytes":recovered.static_bytes,"heap_live_bytes":recovered.live_bytes,"heap_allocations":recovered.allocations,"heap_frees":recovered.frees,"persistent_join":true,"physical_output":false,"complete_native_heap":false,"failure_kind":"loaded DLL component allocator budget refusal; not OS memory exhaustion"}));
}

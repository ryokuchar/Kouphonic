//! Focused original Application/SQL/compiler/renderer qualification. No hardware.
use kouphonic::{application as a, collections as col, eq_contract as c, settings,
    application_processing_controls as controls, playback::device::DeviceState as State};
use std::{path::Path, sync::{Arc, atomic::Ordering}, time::{Duration, Instant}};
fn wait(app: &a::Application, label: &str, mut done: impl FnMut(&a::ApplicationSnapshot)->bool) -> a::ApplicationSnapshot {
    let deadline=Instant::now()+Duration::from_secs(25);
    loop {
        if let Some(s)=app.snapshot() {
            if done(&s) { return s; }
            assert!(Instant::now()<deadline,"{label}: state={:?} error={:?} queue={:?} playback={:?} dsp={:?} operation={:?} compiler={:?}",s.state,s.error,s.queues,s.playback,s.eq.dsp,s.eq.processing_operation,s.eq.compiler_failure);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn command(app:&a::Application, command:a::Command) { app.try_command(command).unwrap(); }
fn queue(app:&a::Application, command:a::QueueCommand) {
    eprintln!("Coordinator queue: {command:?}");
    let ticket=app.try_queue_command(command).unwrap();
    wait(app,"Queue completion",|s|s.queues.acknowledgment.is_some_and(|ack| {if ack.ticket==ticket {assert_eq!(ack.outcome,a::QueueOutcome::Completed,"{:?}",s.error);true}else{false}}));
}
fn cursor(s:&a::ApplicationSnapshot)->(u64,u64,u64,Option<u64>){let p=s.playback.as_ref().unwrap();(p.generation,p.source_session,p.played_position_frames,p.requested_position_frames)}
fn refused_resume(app:&a::Application,trace:&controls::output::Trace)->u64 {
    let before=wait(app,"Settled interrupted task",|s|s.playback.as_ref().is_some_and(|p|p.worker_completed&&p.output_stop_acknowledged)&&!s.queues.busy);
    assert!(before.playback.as_ref().unwrap().played_position_frames>0);
    assert!(!before.playback.as_ref().unwrap().seek_available);
    let sessions=trace.sessions.lock().unwrap().len();
    let ticket=app.try_play_pause(false,before.transport_epoch,None).unwrap();
    let after=wait(app,"Unsupported resume",|s|s.transport_settled(ticket));
    assert_eq!(after.transport_ack.unwrap().outcome,a::TransportOutcome::Rejected(a::TransportRejection::Control),"before={:?} after={:?} error={:?}",before.playback,after.playback,after.error);
    assert_eq!(cursor(&after),cursor(&before));
    assert_eq!(after.playback.as_ref().unwrap().state,before.playback.as_ref().unwrap().state);
    assert_eq!(after.eq.admitted_intent,before.eq.admitted_intent);
    assert_eq!(after.eq.processing_applied,before.eq.processing_applied);
    assert_eq!(after.eq.saved.revision,before.eq.saved.revision);
    assert_eq!(trace.sessions.lock().unwrap().len(),sessions);
    before.playback.unwrap().played_position_frames
}
pub fn run() {
    unsafe { kouphonic::playback::runtime::initialize_opus_qualification() };
    let runtime=kouphonic::playback::runtime::get();assert!(runtime.available());
    let workspace=Path::new(env!("CARGO_MANIFEST_DIR"));
    let inputs:serde_json::Value=serde_json::from_slice(&std::fs::read(workspace.join("dev/research/application-opus-r128-inputs/inputs.json")).unwrap()).unwrap();
    let mut checks=Vec::new();
    for force_f64 in [true,false] {
        let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("opus-coordinator-{}-{force_f64}",std::process::id()));
        std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();
        let paths=kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
        let mut saved=settings::Settings::default();saved.volume_percent=12;saved.audio.config.force_f64=force_f64;
        let (profile,_)=controls::capture(!force_f64,1);saved.eq.profiles=c::BoundedVec::new(vec![profile]).unwrap();saved.eq.processing_bypassed=!force_f64;
        settings::save_settings(&paths,&saved).unwrap();
        let trace=Arc::new(controls::output::Trace::default());trace.rate.store(48000,Ordering::Release);trace.buffer_frames.store(256,Ordering::Release);trace.consumption_ceiling.store(1024,Ordering::Release);
        let app=controls::start_coordinator(paths.clone(),trace.clone()).unwrap();
        wait(&app,"Application ready",|s|s.state==a::ApplicationState::Ready&&!s.queues.busy);
        for (index,row) in inputs["fixtures"].as_array().unwrap().iter().enumerate() {
            command(&app,a::Command::ImportSource{kind:kouphonic::worker::SourceKind::File,path:workspace.join(row["path"].as_str().unwrap())});
            wait(&app,"Generated source import",|s|s.count==index as u64+1&&s.import.retired&&!s.queues.busy);
        }
        queue(&app,a::QueueCommand::Create(col::CollectionName::new("Opus continuity").unwrap()));
        for track in 1..=3 {
            let s=wait(&app,"Queue catalog",|s|s.queues.rows.iter().any(|r|r.name.as_ref()=="Opus continuity"));
            let stamp=s.queues.rows.iter().find(|r|r.name.as_ref()=="Opus continuity").unwrap().stamp;
            queue(&app,a::QueueCommand::Append{stamp,track:kouphonic::query::TrackId::new(track).unwrap()});
            wait(&app,"Refreshed append identity",|s|s.queues.rows.iter().any(|r|r.name.as_ref()=="Opus continuity"&&r.stamp!=stamp)&&!s.queues.busy);
        }
        let s=app.snapshot().unwrap();let stamp=s.queues.rows.iter().find(|r|r.name.as_ref()=="Opus continuity").unwrap().stamp;
        let col::CollectionId::Queue(id)=stamp.id else{panic!()};queue(&app,a::QueueCommand::Select(id));
        command(&app,a::Command::Play);
        let initial=wait(&app,"Initial actual Applied",|s|s.eq.processing_applied.is_some()&&s.playback.as_ref().is_some_and(|p|p.played_position_frames==1024)&&!s.queues.busy);
        let first=initial.eq.processing_applied.unwrap();assert!(first.content().content_output().frames>0);assert_eq!(initial.eq.admitted_intent,Some(first.intent()));
        assert_eq!(initial.eq.processing_applied_key.as_ref().unwrap().header_policy.unwrap().policy_revision.get(),1001);
        command(&app,a::Command::Pause);
        let paused=refused_resume(&app,&trace);
        // Stop explicitly owns zero, so later Play may reconstruct at origin.
        command(&app,a::Command::Stop);wait(&app,"Stop at zero",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Stopped&&p.worker_completed&&p.played_position_frames==0)&&!s.queues.busy);
        trace.notification_after.store(2048,Ordering::Release);trace.consumption_ceiling.store(4096,Ordering::Release);
        command(&app,a::Command::Play);
        wait(&app,"Actual output notification loss",|s|s.playback.as_ref().is_some_and(|p|p.state==State::DeviceLost&&p.worker_completed)&&!s.queues.busy);
        let lost=refused_resume(&app,&trace);
        command(&app,a::Command::Stop);wait(&app,"Stop after loss",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Stopped&&p.worker_completed&&p.played_position_frames==0)&&!s.queues.busy);
        trace.consumption_ceiling.store(1024,Ordering::Release);
        command(&app,a::Command::Play);
        let before=wait(&app,"Fresh zero replay Applied",|s|s.eq.processing_applied.is_some_and(|w|w.content().identity().output_epoch!=first.content().identity().output_epoch)&&s.playback.as_ref().is_some_and(|p|p.played_position_frames==1024)&&!s.queues.busy);
        trace.freeze_consumption.store(true,Ordering::Release);
        // Wait for full submitted buffer: Save cannot acquire a successful new
        // content-write receipt while the original output has no write space.
        wait(&app,"Full output",|s|s.playback.as_ref().is_some_and(|p|p.submitted_content_frames>=1280));
        let old=before.eq.processing_applied.unwrap();let profile=before.eq.saved.active_profile().unwrap().id;
        let token=app.try_eq_action(c::ProfileAction::SetPreamp{profile,branch:c::PreampBranch::Applied,value:c::PreampDb::new(9.0).unwrap()},before.eq.saved.revision).unwrap();
        let persisted=wait(&app,"Durable Saved",|s|s.eq.operations.iter().flatten().any(|o|o.token==token&&o.phase==a::EqOperationPhase::Saved));
        assert!(persisted.eq.saved.revision>before.eq.saved.revision);assert_eq!(persisted.eq.processing_applied,Some(old));
        trace.consumption_ceiling.store(4096,Ordering::Release);trace.freeze_consumption.store(false,Ordering::Release);
        let live=if force_f64 {
            wait(&app,"Live saved intent Applied",|s|s.eq.processing_applied.is_some_and(|w|w.intent().stamp().document==persisted.eq.saved.revision&&matches!(w.phase(),c::ProcessingSpanPhase::SettledNewOnly(_))))
        } else {
            let bypassed=wait(&app,"Bypassed Saved edit preserves admitted audio",|s|s.playback.as_ref().is_some_and(|p|p.played_position_frames==4096));
            assert_eq!(bypassed.eq.admitted_intent,before.eq.admitted_intent);
            assert_eq!(bypassed.eq.processing_applied,Some(old));
            bypassed
        };
        assert_eq!(live.eq.admitted_intent,live.eq.processing_applied.map(|w|w.intent()));
        // The actual safe live swap has a fade envelope. Qualify full-stream
        // successor PCM on a fresh output, rather than treating that envelope
        // as part of the decoder/header reference for B and C.
        let fresh=if force_f64 {
            command(&app,a::Command::Stop);wait(&app,"Stop after live edit",|s|s.playback.as_ref().is_some_and(|p|p.state==State::Stopped&&p.worker_completed&&p.played_position_frames==0)&&!s.queues.busy);
            trace.consumption_ceiling.store(1024,Ordering::Release);command(&app,a::Command::Play);
            wait(&app,"Fresh continuity output",|s|s.eq.processing_applied.is_some_and(|w|w.content().identity().output_epoch!=live.eq.processing_applied.unwrap().content().identity().output_epoch)&&s.playback.as_ref().is_some_and(|p|p.played_position_frames==1024)&&!s.queues.busy)
        } else {
            // Under bypass the edit created no fade. Keep this original task
            // and its older admitted intent across B/C despite newer Saved.
            live.clone()
        };
        let admitted=fresh.eq.admitted_intent.unwrap();assert_eq!(admitted.stamp().document,if force_f64{persisted.eq.saved.revision}else{before.eq.saved.revision});
        let mut versions=std::collections::BTreeSet::new();let mut identities=std::collections::BTreeSet::new();
        trace.consumption_ceiling.store(0,Ordering::Release);
        let ended=wait(&app,"Three-source continuity",|s| {
            if let (Some(write),Some(key))=(s.eq.processing_applied,s.eq.processing_applied_key.as_ref()) {
                assert_eq!(write.intent(),admitted);assert_eq!(key.identity,write.content().identity());
                assert_eq!(key.header_policy.unwrap().policy_revision.get(),1001);
                versions.insert(key.source.object_key.as_slice().to_vec());identities.insert(key.identity.source_generation);
            }
            assert!(s.playback.as_ref().unwrap().failure.is_none(),"{:?}",s.error);
            s.playback.as_ref().is_some_and(|p|p.state==State::Ended&&p.worker_completed)&&!s.queues.busy
        });
        assert_eq!(versions.len(),3);assert_eq!(identities.len(),3);assert_eq!(ended.playback.as_ref().unwrap().submitted_content_frames,98304);
        assert_eq!(ended.playback.as_ref().unwrap().played_position_frames,32768);
        // Selecting an inactive Queue first prepares a held Stopped target.
        // Its original output retires before the first explicit Play task.
        let output_tasks=if force_f64{5}else{4};
        let sessions=trace.sessions.lock().unwrap();assert_eq!(sessions.len(),output_tasks);assert_eq!(sessions[0].lock().unwrap().starts,0);assert!(sessions.iter().all(|o|o.lock().unwrap().closed));
        let output=sessions.last().unwrap().lock().unwrap();assert!(output.samples.len()>=196608);
        let baseline=&output.samples[..65536];let mut max_error=0.0f64;
        // A owns the adopted nominal 20ms master ramp from zero. B/C keep
        // its settled master on this same output; remove only A's known ramp
        // from the comparison, including the first frame of both successors.
        let master=ended.eq.output.accepted_master.unwrap().1;
        assert_eq!(master.remaining_output_frames(),0);
        let native_target=if output.precision==kouphonic::pcm::Precision::F32 {ended.gain as f32 as f64}else{ended.gain};
        assert_eq!(master.target(),native_target);
        let ramp_frames=std::num::NonZeroU32::new(48000*20/1000).unwrap();
        let ramp=kouphonic::processing::eq::prepare_output_gain_ramp(output.precision,0.0,master.target(),ramp_frames).unwrap();
        for index in 1..3 {let ratio=inputs["fixtures"][index]["expected_gain_linear"].as_f64().unwrap();for (sample,(a,b)) in output.samples[index*65536..(index+1)*65536].iter().zip(baseline).enumerate() {let gain=ramp.target_at(((sample/2+1)as u32).min(ramp_frames.get())).unwrap();max_error=max_error.max((a-b*ratio*master.target()/gain).abs());}}
        if max_error>2e-6 {
            std::fs::write(root.join("continuity-samples.f64"),output.samples.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
            eprintln!("Continuity trace retained under {}",root.display());
        }
        assert!(max_error<=2e-6,"Continuity header gain error {max_error}");drop(output);drop(sessions);
        app.join().unwrap();assert!(runtime.available());
        let durable=settings::load_settings(&paths).unwrap();assert_eq!(durable.eq.revision,persisted.eq.saved.revision);
        let restored_trace=Arc::new(controls::output::Trace::default());
        let restored=controls::start_coordinator(paths.clone(),restored_trace.clone()).unwrap();
        let refusal=wait(&restored,"Nonzero launch restore refusal",|s|!s.queues.busy&&s.error.as_ref().is_some_and(|e|e.contains("SeekUnavailable")));
        assert!(refusal.playback.is_none());assert!(refusal.eq.admitted_intent.is_none());assert!(refusal.eq.processing_applied.is_none());
        assert_eq!(refusal.eq.saved.revision,persisted.eq.saved.revision);assert!(restored_trace.sessions.lock().unwrap().is_empty());
        restored.join().unwrap();assert!(runtime.available());
        checks.push(serde_json::json!({"ForceF64":force_f64,"bypassed":!force_f64,"pause_resume_refused_at":paused,"device_recovery_refused_at":lost,"nonzero_launch_restore_refused":true,"saved_before_applied":true,"live_admitted_applied":force_f64,"bypass_saved_edit_preserves_old_applied":!force_f64,"continuity_retains_older_admitted_than_saved":!force_f64,"source_versions":versions.len(),"source_identities":identities.len(),"content_frames":98304,"max_gain_error":max_error,"output_tasks":output_tasks,"held_initial_target_started":false,"original_application_join":true}));
    }
    println!("{}",serde_json::json!({"coordinator":true,"ordinary_Opus_admission":false,"native_anchoring":false,"physical_output":false,"checks":checks}));
}

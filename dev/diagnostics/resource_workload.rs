//! GPL-3.0-only. New bounded measurements in the existing actual Application rig.
use super::*;
use crate::resource_metrics as metrics;
use std::io::{BufWriter,Write};

fn emit(event:&str,value:serde_json::Value) {println!("RESOURCE {}",serde_json::json!({"event":event,"value":value}));}
fn snapshot(app:&Application)->serde_json::Value {
    let v=app.snapshot().unwrap();
    serde_json::json!({"application":format!("{:?}",v.state),"selected":v.selected.map(|v|v.get()),"playing":v.playing.map(|v|v.get()),"error":v.error.as_deref(),"playback":v.playback.as_ref().map(|p|serde_json::json!({"state":format!("{:?}",p.state),"position":p.played_position_frames,"worker_completed":p.worker_completed,"output_stop_acknowledged":p.output_stop_acknowledged,"failure":format!("{:?}",p.failure),"generation":p.generation})),"backend":v.audio.active_source.as_ref()})
}
fn phase(app:&Application,label:&str,seconds:u64) {
    emit("phase_start",serde_json::json!({"label":label,"seconds":seconds,"metrics":metrics::sample(),"state":snapshot(app)}));
    let start=Instant::now();
    for n in 1..=seconds {
        thread::sleep(Duration::from_secs(n).saturating_sub(start.elapsed()));
        emit("sample",serde_json::json!({"label":label,"elapsed_ns":start.elapsed().as_nanos() as u64,"metrics":metrics::sample()}));
    }
    emit("phase_end",serde_json::json!({"label":label,"elapsed_ns":start.elapsed().as_nanos() as u64,"metrics":metrics::sample(),"state":snapshot(app)}));
}
fn synthetic(path:&std::path::Path,frames:u32) {
    let mut out=BufWriter::new(fs::File::create(path).unwrap());
    out.write_all(b"RIFF").unwrap();out.write_all(&(36+frames*4).to_le_bytes()).unwrap();out.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0").unwrap();
    out.write_all(&48000u32.to_le_bytes()).unwrap();out.write_all(&192000u32.to_le_bytes()).unwrap();out.write_all(&4u16.to_le_bytes()).unwrap();out.write_all(&16u16.to_le_bytes()).unwrap();out.write_all(b"data").unwrap();out.write_all(&(frames*4).to_le_bytes()).unwrap();
    let mut block=[0u8;4800*4];for (n,v) in block.chunks_exact_mut(2).enumerate(){v.copy_from_slice(&(((n%1001) as i16)-500).to_le_bytes());}
    let mut left=frames as usize*4;while left>0{let n=left.min(block.len());out.write_all(&block[..n]).unwrap();left-=n;}out.flush().unwrap();
}
fn released(app:&Application) {
    same_gain_fence(app);
    wait_view(app,|v|v.playback.as_ref().is_some_and(|p|p.worker_completed&&p.output_stop_acknowledged&&p.failure.is_none()));
    let deadline=Instant::now()+Duration::from_secs(5);
    while metrics::POOLS.load(Ordering::Acquire)!=0 || metrics::DECODERS.load(Ordering::Acquire)!=0 {
        assert!(Instant::now()<deadline,"logical owners retained");thread::sleep(Duration::from_millis(1));
    }
}
fn clear_history(sim:&Simulation){
    let mut records=sim.records.lock().unwrap();
    assert!(records.iter().all(|r|r.released));records.clear();
    sim.attempts.lock().unwrap().clear();sim.credit.store(0,Ordering::Release);
}
fn activate(app:&Application,track:TrackId){let stamp=app.snapshot().unwrap().page.as_ref().unwrap().stamp();command(app,||Command::Activate{track,stamp});}
fn started(app:&Application){wait_view(app,|v|v.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing&&p.played_position_frames>0));}
fn seek(app:&Application,frame:u64)->u64 {
    let view=app.snapshot().unwrap();let p=view.playback.as_ref().unwrap();let generation=p.generation;let source_session=p.source_session;let track=view.playing.unwrap();
    command(app,||Command::Seek{seconds:frame as f64/48000.0,track,generation,source_session});generation
}
fn pump(sim:Arc<Simulation>)->(Arc<AtomicBool>,thread::JoinHandle<()>) {
    let quit=Arc::new(AtomicBool::new(false));let stop=quit.clone();
    let owner=thread::spawn(move||{while !stop.load(Ordering::Acquire){sim.credit.store(480,Ordering::Release);thread::sleep(Duration::from_millis(10));}});(quit,owner)
}
fn stop_pump((stop,owner):(Arc<AtomicBool>,thread::JoinHandle<()>)){stop.store(true,Ordering::Release);owner.join().unwrap();}
fn checksum(path:&std::path::Path)->u64 {
    use std::io::Read;let mut file=fs::File::open(path).unwrap();let mut block=[0u8;65536];let mut hash=14695981039346656037u64;
    loop{let n=file.read(&mut block).unwrap();if n==0{break;}for b in &block[..n]{hash=(hash^u64::from(*b)).wrapping_mul(1099511628211);}}hash
}
fn observer_control(seconds:u64){
    emit("phase_start",serde_json::json!({"label":"observer_control","seconds":seconds,"metrics":metrics::sample()}));let start=Instant::now();
    for n in 1..=seconds{thread::sleep(Duration::from_secs(n).saturating_sub(start.elapsed()));emit("sample",serde_json::json!({"label":"observer_control","elapsed_ns":start.elapsed().as_nanos() as u64,"metrics":metrics::sample()}));}
    emit("phase_end",serde_json::json!({"label":"observer_control","elapsed_ns":start.elapsed().as_nanos() as u64,"metrics":metrics::sample()}));
}
fn source_handles_released(media:&std::path::Path){
    for name in ["A.wav","B.wav"]{drop(fs::OpenOptions::new().read(true).share_mode(0).open(media.join(name)).expect("No app source handle may remain after original Application join"));}
}
fn close(app:Application,sim:&Simulation){app.request_close();let deadline=Instant::now()+Duration::from_secs(10);while !app.is_finished(){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(2));}app.join().unwrap();clear_history(sim);assert_eq!(metrics::THREADS.load(Ordering::Acquire),0);assert_eq!(metrics::POOLS.load(Ordering::Acquire),0);assert_eq!(metrics::SLOTS.load(Ordering::Acquire),0);assert_eq!(metrics::DECODERS.load(Ordering::Acquire),0);}

#[test]
fn resource_discovery_bounded_application_measurement(){
    let pilot=std::env::var_os("KOUPHONIC_RESOURCE_PILOT").is_some();let idle_seconds=if pilot{1}else{10};let play_seconds=if pilot{1}else{15};let cycles=if pilot{2}else{20};let closes=if pilot{1}else{5};
    // No native output factory is selected. Optional runtime remains absent.
    emit("context",serde_json::json!({"profile":if cfg!(debug_assertions){"Debug"}else{"Release"},"debug_assertions":cfg!(debug_assertions),"logical_processors":thread::available_parallelism().unwrap().get(),"output":"existing deterministic FakeFactory, real typed session/provider/SQL/Application","gain":0.0,"rate":48000,"channels":2,"source":"synthetic PCM S16 WAV","precision":"native I16, Adaptive processing F32, fake output Float32","fake_buffer_frames":2048,"fake_wait_ms":2,"credit_frames":480,"credit_interval_ms":10,"pilot":pilot,"steady_seconds":play_seconds*4,"lifecycle_cycles":cycles,"close_cycles":closes}));
    // CPU numerator granularity check: busy work on this process only.
    let before=metrics::sample();let start=Instant::now();let mut previous=before["cpu_100ns"].as_u64().unwrap();let mut min_delta=u64::MAX;
    while start.elapsed()<Duration::from_millis(600){for n in 0..10000{std::hint::black_box((n as f64+0.5).sqrt());}let current=metrics::sample()["cpu_100ns"].as_u64().unwrap();if current>previous{min_delta=min_delta.min(current-previous);previous=current;}}
    emit("cpu_calibration",serde_json::json!({"before":before,"after":metrics::sample(),"wall_ns":start.elapsed().as_nanos() as u64,"minimum_positive_100ns":min_delta,"conservative_quantum_100ns":156250,"delta_uncertainty_100ns":312500,"relative_admission_tolerance":0.10}));
    let sandbox=Sandbox::new("resource-discovery");
    let media=sandbox.paths.root().join("synthetic");fs::create_dir(&media).unwrap();
    synthetic(&media.join("A.wav"),48000*180);synthetic(&media.join("B.wav"),48000*180);
    let original_checksums=[checksum(&media.join("A.wav")),checksum(&media.join("B.wav"))];
    emit("fixtures",serde_json::json!({"root":media,"frames_each":8640000,"bytes_each":34560044}));
    observer_control(idle_seconds);
    let simulation=Arc::new(Simulation::default());simulation.buffer_frames.store(2048,Ordering::Release);
    let app=application(&sandbox,&simulation);
    let view=import(&app,&media,2);let tracks:Vec<_>=view.page.as_ref().unwrap().rows().iter().map(|r|r.id()).collect();drop(view);
    phase(&app,"idle_warmup",if pilot{1}else{3});for n in 0..3{phase(&app,&format!("idle_{n}"),idle_seconds);}
    let playing_pump=pump(simulation.clone());
    activate(&app,tracks[0]);started(&app);
    phase(&app,"playing_warmup",if pilot{1}else{5});for n in 0..4{phase(&app,&format!("playing_{n}"),play_seconds);}
    command(&app,||Command::Pause);released(&app);stop_pump(playing_pump);clear_history(&simulation);
    phase(&app,"paused_warmup",if pilot{1}else{3});for n in 0..3{phase(&app,&format!("paused_{n}"),idle_seconds);}
    emit("lifecycle_start",metrics::sample());
    let lifecycle_pump=pump(simulation.clone());
    for n in 0..cycles{
        activate(&app,tracks[0]);started(&app);
        let generation=seek(&app,480);wait_view(&app,|v|v.playback.as_ref().is_some_and(|p|p.generation>generation&&p.state==DeviceState::Playing&&p.played_position_frames>=480));
        command(&app,||Command::Next);wait_view(&app,|v|v.playing==Some(tracks[1])&&v.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing&&p.played_position_frames>0));
        command(&app,||Command::Stop);released(&app);clear_history(&simulation);
        // Cancel latest replacement intent while source/preparation/output may
        // be pending; Stop's real retirement fence must still complete.
        let hold=simulation.setup_gate.arm();activate(&app,tracks[(n+1)%2]);
        let deadline=Instant::now()+Duration::from_secs(5);while !simulation.setup_gate.reached.load(Ordering::Acquire){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(1));}
        command(&app,||Command::Stop);same_gain_fence(&app);drop(hold);released(&app);clear_history(&simulation);
        if (n+1)%5==0{emit("lifecycle_batch",serde_json::json!({"completed_cycles":n+1,"metrics":metrics::sample(),"state":snapshot(&app)}));}
    }
    stop_pump(lifecycle_pump);phase(&app,"post_lifecycle",if pilot{1}else{3});close(app,&simulation);source_handles_released(&media);emit("closed",metrics::sample());
    let close_pump=pump(simulation.clone());
    for n in 0..closes{
        let app=application(&sandbox,&simulation);wait_view(&app,|v|v.count==2&&v.page.is_some());
        let track=app.snapshot().unwrap().page.as_ref().unwrap().rows()[0].id();activate(&app,track);started(&app);seek(&app,720);
        close(app,&simulation);source_handles_released(&media);emit("close_cycle",serde_json::json!({"cycle":n+1,"metrics":metrics::sample(),"original_join":true,"exclusive_read_source_handles_succeeded":true}));
    }
    stop_pump(close_pump);drop(tracks);drop(simulation);
    let final_checksums=[checksum(&media.join("A.wav")),checksum(&media.join("B.wav"))];assert_eq!(original_checksums,final_checksums);
    emit("input_preservation",serde_json::json!({"original_fnv1a64":original_checksums,"final_fnv1a64":final_checksums,"unchanged":true}));
    emit("final",metrics::sample());
    // Fixtures are read-only throughout every application lifetime; Sandbox
    // owns and removes only the generated installation after all owners join.
}

//! GPL-3.0-only. One finite Ready-state equality experiment, simulated output.
use super::*;
use super::super::publication_equality as eq;
use crate::resource_metrics as metrics;
fn emit(event:&str,v:serde_json::Value){println!("PUBLICATION {}",serde_json::json!({"event":event,"value":v}));}
fn window(app:&Application,phase:usize,label:&str){
    let start=metrics::sample();let begin=Instant::now();eq::PHASE.store(phase,Ordering::Release);
    thread::sleep(Duration::from_secs(10));
    eq::PHASE.store(0,Ordering::Release);
    // Flush a possible in-flight observed store before reading final counters.
    drop(app.shared.snapshot.lock().unwrap());
    emit("window",serde_json::json!({"label":label,"wall_ns":begin.elapsed().as_nanos() as u64,"start":start,"end":metrics::sample(),"comparison":eq::stats(phase)}));
}
#[test]
fn exhaustive_ready_publication_equality_discovery(){
    emit("context",serde_json::json!({"profile":"Release optimized diagnostic cfg(test), LTO off","output":"existing simulated FakeFactory","gain":0.0,"scope":"all effective outgoing ApplicationSnapshot fields, compared with existing shared snapshot; no suppression","idle_seconds":10,"paused_seconds":10,"gain_ack_controls":4}));
    let sandbox=Sandbox::new("publication-equality");let input=sandbox.paths.root().join("generated.wav");wave(&input,"Synthetic equality",48000,2,144000);
    let sim=Arc::new(Simulation::default());sim.buffer_frames.store(2048,Ordering::Release);
    let app=application(&sandbox,&sim);let view=import(&app,&input,1);let track=view.page.as_ref().unwrap().rows()[0].id();drop(view);
    thread::sleep(Duration::from_secs(1));window(&app,1,"stationary_idle");
    eq::PHASE.store(3,Ordering::Release);let gain=app.snapshot().unwrap().gain;
    let mut acknowledgments=Vec::new();
    for _ in 0..4{let sequence=app.try_gain(gain).unwrap();let view=wait_view(&app,|v|v.gain_processed>=sequence);assert_eq!(view.gain.to_bits(),gain.to_bits());acknowledgments.push(sequence);}
    eq::PHASE.store(0,Ordering::Release);drop(app.shared.snapshot.lock().unwrap());
    let s=&eq::STATS[3];assert_eq!(s.different.load(Ordering::Acquire),4);assert_eq!(s.last_nonzero.load(Ordering::Acquire),eq::GAIN_ACK_BIT);
    for i in 0..eq::FIELD_NAMES.len(){let expected=if eq::GAIN_ACK_BIT&(1<<i)!=0{4}else{0};assert_eq!(s.fields[i].load(Ordering::Acquire),expected,"unexpected control field {}",eq::FIELD_NAMES[i]);}
    emit("same_value_ack_control",serde_json::json!({"gain":gain,"acknowledgments":acknowledgments,"comparison":eq::stats(3)}));
    let stamp=app.snapshot().unwrap().page.as_ref().unwrap().stamp();command(&app,||Command::Activate{track,stamp});
    wait_view(&app,|v|v.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing));
    sim.credit.store(480,Ordering::Release);wait_view(&app,|v|v.playback.as_ref().is_some_and(|p|p.played_position_frames>0));
    command(&app,||Command::Pause);same_gain_fence(&app);
    wait_view(&app,|v|v.playback.as_ref().is_some_and(|p|p.state==DeviceState::Paused&&p.worker_completed&&p.output_stop_acknowledged&&p.failure.is_none()));
    thread::sleep(Duration::from_secs(1));window(&app,2,"released_pause");
    app.request_close();let deadline=Instant::now()+Duration::from_secs(10);while !app.is_finished(){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(2));}app.join().unwrap();
    assert_eq!(metrics::THREADS.load(Ordering::Acquire),0);assert_eq!(metrics::POOLS.load(Ordering::Acquire),0);assert_eq!(metrics::DECODERS.load(Ordering::Acquire),0);
    emit("closed",serde_json::json!({"original_join":true,"metrics":metrics::sample()}));
}

// GPL-3.0-only. Actual allocator NULL, original A gate and original Engine paths.
use super::*;
use crate::{pcm, playback, settings};
use crate::playback::{session, typed_transport as t, output_policy as policy};
use crate::owner_oom_support as oom;
use std::{path::PathBuf, sync::{Arc, atomic::Ordering}, time::{Duration, Instant}};
#[path="support/application_live_output.rs"] mod output;
fn decision() -> policy::Decision {
    let tuple=policy::Tuple::new(48000,3,pcm::Encoding::Float32,policy::HeaderForm::Extensible).unwrap();
    policy::shared_decision(policy::EndpointKey{id:"allocator control".into(),generation:1},
        policy::Source{rate:48000,layout:tuple.layout(),native:pcm::NativeSample::F64},
        policy::Preferences::default(),tuple.wire()).unwrap()
}
#[test]
fn renderer_owner_real_allocator_null_abandons_original_rows_and_frees_unescaped_graph() {
    let mut ledger=Runtime::default();let gate=ledger.construction_gate();let decision=decision();
    for epoch in [701,702,703,704,705] {
        let report=construction::control_renderer_owner_null(gate.clone(),
            NonZeroU64::new(epoch).unwrap(),&decision);
        assert_eq!(report.requested_bytes,std::mem::size_of::<t::Renderer>());
        assert_eq!(report.requested_align,std::mem::align_of::<t::Renderer>());
        let tokens=ledger.session_tokens();let token=tokens.iter().flatten().next().unwrap();
        let state=token.report();assert_eq!(state["construction_finished"],"abandoned");
        assert_eq!(state["original_returned"],false);assert_eq!(state["progress_bound"],false);
        assert_eq!(state["releasable"],true);drop(tokens);ledger.reap();
        assert_eq!(ledger.report()["retained_session_count"],0);
        println!("OOM_ROW epoch={epoch} bytes={} align={} refused={} allocations={} frees={} allocated_bytes={} freed_bytes={} live={} abandoned=1 original_returned=0 rows=0",
            report.requested_bytes,report.requested_align,report.refused,report.successful_allocations,
            report.original_frees,report.allocated_bytes,report.freed_bytes,report.live_allocations);
    }
}
fn until<T>(mut f:impl FnMut()->Option<T>)->T {
    let deadline=Instant::now()+Duration::from_secs(15);
    loop{if let Some(v)=f(){return v;}assert!(Instant::now()<deadline,"original owner did not finish");
        std::thread::sleep(Duration::from_millis(1));}
}
struct Fixture {root:PathBuf,path:PathBuf,bytes:Vec<u8>,paths:crate::storage::AppPaths}
impl Fixture {
    fn new()->Self{
        let parent=std::env::current_exe().unwrap().parent().unwrap().join("owner-oom-fixtures");
        std::fs::create_dir_all(&parent).unwrap();let root=parent.join(std::process::id().to_string());
        std::fs::create_dir(&root).unwrap();let executable=root.join("Kouphonic.exe");
        std::fs::write(&executable,b"synthetic installation identity").unwrap();
        let paths=crate::storage::AppPaths::from_executable(&executable).unwrap();
        let path=root.join("synthetic-f64.wav");let frames=4093u32;let mut bytes=Vec::new();
        bytes.extend(b"RIFF");bytes.extend((36+frames*16).to_le_bytes());bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());bytes.extend(3u16.to_le_bytes());bytes.extend(2u16.to_le_bytes());
        bytes.extend(48000u32.to_le_bytes());bytes.extend(768000u32.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());bytes.extend(64u16.to_le_bytes());bytes.extend(b"data");
        bytes.extend((frames*16).to_le_bytes());
        for i in 0..frames*2{bytes.extend((f64::from(i%97)/256.0-0.25).to_le_bytes());}
        std::fs::write(&path,&bytes).unwrap();Self{root,path,bytes,paths}
    }
}
impl Drop for Fixture{fn drop(&mut self){let parent=std::env::current_exe().unwrap().parent().unwrap().join("owner-oom-fixtures");
    assert!(self.root.is_absolute()&&self.root.parent()==Some(parent.as_path()));std::fs::remove_dir_all(&self.root).unwrap();}}
#[test]
fn renderer_owner_oom_original_private_authority_job_closes_and_same_worker_recovers() {
    use crate::worker::{LibraryWorker,LibraryResult};
    use crate::playback::{app_engine,session::engine::Input};
    let f=Fixture::new();let library=LibraryWorker::start(f.paths.clone()).unwrap();
    let probe=oom::JobProbe::attach_to_next_engine(501,1);
    let mut engine=app_engine::start_with_output::<output::Factory>(library.playback_authority(),
        crate::decoder_provider::OptionalRuntime::unavailable("allocator-refusal core File control")).unwrap();
    let mut ledger=Runtime::default();engine.handle().install_construction_gate(ledger.construction_gate()).unwrap();
    library.install_technical_probe(engine.handle().probe()).unwrap();
    let request=library.try_import(&f.path).unwrap();let progress=until(||{let p=library.import_progress();
        (p.request_id==request&&p.finished()&&p.completion_fence).then_some(p)});
    assert_eq!(progress.status,crate::import::ImportStatus::Completed);assert_eq!(progress.committed,1);
    library.try_source(crate::query::TrackId::new(1).unwrap(),31).unwrap();
    let source=until(||match library.try_result(){Some(LibraryResult::Source{request_id:31,source,..})=>source,_=>None});
    let trace=Arc::new(output::Trace::default());trace.buffer_frames.store(512,Ordering::Release);
    let input=|epoch,source_generation|Input{track:source.anchor.id().get()as u64,
        observation:crate::import_source::identify(&source.path).unwrap(),facts:source.technical.as_ref().clone(),
        request:session::Request{stamp:crate::decoder_provider::Stamp{source_generation,session:1,
            output_epoch:epoch,device_generation:epoch,settings_revision:1,track_segment:epoch,
            handoff_ticket:0,decode_generation:source_generation,membership_revision:library.database_generation(),query_revision:1},
            settings:settings::audio::AudioSettings::default(),target:None,gain:0.01,muted:false}};
    let caller=std::thread::current().id();
    let mut first=engine.handle().start(input(501,1),output::Factory{trace:trace.clone(),generation:501},output::signals()).unwrap().port;
    let failed=until(||first.poll_retirement().unwrap());
    assert!(matches!(failed.decoder,Some(session::Fault::Transport(t::Error::Capacity))),"{failed:?}");
    assert!(matches!(failed.output.as_ref().map(|o|&o.primary),Some(session::Fault::Disconnected)),"{failed:?}");
    assert!(failed.source_cleanup.is_none()&&failed.source_retired&&failed.output_released,"{failed:?}");
    assert!(!failed.output_ack&&first.output_owner_joined()&&!first.applied()&&first.take_ready().is_none(),"{failed:?}");
    assert_eq!(failed.submissions.content,0);assert!(failed.reusable(),"{failed:?}");
    let (worker,report)=probe.take_report();assert_ne!(worker,caller);oom::assert_clean(report);
    assert_eq!(report.requested_bytes,std::mem::size_of::<t::Renderer>());
    ledger.reap();assert_eq!(ledger.report()["retained_session_count"],0);
    {let stats=trace.sessions.lock().unwrap();assert_eq!(stats.len(),1);let s=stats[0].lock().unwrap();
        assert!(s.closed);assert_eq!((s.starts,s.submitted,s.consumed),(0,0,0));}
    drop(first);
    let mut next=engine.handle().start(input(502,2),output::Factory{trace:trace.clone(),generation:502},output::signals()).unwrap().port;
    let good=until(||{while next.take_ready().is_some(){}next.poll_retirement().unwrap()});
    assert!(good.reusable()&&good.output.is_none()&&good.source_retired&&good.output_released&&good.output_ack,"{good:?}");
    assert!(matches!(good.decoder,None|Some(session::Fault::Transport(t::Error::Canceled))),"{good:?}");
    assert!(next.output_owner_joined());assert_eq!(good.submissions.content,4093);assert_eq!(good.cursor.source_frame,4093);
    let (epoch,source_generation,next_worker)=probe.last_job();assert_eq!((epoch,source_generation),(502,2));assert_eq!(worker,next_worker);
    drop(next);ledger.reap();assert_eq!(ledger.report()["retained_session_count"],1);
    // A bound published row still requires the original Application return,
    // even after original output join and all Port/progress owners disappeared.
    ledger.output_returned(NonZeroU64::new(999).unwrap());
    assert_eq!(ledger.report()["retained_session_count"],1,"foreign epoch cannot release the original row");
    assert_eq!(good.cursor.identity.unwrap().output_epoch,502);
    ledger.output_returned(NonZeroU64::new(502).unwrap());
    assert_eq!(ledger.report()["retained_session_count"],0);
    library.request_shutdown();assert!(engine.join());library.shutdown().unwrap();
    assert_eq!(std::fs::read(&f.path).unwrap(),f.bytes);
    println!("OOM_ENGINE bytes={} align={} refused={} allocations={} frees={} allocated_bytes={} freed_bytes={} live={} no_ready=1 starts=0 first_output_joined=1 row_zero=1 foreign_return_keeps_row=1 matching_return_reaps_row=1 same_worker=1 recovered_frames=4093 engine_joined=1 library_joined=1 failed={failed:?} recovered={good:?}",
        report.requested_bytes,report.requested_align,report.refused,report.successful_allocations,
        report.original_frees,report.allocated_bytes,report.freed_bytes,report.live_allocations);
}

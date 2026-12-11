//! Staged actual Owner/worker controls; no Slint window or output endpoint.
use super::*;
use crate::import::{
    ImportStatus,
    tests::{ReconciliationBoundary, ReconciliationHold, add, music, tagged_wav},
};

fn actor_barrier(app: &Application) -> ApplicationSnapshot {
    let mut ticket = None;
    wait(|| match app.try_gain(0.2) {
        Ok(value) => {
            ticket = Some(value);
            true
        }
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        other => panic!("actor barrier rejected: {other:?}"),
    });
    let ticket = ticket.unwrap();
    let mut observed = None;
    wait(|| {
        let view = snapshot(app);
        if view.gain_processed == ticket {
            observed = Some(view);
            true
        } else {
            false
        }
    });
    observed.unwrap()
}

#[test]
fn seen_application_records_actual_count_and_query_churn_between_root_boundaries() {
    let sandbox = Sandbox::new("seen-application-churn");
    let root = music(&sandbox);
    for index in 0..65 {
        tagged_wav(
            &root.join(format!("{index:03}.wav")),
            &format!("Title {index:03}"),
        );
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let mut audio_engine = crate::playback::app_engine::start(
        worker.playback_authority(),
        crate::decoder_provider::OptionalRuntime::unavailable("Seen revision unit control"),
    )
    .unwrap();
    worker
        .install_technical_probe(audio_engine.handle().probe())
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    assert!(audio_engine.join());
    worker.shutdown().unwrap();
    let (app, control) = launch(owner(&sandbox));
    let initial = settled(&app, 0, 65);
    let before_counts = control.executions();
    let mut hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterBeginQueued);
    send(&app, || Command::Import(root.clone()));
    let queued = hold.reached();
    assert_ne!(queued.request_id, 0);
    wait(|| snapshot(&app).database_generation == initial.database_generation + 1);
    let at_begin = settled(&app, 0, 65);
    let begin_counts = control.executions();
    assert!(at_begin.query_generation > initial.query_generation);
    hold.advance(ReconciliationBoundary::BeforeCompletion);
    let reached = hold.reached();
    assert_eq!(
        (reached.request_id, reached.unchanged, reached.committed),
        (queued.request_id, 65, 0)
    );
    // A distinct admitted/acknowledged gain-only command establishes an Owner
    // iteration after the scanner fence. No sleep or equal snapshot is a fence.
    let barrier = actor_barrier(&app);
    assert_eq!(barrier.database_generation, at_begin.database_generation);
    let held = settled(&app, 0, 65);
    let held_counts = control.executions();
    assert_eq!(held.query_generation, at_begin.query_generation);
    assert_eq!(held_counts, begin_counts);
    assert!(Arc::ptr_eq(
        held.page.as_ref().unwrap(),
        at_begin.page.as_ref().unwrap()
    ));
    drop(hold);
    wait(|| {
        let view = snapshot(&app);
        view.import.request_id == queued.request_id && view.import.finished()
    });
    actor_barrier(&app);
    let completed = settled(&app, 0, 65);
    assert_eq!(completed.import.status, ImportStatus::Completed);
    assert!(completed.import.completion_fence && completed.import.reconciliation_complete);
    // Begin and terminal maintenance publish revisions. The held Seen
    // batches remain revision-quiet as proven at the original scanner gate.
    assert!(completed.database_generation > held.database_generation);
    assert!(completed.query_generation > held.query_generation);
    let final_counts = control.executions();
    // Every issued Count is bounded by a distinct observed revision.
    assert!((2..=completed.database_generation - initial.database_generation)
        .contains(&(final_counts - before_counts)));
    println!(
        "SEEN_APPLICATION_WORK {}",
        serde_json::json!({
            "schema":5,"keys":65,"seen_batches":3,
            "revision_delta":completed.database_generation-initial.database_generation,
            "count_sql_delta":final_counts-before_counts,
            "count_sql_during_seen":held_counts-begin_counts,
            "query_generation_delta":completed.query_generation-initial.query_generation,
            "query_generation_during_seen":held.query_generation-at_begin.query_generation,
            "limits":"Gated Owner/SQLite behavior; excludes frontend ModelNotify, timing, memory and endpoint work"
        })
    );
    drop((initial, at_begin, held, completed));
    finish(app);
}

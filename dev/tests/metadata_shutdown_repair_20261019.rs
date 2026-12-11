// GPL-3.0-only. Snapshot-only lifecycle boundaries over actual worker/SQLite paths.
use super::*;
use crate::{
    metadata::technical as tech,
    test_support::Sandbox,
    worker::{LibraryWorker, WorkerStatus},
};
use std::sync::{OnceLock, atomic::AtomicU8};

static REPLY_KIND: AtomicU8 = AtomicU8::new(0);
static SQL_FAULT: AtomicU8 = AtomicU8::new(0);
static REPLY_GATE: OnceLock<Arc<crate::playback::device::DeviceTestGate>> = OnceLock::new();
fn gate() -> Arc<crate::playback::device::DeviceTestGate> {
    REPLY_GATE.get_or_init(Arc::default).clone()
}
pub(super) fn before_reply(reply: &ImportReply) {
    let kind = REPLY_KIND.load(Ordering::Acquire);
    let matches = match (&reply.result, kind) {
        (Ok(Reply::Done(1)), 1) | (Ok(Reply::Done(0)), 2) => true,
        _ => false,
    };
    if matches
        && REPLY_KIND
            .compare_exchange(kind, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        gate().pass();
    }
}
pub(super) fn before_execute(db: &Database, command: &ImportCommand) {
    let fault = SQL_FAULT.load(Ordering::Acquire);
    if fault == 1 && matches!(command.action, Action::RefreshCommit { .. }) {
        SQL_FAULT.store(0, Ordering::Release);
        db.shutdown_repair_connection().execute_batch("CREATE TEMP TRIGGER shutdown_abort_commit BEFORE UPDATE ON track_metadata BEGIN SELECT RAISE(ABORT,'shutdown control commit failure'); END").unwrap();
    } else if matches!(command.action, Action::RefreshFinish(_)) {
        if fault == 2 {
            SQL_FAULT.store(0, Ordering::Release);
            db.shutdown_repair_connection().execute_batch("CREATE TEMP TRIGGER shutdown_abort_summary BEFORE UPDATE ON metadata_job BEGIN SELECT RAISE(ABORT,'shutdown control summary failure'); END").unwrap();
        } else if fault == 3 {
            SQL_FAULT.store(0, Ordering::Release);
            db.refuse_runtime_cleanup(true);
        }
    }
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(
            std::time::Instant::now() < deadline,
            "lifecycle boundary timed out"
        );
        thread::yield_now();
    }
}
struct RealProbe;
impl tech::Probe for RealProbe {
    fn probe(&self, s: &IdentifiedSource, c: &AtomicBool) -> Result<tech::Facts, tech::ProbeError> {
        if c.load(Ordering::Acquire) {
            return Err(tech::ProbeError::Canceled);
        }
        let inspected = crate::decoder_provider::inspect(s.clone(), Default::default())
            .map_err(|_| tech::ProbeError::Backend)?;
        tech::Facts::from_symphonia(s, inspected.technical().ok_or(tech::ProbeError::Backend)?)
    }
}
fn setup(label: &str) -> (Sandbox, LibraryWorker, PathBuf) {
    REPLY_KIND.store(0, Ordering::Release);
    SQL_FAULT.store(0, Ordering::Release);
    let s = Sandbox::new(label);
    let music = s.paths.root().join("music");
    std::fs::create_dir(&music).unwrap();
    for n in 0..2 {
        tests::tagged_wav(&music.join(format!("{n}.wav")), "Original");
    }
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(RealProbe)).unwrap();
    let mapping = metadata::text::Mapping::new(
        1,
        vec![
            metadata::text::Selector::new(metadata::text::Family::RiffInfo, "INAM", None).unwrap(),
        ],
    )
    .unwrap();
    let id = w.try_import_with_mapping(&music, mapping).unwrap();
    wait(|| w.import_progress().request_id == id && w.import_progress().retired);
    assert_eq!(
        (w.import_progress().committed, w.import_progress().errors),
        (2, 0)
    );
    (s, w, music)
}
fn refresh(w: &LibraryWorker) -> u64 {
    w.try_refresh_metadata(metadata::text::Mapping::new(2, vec![]).unwrap())
        .unwrap()
}
fn retire(w: &LibraryWorker, id: u64) -> ImportProgress {
    wait(|| {
        let p = w.metadata_refresh_progress();
        p.request_id == id && p.retired
    });
    w.metadata_refresh_progress()
}
fn persisted(s: &Sandbox, status: u8, processed: u64, committed: u64, mappings: [u64; 2]) {
    let db = Database::open(s.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!(
        (
            summary.status,
            summary.target,
            summary.processed,
            summary.committed
        ),
        (status, 2, processed, committed)
    );
    for (index, mapping) in mappings.into_iter().enumerate() {
        let detail = db
            .metadata_details(
                crate::query::TrackId::new(index as i64 + 1).unwrap(),
                0,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(detail.applied_mapping_revision, Some(mapping));
        let title = detail
            .values
            .iter()
            .find(|v| v.field == metadata::text::FieldId::Title);
        assert_eq!(title.unwrap().value.text, "Original");
        let artist = detail
            .values
            .iter()
            .find(|v| v.field == metadata::text::FieldId::Artist);
        if mapping == 1 {
            assert_eq!(artist.unwrap().value.text, "Original");
        } else {
            assert!(artist.is_none());
        }
    }
    assert_eq!(
        db.shutdown_repair_connection()
            .query_row("SELECT count(*) FROM source_memberships", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        2
    );
    db.close().unwrap();
}
fn join(w: &mut LibraryWorker) {
    w.request_shutdown();
    w.finish_shutdown().unwrap();
    assert_eq!(w.metrics().open_files, 0);
    assert_eq!(w.metrics().factory_filenames, 0);
}
#[test]
fn shutdown_repair_commit_to_reply_cancel_and_normal_stop() {
    for shutdown in [false, true] {
        let (s, mut w, music) = setup("shutdown-commit-reply");
        let before: Vec<_> = (0..2)
            .map(|n| std::fs::read(music.join(format!("{n}.wav"))).unwrap())
            .collect();
        let g = gate();
        let held = g.arm();
        REPLY_KIND.store(1, Ordering::Release);
        let id = refresh(&w);
        wait(|| g.reached.load(Ordering::Acquire));
        assert_eq!(
            (
                w.metadata_refresh_progress().processed,
                w.metadata_refresh_progress().committed
            ),
            (0, 0)
        );
        if shutdown {
            w.request_shutdown();
            wait(|| w.metadata_refresh_progress().retired);
        } else {
            assert!(w.cancel_metadata_refresh(id));
            assert!(!w.metadata_refresh_progress().retired);
        }
        drop(held);
        let terminal = retire(&w, id);
        join(&mut w);
        let count = if shutdown { 0 } else { 1 };
        persisted(&s, if shutdown { 4 } else { 2 }, 1, 1, [2, 1]);
        assert_eq!(
            (
                terminal.status,
                terminal.processed,
                terminal.committed,
                terminal.errors,
                terminal.last_issue
            ),
            (ImportStatus::Cancelled, count, count, 0, ImportIssue::None)
        );
        for (n, bytes) in before.into_iter().enumerate() {
            assert_eq!(
                std::fs::read(music.join(format!("{n}.wav"))).unwrap(),
                bytes
            );
        }
        println!(
            "COMMIT_REPLY shutdown={shutdown} live={terminal:?}; durable processed=1 committed=1 mappings=2,1; original owners joined"
        );
    }
}
#[test]
fn shutdown_repair_final_summary_acknowledgment_and_completed_work() {
    for committed_summary in [false, true] {
        let (s, mut w, _) = setup("shutdown-summary-ack");
        let (_, c) = w.import_test_owners();
        let g = if committed_summary {
            gate()
        } else {
            c.result_gate.clone()
        };
        let held = g.arm();
        if committed_summary {
            REPLY_KIND.store(2, Ordering::Release);
        }
        let id = refresh(&w);
        wait(|| g.reached.load(Ordering::Acquire));
        assert_eq!(
            (
                w.metadata_refresh_progress().processed,
                w.metadata_refresh_progress().committed
            ),
            (2, 2)
        );
        w.request_shutdown();
        drop(held);
        let terminal = retire(&w, id);
        join(&mut w);
        persisted(&s, if committed_summary { 1 } else { 4 }, 2, 2, [2, 2]);
        assert_eq!(
            (
                terminal.status,
                terminal.processed,
                terminal.committed,
                terminal.errors,
                terminal.last_issue
            ),
            (ImportStatus::Completed, 2, 2, 0, ImportIssue::None)
        );
        println!(
            "SUMMARY_ACK durable_summary_committed={committed_summary} acknowledged track commits=2 terminal={terminal:?}"
        );
    }
}
#[test]
fn shutdown_repair_actual_sql_errors_are_not_cancellation_or_success() {
    for disposition in 0..3 {
        let (s, mut w, _) = setup("shutdown-real-sql-error");
        let (_, c) = w.import_test_owners();
        SQL_FAULT.store(if disposition == 0 { 1 } else { 2 }, Ordering::Release);
        let held = if disposition == 0 {
            Some(c.result_gate.arm())
        } else {
            None
        };
        let g = gate();
        let reply_hold = if disposition == 2 {
            REPLY_KIND.store(1, Ordering::Release);
            Some(g.arm())
        } else {
            None
        };
        let id = refresh(&w);
        if disposition == 0 {
            wait(|| c.result_gate.reached.load(Ordering::Acquire));
            assert_eq!(
                *c.scan_sql_error.lock().unwrap(),
                Some(rusqlite::ErrorCode::ConstraintViolation)
            );
            assert!(w.cancel_metadata_refresh(id));
            drop(held);
        } else if disposition == 2 {
            wait(|| g.reached.load(Ordering::Acquire));
            assert!(w.cancel_metadata_refresh(id));
            drop(reply_hold);
        }
        let terminal = retire(&w, id);
        assert_eq!(w.status(), WorkerStatus::Running);
        join(&mut w);
        let expected = match disposition {
            0 => (3, 0, 0, [1, 1]),
            1 => (4, 2, 2, [2, 2]),
            _ => (4, 1, 1, [2, 1]),
        };
        persisted(&s, expected.0, expected.1, expected.2, expected.3);
        assert_eq!(
            (terminal.status, terminal.last_issue),
            (ImportStatus::Failed, ImportIssue::Database)
        );
        assert!(terminal.errors >= 1);
        assert_eq!(
            (terminal.processed, terminal.committed),
            (expected.1, expected.2)
        );
        println!(
            "REAL_SQL disposition={disposition}: {terminal:?}; durable prefix retained, SQL error remains Failed"
        );
    }
}
#[test]
fn shutdown_repair_cleanup_and_fatal_worker_errors_keep_terminal_authority() {
    for cleanup in [false, true] {
        let (s, mut w, _) = setup("shutdown-fatal-error");
        let (_, c) = w.import_test_owners();
        let held = if cleanup {
            SQL_FAULT.store(3, Ordering::Release);
            None
        } else {
            Some(c.result_gate.arm())
        };
        let id = refresh(&w);
        if !cleanup {
            wait(|| c.result_gate.reached.load(Ordering::Acquire));
            w.inject_fault(4);
            wait(|| w.status() == WorkerStatus::Failed);
            drop(held);
        }
        let terminal = retire(&w, id);
        assert_eq!(
            (terminal.status, terminal.last_issue),
            (ImportStatus::Failed, ImportIssue::Database)
        );
        assert!(terminal.errors >= 1);
        assert_eq!((terminal.processed, terminal.committed), (2, 2));
        let notification = w.try_terminal().unwrap();
        assert!(notification.contains(if cleanup {
            "transaction cleanup failed"
        } else {
            "schema"
        }));
        w.request_shutdown();
        let joined = w.finish_shutdown();
        if cleanup {
            assert!(matches!(joined, Err(LibraryError::RuntimeCleanup { .. })));
        } else {
            assert!(matches!(joined, Err(LibraryError::InvalidSchema)));
        }
        assert_eq!(w.metrics().open_files, 0);
        persisted(&s, 4, 2, 2, [2, 2]);
        println!(
            "FATAL cleanup={cleanup}: {terminal:?}; actual fatal notification and original join failure retained"
        );
    }
}
#[test]
fn shutdown_repair_occupied_results_do_not_block_terminal_retirement() {
    for shutdown in [false, true] {
        let (s, mut w, _) = setup("shutdown-occupied-results");
        let token = w
            .select_query(crate::query::Query::new("", crate::query::Direction::Ascending).unwrap())
            .unwrap();
        let before = w.metrics().completed_requests;
        for n in 0..5 {
            w.try_count(&token).unwrap();
            wait(|| w.metrics().completed_requests >= before + n + 1);
        }
        wait(|| w.metrics().waiting_for_result);
        w.try_metadata_refresh_summary(801).unwrap();
        wait(|| crate::worker::metadata::shutdown_repair_details_ready(&w));
        let g = gate();
        let held = g.arm();
        REPLY_KIND.store(1, Ordering::Release);
        let id = refresh(&w);
        wait(|| g.reached.load(Ordering::Acquire));
        if shutdown {
            w.request_shutdown();
            wait(|| w.metadata_refresh_progress().retired);
        } else {
            assert!(w.cancel_metadata_refresh(id));
        }
        drop(held);
        let terminal = retire(&w, id);
        join(&mut w);
        assert_eq!(
            (terminal.status, terminal.errors, terminal.last_issue),
            (ImportStatus::Cancelled, 0, ImportIssue::None)
        );
        assert_eq!(
            (terminal.processed, terminal.committed),
            if shutdown { (0, 0) } else { (1, 1) }
        );
        persisted(&s, if shutdown { 4 } else { 2 }, 1, 1, [2, 1]);
        println!(
            "OCCUPIED_RESULTS shutdown={shutdown}: four ordinary results + pending result + occupied dedicated summary; retirement and original joins complete"
        );
    }
}

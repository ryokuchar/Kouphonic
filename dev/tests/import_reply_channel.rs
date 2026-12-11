//! Scan-local reply ownership controls. Staged only; no timing/performance claim.
use super::*;

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "reply ownership fence timed out");
        thread::yield_now();
    }
}

// Failure/unwind seals the actual worker before joining this test-owned caller.
// No thread can be detached or stranded by an assertion before a fake reply.
struct ScanOwner {
    owner: Option<JoinHandle<(Result<(), LibraryError>, ImportProgress)>>,
    worker: Arc<Control>,
}
impl ScanOwner {
    fn start(
        path: PathBuf,
        id: u64,
        commands: SyncSender<ImportCommand>,
        worker: Arc<Control>,
        control: Arc<ImportControl>,
    ) -> Self {
        let caller_worker = worker.clone();
        let owner = thread::spawn(move || {
            let client = Client::new(commands, caller_worker, control);
            let mut progress = ImportProgress {
                request_id: id,
                status: ImportStatus::Scanning,
                ..Default::default()
            };
            let result = scan(
                &path,
                None,
                &metadata::text::Mapping::defaults(1).unwrap().into(),
                &client,
                &mut progress,
            );
            drop(client);
            (result, progress)
        });
        Self {
            owner: Some(owner),
            worker,
        }
    }
    fn finished(&self) -> bool {
        self.owner.as_ref().unwrap().is_finished()
    }
    fn join(mut self) -> (Result<(), LibraryError>, ImportProgress) {
        until(|| self.finished());
        self.owner.take().unwrap().join().unwrap()
    }
}
impl Drop for ScanOwner {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.take() {
            self.worker.terminate(&LibraryError::Closed);
            let _ = owner.join();
        }
    }
}

fn command(commands: &Receiver<ImportCommand>) -> ImportCommand {
    commands
        .recv_timeout(Duration::from_secs(10))
        .expect("the original caller must admit its next serial command")
}

fn deliver(message: ImportCommand, result: Result<Reply, LibraryError>) {
    // Use the real nonblocking delivery and revision-before-response operation.
    let published = AtomicU64::new(0);
    ImportReply {
        reply: message.reply,
        result,
        revision_required: true,
    }
    .deliver(&published, 17);
    assert_eq!(published.load(Ordering::Acquire), 17);
}

#[test]
fn reply_channel_real_unchanged_scan_constructs_one_pair_for_all_serial_calls() {
    let sandbox = Sandbox::new("reply-count-import");
    let root = music(&sandbox);
    for index in 0..1000 {
        wav(&root.join(format!("generated-{index:04}.wav")));
    }
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let (_, control) = worker.import_test_owners();
    let before = control.rpc_counts();
    let first = add(&worker, &root);
    until(|| !control.busy_for_test());
    let seeded = control.rpc_counts();
    assert_eq!(
        (first.status, first.committed, first.errors),
        (ImportStatus::Completed, 1000, 0)
    );
    assert_eq!(seeded.0 - before.0, 1);
    let repeated = add(&worker, &root);
    until(|| !control.busy_for_test());
    let after = control.rpc_counts();
    assert_eq!(repeated.status, ImportStatus::Completed);
    assert_eq!(
        (
            repeated.discovered,
            repeated.unchanged,
            repeated.parsed,
            repeated.committed,
            repeated.errors
        ),
        (1000, 1000, 0, 0, 0)
    );
    assert!(repeated.completion_fence && repeated.reconciliation_complete);
    assert_eq!(count(&worker), 1000);
    // Count actual admitted calls, not elapsed time or coalesced progress polls.
    let calls = after.1 - seeded.1;
    let channels = after.0 - seeded.0;
    // One successful scan also captures the thumbnail scope before retirement.
    let baseline_constructions = 1000 + 1000_u64.div_ceil(MAX_IMPORT_ROWS as u64) + 5 + 1;
    assert_eq!(baseline_constructions, 1038);
    assert_eq!((calls, channels), (baseline_constructions, 1));
    println!(
        "REPLY_CHANNEL_WORK unchanged_files=1000 admitted_calls={calls} legacy_source_derived_constructions={baseline_constructions} candidate_observed_constructions={channels}"
    );
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}

#[test]
fn reply_channel_cancel_error_and_mismatch_retire_before_a_new_scan_can_receive() {
    let sandbox = Sandbox::new("reply-cancel-error");
    let path = sandbox.paths.root().join("generated.wav");
    wav(&path);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (owner, control) = worker.import_test_owners();
    // 0: user cancellation; 1: error reply; 2: wrong Check response type.
    for mode in 0..3 {
        let before = control.rpc_counts();
        let id = control.begin().unwrap();
        let (commands, pending) = mpsc::sync_channel(1);
        let scan = ScanOwner::start(path.clone(), id, commands, owner.clone(), control.clone());
        let message = command(&pending);
        assert!(matches!(&message.action, Action::Begin { .. }));
        let old_sender = message.reply.clone();
        if mode == 0 {
            control.cancel();
            let waits = control.rpc_counts().2;
            until(|| control.rpc_counts().2 > waits);
            assert!(
                !scan.finished(),
                "cancel must still wait for the owned reply"
            );
        }
        deliver(
            message,
            match mode {
                0 => Err(LibraryError::ImportCancelled),
                1 => Err(LibraryError::Sql(rusqlite::Error::InvalidQuery)),
                _ => Ok(Reply::Done(999)),
            },
        );
        let (result, _) = scan.join();
        match mode {
            0 => assert!(matches!(result, Err(LibraryError::ImportCancelled))),
            1 => assert!(matches!(
                result,
                Err(LibraryError::Sql(rusqlite::Error::InvalidQuery))
            )),
            _ => assert!(matches!(result, Err(LibraryError::InvalidImport))),
        }
        assert!(
            pending.try_recv().is_err(),
            "no second RPC follows this terminal scan outcome"
        );
        control.abandon();
        let next_id = control.begin().unwrap();
        assert!(next_id > id);
        let (commands, pending) = mpsc::sync_channel(1);
        let next = ScanOwner::start(
            path.clone(),
            next_id,
            commands,
            owner.clone(),
            control.clone(),
        );
        let message = command(&pending);
        // The new scan is already waiting. Even a deliberately duplicated old
        // response has a disconnected old receiver, not the current receiver.
        assert!(matches!(
            old_sender.try_send(Ok(Reply::Done(777))),
            Err(TrySendError::Disconnected(_))
        ));
        assert!(matches!(&message.action, Action::Begin { .. }));
        let scan_token = RootScan {
            id: 1,
            generation: 17,
        };
        deliver(message, Ok(Reply::Root(scan_token)));
        let message = command(&pending);
        let (key, path_bytes) = match &message.action {
            Action::Check { key, path, .. } => (key.clone(), path.clone()),
            _ => panic!("new scan's own Check must be first"),
        };
        deliver(
            message,
            Ok(Reply::Unchanged {
                unchanged: true,
                key: key.clone(),
                path: path_bytes,
            }),
        );
        let message = command(&pending);
        assert!(
            matches!(&message.action, Action::SeenPaths { paths, scan: Some(_) } if paths.len()==1 && paths[0].0==key)
        );
        deliver(message, Ok(Reply::Done(1)));
        for _ in 0..2 {
            let message = command(&pending);
            assert!(matches!(
                message.action,
                Action::Complete(_) | Action::Finalize(_)
            ));
            deliver(message, Ok(Reply::Done(0)));
        }
        let (result, progress) = next.join();
        result.unwrap();
        assert_eq!(progress.request_id, next_id);
        assert_eq!(progress.status, ImportStatus::Completed);
        assert_eq!((progress.unchanged, progress.errors), (1, 0));
        assert!(pending.try_recv().is_err());
        control.abandon();
        let after = control.rpc_counts();
        assert_eq!((after.0 - before.0, after.1 - before.1), (2, 6));
    }
    worker.shutdown().unwrap();
}

#[test]
fn reply_channel_owner_failure_and_disconnect_preserve_original_joins_without_a_reply() {
    let sandbox = Sandbox::new("reply-owner-failure");
    let path = sandbox.paths.root().join("generated.wav");
    wav(&path);
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (owner, control) = worker.import_test_owners();
    // A disconnected command receiver refuses before any RPC is admitted.
    let (commands, pending) = mpsc::sync_channel(1);
    drop(pending);
    let client = Client::new(commands, owner.clone(), control.clone());
    let before = control.rpc_counts();
    assert!(matches!(
        client.call(Action::Complete(RootScan {
            id: 1,
            generation: 1
        })),
        Err(LibraryError::Closed)
    ));
    assert_eq!(control.rpc_counts().1, before.1);
    drop(client);
    // Hold the admitted response sender, exactly the case where the retained
    // Client sender prevents RecvTimeoutError::Disconnected from waking it.
    let id = control.begin().unwrap();
    let (commands, pending) = mpsc::sync_channel(1);
    let scan = ScanOwner::start(path, id, commands, owner.clone(), control.clone());
    let message = command(&pending);
    let late = message.reply.clone();
    let waits = control.rpc_counts().2;
    until(|| control.rpc_counts().2 > waits);
    worker.inject_fault(4); // Actual library run-loop failure publishes stop.
    until(|| owner.stopping());
    let (result, _) = scan.join();
    assert!(matches!(result, Err(LibraryError::Closed)));
    assert_eq!(worker.status(), crate::worker::WorkerStatus::Failed);
    // Stop precedes worker_failed's progress publication. A caller's exit is
    // not itself an acknowledgment that this separate publication completed.
    until(|| control.progress().status == ImportStatus::Failed && !control.busy_for_test());
    let failed = control.progress();
    assert_eq!(
        (failed.request_id, failed.status),
        (id, ImportStatus::Failed)
    );
    assert!(!control.busy_for_test());
    assert!(matches!(
        late.try_send(Ok(Reply::Done(5))),
        Err(TrySendError::Disconnected(_))
    ));
    drop(message);
    drop(pending);
    until(|| worker.shutdown_ready());
    assert!(worker.finish_shutdown().is_err());
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}

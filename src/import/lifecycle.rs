//! Serial metadata-owner startup and ordered durable retirement.
use super::*;

pub(crate) fn start(
    jobs: Receiver<ImportJob>,
    commands: SyncSender<ImportCommand>,
    worker: Arc<Control>,
    control: Arc<ImportControl>,
) -> std::io::Result<JoinHandle<()>> {
    super::start_with_probe(
        jobs,
        commands,
        worker,
        control,
        Arc::new(metadata::technical::Unattached),
    )
}

/// The application supplies a bounded client to its serial provider owner.
/// Installation precedes scanner startup; each job captures its immutable client.
pub(crate) fn start_with_probe(
    jobs: Receiver<ImportJob>,
    commands: SyncSender<ImportCommand>,
    worker: Arc<Control>,
    control: Arc<ImportControl>,
    probe: Arc<dyn metadata::technical::Probe>,
) -> std::io::Result<JoinHandle<()>> {
    control
        .install_probe(probe)
        .map_err(|_| std::io::Error::other("Technical probe installation is busy"))?;
    thread::Builder::new()
        .name("kouphonic-metadata".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                while !worker.stopping() {
                    #[cfg(test)]
                    control.idle_gate.pass();
                    #[cfg(test)]
                    control.idle_receives.fetch_add(1, Ordering::Release);
                    // Shutdown explicitly wakes this bounded mailbox. A queued
                    // selection itself supplies the wake if the mailbox is full.
                    match jobs.recv() {
                        Ok(
                            job @ (ImportJob::Scan(_)
                            | ImportJob::Refresh { .. }
                            | ImportJob::Maintenance { .. }),
                        ) => {
                            let (id, mapping_revision, is_refresh) = match &job {
                                ImportJob::Scan(s) => (s.id, s.mapping.revision(), false),
                                ImportJob::Refresh { id, mapping, .. } => {
                                    (*id, mapping.revision(), true)
                                }
                                ImportJob::Maintenance { id, mapping_revision, .. } => {
                                    (*id, *mapping_revision, true)
                                }
                                _ => unreachable!(),
                            };
                            #[cfg(test)]
                            control.received_jobs.fetch_add(1, Ordering::Release);
                            if worker.stopping() {
                                break;
                            }
                            let mut progress = ImportProgress {
                                request_id: id,
                                mapping_revision,
                                metadata_refresh: is_refresh,
                                status: ImportStatus::Scanning,
                                ..Default::default()
                            };
                            control.publish(progress);
                            #[cfg(test)]
                            if control.panic_next_scan.swap(false, Ordering::AcqRel) {
                                panic!("injected metadata scanner panic");
                            }
                            // This scan alone owns the reply receiver. Every RPC
                            // finishes before the next one; a retired scan's
                            // sender can never reach a subsequent scan.
                            let mut client = Client::new(
                                commands.clone(),
                                Arc::clone(&worker),
                                Arc::clone(&control),
                            );
                            client.probe = control
                                .probe
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clone();
                            let result = match &job {
                                ImportJob::Scan(selection) => scan(
                                    &selection.path,
                                    selection.kind,
                                    &selection.mapping,
                                    &client,
                                    &mut progress,
                                ),
                                ImportJob::Refresh { mapping, watch, .. } => {
                                    refresh_metadata(mapping, *watch, &client, &mut progress)
                                }
                                ImportJob::Maintenance { intent, watch, .. } => {
                                    maintenance::run(*intent, *watch, &client, &mut progress)
                                }
                                _ => unreachable!(),
                            };
                            // Reading has returned. Retire the queued mapping
                            // and selected path before final SQL/status waits;
                            // reply retirement and shared admission stay below.
                            drop(job);
                            #[cfg(test)]
                            {
                                *control.scan_sql_error.lock().unwrap() = match &result {
                                    Err(LibraryError::Sql(error)) => error.sqlite_error_code(),
                                    _ => None,
                                };
                                control.result_gate.pass();
                            }
                            retire_job(client, progress, result, &worker, &control);
                        }
                        Ok(ImportJob::Shutdown) | Err(_) => break,
                    }
                }
                if worker.stopping() {
                    // A queued selection can lose the race to the loop's stop
                    // check without entering scan. Retire that request as well;
                    // actual completed/failed outcomes continue to win.
                    let mut progress = control.progress();
                    if progress.request_id != 0 && !progress.finished() {
                        progress.status = if progress.completion_fence {
                            ImportStatus::ReconciliationCancelled
                        } else {
                            ImportStatus::Cancelled
                        };
                        progress.retired = true;
                        control.publish(progress);
                        control.abandon();
                        worker.notify();
                    }
                }
                #[cfg(test)]
                worker.importer_exit_barrier();
            }));
            if outcome.is_err() {
                // The scanner shares the library's admission/lifetime boundary.
                // Retire its active request and stop the database owner rather
                // than leaving an unfinished import behind a dead job receiver.
                worker.terminate(&LibraryError::WorkerPanicked);
                let mut progress = control.progress();
                progress.retired = true;
                control.publish(progress);
            }
        })
}

/// Finalize durable status, retire the original reply receiver, then release
/// admission before request-fenced terminal publication. Never use a Drop guard
/// to collapse this ordering with panic/owner-stop handling.
fn retire_job(
    client: Client,
    mut progress: ImportProgress,
    result: Result<(), LibraryError>,
    worker: &Control,
    control: &ImportControl,
) {
    match result {
        Ok(()) => (),
        Err(LibraryError::ImportCancelled) => {
            progress.status = if progress.completion_fence {
                ImportStatus::ReconciliationCancelled
            } else {
                ImportStatus::Cancelled
            }
        }
        Err(LibraryError::Closed) if worker.stopping() => {
            progress.status = if progress.completion_fence {
                ImportStatus::ReconciliationCancelled
            } else {
                ImportStatus::Cancelled
            };
        }
        Err(LibraryError::Sql(error))
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
                && control.cancelled_for_sql() =>
        {
            progress.status = if progress.completion_fence {
                ImportStatus::ReconciliationCancelled
            } else {
                ImportStatus::Cancelled
            }
        }
        Err(_) => {
            progress.status = ImportStatus::Failed;
            progress.errors += 1;
            progress.last_issue = ImportIssue::Database;
        }
    }
    if let Some(scan) = client.active_scan.get() {
        let status = match progress.status {
            ImportStatus::Completed => 1,
            ImportStatus::Cancelled | ImportStatus::ReconciliationCancelled => 3,
            ImportStatus::Failed => 4,
            _ if client.offline.get() => 5,
            _ => 2,
        };
        if let Err(error) = client.finish_source(scan, status)
            && !(matches!(error, LibraryError::Closed) && worker.stopping())
        {
            progress.status = ImportStatus::Failed;
            progress.errors += 1;
            progress.last_issue = ImportIssue::Database;
            if matches!(error, LibraryError::RuntimeCleanup { .. }) {
                worker.terminate(&error);
            }
        }
    }
    if client.refresh_started.get()
        && let Err(error) = client.finish_refresh(progress)
        // A requested stop can retire this client before
        // the summary reply. Keep acknowledged counters;
        // startup owns Interrupted durable-prefix state.
        // Fatal owner failures remain request-sticky.
        && !(matches!(error, LibraryError::Closed) && worker.stopping())
    {
        progress.status = ImportStatus::Failed;
        progress.errors += 1;
        progress.last_issue = ImportIssue::Database;
        if matches!(error, LibraryError::RuntimeCleanup { .. }) {
            worker.terminate(&error);
        }
    }
    if let Some(operation) = client.maintenance_operation.get()
        && let Err(error) = client.call(protocol::Action::MaintenanceFinish {
            operation,
            cancelled: matches!(
                progress.status,
                ImportStatus::Cancelled | ImportStatus::ReconciliationCancelled
            ),
        })
    {
        if matches!(error, LibraryError::RuntimeCleanup { .. }) {
            worker.terminate(&error);
        }
        progress.status = ImportStatus::Failed;
    }
    // Capture authority on the original retirement path, not a lossy progress
    // snapshot. The original SQL receipt is consumed before releasing admission.
    let thumbnail_scope = if !progress.metadata_refresh
        && !matches!(progress.status, ImportStatus::Cancelled | ImportStatus::ReconciliationCancelled)
        && !worker.stopping()
        && !control.cancelled_for_sql() {
        match client.active_scan.get() {
            Some(scan) => match client.call(protocol::Action::ThumbnailScope(scan)) {
                Ok(protocol::Reply::ThumbnailScope(scope)) => scope,
                Err(LibraryError::ImportCancelled) => None,
                Err(LibraryError::Closed) if worker.stopping() => None,
                _ => { progress.status = ImportStatus::Failed; progress.errors += 1;
                    progress.last_issue = ImportIssue::Database; None }
            },
            None => None,
        }
    } else { None };
    drop(client);
    if let Some(scope) = thumbnail_scope { control.thumbnail_fill.retired_add(progress.request_id, scope); }
    progress.retired = true;
    // The scan-local Client is gone. Release admission
    // before terminal visibility; an old publication is
    // request-fenced if a new scan begins in between.
    control.abandon();
    #[cfg(test)]
    control.terminal_before_gate.pass();
    let failure: Option<Arc<str>> = if progress.metadata_refresh
        && (progress.errors > 0 || progress.status == ImportStatus::Failed)
    {
        Some(
            format!(
                "Library read {} incomplete: {} errors; {:?}. Retry remaining work.",
                progress.request_id, progress.errors, progress.last_issue
            )
            .into(),
        )
    } else {
        None
    };
    if let Some(error) = &failure {
        let mut original = control
            .maintenance_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if original
            .as_ref()
            .is_none_or(|(request, _)| *request < progress.request_id)
        {
            *original = Some((progress.request_id, error.clone()));
        }
    }
    {
        let mut view = control
            .maintenance
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if control.maintenance_request.load(Ordering::Acquire) == progress.request_id
            && view.active_id == Some(progress.request_id)
        {
            view.retired = true;
            if progress.metadata_refresh
                && (progress.errors > 0 || progress.status == ImportStatus::Failed)
            {
                view.error = failure;
            }
        }
    }
    control.publish(progress);
    #[cfg(test)]
    control.terminal_after_gate.pass();
    worker.notify();
}

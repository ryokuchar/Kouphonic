//! Composite registration reconciliation followed by deduplicated field reads.
use super::*;
use crate::application::library_maintenance::LibraryReadIntent;
use protocol::{Action, Reply};
pub(super) fn run(
    intent: LibraryReadIntent,
    watch: Option<crate::query::TrackId>,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    let Reply::Maintenance(captured) = client.call(Action::MaintenanceBegin(intent))? else {
        return Err(LibraryError::InvalidImport);
    };
    client
        .maintenance_operation
        .set(Some(captured.operation_id));
    client.defer_fields.set(true);
    client.maintenance_force.set(captured.force);
    client.maintenance_fields.set(captured.fields.into())
        .map_err(|_| LibraryError::InvalidImport)?;
    let mapping = ReadMapping::Fields(Arc::new(captured.registry));
    let mut after = 0;
    loop {
        client.check()?;
        let Reply::MaintenanceRoot(root) = client.call(Action::MaintenanceRoot {
            operation: captured.operation_id,
            after,
        })?
        else {
            return Err(LibraryError::InvalidImport);
        };
        let Some((id, kind, path)) = root else { break };
        after = id;
        let mut root_progress = ImportProgress {
            request_id: progress.request_id,
            mapping_revision: progress.mapping_revision,
            metadata_refresh: true,
            status: ImportStatus::Scanning,
            ..Default::default()
        };
        // Failure is recoverable per root; SQL/cleanup/cancel errors still retire
        // the original composite job. An incomplete root never publishes absence.
        let result = scan(
            &import_source::decode_path(&path)?,
            Some(kind),
            &mapping,
            client,
            &mut root_progress,
        );
        // A stopped root still owns its completed error observations and its
        // original completion fence. Merge them before propagating cancellation
        // or SQL failure; neither retirement nor retry may erase that prefix.
        if root_progress.errors > 0 {
            progress.last_issue = root_progress.last_issue;
        }
        progress.errors += root_progress.errors;
        progress.marked_missing += root_progress.marked_missing;
        if result.is_err() || client.deferred.get().is_some() {
            progress.status = root_progress.status;
            progress.probe_stop_reason = root_progress.probe_stop_reason;
            progress.completion_fence = root_progress.completion_fence;
            progress.reconciliation_complete = root_progress.reconciliation_complete;
        }
        result?;
        if let Some(scan) = client.active_scan.take() {
            client.finish_source(
                scan,
                if root_progress.reconciliation_complete {
                    1
                } else if client.offline.get() {
                    5
                } else {
                    2
                },
            )?;
        }
        if client.deferred.get().is_some() {
            return Ok(());
        }
        client.offline.set(false);
    }
    client.defer_fields.set(false);
    let Reply::Maintenance(_) = client.call(Action::MaintenanceScope(captured.operation_id))?
    else {
        return Err(LibraryError::InvalidImport);
    };
    refresh_metadata(&mapping, watch, client, progress)
}

#[cfg(test)]
#[path = "../../dev/tests/settings_library_maintenance.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/import_retry_retirement.rs"]
mod retry_retirement_tests;

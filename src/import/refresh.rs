//! One object cursor; no scan token, discovery, membership or missing mutations.
use super::*;
use crate::{
    database::metadata::{TextAttempt, TextFailure},
    worker::metadata::AttemptStatus,
};

pub(super) fn refresh_metadata(
    mapping: &ReadMapping,
    watch: Option<crate::query::TrackId>,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    let (ceiling, target) =
        client.refresh_begin(progress.request_id, mapping.revision(), mapping.adapter())?;
    progress.target = target;
    progress.discovered = target;
    client.control.publish(*progress);
    let mut after = 0;
    // RefreshBegin captured this maximum ID on the SQL owner. Shared import /
    // removal admission keeps membership stable through retirement, so reaching
    // that ID (including an empty zero ceiling) needs no final descriptor RPC.
    while after < ceiling {
        client.check()?;
        let target = client.refresh_target(after, ceiling)?;
        let Some((mut target, stored_facts)) = target else {
            break;
        };
        after = target.id.get();
        #[cfg(test)]
        tests::hold(client, progress.processed);
        client.check()?;
        let scope = if let Some(operation) = client.maintenance_operation.get() {
            match client.call(protocol::Action::MaintenanceFields {
                operation,
                track: target.id,
                scope: client.maintenance_fields.get()
                    .ok_or(LibraryError::InvalidImport)?.clone(),
            })? {
                protocol::Reply::MaintenanceFields(fields) => Some(fields),
                _ => return Err(LibraryError::InvalidImport),
            }
        } else {
            None
        };
        if scope.as_ref().is_some_and(Vec::is_empty) {
            client.call(protocol::Action::MaintenanceSkip {
                operation: client.maintenance_operation.get().unwrap(),
                track: target.id,
                job: progress.request_id,
                mapping: mapping.revision(),
            })?;
            progress.processed += 1;
            client.control.publish(*progress);
            continue;
        }
        if let (Some(scope), ReadMapping::Fields(registry)) = (&scope, mapping)
            && scope.iter().all(|id| {
                registry
                    .field(*id)
                    .is_some_and(|f| f.selectors.iter().all(Vec::is_empty))
            })
        {
            client.call(protocol::Action::MaintenanceConfigure {
                operation: client.maintenance_operation.get().unwrap(),
                track: target.id,
                scope: scope.clone(),
                job: progress.request_id,
                mapping: mapping.revision(),
            })?;
            // Configuration-only publication also replaces selected values.
            // Notify the watched consumer only after the SQL acknowledgment,
            // and only invalidate lyrics when its own field was covered.
            if Some(target.id) == watch {
                progress.refreshed_track = Some(target.id);
                progress.refreshed_lyrics_field = registry.roles.lyrics.filter(|id| scope.contains(id));
            }
            progress.processed += 1;
            client.control.publish(*progress);
            continue;
        }
        let mut attempt = TextAttempt::unavailable(mapping.revision(), TextFailure::Offline);
        if client.maintenance_operation.get().is_none() || client.maintenance_force.get() {
            attempt.loudness = Some(crate::eq_contract::DomainRead::Failed(
                crate::eq_contract::LoudnessReason::Io,
            ));
        }
        let mut technical_row = None;
        let mut failure_issue = None;
        let mut text_unavailable = false;
        // Registration IDs advance monotonically. Each distinct registered
        // spelling is tried once; retain only the current bounded path. A real
        // parse/probe failure on a pinned object is final, not an alias retry.
        let selected = loop {
            client.check()?;
            #[cfg(test)]
            client
                .control
                .refresh_alias_probes
                .fetch_add(1, Ordering::Relaxed);
            let path = import_source::decode_path(&target.path)?;
            match import_source::identify(&path) {
                Ok(source) if source.path_key == target.key => {
                    client.check()?;
                    match import_source::open_verified(&source) {
                        Ok(guard) => break Some((source, guard)),
                        Err(_) => attempt.refuse(TextFailure::SourceChanged),
                    }
                }
                Ok(_) => attempt.refuse(TextFailure::SourceChanged),
                Err(_) => {}
            }
            #[cfg(test)]
            client.control.refresh_alias_gate.pass();
            client.check()?;
            let alias = client.refresh_alias(target.id, target.source_id)?;
            let Some((source_id, path)) = alias else {
                break None;
            };
            target.source_id = source_id;
            target.path = path;
        };
        if let Some((source, guard)) = selected {
            // SQL validated canonical facts, fingerprint and technical
            // row coherence. Reuse also requires this exact live pinned
            // source observation. This selects a text carrier, not
            // a fresh playback/decode credential or technical rewrite.
            let reusable = stored_facts.filter(|facts| {
                target.bytes == i64::try_from(source.size).ok()
                    && target.mtime == Some(source.mtime_ns)
                    && facts.matches(&source)
            });
            let reused = reusable.is_some();
            let facts = reusable.map_or_else(
                || probe_facts(&source, client, progress),
                |facts| Ok(metadata::technical::Availability::Ready(*facts)),
            );
            match facts {
                Ok(metadata::technical::Availability::Deferred(reason)) => {
                    defer(client, progress, reason);
                    return Ok(());
                }
                Ok(metadata::technical::Availability::UserCancelled) => {
                    progress.probe_stop_reason = metadata::technical::ProbeStopReason::UserCancel;
                    return Err(LibraryError::ImportCancelled);
                }
                Ok(metadata::technical::Availability::EngineClosing) => {
                    progress.probe_stop_reason =
                        metadata::technical::ProbeStopReason::EngineClosing;
                    return Err(LibraryError::ImportCancelled);
                }
                Err(metadata::technical::ProbeError::Canceled) => {
                    return Err(LibraryError::ImportCancelled);
                }
                Err(error) => {
                    attempt.refuse(TextFailure::Failed);
                    attempt.loudness = Some(crate::eq_contract::DomainRead::Failed(
                        crate::eq_contract::LoudnessReason::Parser,
                    ));
                    failure_issue = Some(technical_issue(error));
                }
                Ok(metadata::technical::Availability::Ready(facts)) => {
                    attempt = if let (Some(scope), ReadMapping::Fields(registry)) =
                        (&scope, mapping)
                    {
                        let outcome = metadata::text::read_fields_scoped(
                            &source,
                            registry,
                            Some(scope),
                            &client.control.cancelled,
                        );
                        let prior_bytes = outcome.stats().source_bytes_requested;
                        let mut attempt =
                            TextAttempt::read_fields(outcome, registry.extraction_revision);
                        let force = client.maintenance_force.get();
                        if force || !reused {
                            attempt.loudness = Some(metadata::loudness::read_source_after_text(
                                &source,
                                &facts,
                                &client.control.cancelled,
                                prior_bytes,
                            ));
                        }
                        attempt
                    } else {
                        read_domains(&source, &facts, mapping, &client.control.cancelled)
                    };
                    client.check()?;
                    let stable = import_source::identify(&source.path).is_ok_and(|now| {
                        now.path_key == source.path_key
                            && now.size == source.size
                            && now.mtime_ns == source.mtime_ns
                    });
                    if stable {
                        if matches!(mapping, ReadMapping::Legacy(_))
                            && facts.stream.text_coverage()
                                == metadata::technical::TextCoverage::Unavailable
                        {
                            text_unavailable = true;
                            failure_issue = Some(ImportIssue::SelectedTextUnavailable);
                        }
                        if !reused {
                            let row = super::technical_row(source, &facts)?;
                            attempt.technical = Some(facts);
                            technical_row = Some(row);
                        }
                    } else {
                        attempt.refuse(TextFailure::SourceChanged);
                        attempt.loudness = Some(crate::eq_contract::DomainRead::Failed(
                            crate::eq_contract::LoudnessReason::SourceChanged,
                        ));
                    }
                }
            }
            attempt.source_guard = Some(guard);
        }
        attempt.set_reader_adapter(mapping.adapter());
        #[cfg(test)]
        if *client.control.refresh_fail_track.lock().unwrap() == Some(target.id) {
            attempt.refuse(TextFailure::Failed);
        }
        client.check()?;
        attempt.bound_for_commit(technical_row.as_ref());
        #[cfg(test)]
        tests::before_commit(client);
        let track = target.id;
        let outcome = client.refresh_commit(RefreshCommit {
            target,
            job: progress.request_id,
            row: technical_row.map(Box::new),
            attempt,
        })?;
        // Per-target outcomes belong to the acknowledged SQL prefix. A cancel
        // or failed dispatch must not reach RefreshFinish with uncommitted
        // offline/stale/error counts. Fatal owner errors remain independently
        // request-sticky in ImportControl; never restore an older snapshot.
        progress.processed += 1;
        if let Some(outcome) = outcome {
            progress.offline += u64::from(outcome == AttemptStatus::Offline);
            progress.stale += u64::from(outcome == AttemptStatus::SourceChanged);
            progress.text_unavailable += u64::from(text_unavailable);
            if outcome == AttemptStatus::Complete {
                progress.committed += 1;
                progress.parsed += 1;
                if Some(track) == watch {
                    progress.refreshed_track = Some(track);
                    progress.refreshed_lyrics_field = match mapping {
                        ReadMapping::Fields(registry) => registry
                            .roles
                            .lyrics
                            .filter(|id| scope.as_ref().is_none_or(|scope| scope.contains(id))),
                        ReadMapping::Legacy(_) => None,
                    };
                }
            } else {
                issue(
                    progress,
                    failure_issue.unwrap_or(if outcome == AttemptStatus::Limit {
                        ImportIssue::DataLimit
                    } else {
                        ImportIssue::Metadata
                    }),
                    client,
                );
            }
        } else {
            progress.stale += 1;
            issue(progress, ImportIssue::SourceChanged, client);
        }
        client.control.publish(*progress);
    }
    // Cursor scope is stable under the shared lane. Defensive missing targets
    // stay pending and produce Incomplete, never a false whole-run success.
    progress.status = if progress.errors == 0 && progress.processed == progress.target {
        ImportStatus::Completed
    } else {
        ImportStatus::Incomplete
    };
    Ok(())
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_refresh.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/active_text_refresh.rs"]
mod active_text_tests;

#[cfg(test)]
#[path = "../../dev/tests/metadata_alias_refresh.rs"]
mod alias_tests;

#[cfg(test)]
#[path = "../../dev/tests/loudness_import.rs"]
mod loudness_tests;

#[cfg(test)]
#[path = "../../dev/tests/refresh_prefix_accounting_20261023.rs"]
mod prefix_accounting_tests;

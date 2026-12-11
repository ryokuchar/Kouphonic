//! Real generated SQL scopes with a fake acknowledged receipt service.
//! These test controller ordering, not filesystem durability or native UI.
use super::*;
use kouphonic::{
    collections::{CollectionId, CollectionName},
    worker::LibraryWorker,
};
use std::time::{Duration, Instant};

#[test]
fn playlist_operations_failed_all_rechecks_sql_before_new_edits() {
    let mut f = Fixture::new("playlist-failed-all-projection", 3);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids).unwrap();
    f.ready(&mut s);
    s.select_all(true).unwrap();
    let (local, request) = s.next().unwrap();
    let c::Request::PlaylistsSelection(p::Request::BeginAll { token, operation, checked }) = request else { panic!() };
    // Inject controller replies only: no bulk operation is submitted to SQL.
    // The original worker retains the unchanged scope/checkbox values.
    let mut progress = p::AllProgress {
        operation, step: 0, checked, phase: p::AllPhase::Preparing,
        inspected: 0, visited: 0, applied: 0, checked_count: 0, total: Some(3),
    };
    s.accept(local, &p::Response::All { token, progress }).unwrap();
    let (local, _) = s.next().unwrap();
    s.click(f.ids[0], false).unwrap();
    s.failed(local, "Generated all-selection step failure").unwrap();
    let (local, request) = s.next().unwrap();
    assert!(matches!(request, c::Request::PlaylistsSelection(p::Request::AllSummary { .. })));
    progress.phase = p::AllPhase::Failed;
    s.accept(local, &p::Response::All { token, progress }).unwrap();
    assert!(s.page.iter().all(|r| r.checked.is_none()), "Failed work published optimistic checks as actual values");
    assert!(s.clicks.is_empty(), "Edits based on the failed optimistic predecessor remained queued");
    assert_eq!(s.intended_all(), None);
    assert_eq!(s.checked_count(), 0);
    assert!(!s.input_ready());
    assert!(s.error().is_some());
    let (local, request) = s.next().unwrap();
    assert!(matches!(request, c::Request::PlaylistsSelection(p::Request::RetireAll { .. })));
    progress.phase = p::AllPhase::Retired;
    s.accept(local, &p::Response::All { token, progress }).unwrap();
    f.ready(&mut s);
    assert!(s.selection_ready());
    assert!(s.page.iter().all(|r| r.checked == Some(false)));
    s.click(f.ids[0], false).unwrap();
    assert!(s.next().is_none());
    s.click(f.ids[0], true).unwrap();
    f.ready(&mut s);
    assert_eq!(s.checked_count(), 1);
    assert_eq!(s.page_checks()[0].checked, Some(true));
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

#[test]
fn playlist_operations_page_and_bulk_projection_use_no_temporary_heap() {
    let mut f = Fixture::new("playlist-projection-allocation", 128);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids).unwrap();
    f.ready(&mut s);
    let (result, calls, bytes) = crate::performance_support::allocations(|| s.set_page(&f.ids));
    result.unwrap();
    eprintln!("identical_page: calls={calls} bytes={bytes}");
    assert_eq!((calls, bytes), (0, 0));
    s.select_all(true).unwrap();
    f.selection_step(&mut s);
    // Measure only the original controller acceptance, excluding SQL/worker I/O.
    let (local, request) = s.next().unwrap();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else { panic!() };
        let (result, calls, bytes) = crate::performance_support::allocations(|| s.accept(local, r));
        result.unwrap();
        eprintln!("bulk_step: calls={calls} bytes={bytes}");
        assert_eq!((calls, bytes), (0, 0));
    });
    // Reconcile an accepted but withheld step through the original Summary route.
    let (local, request) = s.next().unwrap();
    f.call(request, |_| ());
    s.reconcile_all(local).unwrap();
    let (local, request) = s.next().unwrap();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else { panic!() };
        let (result, calls, bytes) = crate::performance_support::allocations(|| s.accept(local, r));
        result.unwrap();
        eprintln!("bulk_summary: calls={calls} bytes={bytes}");
        assert_eq!((calls, bytes), (0, 0));
    });
    f.ready(&mut s);
    assert_eq!(s.checked_count(), 128);
    assert!(s.page.iter().all(|r| r.checked == Some(true)));
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

#[test]
fn playlist_operations_identical_page_preserves_inflight_inspection_and_allocation() {
    let mut f = Fixture::new("playlist-identical-page", 3);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    f.ready(&mut s);
    s.set_page(&f.ids).unwrap();
    let page = s.page.as_ptr();
    let epoch = s.page_epoch;
    let (local, request) = s.next().unwrap();
    for _ in 0..8 {
        s.set_page(&f.ids).unwrap();
    }
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else { panic!() };
        s.accept(local, r).unwrap();
    });
    assert_eq!(s.page_checks()[0].checked, Some(false), "Unchanged page discarded its original read");
    assert_eq!(s.page_epoch, epoch);
    assert_eq!(s.page.as_ptr(), page, "Unchanged page replaced its allocation");
    f.ready(&mut s);
    s.click(f.ids[0], true).unwrap();
    s.set_page(&f.ids).unwrap();
    f.ready(&mut s);
    assert_eq!(s.checked_count(), 1);
    assert_eq!(s.page_checks()[0].checked, Some(true));
    // Reordering remains a new page and fences the original read.
    s.set_page(&[]).unwrap();
    s.set_page(&f.ids).unwrap();
    let (local, request) = s.next().unwrap();
    let reversed = f.ids.iter().copied().rev().collect::<Vec<_>>();
    s.set_page(&reversed).unwrap();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else { panic!() };
        s.accept(local, r).unwrap();
    });
    assert!(s.page.iter().all(|r| r.checked.is_none()));
    f.ready(&mut s);
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

#[test]
fn playlist_operations_superseded_navigation_drops_previous_destination_page() {
    let mut f = Fixture::new("playlist-deferred-page", 3);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids[..1]).unwrap();
    f.ready(&mut s);
    s.click(f.ids[0], true).unwrap();
    s.replace_scope(f.catalog, 2, 2);
    s.set_page(&f.ids[1..2]).unwrap();
    s.replace_scope(f.catalog, 3, 3);
    assert!(s.replacement_page.is_none(), "A superseded destination retained its page IDs");
    f.ready(&mut s);
    assert_eq!(s.scope().unwrap().query_epoch, 3);
    assert!(s.page_checks().is_empty());
    s.set_page(&f.ids[2..]).unwrap();
    f.ready(&mut s);
    assert_eq!(s.page_checks()[0].playlist, f.ids[2]);
    assert_eq!(s.page_checks()[0].checked, Some(false));
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

#[test]
fn playlist_operations_navigation_without_destination_drops_deferred_page() {
    let mut f = Fixture::new("playlist-deferred-away", 2);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids[..1]).unwrap();
    f.ready(&mut s);
    s.click(f.ids[0], true).unwrap();
    s.replace_scope(f.catalog, 2, 2);
    s.set_page(&f.ids[1..]).unwrap();
    s.navigate();
    f.ready(&mut s);
    assert!(s.close_ready());
    assert!(s.page_checks().is_empty(), "Navigation away republished a destination page");
}

#[test]
fn playlist_operations_repeated_scope_spec_never_revives_old_open() {
    let mut f = Fixture::new("playlist-repeated-open", 0);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    let (local, request) = s.next().unwrap();
    s.leave();
    s.replace_scope(f.catalog, 1, 1);
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else { panic!() };
        s.accept(local, r).unwrap();
    });
    assert!(s.scope().is_none(), "A retired visit regained its old open authority");
    let original = s.scope.unwrap();
    f.ready(&mut s);
    assert_ne!(s.scope().unwrap(), original);
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

#[test]
fn feedback_reclaim_current_preserves_scope_checks_and_original_cleanup_chain() {
    let mut f = Fixture::new("feedback-reclaim-current", 3);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids).unwrap();
    f.ready(&mut s);
    s.click(f.ids[0], true).unwrap();
    f.ready(&mut s);
    let scope = s.scope();
    let checks = s.page_checks().to_vec();
    s.action_retired();
    let (failed, request) = s.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    // Controlled confirmed-rollback delivery; no worker request was submitted.
    s.failed_reclaim(failed, "Generated SQL rollback", true)
        .unwrap();
    let failure = s.reclaim_failure().unwrap();
    assert_eq!(failure.local_ticket, failed);
    assert!(failure.rolled_back && s.can_retry_reclaim());
    assert_eq!(s.scope(), scope);
    assert_eq!(s.page_checks(), checks);
    assert_eq!(s.checked_count(), 1);
    for _ in 0..12 {
        s.terminal_wakeup(TerminalWake::Closing);
        s.terminal_wakeup(TerminalWake::OwnerProgress(1));
        assert!(s.next().is_none());
    }
    s.terminal_wakeup(TerminalWake::Retry(1));
    let (local, request) = s.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    assert!(!s.can_retry_reclaim() && s.busy());
    assert!(s.failed_reclaim(failed, "Late failure", true).is_err());
    assert!(
        s.accept(
            failed,
            &p::Response::Reclaimed {
                removed: 0,
                pending: false
            }
        )
        .is_err()
    );
    assert_eq!(s.pending.unwrap().0, local);
    s.accept(
        local,
        &p::Response::Reclaimed {
            removed: 128,
            pending: true,
        },
    )
    .unwrap();
    assert!(s.busy() && s.error().is_some());
    let (local, request) = s.next().unwrap();
    // A newer original retirement edge cannot be cleared by this older ACK.
    s.action_retired();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        s.accept(local, r).unwrap();
    });
    assert!(s.reclaiming() && s.error().is_some());
    f.ready(&mut s);
    assert!(!s.busy() && s.error().is_none() && s.reclaim_failure().is_none());
    assert_eq!(s.scope(), scope);
    assert_eq!(s.page_checks(), checks);
    assert_eq!(s.checked_count(), 1);
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
    assert_eq!(f.count(), 3);
}

#[test]
fn feedback_reclaim_navigation_repeated_failure_and_close_keep_original_owner() {
    let mut s = Selection::new();
    s.action_retired();
    let (old, _) = s.next().unwrap();
    s.replace_scope(7, 8, 9);
    assert!(
        s.failed_reclaim(old, "Generated first rollback", true)
            .unwrap()
    );
    let desired = s.desired.clone();
    s.leave();
    s.replace_scope(10, 11, 12);
    let newer = s.desired.clone();
    assert_ne!(newer, desired);
    assert!(s.next().is_none() && s.can_retry_reclaim());
    s.terminal_wakeup(TerminalWake::Retry(1));
    let (retry, request) = s.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    assert!(s.failed_reclaim(old, "Stale duplicate", true).is_err());
    assert_eq!(s.pending.unwrap().0, retry);
    s.failed_reclaim(retry, "Generated second rollback", true)
        .unwrap();
    s.terminal_wakeup(TerminalWake::Retry(1));
    assert!(s.next().is_none());
    assert_eq!(s.error(), Some("Generated second rollback"));
    assert_eq!(s.desired, newer);
    s.terminal_wakeup(TerminalWake::Retry(2));
    let (local, _) = s.next().unwrap();
    // Navigation/close owns its new intent; recovery must not recreate it.
    s.leave();
    assert!(!s.close_ready());
    s.accept(
        local,
        &p::Response::Reclaimed {
            removed: 0,
            pending: false,
        },
    )
    .unwrap();
    assert!(s.next().is_none() && s.close_ready());
    assert!(s.error().is_none());
}

#[test]
fn feedback_reclaim_uncertain_and_sql_unavailable_never_retry() {
    for rolled_back in [false, true] {
        let mut s = Selection::new();
        s.action_retired();
        let (local, _) = s.next().unwrap();
        if rolled_back {
            s.failed_reclaim(local, "Generated rollback before SQL unavailable", true)
                .unwrap();
            s.terminal_wakeup(TerminalWake::SqlUnavailable);
        } else {
            s.failed(local, "Generated uncertain cleanup").unwrap();
        }
        assert!(!s.can_retry_reclaim());
        s.leave();
        s.replace_scope(1, 2, 3);
        for wake in [
            TerminalWake::Closing,
            TerminalWake::OwnerProgress(1),
            TerminalWake::Retry(1),
            TerminalWake::Retry(2),
        ] {
            s.terminal_wakeup(wake);
            assert!(s.next().is_none());
        }
        assert!(s.reclaiming() && !s.close_ready() && s.reclaim_blocked().is_some());
    }
    let mut s = Selection::new();
    s.action_retired();
    let (local, _) = s.next().unwrap();
    assert!(s.accept(local, &p::Response::Done).is_err());
    assert!(!s.can_retry_reclaim());
    s.terminal_wakeup(TerminalWake::Retry(1));
    assert!(s.next().is_none() && s.reclaiming());
}

#[test]
fn feedback_reclaim_admission_and_live_navigation_order_remain_distinct() {
    let mut f = Fixture::new("feedback-reclaim-admission", 2);
    let mut s = Selection::new();
    s.replace_scope(f.catalog, 1, 1);
    s.set_page(&f.ids).unwrap();
    f.ready(&mut s);
    let old_scope = s.scope();
    s.action_retired();
    let (local, _) = s.next().unwrap();
    s.terminal_wakeup(TerminalWake::Retry(1));
    assert!(s.next().is_none() && s.reclaim_failure().is_none());
    s.not_admitted(local).unwrap();
    let (local, request) = s.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    s.failed_reclaim(local, "Generated rollback", true).unwrap();
    s.replace_scope(f.catalog, 3, 4);
    s.terminal_wakeup(TerminalWake::Retry(2));
    let (local, request) = s.next().unwrap();
    assert!(
        matches!(request, c::Request::PlaylistsSelection(p::Request::RetireScope(t)) if Some(t)==old_scope)
    );
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        s.accept(local, r).unwrap();
    });
    f.ready(&mut s);
    assert!(s.selection_ready() && s.error().is_none());
    assert_eq!(s.scope().unwrap().query_epoch, 3);
    s.leave();
    f.ready(&mut s);
    assert!(s.close_ready());
}

struct Fixture {
    sandbox: crate::test_support::Sandbox,
    worker: Option<LibraryWorker>,
    ids: Vec<PlaylistId>,
    catalog: u64,
    request: u64,
}
impl Fixture {
    fn new(label: &str, count: usize) -> Self {
        Self::with_tracks(label, count, 1)
    }
    fn with_tracks(label: &str, count: usize, tracks: usize) -> Self {
        let sandbox = crate::test_support::Sandbox::new(label);
        let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, tracks).unwrap();
        let mut ids = Vec::new();
        for index in 0..count {
            let stamp = db
                .create_playlist(
                    CollectionName::new(&format!("Generated playlist {index}")).unwrap(),
                )
                .unwrap();
            let CollectionId::Playlist(id) = stamp.id else {
                panic!()
            };
            if tracks > 1 {
                let mut stamp = stamp;
                for track in 1..=tracks {
                    stamp = db
                        .append_member(stamp, kouphonic::query::TrackId::new(track as i64).unwrap())
                        .unwrap();
                }
            }
            ids.push(id);
        }
        let catalog = db.collection_state().unwrap().catalog_revision;
        db.close().unwrap();
        let worker = Some(LibraryWorker::start(sandbox.paths.clone()).unwrap());
        Self {
            sandbox,
            worker,
            ids,
            catalog,
            request: 0,
        }
    }
    fn call_result<T>(
        &mut self,
        request: c::Request,
        consume: impl FnOnce(Result<&c::Response, &kouphonic::worker::LibraryError>) -> T,
    ) -> T {
        self.request += 1;
        let worker = self.worker.as_ref().unwrap();
        worker
            .try_collection(self.request, request, Default::default())
            .unwrap();
        let started = Instant::now();
        let reply = loop {
            if let Some(reply) = worker.poll_collection() {
                break reply;
            }
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "SQL fixture request did not complete"
            );
            std::thread::yield_now();
        };
        assert_eq!(reply.request_id(), self.request);
        let result = consume(reply.result());
        drop(reply);
        result
    }
    fn call<T>(&mut self, request: c::Request, consume: impl FnOnce(&c::Response) -> T) -> T {
        self.call_result(request, |result| consume(result.unwrap()))
    }
    fn selection_step(&mut self, selection: &mut Selection) -> bool {
        let Some((local, request)) = selection.next() else {
            return false;
        };
        self.call(request, |response| {
            let c::Response::PlaylistsSelection(response) = response else {
                panic!()
            };
            selection.accept(local, response).unwrap();
        });
        true
    }
    fn ready(&mut self, selection: &mut Selection) {
        for _ in 0..1000 {
            if !self.selection_step(selection) {
                return;
            }
        }
        panic!("selection did not settle")
    }
    fn deletion_request(&mut self, deletion: &mut Deletion, local: u64, request: c::Request) {
        self.call(request, |response| {
            let c::Response::PlaylistsSelection(response) = response else {
                panic!()
            };
            deletion.accept_response(local, response).unwrap();
        });
    }
    fn startup(&mut self, deletion: &mut Deletion) {
        let (local, step) = deletion.next().unwrap();
        assert!(matches!(
            step,
            DeleteStep::Control(CollectionControl::ReadDeleteRecord)
        ));
        deletion.accept_record(local, None).unwrap();
        for _ in 0..1000 {
            let Some((local, step)) = deletion.next() else {
                assert!(deletion.is_idle());
                return;
            };
            let DeleteStep::Request(request) = step else {
                panic!()
            };
            let request = *request;
            self.deletion_request(deletion, local, request);
        }
        panic!("startup did not settle")
    }
    fn count(&mut self) -> u64 {
        self.call(c::Request::PlaylistCount, |response| {
            let c::Response::Number(n) = response else {
                panic!()
            };
            *n
        })
    }
    fn scope(&mut self) -> p::ScopeToken {
        self.call(
            c::Request::PlaylistsSelection(p::Request::OpenScope {
                catalog_revision: self.catalog,
                query_epoch: 12,
                display_epoch: 34,
                descending: false,
            }),
            |response| {
                let c::Response::PlaylistsSelection(p::Response::Scope(scope)) = response else {
                    panic!()
                };
                *scope
            },
        )
    }
    fn checked(&mut self, scope: p::ScopeToken) {
        for id in self.ids.clone() {
            self.call(
                c::Request::PlaylistsSelection(p::Request::Click {
                    token: scope,
                    playlist: id,
                    checked: true,
                }),
                |response| {
                    assert!(matches!(
                        response,
                        c::Response::PlaylistsSelection(p::Response::Done)
                    ))
                },
            );
        }
    }
    fn begin_checked(&mut self, deletion: &mut Deletion, scope: p::ScopeToken) -> DeleteReceipt {
        deletion.begin(scope, p::CaptureKind::Checked).unwrap();
        for _ in 0..1000 {
            let (local, step) = deletion.next().unwrap();
            match step {
                DeleteStep::Request(request) => self.deletion_request(deletion, local, *request),
                DeleteStep::Control(CollectionControl::WriteDeleteRecord(receipt)) => {
                    assert!(deletion.transferred());
                    assert!(deletion.next().is_none());
                    deletion.accept_record(local, Some(receipt)).unwrap();
                    return receipt;
                }
                _ => panic!("unexpected preparation control"),
            }
        }
        panic!("deletion did not prepare")
    }
    fn finish(&mut self, deletion: &mut Deletion) {
        for _ in 0..1000 {
            let Some((local, step)) = deletion.next() else {
                assert!(
                    deletion.is_idle(),
                    "{}",
                    deletion.error().unwrap_or("not idle")
                );
                return;
            };
            match step {
                DeleteStep::Request(request) => self.deletion_request(deletion, local, *request),
                DeleteStep::Control(CollectionControl::ClearDeleteRecord(receipt)) => {
                    assert_eq!(deletion.receipt(), Some(receipt));
                    deletion.accept_record(local, None).unwrap();
                }
                _ => panic!("unexpected terminal control"),
            }
        }
        panic!("deletion did not retire")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.shutdown().unwrap();
        }
    }
}

#[test]
fn terminal_cleanup_deletion_error_retries_cancel_cleanup_without_replaying_continue() {
    let mut f = Fixture::new("terminal-cleanup-delete-edges", 2);
    let mut d = Deletion::new();
    f.startup(&mut d);
    let scope = f.scope();
    f.checked(scope);
    f.begin_checked(&mut d, scope);
    d.cancel();
    let (local, _) = d.next().unwrap();
    d.failed(local, "Injected Cancel failure").unwrap();
    let receipt = d.receipt();
    d.terminal_wakeup(TerminalWake::Closing);
    let (local, step) = d.next().unwrap();
    assert!(matches!(
        step,
        DeleteStep::Request(request) if matches!(*request, c::Request::PlaylistsSelection(p::Request::DeleteOutcome(_)))
    ));
    d.failed(local, "Injected Outcome failure").unwrap();
    for _ in 0..20 {
        d.cancel();
        d.terminal_wakeup(TerminalWake::Closing);
        assert!(d.next().is_none());
    }
    d.terminal_wakeup(TerminalWake::OwnerProgress(1));
    let (local, _) = d.next().unwrap();
    d.failed(local, "Injected permanent terminal failure")
        .unwrap();
    assert_eq!(
        d.terminal_disposition(),
        TerminalDisposition::PreservedFailure
    );
    d.terminal_wakeup(TerminalWake::OwnerProgress(2));
    assert!(d.next().is_none());
    assert!(d.token.is_some() && d.receipt() == receipt && !d.close_ready());
    d.terminal_wakeup(TerminalWake::Retry(1));
    // Inspect each request: recovery must never emit ContinueDelete/BeginDelete.
    while let Some((local, step)) = d.next() {
        match step {
            DeleteStep::Request(request) => {
                let request = *request;
                assert!(matches!(
                    request,
                    c::Request::PlaylistsSelection(
                        p::Request::DeleteOutcome(_)
                            | p::Request::CancelDelete(_)
                            | p::Request::RetireDelete(_)
                            | p::Request::Reclaim
                    )
                ));
                f.deletion_request(&mut d, local, request);
            }
            DeleteStep::Control(CollectionControl::ClearDeleteRecord(r)) => {
                assert_eq!(Some(r), receipt);
                d.accept_record(local, None).unwrap();
            }
            _ => panic!("Unexpected recovery mutation"),
        }
    }
    assert!(d.close_ready());
    assert_eq!(f.count(), 2);
    assert_eq!(d.terminal_outcome().unwrap().deleted, 0);
}

#[test]
fn terminal_cleanup_sql_unavailable_keeps_deletion_reply_token_and_receipt() {
    let mut f = Fixture::new("terminal-cleanup-delete-sql", 1);
    let mut d = Deletion::new();
    f.startup(&mut d);
    let scope = f.scope();
    f.checked(scope);
    f.begin_checked(&mut d, scope);
    d.cancel();
    let (local, _) = d.next().unwrap();
    let receipt = d.receipt();
    d.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert_eq!(d.pending.map(|p| p.0), Some(local));
    d.failed(local, "Injected SQL unavailable reply").unwrap();
    for wake in [
        TerminalWake::Closing,
        TerminalWake::OwnerProgress(1),
        TerminalWake::Retry(1),
    ] {
        assert_eq!(
            d.terminal_wakeup(wake),
            TerminalDisposition::PreservedFailure
        );
        assert!(d.next().is_none());
        assert!(!d.close_ready());
    }
    assert!(d.token.is_some() && d.receipt() == receipt);
    assert_eq!(f.count(), 1);
    // The fixture's real worker joins on Drop; no frontend acknowledgment is forged.
}

#[test]
fn point_selection_catalog_all_and_late_scope_are_bounded() {
    let mut f = Fixture::new("playlist-controller-points", 3);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    let (old_local, old_request) = selection.next().unwrap();
    selection.replace_scope(f.catalog, 2, 2);
    f.call(old_request, |response| {
        let c::Response::PlaylistsSelection(response) = response else {
            panic!()
        };
        selection.accept(old_local, response).unwrap();
    });
    assert!(selection.scope().is_none());
    f.ready(&mut selection);
    assert_eq!(selection.scope().unwrap().query_epoch, 2);
    selection.set_page(&f.ids[..2]).unwrap();
    f.ready(&mut selection);
    assert_eq!(
        selection
            .page_checks()
            .iter()
            .map(|r| r.checked)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(false)]
    );
    selection.click(f.ids[0], true).unwrap();
    let (local, request) = selection.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Click { .. })
    ));
    assert!(selection.accept(local + 1, &p::Response::Done).is_err());
    f.call(request, |response| {
        let c::Response::PlaylistsSelection(response) = response else {
            panic!()
        };
        selection.accept(local, response).unwrap();
    });
    assert_eq!(selection.checked_count(), 1);
    selection.set_page(&f.ids[2..]).unwrap();
    f.ready(&mut selection);
    selection.select_page(true).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 3);
    selection.set_page(&f.ids[..2]).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.page_checks()[0].checked, Some(true));
    assert_eq!(selection.page_checks()[1].checked, Some(true));
    selection.select_page(true).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 3);
    selection.set_page(&f.ids[..1]).unwrap();
    selection.select_page(false).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 0);
    // A late point cannot publish into a replacement page with another identity.
    selection.set_page(&f.ids[1..2]).unwrap();
    let (local, request) = selection.next().unwrap();
    selection.set_page(&f.ids[2..]).unwrap();
    f.call(request, |response| {
        let c::Response::PlaylistsSelection(response) = response else {
            panic!()
        };
        selection.accept(local, response).unwrap();
    });
    assert_eq!(selection.page_checks()[0].playlist, f.ids[2]);
    assert_eq!(selection.page_checks()[0].checked, None);
    f.ready(&mut selection);
    assert_eq!(selection.page_checks()[0].checked, Some(false));
    assert_eq!(selection.checked_count(), 0);
    selection.leave();
    f.ready(&mut selection);
    assert!(!selection.busy());
    assert!(selection.scope().is_none());
}

#[test]
fn durable_ack_precedes_mutation_and_cancel_preserves_partial_counters() {
    let mut f = Fixture::new("playlist-controller-delete-partial", 2);
    let mut deletion = Deletion::new();
    f.startup(&mut deletion);
    let scope = f.scope();
    f.checked(scope);
    deletion.begin(scope, p::CaptureKind::Checked).unwrap();
    let (write_local, receipt) = loop {
        let (local, step) = deletion.next().unwrap();
        match step {
            DeleteStep::Request(request) => f.deletion_request(&mut deletion, local, *request),
            DeleteStep::Control(CollectionControl::WriteDeleteRecord(receipt)) => {
                break (local, receipt);
            }
            _ => panic!(),
        }
    };
    assert!(deletion.next().is_none());
    assert_eq!(f.count(), 2);
    assert!(deletion.transferred());
    deletion.accept_record(write_local, Some(receipt)).unwrap();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::ContinueDelete(_))
    ));
    f.deletion_request(&mut deletion, local, request);
    assert_eq!(deletion.outcome().unwrap().deleted, 1);
    assert!(!deletion.outcome().unwrap().complete);
    deletion.cancel();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::CancelDelete(_))
    ));
    f.deletion_request(&mut deletion, local, request);
    f.finish(&mut deletion);
    let outcome = deletion.terminal_outcome().unwrap();
    assert_eq!((outcome.total, outcome.deleted, outcome.skipped), (2, 1, 0));
    assert!(outcome.cancelled);
    assert_eq!(outcome.total - outcome.deleted - outcome.skipped, 1);
    assert_eq!(f.count(), 1);
}

#[test]
fn uncertain_progress_reads_outcome_before_cancel_without_replaying_delete() {
    let mut f = Fixture::new("playlist-controller-delete-readback", 2);
    let mut deletion = Deletion::new();
    f.startup(&mut deletion);
    let scope = f.scope();
    f.checked(scope);
    f.begin_checked(&mut deletion, scope);
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    f.call(request, |response| {
        assert!(matches!(
            response,
            c::Response::PlaylistsSelection(p::Response::Deleted(_))
        ))
    });
    deletion
        .failed(local, "Generated lost progress delivery")
        .unwrap();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::DeleteOutcome(_))
    ));
    f.deletion_request(&mut deletion, local, request);
    assert_eq!(deletion.outcome().unwrap().deleted, 1);
    f.finish(&mut deletion);
    assert_eq!(f.count(), 1);
    assert_eq!(deletion.terminal_outcome().unwrap().deleted, 1);
}

#[test]
fn restart_recovers_partial_result_and_not_retained_preserves_record() {
    let mut f = Fixture::new("playlist-controller-delete-reopen", 2);
    let mut original = Deletion::new();
    f.startup(&mut original);
    let scope = f.scope();
    f.checked(scope);
    let receipt = f.begin_checked(&mut original, scope);
    let (local, step) = original.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    f.deletion_request(&mut original, local, request);
    f.worker.take().unwrap().shutdown().unwrap();
    f.worker = Some(LibraryWorker::start(f.sandbox.paths.clone()).unwrap());
    let mut recovered = Deletion::new();
    let (local, step) = recovered.next().unwrap();
    assert!(matches!(
        step,
        DeleteStep::Control(CollectionControl::ReadDeleteRecord)
    ));
    recovered.accept_record(local, Some(receipt)).unwrap();
    for _ in 0..1000 {
        let Some((local, step)) = recovered.next() else {
            break;
        };
        match step {
            DeleteStep::Request(request) => {
                let request = *request;
                assert!(!matches!(
                    request,
                    c::Request::PlaylistsSelection(p::Request::ContinueDelete(_))
                ));
                f.deletion_request(&mut recovered, local, request);
            }
            DeleteStep::Control(CollectionControl::ClearDeleteRecord(r)) => {
                assert_eq!(r, receipt);
                recovered.accept_record(local, None).unwrap();
            }
            _ => panic!(),
        }
    }
    assert!(recovered.is_idle());
    assert!(recovered.startup_ready());
    let outcome = recovered.terminal_outcome().unwrap();
    assert!(outcome.complete && outcome.cancelled);
    assert_eq!(outcome.deleted, 1);
    assert_eq!(f.count(), 1);
    let missing = DeleteReceipt::new(i64::MAX - 1).unwrap();
    let mut absent = Deletion::new();
    let (local, _) = absent.next().unwrap();
    absent.accept_record(local, Some(missing)).unwrap();
    let (local, step) = absent.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    f.deletion_request(&mut absent, local, request);
    assert!(absent.next().is_none());
    assert_eq!(absent.receipt(), Some(missing));
    assert!(!absent.startup_ready());
    assert!(absent.error().unwrap().contains("not retained"));
}

#[test]
fn lost_retirement_reply_recovers_before_exact_record_clear() {
    let mut f = Fixture::new("playlist-controller-retirement-readback", 2);
    let mut deletion = Deletion::new();
    f.startup(&mut deletion);
    let scope = f.scope();
    f.checked(scope);
    let receipt = f.begin_checked(&mut deletion, scope);
    deletion.cancel();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::CancelDelete(_))
    ));
    f.deletion_request(&mut deletion, local, request);
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::RetireDelete(_))
    ));
    f.call(request, |response| {
        assert!(matches!(
            response,
            c::Response::PlaylistsSelection(p::Response::Deleted(_))
        ))
    });
    deletion
        .failed(local, "Generated lost retirement delivery")
        .unwrap();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::DeleteOutcome(_))
    ));
    f.call_result(request, |result| {
        assert!(result.is_err());
        deletion
            .failed(local, "Original live deletion owner already retired")
            .unwrap();
    });
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(
        matches!(request,c::Request::PlaylistsSelection(p::Request::RecoverDelete(r)) if r==receipt)
    );
    f.deletion_request(&mut deletion, local, request);
    assert_eq!(deletion.terminal_outcome().unwrap().deleted, 0);
    f.finish(&mut deletion);
    assert_eq!(f.count(), 2);
    assert!(deletion.close_ready());
    assert_eq!(deletion.receipt(), None);
}

#[test]
fn confirmation_freezes_checks_and_cancel_before_confirm_never_admits_deletion() {
    let mut f = Fixture::new("playlist-controller-confirmation", 2);
    let mut deletion = Deletion::new();
    f.startup(&mut deletion);
    let scope = f.scope();
    f.call(
        c::Request::PlaylistsSelection(p::Request::Click {
            token: scope,
            playlist: f.ids[0],
            checked: true,
        }),
        |response| {
            assert!(matches!(
                response,
                c::Response::PlaylistsSelection(p::Response::Done)
            ))
        },
    );
    deletion.prepare(scope, p::CaptureKind::Checked).unwrap();
    let (local, step) = deletion.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::OpenCapture { .. })
    ));
    f.deletion_request(&mut deletion, local, request);
    // A later checkbox edit belongs to the live scope, not the open dialog.
    f.call(
        c::Request::PlaylistsSelection(p::Request::Click {
            token: scope,
            playlist: f.ids[1],
            checked: true,
        }),
        |response| {
            assert!(matches!(
                response,
                c::Response::PlaylistsSelection(p::Response::Done)
            ))
        },
    );
    for _ in 0..1000 {
        if deletion.capture_ready() {
            break;
        }
        let (local, step) = deletion.next().unwrap();
        let DeleteStep::Request(request) = step else {
            panic!()
        };
        let request = *request;
        assert!(matches!(
            request,
            c::Request::PlaylistsSelection(p::Request::BuildCapture(_))
        ));
        f.deletion_request(&mut deletion, local, request);
    }
    assert!(deletion.capture_token().is_some());
    assert_eq!(deletion.captured_count(), Some(1));
    assert!(deletion.next().is_none());
    assert_eq!(f.count(), 2);
    deletion.confirm().unwrap();
    assert!(deletion.confirm().is_err());
    loop {
        let (local, step) = deletion.next().unwrap();
        match step {
            DeleteStep::Request(request) => f.deletion_request(&mut deletion, local, *request),
            DeleteStep::Control(CollectionControl::WriteDeleteRecord(receipt)) => {
                deletion.accept_record(local, Some(receipt)).unwrap();
                break;
            }
            _ => panic!(),
        }
    }
    f.finish(&mut deletion);
    assert_eq!(deletion.terminal_outcome().unwrap().total, 1);
    assert_eq!(f.count(), 1);
    f.call(
        c::Request::Summary(CollectionId::Playlist(f.ids[1])),
        |response| assert!(matches!(response, c::Response::Summary(_))),
    );
    let mut untouched = Fixture::new("playlist-controller-confirmation-cancel", 1);
    let mut cancelled = Deletion::new();
    untouched.startup(&mut cancelled);
    let scope = untouched.scope();
    cancelled
        .prepare(scope, p::CaptureKind::SingleRow(untouched.ids[0]))
        .unwrap();
    let (local, step) = cancelled.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    untouched.deletion_request(&mut cancelled, local, request);
    assert!(cancelled.capture_ready());
    cancelled.cancel();
    let (local, step) = cancelled.next().unwrap();
    let DeleteStep::Request(request) = step else {
        panic!()
    };
    let request = *request;
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::RetireCapture(_))
    ));
    untouched.deletion_request(&mut cancelled, local, request);
    untouched.finish(&mut cancelled);
    assert!(!cancelled.transferred());
    assert_eq!(untouched.count(), 1);
}

#[test]
fn native06_playlist_retirement_dirty_edge_keeps_checks_and_live_capture() {
    let mut f = Fixture::new("native06-playlist-reclaim-edge", 3);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    selection.set_page(&f.ids).unwrap();
    f.ready(&mut selection);
    selection.click(f.ids[0], true).unwrap();
    f.ready(&mut selection);
    let original_scope = selection.scope().unwrap();
    let original_checks = selection.page_checks().to_vec();
    let capture = f.call(
        c::Request::PlaylistsSelection(p::Request::OpenCapture {
            token: original_scope,
            kind: p::CaptureKind::SingleRow(f.ids[0]),
        }),
        |response| match response {
            c::Response::PlaylistsSelection(p::Response::Capture(capture)) => *capture,
            _ => panic!(),
        },
    );
    selection.action_retired();
    assert!(selection.reclaiming() && selection.busy());
    assert!(selection.click(f.ids[1], true).is_err());
    assert!(selection.select_page(true).is_err());
    let (local, request) = selection.next().unwrap();
    f.call(request, |response| {
        let c::Response::PlaylistsSelection(
            response @ p::Response::Reclaimed {
                pending: false,
                removed: 0,
            },
        ) = response
        else {
            panic!()
        };
        selection.action_retired();
        selection.accept(local, response).unwrap();
    });
    assert!(selection.reclaiming() && selection.busy());
    let (local, request) = selection.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::Reclaim)
    ));
    f.call(request, |response| {
        let c::Response::PlaylistsSelection(response) = response else {
            panic!()
        };
        selection.accept(local, response).unwrap();
    });
    assert!(!selection.reclaiming() && !selection.busy());
    assert_eq!(selection.scope(), Some(original_scope));
    assert_eq!(selection.checked_count(), 1);
    assert_eq!(selection.page_checks(), original_checks);
    f.call(
        c::Request::PlaylistsSelection(p::Request::BuildCapture(capture)),
        |response| {
            assert!(matches!(
                response,
                c::Response::PlaylistsSelection(p::Response::Progress {
                    complete: true,
                    count: 1,
                    ..
                })
            ));
        },
    );
    f.call(
        c::Request::PlaylistsSelection(p::Request::RetireCapture(capture)),
        |response| {
            assert!(matches!(
                response,
                c::Response::PlaylistsSelection(p::Response::Done)
            ));
        },
    );
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}

#[test]
fn all_controller_offscreen_uncertain_reply_newer_intent_and_partial_cancel() {
    let mut f = Fixture::new("playlist-controller-all", 270);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    selection.set_page(&f.ids[..2]).unwrap();
    f.ready(&mut selection);
    selection.select_all(true).unwrap();
    let (local, request) = selection.next().unwrap();
    // Accepted Begin reply deliberately withheld; Summary reconciles its owner.
    f.call(request, |_| ());
    selection.reconcile_all(local).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 270);
    assert!(selection.selection_ready());
    assert_eq!(selection.page.len(), 2);
    selection.click(f.ids[0], false).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 269);
    selection.select_all(true).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 270);
    selection.select_all(false).unwrap();
    f.selection_step(&mut selection);
    f.selection_step(&mut selection);
    let prefix = selection.checked_count();
    assert!(prefix > 0 && prefix < 270);
    selection.cancel_all();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), prefix);
    assert_eq!(
        selection.all_progress().unwrap().phase,
        p::AllPhase::Cancelled
    );
    selection.select_all(true).unwrap();
    f.selection_step(&mut selection);
    f.selection_step(&mut selection);
    selection.select_all(false).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 0);
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}

fn table_ready(
    f: &mut Fixture,
    table: &mut crate::ui::library_intent::table_actions::TableActions,
) {
    for _ in 0..1000 {
        let Some((local, request)) = table.next() else {
            return;
        };
        f.call(c::Request::Selection(request), |r| {
            let c::Response::Selection(r) = r else {
                panic!()
            };
            table.accept(local, r).unwrap();
        });
    }
    panic!("table did not settle");
}
#[test]
fn table_all_frontend_reconciles_uncertain_steps_and_keeps_single_row_independent() {
    use crate::ui::library_intent::table_actions::TableActions;
    use kouphonic::{
        query::{Direction, Query, TrackId},
        worker::collections::selection as s,
    };
    let mut f = Fixture::new("table-controller-all", 0);
    // This fixture has one generated track and no overview playlists.
    let mut table = TableActions::default();
    table
        .replace_scope(
            s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
            1,
            1,
        )
        .unwrap();
    table_ready(&mut f, &mut table);
    table.select_all(true).unwrap();
    let (local, request) = table.next().unwrap();
    let s::Request::BeginAll { operation, .. } = request else {
        panic!()
    };
    table.not_admitted(local).unwrap();
    let (local, request) = table.next().unwrap();
    assert!(matches!(request,s::Request::BeginAll {operation:o,..} if o==operation));
    f.call(c::Request::Selection(request), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    let (local, request) = table.next().unwrap();
    f.call(c::Request::Selection(request), |_| ());
    table.reconcile_all(local).unwrap();
    let (summary_local, request) = table.next().unwrap();
    assert!(matches!(request,s::Request::AllSummary {operation:o,..} if o==operation));
    assert!(table.accept(local, &s::Response::Done).is_err());
    f.call(c::Request::Selection(request), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(summary_local, r).unwrap();
    });
    assert!(table.all_pending());
    let (local, request) = table
        .open_menu(s::CaptureKind::SingleRow(TrackId::new(1).unwrap()))
        .unwrap();
    f.call(c::Request::Selection(request), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    assert_eq!(
        table.menu().unwrap().kind,
        s::CaptureKind::SingleRow(TrackId::new(1).unwrap())
    );
    table.dismiss();
    table_ready(&mut f, &mut table);
    assert!(table.selection_ready());
    assert_eq!(table.all_progress().unwrap().checked_count, 1);
    table.select_all(false).unwrap();
    table_ready(&mut f, &mut table);
    assert_eq!(table.all_progress().unwrap().checked_count, 0);
    table.leave();
    table_ready(&mut f, &mut table);
    assert!(table.quiescent());
}

#[test]
fn all_controller_cancel_during_accepted_begin_never_applies_rows() {
    let mut f = Fixture::new("playlist-controller-cancel-begin", 129);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    f.ready(&mut selection);
    selection.select_all(true).unwrap();
    let (local, request) = selection.next().unwrap();
    selection.cancel_all();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    let (_, request) = selection.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::CancelAll { step: 1, .. })
    ));
    // Leave acknowledges the already-held local request through the original
    // owner before scope retirement; normal close never needs ContinueAll.
    let local = selection.pending.unwrap().0;
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 0);
    assert_eq!(
        selection.all_progress().unwrap().phase,
        p::AllPhase::Cancelled
    );
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}

#[test]
fn all_controller_superseding_uncertain_begin_cancels_before_first_update() {
    let mut f = Fixture::new("all-controller-superseding-begin", 129);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    f.ready(&mut selection);
    selection.select_all(true).unwrap();
    let (a_local, begin) = selection.next().unwrap();
    let c::Request::PlaylistsSelection(p::Request::BeginAll { operation: a, .. }) = begin else {
        panic!()
    };
    f.call(begin, |_| ());
    selection.select_all(false).unwrap();
    selection.reconcile_all(a_local).unwrap();
    let (local, summary) = selection.next().unwrap();
    assert!(
        matches!(summary,c::Request::PlaylistsSelection(p::Request::AllSummary {operation,..}) if operation==a)
    );
    f.call(summary, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    let progress = selection.all_progress().unwrap();
    assert_eq!((progress.applied, progress.checked_count), (0, 0));
    let (local, cancel) = selection.next().unwrap();
    assert!(
        matches!(cancel,c::Request::PlaylistsSelection(p::Request::CancelAll {operation,step:1,..}) if operation==a)
    );
    f.call(cancel, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    let progress = selection.all_progress().unwrap();
    assert_eq!((progress.applied, progress.checked_count), (0, 0));
    assert_eq!(progress.phase, p::AllPhase::Cancelled);
    let (local, retire) = selection.next().unwrap();
    assert!(
        matches!(retire,c::Request::PlaylistsSelection(p::Request::RetireAll {operation,..}) if operation==a)
    );
    f.call(retire, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    let (local, begin) = selection.next().unwrap();
    assert!(
        matches!(begin,c::Request::PlaylistsSelection(p::Request::BeginAll {operation,checked:false,..}) if operation>a)
    );
    f.call(begin, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 0);
    selection.leave();
    f.ready(&mut selection);
}
#[test]
fn table_all_superseding_uncertain_begin_cancels_before_first_update() {
    use crate::ui::library_intent::table_actions::TableActions;
    use kouphonic::{
        query::{Direction, Query},
        worker::collections::selection as s,
    };
    let mut f = Fixture::with_tracks("table-all-superseding-begin", 0, 129);
    let mut table = TableActions::default();
    table
        .replace_scope(
            s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
            1,
            1,
        )
        .unwrap();
    table_ready(&mut f, &mut table);
    let token = table.scope().unwrap();
    loop {
        let complete = f.call(c::Request::Selection(s::Request::BuildScope(token)), |r| {
            let c::Response::Selection(s::Response::Progress(p)) = r else {
                panic!()
            };
            assert!(p.inspected <= 128);
            p.complete
        });
        if complete {
            break;
        }
    }
    table.select_all(true).unwrap();
    let (a_local, begin) = table.next().unwrap();
    let s::Request::BeginAll { operation: a, .. } = begin else {
        panic!()
    };
    f.call(c::Request::Selection(begin), |_| ());
    table.select_all(false).unwrap();
    table.reconcile_all(a_local).unwrap();
    let (local, summary) = table.next().unwrap();
    assert!(matches!(summary,s::Request::AllSummary {operation,..} if operation==a));
    f.call(c::Request::Selection(summary), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    let progress = table.all_progress().unwrap();
    assert_eq!(progress.total, Some(129));
    assert_eq!((progress.applied, progress.checked_count), (0, 0));
    let (local, cancel) = table.next().unwrap();
    assert!(matches!(cancel,s::Request::CancelAll {operation,step:1,..} if operation==a));
    f.call(c::Request::Selection(cancel), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    let progress = table.all_progress().unwrap();
    assert_eq!((progress.applied, progress.checked_count), (0, 0));
    assert_eq!(progress.phase, s::AllPhase::Cancelled);
    let (local, retire) = table.next().unwrap();
    assert!(matches!(retire,s::Request::RetireAll {operation,..} if operation==a));
    f.call(c::Request::Selection(retire), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    let (local, begin) = table.next().unwrap();
    assert!(matches!(begin,s::Request::BeginAll {operation,checked:false,..} if operation>a));
    f.call(c::Request::Selection(begin), |r| {
        let c::Response::Selection(r) = r else {
            panic!()
        };
        table.accept(local, r).unwrap();
    });
    table_ready(&mut f, &mut table);
    assert_eq!(table.all_progress().unwrap().checked_count, 0);
    table.leave();
    table_ready(&mut f, &mut table);
}

struct SelectionBindingPlatform;
impl slint::platform::Platform for SelectionBindingPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(
            slint::platform::software_renderer::MinimalSoftwareWindow::new(
                slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
            ),
        )
    }
}
#[test]
fn table_all_binding_single_row_uses_identity_with_unknown_checks_in_songs_and_detail() {
    use crate::ui::{
        MainWindow, SongPress,
        table_binding::{self, Visible},
    };
    use kouphonic::{
        query::{Direction, Query, TrackId},
        worker::collections::selection as s,
    };
    use slint::Model;
    slint::platform::set_platform(Box::new(SelectionBindingPlatform)).unwrap();
    for detail in [false, true] {
        let mut f = Fixture::with_tracks(
            if detail {
                "binding-all-detail"
            } else {
                "binding-all-songs"
            },
            1,
            129,
        );
        let source = if detail {
            let stamp = f.call(c::Request::Summary(CollectionId::Playlist(f.ids[0])), |r| {
                let c::Response::Summary(s) = r else { panic!() };
                s.view().stamp()
            });
            s::Source::Members {
                stamp,
                query: Query::new("", Direction::Ascending).unwrap(),
                order: s::MemberOrder::Stored,
            }
        } else {
            s::Source::Songs(Query::new("", Direction::Ascending).unwrap())
        };
        let view = MainWindow::new().unwrap();
        view.set_ready(true);
        view.set_section(if detail { 4 } else { 0 });
        view.set_detail_available(detail);
        let dispatched = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let received = dispatched.clone();
        let binding = table_binding::register(&view, std::rc::Rc::new(move |intent, _, _| {
            received.borrow_mut().push(intent);
        }));
        binding.replace_scope(&view, source, 1, 1).unwrap();
        table_ready(&mut f, &mut binding.actions.borrow_mut());
        let token = binding.actions.borrow().scope().unwrap();
        loop {
            let complete = f.call(c::Request::Selection(s::Request::BuildScope(token)), |r| {
                let c::Response::Selection(s::Response::Progress(p)) = r else {
                    panic!()
                };
                p.complete
            });
            if complete {
                break;
            }
        }
        let stamp = f.call(c::Request::Selection(s::Request::Summary(token)), |r| {
            let c::Response::Selection(s::Response::Summary(p)) = r else {
                panic!()
            };
            assert_eq!(p.total_count, Some(129));
            p.stamp
        });
        binding.adopt_scope(&view, stamp);
        binding
            .publish_visible(
                &view,
                129,
                &[Visible {
                    index: 0,
                    track: TrackId::new(1).unwrap(),
                    checked: Some(false),
                }],
            )
            .unwrap();
        let before = SongPress {
            valid: true,
            identity: "t:1".into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            capture: "".into(),
            index: 0,
            checked: false,
            shift: false,
            action: 1,
        };
        binding.select_all(&view, true).unwrap();
        let (local, request) = binding.next().unwrap();
        assert!(matches!(request, s::Request::BeginAll { .. }));
        f.call(c::Request::Selection(request), |r| {
            let c::Response::Selection(r) = r else {
                panic!()
            };
            binding.accept(&view, local, r).unwrap();
        });
        // Bulk intent projects immediately; its Begin acknowledgment is not
        // a checkbox invalidation or an identity change for a SingleRow menu.
        assert!(binding.cells.row_data(0).unwrap().ready);
        assert!(binding.cells.row_data(0).unwrap().checked);
        assert_eq!(binding.visible.borrow()[0].checked, Some(true));
        assert!(binding.actions.borrow().all_pending());
        assert!(view.invoke_table_press_validate(before.clone()).valid);
        assert!(!view.invoke_table_press_validate(SongPress {
            action: 0,
            ..before.clone()
        }).valid, "An old checkbox bit cannot invert the new intended value");
        // Explicitly create the unknown-check projection this control targets.
        // This retires the old display while keeping the real bulk owner alive.
        binding.invalidate_checks(&view);
        assert!(!binding.cells.row_data(0).unwrap().ready);
        assert_eq!(binding.visible.borrow()[0].checked, None);
        assert!(!view.invoke_table_press_validate(before.clone()).valid);
        let current = SongPress {
            display: view.get_table_display(),
            ..before
        };
        assert!(
            !view
                .invoke_table_press_validate(SongPress {
                    action: 0,
                    ..current.clone()
                })
                .valid
        );
        assert!(
            !view
                .invoke_table_press_validate(SongPress {
                    action: 0,
                    shift: true,
                    ..current.clone()
                })
                .valid
        );
        assert!(
            !view
                .invoke_table_press_validate(SongPress {
                    action: 4,
                    index: -1,
                    identity: "".into(),
                    ..current.clone()
                })
                .valid
        );
        let ticket = view.invoke_table_press_begin(current.clone());
        assert!(!ticket.is_empty());
        let accepted = view.invoke_table_press_consume(ticket.clone(), current.clone());
        assert!(accepted.valid);
        assert!(
            !view
                .invoke_table_press_consume(ticket, current.clone())
                .valid
        );
        view.invoke_table_intent(accepted, 0.0, 0.0);
        // Row actions now dispatch to the Coordinator, which owns capture.
        // This binding-only fixture observes that boundary, not a legacy menu.
        {
            let events = dispatched.borrow();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].action, 1);
            assert_eq!(events[0].track, Some(TrackId::new(1).unwrap()));
            assert_eq!(events[0].scope, view.get_table_scope().as_str());
            assert_eq!(events[0].display, view.get_table_display().as_str());
        }
        assert!(binding.actions.borrow().all_pending());
        binding.leave(&view);
        // Navigation drains through Binding; driving only its leaf action
        // owner would bypass the deferred leave after the active bulk intent.
        for _ in 0..1000 {
            let Some((local, request)) = binding.next() else { break };
            f.call(c::Request::Selection(request), |r| {
                let c::Response::Selection(r) = r else { panic!() };
                binding.accept(&view, local, r).unwrap();
            });
        }
        assert!(binding.actions.borrow().quiescent());
    }
}

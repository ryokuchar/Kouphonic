//! Real Application/SQL protocol tests on generated roots, never audio output.
use super::*;
use crate::test_support::latest_snapshot;
use kouphonic::{
    application::{
        ApplicationState, CollectionAdmissionError, CollectionClient, CollectionCompletion,
        CollectionPayload, Command, CommandAdmission, PreparedDestination,
    },
    collections::{CollectionError, CollectionId, CollectionName, SnapshotDestination},
    query::{Direction, Query},
};
use std::time::{Duration, Instant};

#[test]
fn action_effect_and_readiness_distinguish_owned_waits_and_unknown_publication() {
    let mut f = Fixture::new("driver-effect-readiness", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut driver = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Effect destination")),
    );
    assert_eq!(
        driver.action_effect(),
        ActionEffect {
            target: EffectTarget::NewPlaylist,
            publication: PublicationEffect::Pending
        }
    );
    f.until(|| f.app().queue_preparation_ready(driver.ticket()));
    assert_eq!(
        driver.service_readiness(f.app()),
        ServiceReadiness::Runnable
    );
    let (local, _) = driver.next(f.app()).unwrap();
    let serial = driver.serial;
    assert_eq!(
        driver.service_readiness(f.app()),
        ServiceReadiness::AwaitReply
    );
    assert_eq!(driver.serial, serial, "readiness never advances an owner");
    driver.not_admitted(local);
    driver.phase = Phase::AwaitAck;
    assert_eq!(
        driver.service_readiness(f.app()),
        ServiceReadiness::AwaitAcknowledgment
    );
    driver.result = Some(QueueOutcome::Failed);
    assert_eq!(
        driver.action_effect().publication,
        PublicationEffect::ReadbackRequired
    );
    let id = CollectionId::Playlist(kouphonic::collections::PlaylistId::new(19).unwrap());
    driver.observed = Some(SnapshotOutcome::Published(id));
    assert_eq!(driver.action_effect().changed_collection(), Some(id));
    driver.observed = Some(SnapshotOutcome::Retired(None));
    assert_eq!(
        driver.action_effect().publication,
        PublicationEffect::NotPublished
    );
    driver.observed = None;
    driver.result = Some(QueueOutcome::Completed);
    assert_eq!(
        driver.action_effect().publication,
        PublicationEffect::Completed
    );
    assert_eq!(
        driver.action_effect().changed_collection(),
        None,
        "creation needs destination readback"
    );
    // Return the actual untransferred preparation grant through normal cleanup.
    driver.result = None;
    driver.phase = Phase::Grant;
    driver.cancel();
    f.drive(&mut driver, |d| d.done());
    assert_eq!(
        driver.service_readiness(f.app()),
        ServiceReadiness::Finished
    );
}

#[derive(Debug)]
struct AdmissionFailure {
    client: CollectionClient,
    local: u64,
    attempts: usize,
    reason: CommandAdmission,
    timed_out: bool,
    request: Box<w::Request>,
}

/// A confirmed refusal still owns its original request. Once admitted, this
/// helper returns and never submits again; completion is a separate fence.
fn admit_request(
    client: CollectionClient,
    local: u64,
    mut request: w::Request,
    mut submit: impl FnMut(CollectionClient, u64, w::Request) -> Result<(), CollectionAdmissionError>,
    mut elapsed: impl FnMut() -> Duration,
    mut wait: impl FnMut(),
    limit: Duration,
) -> Result<(), AdmissionFailure> {
    let mut attempts = 0;
    let mut last_refusal = None;
    loop {
        if let Some(reason) = last_refusal
            && elapsed() >= limit
        {
            return Err(AdmissionFailure {
                client,
                local,
                attempts,
                reason,
                timed_out: true,
                request: Box::new(request),
            });
        }
        attempts += 1;
        match submit(client, local, request) {
            Ok(()) => return Ok(()),
            Err((reason @ (CommandAdmission::Busy | CommandAdmission::Full), returned)) => {
                request = *returned;
                last_refusal = Some(reason);
                wait();
            }
            Err((reason, request)) => {
                return Err(AdmissionFailure {
                    client,
                    local,
                    attempts,
                    reason,
                    timed_out: false,
                    request,
                });
            }
        }
    }
}

struct Fixture {
    app: Option<Application>,
    _root: crate::test_support::Sandbox,
    source_playlist: Option<kouphonic::collections::PlaylistId>,
    catalog: u64,
    local: u64,
    acknowledgments: Vec<kouphonic::application::QueueAcknowledgment>,
}
impl Fixture {
    fn new(label: &str, rows: usize, playlist: bool) -> Self {
        let root = crate::test_support::Sandbox::new(label);
        let db = crate::database::Database::open(root.paths.clone()).unwrap();
        crate::database::tests::seed(&db, rows).unwrap();
        let source_playlist = if playlist {
            let draft = db
                .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(
                    CollectionName::new("Generated source").unwrap(),
                ))
                .unwrap();
            for chunk in (1..=rows as i64).collect::<Vec<_>>().chunks(128) {
                db.stage_membership_chunk(
                    draft,
                    &chunk
                        .iter()
                        .map(|id| TrackId::new(*id).unwrap())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            }
            db.seal_membership_snapshot(draft).unwrap();
            let stamp = db.publish_membership_snapshot(draft).unwrap();
            let CollectionId::Playlist(id) = stamp.id else {
                panic!()
            };
            Some(id)
        } else {
            None
        };
        let catalog = db.collection_state().unwrap().catalog_revision;
        db.close().unwrap();
        let app = Application::start_at(root.paths.clone()).unwrap();
        let f = Self {
            app: Some(app),
            _root: root,
            source_playlist,
            catalog,
            local: 1000,
            acknowledgments: Vec::new(),
        };
        f.until(|| {
            f.app()
                .snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.action_proof().is_some())
        });
        f
    }
    fn app(&self) -> &Application {
        self.app.as_ref().unwrap()
    }
    fn until(&self, mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "Application protocol timeout: {:?}",
                self.app()
                    .snapshot()
                    .map(|s| (s.state, s.error, s.queues.persistence_error))
            );
            std::thread::yield_now();
        }
    }
    fn request(&mut self, client: CollectionClient, request: w::Request) -> CollectionCompletion {
        self.local += 1;
        self.completion(client, self.local, request)
    }
    fn completion(
        &self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
    ) -> CollectionCompletion {
        let start = Instant::now();
        // These positive fixture requests create fresh scope/capture intent.
        // Bind the published durable-document/mirror proof once, before any
        // Busy/Full retry. Original token-bearing progress stays proofless.
        let proof = matches!(&request, w::Request::Selection(
            s::Request::OpenScope { .. } | s::Request::OpenCapture { .. }
        )).then(|| {
            let mut proof = None;
            self.until(|| {
                proof = self.app().snapshot().and_then(|s| s.fields.action_proof());
                proof.is_some()
            });
            proof.unwrap()
        });
        admit_request(
            client,
            local,
            request,
            |client, local, request| match proof {
                Some(proof) => self.app().try_field_collection_request(client, local, request, proof),
                None => self.app().try_collection_request(client, local, request),
            },
            || start.elapsed(),
            std::thread::yield_now,
            Duration::from_secs(15),
        )
        .unwrap();
        let result = loop {
            if let Some(result) = self.app().take_collection_completion() {
                break result;
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "Collection completion timeout: client={client:?}, local={local}"
            );
            std::thread::yield_now();
        };
        assert_eq!((result.client, result.local_ticket), (client, local));
        assert!(result.admission.is_none(), "{:?}", result.result);
        result
    }
    fn songs_scope(&mut self) -> s::ScopeToken {
        match self
            .request(
                CollectionClient::Table,
                w::Request::Selection(s::Request::OpenScope {
                    source: s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
                    query_epoch: 1,
                    display_epoch: 1,
                }),
            )
            .result
            .unwrap()
        {
            CollectionPayload::Selection(s::Response::Scope { token, .. }) => token,
            _ => panic!(),
        }
    }
    fn playlist_scope(&mut self) -> p::ScopeToken {
        match self
            .request(
                CollectionClient::Playlists,
                w::Request::PlaylistsSelection(p::Request::OpenScope {
                    catalog_revision: self.catalog,
                    query_epoch: 1,
                    display_epoch: 1,
                    descending: false,
                }),
            )
            .result
            .unwrap()
        {
            CollectionPayload::PlaylistsSelection(p::Response::Scope(token)) => token,
            _ => panic!(),
        }
    }
    fn apply(&mut self, driver: &mut Driver, local: u64, request: w::Request) {
        let completion = self.completion(CollectionClient::Actions, local, request);
        match completion.result.unwrap() {
            CollectionPayload::Selection(r) => driver.selection(local, &r).unwrap(),
            CollectionPayload::PlaylistsSelection(r) => driver.playlists(local, &r).unwrap(),
            CollectionPayload::Action(r) => driver.action(local, &r).unwrap(),
            CollectionPayload::Reclaimed(r) => driver.generations_reclaimed(local, r).unwrap(),
            other => panic!("Unexpected driver response: {other:?}"),
        }
    }
    fn step(&mut self, driver: &mut Driver) {
        if let Some((local, request)) = driver.next(self.app()) {
            self.apply(driver, local, request);
        }
        while let Some(ack) = self.app().take_queue_acknowledgment() {
            self.acknowledgments.push(ack);
            driver.acknowledge(ack);
        }
    }
    fn drive(&mut self, driver: &mut Driver, mut ready: impl FnMut(&Driver) -> bool) {
        let start = Instant::now();
        while !ready(driver) {
            self.step(driver);
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "Action driver timeout, blocked={}, error={:?}",
                driver.blocked(),
                driver.error
            );
            std::thread::yield_now();
        }
    }
    fn count(&mut self) -> u64 {
        match self
            .request(CollectionClient::Catalog, w::Request::PlaylistCount)
            .result
            .unwrap()
        {
            CollectionPayload::Number(n) => n,
            _ => panic!(),
        }
    }
    fn retired_intent(&mut self, intent: PreparationIntent) {
        let ticket = self.app().finish_retired_queue_preparation(intent).unwrap();
        let start = Instant::now();
        loop {
            if let Some(ack) = self.app().take_queue_acknowledgment()
                && ack.ticket == ticket
            {
                assert_eq!(ack.outcome, QueueOutcome::Superseded);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(app) = self.app.take() {
            app.request_close();
            let result = app.join();
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
}
fn name(value: &str) -> CollectionName {
    CollectionName::new(value).unwrap()
}

fn one_refusal_then_admission(reason: CommandAdmission) {
    let name = name("Original owned request");
    let original = name.as_str().as_ptr();
    let mut attempts = 0;
    let mut admitted = 0;
    let mut waits = 0;
    admit_request(
        CollectionClient::Actions,
        71,
        w::Request::CreatePlaylist(name),
        |client, local, request| {
            assert_eq!((client, local), (CollectionClient::Actions, 71));
            let w::Request::CreatePlaylist(name) = &request else {
                panic!("The original request must survive refusal")
            };
            assert_eq!(name.as_str().as_ptr(), original);
            attempts += 1;
            if attempts == 1 {
                Err((reason, Box::new(request)))
            } else {
                admitted += 1;
                Ok(())
            }
        },
        || Duration::ZERO,
        || waits += 1,
        Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!((attempts, admitted, waits), (2, 1, 1));
}

#[test]
fn fixture_admission_busy_then_admitted_keeps_original_request_and_ticket() {
    one_refusal_then_admission(CommandAdmission::Busy);
}

#[test]
fn fixture_admission_full_then_admitted_keeps_original_request_and_ticket() {
    one_refusal_then_admission(CommandAdmission::Full);
}

#[test]
fn fixture_admission_invalid_closed_and_superseded_fail_without_wait_or_retry() {
    for reason in [
        CommandAdmission::Invalid,
        CommandAdmission::Closed,
        CommandAdmission::Superseded,
    ] {
        let mut attempts = 0;
        let failure = admit_request(
            CollectionClient::Actions,
            72,
            w::Request::State,
            |client, local, request| {
                assert_eq!((client, local), (CollectionClient::Actions, 72));
                attempts += 1;
                Err((reason, Box::new(request)))
            },
            || panic!("Permanent refusal must not check a retry deadline"),
            || panic!("Permanent refusal must not wait"),
            Duration::from_secs(15),
        )
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(failure.client, CollectionClient::Actions);
        assert_eq!(failure.local, 72);
        assert_eq!(failure.attempts, 1);
        assert_eq!(failure.reason, reason);
        assert!(!failure.timed_out);
        assert!(matches!(*failure.request, w::Request::State));
    }
}

#[test]
fn fixture_admission_persistent_refusal_is_bounded_and_preserves_last_request() {
    for reason in [CommandAdmission::Busy, CommandAdmission::Full] {
        let clock = std::cell::Cell::new(0);
        let name = name("Retained on deadline");
        let original = name.as_str().as_ptr();
        let mut attempts = 0;
        let failure = admit_request(
            CollectionClient::Actions,
            73,
            w::Request::CreatePlaylist(name),
            |client, local, request| {
                assert_eq!((client, local), (CollectionClient::Actions, 73));
                attempts += 1;
                Err((reason, Box::new(request)))
            },
            || Duration::from_secs(clock.get()),
            || clock.set(clock.get() + 1),
            Duration::from_secs(3),
        )
        .unwrap_err();
        assert_eq!((attempts, clock.get()), (3, 3));
        assert_eq!(failure.client, CollectionClient::Actions);
        assert_eq!(failure.local, 73);
        assert_eq!(failure.attempts, 3);
        assert_eq!(failure.reason, reason);
        assert!(failure.timed_out);
        let w::Request::CreatePlaylist(name) = *failure.request else {
            panic!("Deadline must preserve the last refused request")
        };
        assert_eq!(name.as_str().as_ptr(), original);
    }
}

#[test]
fn fixture_admission_success_never_waits_or_submits_again() {
    let mut attempts = 0;
    admit_request(
        CollectionClient::Actions,
        74,
        w::Request::State,
        |client, local, request| {
            assert_eq!((client, local), (CollectionClient::Actions, 74));
            assert!(matches!(request, w::Request::State));
            attempts += 1;
            Ok(())
        },
        || panic!("Admitted requests do not enter the refusal deadline"),
        || panic!("Admitted requests do not enter the refusal wait"),
        Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!(attempts, 1);
}

#[test]
fn terminal_cleanup_close_and_progress_retry_only_readback_with_finite_failure_hold() {
    let mut f = Fixture::new("terminal-cleanup-action-edges", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut d = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Never published")),
    );
    f.drive(&mut d, |d| d.action.is_some());
    d.cancel();
    let (local, _) = d.next(f.app()).unwrap();
    d.failed(local, "Injected Retire failure".into());
    let (local, _) = d.next(f.app()).unwrap();
    d.failed(local, "Injected Outcome failure".into());
    assert_eq!(
        d.terminal_wakeup(TerminalWake::Closing),
        TerminalDisposition::RetryScheduled
    );
    let (local, request) = d.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    d.failed(local, "Injected retry readback failure".into());
    for _ in 0..20 {
        d.cancel();
        d.terminal_wakeup(TerminalWake::Closing);
        assert!(d.next(f.app()).is_none());
    }
    d.terminal_wakeup(TerminalWake::OwnerProgress(1));
    let (local, request) = d.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    d.failed(local, "Injected permanent readback failure".into());
    assert_eq!(
        d.terminal_disposition(),
        TerminalDisposition::PreservedFailure
    );
    d.terminal_wakeup(TerminalWake::OwnerProgress(2));
    assert!(d.next(f.app()).is_none());
    assert!(d.action.is_some() && d.intent.is_some() && d.result.is_none());
    assert_eq!(f.count(), 0);
    d.terminal_wakeup(TerminalWake::Retry(1));
    f.drive(&mut d, Driver::done);
    assert_eq!(d.result, Some(QueueOutcome::Superseded));
    assert!(d.error.as_deref().unwrap().contains("permanent"));
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn terminal_cleanup_sql_unavailable_retains_pending_action_and_affine_grant() {
    let mut f = Fixture::new("terminal-cleanup-action-sql", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut d = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Never published")),
    );
    f.drive(&mut d, |d| d.action.is_some());
    d.cancel();
    let (local, _) = d.next(f.app()).unwrap();
    assert_eq!(
        d.terminal_wakeup(TerminalWake::SqlUnavailable),
        TerminalDisposition::PreservedFailure
    );
    assert!(d.pending.is_some());
    d.failed(local, "Injected unavailable SQL completion".into());
    for wake in [
        TerminalWake::Closing,
        TerminalWake::OwnerProgress(1),
        TerminalWake::Retry(1),
    ] {
        assert_eq!(
            d.terminal_wakeup(wake),
            TerminalDisposition::PreservedFailure
        );
        assert!(d.next(f.app()).is_none());
    }
    assert!(d.action.is_some() && d.intent.is_some() && d.result.is_none());
    // This injects unavailable delivery into the frontend, not a real SQL crash.
    // Fixture-only teardown uses the still-live actual owner and exact token.
    f.request(
        CollectionClient::QueueDisplay,
        w::Request::Action(a::Request::Retire(d.action.unwrap())),
    );
    f.retired_intent(d.intent.take().unwrap());
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
    assert_eq!(
        d.terminal_disposition(),
        TerminalDisposition::PreservedFailure
    );
}

#[test]
fn terminal_cleanup_matching_late_retirement_still_acknowledges_original_grant_after_sql_loss() {
    let mut f = Fixture::new("terminal-cleanup-action-late-retire", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut d = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Never published")),
    );
    f.drive(&mut d, |d| d.action.is_some());
    d.cancel();
    let (local, request) = d.next(f.app()).unwrap();
    assert!(matches!(request, w::Request::Action(a::Request::Retire(_))));
    // Actual SQL completes, but the frontend observes fatal status before this
    // matching terminal delivery. No actual worker crash is injected here.
    let completion = f.request(CollectionClient::Actions, request);
    d.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(d.intent.is_some() && d.action.is_some() && d.pending.is_some());
    let CollectionPayload::Action(response) = completion.result.unwrap() else {
        panic!()
    };
    d.action(local, &response).unwrap();
    assert!(d.action.is_none());
    f.drive(&mut d, Driver::done);
    assert_eq!(d.result, Some(QueueOutcome::Superseded));
    assert_eq!(f.count(), 0);
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn terminal_cleanup_sql_loss_before_capture_retires_only_original_preparation_grant() {
    let mut f = Fixture::new("terminal-cleanup-action-no-sql-owner", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut d = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Never published")),
    );
    d.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(d.action.is_none() && !d.owns_capture && d.pending.is_none());
    // No capture/action was requested; only the affine grant is acknowledged.
    let start = Instant::now();
    while !d.done() {
        assert!(d.next(f.app()).is_none());
        while let Some(ack) = f.app().take_queue_acknowledgment() {
            d.acknowledge(ack);
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
    assert_eq!(d.result, Some(QueueOutcome::Superseded));
    assert_eq!(f.count(), 0);
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn terminal_cleanup_sql_free_return_retries_exact_retired_command_after_one_busy_or_full() {
    use kouphonic::application::CommandAdmission;
    for (label, refusal) in [
        ("busy", CommandAdmission::Busy),
        ("full", CommandAdmission::Full),
    ] {
        let mut f = Fixture::new(&format!("terminal-cleanup-handoff-{label}"), 1, false);
        let scope = f.songs_scope();
        let intent = f
            .app()
            .begin_queue_preparation(PreparedDestination::CreatePlaylist)
            .unwrap();
        let original = intent.ticket();
        let mut d = Driver::new(
            intent,
            Input::Track {
                scope,
                track: TrackId::new(1).unwrap(),
            },
            a::Destination::CreatePlaylist(name("Never published")),
        );
        d.terminal_wakeup(TerminalWake::SqlUnavailable);
        // Controlled facade refusal before execution. No Application mutex,
        // mailbox or queue policy is changed by this cfg(test)-only injection.
        d.handoff_refusal = Some(refusal);
        assert!(d.next(f.app()).is_none());
        assert_eq!(d.phase, Phase::Handoff);
        assert!(d.intent.is_none() && d.pending.is_none() && d.result.is_none());
        assert!(
            matches!(d.returned.as_deref(), Some(QueueCommand::PreparationRetired(i)) if i.ticket() == original)
        );
        assert!(f.app().take_queue_acknowledgment().is_none());
        assert!(!f.app().queue_preparation_cleanup_status().unwrap());
        // No second Closing/Retry/SqlUnavailable wake is supplied. Only next
        // and actual acknowledgments may complete the original grant return.
        let start = Instant::now();
        while !d.done() {
            assert!(d.next(f.app()).is_none(), "No SQL request is permitted");
            while let Some(ack) = f.app().take_queue_acknowledgment() {
                assert_eq!(ack.ticket, original);
                d.acknowledge(ack);
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
        assert_eq!(d.ticket(), original);
        assert_eq!(d.result, Some(QueueOutcome::Superseded));
        assert!(d.returned.is_none() && d.intent.is_none());
        assert_eq!(f.count(), 0);
        f.request(
            CollectionClient::Table,
            w::Request::Selection(s::Request::RetireScope(scope)),
        );
    }
}

#[test]
fn terminal_cleanup_sql_loss_never_retries_a_returned_publication() {
    let mut f = Fixture::new("terminal-cleanup-returned-publication", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut d = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Never published")),
    );
    f.drive(&mut d, |d| d.phase == Phase::Handoff);
    d.handoff_refusal = Some(kouphonic::application::CommandAdmission::Busy);
    assert!(d.next(f.app()).is_none());
    assert!(matches!(
        d.returned.as_deref(),
        Some(QueueCommand::PreparedAction { .. })
    ));
    d.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(d.returned.is_none() && d.intent.is_some() && d.action.is_some());
    for _ in 0..20 {
        assert!(d.next(f.app()).is_none());
    }
    assert!(d.result.is_none());
    assert_eq!(f.count(), 0);
    // Fixture-only exact cleanup on the still-live real SQL owner. This does
    // not resolve the frontend's injected SQL loss or manufacture its result.
    f.request(
        CollectionClient::QueueDisplay,
        w::Request::Action(a::Request::Retire(d.action.unwrap())),
    );
    f.retired_intent(d.intent.take().unwrap());
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn inactive_create_uses_explicit_prepared_receipt_and_exact_ack_after_scope_transfer() {
    let mut f = Fixture::new("collection-driver-inactive-create", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let ticket = intent.ticket();
    f.until(|| f.app().queue_preparation_ready(ticket));
    let capture = match f
        .request(
            CollectionClient::Table,
            w::Request::Selection(s::Request::OpenCapture {
                token: scope,
                kind: s::CaptureKind::SingleRow(TrackId::new(1).unwrap()),
            }),
        )
        .result
        .unwrap()
    {
        CollectionPayload::Selection(s::Response::Capture(capture)) => capture,
        _ => panic!(),
    };
    let mut driver = Driver::new(
        intent,
        Input::MenuTrack {
            capture,
            serial: 77,
        },
        a::Destination::CreatePlaylist(name("Generated destination")),
    );
    f.drive(&mut driver, |d| d.action.is_some());
    assert_eq!(driver.transferred_menu, Some(77));
    assert!(!driver.owns_capture);
    assert!(driver.capture.is_none());
    assert!(matches!(
        f.request(
            CollectionClient::Table,
            w::Request::Selection(s::Request::RetireScope(scope))
        )
        .result
        .unwrap(),
        CollectionPayload::Selection(s::Response::Done)
    ));
    f.drive(&mut driver, |d| d.phase == Phase::Prepared);
    assert!(driver.prepared.is_none());
    assert!(driver.intent.is_some());
    assert_eq!(f.count(), 0);
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Prepared(_))
    ));
    f.apply(&mut driver, local, request);
    assert!(driver.prepared.is_some());
    assert_eq!(f.count(), 0);
    f.drive(&mut driver, Driver::done);
    assert_eq!(driver.result, Some(QueueOutcome::Completed));
    assert!(
        f.acknowledgments
            .iter()
            .any(|ack| ack.ticket == ticket && ack.outcome == QueueOutcome::Completed)
    );
    assert_eq!(f.count(), 1);
    let snapshot = latest_snapshot(f.app());
    assert!(snapshot.playing.is_none());
    assert!(snapshot.queues.selected.is_none());
    let stamp = match f
        .request(
            CollectionClient::Catalog,
            w::Request::Playlists { after: None },
        )
        .result
        .unwrap()
    {
        CollectionPayload::Catalog { rows, .. } => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].name.as_ref(), "Generated destination");
            rows[0].stamp
        }
        _ => panic!(),
    };
    match f
        .request(
            CollectionClient::QueueDisplay,
            w::Request::Members { stamp, after: None },
        )
        .result
        .unwrap()
    {
        CollectionPayload::Members { rows, .. } => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].track, TrackId::new(1).unwrap());
        }
        _ => panic!(),
    }
    assert!(
        !f._root
            .paths
            .data_dir()
            .join("queue-operation.json")
            .exists()
    );
}

#[test]
fn newer_stop_retires_admitted_union_before_another_bulk_step() {
    let mut f = Fixture::new("collection-driver-superseded", 300, true);
    let scope = f.playlist_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut driver = Driver::new(
        intent,
        Input::Playlists {
            scope,
            kind: p::CaptureKind::SingleRow(f.source_playlist.unwrap()),
            order: PlaylistOrder::Stored,
        },
        a::Destination::CreatePlaylist(name("Must not publish")),
    );
    f.drive(&mut driver, |d| d.action.is_some());
    assert_eq!(driver.phase, Phase::Continue);
    assert!(matches!(
        f.request(
            CollectionClient::Playlists,
            w::Request::PlaylistsSelection(p::Request::RetireScope(scope))
        )
        .result
        .unwrap(),
        CollectionPayload::PlaylistsSelection(p::Response::Done)
    ));
    f.app().try_command(Command::Stop).unwrap();
    f.until(|| {
        !f.app()
            .queue_preparation_current(driver.intent.as_ref().unwrap())
    });
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(request, w::Request::Action(a::Request::Retire(_))));
    f.apply(&mut driver, local, request);
    f.drive(&mut driver, Driver::done);
    assert_eq!(driver.result, Some(QueueOutcome::Superseded));
    assert_eq!(f.count(), 1);
    assert!(latest_snapshot(f.app()).playing.is_none());
}

#[test]
fn cancel_after_confirmed_handoff_rejection_recovers_intent_and_retires_instead_of_publishing() {
    let mut f = Fixture::new("collection-driver-rejected-handoff", 1, false);
    let scope = f.songs_scope();
    // Deliberate destination-kind mismatch makes the real facade reject the
    // completion without executing it and return the owning affine command.
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreateQueue)
        .unwrap();
    let mut driver = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Rejected destination")),
    );
    f.drive(&mut driver, |d| d.phase == Phase::Handoff);
    assert!(driver.prepared.is_some());
    assert!(driver.next(f.app()).is_none());
    assert!(driver.returned.is_some());
    assert!(driver.intent.is_none());
    driver.cancel();
    assert!(driver.returned.is_none());
    assert!(driver.intent.is_some());
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(request, w::Request::Action(a::Request::Retire(_))));
    f.apply(&mut driver, local, request);
    f.drive(&mut driver, Driver::done);
    assert_eq!(driver.result, Some(QueueOutcome::Superseded));
    assert_eq!(f.count(), 0);
    assert!(latest_snapshot(f.app()).queues.rows.is_empty());
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn repeated_terminal_failure_stops_until_explicit_readback_retry() {
    let mut f = Fixture::new("collection-driver-terminal-failure", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut driver = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Cancelled")),
    );
    f.drive(&mut driver, |d| d.action.is_some());
    driver.cancel();
    // Inject delivery failures into the controller; SQL itself is unchanged.
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(request, w::Request::Action(a::Request::Retire(_))));
    driver.failed(local, "Generated retirement delivery failure".into());
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    f.apply(&mut driver, local, request);
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(request, w::Request::Action(a::Request::Retire(_))));
    driver.failed(
        local,
        "Generated repeated retirement delivery failure".into(),
    );
    assert!(driver.blocked());
    driver.retry_terminal().unwrap();
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    driver.failed(local, "Generated readback failure".into());
    assert!(driver.blocked());
    for _ in 0..20 {
        assert!(driver.next(f.app()).is_none());
    }
    assert!(driver.action.is_some());
    assert!(driver.intent.is_some());
    assert!(driver.result.is_none());
    driver.retry_terminal().unwrap();
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    f.apply(&mut driver, local, request);
    f.drive(&mut driver, Driver::done);
    assert_eq!(driver.result, Some(QueueOutcome::Superseded));
    assert_eq!(f.count(), 0);
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn not_retained_stays_unresolved_without_automatic_retire_or_replay() {
    let mut f = Fixture::new("collection-driver-not-retained", 1, false);
    let scope = f.songs_scope();
    let intent = f
        .app()
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let mut driver = Driver::new(
        intent,
        Input::Track {
            scope,
            track: TrackId::new(1).unwrap(),
        },
        a::Destination::CreatePlaylist(name("Unresolved")),
    );
    f.drive(&mut driver, |d| d.action.is_some());
    driver.cancel();
    let (local, _) = driver.next(f.app()).unwrap();
    driver.failed(local, "Generated retirement delivery failure".into());
    let (local, request) = driver.next(f.app()).unwrap();
    assert!(matches!(
        request,
        w::Request::Action(a::Request::Outcome(_))
    ));
    // Active generation pins normally prevent this result; inject it to verify
    // the defensive unresolved-receipt branch, not a real reclamation failure.
    assert!(
        driver
            .action(local, &a::Response::Outcome(SnapshotOutcome::NotRetained))
            .is_err()
    );
    assert!(driver.blocked());
    assert_eq!(
        driver.observed_outcome(),
        Some(SnapshotOutcome::NotRetained)
    );
    assert!(driver.retry_terminal().is_err());
    for _ in 0..20 {
        assert!(driver.next(f.app()).is_none());
    }
    assert!(driver.result.is_none());
    assert_eq!(f.count(), 0);
    // Test-only cleanup observes the actual retained SQL owner separately. It
    // does not change the driver's unresolved outcome or claim UI completion.
    let token = driver.action.unwrap();
    assert!(matches!(
        f.request(
            CollectionClient::QueueDisplay,
            w::Request::Action(a::Request::Retire(token))
        )
        .result
        .unwrap(),
        CollectionPayload::Action(a::Response::Outcome(SnapshotOutcome::Retired(None)))
    ));
    f.retired_intent(driver.intent.take().unwrap());
    assert!(driver.blocked());
    assert!(driver.result.is_none());
    f.request(
        CollectionClient::Table,
        w::Request::Selection(s::Request::RetireScope(scope)),
    );
}

#[test]
fn native06_completed_capture_capacity_requires_retirement_reclaim() {
    for reclaim_after_retirement in [false, true] {
        let mut f = Fixture::new("native06-retired-capture-capacity", 1, false);
        let scope = f.songs_scope();
        let mut results = Vec::new();
        for index in 0..4 {
            let capture = f.request(
                CollectionClient::Table,
                w::Request::Selection(s::Request::OpenCapture {
                    token: scope,
                    kind: s::CaptureKind::SingleRow(TrackId::new(1).unwrap()),
                }),
            );
            let token = match capture.result {
                Ok(CollectionPayload::Selection(s::Response::Capture(token))) => token,
                Err(error) => {
                    assert_eq!(capture.policy, Some(CollectionError::Busy));
                    assert!(capture.admission.is_none());
                    assert_eq!(
                        error.as_ref(),
                        CollectionError::Busy.to_string()
                    );
                    results.push(format!("capture {}: {error}", index + 1));
                    break;
                }
                other => panic!("unexpected capture {other:?}"),
            };
            let intent = f
                .app()
                .begin_queue_preparation(PreparedDestination::CreateQueue)
                .unwrap();
            let mut driver = Driver::new(
                intent,
                Input::MenuTrack {
                    capture: token,
                    serial: index + 1,
                },
                a::Destination::CreateQueue(name(&format!("Generated {}", index + 1))),
            );
            // The real root remaps driver-local identities. This direct fixture
            // reserves disjoint values for successive drivers on one client.
            driver.serial = f.local + 100;
            f.drive(&mut driver, Driver::done);
            f.local = driver.serial + 100;
            assert_eq!(driver.result, Some(QueueOutcome::Completed));
            results.push(format!("capture {}: Completed", index + 1));
            if reclaim_after_retirement {
                // Proposed root handoff, exercised through existing sole router.
                // Each response is consumed before one further bounded request.
                loop {
                    let completion = f.request(
                        CollectionClient::Table,
                        w::Request::Selection(s::Request::Reclaim),
                    );
                    let Ok(CollectionPayload::Selection(s::Response::Reclaimed(progress))) =
                        completion.result
                    else {
                        panic!("cleanup reply");
                    };
                    assert!(progress.removed_rows <= 128);
                    if !progress.pending {
                        break;
                    }
                }
            }
        }
        println!(
            "native06 Application reproduction, explicit cleanup={reclaim_after_retirement}: {results:?}"
        );
        f.request(
            CollectionClient::Table,
            w::Request::Selection(s::Request::RetireScope(scope)),
        );
        loop {
            let result = f.request(
                CollectionClient::Table,
                w::Request::Selection(s::Request::Reclaim),
            );
            if matches!(result.result,Ok(CollectionPayload::Selection(s::Response::Reclaimed(p))) if !p.pending)
            {
                break;
            }
        }
        let completed = results
            .iter()
            .filter(|s| s.ends_with(": Completed"))
            .count();
        assert_eq!(
            completed,
            if reclaim_after_retirement { 4 } else { 3 },
            "{results:?}"
        );
        // snapshot() is nonblocking; a transient publication lock is not a
        // missing owner result. Keep the existing bounded fixture wait.
        let started = Instant::now();
        let snapshot = loop {
            if let Some(snapshot) = f.app().snapshot() {
                break snapshot;
            }
            assert!(started.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        };
        assert_eq!(snapshot.queues.rows.len(), completed);
        assert!(snapshot.playing.is_none());
        assert!(snapshot.error.is_none());
    }
}

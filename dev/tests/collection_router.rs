//! Real application collection route on generated databases; no desktop/audio device.
use super::*;
use crate::{
    database::Database,
    query::{Direction, Query},
    test_support::Sandbox,
};
use std::time::{Duration, Instant};
#[test]
fn artwork_ready_producer_shares_affine_transport_and_late_producer_cannot_revive_it() {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let wake = Arc::new(ContinuationWake { alive: AtomicBool::new(true), state: AtomicU8::new(0),
        post: Box::new(move |delivery| tx.try_send(delivery).is_ok()) });
    let subscription = CollectionContinuationSubscription(wake);
    let ready = subscription.signal_callback();
    ready(); ready();
    let first = rx.try_recv().unwrap(); assert!(rx.try_recv().is_err());
    assert!(subscription.take_pending(), "fallback consumes work, never the undelivered event");
    ready(); assert!(rx.try_recv().is_err()); assert!(first.delivered());
    assert!(subscription.begin_service());
    ready(); let next = rx.try_recv().unwrap();
    drop(subscription); assert!(!next.delivered()); ready(); assert!(rx.try_recv().is_err());
}

thread_local! {
    static BEFORE_PAGE_RESERVATION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}
pub(super) fn before_page_reservation() {
    let callback = BEFORE_PAGE_RESERVATION.with(|slot| slot.borrow_mut().take());
    if let Some(callback) = callback {
        callback();
    }
}
struct ReservationHook;
impl ReservationHook {
    fn arm(callback: impl FnOnce() + 'static) -> Self {
        BEFORE_PAGE_RESERVATION.with(|slot| {
            assert!(slot.borrow().is_none());
            *slot.borrow_mut() = Some(Box::new(callback));
        });
        Self
    }
}
impl Drop for ReservationHook {
    fn drop(&mut self) {
        BEFORE_PAGE_RESERVATION.with(|slot| slot.borrow_mut().take());
    }
}

#[test]
fn feedback_reclaim_router_proof_requires_exact_request_and_plain_sql_error() {
    let error = crate::database::tests::playlist_reclaim_rollback_error();
    assert!(reclaim_rolled_back(true, &error));
    assert!(!reclaim_rolled_back(false, &error));
    for error in [
        crate::worker::LibraryError::Io(std::io::Error::other("Generated I/O failure")),
        crate::worker::LibraryError::RuntimeCleanup {
            primary: Some(Box::new(error)),
            cleanup: None,
        },
        crate::worker::LibraryError::Closed,
        crate::worker::LibraryError::WorkerPanicked,
    ] {
        assert!(!reclaim_rolled_back(true, &error));
    }
    let mut h = Harness::new(0);
    let completion = h.request(
        CollectionClient::Playlists,
        1,
        w::Request::PlaylistsSelection(playlists::Request::Reclaim),
    );
    assert!(completion.result.is_ok() && !completion.reclaim_rolled_back);
}
struct Harness {
    app: Arc<Application>,
    owner: Owner,
    _root: Sandbox,
}
impl Harness {
    fn new(rows: usize) -> Self {
        let root = Sandbox::new("collection-router");
        let db = Database::open(root.paths.clone()).unwrap();
        crate::database::tests::seed(&db, rows).unwrap();
        db.close().unwrap();
        let owner = super::super::tests::owner(&root);
        let app = Arc::new(Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        });
        let mut h = Self {
            app,
            owner,
            _root: root,
        };
        for _ in 0..20 {
            h.tick();
        }
        h
    }
    fn tick(&mut self) {
        for _ in 0..ACTION_CAPACITY {
            let command = self.owner.shared.commands.lock().unwrap().pop_front();
            if let Some((action, command)) = command {
                self.owner.process_command(action, command)
            } else {
                break;
            }
        }
        self.owner.metadata_save_tick();
        let ready = self.owner.collection_tick();
        self.owner.publish();
        if ready {
            self.owner.notify_collection_continuation();
        }
    }
    fn until<T>(&mut self, mut f: impl FnMut(&mut Self) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            self.tick();
            if let Some(value) = f(self) {
                return value;
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "router timeout: {:?}",
                self.owner.view.error
            );
            std::thread::yield_now();
        }
    }
    fn request(
        &mut self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
    ) -> CollectionCompletion {
        self.app
            .try_collection_request(client, local, request)
            .unwrap();
        self.until(|h| h.app.take_collection_completion())
    }
    fn field_proof(&mut self) -> FieldActionProof {
        self.until(|h| h.app.snapshot().and_then(|view| view.fields.action_proof()))
    }
    fn field_request(
        &mut self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
    ) -> CollectionCompletion {
        // This call creates fresh fixture intent after the real mirror ACK.
        // Never renew a rejected/retained request or synthesize its proof.
        let proof = self.field_proof();
        self.app
            .try_field_collection_request(client, local, request, proof)
            .unwrap();
        self.until(|h| h.app.take_collection_completion())
    }
    fn scope(&mut self) -> selection::ScopeToken {
        match self
            .field_request(
                CollectionClient::Table,
                1,
                w::Request::Selection(selection::Request::OpenScope {
                    source: selection::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
                    query_epoch: 1,
                    display_epoch: 1,
                }),
            )
            .result
            .unwrap()
        {
            CollectionPayload::Selection(selection::Response::Scope { token, .. }) => token,
            _ => panic!(),
        }
    }
    fn prepare(
        &mut self,
        destination: PreparedDestination,
        sql: actions::Destination,
    ) -> (PreparationIntent, actions::PreparedAction) {
        let scope = self.scope();
        let intent = self.app.begin_queue_preparation(destination).unwrap();
        let ticket = intent.ticket();
        self.until(|h| h.app.queue_preparation_ready(ticket).then_some(()));
        let capture = match self
            .field_request(
                CollectionClient::Table,
                2,
                w::Request::Selection(selection::Request::OpenCapture {
                    token: scope,
                    kind: selection::CaptureKind::SingleRow(crate::query::TrackId::new(1).unwrap()),
                }),
            )
            .result
            .unwrap()
        {
            CollectionPayload::Selection(selection::Response::Capture(token)) => token,
            _ => panic!(),
        };
        let action = match self
            .request(
                CollectionClient::Actions,
                1,
                w::Request::Action(actions::Request::Admit {
                    capture,
                    destination: sql,
                }),
            )
            .result
            .unwrap()
        {
            CollectionPayload::Action(actions::Response::Admitted(token)) => token,
            _ => panic!(),
        };
        let mut local = 2;
        for _ in 0..20 {
            let response = self
                .request(
                    CollectionClient::Actions,
                    local,
                    w::Request::Action(actions::Request::Continue(action)),
                )
                .result
                .unwrap();
            local += 1;
            if matches!(
                response,
                CollectionPayload::Action(actions::Response::Progress {
                    phase: actions::Phase::Prepared,
                    ..
                })
            ) {
                let response = self
                    .request(
                        CollectionClient::Actions,
                        local,
                        w::Request::Action(actions::Request::Prepared(action)),
                    )
                    .result
                    .unwrap();
                let CollectionPayload::Action(actions::Response::Prepared(prepared)) = response
                else {
                    panic!("Missing prepared receipt")
                };
                return (intent, prepared);
            }
        }
        panic!("Preparation exceeded its finite fixture steps");
    }
}
#[test]
fn frontend_refusal_retains_request_clients_have_distinct_local_sequences_and_close_drains() {
    let app = Application {
        shared: super::super::tests::shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    assert!(
        app.try_collection_request(CollectionClient::Table, 1, w::Request::State)
            .is_ok()
    );
    let (error, request) = app
        .try_collection_request(CollectionClient::Table, 2, w::Request::PlaylistCount)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Full);
    assert!(matches!(*request, w::Request::PlaylistCount));
    assert!(
        app.try_collection_request(CollectionClient::Catalog, 1, w::Request::PlaylistCount)
            .is_ok()
    );
    app.begin_collection_close();
    let (error, request) = app
        .try_collection_request(CollectionClient::Display, 1, w::Request::State)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Closed);
    assert!(matches!(*request, w::Request::State));
    assert!(
        app.try_collection_request(CollectionClient::Display, 1, w::Request::Reclaim)
            .is_ok()
    );
    assert!(!app.collection_close_ready());
}

#[test]
fn router_fixture_current_proof_fences_fresh_intent_without_blocking_original_progress() {
    let mut h = Harness::new(1);
    let scope = h.scope();
    let original = h.field_proof();
    let open = || {
        w::Request::Selection(selection::Request::OpenScope {
            source: selection::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
            query_epoch: 2,
            display_epoch: 2,
        })
    };
    let (error, request) = h
        .app
        .try_collection_request(CollectionClient::Table, 50, open())
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Superseded);
    assert!(matches!(
        *request,
        w::Request::Selection(selection::Request::OpenScope { .. })
    ));
    let baseline = h.app.snapshot().unwrap().metadata.saved.registry().unwrap();
    let mut draft = baseline.clone();
    draft.fields[1].width += 1;
    let gate = h.owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    h.app
        .try_save_fields_with_proof(draft, baseline, 7101, original)
        .unwrap();
    let (error, _) = h
        .app
        .try_field_collection_request(CollectionClient::Table, 50, open(), original)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Superseded);
    // The original scope remains valid while the saved document is fenced.
    let completion = h.request(
        CollectionClient::Display,
        1,
        w::Request::Selection(selection::Request::BuildScope(scope)),
    );
    assert!(matches!(
        completion.result,
        Ok(CollectionPayload::Selection(selection::Response::Progress(
            _
        )))
    ));
    assert!(!h.app.snapshot().unwrap().fields.actions_current());
    drop(completion);
    let retired = h.request(
        CollectionClient::Table,
        2,
        w::Request::Selection(selection::Request::RetireScope(scope)),
    );
    assert!(matches!(
        retired.result,
        Ok(CollectionPayload::Selection(selection::Response::Done))
    ));
    drop(retired);
    drop(hold);
    let current = h.field_proof();
    assert_ne!(current, original);
    let view = h.app.snapshot().unwrap();
    assert_eq!(view.metadata.save_request, 7101);
    assert!(view.metadata.save_durable);
    let (error, _) = h
        .app
        .try_field_collection_request(CollectionClient::Table, 50, open(), original)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Superseded);
    h.app
        .try_field_collection_request(CollectionClient::Table, 50, open(), current)
        .unwrap();
    let completion = h.until(|h| h.app.take_collection_completion());
    assert_eq!(
        completion.local_ticket, 50,
        "Rejected proofs must not consume the local ticket"
    );
    assert!(matches!(
        completion.result,
        Ok(CollectionPayload::Selection(
            selection::Response::Scope { .. }
        ))
    ));
}
#[test]
fn actual_router_interleaves_queue_and_clients_without_consuming_a_wrong_reply() {
    let mut h = Harness::new(3);
    h.app.try_queue_command(QueueCommand::Refresh).unwrap();
    h.app
        .try_collection_request(CollectionClient::Table, 1, w::Request::PlaylistCount)
        .unwrap();
    h.app
        .try_collection_request(CollectionClient::Catalog, 1, w::Request::State)
        .unwrap();
    let first = h.until(|h| h.app.take_collection_completion());
    let second = h.until(|h| h.app.take_collection_completion());
    assert_eq!(first.client, CollectionClient::Table);
    assert_eq!(second.client, CollectionClient::Catalog);
    assert_eq!(first.local_ticket, 1);
    assert_eq!(second.local_ticket, 1);
    assert!(matches!(first.result, Ok(CollectionPayload::Number(0))));
    assert!(matches!(second.result, Ok(CollectionPayload::State(_))));
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
}
#[test]
fn projection_budget_precedes_sql_and_rich_page_owns_its_copy() {
    let mut h = Harness::new(260);
    let scope = h.scope();
    let budget = h.app.collection_page_budget();
    let held: Vec<_> = (0..4).map(|_| budget.reserve().unwrap()).collect();
    h.app
        .try_collection_request(
            CollectionClient::Display,
            1,
            w::Request::Selection(selection::Request::RichPage {
                token: scope,
                start: 0,
            }),
        )
        .unwrap();
    for _ in 0..10 {
        h.tick();
    }
    {
        let mailbox = h.app.shared.collections.lock().unwrap();
        assert!(mailbox.waiting.is_none());
        assert_eq!(mailbox.inbox.len(), 1);
    }
    drop(held);
    let mut result = h.until(|h| h.app.take_collection_completion());
    assert!(result.admission.is_none());
    // Sorted preparation may require several bounded worker turns.
    let mut local = 2;
    while matches!(
        result.result,
        Ok(CollectionPayload::Selection(
            selection::Response::RichProgress { .. }
        ))
    ) {
        result = h.request(
            CollectionClient::Display,
            local,
            w::Request::Selection(selection::Request::RichPage {
                token: scope,
                start: 0,
            }),
        );
        local += 1;
    }
    let CollectionPayload::Rich {
        page,
        positions,
        stamp,
        ..
    } = result.result.unwrap()
    else {
        panic!()
    };
    assert_eq!(page.rows().len(), 128);
    assert_eq!(positions.len(), 128);
    assert_eq!(stamp.token, scope);
    assert_eq!(budget.metrics().used_slots, 1);
    assert!(!page.rows()[0].title().is_empty());
    drop(page);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn router_requeue_concurrent_admission_preserves_fifo_busy_slots_and_seven_backings() {
    let mut h = Harness::new(0);
    h.field_proof();
    h.until(|h| (!h.owner.view.queues.busy && !h.owner.queue_collection_waiting()).then_some(()));
    let budget = h.app.collection_page_budget();
    let held: Vec<_> = (0..4).map(|_| budget.reserve().unwrap()).collect();
    let clients = [
        CollectionClient::Catalog,
        CollectionClient::Table,
        CollectionClient::Display,
        CollectionClient::Playlists,
    ];
    for (index, client) in clients.into_iter().enumerate() {
        h.app
            .try_collection_request(
                client,
                41 + index as u64,
                if index == 0 {
                    w::Request::Playlists { after: None }
                } else {
                    w::Request::State
                },
            )
            .unwrap();
    }
    {
        let mailbox = h.app.shared.collections.lock().unwrap();
        assert_eq!((mailbox.inbox.len(), mailbox.inbox.capacity()), (4, 4));
        assert!(mailbox.waiting.is_none());
    }
    let producer = h.app.clone();
    let entered = Arc::new(AtomicBool::new(false));
    let observed = entered.clone();
    let owner_thread = thread::current().id();
    let hook = ReservationHook::arm(move || {
        {
            let mailbox = producer.shared.collections.lock().unwrap();
            assert_eq!((mailbox.inbox.len(), mailbox.inbox.capacity()), (3, 4));
            assert!(mailbox.busy[CollectionClient::Catalog as usize]);
        }
        thread::spawn(move || {
            assert_ne!(thread::current().id(), owner_thread);
            producer
                .try_collection_request(CollectionClient::Actions, 45, w::Request::State)
                .unwrap();
        })
        .join()
        .unwrap();
        observed.store(true, Ordering::Release);
    });
    h.owner.collection_tick(); // Actual failed budget reservation and original reinsertion.
    assert!(entered.load(Ordering::Acquire));
    drop(hook);
    let expected = [
        (CollectionClient::Catalog, 41),
        (CollectionClient::Table, 42),
        (CollectionClient::Display, 43),
        (CollectionClient::Playlists, 44),
        (CollectionClient::Actions, 45),
    ];
    {
        let mailbox = h.app.shared.collections.lock().unwrap();
        assert_eq!(mailbox.inbox.len(), 5);
        assert_eq!(
            mailbox.inbox.capacity(),
            CLIENTS,
            "Budget rollback must share fresh-admission growth; standard push_front rounds four slots to eight"
        );
        assert!(
            mailbox.waiting.is_none(),
            "Budget refusal precedes SQL dispatch"
        );
        assert_eq!(
            mailbox
                .inbox
                .iter()
                .map(|s| (s.client, s.local))
                .collect::<Vec<_>>(),
            expected
        );
        for (client, local) in expected {
            assert!(mailbox.busy[client as usize]);
            assert_eq!(mailbox.last_local[client as usize], local);
        }
    }
    assert_eq!(budget.metrics().used_slots, 4);
    let (error, request) = h
        .app
        .try_collection_request(CollectionClient::Catalog, 46, w::Request::State)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Full);
    assert!(matches!(*request, w::Request::State));
    drop(held);
    for (client, local) in expected {
        let completion = h.until(|h| h.app.take_collection_completion());
        assert_eq!(
            (completion.client, completion.local_ticket),
            (client, local)
        );
        assert!(completion.result.is_ok(), "{completion:?}");
        drop(completion);
    }
    {
        let mailbox = h.app.shared.collections.lock().unwrap();
        assert!(mailbox.inbox.is_empty() && mailbox.waiting.is_none());
        assert!(mailbox.busy.iter().all(|busy| !busy));
        assert_eq!(mailbox.inbox.capacity(), CLIENTS);
    }
    assert_eq!(budget.metrics().used_slots, 0);
    h.app.request_close();
    h.owner.run();
    assert!(h.owner.view.shutdown_error.is_none());
}
#[test]
fn catalog_projection_lease_survives_completion_and_old_sql_reply() {
    let mut h = Harness::new(0);
    let completion = h.request(
        CollectionClient::Catalog,
        1,
        w::Request::CreatePlaylist(CollectionName::new("Same name 音楽").unwrap()),
    );
    assert!(matches!(completion.result, Ok(CollectionPayload::Stamp(_))));
    let mut completion = h.request(
        CollectionClient::Catalog,
        2,
        w::Request::Playlists { after: None },
    );
    let lease = completion.lease.take().unwrap();
    let CollectionPayload::Catalog { rows, .. } = completion.result.unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name.as_ref(), "Same name 音楽");
    assert_eq!(h.app.collection_page_budget().metrics().used_slots, 1);
    drop(rows);
    drop(lease);
    assert_eq!(h.app.collection_page_budget().metrics().used_slots, 0);
}
#[test]
fn delete_record_controls_are_exact_durable_and_preserve_changed_or_malformed_bytes() {
    let mut h = Harness::new(0);
    let receipt = crate::collections::playlists::DeleteReceipt::new(7).unwrap();
    h.app
        .try_collection_control(1, CollectionControl::ReadDeleteRecord)
        .unwrap();
    let result = h.until(|h| h.app.take_collection_completion());
    assert!(result.control);
    assert!(matches!(
        result.result,
        Ok(CollectionPayload::DeleteRecord(None))
    ));
    h.app
        .try_collection_control(2, CollectionControl::WriteDeleteRecord(receipt))
        .unwrap();
    let result = h.until(|h| h.app.take_collection_completion());
    assert!(matches!(result.result,Ok(CollectionPayload::DeleteRecord(Some(r)))if r==receipt));
    let path = h._root.paths.data_dir().join("playlist-deletion.json");
    let original = std::fs::read(&path).unwrap();
    h.app
        .try_collection_control(3, CollectionControl::WriteDeleteRecord(receipt))
        .unwrap();
    assert!(
        h.until(|h| h.app.take_collection_completion())
            .result
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::write(&path, b"malformed").unwrap();
    h.app
        .try_collection_control(4, CollectionControl::ClearDeleteRecord(receipt))
        .unwrap();
    assert!(
        h.until(|h| h.app.take_collection_completion())
            .result
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"malformed");
    std::fs::write(&path, &original).unwrap();
    h.app
        .try_collection_control(5, CollectionControl::ReadDeleteRecord)
        .unwrap();
    assert!(
        h.until(|h| h.app.take_collection_completion())
            .result
            .is_ok()
    );
    h.app
        .try_collection_control(6, CollectionControl::ClearDeleteRecord(receipt))
        .unwrap();
    assert!(matches!(
        h.until(|h| h.app.take_collection_completion()).result,
        Ok(CollectionPayload::DeleteRecord(None))
    ));
    assert!(!path.exists());
}
#[test]
fn prepared_create_playlist_uses_original_ticket_journal_and_never_selects_or_plays() {
    let mut h = Harness::new(3);
    let before = h.owner.view.queues.selected;
    let epoch = h.owner.epoch;
    let (intent, prepared) = h.prepare(
        PreparedDestination::CreatePlaylist,
        actions::Destination::CreatePlaylist(CollectionName::new("Created with songs").unwrap()),
    );
    let ticket = intent.ticket();
    assert!(h.app.queue_preparation_current(&intent));
    assert_eq!(
        h.app.complete_queue_preparation(intent, prepared).unwrap(),
        ticket
    );
    let ack = h.until(|h| {
        while let Some(ack) = h.app.take_queue_acknowledgment() {
            if ack.ticket == ticket {
                return Some(ack);
            }
        }
        None
    });
    assert_eq!(ack.outcome, QueueOutcome::Completed);
    assert_eq!(h.owner.view.queues.selected, before);
    assert_eq!(h.owner.epoch, epoch);
    assert!(h.owner.view.playing.is_none());
    assert!(
        !h._root
            .paths
            .data_dir()
            .join("queue-operation.json")
            .exists()
    );
    assert!(matches!(
        h.request(CollectionClient::Catalog, 1, w::Request::PlaylistCount)
            .result,
        Ok(CollectionPayload::Number(1))
    ));
}
#[test]
fn superseded_create_is_retired_without_publication_or_replayed_play() {
    let mut h = Harness::new(3);
    let (intent, prepared) = h.prepare(
        PreparedDestination::CreatePlaylist,
        actions::Destination::CreatePlaylist(CollectionName::new("Must not publish").unwrap()),
    );
    let ticket = intent.ticket();
    h.app.try_command(Command::Stop).unwrap();
    assert!(!h.app.queue_preparation_current(&intent));
    h.app.complete_queue_preparation(intent, prepared).unwrap();
    let ack = h.until(|h| {
        while let Some(ack) = h.app.take_queue_acknowledgment() {
            if ack.ticket == ticket {
                return Some(ack);
            }
        }
        None
    });
    assert_eq!(ack.outcome, QueueOutcome::Superseded);
    assert!(matches!(
        h.request(CollectionClient::Catalog, 1, w::Request::PlaylistCount)
            .result,
        Ok(CollectionPayload::Number(0))
    ));
    assert!(h.owner.view.playing.is_none());
}
#[test]
fn mismatched_prepared_creation_kind_retains_affine_intent_and_draft_for_retirement() {
    let mut h = Harness::new(3);
    let (intent, prepared) = h.prepare(
        PreparedDestination::CreateQueue,
        actions::Destination::CreatePlaylist(
            CollectionName::new("Wrong destination kind").unwrap(),
        ),
    );
    let (error, command) = h
        .app
        .complete_queue_preparation(intent, prepared)
        .unwrap_err();
    assert_eq!(error, CommandAdmission::Invalid);
    let QueueCommand::PreparedAction { intent, prepared } = *command else {
        panic!()
    };
    let response = h.request(
        CollectionClient::Actions,
        100,
        w::Request::Action(actions::Request::Retire(prepared.token)),
    );
    assert!(matches!(
        response.result,
        Ok(CollectionPayload::Action(actions::Response::Outcome(
            SnapshotOutcome::Retired(None)
        )))
    ));
    h.app.finish_retired_queue_preparation(intent).unwrap();
}

#[test]
fn exact_ack_delivery_retains_older_completion_after_a_newer_rejection() {
    let mut h = Harness::new(0);
    let mut tickets = Vec::new();
    for i in 0..16 {
        tickets.push(
            h.app
                .try_queue_command(QueueCommand::Create(
                    CollectionName::new(&format!("Queue {i}")).unwrap(),
                ))
                .unwrap(),
        );
    }
    h.tick();
    for i in 16..32 {
        tickets.push(
            h.app
                .try_queue_command(QueueCommand::Create(
                    CollectionName::new(&format!("Queue {i}")).unwrap(),
                ))
                .unwrap(),
        );
    }
    h.tick();
    let first = tickets[0];
    let last = *tickets.last().unwrap();
    let mut found_first = false;
    let mut found_last = false;
    h.until(|h| {
        while let Some(ack) = h.app.take_queue_acknowledgment() {
            found_first |= ack.ticket == first;
            found_last |= ack.ticket == last;
        }
        (found_first && found_last).then_some(())
    });
    assert_eq!(h.owner.view.queues.acknowledgment.unwrap().ticket, last);
    assert_eq!(h.app.queue_acknowledgments_lost(), 0);
}

#[test]
fn close_readiness_waits_for_original_preparation_retirement_marker() {
    let mut h = Harness::new(0);
    let intent = h
        .app
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let ticket = intent.ticket();
    h.until(|h| h.app.queue_preparation_ready(ticket).then_some(()));
    h.app.begin_collection_close();
    assert!(!h.app.collection_close_ready());
    h.app.finish_retired_queue_preparation(intent).unwrap();
    h.until(|h| h.app.collection_close_ready().then_some(()));
    assert_eq!(h.app.take_queue_acknowledgment().unwrap().ticket, ticket);
}

#[test]
fn repeated_receipt_controls_yield_queue_sql_service_opportunities() {
    let mut h = Harness::new(0);
    let ticket = h.app.try_queue_command(QueueCommand::Refresh).unwrap();
    for local in 1..=8 {
        h.app
            .try_collection_control(local, CollectionControl::ReadDeleteRecord)
            .unwrap();
        let completion = h.until(|h| h.app.take_collection_completion());
        assert!(completion.control);
        assert!(completion.result.is_ok());
    }
    let mut observed = false;
    while let Some(ack) = h.app.take_queue_acknowledgment() {
        observed |= ack.ticket == ticket;
    }
    assert!(observed, "Receipt controls starved the queue catalog steps");
}

#[test]
fn continuation_latch_coalesces_clear_races_duplicate_and_original_lifetime() {
    let h = Harness::new(0);
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = posts.clone();
    let shared = Arc::downgrade(&h.app.shared);
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            let shared = shared.upgrade().unwrap();
            assert!(shared.collections.try_lock().is_ok());
            assert!(shared.commands.try_lock().is_ok());
            assert!(shared.snapshot.try_lock().is_ok());
            count.fetch_add(1, Ordering::SeqCst);
            assert!(delivery.delivered());
            true
        })
        .unwrap();
    assert!(matches!(
        h.app.register_collection_continuation(|_| true),
        Err(CommandAdmission::Invalid)
    ));
    h.owner.notify_collection_continuation();
    h.owner.notify_collection_continuation(); // before clear: covered by this turn
    assert_eq!(posts.load(Ordering::SeqCst), 1);
    assert!(subscription.begin_service());
    h.owner.notify_collection_continuation(); // after clear: a genuinely new turn
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    assert!(subscription.pending());
    assert!(subscription.begin_service());
    assert!(!subscription.begin_service()); // duplicate delivery
    drop(subscription);
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    assert!(matches!(
        h.app.register_collection_continuation(|_| true),
        Err(CommandAdmission::Invalid)
    ));
}

#[test]
fn continuation_failed_or_panicking_post_has_no_level_retry() {
    for panics in [false, true] {
        let mut h = Harness::new(0);
        let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = posts.clone();
        let subscription = h
            .app
            .register_collection_continuation(move |_delivery| {
                count.fetch_add(1, Ordering::SeqCst);
                if panics {
                    panic!("Generated event-post failure");
                }
                false
            })
            .unwrap();
        h.owner.notify_collection_continuation();
        assert!(subscription.pending());
        assert!(!subscription.service_ready());
        for _ in 0..100 {
            h.tick();
        }
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        assert!(subscription.take_pending());
        h.owner.notify_collection_continuation();
        let expected = if panics { 1 } else { 2 };
        assert_eq!(posts.load(Ordering::SeqCst), expected);
        subscription.disable();
        h.owner.notify_collection_continuation();
        assert_eq!(posts.load(Ordering::SeqCst), expected);
    }
}

#[test]
fn continuation_exact_provenance_and_post_publish_hint_survives_budget_block() {
    let mut h = Harness::new(1);
    let scope = h.scope();
    for request in [
        selection::Request::ScopePage {
            token: scope,
            after: None,
        },
        selection::Request::RichPage {
            token: scope,
            start: 0,
        },
    ] {
        let request = w::Request::Selection(request);
        assert!(continuation(CollectionClient::Display, &request));
        assert!(!continuation(CollectionClient::Table, &request));
        assert!(!continuation(CollectionClient::QueueDisplay, &request));
    }
    let stamp = match h
        .request(
            CollectionClient::Catalog,
            1,
            w::Request::CreatePlaylist(CollectionName::new("Generated").unwrap()),
        )
        .result
        .unwrap()
    {
        CollectionPayload::Stamp(s) => s,
        _ => panic!(),
    };
    assert!(continuation(
        CollectionClient::QueueDisplay,
        &w::Request::Members { stamp, after: None }
    ));
    assert!(continuation(
        CollectionClient::QueueDisplay,
        &w::Request::RichMembers { stamp, after: None }
    ));
    assert!(continuation(
        CollectionClient::QueueDisplay,
        &w::Request::BeginCount(stamp)
    ));
    assert!(continuation(
        CollectionClient::QueueDisplay,
        &w::Request::BeginRank {
            stamp,
            track: TrackId::new(1).unwrap()
        }
    ));
    assert!(!continuation(
        CollectionClient::Catalog,
        &w::Request::Members { stamp, after: None }
    ));
    assert!(!continuation(CollectionClient::Actions, &w::Request::State));
    h.until(|h| (!h.owner.view.queues.busy && !h.owner.queue_collection_waiting()).then_some(()));
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = posts.clone();
    let shared = Arc::downgrade(&h.app.shared);
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            let shared = shared.upgrade().unwrap();
            assert_eq!(shared.snapshot.try_lock().unwrap().count, 177);
            assert!(shared.collections.try_lock().is_ok());
            count.fetch_add(1, Ordering::SeqCst);
            assert!(delivery.delivered());
            true
        })
        .unwrap();
    h.app
        .try_collection_request(
            CollectionClient::QueueDisplay,
            10,
            w::Request::Members { stamp, after: None },
        )
        .unwrap();
    let admission_begin = Instant::now();
    loop {
        assert!(!h.owner.collection_tick());
        if h.app.shared.collections.lock().unwrap().waiting.is_some() {
            break;
        }
        assert!(admission_begin.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
    let budget = h.app.collection_page_budget();
    let held: Vec<_> = (0..3).map(|_| budget.reserve().unwrap()).collect();
    h.app
        .try_collection_request(
            CollectionClient::Catalog,
            11,
            w::Request::Playlists { after: None },
        )
        .unwrap();
    let begin = Instant::now();
    loop {
        let hint = h.owner.collection_tick();
        if hint {
            assert_eq!(posts.load(Ordering::SeqCst), 0);
            assert_eq!(h.app.shared.collections.lock().unwrap().inbox.len(), 1);
            assert_eq!(budget.metrics().used_slots, 4);
            h.owner.view.count = 177;
            h.owner.publish();
            h.owner.notify_collection_continuation();
            break;
        }
        assert!(begin.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
    assert_eq!(posts.load(Ordering::SeqCst), 1);
    assert!(subscription.begin_service());
    drop(h.app.take_collection_completion().unwrap()); // original lease, no replay
    drop(held);
    h.until(|h| h.app.take_collection_completion());
    for _ in 0..10 {
        h.tick();
    }
    assert_eq!(
        posts.load(Ordering::SeqCst),
        2,
        "Current catalog completion has its own explicit producer"
    );
}

#[test]
fn continuation_active_edges_keep_competing_catalog_and_queue_service() {
    let mut h = Harness::new(260);
    let scope = h.scope();
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = posts.clone();
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            count.fetch_add(1, Ordering::SeqCst);
            assert!(delivery.delivered());
            true
        })
        .unwrap();
    for local in 1..=8 {
        h.until(|h| {
            (!h.owner.view.queues.busy && !h.owner.queue_collection_waiting()).then_some(())
        });
        h.app.try_queue_command(QueueCommand::Refresh).unwrap();
        h.app
            .try_collection_request(
                CollectionClient::Display,
                local,
                w::Request::Selection(selection::Request::RichPage {
                    token: scope,
                    start: 0,
                }),
            )
            .unwrap();
        h.app
            .try_collection_request(CollectionClient::Catalog, local, w::Request::State)
            .unwrap();
        let display = h.until(|h| h.app.take_collection_completion());
        let catalog = h.until(|h| h.app.take_collection_completion());
        assert_eq!(
            (display.client, display.local_ticket),
            (CollectionClient::Display, local)
        );
        assert_eq!(
            (catalog.client, catalog.local_ticket),
            (CollectionClient::Catalog, local)
        );
        assert!(display.result.is_ok());
        assert!(matches!(catalog.result, Ok(CollectionPayload::State(_))));
        assert_eq!(posts.load(Ordering::SeqCst), local as usize);
        assert!(subscription.begin_service());
        assert!(h.app.collection_page_budget().metrics().used_slots <= 4);
    }
    h.until(|h| (!h.owner.view.queues.busy && !h.owner.queue_collection_waiting()).then_some(()));
    println!(
        "CONTINUATION_FAIRNESS: eight eligible Display completions, eight Catalog completions and eight Queue refreshes with original FIFO/alternation and bounded page ownership"
    );
}

#[test]
fn ui_continuity_packed_field_completion_wakes_after_publish_and_coalesces() {
    use crate::library_fields::projection::ProjectionStamp;
    let mut h = Harness::new(1);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !h.owner.view.fields.actions_current() {
        h.owner.fields_tick();
        h.tick();
        assert!(Instant::now() < deadline, "Original field mirror admission");
        std::thread::yield_now();
    }
    h.app
        .try_field_collection_request(
            CollectionClient::Table,
            1,
            w::Request::Selection(selection::Request::OpenScope {
                source: selection::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
                query_epoch: 1,
                display_epoch: 1,
            }),
            h.owner.view.fields.action_proof().unwrap(),
        )
        .unwrap();
    let opened = h.until(|h| h.app.take_collection_completion());
    let CollectionPayload::Selection(selection::Response::Scope { token, .. }) =
        opened.result.unwrap()
    else {
        panic!("Expected the fresh original scope")
    };
    for local in 1..=8 {
        let completion = h.request(
            CollectionClient::Display,
            local,
            w::Request::Selection(selection::Request::BuildScope(token)),
        );
        let CollectionPayload::Selection(selection::Response::Progress(p)) =
            completion.result.unwrap()
        else {
            panic!("Expected original bounded preparation progress")
        };
        if p.complete {
            assert_eq!(p.rows, 1);
            break;
        }
        assert!(local < 8, "Generated one-row scope must finish preparation");
    }
    let summary = h.request(
        CollectionClient::Display,
        9,
        w::Request::Selection(selection::Request::Summary(token)),
    );
    let CollectionPayload::Selection(selection::Response::Summary(summary)) =
        summary.result.unwrap()
    else {
        panic!("Expected fresh scope summary")
    };
    assert_eq!(summary.total_count, Some(1));
    let projection = ProjectionStamp {
        registry: h.owner.view.fields.stamp.unwrap(),
        database_revision: summary.stamp.library_revision,
        scope_revision: summary.stamp.library_revision,
        scope_id: token.table_scope(),
        display_generation: token.display_epoch(),
    };
    // Drain startup edges before registering the only frontend. From here no
    // lifecycle fallback or UI consumer runs: only the original owner polls.
    for _ in 0..20 {
        h.tick();
    }
    assert!(h.app.take_collection_completion().is_none());
    let events = Arc::new(Mutex::new(VecDeque::new()));
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let expected_snapshot = Arc::new(std::sync::atomic::AtomicUsize::new(731));
    let queue = events.clone();
    let count = posts.clone();
    let expected = expected_snapshot.clone();
    let shared = Arc::downgrade(&h.app.shared);
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            let shared = shared.upgrade().unwrap();
            assert_eq!(
                shared.snapshot.try_lock().unwrap().count,
                expected.load(Ordering::SeqCst) as u64,
                "The original snapshot must be published before the post"
            );
            assert!(shared.collections.try_lock().is_ok());
            count.fetch_add(1, Ordering::SeqCst);
            queue.lock().unwrap().push_back(delivery);
            true
        })
        .unwrap();
    for step in 0..4 {
        let mut requested = projection;
        if step == 3 {
            requested.display_generation += 1; // Actual SQL stale refusal.
        }
        h.app
            .try_collection_request(
                CollectionClient::Display,
                10 + step,
                w::Request::Selection(selection::Request::FieldPage {
                    token,
                    projection: requested,
                    start: 0,
                }),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut completion_edge = false;
        loop {
            completion_edge |= h.owner.collection_tick();
            if !h
                .app
                .shared
                .collections
                .lock()
                .unwrap()
                .completed
                .is_empty()
            {
                break;
            }
            assert!(Instant::now() < deadline, "Original FieldPage completion");
            std::thread::yield_now();
        }
        assert_eq!(posts.load(Ordering::SeqCst), usize::from(step != 0));
        h.owner.view.count = 731 + step;
        expected_snapshot.store((731 + step) as usize, Ordering::SeqCst);
        h.owner.publish();
        let completion = h.app.take_collection_completion().unwrap();
        assert_eq!(completion.local_ticket, 10 + step);
        assert_eq!(completion.client, CollectionClient::Display);
        if step < 3 {
            let CollectionPayload::Dynamic(reply) = completion.result.unwrap() else {
                panic!("Packed rows retain their original unique dynamic reply")
            };
            let w::Response::Selection(selection::Response::Fields(page)) = reply.result().unwrap()
            else {
                panic!("Actual SQL must produce a packed page")
            };
            assert_eq!(page.view().stamp(), projection);
            assert_eq!(page.view().start(), 0);
            assert_eq!(page.view().rows().len(), 1);
            assert_eq!(page.view().rows()[0].id(), TrackId::new(1).unwrap());
            drop(reply); // Original reservation, not a replacement consumer.
        } else {
            assert!(completion.result.is_err());
            assert_eq!(completion.policy, Some(CollectionError::Stale));
        }
        assert!(h.app.take_collection_completion().is_none());
        assert!(
            completion_edge,
            "Actual Display FieldPage completion must request the post-publication wake"
        );
        h.owner.notify_collection_continuation();
        h.owner.notify_collection_continuation(); // Duplicate edge stays coalesced.
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        assert_eq!(events.lock().unwrap().len(), 1);
    }
    let delivery = events.lock().unwrap().pop_front().unwrap();
    assert!(delivery.delivered());
    assert!(subscription.begin_service());
    assert!(!subscription.begin_service());
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    let late = events.lock().unwrap().pop_front().unwrap();
    h.app.shared.closing.store(true, Ordering::Release);
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    drop(subscription);
    assert!(!late.delivered());
    println!(
        "FIELD_WAKE: 3 original packed SQL pages and 1 stale refusal, fallback withheld, after-publication wake, 1 coalesced transport, unique reply drain, late-close delivery retired; no native latency measurement"
    );
}

#[test]
fn continuation_delayed_delivery_keeps_one_slot_across_100_real_fallback_completions() {
    let mut h = Harness::new(3);
    let scope = h.scope();
    let events = Arc::new(std::sync::Mutex::new(VecDeque::new()));
    let queue = events.clone();
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = posts.clone();
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            count.fetch_add(1, Ordering::SeqCst);
            queue.lock().unwrap().push_back(delivery);
            true
        })
        .unwrap();
    for local in 1..=100 {
        let completion = h.request(
            CollectionClient::Display,
            local,
            w::Request::Selection(selection::Request::RichPage {
                token: scope,
                start: 0,
            }),
        );
        assert!(completion.result.is_ok());
        drop(completion);
        assert!(subscription.take_pending()); // real fallback consumed original reply
        assert!(!subscription.begin_service()); // never delivered/armed
        assert_eq!(events.lock().unwrap().len(), 1);
        assert_eq!(posts.load(Ordering::SeqCst), 1);
    }
    assert!(!events.lock().unwrap().pop_front().unwrap().delivered());
    assert!(!subscription.service_ready()); // late event after all work drained
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    assert!(events.lock().unwrap().pop_front().unwrap().delivered());
    for _ in 0..100 {
        h.owner.notify_collection_continuation();
    }
    assert_eq!(posts.load(Ordering::SeqCst), 2); // same armed slot, no debounce
    assert!(subscription.begin_service());
    assert!(!subscription.begin_service());
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 3);
    let late = events.lock().unwrap().pop_front().unwrap();
    drop(subscription);
    assert!(!late.delivered());
    h.owner.notify_collection_continuation();
    assert_eq!(posts.load(Ordering::SeqCst), 3);
    println!(
        "B1_REAL:100 eligible RichPage completions+100 fallback consumptions,0 deliveries =>1 post/1 retained callback; late drained event no service; armed coalescing and cancel preserve bound"
    );
}

#[test]
fn continuation_panic_after_enqueue_retains_slot_until_actual_delivery_and_discard() {
    let h = Harness::new(0);
    let events = Arc::new(std::sync::Mutex::new(VecDeque::new()));
    let queue = events.clone();
    let subscription = h
        .app
        .register_collection_continuation(move |delivery| {
            queue.lock().unwrap().push_back(delivery);
            panic!("Generated panic after successful enqueue");
        })
        .unwrap();
    for _ in 0..100 {
        h.owner.notify_collection_continuation();
        assert!(subscription.take_pending());
    }
    assert_eq!(events.lock().unwrap().len(), 1);
    assert!(!events.lock().unwrap().pop_front().unwrap().delivered());
    h.owner.notify_collection_continuation();
    let delivery = events.lock().unwrap().pop_front().unwrap();
    delivery.discard(); // actual delivery with no view, never arm a service
    assert!(subscription.pending());
    assert!(!subscription.service_ready());
    h.owner.notify_collection_continuation();
    assert_eq!(events.lock().unwrap().len(), 1);
    println!(
        "B1_POST: unknown enqueue outcome retains one slot; exact delivery/discard alone releases it; pending work remains fallback-owned"
    );
}

#[test]
fn continuation_control_grant_and_ack_use_real_after_publish_edges() {
    let mut h = Harness::new(0);
    h.until(|h| (!h.owner.view.queues.busy && !h.owner.queue_collection_waiting()).then_some(()));
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = posts.clone();
    let shared = Arc::downgrade(&h.app.shared);
    let wake = h
        .app
        .register_collection_continuation(move |delivery| {
            let shared = shared.upgrade().unwrap();
            assert!(shared.snapshot.try_lock().is_ok());
            assert!(shared.collections.try_lock().is_ok());
            count.fetch_add(1, Ordering::SeqCst);
            assert!(delivery.delivered());
            true
        })
        .unwrap();
    h.app
        .try_collection_control(1, CollectionControl::ReadDeleteRecord)
        .unwrap();
    let completion = h.until(|h| h.app.take_collection_completion());
    assert!(completion.control && completion.result.is_ok());
    assert!(wake.begin_service());
    let before = posts.load(Ordering::SeqCst);
    let intent = h
        .app
        .begin_queue_preparation(PreparedDestination::CreatePlaylist)
        .unwrap();
    let ticket = intent.ticket();
    h.until(|h| h.app.queue_preparation_ready(ticket).then_some(()));
    assert!(
        posts.load(Ordering::SeqCst) > before,
        "grant has no frontend SQL Reply producer"
    );
    assert!(wake.begin_service());
    let before = posts.load(Ordering::SeqCst);
    h.app.finish_retired_queue_preparation(intent).unwrap();
    h.until(|h| {
        while let Some(ack) = h.app.take_queue_acknowledgment() {
            if ack.ticket == ticket {
                return Some(ack);
            }
        }
        None
    });
    assert!(
        posts.load(Ordering::SeqCst) > before,
        "original retirement ACK produces a wake"
    );
    assert!(wake.begin_service());
    let settled = posts.load(Ordering::SeqCst);
    for _ in 0..20 {
        h.tick();
    }
    assert_eq!(
        posts.load(Ordering::SeqCst),
        settled,
        "settled producers do not level-post"
    );
    assert!(!draining_request(&w::Request::Selection(
        selection::Request::BeginAll {
            token: h.scope(),
            operation: 1,
            checked: true
        }
    )));
}

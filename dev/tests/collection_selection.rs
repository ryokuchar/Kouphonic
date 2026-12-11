use super::*;
use crate::worker::collections::{Request as CRequest, Response as CResponse};
use crate::{database, test_support::Sandbox};
use std::{
    thread,
    time::{Duration, Instant},
};
#[test]
fn improvement_selection_rebind_retains_sql_checks_anchor_and_rejects_stale_semantics() {
    use crate::settings::{MetadataSettings, Settings};
    let sandbox = Sandbox::new("presentation-rebind-worker");
    let installation =
        Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    let db = Database::open_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    database::tests::seed(&db, 300).unwrap();
    db.install_field_registry(&Settings::default()).unwrap();
    let mut state = State::default();
    let owner = 77;
    let Response::Scope { token, .. } = state
        .step(
            &db,
            owner,
            Request::OpenScope {
                source: Source::Songs(
                    Query::for_field(
                        "",
                        crate::library_fields::FieldId::TITLE,
                        crate::query::Direction::Ascending,
                    )
                    .unwrap(),
                ),
                query_epoch: 10,
                display_epoch: 20,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    while !matches!(state.step(&db,owner,Request::BuildScope(token)).unwrap(),Response::Progress(p) if p.complete)
    {
    }
    for id in [1, 290] {
        state
            .step(
                &db,
                owner,
                Request::Click {
                    token,
                    track: track(id),
                    checked: true,
                    shift: false,
                },
            )
            .unwrap();
    }
    let Response::Capture(capture) = state
        .step(
            &db,
            owner,
            Request::OpenCapture {
                token,
                kind: CaptureKind::Checked,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    let mut settings = Settings::default();
    let old = settings.metadata.registry().unwrap();
    let mut draft = old.clone();
    draft.fields[1].width = 125;
    let current = draft.saved_after(&old).unwrap();
    settings.metadata = MetadataSettings::from_registry(current.clone()).unwrap();
    let install = |settings: &Settings| {
        crate::settings::save_settings_owned(&sandbox.paths, settings, &installation).unwrap();
        db.install_field_registry(settings).unwrap();
    };
    install(&settings);
    assert!(state.step(&db, owner, Request::Summary(token)).is_err());
    assert!(
        state
            .step(
                &db,
                owner,
                Request::RebindPresentation {
                    token,
                    registry: Arc::new(current.clone()),
                    display_epoch: 21
                }
            )
            .is_err()
    );
    state
        .step(&db, owner, Request::RetireCapture(capture))
        .unwrap();
    // A stale desired registry cannot adopt newer mirrored settings.
    assert!(
        state
            .step(
                &db,
                owner,
                Request::RebindPresentation {
                    token,
                    registry: Arc::new(old.clone()),
                    display_epoch: 21
                }
            )
            .is_err()
    );
    let Response::Rebound(summary) = state
        .step(
            &db,
            owner,
            Request::RebindPresentation {
                token,
                registry: Arc::new(current.clone()),
                display_epoch: 21,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(summary.checked_count, 2);
    assert_eq!(summary.total_count, Some(300));
    assert_eq!(summary.stamp.token.table_scope(), token.table_scope());
    assert_ne!(summary.stamp.token, token);
    assert!(
        state
            .step(
                &db,
                owner,
                Request::InspectPoint {
                    token,
                    track: track(290)
                }
            )
            .is_err()
    );
    let token = summary.stamp.token;
    assert!(
        matches!(state.step(&db,owner,Request::InspectPoint {token,track:track(290)}).unwrap(),Response::Point(p) if p.checked)
    );
    // The explicit anchor remains 290: Shift extends only through 292.
    state
        .step(
            &db,
            owner,
            Request::Click {
                token,
                track: track(292),
                checked: true,
                shift: true,
            },
        )
        .unwrap();
    while matches!(
        state
            .step(&db, owner, Request::ContinueRange(token))
            .unwrap(),
        Response::Click {
            range_pending: true
        }
    ) {}
    assert!(
        matches!(state.step(&db,owner,Request::Summary(token)).unwrap(),Response::Summary(s) if s.checked_count==4)
    );
    assert!(
        matches!(state.step(&db,owner,Request::InspectPoint {token,track:track(291)}).unwrap(),Response::Point(p) if p.checked)
    );
    assert!(
        matches!(state.step(&db,owner,Request::InspectPoint {token,track:track(289)}).unwrap(),Response::Point(p) if !p.checked)
    );
    let mut reordered = current.clone();
    reordered.fields.swap(1, 2);
    let reordered = reordered.saved_after(&current).unwrap();
    assert!(reordered.same_extraction(&current));
    assert!(!reordered.preserves_selection_from(&current));
    settings.metadata = MetadataSettings::from_registry(reordered.clone()).unwrap();
    install(&settings);
    assert!(
        state
            .step(
                &db,
                owner,
                Request::RebindPresentation {
                    token,
                    registry: Arc::new(reordered),
                    display_epoch: 22
                }
            )
            .is_err()
    );
    // Mapping, deletion and family-order changes also fail compatibility.
    for mut semantic in [current.clone(), current.clone(), current.clone()]
        .into_iter()
        .enumerate()
    {
        match semantic.0 {
            0 => semantic.1.fields[1].selectors = std::array::from_fn(|_| Vec::new()),
            1 => {
                // Use the field contract so removal also clears its role binding.
                let removed = semantic.1.fields[1].id;
                semantic.1.delete(removed).unwrap();
                assert_eq!(semantic.1.roles.artist, None);
                assert!(semantic.1.fields.iter().all(|field| field.id != removed));
            }
            _ => semantic.1.family_order.swap(0, 1),
        }
        let semantic = semantic.1.saved_after(&current).unwrap();
        assert!(!semantic.preserves_selection_from(&current));
    }
    state.step(&db, owner, Request::RetireScope(token)).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    db.close().unwrap();
}
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn call(worker: &LibraryWorker, request: Request) -> Reply {
    worker
        .try_collection(7, CRequest::Selection(request), Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    reply.unwrap()
}
fn scope(worker: &LibraryWorker) -> ScopeToken {
    let token = match call(
        worker,
        Request::OpenScope {
            source: Source::Songs(Query::new("", crate::query::Direction::Ascending).unwrap()),
            query_epoch: 10,
            display_epoch: 20,
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Scope { token, .. }) => *token,
        other => panic!("{other:?}"),
    };
    loop {
        if let CResponse::Selection(Response::Progress(p)) =
            call(worker, Request::BuildScope(token)).result().unwrap()
        {
            assert!(p.inspected <= 128);
            if p.complete {
                break;
            }
        } else {
            panic!();
        }
    }
    token
}
fn fixture(label: &str, count: usize) -> (Sandbox, LibraryWorker) {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    database::tests::seed(&db, count).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    (sandbox, worker)
}
#[test]
fn selection_worker_tokens_reply_reservation_retirement_and_cancel() {
    let (_sandbox, worker) = fixture("selection-worker-tokens", 270);
    let token = scope(&worker);
    assert_eq!((token.query_epoch(), token.display_epoch()), (10, 20));
    let reply = call(&worker, Request::ScopePage { token, after: None });
    if let CResponse::Selection(Response::Page(page)) = reply.result().unwrap() {
        assert_eq!(page.rows().len(), 128);
    } else {
        panic!()
    }
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(
        worker.try_collection(8, CRequest::State, Cancellation::default()),
        Err(Admission::QueueFull)
    );
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let cancellation = Cancellation::default();
    cancellation.cancel();
    worker
        .try_collection(
            9,
            CRequest::Selection(Request::Click {
                token,
                track: track(1),
                checked: true,
                shift: false,
            }),
            cancellation,
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(matches!(
        reply.unwrap().result(),
        Err(LibraryError::CollectionCancelled)
    ));
    let capture = match call(
        &worker,
        Request::OpenCapture {
            token,
            kind: CaptureKind::SingleRow(track(2)),
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Capture(token)) => *token,
        _ => panic!(),
    };
    call(&worker, Request::RetireScope(token)).result().unwrap();
    assert!(
        call(
            &worker,
            Request::CapturePage {
                token: capture,
                after: None
            }
        )
        .result()
        .is_err()
    );
    assert!(call(&worker, Request::BuildScope(token)).result().is_err());
    // A new scope clears selection and anchor; Shift with no anchor is one row.
    let next = scope(&worker);
    assert_ne!(next, token);
    assert!(matches!(
        call(
            &worker,
            Request::Click {
                token: next,
                track: track(260),
                checked: true,
                shift: true
            }
        )
        .result()
        .unwrap(),
        CResponse::Selection(Response::Click {
            range_pending: false
        })
    ));
    call(&worker, Request::RetireScope(next)).result().unwrap();
    worker.shutdown().unwrap();
}
#[test]
fn selection_worker_reopened_tokens_are_stale_and_cleanup_is_resumable() {
    let (sandbox, worker) = fixture("selection-worker-reopen", 300);
    let token = scope(&worker);
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert!(call(&worker, Request::BuildScope(token)).result().is_err());
    let mut steps = 0;
    loop {
        match call(&worker, Request::Reclaim).result().unwrap() {
            CResponse::Selection(Response::Reclaimed(c)) => {
                assert!(c.removed_rows <= 128);
                steps += 1;
                if !c.pending {
                    break;
                }
            }
            _ => panic!(),
        }
    }
    assert_eq!(steps, 3);
    let _next = scope(&worker);
    worker.shutdown().unwrap();
}
#[test]
fn collection_payload_views_remain_charged_and_scalar_receipts_copy() {
    let (_sandbox, worker) = fixture("selection-payload-views", 0);
    worker
        .try_collection(
            1,
            CRequest::CreatePlaylist(CollectionName::new("View").unwrap()),
            Cancellation::default(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let stamp = match reply.as_ref().unwrap().result().unwrap() {
        CResponse::Stamp(stamp) => *stamp,
        _ => panic!(),
    };
    drop(reply);
    worker
        .try_collection(
            2,
            CRequest::Playlists { after: None },
            Cancellation::default(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    let CResponse::Playlists(page) = reply.result().unwrap() else {
        panic!()
    };
    let row = page.rows().next().unwrap();
    assert_eq!(row.name(), "View");
    let copied = row.stamp();
    assert_eq!(copied, stamp);
    assert_eq!(worker.page_metrics().used_slots, 1);
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}

#[test]
fn selection_reserved_playback_is_serviced_between_all_new_work_phases() {
    use crate::worker::playback_authority;
    let (sandbox, worker) = fixture("selection-fairness", 300);
    let path = sandbox.paths.root().join("fixture.wav");
    crate::import::tests::tagged_wav(&path, "Generated");
    let source = crate::import_source::identify(&path).unwrap();
    let inspection = crate::decoder_provider::inspect(
        source.clone(),
        crate::decoder_core::Cancellation::default(),
    )
    .unwrap();
    let facts =
        crate::metadata::technical::Facts::from_symphonia(&source, inspection.technical().unwrap())
            .unwrap();
    let query = worker
        .select_query(Query::new("", crate::query::Direction::Ascending).unwrap())
        .unwrap();
    for _ in 0..5 {
        wait(|| worker.try_count(&query).is_ok());
    }
    wait(|| worker.metrics().waiting_for_result);
    let proof_step = |request: Request| {
        let gate = &worker.control.collections.step_gate;
        let hold = gate.arm();
        worker
            .try_collection(11, CRequest::Selection(request), Cancellation::default())
            .unwrap();
        wait(|| gate.reached.load(Ordering::Acquire));
        let authority = worker.playback_authority();
        let before = authority.proof_queries();
        let (tx, rx) = mpsc::sync_channel(1);
        worker
            .control
            .proof
            .install_test_work(playback_authority::Work {
                track: track(1),
                facts: facts.clone(),
                reply: playback_authority::ProofReply::Check(tx),
            });
        drop(hold);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            Err(LibraryError::InvalidSource)
        ));
        assert_eq!(authority.proof_queries(), before + 1);
        let mut reply = None;
        wait(|| {
            reply = worker.poll_collection();
            reply.is_some()
        });
        assert!(reply.unwrap().result().is_ok());
    };
    let token = match call(
        &worker,
        Request::OpenScope {
            source: Source::Songs(Query::new("", crate::query::Direction::Ascending).unwrap()),
            query_epoch: 1,
            display_epoch: 1,
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Scope { token, .. }) => *token,
        _ => panic!(),
    };
    proof_step(Request::BuildScope(token)); // physical scope scan
    call(&worker, Request::BuildScope(token)).result().unwrap();
    call(&worker, Request::BuildScope(token)).result().unwrap();
    proof_step(Request::BuildScope(token)); // display-order rank assignment
    loop {
        if let CResponse::Selection(Response::Progress(p)) =
            call(&worker, Request::BuildScope(token)).result().unwrap()
        {
            if p.complete {
                break;
            }
        } else {
            panic!()
        }
    }
    call(
        &worker,
        Request::Click {
            token,
            track: track(1),
            checked: true,
            shift: false,
        },
    )
    .result()
    .unwrap();
    call(
        &worker,
        Request::Click {
            token,
            track: track(300),
            checked: true,
            shift: true,
        },
    )
    .result()
    .unwrap();
    proof_step(Request::ContinueRange(token));
    loop {
        if let CResponse::Selection(Response::Click { range_pending }) =
            call(&worker, Request::ContinueRange(token))
                .result()
                .unwrap()
        {
            if !range_pending {
                break;
            }
        } else {
            panic!()
        }
    }
    let capture = match call(
        &worker,
        Request::OpenCapture {
            token,
            kind: CaptureKind::Checked,
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Capture(token)) => *token,
        _ => panic!(),
    };
    proof_step(Request::BuildCapture(capture));
    call(&worker, Request::RetireScope(token)).result().unwrap();
    proof_step(Request::Reclaim); // real 128-row scratch cleanup
    worker.shutdown().unwrap();
}

#[test]
fn selection_member_scope_pin_survives_head_change_until_navigation_retirement() {
    let (_sandbox, worker) = fixture("selection-member-pin", 3);
    let primitive = |request: CRequest| {
        worker
            .try_collection(12, request, Cancellation::default())
            .unwrap();
        let mut reply = None;
        wait(|| {
            reply = worker.poll_collection();
            reply.is_some()
        });
        reply.unwrap()
    };
    let base = match primitive(CRequest::CreatePlaylist(
        CollectionName::new("Pinned").unwrap(),
    ))
    .result()
    .unwrap()
    {
        CResponse::Stamp(stamp) => *stamp,
        _ => panic!(),
    };
    let base = match primitive(CRequest::AppendOne {
        stamp: base,
        track: track(1),
    })
    .result()
    .unwrap()
    {
        CResponse::Stamp(stamp) => *stamp,
        _ => panic!(),
    };
    let token = match call(
        &worker,
        Request::OpenScope {
            source: Source::Members {
                order: MemberOrder::Sorted,
                stamp: base,
                query: Query::new("", crate::query::Direction::Ascending).unwrap(),
            },
            query_epoch: 1,
            display_epoch: 1,
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Scope { token, .. }) => *token,
        _ => panic!(),
    };
    loop {
        if let CResponse::Selection(Response::Progress(p)) =
            call(&worker, Request::BuildScope(token)).result().unwrap()
        {
            if p.complete {
                break;
            }
        } else {
            panic!()
        }
    }
    let capture = match call(
        &worker,
        Request::OpenCapture {
            token,
            kind: CaptureKind::SingleRow(track(1)),
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Capture(token)) => *token,
        _ => panic!(),
    };
    let draft = match primitive(CRequest::Begin(SnapshotDestination::Replace(base)))
        .result()
        .unwrap()
    {
        CResponse::Draft(token) => *token,
        _ => panic!(),
    };
    primitive(CRequest::Prepare {
        token: draft,
        tracks: TrackBatch::new(&[track(2)]).unwrap(),
    })
    .result()
    .unwrap();
    primitive(CRequest::Seal(draft)).result().unwrap();
    primitive(CRequest::Publish(draft)).result().unwrap();
    assert!(
        call(
            &worker,
            Request::CapturePage {
                token: capture,
                after: None
            }
        )
        .result()
        .is_err()
    );
    assert!(matches!(
        primitive(CRequest::Reclaim).result().unwrap(),
        CResponse::Reclaimed(CollectionCleanup {
            removed_members: 0,
            removed_generation: false
        })
    ));
    call(&worker, Request::RetireScope(token)).result().unwrap();
    assert!(matches!(
        primitive(CRequest::Reclaim).result().unwrap(),
        CResponse::Reclaimed(CollectionCleanup {
            removed_members: 1,
            removed_generation: true
        })
    ));
    primitive(CRequest::RetireDraft(draft)).result().unwrap();
    worker.shutdown().unwrap();
}

#[test]
fn selection_worker_unbuilt_point_menu_and_checkbox_need_no_build_requests() {
    for count in [1, 10_000] {
        let (_sandbox, worker) = fixture("selection-worker-unbuilt", count);
        let target = track(count as i64);
        let token = match call(
            &worker,
            Request::OpenScope {
                source: Source::Songs(Query::new("", crate::query::Direction::Ascending).unwrap()),
                query_epoch: 1,
                display_epoch: 2,
            },
        )
        .result()
        .unwrap()
        {
            CResponse::Selection(Response::Scope { token, .. }) => *token,
            _ => panic!(),
        };
        assert!(matches!(
            call(
                &worker,
                Request::InspectPoint {
                    token,
                    track: target
                }
            )
            .result()
            .unwrap(),
            CResponse::Selection(Response::Point(SelectionPoint { checked: false, .. }))
        ));
        assert!(matches!(
            call(
                &worker,
                Request::Click {
                    token,
                    track: target,
                    checked: true,
                    shift: false
                }
            )
            .result()
            .unwrap(),
            CResponse::Selection(Response::Click {
                range_pending: false
            })
        ));
        assert!(matches!(
            call(
                &worker,
                Request::InspectPoint {
                    token,
                    track: target
                }
            )
            .result()
            .unwrap(),
            CResponse::Selection(Response::Point(SelectionPoint { checked: true, .. }))
        ));
        let capture = match call(
            &worker,
            Request::OpenCapture {
                token,
                kind: CaptureKind::SingleRow(target),
            },
        )
        .result()
        .unwrap()
        {
            CResponse::Selection(Response::Capture(token)) => *token,
            _ => panic!(),
        };
        call(
            &worker,
            Request::Click {
                token,
                track: target,
                checked: false,
                shift: false,
            },
        )
        .result()
        .unwrap();
        let reply = call(
            &worker,
            Request::CapturePage {
                token: capture,
                after: None,
            },
        );
        if let CResponse::Selection(Response::Page(page)) = reply.result().unwrap() {
            assert_eq!(page.rows().len(), 1);
            let row = page.rows().next().unwrap();
            assert_eq!(row.track(), target);
            assert!(row.checked());
        } else {
            panic!()
        }
        assert_eq!(worker.page_metrics().used_slots, 1);
        drop(reply);
        assert_eq!(worker.page_metrics().used_slots, 0);
        call(&worker, Request::RetireScope(token)).result().unwrap();
        assert!(
            call(
                &worker,
                Request::InspectPoint {
                    token,
                    track: target
                }
            )
            .result()
            .is_err()
        );
        worker.shutdown().unwrap();
    }
}

fn all_receipt(worker: &LibraryWorker, request: Request) -> AllProgress {
    match call(worker, request).result().unwrap() {
        CResponse::Selection(Response::All { progress, .. }) => *progress,
        _ => panic!(),
    }
}
#[test]
fn selection_all_stamped_steps_uncertain_reply_cancel_and_replacement() {
    let (_sandbox, worker) = fixture("selection-all-receipts", 300);
    let token = scope(&worker);
    let begin = all_receipt(
        &worker,
        Request::BeginAll {
            token,
            operation: 1,
            checked: true,
        },
    );
    assert_eq!(begin.step, 0);
    let first = all_receipt(
        &worker,
        Request::ContinueAll {
            token,
            operation: 1,
            step: 1,
        },
    );
    assert_eq!(first.checked_count, 128);
    // Lost accepted replies reconcile, and exact duplicate steps cannot apply twice.
    assert_eq!(
        all_receipt(
            &worker,
            Request::AllSummary {
                token,
                operation: 1
            }
        ),
        first
    );
    assert_eq!(
        all_receipt(
            &worker,
            Request::ContinueAll {
                token,
                operation: 1,
                step: 1
            }
        ),
        first
    );
    assert_eq!(
        all_receipt(
            &worker,
            Request::BeginAll {
                token,
                operation: 1,
                checked: true
            }
        ),
        first
    );
    assert!(
        call(
            &worker,
            Request::ContinueAll {
                token,
                operation: 1,
                step: 3
            }
        )
        .result()
        .is_err()
    );
    assert!(
        call(
            &worker,
            Request::Click {
                token,
                track: track(3),
                checked: false,
                shift: false
            }
        )
        .result()
        .is_err()
    );
    let single = match call(
        &worker,
        Request::OpenCapture {
            token,
            kind: CaptureKind::SingleRow(track(299)),
        },
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(Response::Capture(c)) => *c,
        _ => panic!(),
    };
    call(&worker, Request::RetireCapture(single))
        .result()
        .unwrap();
    let cancel = all_receipt(
        &worker,
        Request::CancelAll {
            token,
            operation: 1,
            step: 2,
        },
    );
    assert_eq!(cancel.phase, AllPhase::Cancelled);
    assert_eq!(cancel.checked_count, 128);
    assert_eq!(
        all_receipt(
            &worker,
            Request::CancelAll {
                token,
                operation: 1,
                step: 2
            }
        ),
        cancel
    );
    assert!(
        call(
            &worker,
            Request::ContinueAll {
                token,
                operation: 1,
                step: 2
            }
        )
        .result()
        .is_err()
    );
    all_receipt(
        &worker,
        Request::RetireAll {
            token,
            operation: 1,
        },
    );
    all_receipt(
        &worker,
        Request::BeginAll {
            token,
            operation: 2,
            checked: false,
        },
    );
    assert!(
        call(
            &worker,
            Request::ContinueAll {
                token,
                operation: 1,
                step: 3
            }
        )
        .result()
        .is_err()
    );
    let mut step = 1;
    loop {
        let p = all_receipt(
            &worker,
            Request::ContinueAll {
                token,
                operation: 2,
                step,
            },
        );
        assert!(p.inspected <= 128);
        if !p.phase.pending() {
            assert_eq!(p.checked_count, 0);
            break;
        }
        step += 1;
    }
    call(&worker, Request::RetireScope(token)).result().unwrap();
    worker.shutdown().unwrap();
}
#[test]
fn selection_all_failure_receipt_survives_source_loss_and_scope_retirement_is_bounded() {
    let sandbox = Sandbox::new("selection-all-source-loss");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    database::tests::seed(&db, 300).unwrap();
    let mut state = State::default();
    let owner = 31;
    let token = match state
        .step(
            &db,
            owner,
            Request::OpenScope {
                source: Source::Songs(Query::new("", crate::query::Direction::Ascending).unwrap()),
                query_epoch: 1,
                display_epoch: 2,
            },
        )
        .unwrap()
    {
        Response::Scope { token, .. } => token,
        _ => panic!(),
    };
    state
        .step(
            &db,
            owner,
            Request::BeginAll {
                token,
                operation: 1,
                checked: true,
            },
        )
        .unwrap();
    let mut step = 1;
    loop {
        let Response::All { progress, .. } = state
            .step(
                &db,
                owner,
                Request::ContinueAll {
                    token,
                    operation: 1,
                    step,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        step += 1;
        if progress.applied > 0 {
            break;
        }
    }
    db.remove_source(crate::worker::SourceId::new(1).unwrap(), None)
        .unwrap();
    assert!(
        state
            .step(
                &db,
                owner,
                Request::ContinueAll {
                    token,
                    operation: 1,
                    step
                }
            )
            .is_err()
    );
    let Response::All { progress, .. } = state
        .step(
            &db,
            owner,
            Request::AllSummary {
                token,
                operation: 1,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(progress.phase, AllPhase::Failed);
    assert_eq!(progress.checked_count, 128);
    state.step(&db, owner, Request::RetireScope(token)).unwrap();
    loop {
        let Response::Reclaimed(p) = state.step(&db, owner, Request::Reclaim).unwrap() else {
            panic!()
        };
        assert!(p.removed_rows <= 128);
        if !p.pending {
            break;
        }
    }
}

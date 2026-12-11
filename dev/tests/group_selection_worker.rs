//! Typed worker/action controls on generated app-local roots only.
use super::*;
use crate::database::group_selection::tests::fixture;
#[path = "support/checkbox_current_group_fixture.rs"]
mod checkbox_current_groups;
const OWNER: u64 = 991;
fn call(s: &mut State, db: &Database, r: Request) -> Response {
    s.step(db, OWNER, r).unwrap()
}
fn open(s: &mut State, db: &Database, stamp: RegistryStamp) -> ScopeToken {
    let Response::Scope(t) = call(
        s,
        db,
        Request::OpenScope {
            field: FieldId::ARTIST,
            registry: stamp,
            registry_document: RegistryDocument::new(Arc::from(
                db.action_test_connection()
                    .query_row("SELECT document FROM field_registry", [], |r| {
                        r.get::<_, Vec<u8>>(0)
                    })
                    .unwrap(),
            ))
            .unwrap(),
            library_revision: db.revision().unwrap(),
            catalog_epoch: 1,
            order: CatalogOrder::MissingFoldedAscV1,
        },
    ) else {
        panic!()
    };
    loop {
        if let Response::Progress { complete: true, .. } = call(s, db, Request::ContinueScope(t)) {
            break;
        }
    }
    t
}
fn capture(s: &mut State, db: &Database, t: ScopeToken) -> CaptureToken {
    let Response::Capture(c) = call(
        s,
        db,
        Request::OpenCapture {
            token: t,
            kind: CaptureKind::Checked,
        },
    ) else {
        panic!()
    };
    loop {
        if let Response::Progress { complete: true, .. } = call(s, db, Request::BuildCapture(c)) {
            break;
        }
    }
    c
}
#[test]
fn bulk_worker_all_prefix_cancel_summary_duplicate_steps_and_capture() {
    let (_s, db, stamp) = fixture(260, true);
    let mut state = State::default();
    let t = open(&mut state, &db, stamp);
    call(
        &mut state,
        &db,
        Request::BeginAll {
            token: t,
            operation: 1,
            checked: true,
        },
    );
    assert!(
        state
            .step(
                &db,
                OWNER,
                Request::OpenCapture {
                    token: t,
                    kind: CaptureKind::Checked
                }
            )
            .is_err()
    );
    call(
        &mut state,
        &db,
        Request::ContinueAll {
            token: t,
            operation: 1,
            step: 1,
        },
    );
    let Response::All { progress, .. } = call(
        &mut state,
        &db,
        Request::ContinueAll {
            token: t,
            operation: 1,
            step: 1,
        },
    ) else {
        panic!()
    };
    assert_eq!(progress.checked_count, 128);
    call(
        &mut state,
        &db,
        Request::CancelAll {
            token: t,
            operation: 1,
            step: 2,
        },
    );
    let Response::Summary(summary) = call(&mut state, &db, Request::Summary(t)) else {
        panic!()
    };
    assert_eq!(summary.total_count, Some(260));
    assert_eq!(summary.checked_count, 128);
    assert!(!summary.all_pending);
    let c = capture(&mut state, &db, t);
    assert_eq!(
        state.input(&db, c, OWNER).unwrap().source.field,
        FieldId::ARTIST
    );
    assert!(state.input(&db, c, OWNER + 1).is_err());
    call(&mut state, &db, Request::RetireScope(t));
    assert!(state.input(&db, c, OWNER).is_err());
    loop {
        let Response::Reclaimed { removed, pending } = call(&mut state, &db, Request::Reclaim)
        else {
            panic!()
        };
        assert!(removed <= 128);
        if !pending {
            break;
        }
    }
}
#[test]
fn bulk_worker_page_receipt_rebind_rejects_held_and_forged_gestures() {
    let (_s, db, stamp) = checkbox_current_groups::fixture(260, true);
    let mut state = State::default();
    let t = open(&mut state, &db, stamp);
    let budget = crate::page::PageBudget::new();
    let page = db
        .field_group_page(FieldId::ARTIST, stamp, None, budget.reserve().unwrap())
        .unwrap();
    let receipt = state.catalog_page(&db, OWNER, &page).unwrap();
    let Response::PageChecks { proof, checks, .. } = call(
        &mut state,
        &db,
        Request::BindPage {
            token: t,
            receipt,
            page_request: 1,
            display_generation: 1,
        },
    ) else {
        panic!()
    };
    let id = checks[0].unwrap().group;
    call(
        &mut state,
        &db,
        Request::Click {
            handle: CheckHandle {
                display: proof,
                group: id,
            },
            checked: true,
        },
    );
    // Check-only writes preserve the original page capability. Each desired
    // value is still validated against its exact current page and source.
    call(
        &mut state,
        &db,
        Request::Click {
            handle: CheckHandle {
                display: proof,
                group: id,
            },
            checked: false,
        },
    );
    assert!(!db.group_point(&state.scope(t, OWNER).unwrap(), id).unwrap());
    call(
        &mut state,
        &db,
        Request::Click {
            handle: CheckHandle {
                display: proof,
                group: id,
            },
            checked: true,
        },
    );
    let second = db
        .field_group_page(
            FieldId::ARTIST,
            stamp,
            page.next_after(),
            budget.reserve().unwrap(),
        )
        .unwrap();
    let next = state.catalog_page(&db, OWNER, &second).unwrap();
    assert!(
        state
            .step(
                &db,
                OWNER,
                Request::Click {
                    handle: CheckHandle {
                        display: proof,
                        group: id
                    },
                    checked: false,
                }
            )
            .is_err(),
        "worker page replacement must revoke the old input capability before its reply is consumed"
    );
    assert!(
        state
            .step(
                &db,
                OWNER,
                Request::BindPage {
                    token: t,
                    receipt,
                    page_request: 2,
                    display_generation: 2
                }
            )
            .is_err()
    );
    call(
        &mut state,
        &db,
        Request::BindPage {
            token: t,
            receipt: next,
            page_request: 2,
            display_generation: 2,
        },
    );
    assert!(db.group_point(&state.scope(t, OWNER).unwrap(), id).unwrap());
    let Response::Summary(summary) = call(&mut state, &db, Request::Summary(t)) else {
        panic!()
    };
    assert_eq!(summary.checked_count, 1);
}
#[test]
fn bulk_worker_group_action_create_append_shuffle_and_commit_cancel() {
    let (_sandbox, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let t = open(&mut st.groups, &db, stamp);
    call(
        &mut st.groups,
        &db,
        Request::BeginAll {
            token: t,
            operation: 1,
            checked: true,
        },
    );
    call(
        &mut st.groups,
        &db,
        Request::ContinueAll {
            token: t,
            operation: 1,
            step: 1,
        },
    );
    let c = capture(&mut st.groups, &db, t);
    use super::super::actions as a;
    let a::Response::Admitted(action) = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::CreatePlaylist(
                    CollectionName::new("Generated bulk").unwrap(),
                ),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    call(&mut st.groups, &db, Request::RetireScope(t));
    for _ in 0..1000 {
        if let a::Response::Progress {
            phase: a::Phase::Prepared,
            ..
        } = st
            .action_step(&db, OWNER, a::Request::Continue(action))
            .unwrap()
        {
            break;
        }
    }
    let a::Response::Prepared(prepared) = st
        .action_step(&db, OWNER, a::Request::Prepared(action))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(prepared.count, 4);
    assert_eq!(prepared.first, Some(TrackId::new(2).unwrap()));
    let a::Response::Published(published) = st
        .action_step(&db, OWNER, a::Request::Publish(action))
        .unwrap()
    else {
        panic!()
    };
    // Original indexed receipt resolves commit even after source revision loss.
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(matches!(
        st.action_step(&db, OWNER, a::Request::Outcome(action))
            .unwrap(),
        a::Response::Outcome(SnapshotOutcome::Published(_))
    ));
    st.action_step(&db, OWNER, a::Request::Retire(action))
        .unwrap();
    let page = db.membership_page(published, None).unwrap_err();
    let _ = page; // old stamp is deliberately stale
    let current = db.collection_summary(published.id).unwrap().stamp;
    let rows = db.membership_page(current, None).unwrap();
    assert_eq!(
        rows.rows.iter().map(|r| r.track.get()).collect::<Vec<_>>(),
        vec![2, 1, 3, 4]
    );
}

fn ready_all(st: &mut super::super::State, db: &Database, stamp: RegistryStamp) -> CaptureToken {
    let t = open(&mut st.groups, db, stamp);
    call(
        &mut st.groups,
        db,
        Request::BeginAll {
            token: t,
            operation: 1,
            checked: true,
        },
    );
    for step in 1..100 {
        if let Response::All { progress, .. } = call(
            &mut st.groups,
            db,
            Request::ContinueAll {
                token: t,
                operation: 1,
                step,
            },
        ) && progress.phase == AllPhase::Completed
        {
            break;
        }
    }
    capture(&mut st.groups, db, t)
}
fn prepare(st: &mut super::super::State, db: &Database, t: super::super::actions::ActionToken) {
    use super::super::actions as a;
    for _ in 0..1000 {
        if let a::Response::Progress { phase, inspected } =
            st.action_step(db, OWNER, a::Request::Continue(t)).unwrap()
        {
            assert!(inspected <= 129);
            if phase == a::Phase::Prepared {
                return;
            }
        }
    }
    panic!("action failed to prepare")
}
fn members(db: &Database, p: CollectionStamp) -> Vec<i64> {
    db.membership_page(p, None)
        .unwrap()
        .rows
        .iter()
        .map(|r| r.track.get())
        .collect()
}
#[test]
fn bulk_worker_group_destinations_stored_and_global_shuffle() {
    use super::super::actions as a;
    let mut shuffle_oracle = None;
    for destination_kind in 0..5 {
        for shuffled in [false, true] {
            let (_s, db, stamp) = fixture(4, false);
            let mut st = super::super::State::default();
            let old = if destination_kind == 2 {
                Some(
                    db.create_playlist(CollectionName::new("existing").unwrap())
                        .unwrap(),
                )
            } else if destination_kind == 3 {
                Some(
                    db.create_user_queue(CollectionName::new("existing").unwrap())
                        .unwrap(),
                )
            } else {
                None
            };
            let old = old.map(|s| db.append_member(s, TrackId::new(3).unwrap()).unwrap());
            let c = ready_all(&mut st, &db, stamp);
            let destination = match destination_kind {
                0 => a::Destination::CreatePlaylist(CollectionName::new("New 音楽").unwrap()),
                1 => a::Destination::CreateQueue(CollectionName::new("New 音楽").unwrap()),
                2 | 3 => a::Destination::Append(old.unwrap()),
                _ => a::Destination::Temporary,
            };
            let order = if shuffled {
                a::TrackOrder::Shuffle { seed: 777 }
            } else {
                a::TrackOrder::Stored
            };
            let a::Response::Admitted(token) = st
                .action_step(
                    &db,
                    OWNER,
                    a::Request::AdmitGroups {
                        capture: c,
                        destination,
                        order,
                    },
                )
                .unwrap()
            else {
                panic!()
            };
            prepare(&mut st, &db, token);
            let response = if destination_kind == 4 {
                st.action_step(
                    &db,
                    OWNER,
                    a::Request::PublishQueue {
                        token,
                        expected: db.collection_state().unwrap(),
                        old: None,
                    },
                )
                .unwrap()
            } else {
                st.action_step(&db, OWNER, a::Request::Publish(token))
                    .unwrap()
            };
            let a::Response::Published(p) = response else {
                panic!()
            };
            let ids = members(&db, p);
            if shuffled {
                if old.is_none() {
                    if let Some(ref oracle) = shuffle_oracle {
                        assert_eq!(&ids, oracle);
                    } else {
                        shuffle_oracle = Some(ids.clone());
                    }
                } else {
                    let mut expected = vec![3];
                    for id in shuffle_oracle.as_ref().unwrap() {
                        if *id != 3 {
                            expected.push(*id);
                        }
                    }
                    assert_eq!(ids, expected);
                }
                let mut sorted = ids.clone();
                sorted.sort();
                assert_eq!(sorted, vec![1, 2, 3, 4]);
            } else {
                assert_eq!(
                    ids,
                    if old.is_some() {
                        vec![3, 2, 1, 4]
                    } else {
                        vec![2, 1, 3, 4]
                    }
                );
            }
            st.action_step(&db, OWNER, a::Request::Retire(token))
                .unwrap();
        }
    }
}
#[test]
fn bulk_worker_playlist_self_append_uses_original_finite_capture() {
    use super::super::{actions as a, playlists as p};
    for include_q in [false, true] {
        let (_s, db, _stamp) = fixture(4, false);
        let mut st = super::super::State::default();
        let mut original = db
            .create_playlist(CollectionName::new("P").unwrap())
            .unwrap();
        for id in [3, 1] {
            original = db
                .append_member(original, TrackId::new(id).unwrap())
                .unwrap();
        }
        let mut q = db
            .create_playlist(CollectionName::new("Q").unwrap())
            .unwrap();
        for id in [1, 2, 4] {
            q = db.append_member(q, TrackId::new(id).unwrap()).unwrap();
        }
        let p::Response::Scope(scope) = st
            .playlists
            .step(
                &db,
                OWNER,
                p::Request::OpenScope {
                    catalog_revision: db.collection_state().unwrap().catalog_revision,
                    query_epoch: 1,
                    display_epoch: 1,
                    descending: false,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        for stamp in [Some(original), include_q.then_some(q)]
            .into_iter()
            .flatten()
        {
            let CollectionId::Playlist(playlist) = stamp.id else {
                panic!()
            };
            st.playlists
                .step(
                    &db,
                    OWNER,
                    p::Request::Click {
                        token: scope,
                        playlist,
                        checked: true,
                    },
                )
                .unwrap();
        }
        let p::Response::Capture(capture) = st
            .playlists
            .step(
                &db,
                OWNER,
                p::Request::OpenCapture {
                    token: scope,
                    kind: p::CaptureKind::Checked,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        loop {
            if let p::Response::Progress { complete: true, .. } = st
                .playlists
                .step(&db, OWNER, p::Request::BuildCapture(capture))
                .unwrap()
            {
                break;
            }
        }
        let a::Response::Admitted(token) = st
            .action_step(
                &db,
                OWNER,
                a::Request::AdmitPlaylists {
                    capture,
                    destination: a::Destination::Append(original),
                    order: p::PlaylistOrder::Stored,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        prepare(&mut st, &db, token);
        let a::Response::Published(published) = st
            .action_step(&db, OWNER, a::Request::Publish(token))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            members(&db, published),
            if include_q {
                vec![3, 1, 2, 4]
            } else {
                vec![3, 1]
            }
        );
        st.action_step(&db, OWNER, a::Request::Retire(token))
            .unwrap();
    }
}
#[test]
fn bulk_worker_source_change_and_cancel_at_each_action_phase() {
    use super::super::actions as a;
    for phase in [
        a::Phase::Union,
        a::Phase::Shuffle,
        a::Phase::OrderedCapture,
        a::Phase::Seal,
        a::Phase::Prepared,
    ] {
        for stale in [false, true] {
            let (_s, db, stamp) = fixture(4, false);
            let mut st = super::super::State::default();
            let c = ready_all(&mut st, &db, stamp);
            let a::Response::Admitted(token) = st
                .action_step(
                    &db,
                    OWNER,
                    a::Request::AdmitGroups {
                        capture: c,
                        destination: a::Destination::CreatePlaylist(
                            CollectionName::new("Pending").unwrap(),
                        ),
                        order: a::TrackOrder::Shuffle { seed: 1 },
                    },
                )
                .unwrap()
            else {
                panic!()
            };
            let mut reached = phase == a::Phase::Union;
            for _ in 0..1000 {
                if reached {
                    break;
                }
                if let a::Response::Progress { phase: current, .. } = st
                    .action_step(&db, OWNER, a::Request::Continue(token))
                    .unwrap()
                {
                    reached = current == phase;
                }
            }
            assert!(reached);
            if stale {
                db.action_test_connection()
                    .execute("UPDATE library_state SET revision=revision+1", [])
                    .unwrap();
                let request = if phase == a::Phase::Prepared {
                    a::Request::Prepared(token)
                } else {
                    a::Request::Continue(token)
                };
                assert!(st.action_step(&db, OWNER, request).is_err());
            }
            st.action_step(&db, OWNER, a::Request::Retire(token))
                .unwrap();
            assert_eq!(db.playlist_count().unwrap(), 0);
            assert!(!st.groups.action_owned);
        }
    }
}
#[test]
fn bulk_worker_cancelled_terminal_request_retains_original_reply_reservation() {
    use super::super::{Cancellation, Request as CRequest, Reservation, Work};
    let (_s, db, stamp) = fixture(260, true);
    let mut st = super::super::State::default();
    let t = open(&mut st.groups, &db, stamp);
    let Response::Capture(c) = call(
        &mut st.groups,
        &db,
        Request::OpenCapture {
            token: t,
            kind: CaptureKind::Checked,
        },
    ) else {
        panic!()
    };
    let cancel = Cancellation::default();
    cancel.cancel();
    let reserved = Arc::new(AtomicBool::new(true));
    let work = Work {
        request_id: 19,
        request: CRequest::GroupsSelection(Request::RetireScope(t)),
        cancel,
        payload: None,
        field_payload: None,
        reservation: Reservation(reserved.clone()),
    };
    let reply = st.execute(&db, OWNER, work);
    assert!(matches!(
        reply.result(),
        Ok(super::super::Response::GroupsSelection(Response::Done))
    ));
    assert!(reserved.load(Ordering::Acquire));
    assert!(st.groups.input(&db, c, OWNER).is_err());
    drop(reply);
    assert!(!reserved.load(Ordering::Acquire));
    assert!(st.action.is_none());
}

#[test]
fn bulk_worker_old_incarnation_cannot_adopt_same_counter_new_document() {
    let (_s, db, stamp) = fixture(4, false);
    let old: Vec<u8> = db
        .action_test_connection()
        .query_row("SELECT document FROM field_registry", [], |r| r.get(0))
        .unwrap();
    let mut changed: crate::settings::Settings = serde_json::from_slice(&old).unwrap();
    changed.volume_percent = 37;
    let newer = crate::settings::serialized_settings(&changed).unwrap();
    db.action_test_connection()
        .execute("UPDATE field_registry SET document=?1", [newer])
        .unwrap();
    let mut state = State::default();
    let result = state.step(
        &db,
        OWNER,
        Request::OpenScope {
            field: FieldId::ARTIST,
            registry: stamp,
            registry_document: RegistryDocument::new(Arc::from(old)).unwrap(),
            library_revision: db.revision().unwrap(),
            catalog_epoch: 1,
            order: CatalogOrder::MissingFoldedAscV1,
        },
    );
    assert!(result.is_err());
    assert!(state.scope.is_none());
    assert!(
        RegistryDocument::new(Arc::from(vec![
            0u8;
            crate::settings::MAX_SETTINGS_BYTES + 1
        ]))
        .is_err()
    );
}

#[test]
fn bulk_worker_cleanup_before_any_scope_creates_no_temp_scratch() {
    let sandbox = crate::test_support::Sandbox::new("bulk-uninitialized-cleanup");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut state = State::default();
    assert!(matches!(
        call(&mut state, &db, Request::Reclaim),
        Response::Reclaimed {
            removed: 0,
            pending: false
        }
    ));
    let exists: bool = db
        .action_test_connection()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='bulk_group_sets')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!exists);
}

#[test]
fn bulk_worker_temp_loss_reopen_reads_original_receipt_without_replay() {
    use super::super::actions as a;
    for publish in [false, true] {
        let sandbox = crate::test_support::Sandbox::new("bulk-reopen-receipt");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.install_field_registry(&crate::settings::Settings::default())
            .unwrap();
        assert!(db.group_population_step(&AtomicBool::new(false)).unwrap());
        let stamp = RegistryStamp {
            incarnation: 7,
            presentation_revision: 1,
            extraction_revision: 1,
        };
        let mut st = super::super::State::default();
        let c = ready_all(&mut st, &db, stamp);
        let a::Response::Admitted(token) = st
            .action_step(
                &db,
                OWNER,
                a::Request::AdmitGroups {
                    capture: c,
                    destination: a::Destination::CreatePlaylist(
                        CollectionName::new("Original receipt").unwrap(),
                    ),
                    order: a::TrackOrder::Stored,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        prepare(&mut st, &db, token);
        if publish {
            drop(
                st.action_step(&db, OWNER, a::Request::Publish(token))
                    .unwrap(),
            );
        } // simulated lost UI ACK
        drop(st);
        db.close().unwrap();
        let reopened = Database::open(sandbox.paths.clone()).unwrap();
        let scratch: bool = reopened
            .action_test_connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='bulk_group_sets')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!scratch);
        reopened.abandon_membership_draft().unwrap();
        let outcome = reopened
            .membership_snapshot_outcome(token.receipt())
            .unwrap();
        if publish {
            assert!(matches!(
                outcome,
                SnapshotOutcome::Published(_) | SnapshotOutcome::Retired(Some(_))
            ));
            assert_eq!(reopened.playlist_count().unwrap(), 1);
        } else {
            assert_eq!(outcome, SnapshotOutcome::Retired(None));
            assert_eq!(reopened.playlist_count().unwrap(), 0);
        }
        let fresh = State::default();
        assert!(fresh.input(&reopened, c, OWNER + 1).is_err());
        reopened.close().unwrap();
    }
}

fn admission_faults(db: &Database, discard: bool) {
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER bulk_admission_primary BEFORE UPDATE OF state ON bulk_group_sets WHEN new.kind=1 AND new.state=2 BEGIN SELECT RAISE(ABORT,'generated group admission primary'); END").unwrap();
    if discard {
        db.action_test_connection().execute_batch("CREATE TEMP TRIGGER bulk_admission_discard BEFORE UPDATE OF status ON collection_generations WHEN new.status=3 BEGIN SELECT RAISE(ABORT,'generated group discard cleanup'); END").unwrap();
    }
}
fn pin_capacity(db: &Database, stamp: CollectionStamp) -> usize {
    let mut pins = Vec::new();
    for _ in 0..MAX_GENERATION_PINS {
        match db.pin_collection_generation(stamp) {
            Ok(pin) => pins.push(pin),
            Err(_) => break,
        }
    }
    let count = pins.len();
    for pin in pins {
        db.release_collection_generation(pin).unwrap();
    }
    count
}
#[test]
fn bulk_review_admission_primary_and_discard_failure_keep_both_causes_and_pins() {
    use super::super::actions as a;
    let (_s, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let destination = db
        .create_playlist(CollectionName::new("Unchanged destination").unwrap())
        .unwrap();
    let c = ready_all(&mut st, &db, stamp);
    admission_faults(&db, true);
    let error = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::Append(destination),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap_err();
    let (step, primary, cleanup) =
        a::group_admission_test_causes(&error).expect("original typed causes retained");
    assert_eq!(step, "capture admission");
    assert!(matches!(primary, LibraryError::Sql(_)));
    assert!(
        primary
            .to_string()
            .contains("generated group admission primary")
    );
    assert_eq!(cleanup[0].as_ref().unwrap().0, "draft discard");
    assert!(matches!(
        cleanup[0].as_ref().unwrap().1,
        LibraryError::Sql(_)
    ));
    assert!(
        cleanup[0]
            .as_ref()
            .unwrap()
            .1
            .to_string()
            .contains("generated group discard cleanup")
    );
    assert!(cleanup[1].is_none() && cleanup[2].is_none());
    let retained = st.groups.admission_failure.as_ref().unwrap();
    assert!(!retained.discard_resolved);
    assert!(
        retained.draft.is_some()
            && retained.draft_pin.is_some()
            && retained.destination_pin.is_some()
    );
    assert_eq!(pin_capacity(&db, destination), MAX_GENERATION_PINS - 2);
    assert!(st.groups.input(&db, c, OWNER).is_ok());
    assert!(st.action.is_none() && st.draft.is_none());
    assert_eq!(
        db.membership_snapshot_outcome(retained.draft.unwrap())
            .unwrap(),
        SnapshotOutcome::Preparing
    );
    assert_eq!(
        db.collection_summary(destination.id).unwrap().stamp,
        destination
    );
    assert!(matches!(
        st.action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::Append(destination),
                order: a::TrackOrder::Stored
            }
        ),
        Err(LibraryError::RuntimeCleanup { .. })
    ));
    assert_eq!(db.playlist_count().unwrap(), 1);
    let reply = super::super::Reply {
        request_id: 1,
        result: Err(error),
        _payload: None,
        _reservation: super::super::Reservation(Arc::new(AtomicBool::new(true))),
    };
    assert!(
        matches!(
            reply.checked_cleanup(),
            Err(LibraryError::RuntimeCleanup { .. })
        ),
        "original worker must stop rather than admit/replay"
    );
}
#[test]
fn bulk_review_admission_primary_successful_cleanup_preserves_capture_and_explicit_retry() {
    use super::super::actions as a;
    let (_s, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let destination = db
        .create_playlist(CollectionName::new("Unchanged destination").unwrap())
        .unwrap();
    let c = ready_all(&mut st, &db, stamp);
    admission_faults(&db, false);
    let error = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::Append(destination),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap_err();
    assert!(matches!(error, LibraryError::Sql(_)));
    assert!(
        error
            .to_string()
            .contains("generated group admission primary")
    );
    assert!(st.groups.admission_failure.is_none());
    assert!(st.groups.input(&db, c, OWNER).is_ok());
    assert_eq!(pin_capacity(&db, destination), MAX_GENERATION_PINS);
    assert_eq!(
        db.collection_summary(destination.id).unwrap().stamp,
        destination
    );
    let unfinished: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT count(*) FROM collection_generations WHERE status IN (0,1)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unfinished, 0);
    db.action_test_connection()
        .execute_batch("DROP TRIGGER bulk_admission_primary")
        .unwrap();
    let a::Response::Admitted(token) = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::Append(destination),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    prepare(&mut st, &db, token);
    let a::Response::Published(p) = st
        .action_step(&db, OWNER, a::Request::Publish(token))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(members(&db, p), vec![2, 1, 3, 4]);
    st.action_step(&db, OWNER, a::Request::Retire(token))
        .unwrap();
}
#[test]
fn bulk_review_draft_pin_busy_and_discard_failure_preserve_original_policy() {
    use super::super::actions as a;
    let (_s, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let existing = db
        .create_playlist(CollectionName::new("Existing").unwrap())
        .unwrap();
    let c = ready_all(&mut st, &db, stamp);
    let pins = (0..MAX_GENERATION_PINS)
        .map(|_| db.pin_collection_generation(existing).unwrap())
        .collect::<Vec<_>>();
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER bulk_admission_discard BEFORE UPDATE OF status ON collection_generations WHEN new.status=3 BEGIN SELECT RAISE(ABORT,'generated group discard cleanup'); END").unwrap();
    let error = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::CreatePlaylist(
                    CollectionName::new("Not published").unwrap(),
                ),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap_err();
    let (step, primary, cleanup) = a::group_admission_test_causes(&error).unwrap();
    assert_eq!(step, "draft pin");
    let LibraryError::Io(policy) = primary else {
        panic!()
    };
    assert_eq!(
        policy.get_ref().unwrap().downcast_ref::<CollectionError>(),
        Some(&CollectionError::Busy)
    );
    assert!(cleanup[0].is_some());
    let retained = st.groups.admission_failure.as_ref().unwrap();
    assert!(retained.draft.is_some() && retained.draft_pin.is_none() && !retained.discard_resolved);
    assert!(st.groups.input(&db, c, OWNER).is_ok());
    assert_eq!(db.playlist_count().unwrap(), 1);
    for pin in pins {
        db.release_collection_generation(pin).unwrap();
    }
}
#[test]
fn bulk_review_stale_group_input_never_creates_or_transfers_admission() {
    use super::super::actions as a;
    let (_s, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let c = ready_all(&mut st, &db, stamp);
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    let error = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::CreatePlaylist(CollectionName::new("Stale").unwrap()),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap_err();
    let LibraryError::Io(error) = error else {
        panic!()
    };
    assert_eq!(
        error.get_ref().unwrap().downcast_ref::<CollectionError>(),
        Some(&CollectionError::Stale)
    );
    assert!(st.groups.admission_failure.is_none() && st.action.is_none() && st.draft.is_none());
    assert_eq!(st.groups.capture.as_ref().unwrap().0, c);
    assert_eq!(db.playlist_count().unwrap(), 0);
}

#[test]
fn bulk_review_uncertain_primary_keeps_all_owners_without_further_cleanup() {
    use super::super::actions as a;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    let (_s, db, stamp) = fixture(4, false);
    let mut st = super::super::State::default();
    let destination = db
        .create_playlist(CollectionName::new("Unchanged destination").unwrap())
        .unwrap();
    let c = ready_all(&mut st, &db, stamp);
    admission_faults(&db, false);
    db.action_test_connection()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    let error = st
        .action_step(
            &db,
            OWNER,
            a::Request::AdmitGroups {
                capture: c,
                destination: a::Destination::Append(destination),
                order: a::TrackOrder::Stored,
            },
        )
        .unwrap_err();
    let (_, primary, cleanup) = a::group_admission_test_causes(&error).unwrap();
    assert!(matches!(
        primary,
        LibraryError::RuntimeCleanup {
            primary: Some(_),
            cleanup: Some(_)
        }
    ));
    assert!(cleanup.iter().all(Option::is_none));
    assert!(!db.action_test_connection().is_autocommit());
    let retained = st.groups.admission_failure.as_ref().unwrap();
    assert!(
        !retained.discard_resolved
            && retained.draft_pin.is_some()
            && retained.destination_pin.is_some()
    );
    assert_eq!(st.groups.capture.as_ref().unwrap().0, c);
    db.action_test_connection()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.action_test_connection()
        .execute_batch("ROLLBACK")
        .unwrap(); // fixture teardown only; no admission replay
}

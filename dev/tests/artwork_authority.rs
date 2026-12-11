//! Real SQL-worker RPC and projection checks on generated descriptors only.
#[path = "thumbnail_background.rs"]
mod background_tests;
use super::*;
use crate::{
    collections::{
        CollectionName, SnapshotDestination,
        selection::{MemberOrder, Source},
    },
    database::tests::seed,
    query::{Direction, SortColumn},
    test_support::Sandbox,
    worker::collections::{self as c, selection as s},
};
use std::time::{Duration, Instant};

#[test]
fn cache_checkpoint_excludes_old_clean_entries_after_denied_marker_and_no_metadata_commit() {
    use crate::metadata::artwork::{disk_cache::{Cache,Preferences,Pixels},SourceObservation};
    let (box_,worker)=fixture("cache-checkpoint-denied-marker",1);let client=worker.artwork_authority();let before=worker.database_generation();
    let observation=SourceObservation{object_key:vec![1,2,3],size:12,mtime_ns:34};let pixels=Pixels{width:1,height:1,rgba:vec![10,20,30,255]};
    let mut cache=Cache::open(box_.paths.clone(),Preferences::default(),0);cache.write(&observation,256,before,&pixels,&AtomicBool::new(false));cache.seal(0).unwrap();
    let state=box_.paths.cache_dir().join("thumbnails/state.v1");let original=std::fs::read(&state).unwrap();let denied=crate::platform::recovery_input(&state).unwrap();
    let mut cache=Cache::open(box_.paths.clone(),Preferences::default(),0);assert!(cache.needs_checkpoint());assert!(cache.status().message.is_some());assert_eq!(std::fs::read(&state).unwrap(),original);
    let revision=client.checkpoint_cache_invalidation(1,&Cancellation::default()).unwrap();assert_eq!(revision,before+1);assert_eq!(worker.database_generation(),revision);cache.checkpoint_result(Ok(()));assert!(!cache.needs_checkpoint());
    let cancelled=Cancellation::default();cancelled.cancel();assert!(client.checkpoint_cache_invalidation(2,&cancelled).is_err());assert_eq!(worker.database_generation(),revision);
    drop(cache);drop(denied);worker.shutdown().unwrap();
    let mut cache=Cache::open(box_.paths.clone(),Preferences::default(),0);assert!(cache.read(&observation,256,revision,&AtomicBool::new(false)).is_none());
    assert!(cache.read(&observation,256,before,&AtomicBool::new(false)).is_some(),"original old entries were preserved, but their revision is ineligible for current SQL demand");
}

#[test]
fn cache_is_prepared_before_application_ready_and_transfers_its_original_budget_once() {
    let (box_,worker)=fixture("cache-prepared-before-ready",1);worker.shutdown().unwrap();
    let app=crate::application::Application::start_at(box_.paths.clone()).unwrap();
    wait(||app.snapshot().is_some_and(|s|s.state==crate::application::ApplicationState::Ready));
    let core=app.take_prepared_artwork().expect("Ready owns one admitted artwork Core");assert!(app.take_prepared_artwork().is_none());assert!(core.has_disk_cache());
    assert_eq!(core.usage().retained,crate::metadata::artwork::disk_cache::METADATA_BYTES+512);
    let state=std::fs::read(box_.paths.cache_dir().join("thumbnails/state.v1")).unwrap();assert_eq!(state[16],0,"Ready cannot precede durable dirty admission");
    app.request_close();app.join().unwrap();drop(core);
}
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn wait(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn call(worker: &LibraryWorker, request: c::Request) -> c::Reply {
    worker
        .try_collection(77, request, c::Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    reply.unwrap()
}
fn selection(worker: &LibraryWorker, request: s::Request) -> c::Reply {
    call(worker, c::Request::Selection(request))
}
fn open(worker: &LibraryWorker, source: Source) -> ScopeStamp {
    let reply = selection(
        worker,
        s::Request::OpenScope {
            source,
            query_epoch: 11,
            display_epoch: 22,
        },
    );
    match reply.result().unwrap() {
        c::Response::Selection(s::Response::Scope {
            token,
            library_revision,
        }) => ScopeStamp {
            token: *token,
            library_revision: *library_revision,
            collection: None,
        },
        other => panic!("{other:?}"),
    }
}
fn demand(scope: ScopeStamp, id: i64) -> DemandStamp {
    DemandStamp {
        track_id: track(id),
        library_revision: scope.library_revision,
        content_revision: scope.content_revision(),
        table_scope: scope.token.table_scope(),
        demand_epoch: 1,
    }
}
fn fixture(label: &str, count: usize) -> (Sandbox, LibraryWorker) {
    let box_ = Sandbox::new(label);
    let db = Database::open(box_.paths.clone()).unwrap();
    seed(&db, count).unwrap();
    let path: Vec<u8> = r"D:\generated\cover.flac"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    db.action_test_connection()
        .execute(
            "UPDATE tracks SET original_path=?1,file_bytes=42,modified_ns=7",
            [path],
        )
        .unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(box_.paths.clone()).unwrap();
    (box_, worker)
}
fn songs() -> Source {
    Source::Songs(Query::new("", Direction::Ascending).unwrap())
}

// Rich search reads current selected fields, not the legacy scalar seed. Keep
// this stronger fixture local to the two rich-search controls below.
fn seed_rich_selected_metadata(db: &Database, count: usize) {
    use crate::library_fields::{
        FieldId, FieldSnapshot, FieldValue, NativeFamily, NativeSelector, SelectedField, ValueOrigin,
    };
    use crate::metadata::text::{CalendarDate, TypedValue};

    let settings = crate::settings::Settings::default();
    db.install_field_registry(&settings).unwrap();
    db.seed_group_metadata_fixture();
    let mapping = settings.metadata.registry().unwrap();
    for id in 1..=count {
        let fields = mapping
            .fields
            .iter()
            .map(|definition| {
                let selected = match definition.id {
                    FieldId::TITLE => Some(("TITLE", format!("曲{:08}", (id - 1) / 10), None)),
                    FieldId::ARTIST => Some(("ARTIST", "Artist".into(), None)),
                    FieldId::ALBUM => Some(("ALBUM", "Album".into(), None)),
                    FieldId::DATE => Some((
                        "DATE",
                        "2026-10-25".into(),
                        Some(TypedValue::Date(CalendarDate {
                            year: 2026,
                            month: Some(10),
                            day: Some(25),
                        })),
                    )),
                    _ => None,
                };
                SelectedField {
                    id: definition.id,
                    values: selected
                        .map(|(key, text, typed)| FieldValue {
                            text,
                            origin: ValueOrigin {
                                family: NativeFamily::Vorbis,
                                selector: NativeSelector::Text { key: key.into() },
                                id3_version: None,
                                occurrence: 0,
                                data_type: None,
                                original_text: None, value_position: None, original_code: None,
                            },
                            typed,
                            warnings: Vec::new(),
                        })
                        .into_iter()
                        .collect(),
                }
            })
            .collect();
        assert!(
            db.apply_field_snapshot(
                &crate::database::fields::SnapshotTarget {
                    track: track(id as i64),
                    metadata_revision: 1,
                    object_key: format!("synthetic-{}", id - 1).into_bytes(),
                    file_bytes: 42,
                    modified_ns: 7,
                },
                &FieldSnapshot {
                    mapping: mapping.clone(),
                    adapter: crate::library_fields::FIELD_ADAPTER_ID.into(),
                    fields,
                },
                &AtomicBool::new(false),
            )
            .unwrap()
        );
    }
}

#[test]
fn artwork_rpc_exact_stamp_filter_retirement_and_wrong_worker() {
    let (_box_, worker) = fixture("artwork-rpc-stamps", 3);
    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let cancel = Cancellation::default();
    let request = Request {
        request_id: 4,
        scope: Some(scope.token),
        demand: demand(scope, 1),
    };
    let reply = client.resolve(request, &cancel).unwrap();
    assert_eq!(reply.request_id, 4);
    assert_eq!(reply.stamp, Some(scope));
    assert!(matches!(reply.observation, Observation::Current(_)));
    assert!(matches!(
        client.resolve(request, &cancel).unwrap().observation,
        Observation::Busy
    ));
    drop(reply);
    let mut wrong = request;
    wrong.demand.content_revision = 1;
    assert!(matches!(
        client.resolve(wrong, &cancel).unwrap().observation,
        Observation::Stale
    ));
    wrong = request;
    wrong.demand.table_scope += 1;
    assert!(matches!(
        client.resolve(wrong, &cancel).unwrap().observation,
        Observation::Stale
    ));
    wrong = request;
    wrong.demand.library_revision += 1;
    assert!(matches!(
        client.resolve(wrong, &cancel).unwrap().observation,
        Observation::Stale
    ));
    let (_box2, other) = fixture("artwork-other-worker", 1);
    assert!(matches!(
        other
            .artwork_authority()
            .resolve(request, &cancel)
            .unwrap()
            .observation,
        Observation::Stale
    ));
    selection(&worker, s::Request::RetireScope(scope.token));
    assert!(matches!(
        client.resolve(request, &cancel).unwrap().observation,
        Observation::Stale
    ));
    let excluded = open(
        &worker,
        Source::Songs(Query::new("no-match", Direction::Ascending).unwrap()),
    );
    assert_ne!(scope.token.table_scope(), excluded.token.table_scope());
    assert!(matches!(
        client
            .resolve(
                Request {
                    scope: Some(excluded.token),
                    demand: demand(excluded, 1),
                    ..request
                },
                &cancel
            )
            .unwrap()
            .observation,
        Observation::Stale
    ));
    other.shutdown().unwrap();
    worker.shutdown().unwrap();
}

#[test]
fn artwork_cancel_pending_wakes_and_started_owner_survives_until_completion() {
    let (_box_, worker) = fixture("artwork-rpc-cancel", 1);
    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let request = Request {
        request_id: 1,
        scope: Some(scope.token),
        demand: demand(scope, 1),
    };
    // A held collection step leaves artwork queued. Cancel wakes the real
    // Condvar wait and retracts only that not-started request.
    let hold = worker.control.collections.step_gate.arm();
    worker
        .try_collection(4, c::Request::State, c::Cancellation::default())
        .unwrap();
    wait(|| {
        worker
            .control
            .collections
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    let cancel = Cancellation::default();
    let cancel2 = cancel.clone();
    let client2 = client.clone();
    let join = thread::spawn(move || client2.resolve(request, &cancel2).unwrap());
    wait(|| worker.control.artwork.busy.load(Ordering::Acquire));
    wait(|| {
        worker
            .control
            .artwork
            .slot
            .lock()
            .unwrap()
            .pending
            .is_some()
    });
    cancel.cancel();
    assert!(matches!(
        join.join().unwrap().observation,
        Observation::Cancelled
    ));
    assert!(!worker.control.artwork.busy.load(Ordering::Acquire));
    drop(hold);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    drop(reply);
    // Taken work retains the lane after cancellation until its original owner
    // completes; no second lookup is admitted while the test gate holds it.
    let hold = worker.control.artwork.step_gate.arm();
    let cancel = Cancellation::default();
    let cancel2 = cancel.clone();
    let client2 = client.clone();
    let join = thread::spawn(move || client2.resolve(request, &cancel2).unwrap());
    wait(|| {
        worker
            .control
            .artwork
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    cancel.cancel();
    assert!(matches!(
        client
            .resolve(request, &Cancellation::default())
            .unwrap()
            .observation,
        Observation::Busy
    ));
    assert!(!join.is_finished());
    drop(hold);
    assert!(matches!(
        join.join().unwrap().observation,
        Observation::Cancelled
    ));
    assert!(!worker.control.artwork.busy.load(Ordering::Acquire));
    worker.shutdown().unwrap();
}

#[test]
fn artwork_shutdown_wakes_pending_and_panicked_started_waiter() {
    for panic in [false, true] {
        let (_box_, worker) = fixture(
            if panic {
                "artwork-panic"
            } else {
                "artwork-shutdown"
            },
            1,
        );
        let scope = open(&worker, songs());
        let client = worker.artwork_authority();
        let hold = worker.control.collections.step_gate.arm();
        worker
            .try_collection(4, c::Request::State, c::Cancellation::default())
            .unwrap();
        wait(|| {
            worker
                .control
                .collections
                .step_gate
                .reached
                .load(Ordering::Acquire)
        });
        let client2 = client.clone();
        let join = thread::spawn(move || {
            client2.resolve(
                Request {
                    request_id: 1,
                    scope: Some(scope.token),
                    demand: demand(scope, 1),
                },
                &Cancellation::default(),
            )
        });
        wait(|| {
            worker
                .control
                .artwork
                .slot
                .lock()
                .unwrap()
                .pending
                .is_some()
        });
        if panic {
            worker.control.fault.store(2, Ordering::Release);
            drop(hold);
        } else {
            worker.request_shutdown();
            drop(hold);
        }
        assert!(matches!(
            join.join().unwrap(),
            Ok(Reply {
                observation: Observation::Closed,
                ..
            }) | Err(LibraryError::WorkerPanicked)
        ));
        assert!(!worker.control.artwork.busy.load(Ordering::Acquire));
        if panic {
            assert!(worker.shutdown().is_err());
        } else {
            worker.shutdown().unwrap();
        }
    }
}

#[test]
fn rich_stored_filter_empty_continuation_byte_owner_and_checked_summary() {
    let (box_, worker) = fixture("rich-stored", 270);
    worker.shutdown().unwrap();
    let db = Database::open(box_.paths.clone()).unwrap();
    seed_rich_selected_metadata(&db, 270);
    let base = db
        .create_playlist(CollectionName::new("Rich").unwrap())
        .unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(base))
        .unwrap();
    let ids: Vec<_> = (1..=270).rev().map(track).collect();
    for chunk in ids.chunks(128) {
        db.stage_membership_chunk(draft, chunk).unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    let stamp = db.publish_membership_snapshot(draft).unwrap();
    db.discard_membership_snapshot(draft).unwrap();
    db.action_test_connection()
        .execute("UPDATE tracks SET missing=1 WHERE id>142", [])
        .unwrap();
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    let stamp = db.collection_summary(stamp.id).unwrap().stamp;
    db.close().unwrap();
    let worker = LibraryWorker::start(box_.paths.clone()).unwrap();
    let scope = open(
        &worker,
        Source::Members {
            stamp,
            query: Query::new("artist", Direction::Descending).unwrap(),
            order: MemberOrder::Stored,
        },
    );
    let held: Vec<_> = (0..4).map(|_| worker.budget.reserve().unwrap()).collect();
    assert_eq!(
        worker.try_collection(
            1,
            c::Request::Selection(s::Request::RichPage {
                token: scope.token,
                start: 0
            }),
            c::Cancellation::default()
        ),
        Err(Admission::PageBudgetExhausted)
    );
    drop(held);
    let reply = selection(
        &worker,
        s::Request::RichPage {
            token: scope.token,
            start: 0,
        },
    );
    match reply.result().unwrap() {
        c::Response::Selection(s::Response::RichPage(page)) => {
            assert_eq!(page.rows().len(), 0);
            assert_eq!(page.inspected(), 128);
            assert_eq!(page.next_start(), Some(128));
            assert_eq!(page.stamp().collection, Some(stamp));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(
        worker.try_collection(8, c::Request::State, c::Cancellation::default()),
        Err(Admission::QueueFull)
    );
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    selection(
        &worker,
        s::Request::Click {
            token: scope.token,
            track: track(142),
            checked: true,
            shift: false,
        },
    );
    let reply = selection(
        &worker,
        s::Request::RichPage {
            token: scope.token,
            start: 128,
        },
    );
    match reply.result().unwrap() {
        c::Response::Selection(s::Response::RichPage(page)) => {
            let first = page.rows().next().unwrap();
            assert_eq!(first.track(), track(142));
            assert_eq!(first.ordinal(), 128);
            assert_eq!(
                (first.artist(), first.album(), first.date()),
                ("Artist", "Album", "2026-10-25")
            );
            assert!(first.checked());
            assert_eq!(page.rows().len(), 128);
            assert!(page.string_bytes() > 0);
        }
        other => panic!("{other:?}"),
    }
    drop(reply);
    let reply = selection(&worker, s::Request::Summary(scope.token));
    assert!(matches!(
        reply.result().unwrap(),
        c::Response::Selection(s::Response::Summary(s::CheckedSummary {
            checked_count: 1,
            range_pending: false,
            ..
        }))
    ));
    drop(reply);
    // A direct ordinal jump reads the final physical chunk without full build.
    let reply = selection(
        &worker,
        s::Request::RichPage {
            token: scope.token,
            start: 256,
        },
    );
    assert!(
        matches!(reply.result().unwrap(),c::Response::Selection(s::Response::RichPage(page)) if page.rows().len()==14 && page.next_start().is_none())
    );
    drop(reply);
    selection(&worker, s::Request::RetireScope(scope.token));
    let filtered = open(
        &worker,
        Source::Members {
            stamp,
            query: Query::new("00000000", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        },
    );
    let reply = selection(
        &worker,
        s::Request::RichPage {
            token: filtered.token,
            start: 128,
        },
    );
    assert!(
        matches!(reply.result().unwrap(),c::Response::Selection(s::Response::RichPage(page)) if page.rows().len()==0 && page.next_start()==Some(256))
    );
    drop(reply);
    let reply = selection(
        &worker,
        s::Request::RichPage {
            token: filtered.token,
            start: 256,
        },
    );
    if let c::Response::Selection(s::Response::RichPage(page)) = reply.result().unwrap() {
        assert_eq!(page.rows().len(), 10);
        assert_eq!(page.rows().next().unwrap().ordinal(), 260);
        assert_eq!(page.rows().next().unwrap().track(), track(10));
    } else {
        panic!("Expected filtered rich page");
    }
    drop(reply);
    worker.shutdown().unwrap();
}

#[test]
fn artwork_adapter_resolves_before_and_after_real_core_load_and_cache_hit() {
    use crate::metadata::artwork;
    struct GeneratedWaveProbe;
    impl crate::metadata::technical::Probe for GeneratedWaveProbe {
        fn probe(
            &self,
            source: &crate::import_source::IdentifiedSource,
            cancel: &AtomicBool,
        ) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError>
        {
            use crate::metadata::technical::{Facts, ProbeError};
            if cancel.load(Ordering::Acquire) {
                return Err(ProbeError::Canceled);
            }
            let inspection = crate::decoder_provider::inspect(
                source.clone(),
                crate::decoder_core::Cancellation::default(),
            )
            .map_err(|_| ProbeError::Backend)?;
            Facts::from_symphonia(source, inspection.technical().ok_or(ProbeError::Backend)?)
        }
    }
    let (box_, worker) = fixture("artwork-production-adapter", 0);
    worker
        .install_technical_probe(Arc::new(GeneratedWaveProbe))
        .unwrap();
    let path = box_.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Generated");
    let import = worker.try_import(&path).unwrap();
    wait(|| {
        let p = worker.import_progress();
        p.request_id == import && p.finished()
    });
    assert_eq!(
        worker.import_progress().status,
        crate::import::ImportStatus::Completed
    );
    let scope = open(&worker, songs());
    let mut authority = SourceAuthority::new(worker.artwork_authority(), scope.token);
    let stamp = demand(scope, 1);
    let cancel = Cancellation::default();
    let mut core = artwork::Core::new();
    for _ in 0..2 {
        let reply = authority.resolve(stamp, &cancel).unwrap();
        let source = match reply.observation() {
            Observation::Current(source) => source.clone(),
            other => panic!("{other:?}"),
        };
        assert!(
            source.path.capacity() + source.path_bytes.capacity() + source.path_key.capacity()
                <= SOURCE_RESERVED_BYTES
        );
        drop(reply);
        let image = core
            .load(
                artwork::Request {
                    stamp,
                    source,
                    edge: 32,
                },
                cancel.flag(),
            )
            .unwrap();
        let fresh = authority.resolve(stamp, &cancel).unwrap();
        if let Observation::Current(source) = fresh.observation() {
            let pin = image.pin_current(stamp, source, cancel.flag()).unwrap();
            drop(pin);
        } else {
            panic!("Fresh SQL authority required");
        }
        drop(fresh);
    }
    assert_eq!(core.cache_hits(), 1);
    let second = box_.paths.root().join("second.wav");
    crate::import::tests::tagged_wav(&second, "Second");
    let import = worker.try_import(&second).unwrap();
    wait(|| {
        let p = worker.import_progress();
        p.request_id == import && p.finished()
    });
    assert_eq!(
        worker.import_progress().status,
        crate::import::ImportStatus::Completed
    );
    assert!(matches!(
        authority.resolve(stamp, &cancel).unwrap().observation(),
        Observation::Stale
    ));
    drop(authority);
    core.clear();
    worker.shutdown().unwrap();
}

#[test]
fn checked_summary_is_immediate_and_reports_partial_range() {
    let (box_, worker) = fixture("checked-scalar", 270);
    let scope = open(&worker, songs());
    for (expected, request) in [
        (0, None),
        (
            1,
            Some(s::Request::Click {
                token: scope.token,
                track: track(1),
                checked: true,
                shift: false,
            }),
        ),
    ] {
        if let Some(request) = request {
            selection(&worker, request);
        }
        let reply = selection(&worker, s::Request::Summary(scope.token));
        assert!(
            matches!(reply.result().unwrap(),c::Response::Selection(s::Response::Summary(summary)) if summary.checked_count==expected && !summary.range_pending && summary.stamp==scope)
        );
    }
    // Reopening the generated DB proves only one sparse point was staged;
    // Summary itself performed no complete BuildScope/rank construction.
    worker.shutdown().unwrap();
    let db = Database::open(box_.paths.clone()).unwrap();
    let (rows, rank, state): (u64, u64, u64) = db
        .action_test_connection()
        .query_row(
            "SELECT row_count,rank_count,state FROM selection_sets",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((rows, rank, state), (1, 0, 0));
    db.close().unwrap();
    let worker = LibraryWorker::start(box_.paths.clone()).unwrap();
    let scope = open(&worker, songs());
    selection(
        &worker,
        s::Request::Click {
            token: scope.token,
            track: track(1),
            checked: true,
            shift: false,
        },
    );
    selection(
        &worker,
        s::Request::Click {
            token: scope.token,
            track: track(270),
            checked: true,
            shift: true,
        },
    );
    let reply = selection(&worker, s::Request::Summary(scope.token));
    assert!(
        matches!(reply.result().unwrap(),c::Response::Selection(s::Response::Summary(summary)) if summary.checked_count==1 && summary.range_pending)
    );
    drop(reply);
    for _ in 0..12 {
        selection(&worker, s::Request::ContinueRange(scope.token));
        let reply = selection(&worker, s::Request::Summary(scope.token));
        if let c::Response::Selection(s::Response::Summary(summary)) = reply.result().unwrap()
            && !summary.range_pending
        {
            assert_eq!(summary.checked_count, 270);
            drop(reply);
            worker.shutdown().unwrap();
            return;
        }
    }
    panic!("Range failed to finish");
}

#[test]
fn artwork_reply_holds_lane_across_shutdown_until_borrowed_payload_retires() {
    let (_box_, worker) = fixture("artwork-reply-owner", 1);
    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let reply = client
        .resolve(
            Request {
                request_id: 1,
                scope: Some(scope.token),
                demand: demand(scope, 1),
            },
            &Cancellation::default(),
        )
        .unwrap();
    assert!(matches!(reply.observation(), Observation::Current(_)));
    let control = worker.control.clone();
    worker.shutdown().unwrap();
    assert!(control.artwork.busy.load(Ordering::Acquire));
    assert!(matches!(reply.observation(), Observation::Current(_)));
    drop(reply);
    assert!(!control.artwork.busy.load(Ordering::Acquire));
}

#[test]
fn artwork_completed_sql_error_is_not_hidden_by_late_cancel() {
    let (_box_, worker) = fixture("artwork-error-classification", 1);
    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let hold = worker.control.collections.step_gate.arm();
    worker
        .try_collection(4, c::Request::State, c::Cancellation::default())
        .unwrap();
    wait(|| {
        worker
            .control
            .collections
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    let cancel = Cancellation::default();
    let cancel2 = cancel.clone();
    let join = thread::spawn(move || {
        client.resolve(
            Request {
                request_id: 1,
                scope: Some(scope.token),
                demand: demand(scope, 1),
            },
            &cancel2,
        )
    });
    wait(|| {
        worker
            .control
            .artwork
            .slot
            .lock()
            .unwrap()
            .pending
            .is_some()
    });
    // Exact pending Event, consumed only in this fault-injection test. Publish
    // both a SQL failure and later cancellation before releasing its wait lock.
    let work = worker.control.artwork.take().unwrap();
    {
        let mut state = work.event.state.lock().unwrap();
        state.result = Some(Err(LibraryError::InvalidSchema));
        state.finished = true;
        cancel.flag().store(true, Ordering::Release);
        work.event.wake.notify_all();
    }
    drop(work);
    assert!(matches!(
        join.join().unwrap(),
        Err(LibraryError::InvalidSchema)
    ));
    assert!(!worker.control.artwork.busy.load(Ordering::Acquire));
    drop(hold);
    worker.shutdown().unwrap();
}

#[test]
fn artwork_fairness_services_playback_then_artwork_and_collection_without_reply_polling() {
    let (box_, worker) = fixture("artwork-fairness", 1);
    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let path = box_.paths.root().join("generated.wav");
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
    let hold = worker.control.collections.step_gate.arm();
    worker
        .try_collection(4, c::Request::State, c::Cancellation::default())
        .unwrap();
    wait(|| {
        worker
            .control
            .collections
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    let client2 = client.clone();
    let join = thread::spawn(move || {
        client2
            .resolve(
                Request {
                    request_id: 1,
                    scope: Some(scope.token),
                    demand: demand(scope, 1),
                },
                &Cancellation::default(),
            )
            .unwrap()
    });
    wait(|| {
        worker
            .control
            .artwork
            .slot
            .lock()
            .unwrap()
            .pending
            .is_some()
    });
    let (tx, rx) = mpsc::sync_channel(1);
    worker
        .control
        .proof
        .install_test_work(playback_authority::Work {
            track: track(1),
            facts,
            reply: playback_authority::ProofReply::Check(tx),
        });
    let ordinary_before = worker.control.completed.load(Ordering::Acquire);
    worker.try_source(track(1), 900).unwrap();
    let art_hold = worker.control.artwork.step_gate.arm();
    drop(hold);
    wait(|| {
        worker
            .control
            .artwork
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    assert_eq!(worker.playback_authority().proof_queries(), 1);
    assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_err());
    assert!(worker.control.completed.load(Ordering::Acquire) > ordinary_before);
    // The independent lane runs even though the collection result is unpolled.
    let reply = worker.poll_collection().unwrap();
    assert!(reply.result().is_ok());
    drop(reply);
    let collection_hold = worker.control.collections.step_gate.arm();
    worker
        .try_collection(5, c::Request::State, c::Cancellation::default())
        .unwrap();
    drop(art_hold);
    let reply = join.join().unwrap();
    assert!(matches!(reply.observation(), Observation::Current(_)));
    drop(reply);
    wait(|| {
        worker
            .control
            .collections
            .step_gate
            .reached
            .load(Ordering::Acquire)
    });
    let client2 = client.clone();
    let join = thread::spawn(move || {
        client2
            .resolve(
                Request {
                    request_id: 2,
                    scope: Some(scope.token),
                    demand: demand(scope, 1),
                },
                &Cancellation::default(),
            )
            .unwrap()
    });
    wait(|| {
        worker
            .control
            .artwork
            .slot
            .lock()
            .unwrap()
            .pending
            .is_some()
    });
    drop(collection_hold);
    let reply = join.join().unwrap();
    assert!(matches!(reply.observation(), Observation::Current(_)));
    drop(reply);
    drop(worker.poll_collection());
    worker.shutdown().unwrap();
}

#[test]
fn rich_sorted_returns_bounded_progress_and_matches_title_order() {
    let (box_, worker) = fixture("rich-sorted", 270);
    worker.shutdown().unwrap();
    let db = Database::open(box_.paths.clone()).unwrap();
    seed_rich_selected_metadata(&db, 270);
    let base = db
        .create_playlist(CollectionName::new("Sorted").unwrap())
        .unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(base))
        .unwrap();
    let ids: Vec<_> = (1..=270).rev().map(track).collect();
    for chunk in ids.chunks(128) {
        db.stage_membership_chunk(draft, chunk).unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    let stamp = db.publish_membership_snapshot(draft).unwrap();
    db.discard_membership_snapshot(draft).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(box_.paths.clone()).unwrap();
    let scope = open(
        &worker,
        Source::Members {
            stamp,
            query: Query::ordered("artist", SortColumn::Title, Direction::Ascending).unwrap(),
            order: MemberOrder::Sorted,
        },
    );
    let mut progress_calls = 0;
    loop {
        let reply = selection(
            &worker,
            s::Request::RichPage {
                token: scope.token,
                start: 129,
            },
        );
        match reply.result().unwrap() {
            c::Response::Selection(s::Response::RichProgress { progress, .. }) => {
                assert!(progress.inspected <= 128);
                progress_calls += 1;
                assert!(progress_calls < 10);
            }
            c::Response::Selection(s::Response::RichPage(page)) => {
                assert_eq!(page.rows().next().unwrap().track(), track(130));
                assert_eq!(page.rows().next().unwrap().ordinal(), 129);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(progress_calls > 1);
    worker.shutdown().unwrap();
}

#[test]
fn artwork_card_source_is_registered_provenance_independent_of_table_scope() {
    let (_box_,worker)=fixture("artwork-card-provenance",2);
    let scope=open(&worker,songs()); let client=worker.artwork_authority();
    let cancel=Cancellation::default();
    let original=client.resolve(Request {request_id:1,scope:Some(scope.token),demand:demand(scope,1)},&cancel).unwrap();
    let Observation::Current(source)=original.observation() else {panic!("source")};
    let target=crate::metadata::artwork::DisplayTarget {track:track(1),source:crate::metadata::artwork::SourceObservation::from_source(source),incarnation:1,database:worker.database_generation()};
    drop(original);
    selection(&worker,s::Request::RetireScope(scope.token));
    let request=Request {request_id:2,scope:None,demand:DemandStamp {table_scope:0,library_revision:worker.artwork_generation(),..demand(scope,1)}};
    assert!(matches!(client.resolve_card(request,target.clone(),&cancel).unwrap().observation(),Observation::Current(_)));
    let mut wrong=target.clone();wrong.source.mtime_ns+=1;
    assert!(matches!(client.resolve_card(request,wrong,&cancel).unwrap().observation(),Observation::Stale));
    assert!(matches!(client.resolve(request,&cancel).unwrap().observation(),Observation::Stale));
    let mut wrong=target;wrong.database+=1;
    assert!(matches!(client.resolve_card(request,wrong,&cancel).unwrap().observation(),Observation::Stale));
    worker.shutdown().unwrap();
}

#[test]
fn artwork_original_generation_rejects_lagging_snapshot_even_with_equal_source_hints() {
    let (_box_,worker)=fixture("artwork-lagging-generation",1);
    let scope=open(&worker,songs());let client=worker.artwork_authority();
    let request=Request {request_id:1,scope:Some(scope.token),demand:demand(scope,1)};
    let cancel=Cancellation::default();let generation=worker.artwork_generation();
    assert!(matches!(client.resolve_at_generation(request,None,generation,&cancel).unwrap().observation(),Observation::Current(_)));
    let hold=worker.control.artwork.step_gate.arm();
    let rpc=client.clone();let call=thread::spawn(move || rpc.resolve_at_generation(request,None,generation,&Cancellation::default()));
    wait(||worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    client.generation_clock().advance();
    drop(hold);
    assert!(matches!(call.join().unwrap().unwrap().observation(),Observation::Stale));
    assert!(matches!(client.resolve_at_generation(request,None,generation+1,&cancel).unwrap().observation(),Observation::Current(_)));
    worker.shutdown().unwrap();
}

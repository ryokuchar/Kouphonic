use super::*;
use crate::{
    database::tests::seed,
    library_fields::{
        FieldId,
        projection::{ProjectionStamp, RegistryStamp},
    },
    test_support::Sandbox,
};
use std::time::{Duration, Instant};
fn call(worker: &LibraryWorker, request: Request) -> Reply {
    worker
        .try_collection(71, request, Cancellation::default())
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(reply) = worker.poll_collection() {
            return reply;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn fixture() -> (Sandbox, LibraryWorker) {
    let sandbox = Sandbox::new("field-worker-routing");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 300).unwrap();
    db.seed_group_metadata_fixture();
    // ConfiguredEmpty population captures finite source observations as well.
    db.action_test_connection()
        .execute("UPDATE tracks SET file_bytes=0,modified_ns=1", [])
        .unwrap();
    // Complete independently authorized population before capturing page stamps.
    crate::database::tests::r1_settle_registry_fixture(&db);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    (sandbox, worker)
}
fn registry() -> RegistryStamp {
    RegistryStamp {
        incarnation: 71,
        presentation_revision: 1,
        extraction_revision: 1,
    }
}
#[test]
fn field_worker_group_catalog_and_filtered_scope_share_original_mailbox() {
    let (_sandbox, worker) = fixture();
    let start = Instant::now();
    let group = loop {
        let reply = call(
            &worker,
            Request::FieldGroups {
                field: FieldId::ARTIST,
                registry: registry(),
                after: None,
            },
        );
        match reply.result() {
            Ok(Response::Groups(page)) => {
                let rows = page.view().rows();
                assert_eq!(rows.len(), 1);
                assert!(rows[0].missing());
                assert_eq!(rows[0].track_count(), 300);
                break rows[0].id();
            }
            Err(LibraryError::Io(e))
                if e.get_ref()
                    .and_then(|e| e.downcast_ref::<CollectionError>())
                    == Some(&CollectionError::Busy) => {}
            other => panic!("{other:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(15));
    };
    let reply = call(
        &worker,
        Request::Selection(selection::Request::OpenScope {
            source: selection::Source::Songs(
                Query::new("", crate::query::Direction::Ascending)
                    .unwrap()
                    .in_group(group),
            ),
            query_epoch: 17,
            display_epoch: 19,
        }),
    );
    let token = match reply.result().unwrap() {
        Response::Selection(selection::Response::Scope { token, .. }) => *token,
        other => panic!("{other:?}"),
    };
    drop(reply);
    for _ in 0..100 {
        let reply = call(
            &worker,
            Request::Selection(selection::Request::BuildScope(token)),
        );
        if let Response::Selection(selection::Response::Progress(p)) = reply.result().unwrap() {
            if p.complete {
                assert_eq!(p.rows, 300);
                break;
            }
        }
    }
    let reply = call(
        &worker,
        Request::Selection(selection::Request::Summary(token)),
    );
    let Response::Selection(selection::Response::Summary(p)) = reply.result().unwrap() else {
        panic!()
    };
    assert_eq!(p.total_count, Some(300));
    drop(reply);
    worker.shutdown().unwrap();
}
#[test]
fn field_worker_packed_page_scalar_navigation_exact_display_and_unique_reply() {
    let (_sandbox, worker) = fixture();
    let reply = call(
        &worker,
        Request::Selection(selection::Request::OpenScope {
            source: selection::Source::Songs(
                Query::new("", crate::query::Direction::Ascending).unwrap(),
            ),
            query_epoch: 27,
            display_epoch: 29,
        }),
    );
    let (token, library) = match reply.result().unwrap() {
        Response::Selection(selection::Response::Scope {
            token,
            library_revision,
        }) => (*token, *library_revision),
        other => panic!("{other:?}"),
    };
    drop(reply);
    let projection = ProjectionStamp {
        registry: registry(),
        database_revision: library,
        scope_revision: library,
        scope_id: token.table_scope(),
        display_generation: 29,
    };
    let mut got = None;
    for _ in 0..100 {
        let reply = call(
            &worker,
            Request::Selection(selection::Request::FieldPage {
                token,
                projection,
                start: 1,
            }),
        );
        match reply.result().unwrap() {
            Response::Selection(selection::Response::Fields(page)) => {
                assert_eq!(page.view().start(), 1);
                assert_eq!(page.view().rows().len(), 128);
                got = Some((page.view().rows()[0].id(), reply));
                break;
            }
            Response::Selection(selection::Response::RichProgress { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    let (track, held) = got.expect("Prepared page must complete");
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(
        worker.try_collection(72, Request::State, Cancellation::default()),
        Err(Admission::QueueFull)
    );
    drop(held);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let reply = call(
        &worker,
        Request::Selection(selection::Request::FieldAnchor {
            token,
            projection,
            track,
        }),
    );
    let anchor = match reply.result().unwrap() {
        Response::Selection(selection::Response::FieldAnchor(a)) => *a,
        other => panic!("{other:?}"),
    };
    assert_eq!(anchor.rank, 1);
    drop(reply);
    let reply = call(
        &worker,
        Request::Selection(selection::Request::FieldNeighbor {
            token,
            anchor,
            direction: Navigation::Next,
        }),
    );
    let Response::Selection(selection::Response::FieldNeighbor(Some(next))) =
        reply.result().unwrap()
    else {
        panic!()
    };
    assert_eq!(next.rank, 2);
    drop(reply);
    let mut forged = projection;
    forged.display_generation += 1;
    let reply = call(
        &worker,
        Request::Selection(selection::Request::FieldPage {
            token,
            projection: forged,
            start: 1,
        }),
    );
    assert!(reply.result().is_err());
    drop(reply);
    worker.shutdown().unwrap();
}

#[test]
fn field_worker_legacy_routes_reject_dynamic_queries_before_settled_count_or_payload() {
    let (_sandbox, worker) = fixture();
    for query in [
        Query::for_field("", FieldId::ARTIST, crate::query::Direction::Ascending).unwrap(),
        Query::new("", crate::query::Direction::Ascending)
            .unwrap()
            .in_group(crate::query::GroupId::new(1).unwrap()),
    ] {
        let token = worker.select_query(query.clone()).unwrap();
        assert_eq!(worker.try_page(&token, 0), Err(Admission::StaleQuery));
        assert_eq!(
            worker.try_count_reusing(
                &token,
                Some(SettledCount {
                    db_generation: 1,
                    count: 999
                })
            ),
            Err(Admission::StaleQuery)
        );
        let anchor = Anchor::new("stale prefix", TrackId::new(1).unwrap()).unwrap();
        assert_eq!(
            worker.try_neighbor(&query, &anchor, Navigation::Next, 1),
            Err(Admission::StaleQuery)
        );
        assert_eq!(worker.page_metrics().used_slots, 0);
    }
    worker.shutdown().unwrap();
}

#[test]
fn field_worker_owned_page_releases_mailbox_but_retains_payload_reservation() {
    let (_sandbox, worker) = fixture();
    let reply = call(&worker, Request::State);
    let request_id = reply.request_id();
    let reply = match reply.into_field_page() {
        Ok(_) => panic!("A state reply must retain its original owner"),
        Err(reply) => reply,
    };
    assert_eq!(reply.request_id(), request_id);
    assert!(matches!(reply.result(), Ok(Response::State(_))));
    assert_eq!(worker.try_collection(72, Request::State, Cancellation::default()),
        Err(Admission::QueueFull));
    drop(reply);
    let reply = call(&worker, Request::Selection(selection::Request::OpenScope {
        source: selection::Source::Songs(Query::new("", crate::query::Direction::Ascending).unwrap()),
        query_epoch: 27, display_epoch: 29,
    }));
    let (token, library) = match reply.result().unwrap() {
        Response::Selection(selection::Response::Scope { token, library_revision }) => (*token, *library_revision),
        other => panic!("{other:?}"),
    };
    drop(reply);
    let projection = ProjectionStamp {
        registry: registry(), database_revision: library, scope_revision: library,
        scope_id: token.table_scope(), display_generation: 29,
    };
    let mut got = None;
    for _ in 0..100 {
        let reply = call(&worker, Request::Selection(selection::Request::FieldPage {
            token, projection, start: 0,
        }));
        if matches!(reply.result(), Ok(Response::Selection(selection::Response::Fields(_)))) {
            got = Some(reply);
            break;
        }
        assert!(matches!(reply.result(), Ok(Response::Selection(selection::Response::RichProgress { .. }))));
    }
    let reply = got.expect("Prepared page must complete");
    let Response::Selection(selection::Response::Fields(view)) = reply.result().unwrap() else { panic!() };
    let rows = view.view().rows().as_ptr();
    let page = reply.into_field_page().ok().expect("Packed page transfers");
    assert_eq!(page.rows().as_ptr(), rows);
    assert_eq!(page.stamp(), projection);
    assert_eq!(page.rows().len(), 128);
    assert_eq!(Arc::strong_count(&page), 1);
    assert_eq!(worker.page_metrics().used_slots, 1);
    drop(call(&worker, Request::State));
    let budget = worker.budget.clone();
    worker.shutdown().unwrap();
    assert_eq!(page.rows().as_ptr(), rows);
    let retained = page.clone();
    drop(page);
    assert_eq!(budget.metrics().used_slots, 1);
    drop(retained);
    assert_eq!(budget.metrics().used_slots, 0);
}

//! Actual ACK publication and original collection router; generated empty DB only.
use super::*;
use crate::worker::collections::{self as w, groups as g};

fn request(
    owner: &mut Owner,
    app: &Application,
    client: CollectionClient,
    local: u64,
    request: w::Request,
) -> CollectionCompletion {
    // This helper constructs fresh intent at this call; it does not renew a
    // held UI gesture. Token-bearing continuation remains admissible unsynced.
    if let Some(proof) = owner.view.fields.action_proof() {
        app.try_field_collection_request(client, local, request, proof)
            .unwrap();
    } else {
        app.try_collection_request(client, local, request).unwrap();
    }
    let start = std::time::Instant::now();
    loop {
        owner.metadata_save_tick();
        let edge = owner.collection_tick();
        owner.publish();
        if edge {
            owner.notify_collection_continuation();
        }
        if let Some(completion) = app.take_collection_completion() {
            return completion;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn dynamic(completion: &CollectionCompletion) -> &w::Response {
    assert!(!completion.reclaim_rolled_back);
    assert!(completion.policy.is_none());
    let Ok(CollectionPayload::Dynamic(reply)) = &completion.result else {
        panic!("Expected original dynamic reply: {completion:?}");
    };
    reply.result().unwrap()
}

#[test]
fn bulk_integration_ack_document_group_client_receipt_and_close_drain() {
    let sandbox = crate::test_support::Sandbox::new("bulk-integration-router");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let start = std::time::Instant::now();
    while !owner.view.fields.ready() {
        owner.metadata_save_tick();
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
    let publication = owner.view.fields.clone();
    let document = publication.registry_document.as_ref().unwrap();
    assert!(Arc::ptr_eq(
        document,
        owner.settings_writer.field_mirror.desired.as_ref().unwrap()
    ));
    let mut local = 0;
    let library_revision = owner.library.database_generation();
    let scope = loop {
        local += 1;
        let completion = request(
            &mut owner,
            &app,
            CollectionClient::Groups,
            local,
            w::Request::GroupsSelection(g::Request::OpenScope {
                field: FieldId::ARTIST,
                registry: publication.stamp.unwrap(),
                registry_document: g::RegistryDocument::new(document.clone()).unwrap(),
                library_revision,
                catalog_epoch: 1,
                order: g::CatalogOrder::MissingFoldedAscV1,
            }),
        );
        if completion.policy == Some(crate::collections::CollectionError::Busy) {
            assert!(start.elapsed() < Duration::from_secs(15));
            continue;
        }
        let w::Response::GroupsSelection(g::Response::Scope(scope)) = dynamic(&completion) else {
            panic!()
        };
        break *scope;
    };
    local += 1;
    let completion = request(
        &mut owner,
        &app,
        CollectionClient::Groups,
        local,
        w::Request::GroupsSelection(g::Request::ContinueScope(scope)),
    );
    assert!(matches!(
        dynamic(&completion),
        w::Response::GroupsSelection(g::Response::Progress {
            complete: true,
            count: 0,
            ..
        })
    ));
    drop(completion);
    local += 1;
    let completion = request(
        &mut owner,
        &app,
        CollectionClient::Groups,
        local,
        w::Request::GroupsSelection(g::Request::Summary(scope)),
    );
    assert!(matches!(
        dynamic(&completion),
        w::Response::GroupsSelection(g::Response::Summary(g::Summary {
            total_count: Some(0),
            checked_count: 0,
            all_pending: false,
            ..
        }))
    ));
    drop(completion);
    let page = request(
        &mut owner,
        &app,
        CollectionClient::Catalog,
        1,
        w::Request::FieldGroups {
            field: scope.field,
            registry: scope.registry,
            after: None,
        },
    );
    let w::Response::Groups(page_view) = dynamic(&page) else {
        panic!()
    };
    let receipt = page_view.receipt();
    assert!(page_view.view().rows().is_empty());
    local += 1;
    app.try_collection_request(
        CollectionClient::Groups,
        local,
        w::Request::GroupsSelection(g::Request::BindPage {
            token: scope,
            receipt,
            page_request: 1,
            display_generation: 1,
        }),
    ).unwrap();
    // A polled rich reply still owns the worker slot. The subsequent request
    // stays queued with its original ticket until the receiver drops the reply.
    owner.collection_tick();
    assert!(app.take_collection_completion().is_none());
    drop(page);
    let start = std::time::Instant::now();
    let completion = loop {
        owner.collection_tick();
        if let Some(completion) = app.take_collection_completion() {
            break completion;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    };
    assert_eq!(completion.client, CollectionClient::Groups);
    assert_eq!(completion.local_ticket, local);
    assert!(matches!(
        dynamic(&completion),
        w::Response::GroupsSelection(g::Response::PageChecks { len: 0, .. })
    ));
    drop(completion);
    app.begin_collection_close();
    local += 1;
    assert!(matches!(
        app.try_collection_request(
            CollectionClient::Groups,
            local,
            w::Request::GroupsSelection(g::Request::Summary(scope))
        ),
        Err((CommandAdmission::Closed, _))
    ));
    // Confirmed nonadmission does not consume the client ticket.
    let completion = request(
        &mut owner,
        &app,
        CollectionClient::Groups,
        local,
        w::Request::GroupsSelection(g::Request::RetireScope(scope)),
    );
    assert!(matches!(
        dynamic(&completion),
        w::Response::GroupsSelection(g::Response::Done)
    ));
    drop(completion);
    loop {
        local += 1;
        let completion = request(
            &mut owner,
            &app,
            CollectionClient::Groups,
            local,
            w::Request::GroupsSelection(g::Request::Reclaim),
        );
        let w::Response::GroupsSelection(g::Response::Reclaimed { removed, pending }) =
            dynamic(&completion)
        else {
            panic!()
        };
        assert!(*removed <= 128);
        if !pending {
            break;
        }
    }
    assert!(app.collection_close_ready());
    app.request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

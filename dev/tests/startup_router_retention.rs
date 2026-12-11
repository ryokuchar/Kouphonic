//! Scoped production mailbox construction, bounded admission and original close.
use super::*;
use crate::performance_support::allocations;
include!("startup_legacy_router.rs");

#[test]
fn startup_retention_router_defers_dormant_backing_and_reuses_after_drain() {
    let (legacy, old_calls, old_bytes) = allocations(legacy_mailbox);
    let (mut mailbox, calls, bytes) = allocations(Mailbox::default);
    println!("STARTUP_RETENTION router_legacy calls={old_calls} requested_bytes={old_bytes}");
    assert!(old_bytes > bytes && old_calls > calls);
    assert_eq!(old_calls - calls, 3);
    assert_eq!(
        old_bytes - bytes,
        (CLIENTS * size_of::<Submission>()
            + (CLIENTS + 1) * size_of::<CollectionCompletion>()
            + 32 * size_of::<QueueAcknowledgment>()) as u64
    );
    drop(legacy);
    println!(
        "STARTUP_RETENTION router_default calls={calls} requested_bytes={bytes} inbox_capacity={} completed_capacity={} acknowledgments_capacity={} inbox_slot_bytes={} completion_slot_bytes={} acknowledgment_slot_bytes={}",
        mailbox.inbox.capacity(),
        mailbox.completed.capacity(),
        mailbox.acknowledgments.capacity(),
        size_of::<Submission>(),
        size_of::<CollectionCompletion>(),
        size_of::<QueueAcknowledgment>()
    );
    assert_eq!(
        (
            mailbox.inbox.capacity(),
            mailbox.completed.capacity(),
            mailbox.acknowledgments.capacity()
        ),
        (0, 0, 0)
    );
    for local in 1..=CLIENTS as u64 {
        mailbox.push_submission(Submission {
            client: CollectionClient::Catalog,
            local,
            request: w::Request::PlaylistCount,
        });
    }
    let capacity = mailbox.inbox.capacity();
    assert_eq!(capacity, CLIENTS);
    mailbox.inbox.clear();
    let ((), calls, bytes) = allocations(|| {
        for local in 1..=CLIENTS as u64 {
            mailbox.push_submission(Submission {
                client: CollectionClient::Catalog,
                local,
                request: w::Request::PlaylistCount,
            });
        }
    });
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(mailbox.inbox.capacity(), capacity);
}

#[test]
fn startup_retention_router_sparse_inbox_retains_one_slot_and_never_exceeds_original_cap() {
    let mut mailbox = Mailbox::default();
    for local in 1..=CLIENTS as u64 {
        mailbox.push_submission(Submission {
            client: CollectionClient::Catalog,
            local,
            request: w::Request::PlaylistCount,
        });
        assert!(mailbox.inbox.capacity() <= CLIENTS);
        if local == 1 {
            assert_eq!(mailbox.inbox.capacity(), 1);
        }
    }
    assert_eq!(mailbox.inbox.len(), CLIENTS);
    let capacity = mailbox.inbox.capacity();
    mailbox.inbox.clear();
    assert_eq!(mailbox.inbox.capacity(), capacity);
}

#[test]
fn startup_retention_router_admission_rejects_same_busy_client_until_actual_completion() {
    let root = crate::test_support::Sandbox::new("startup-router-admission");
    let mut owner = super::super::tests::owner(&root);
    let app = Application {
        shared: owner.shared.clone(),
        owner: Mutex::new((None, false)),
    };
    let mut take = || {
        let start = std::time::Instant::now();
        loop {
            owner.collection_tick();
            if let Some(completion) = app.take_collection_completion() {
                break completion;
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
    };
    app.try_collection_request(CollectionClient::Catalog, 901, w::Request::PlaylistCount)
        .unwrap();
    let error = app
        .try_collection_request(CollectionClient::Catalog, 902, w::Request::PlaylistCount)
        .unwrap_err();
    assert_eq!(error.0, CommandAdmission::Full);
    let completion = take();
    assert_eq!(completion.local_ticket, 901);
    assert!(completion.result.is_ok());
    drop(completion);
    app.try_collection_request(CollectionClient::Catalog, 902, w::Request::PlaylistCount)
        .unwrap();
    let completion = take();
    assert_eq!(completion.local_ticket, 902);
    assert!(completion.result.is_ok());
    drop(completion);
    drop(take);
    app.request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

//! Real owner/mailbox and SQLite worker regressions. Generated data only.
#[path = "../../dev/tests/seen_revision_application.rs"]
mod seen_revision;

use super::*;
use crate::{database::Database, query::SortColumn, test_support::Sandbox};
use std::time::Instant;

fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "settled count condition timed out"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn snapshot(app: &Application) -> ApplicationSnapshot {
    let mut value = None;
    wait(|| {
        value = app.snapshot();
        value.is_some()
    });
    value.unwrap()
}
pub(super) fn seed(sandbox: &Sandbox) {
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 512).unwrap();
    db.close().unwrap();
}
pub(super) fn owner(sandbox: &Sandbox) -> Owner {
    let mut owner = super::tests::owner(sandbox);
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.view.database_generation = owner.library.database_generation();
    owner.refresh_page();
    owner
}
pub(super) fn launch(mut owner: Owner) -> (Application, crate::worker::CountTestControl) {
    let control = owner.library.count_test_control();
    let shared = owner.shared.clone();
    let handle = thread::spawn(move || owner.run());
    (
        Application {
            shared,
            owner: std::sync::Mutex::new((Some(handle), false)),
        },
        control,
    )
}
fn send(app: &Application, make: impl Fn() -> Command) {
    wait(|| match app.try_command(make()) {
        Ok(()) => true,
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        other => panic!("command rejected: {other:?}"),
    });
}
pub(super) fn settled(app: &Application, request: u64, count: u64) -> ApplicationSnapshot {
    let mut result = None;
    wait(|| {
        let view = snapshot(app);
        let stamp = *app.shared.count_stamp.lock().unwrap();
        if view.query_request_id == request
            && view.count == count
            && stamp
                == Some(PageStamp {
                    query_generation: view.query_generation,
                    db_generation: view.database_generation,
                })
            && view
                .page
                .as_ref()
                .is_some_and(|p| p.stamp() == stamp.unwrap())
        {
            result = Some(view);
            true
        } else {
            false
        }
    });
    result.unwrap()
}
fn finish(app: Application) {
    app.request_close();
    wait(|| app.is_finished());
    assert_eq!(snapshot(&app).state, ApplicationState::Closed);
    app.join().unwrap();
}
fn close_owner(mut owner: Owner) {
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}
fn count_reply(owner: &Owner) -> LibraryResult {
    let mut result = None;
    wait(|| {
        result = owner.library.try_result();
        result.is_some()
    });
    result.unwrap()
}
fn ids(view: &ApplicationSnapshot) -> Vec<i64> {
    view.page
        .as_ref()
        .unwrap()
        .rows()
        .iter()
        .map(|r| r.id().get())
        .collect()
}

#[test]
fn library_ui_batch_query_resets_deep_viewport_before_frontend_poll() {
    let sandbox = Sandbox::new("library-ui-batch-query");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    let control = owner.library.count_test_control();
    owner.library.try_count(&owner.token).unwrap();
    owner.result(count_reply(&owner));
    assert_eq!(owner.view.count, 512);
    assert_eq!(control.executions(), 1);
    let old_generation = owner.view.query_generation;
    owner.command(Command::Viewport {
        offsets: [384, 512],
        query_generation: old_generation,
    });
    owner.command(Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 7,
    });
    assert_eq!(owner.view.query_request_id, 7);
    assert!(owner.view.query_generation > old_generation);
    // No new frontend viewport is supplied before the owner's first retries.
    owner.retries();
    let request = owner.viewport_inflight.unwrap();
    assert_eq!(request.offset, 0);
    assert_eq!(request.stamp.query_generation, owner.view.query_generation);
    owner.command(Command::Viewport {
        offsets: [384, 512],
        query_generation: old_generation,
    });
    assert_eq!(owner.viewport, Some([0, 128]));
    // The first page and same-filter count reuse complete on the actual worker.
    for _ in 0..2 {
        owner.result(count_reply(&owner));
    }
    assert_eq!(owner.view.viewport_pages.len(), 1);
    assert_eq!(owner.view.viewport_pages[0].offset(), 0);
    assert_eq!(owner.view.viewport_pages[0].stamp(), request.stamp);
    assert_eq!(owner.settled_count, Some(request.stamp));
    assert_eq!(control.executions(), 1);
    // Import/database changes call refresh_page, not replace_query: keep scroll.
    owner.command(Command::Viewport {
        offsets: [384, 512],
        query_generation: owner.view.query_generation,
    });
    owner.refresh_page();
    owner.retries();
    assert_eq!(owner.viewport_inflight.unwrap().offset, 384);
    assert_eq!(owner.viewport, Some([384, 512]));
    close_owner(owner);

    // Legacy single-page callers keep that mode while a new query starts at zero.
    let sandbox = Sandbox::new("library-ui-batch-single-page");
    let mut owner = super::tests::owner(&sandbox);
    owner.view.page_offset = 384;
    owner.command(Command::Query(
        Query::new("", Direction::Descending).unwrap(),
    ));
    owner.retries();
    assert!(owner.viewport.is_none());
    assert_eq!(owner.viewport_inflight.unwrap().offset, 0);
    close_owner(owner);
}

#[test]
fn settled_count_real_mailbox_sorts_acknowledge_and_execute_four_to_one() {
    let sandbox = Sandbox::new("settled-count-mailbox");
    seed(&sandbox);
    let (app, control) = launch(owner(&sandbox));
    let initial = settled(&app, 0, 512);
    assert_eq!(ids(&initial), (1..=128).collect::<Vec<_>>());
    let mut generation = initial.query_generation;
    let mut page_generation = initial.page_request_generation;
    drop(initial);
    for (request, column, direction) in [
        (1, SortColumn::Artist, Direction::Ascending),
        (2, SortColumn::Album, Direction::Descending),
        (3, SortColumn::Title, Direction::Descending),
    ] {
        send(&app, || Command::QueryRequest {
            query: Query::ordered("", column, direction).unwrap(),
            request_id: request,
        });
        let view = settled(&app, request, 512);
        assert!(view.query_generation > generation);
        assert!(view.page_request_generation > page_generation);
        let expected: Vec<i64> = if column == SortColumn::Title {
            (385..=512).rev().collect()
        } else {
            (1..=128).collect()
        };
        assert_eq!(ids(&view), expected);
        generation = view.query_generation;
        page_generation = view.page_request_generation;
    }
    assert_eq!(control.executions(), 1);
    println!(
        "SETTLED_COUNT integrated_owner_count_sql=1 baseline_expected=4 sorts=3 exact_page_ids=PASS"
    );
    finish(app);
}

#[test]
fn settled_count_successful_zero_reuses_but_initial_zero_has_no_proof() {
    let sandbox = Sandbox::new("settled-count-zero");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    assert!(owner.settled_count.is_none());
    assert_eq!(owner.view.count, 0);
    owner.command(Command::QueryRequest {
        query: Query::new("no-match", Direction::Ascending).unwrap(),
        request_id: 1,
    });
    assert!(owner.count_reuse.is_none());
    let (app, control) = launch(owner);
    drop(settled(&app, 1, 0));
    send(&app, || Command::QueryRequest {
        query: Query::ordered("NO-MATCH", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 2,
    });
    assert!(ids(&settled(&app, 2, 0)).is_empty());
    assert_eq!(control.executions(), 1);
    finish(app);
}

#[test]
fn settled_count_pending_real_sql_is_retired_by_a_mailbox_sort() {
    let sandbox = Sandbox::new("settled-count-pending");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.page_retry = false;
    let control = owner.library.count_test_control();
    control.hold_sql(true);
    let (app, _) = launch(owner);
    wait(|| control.sql_held());
    assert!(app.shared.count_stamp.lock().unwrap().is_none());
    send(&app, || Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 1,
    });
    wait(|| snapshot(&app).query_request_id == 1);
    assert!(app.shared.count_stamp.lock().unwrap().is_none());
    control.hold_sql(false);
    drop(settled(&app, 1, 512));
    assert_eq!(control.executions(), 2);
    finish(app);
}

#[test]
fn settled_count_real_sql_failure_cannot_supply_reuse_proof() {
    let sandbox = Sandbox::new("settled-count-failure");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.page_retry = false;
    let control = owner.library.count_test_control();
    control.fail_count(true);
    let (app, _) = launch(owner);
    wait(|| snapshot(&app).error.is_some());
    assert!(app.shared.count_stamp.lock().unwrap().is_none());
    assert_eq!(control.executions(), 1);
    control.fail_count(false);
    send(&app, || Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Ascending).unwrap(),
        request_id: 1,
    });
    drop(settled(&app, 1, 512));
    assert_eq!(control.executions(), 2);
    finish(app);
}

#[test]
fn settled_count_changed_filter_recounts_and_matches_independent_ids() {
    let sandbox = Sandbox::new("settled-count-filter");
    seed(&sandbox);
    let (app, control) = launch(owner(&sandbox));
    drop(settled(&app, 0, 512));
    send(&app, || Command::QueryRequest {
        query: Query::new("曲00000002", Direction::Ascending).unwrap(),
        request_id: 1,
    });
    assert_eq!(ids(&settled(&app, 1, 10)), (21..=30).collect::<Vec<_>>());
    send(&app, || Command::QueryRequest {
        query: Query::ordered("曲00000002", SortColumn::Title, Direction::Descending).unwrap(),
        request_id: 2,
    });
    assert_eq!(
        ids(&settled(&app, 2, 10)),
        (21..=30).rev().collect::<Vec<_>>()
    );
    assert_eq!(control.executions(), 2);
    finish(app);
}

#[test]
fn settled_count_obsolete_query_reply_does_not_clear_newer_proof() {
    let sandbox = Sandbox::new("settled-count-stale");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.library.try_count(&owner.token).unwrap();
    let old = count_reply(&owner);
    owner.command(Command::QueryRequest {
        query: Query::new("no-match", Direction::Ascending).unwrap(),
        request_id: 1,
    });
    owner.library.try_count(&owner.token).unwrap();
    owner.result(count_reply(&owner));
    let proof = owner.settled_count;
    assert!(proof.is_some());
    owner.result(old);
    assert_eq!(owner.settled_count, proof);
    owner.result(LibraryResult::Failure {
        query_generation: owner.token.generation() - 1,
        db_generation: owner.library.database_generation(),
        request_id: None,
        error: crate::worker::LibraryError::InvalidOffset,
    });
    assert_eq!(owner.settled_count, proof);
    close_owner(owner);
}

#[test]
fn settled_count_current_failure_and_terminal_retire_unsent_offers() {
    let sandbox = Sandbox::new("settled-count-terminal");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.library.try_count(&owner.token).unwrap();
    owner.result(count_reply(&owner));
    owner.command(Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Ascending).unwrap(),
        request_id: 1,
    });
    assert!(owner.count_reuse.is_some());
    owner.result(LibraryResult::Failure {
        query_generation: owner.token.generation(),
        db_generation: owner.library.database_generation(),
        request_id: None,
        error: crate::worker::LibraryError::InvalidOffset,
    });
    assert!(owner.count_reuse.is_none());
    assert!(owner.settled_count.is_none());
    owner.result(LibraryResult::Terminated("generated terminal".into()));
    owner.result(LibraryResult::Count {
        query_generation: owner.token.generation(),
        db_generation: owner.library.database_generation(),
        count: 512,
    });
    assert_eq!(owner.view.count, 0);
    assert!(owner.settled_count.is_none());
    assert!(!owner.count_retry);
    close_owner(owner);
}

#[test]
fn settled_count_selection_identity_and_stale_row_ack_survive_sort() {
    let sandbox = Sandbox::new("settled-count-selection");
    seed(&sandbox);
    let (app, control) = launch(owner(&sandbox));
    let initial = settled(&app, 0, 512);
    let stamp = initial.page.as_ref().unwrap().stamp();
    let id = initial.page.as_ref().unwrap().rows()[0].id();
    drop(initial);
    send(&app, || Command::SelectStamped { track: id, stamp });
    wait(|| snapshot(&app).selected == Some(id));
    send(&app, || Command::QueryRequest {
        query: Query::ordered("", SortColumn::Title, Direction::Descending).unwrap(),
        request_id: 1,
    });
    let changed = settled(&app, 1, 512);
    assert_eq!(changed.selected, Some(id));
    assert!(!ids(&changed).contains(&id.get()));
    drop(changed);
    let requested = app.begin_row(true).unwrap();
    let mut admitted = None;
    wait(|| match app.try_row(requested, id, stamp) {
        Ok(ticket) => {
            admitted = Some(ticket);
            true
        }
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        other => panic!("row rejected at admission: {other:?}"),
    });
    let ticket = admitted.unwrap();
    wait(|| {
        app.snapshot()
            .unwrap()
            .row_ack
            .is_some_and(|ack| ack.ticket == ticket)
    });
    let rejected = snapshot(&app);
    assert_eq!(rejected.row_ack.unwrap().outcome, RowOutcome::Rejected);
    assert_eq!(rejected.selected, Some(id));
    assert!(rejected.playback.is_none());
    assert_eq!(control.executions(), 1);
    finish(app);
}

#[test]
fn settled_count_real_owner_preserves_captured_selection_query() {
    let sandbox = Sandbox::new("settled-count-captured");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.library.try_page(&owner.token, 0).unwrap();
    owner.result(count_reply(&owner));
    owner.library.try_count(&owner.token).unwrap();
    owner.result(count_reply(&owner));
    let page = owner.view.page.as_ref().unwrap();
    let id = page.rows()[0].id();
    let stamp = page.stamp();
    owner.command(Command::SelectStamped { track: id, stamp });
    owner.command(Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 1,
    });
    assert_eq!(owner.view.selected, Some(id));
    assert_eq!(
        owner.selected_query.as_ref().unwrap().column(),
        SortColumn::Title
    );
    assert_eq!(owner.query.column(), SortColumn::Artist);
    assert!(!owner.activation_is_current(id, stamp));
    close_owner(owner);
}

#[test]
fn settled_count_close_wakes_pending_sql_and_joins_actual_owners() {
    let sandbox = Sandbox::new("settled-count-close");
    seed(&sandbox);
    let mut owner = owner(&sandbox);
    owner.page_retry = false;
    let control = owner.library.count_test_control();
    control.hold_sql(true);
    let (app, _) = launch(owner);
    wait(|| control.sql_held());
    finish(app);
}

#[test]
fn settled_count_scanner_commit_recounts_and_rejects_old_page_activation() {
    let sandbox = Sandbox::new("settled-count-import");
    seed(&sandbox);
    let path = sandbox.paths.root().join("generated.wav");
    super::tests::wav(&path);
    let (app, control) = launch(owner(&sandbox));
    let initial = settled(&app, 0, 512);
    let old = initial.page.as_ref().unwrap().stamp();
    let id = initial.page.as_ref().unwrap().rows()[0].id();
    let revision = initial.database_generation;
    drop(initial);
    send(&app, || Command::Import(path.clone()));
    wait(|| {
        let v = snapshot(&app);
        v.import.finished() && v.database_generation > revision
    });
    let imported = settled(&app, 0, 513);
    assert_eq!(imported.import.committed, 1);
    assert!(imported.import.completion_fence && imported.import.reconciliation_complete);
    assert!(imported.database_generation > revision);
    assert_eq!(
        ids(&imported),
        std::iter::once(513).chain(1..128).collect::<Vec<_>>()
    );
    drop(imported);
    let after_import = control.executions();
    assert!(after_import >= 2);
    send(&app, || Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 1,
    });
    drop(settled(&app, 1, 513));
    assert_eq!(control.executions(), after_import);
    let requested = app.begin_row(true).unwrap();
    let mut admitted = None;
    wait(|| match app.try_row(requested, id, old) {
        Ok(ticket) => {
            admitted = Some(ticket);
            true
        }
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        other => panic!("row admission: {other:?}"),
    });
    let ticket = admitted.unwrap();
    wait(|| {
        app.snapshot()
            .unwrap()
            .row_ack
            .is_some_and(|ack| ack.ticket == ticket)
    });
    let v = snapshot(&app);
    assert_eq!(v.row_ack.unwrap().outcome, RowOutcome::Rejected);
    assert!(v.playback.is_none());
    finish(app);
}

#[test]
fn settled_count_rapid_mailbox_sorts_coalesce_to_the_latest_acknowledgment() {
    let sandbox = Sandbox::new("settled-count-rapid");
    seed(&sandbox);
    let owner = owner(&sandbox);
    let mailbox = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    for request in 1..=3 {
        mailbox
            .try_command(Command::QueryRequest {
                query: Query::ordered("", SortColumn::Date, Direction::Descending).unwrap(),
                request_id: request,
            })
            .unwrap();
    }
    assert_eq!(mailbox.shared.commands.lock().unwrap().len(), 1);
    // This diagnostic frontend owns no thread and must not close the real owner.
    let (app, control) = launch(owner);
    let view = settled(&app, 3, 512);
    assert_eq!(ids(&view), (1..=128).collect::<Vec<_>>());
    assert_eq!(control.executions(), 1);
    finish(app);
    drop(mailbox);
}

#[test]
fn settled_count_queuefull_offer_is_invalidated_by_scanner_revision() {
    let sandbox = Sandbox::new("settled-count-queue-revision");
    seed(&sandbox);
    let path = sandbox.paths.root().join("generated.wav");
    super::tests::wav(&path);
    let mut owner = owner(&sandbox);
    owner.library.try_count(&owner.token).unwrap();
    owner.result(count_reply(&owner));
    owner.command(Command::QueryRequest {
        query: Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 1,
    });
    let control = owner.library.count_test_control();
    control.hold_sql(true);
    owner.library.try_page(&owner.token, 0).unwrap();
    wait(|| control.sql_held());
    for _ in 0..4 {
        owner.library.try_count(&owner.token).unwrap();
    }
    owner.page_retry = false;
    owner.retries();
    assert!(owner.count_retry);
    assert!(owner.count_reuse.is_some());
    let revision = owner.library.database_generation();
    owner.library.try_import(&path).unwrap();
    control.hold_sql(false);
    wait(|| owner.library.import_progress().finished());
    assert!(owner.library.database_generation() > revision);
    let (app, _) = launch(owner);
    let view = settled(&app, 1, 513);
    assert_eq!(ids(&view), (1..=128).collect::<Vec<_>>());
    assert!(control.executions() >= 2);
    finish(app);
}

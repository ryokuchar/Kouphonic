//! Generated roots and software components only; no desktop/device/personal input.
use super::library_intent::table_artwork::{AuthorityResult, SourceAuthority};
use super::*;
use kouphonic::{
    metadata::artwork::DemandStamp,
    query::{Direction, Query},
    worker::{
        LibraryWorker, artwork_authority as sql,
        collections::{self as w, selection as s},
    },
};
use std::time::{Duration, Instant};
fn rpc(worker: &LibraryWorker, id: u64, request: w::Request) -> w::Reply {
    worker
        .try_collection(id, request, w::Cancellation::default())
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(reply) = worker.poll_collection() {
            assert_eq!(reply.request_id(), id);
            return reply;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
}
pub(super) fn open(
    view: &MainWindow,
    table: &table_binding::Binding,
    worker: &LibraryWorker,
) -> s::ScopeStamp {
    table
        .replace_scope(
            view,
            s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
            1,
            1,
        )
        .unwrap();
    let mut scope = None;
    while let Some((id, request)) = table.next() {
        let reply = rpc(worker, id, w::Request::Selection(request));
        let w::Response::Selection(response) = reply.result().unwrap() else {
            panic!()
        };
        if let s::Response::Scope {
            token,
            library_revision,
        } = response
        {
            scope = Some(s::ScopeStamp {
                token: *token,
                library_revision: *library_revision,
                collection: None,
            });
        }
        table.accept(view, id, response).unwrap();
        drop(reply);
    }
    let scope = scope.unwrap();
    table.adopt_scope(view, scope);
    scope
}
#[test]
fn root_host_uses_frozen_track_and_revokes_checkbox_publication_aba() {
    let sandbox = crate::test_support::Sandbox::new("composition-root-press");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let view = tests::isolated_component();
    view.set_ready(true);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let events = observed.clone();
    let table = table_binding::register(
        &view,
        Rc::new(move |intent, _, _| events.borrow_mut().push(intent)),
    );
    let scope = open(&view, &table, &worker);
    let track = TrackId::new(1).unwrap();
    table
        .publish_visible(
            &view,
            2,
            &[table_binding::Visible {
                index: 0,
                track,
                checked: Some(false),
            }],
        )
        .unwrap();
    let press = SongPress {
        valid: true,
        identity: "t:1".into(),
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        index: 0,
        action: 2,
        ..Default::default()
    };
    let ticket = view.invoke_table_press_begin(press.clone());
    assert!(!ticket.is_empty());
    let accepted = view.invoke_table_press_consume(ticket, press.clone());
    assert!(accepted.valid);
    view.invoke_table_intent(accepted, 0., 0.);
    assert_eq!(observed.borrow()[0].track, Some(track));
    let held = view.invoke_table_press_begin(press.clone());
    table.publish_check(&view, track, true);
    table.publish_check(&view, track, false);
    assert!(!view.invoke_table_press_consume(held, press.clone()).valid);
    let current = SongPress {
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        action: 0,
        ..press
    };
    let ticket = view.invoke_table_press_begin(current.clone());
    let accepted = view.invoke_table_press_consume(ticket, current);
    assert!(accepted.valid);
    view.invoke_table_intent(accepted, 0., 0.);
    let (id, request) = table.next().unwrap();
    assert!(matches!(request,s::Request::Click{track:t,checked:true,shift:false,..}if t==track));
    let reply = rpc(&worker, id, w::Request::Selection(request));
    let w::Response::Selection(response) = reply.result().unwrap() else {
        panic!()
    };
    table.accept(&view, id, response).unwrap();
    drop(reply);
    let reply = rpc(
        &worker,
        1000,
        w::Request::Selection(s::Request::InspectPoint {
            token: scope.token,
            track,
        }),
    );
    assert!(
        matches!(reply.result().unwrap(),w::Response::Selection(s::Response::Point(point))if point.checked)
    );
    drop(reply);
    table.leave(&view);
    while let Some((id, request)) = table.next() {
        let reply = rpc(&worker, 1000 + id, w::Request::Selection(request));
        let w::Response::Selection(response) = reply.result().unwrap() else {
            panic!()
        };
        table.accept(&view, id, response).unwrap();
        drop(reply);
    }
    assert!(table.actions.borrow().quiescent());
    drop(view);
    drop(table);
    worker.shutdown().unwrap();
}
#[test]
fn real_sql_adapter_preserves_busy_cancelled_stale_and_closed() {
    let sandbox = crate::test_support::Sandbox::new("composition-sql-authority");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let reply = rpc(
        &worker,
        1,
        w::Request::Selection(s::Request::OpenScope {
            source: s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
            query_epoch: 1,
            display_epoch: 1,
        }),
    );
    let w::Response::Selection(s::Response::Scope {
        token,
        library_revision,
    }) = reply.result().unwrap()
    else {
        panic!()
    };
    let token = *token;
    let library_revision = *library_revision;
    drop(reply);
    let stamp = DemandStamp {
        track_id: TrackId::new(1).unwrap(),
        library_revision,
        content_revision: 0,
        table_scope: token.table_scope(),
        demand_epoch: 1,
    };
    let client = worker.artwork_authority();
    let (mut adapter, binding) = table_authority::SqlAuthority::new(client.clone());
    binding.replace(Some(token));
    let held = client
        .resolve(
            sql::Request {
                request_id: 1,
                scope: Some(token),
                demand: stamp,
            },
            &sql::Cancellation::default(),
        )
        .unwrap();
    assert!(matches!(
        adapter.resolve(stamp, &sql::Cancellation::default()),
        AuthorityResult::Busy
    ));
    let cancel = sql::Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        adapter.resolve(stamp, &cancel),
        AuthorityResult::Cancelled
    ));
    drop(held);
    binding.replace(None);
    assert!(matches!(
        adapter.resolve(stamp, &sql::Cancellation::default()),
        AuthorityResult::Stale
    ));
    binding.replace(Some(token));
    worker.shutdown().unwrap();
    assert!(matches!(
        adapter.resolve(stamp, &sql::Cancellation::default()),
        AuthorityResult::Closed
    ));
}
#[test]
fn artwork_session_keeps_one_owner_until_join_and_renderer_retirement() {
    let sandbox = crate::test_support::Sandbox::new("composition-session-close");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let mut session = artwork_session::Session::default();
    assert!(!session.finish_renderer_retirement());
    session.attach(worker.artwork_authority()).unwrap();
    assert!(session.attach(worker.artwork_authority()).is_err());
    session.begin_close().unwrap();
    let start = Instant::now();
    while !session.poll_join().unwrap() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    assert!(session.finish_renderer_retirement());
    let usage = session.shutdown.as_ref().unwrap().usage;
    assert_eq!(usage.jobs, 0);
    assert_eq!(usage.retained, kouphonic::metadata::artwork::background::METADATA_BYTES + 512);
    worker.shutdown().unwrap();
}

#[test]
fn composed_129_single_row_component_ignores_unknown_checks_during_all_in_songs_and_detail() {
    use slint::{
        Model,
        platform::{PointerEventButton, WindowEvent},
    };
    let mut initial = Some(tests::isolated_component());
    for detail in [false, true] {
        let sandbox = crate::test_support::Sandbox::new("composed-all-single-row");
        let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, 129).unwrap();
        let mut playlist = db
            .create_playlist(kouphonic::collections::CollectionName::new("Generated129").unwrap())
            .unwrap();
        for id in 1..=129 {
            playlist = db
                .append_member(playlist, TrackId::new(id).unwrap())
                .unwrap();
        }
        db.close().unwrap();
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let view = initial.take().unwrap_or_else(|| MainWindow::new().unwrap());
        view.set_ready(true);
        view.set_section(if detail { 4 } else { 0 });
        view.set_detail_available(detail);
        view.set_detail_token("generated129".into());
        view.set_motion_speed_index(3);
        view.window().set_size(slint::LogicalSize::new(1150., 900.));
        let dispatched = Rc::new(std::cell::RefCell::new(Vec::new()));
        let received = dispatched.clone();
        let table = table_binding::register(&view, Rc::new(move |intent, _, _| {
            received.borrow_mut().push(intent);
        }));
        let query = Query::new("", Direction::Ascending).unwrap();
        let source = if detail {
            s::Source::Members {
                stamp: playlist,
                query,
                order: s::MemberOrder::Stored,
            }
        } else {
            s::Source::Songs(query)
        };
        table.replace_scope(&view, source, 1, 1).unwrap();
        let mut stamp = None;
        while let Some((local, request)) = table.next() {
            let reply = rpc(&worker, local, w::Request::Selection(request));
            let w::Response::Selection(response) = reply.result().unwrap() else {
                panic!()
            };
            if let s::Response::Scope {
                token,
                library_revision,
            } = response
            {
                stamp = Some(s::ScopeStamp {
                    token: *token,
                    library_revision: *library_revision,
                    collection: detail.then_some(playlist),
                });
            }
            table.accept(&view, local, response).unwrap();
            drop(reply);
        }
        let stamp = stamp.unwrap();
        for step in 0..8 {
            let reply = rpc(
                &worker,
                10_000 + step,
                w::Request::Selection(s::Request::BuildScope(stamp.token)),
            );
            let w::Response::Selection(s::Response::Progress(progress)) = reply.result().unwrap()
            else {
                panic!()
            };
            let complete = progress.complete;
            drop(reply);
            if complete {
                break;
            }
            assert!(step < 7);
        }
        table.adopt_scope(&view, stamp);
        let rows = slint::ModelRc::new(slint::VecModel::from(
            (0..129)
                .map(|_| slint::StandardListViewItem::from("Generated"))
                .collect::<Vec<_>>(),
        ));
        view.set_rows(rows.clone());
        view.set_detail_model(rows);
        let data = slint::ModelRc::new(slint::VecModel::from(vec![SongRow::default(); 129]));
        view.set_song_data(data.clone());
        view.set_detail_data(data);
        table
            .publish_visible(
                &view,
                129,
                &[table_binding::Visible {
                    index: 0,
                    track: TrackId::new(1).unwrap(),
                    checked: Some(false),
                }],
            )
            .unwrap();
        view.set_song_cells(slint::ModelRc::from(table.cells.clone()));
        view.set_detail_cells(slint::ModelRc::from(table.cells.clone()));
        let stale = SongPress {
            valid: true,
            identity: "t:1".into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            index: 0,
            action: 1,
            ..Default::default()
        };
        table.select_all(&view, true).unwrap();
        let (local, request) = table.next().unwrap();
        assert!(matches!(request, s::Request::BeginAll { .. }));
        let reply = rpc(&worker, local, w::Request::Selection(request));
        let w::Response::Selection(response) = reply.result().unwrap() else {
            panic!()
        };
        table.accept(&view, local, response).unwrap();
        drop(reply); // mailbox free; intentionally no point refresh
        // BeginAll preserves the immediate intended projection. A SingleRow
        // action depends on the realized identity, independently of that bit.
        assert!(table.cells.row_data(0).unwrap().ready);
        assert!(table.cells.row_data(0).unwrap().checked);
        assert_eq!(table.visible.borrow()[0].checked, Some(true));
        assert!(view.invoke_table_press_validate(stale.clone()).valid);
        // Retire the checkbox projection explicitly before exercising the
        // actual component's unknown-check path; do not assume Begin does it.
        table.invalidate_checks(&view);
        assert!(!table.cells.row_data(0).unwrap().ready);
        assert!(table.actions.borrow().all_pending());
        assert!(!view.get_collection_busy());
        assert!(!view.invoke_table_press_validate(stale.clone()).valid);
        for (action, shift) in [(0, false), (0, true), (4, false)] {
            let p = SongPress {
                action,
                shift,
                display: view.get_table_display(),
                index: if action == 4 { -1 } else { 0 },
                identity: if action == 4 { "".into() } else { "t:1".into() },
                ..stale.clone()
            };
            assert!(!view.invoke_table_press_validate(p).valid);
        }
        view.show().unwrap();
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            // No production motion owner is attached to this raw component.
            // Settle its real target geometry before using physical coordinates.
            view.set_shown_scene(view.get_target_scene());
            let _ = view.window().take_snapshot().unwrap();
        }
        let (x, y, h) = if detail {
            (
                view.get_detail_viewport_x(),
                view.get_detail_viewport_y(),
                view.get_detail_row_height(),
            )
        } else {
            (
                view.get_song_viewport_x(),
                view.get_song_viewport_y(),
                view.get_song_row_height(),
            )
        };
        let position = slint::LogicalPosition::new(x + 1.5 * h, y + 0.5 * h);
        // The title/artwork area uses right-click for row actions; a single
        // left-click is the separate highlight action with checkbox coherence.
        view.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        });
        // Observe the real component's frozen row intent at the Coordinator
        // boundary. Captures are no longer started by the table binding.
        {
            let events = dispatched.borrow();
            assert_eq!(events.len(), 1, "detail={detail}");
            assert_eq!(events[0].action, 1);
            assert_eq!(events[0].track, Some(TrackId::new(1).unwrap()));
            assert_eq!(events[0].scope, view.get_table_scope().as_str());
            assert_eq!(events[0].display, view.get_table_display().as_str());
        }
        assert!(table.actions.borrow().all_pending());
        table.leave(&view);
        while let Some((local, request)) = table.next() {
            let reply = rpc(&worker, local, w::Request::Selection(request));
            let w::Response::Selection(response) = reply.result().unwrap() else {
                panic!()
            };
            table.accept(&view, local, response).unwrap();
            drop(reply);
        }
        assert!(table.actions.borrow().quiescent());
        view.hide().unwrap();
        drop(view);
        drop(table);
        worker.shutdown().unwrap();
    }
}

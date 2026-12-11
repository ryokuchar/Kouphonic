//! Captured table intent, viewport requests and sort acknowledgment.
// Additive controller seams; composition remains the sole mailbox consumer.
#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/queue_footer_play.rs"]
    mod footer_tests;
}
#[allow(dead_code)]
#[path = "table_actions.rs"]
pub(super) mod table_actions;
#[allow(dead_code)]
#[path = "table_artwork.rs"]
pub(super) mod table_artwork;
#[allow(dead_code)]
#[path = "table_cells.rs"]
pub(super) mod table_cells;
#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/song_table.rs"]
    mod table_tests;
}
use super::{
    ContinuousModel, DisplayState, MainWindow, finish_action_feedback, finish_action_feedback_text,
    send, viewport_offsets,
};
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, Command, CommandAdmission, RowIntent,
        RowProgress,
    },
    query::TrackId,
};
use slint::{ComponentHandle, Model};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) fn advance_row_intent(
    app: &Application,
    view: &MainWindow,
    model: &ContinuousModel,
    intent: &Cell<Option<RowIntent>>,
    selected_global: &Cell<Option<(TrackId, i32)>>,
    snapshot: &ApplicationSnapshot,
) {
    let Some(mut pending) = intent.get() else {
        return;
    };
    if pending.displace(model.viewport.get()) {
        intent.set(None);
        return;
    }
    match pending.advance(
        app,
        snapshot,
        view.get_selected_index(),
        model.identity(pending.index),
    ) {
        RowProgress::Submitted(track) => {
            selected_global.set(Some((track, pending.index)));
            intent.set(Some(pending));
        }
        RowProgress::Finished(_) => intent.set(None),
        RowProgress::Pending => (),
    }
}
pub(super) fn update_play_availability(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    pending: bool,
) {
    super::transport_ui::project_play_availability(view, snapshot, pending);
}
pub(super) fn register_row_callbacks(
    view: &MainWindow,
    app: &Rc<Application>,
    model: &Rc<ContinuousModel>,
    intent: &Rc<Cell<Option<RowIntent>>>,
    selected_global: &Rc<Cell<Option<(TrackId, i32)>>>,
    state: &Rc<RefCell<DisplayState>>,
) {
    for activate in [false, true] {
        let app = app.clone();
        let model = model.clone();
        let intent = intent.clone();
        let selected_global = selected_global.clone();
        let state = state.clone();
        let weak = view.as_weak();
        let choose = move |index| {
            if let Some(view) = weak.upgrade()
                && view.get_ready()
                && !view.get_closing()
                && !view.get_sort_pending()
            {
                intent.set(None);
                if index < 0 || index as usize >= model.row_count() {
                    return;
                }
                if !view.get_playing() {
                    view.set_can_play(false);
                }
                match app.begin_row(activate) {
                    Ok(ticket) => {
                        finish_action_feedback(&view, &state, None);
                        intent.set(Some(RowIntent::new(index, model.stamp.get(), ticket)));
                        // A newly revealed missing row precedes the model's next
                        // viewport update. Only cached rows submit immediately.
                        if model.identity(index).is_some()
                            && let Some(snapshot) = app.snapshot()
                        {
                            advance_row_intent(
                                &app,
                                &view,
                                &model,
                                &intent,
                                &selected_global,
                                &snapshot,
                            );
                        }
                    }
                    Err(error) => finish_action_feedback_text(&view, &state, || {
                        Some(
                            format!(
                                "The row action was not accepted: {error:?}. Please try again."
                            )
                            .into(),
                        )
                    }),
                }
            }
        };
        if activate {
            view.on_activate_row(choose);
        } else {
            view.on_choose_row(choose);
        }
    }
    {
        let app = app.clone();
        let intent = intent.clone();
        let weak = view.as_weak();
        view.on_song_viewport_changed(move || {
            if let Some(view) = weak.upgrade() {
                view.invoke_retire_table_presses();
                if let Some(mut pending) = intent.get()
                    && pending.displace(viewport_offsets(
                        view.get_song_scroll_y(),
                        view.get_song_row_height(),
                    ))
                {
                    intent.set(None);
                    if let Some(snapshot) = app.snapshot() {
                        update_play_availability(&view, &snapshot, false);
                    }
                }
            }
        });
    }
    let app = app.clone();
    let intent = intent.clone();
    let state = state.clone();
    let weak = view.as_weak();
    view.on_retry_library(move || {
        if let Some(view) = weak.upgrade()
            && view.get_ready()
            && !view.get_closing()
        {
            if let Some(mut pending) = intent.get()
                && pending.cancel_unsubmitted()
            {
                intent.set(None);
            }
            retry_library_pages(
                &view,
                &state,
                intent.get().is_some(),
                app.snapshot(),
                |command| app.try_command(command),
            );
        }
    });
}
pub(super) fn retry_library_pages(
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    pending_row: bool,
    snapshot: Option<ApplicationSnapshot>,
    admit: impl FnOnce(Command) -> Result<(), CommandAdmission>,
) {
    let Some(snapshot) = snapshot else {
        finish_action_feedback_text(view, state, || {
            Some("The retry was not accepted. Please try again.".into())
        });
        return;
    };
    update_play_availability(view, &snapshot, pending_row);
    let result = admit(Command::RetryPages {
        query_generation: snapshot.query_generation,
        request_generation: snapshot.page_request_generation,
    });
    finish_action_feedback_text(view, state, || {
        result
            .err()
            .map(|error| format!("The retry was not accepted: {error:?}. Please try again.").into())
    });
    // Admission alone is not retry completion. Keep the page error visible
    // until the owner's matching scope reset is published.
}

pub(super) fn sort_choice(index: i32) -> Option<kouphonic::query::SortColumn> {
    use kouphonic::query::SortColumn;
    match index {
        0 => Some(SortColumn::Title),
        1 => Some(SortColumn::Artist),
        2 => Some(SortColumn::Album),
        3 => Some(SortColumn::Date),
        _ => None,
    }
}

pub(super) fn reconcile_sort(display: &mut DisplayState, snapshot: &ApplicationSnapshot) -> bool {
    if let Some(request) = display.pending_sort_request {
        if snapshot.state == ApplicationState::Ready && snapshot.query_request_id != request {
            return false;
        }
        display.pending_sort_request = None;
        display.requested = None;
    }
    true
}

#[cfg(test)]
pub(super) fn finish_sort_transition(
    view: &MainWindow,
    display: &mut DisplayState,
    snapshot: &ApplicationSnapshot,
) -> bool {
    let was_pending = display.pending_sort_request.is_some();
    let ready = reconcile_sort(display, snapshot);
    if ready && was_pending {
        view.set_sort_pending(false);
    }
    ready
}

pub(super) fn register_sort_callback(
    view: &MainWindow,
    app: &Rc<Application>,
    model: &Rc<ContinuousModel>,
    intent: &Rc<Cell<Option<RowIntent>>>,
    selected_global: &Rc<Cell<Option<(TrackId, i32)>>>,
    state: &Rc<RefCell<DisplayState>>,
) {
    let app = app.clone();
    let model = model.clone();
    let intent = intent.clone();
    let selected_global = selected_global.clone();
    let state = state.clone();
    let weak = view.as_weak();
    view.on_sort(move |index| {
        let Some(view) = weak
            .upgrade()
            .filter(|v| v.get_ready() && !v.get_closing() && !v.get_sort_pending())
        else {
            return;
        };
        let Some(column) = sort_choice(index) else {
            return;
        };
        let Some(request_id) = state.borrow().next_sort_request.checked_add(1) else {
            super::notification_root::report(
                &view,
                super::notifications::Owner::Library,
                "Sort request IDs exhausted. Close and restart Kouphonic.",
            );
            return;
        };
        let descending = view.get_sort_column() == index && !view.get_sort_descending();
        let direction = if descending {
            kouphonic::query::Direction::Descending
        } else {
            kouphonic::query::Direction::Ascending
        };
        let query = kouphonic::query::Query::ordered("", column, direction)
            .expect("The fixed empty Songs filter is valid");
        if !send(
            &app,
            &view,
            &state,
            Command::QueryRequest { query, request_id },
        ) {
            return;
        }
        // Retire frontend row intent and projected identities immediately after
        // admission. The poll must not repopulate them from the old snapshot.
        intent.set(None);
        selected_global.set(None);
        view.invoke_retire_table_presses();
        model.retire_for_sort();
        {
            let mut display = state.borrow_mut();
            display.next_sort_request = request_id;
            display.pending_sort_request = Some(request_id);
        }
        view.set_sort_column(index);
        view.set_sort_descending(descending);
        view.set_sort_pending(true);
        view.set_selected_index(-1);
        view.set_can_play(false);
        view.invoke_scroll_songs(0.0);
    });
}

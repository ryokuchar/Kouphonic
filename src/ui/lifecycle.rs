//! Original UI poll, startup window and teardown ordering. No replacement owners.
#[cfg(test)]
use super::PROJECTION_WORK;
use super::artwork_session::Session as ArtworkSession;
use super::collections_binding::Coordinator as Collections;
use super::{
    ContinuousListModel, ContinuousModel, DisplayState, GainIntent, LabelProjection, MainWindow,
    StatusKey, advance_row_intent, audio_ui, changed,
    ensure_usable_client_size, eq_coordinator, exclusive_format_choice, exclusive_format_index,
    finish_picker_result, metadata_ui, movement, present_error_snapshot, present_gain_snapshot,
    present_library_controls, present_output_label, present_selection_labels,
    present_stable_labels, present_time_cached, present_transport_snapshot, project_presentation,
    reconcile_sort, register_gain_callback, register_preferences, register_row_callbacks,
    register_sort_callback, register_transport_callbacks, save_presentation_sample, send, sources,
    update_play_availability, viewport_offsets,
};
use kouphonic::{
    application::{Application, ApplicationSnapshot, ApplicationState, Command, RowIntent},
    page::PageStamp,
    playback::device::{DeviceState, OutputMode},
    query::TrackId,
    ui_lifetime::initialize,
};
use slint::{ComponentHandle, ModelRc};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

/// Edges supplied by the sole coordinator, never synthesized from timer ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalWake {
    Closing,
    /// A successful *other* owner completion or availability change. Monotonic.
    OwnerProgress(u64),
    /// An explicit user recovery request, with a fresh monotonic identity.
    Retry(u64),
    /// Sticky for this SQL owner; no frontend token is silently discharged.
    SqlUnavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalDisposition {
    #[default]
    Waiting,
    RetryScheduled,
    /// Stop the close wait and present a failure while retaining the owner graph.
    /// This is NOT permission to quit, release a reply, or report close_ready.
    PreservedFailure,
}

/// Two terminal retry admissions per recovery episode. An explicit fresh Retry
/// starts a new bounded episode; repeated Close/progress identities spend none.
#[derive(Default)]
pub struct TerminalRecovery {
    close_seen: bool,
    progress: u64,
    retry: u64,
    attempts: u8,
    sql_unavailable: bool,
    disposition: TerminalDisposition,
}

#[derive(Debug, PartialEq, Eq)]
enum CloseGate {
    Draining,
    Ready,
    Failed {
        error: std::sync::Arc<str>,
        join: bool,
    },
}
fn close_gate(
    preparation: Result<bool, std::sync::Arc<str>>,
    normal_ready: bool,
    failure_ready: bool,
    stop_sent: bool,
) -> CloseGate {
    match preparation {
        Err(error) => CloseGate::Failed {
            error,
            join: failure_ready && stop_sent,
        },
        Ok(true) if normal_ready && stop_sent => CloseGate::Ready,
        _ => CloseGate::Draining,
    }
}
fn present_preserved_close_failure(view: &MainWindow, error: &str, joining: bool) {
    reveal_shutdown_failure(view);
    view.set_status(
        if joining {
            "Close failed — joining original workers…"
        } else {
            "Close blocked — original ownership preserved"
        }
        .into(),
    );
    super::notification_root::shutdown(view, error, false);
    // Only present_close_outcome, after actual Application completion, enables
    // the existing failure acknowledgment/exit callback.
}
fn reveal_shutdown_failure(view:&MainWindow) {
    if !view.window().is_visible() || kouphonic::window::is_minimized(view.window()) {
        let _=view.show();
        kouphonic::window::restore_minimized(view.window());
        let _=kouphonic::window::request_foreground_once(view.window());
    }
}
fn failed_close_exit_allowed(view: &MainWindow, finished: bool, frontend_retired: bool) -> bool {
    view.get_shutdown_failed() && finished && frontend_retired
}
fn present_composed_close_outcome(
    view: &MainWindow,
    finished: bool,
    frontend_retired: bool,
    shutdown_error: Option<&str>,
) -> bool {
    if finished && !frontend_retired {
        present_preserved_close_failure(view, shutdown_error.unwrap_or(
            "Application stopped before frontend cleanup was acknowledged; original ownership is preserved."), false);
    }
    present_close_outcome(view, finished && frontend_retired, shutdown_error)
}
impl TerminalRecovery {
    pub fn disposition(&self) -> TerminalDisposition {
        self.disposition
    }
    pub fn sql_unavailable(&self) -> bool {
        self.sql_unavailable
    }
    pub fn preserve(&mut self) -> TerminalDisposition {
        self.disposition = TerminalDisposition::PreservedFailure;
        self.disposition
    }
    pub fn failed(&mut self) {
        // A failed terminal attempt has no outstanding work that can complete
        // by waiting. Surface it immediately, even when another edge could still
        // spend the remaining retry budget. Never leave Closing waiting on a
        // wakeup that may never occur.
        self.preserve();
    }
    pub fn admit(&mut self, wake: TerminalWake, halted: bool) -> bool {
        if wake == TerminalWake::SqlUnavailable {
            self.sql_unavailable = true;
            self.preserve();
            return false;
        }
        if self.sql_unavailable || !halted {
            return false;
        }
        let fresh = match wake {
            TerminalWake::Closing => !std::mem::replace(&mut self.close_seen, true),
            TerminalWake::OwnerProgress(id) if id > self.progress => {
                self.progress = id;
                true
            }
            TerminalWake::Retry(id) if id > self.retry => {
                self.retry = id;
                self.attempts = 0;
                true
            }
            _ => false,
        };
        if !fresh {
            return false;
        }
        if self.attempts >= 2 {
            self.preserve();
            return false;
        }
        self.attempts += 1;
        self.disposition = TerminalDisposition::RetryScheduled;
        true
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/collection_terminal_cleanup.rs"]
    mod terminal_cleanup_tests;
}

pub(super) fn present_close_request(view: &MainWindow, status: &'static str) {
    // Repeated Exit/WM_CLOSE requests must not overwrite progress or terminal
    // copy whose unchanged snapshot key intentionally skips another setter.
    if view.get_closing() {
        return;
    }
    // Closing can run before Slint delivers the input's deferred FocusOut.
    view.invoke_finish_audio_input();
    view.invoke_finish_delimiter_input();
    view.invoke_retire_table_presses();
    view.set_closing(true);
    view.set_status(status.into());
}

pub(super) fn present_closing_progress(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    labels: &mut LabelProjection,
) {
    present_output_label(view, snapshot, labels);
    let released = snapshot
        .playback
        .as_ref()
        .map(|p| p.output_stop_acknowledged);
    if changed(&mut labels.status, StatusKey::Closing(released)) {
        projection_work!(true);
        view.set_status(
            match released {
                Some(true) => "Closing — output released; waiting for owned workers…",
                Some(false) => "Closing — stopping output and waiting for owned workers…",
                None => "Closing — waiting for storage owners…",
            }
            .into(),
        );
    }
    if let Some(error) = &snapshot.error {
        super::notification_root::transport(view, snapshot.database_generation, Some(error));
    }
}
/// Called only with a snapshot acquired AFTER observing owner completion.
/// Operational errors are deliberately not shutdown failures.
pub(super) fn present_close_outcome(
    view: &MainWindow,
    finished: bool,
    shutdown_error: Option<&str>,
) -> bool {
    if !view.get_closing() || !finished {
        return false;
    }
    if let Some(error) = shutdown_error {
        reveal_shutdown_failure(view);
        view.set_shutdown_failed(true);
        view.set_status("Shutdown failed — acknowledgment required".into());
        super::notification_root::shutdown(
            view,
            &format!(
                "Shutdown failed: {error}. Choose Acknowledge and exit, or close this window again, to exit with a failure status."
            ),
            true,
        );
        false
    } else {
        true
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum StartupPhase {
    #[default]
    AwaitingPresentation,
    AwaitingSynchronization,
    Visible,
}

#[cfg(test)]
mod foreground_launch_tests {
    use super::*;

    #[test]
    fn foreground_launch_successful_reveal_requests_once_only_when_opted_in() {
        for requested in [false, true] {
            let phase = Cell::new(StartupPhase::AwaitingSynchronization);
            let calls = Cell::new(0);
            let guard = RefCell::new(Some(()));
            finish_startup_reveal(
                &phase,
                &guard,
                requested,
                |_| Ok(()),
                || {
                    assert!(phase.get() == StartupPhase::Visible);
                    calls.set(calls.get() + 1);
                },
            )
            .unwrap();
            assert!(phase.get() == StartupPhase::Visible);
            assert!(guard.borrow().is_none());
            assert_eq!(calls.get(), usize::from(requested));
            finish_startup_reveal(
                &phase,
                &guard,
                true,
                |_| panic!("Visible"),
                || panic!("No retry"),
            )
            .unwrap();
        }
    }

    #[test]
    fn foreground_launch_failed_missing_reveal_and_early_close_never_request() {
        let phase = Cell::new(StartupPhase::AwaitingSynchronization);
        let guard = RefCell::new(Some(()));
        assert!(
            finish_startup_reveal(
                &phase,
                &guard,
                true,
                |_| Err("Reveal failed"),
                || panic!("Failed reveal")
            )
            .is_err()
        );
        assert!(phase.get() == StartupPhase::AwaitingSynchronization);
        assert!(
            guard.borrow().is_some(),
            "failed reveal retains its original owner"
        );
        assert!(
            finish_startup_reveal(
                &phase,
                &RefCell::new(None::<()>),
                true,
                |_| panic!("Missing reveal"),
                || panic!("Missing reveal")
            )
            .is_err()
        );
        phase.set(StartupPhase::AwaitingPresentation);
        finish_startup_reveal(
            &phase,
            &RefCell::new(None::<()>),
            true,
            |_| panic!("Not synchronized"),
            || panic!("No reveal"),
        )
        .unwrap();
    }

    #[test]
    fn foreground_launch_failed_reveal_is_retried_by_close_before_original_guard_drops() {
        struct Guard {
            attempts: u32,
            drops: Rc<Cell<u32>>,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                self.drops.set(self.drops.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        let guard = RefCell::new(Some(Guard {
            attempts: 0,
            drops: drops.clone(),
        }));
        let phase = Cell::new(StartupPhase::AwaitingSynchronization);
        assert_eq!(
            finish_startup_reveal(
                &phase,
                &guard,
                true,
                |original| {
                    original.attempts += 1;
                    Err("controlled native reveal failure")
                },
                || panic!("failed reveal cannot request foreground"),
            ),
            Err("controlled native reveal failure")
        );
        assert_eq!(drops.get(), 0);
        assert!(phase.get() == StartupPhase::AwaitingSynchronization);
        // This is the same release path used by WindowLifecycle::reveal_for_close.
        super::super::close_reveal::release(&guard, |original| {
            assert_eq!(original.attempts, 1);
            original.attempts += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(drops.get(), 1);
        assert!(guard.borrow().is_none());
    }
}

/// One UI-thread owner for native startup and sizing resources. The poll holds
/// a shared handle, but teardown detaches/uncloaks before retiring the component.
#[derive(Default)]
struct WindowLifecycle {
    phase: Cell<StartupPhase>,
    reveal: RefCell<Option<kouphonic::window::StartupReveal>>,
    sizing_hook: RefCell<Option<kouphonic::window::SizingHook>>,
    error: Cell<Option<&'static str>>,
    session_hook:RefCell<Option<kouphonic::session_end::SessionEndHook>>,
}
impl WindowLifecycle {
    fn reveal_for_close(&self,view:&MainWindow){
        let result=super::close_reveal::release(&self.reveal,|guard|guard.reveal());
        if let Err(error)=result{
            self.error.set(Some(error));
            super::notification_root::shutdown(view,error,false);
        }
        // A guard can cloak a mapped, is_visible=true HWND. Its explicit reveal
        // above must happen even when show() would be a visibility no-op.
        if self.phase.get()!=StartupPhase::Visible {
            let _=view.show();
            if result.is_ok(){self.phase.set(StartupPhase::Visible);}
        }
    }
}

fn finish_startup_reveal<T>(
    phase: &Cell<StartupPhase>,
    guard: &RefCell<Option<T>>,
    request_foreground: bool,
    reveal: impl FnMut(&mut T) -> Result<(), &'static str>,
    request: impl FnOnce(),
) -> Result<(), &'static str> {
    if phase.get() != StartupPhase::AwaitingSynchronization {
        return Ok(());
    }
    if guard.borrow().is_none() {
        return Err("Startup reveal owner is unavailable.");
    }
    // Retain the original cloak on failure so the composed close path can
    // retry it before progress/failure presentation. Visibility is not proof.
    super::close_reveal::release(guard, reveal)?;
    // Retire the startup transition before any activation can dispatch callbacks.
    phase.set(StartupPhase::Visible);
    if request_foreground {
        request();
    }
    Ok(())
}

thread_local! {
    // One failed session may retain real external clones. Never replace its
    // accounting domain until the same owner proves final pixel retirement.
    static RETIREMENT_HOLD: RefCell<Option<Rc<RefCell<ArtworkSession>>>> = const { RefCell::new(None) };
    // A hide failure may leave the visible component's text clones alive.
    static LYRIC_RETIREMENT_HOLD: RefCell<Option<Rc<super::lyrics_binding::Binding>>> = const { RefCell::new(None) };
}
fn admit_renderer_session() -> Result<(), &'static str> {
    if LYRIC_RETIREMENT_HOLD.with(|slot| slot.borrow().is_some()) {
        return Err(
            "The previous lyric renderer did not acknowledge UI retirement; restart Kouphonic.",
        );
    }
    RETIREMENT_HOLD.with(|slot| {
        let owner = slot.borrow_mut().take();
        if let Some(owner) = owner
            && !owner.borrow_mut().finish_renderer_retirement()
        {
            *slot.borrow_mut() = Some(owner);
            return Err("The previous artwork renderer session still has live pixel owners.");
        }
        Ok(())
    })
}
fn request_composed_close(
    view: &MainWindow,
    app: &Application,
    collections: &Collections,
    stop: &Cell<bool>,
) {
    if !stop.get() {
        // Close needs output quiescence and an intent fence, not the user's
        // positional Stop reset. Final checkpoint retains the source cursor.
        match app.try_command(Command::Pause) {
            Ok(()) | Err(kouphonic::application::CommandAdmission::Closed) => stop.set(true),
            Err(_) => (), // Retry confirmed nonadmission on an existing close turn.
        }
    }
    collections.begin_close(view);
}
/// The same existing close gate is evaluated by lifecycle fallback and by an
/// actual collection retirement turn. No independent completion proof exists.
fn advance_composed_close_gate(
    view: &MainWindow,
    app: &Application,
    collections: &Collections,
    stop_sent: bool,
) -> CloseGate {
    // Accepted edits queued behind a writer receipt still require admission.
    if view.get_audio_edit_waiting() {
        return CloseGate::Draining;
    }
    let gate = close_gate(
        app.queue_preparation_cleanup_status(),
        collections.close_ready(),
        collections.close_failure_ready(),
        stop_sent,
    );
    match &gate {
        CloseGate::Ready | CloseGate::Failed { join: true, .. } => {
            app.request_close();
            collections.stop_continuation();
        }
        _ => (),
    }
    if let CloseGate::Failed { error, join } = &gate {
        present_preserved_close_failure(view, error, *join);
    }
    gate
}
pub(super) fn wake_composed_close(
    view: &MainWindow,
    app: &Application,
    collections: &Collections,
    stop: &Cell<bool>,
) {
    request_composed_close(view, app, collections, stop);
    advance_composed_close_gate(view, app, collections, stop.get());
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/queue_cursor_ui.rs"]
    mod queue_cursor_tests;
}

fn drain_original_application(
    view: &MainWindow, app: &Application, collections: &Collections, close_stop: &Cell<bool>,
    audio_editor: &Rc<RefCell<audio_ui::Editor>>,
) {
    // An event-loop failure can reach the same drain before any Close request.
    present_close_request(view, "Closing — waiting for owned workers…");
    request_composed_close(view, app, collections, close_stop);
    loop {
        request_composed_close(view, app, collections, close_stop);
        if let Some(snapshot) = app.snapshot() {
            audio_ui::present(view, &snapshot, audio_editor);
            collections.present(view, &snapshot);
        }
        if view.get_audio_edit_waiting() {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        match close_gate(
            app.queue_preparation_cleanup_status(),
            collections.close_ready(),
            collections.close_failure_ready(),
            close_stop.get(),
        ) {
            CloseGate::Ready | CloseGate::Failed { join: true, .. } => break,
            CloseGate::Failed { error, join: false } => {
                present_preserved_close_failure(view, &error, false);
            }
            CloseGate::Draining => {
                if let Some(error) = collections.close_blocked() {
                    present_preserved_close_failure(view, &error, false);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    app.request_close();
    while !app.is_finished() {
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(not(windows))]
pub fn run(request_foreground: bool) -> Result<(), Box<dyn std::error::Error>> {
    run_inner(request_foreground,None,None)
}
pub fn run_owned(request_foreground:bool,paths:kouphonic::storage::AppPaths,installation:std::sync::Arc<kouphonic::ownership::InstallationGuard>)->Result<(),Box<dyn std::error::Error>> {
    let executable=initialize(std::env::current_exe())?;
    let activation=initialize(kouphonic::activation::Server::start(&executable))?;
    run_inner(request_foreground,Some((paths,installation)),Some(activation))
}
fn run_inner(request_foreground:bool,ownership:Option<(kouphonic::storage::AppPaths,std::sync::Arc<kouphonic::ownership::InstallationGuard>)>,activation:Option<kouphonic::activation::Server>)->Result<(),Box<dyn std::error::Error>> {
    admit_renderer_session()?;
    initialize(
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("software".into())
            .select(),
    )?;
    let view = initialize(MainWindow::new())?;
    super::text_fallback::install(view.window());
    super::oss_notices::attach(&view);
    super::recovery_focus::attach(&view);
    let lifecycle = Rc::new(WindowLifecycle::default());
    let input_modality = super::input_modality::attach(&view);
    view.set_shown_scene(view.get_target_scene());
    register_preferences(&view);
    let settings_view = view.as_weak();
    view.on_layout_setting_result(move |message| {
        let Some(view) = settings_view.upgrade() else { return };
        use super::notification_root::{resolve_callback, setting_result};
        use super::notifications::{Owner, Severity};
        if message.is_empty() {
            resolve_callback(&view, Owner::LayoutSettings);
        } else {
            setting_result(&view, Owner::LayoutSettings, Severity::Error,
                &format!("Layout setting was not applied: {message}"));
        }
    });
    let _movement = movement::register(&view);
    let app = Rc::new(initialize(match ownership {Some((paths,guard))=>Application::start_owned(paths,guard),None=>Application::start()})?);
    let presence=Rc::new(super::window_presence::Presence::attach(&view));
    let activation=Rc::new(RefCell::new(activation));
    let eq_editor = eq_coordinator::Coordinator::attach(&view, app.clone());
    let model = Rc::new(ContinuousModel::new());
    let collections = Collections::attach(&view, app.clone(), model.clone());
    #[cfg(feature = "row-input-diagnostics")]
    if kouphonic::collections::navigation_timing::enabled() {
        // Reuse the existing diagnostic shortcut. The finite collector invokes
        // it only outside timed spans; ordinary feature-off UI is unchanged.
        view.set_row_input_diagnostics_enabled(true);
        let weak_owner=Rc::downgrade(&collections);
        let weak_view=view.as_weak();
        view.on_row_input_checkpoint(move || {
            if let (Some(owner),Some(view))=(weak_owner.upgrade(),weak_view.upgrade()) {
                if let Some(trace)=&owner.table.diagnostics {
                    super::row_input_diagnostics::sample(&owner.table,&view,None);
                    view.invoke_row_input_target();
                    trace.checkpoint();
                }
                // Failure/cap status stays in the bounded recorder counters.
                // Do not emit an unbounded error line on repeated shortcuts.
                let _=kouphonic::collections::navigation_timing::checkpoint(&mut std::io::stderr().lock());
            }
        });
        // This is only an observation AFTER publication. It does not associate
        // the current marker with the scene used by this rendered frame.
        let _ = view.window().set_rendering_notifier(|state,_| {
            if matches!(state,slint::RenderingState::AfterRendering) {
                kouphonic::collections::navigation_timing::after_rendering_observed_after_publication();
            }
        });
    }
    let artwork_cleanup = collections.artwork_cleanup_owner();
    let close_stop = Rc::new(Cell::new(false));
    {
        let weak = view.as_weak();
        let weak_collections = Rc::downgrade(&collections);
        let app = app.clone();
        let close_stop = close_stop.clone();
        collections.on_close_progress(move || {
            if let (Some(view), Some(collections)) = (weak.upgrade(), weak_collections.upgrade()) {
                wake_composed_close(&view, &app, &collections, &close_stop);
            }
        });
    }
    let state = Rc::new(RefCell::new(DisplayState::default()));
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    let last_geometry = Rc::new(Cell::new(kouphonic::settings::WindowGeometry::default()));
    let intent = Rc::new(Cell::new(None::<RowIntent>));
    let selected_global = Rc::new(Cell::new(None::<(TrackId, i32)>));
    let transport = register_transport_callbacks(&view, &app, &state);
    {
        let app = app.clone();
        let weak = view.as_weak();
        let last_geometry = last_geometry.clone();
        let transport = transport.clone();
        let collections = collections.clone();
        let close_stop = close_stop.clone();
        let presence=presence.clone();
        let lifecycle=lifecycle.clone();
        view.on_exit(move || {
            if let Some(view) = weak.upgrade() {
                presence.finish_opening(&view);
                transport.borrow_mut().pending = None;
                view.set_transport_stoppable(false);
                save_presentation_sample(&app, &view, &last_geometry);
                present_close_request(
                    &view,
                    "Closing — stopping output and waiting for storage owners…",
                );
                lifecycle.reveal_for_close(&view);
                request_composed_close(&view, &app, &collections, &close_stop);
                presence.publish_menu(&view);
            }
        });
    }
    for folder in [false, true] {
        let app = app.clone();
        let state = state.clone();
        let weak = view.as_weak();
        let pick = move || {
            if let Some(view) = weak.upgrade() {
                finish_picker_result(
                    &view,
                    &state,
                    kouphonic::file_picker::pick(view.window(), folder),
                    |path| {
                        app.try_command(Command::ImportSource {
                            kind: if folder {
                                kouphonic::worker::SourceKind::Folder
                            } else {
                                kouphonic::worker::SourceKind::File
                            },
                            path,
                        })
                    },
                );
            }
        };
        if folder {
            view.on_pick_folder(pick);
        } else {
            view.on_pick_file(pick);
        }
    }
    {
        let app = app.clone();
        let state = state.clone();
        let weak = view.as_weak();
        view.on_exclusive_format(move |index| {
            if let Some(view) = weak.upgrade()
                && view.get_exclusive_format_enabled()
                && let Some(format) = exclusive_format_choice(index)
            {
                send(&app, &view, &state, Command::ExclusiveFormat(format));
            }
        });
    }
    {
        let app = app.clone();
        let weak = view.as_weak();
        let collections = collections.clone();
        view.on_acknowledge_exit(move || {
            if weak.upgrade().is_some_and(|view| {
                failed_close_exit_allowed(
                    &view,
                    app.is_finished(),
                    collections.close_failure_ready(),
                )
            }) {
                let _ = slint::quit_event_loop();
            }
        });
    }
    super::notification_root::register(&view, &app);
    let source_binding = sources::register(&view, &app, &state);
    let metadata_editor = metadata_ui::register(&view, &app, &state);
    let field_editor = super::field_settings_binding::register(&view, &app);
    {
        let collections = Rc::downgrade(&collections);
        super::field_settings_binding::bind_width_document(&field_editor, move |key| {
            collections.upgrade()?.header_document(key)
        });
    }
    let lyric_binding = super::lyrics_binding::Binding::register(&view, &app);
    lyric_binding.set_window_active(false);
    eq_editor.graph_binding().set_window_active(false);
    let audio_editor = audio_ui::register(&view, &app);
    register_sort_callback(&view, &app, &model, &intent, &selected_global, &state);
    register_row_callbacks(&view, &app, &model, &intent, &selected_global, &state);
    let gain = Rc::new(RefCell::new(GainIntent::default()));
    {
        let app = app.clone();
        register_gain_callback(&view, gain.clone(), state.clone(), move |value| {
            app.try_gain(value)
        });
    }
    {
        let app = app.clone();
        let weak = view.as_weak();
        let state = state.clone();
        view.on_seek(move |value| {
            if let Some(view) = weak.upgrade() {
                let target = state.borrow_mut().take_seek_target();
                if let Some((track, generation, source_session)) = target {
                    send(
                        &app,
                        &view,
                        &state,
                        Command::Seek {
                            seconds: f64::from(value),
                            track,
                            generation,
                            source_session,
                        },
                    );
                }
            }
        });
    }
    {
        let state = state.clone();
        view.on_begin_seek(move || {
            state.borrow_mut().begin_seek();
        });
    }
    {
        let state = state.clone();
        view.on_end_seek(move || {
            state.borrow_mut().seek_origin = None;
        });
    }
    {
        let app = app.clone();
        let state = state.clone();
        let weak = view.as_weak();
        view.on_mode(move |exclusive| {
            if let Some(view) = weak.upgrade() {
                send(
                    &app,
                    &view,
                    &state,
                    Command::Mode(if exclusive {
                        OutputMode::Exclusive
                    } else {
                        OutputMode::Shared
                    }),
                );
            }
        });
    }
    {
        let ack_app=app.clone();
        let ack_collections=collections.clone();
        let hide_app=app.clone();
        let hide_geometry=last_geometry.clone();
        let hide_presence=presence.clone();
        let hide_lyrics=lyric_binding.clone();
        let hide_collections=collections.clone();
        let hide_eq=eq_editor.graph_binding();
        let app=app.clone();
        let model=model.clone();
        let last_geometry=last_geometry.clone();
        let transport=transport.clone();
        let collections=collections.clone();
        let close_stop=close_stop.clone();
        let presence=presence.clone();
        super::window_close::register(&view,
            move|view|failed_close_exit_allowed(view,ack_app.is_finished(),ack_collections.close_failure_ready()),
            move|view|{
                hide_presence.finish_opening(view);
                view.invoke_finish_audio_input();
                view.invoke_finish_delimiter_input();
                save_presentation_sample(&hide_app,view,&hide_geometry);
                if hide_presence.hide(view) {
                    hide_lyrics.set_window_active(false);
                    hide_collections.set_window_active(view, false);
                    hide_eq.set_window_active(false);
                }
            },
            move|view|{
                presence.finish_opening(view);
                transport.borrow_mut().pending=None;
                view.set_transport_stoppable(false);
                present_close_request(view,"Closing — waiting for owned workers…");
                save_presentation_sample(&app,view,&last_geometry);
                view.set_ready(false);
                model.clear_pages();
                request_composed_close(view,&app,&collections,&close_stop);
            });
    }
    {
        let weak=view.as_weak();
        let app=app.clone();let collections=collections.clone();let close_stop=close_stop.clone();
        let audio_editor = audio_editor.clone();
        let lyrics=lyric_binding.clone();let lifecycle=Rc::downgrade(&lifecycle);let activation=activation.clone();
        presence.session_owner().set_handler(move||{
            // Windows can terminate the process immediately after this callback
            // returns. A queued Exit is not a shutdown or durability fence.
            let view=weak.upgrade().expect("session handler retains the original UI lifetime");
            let lifecycle=lifecycle.upgrade().expect("session hook retains its original lifecycle scope");
            view.invoke_exit();
            lifecycle.reveal_for_close(&view);
            lyrics.close();
            drain_original_application(&view,&app,&collections,&close_stop,&audio_editor);
            if let Err(error)=app.join_finished_owner(){
                use std::io::Write;let _=writeln!(std::io::stderr().lock(),"Kouphonic session shutdown: {error}");
                super::notification_root::shutdown(&view,error.to_string().as_str(),false);
            }
            if let Some(mut server)=activation.borrow_mut().take() && server.close().is_err(){
                lifecycle.error.set(Some("Activation shutdown failed during committed session end."));
            }
            let _=slint::quit_event_loop();
        });
    }
    let timer = slint::Timer::default();
    let mut labels = LabelProjection::default();
    let mut media_controls = super::media_controls::Binding::default();
    {
        let artwork = artwork_cleanup.clone();
        let app = app.clone();
        let weak = view.as_weak();
        let model = model.clone();
        let state = state.clone();
        let last_geometry = last_geometry.clone();
        let lifecycle = lifecycle.clone();
        let collections = collections.clone();
        let close_stop = close_stop.clone();
        let lyric_binding = lyric_binding.clone();
        let audio_editor = audio_editor.clone();
        let presence=presence.clone();
        let activation=activation.clone();
        let activation_pending=Cell::new(false);
        let restore_pending=Cell::new(false);
        let activation_failure_seen=Cell::new(false);
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let Some(view) = weak.upgrade() else {
                    return;
                };
                if let Some(server)=activation.borrow().as_ref() {
                    server.set_phase(if view.get_closing(){kouphonic::activation::Phase::Closing}else if lifecycle.phase.get()==StartupPhase::Visible {kouphonic::activation::Phase::Ready}else{kouphonic::activation::Phase::Starting});
                    if server.take_activation(){activation_pending.set(true);}
                    if server.failed() && !activation_failure_seen.replace(true) {
                        super::notification_root::report(&view,super::notifications::Owner::WindowLifecycle,"The activation service stopped. This window remains the only installation owner.");
                    }
                }
                presence.publish_menu(&view);
                while let Some(action)=presence.take_action() {
                    match action {
                        kouphonic::tray::Action::Show=>restore_pending.set(true),
                        kouphonic::tray::Action::ShowKeyboard=>{
                            view.invoke_restore_keyboard_focus();
                            restore_pending.set(true);
                        }
                        kouphonic::tray::Action::PlayPause if !view.get_closing() && (view.get_transport_stoppable() || (view.get_can_play() && !view.get_transport_blocked()))=>view.invoke_play_pause(),
                        kouphonic::tray::Action::Previous if !view.get_closing() && view.get_can_play()=>view.invoke_previous(),
                        kouphonic::tray::Action::Next if !view.get_closing() && view.get_can_play()=>view.invoke_next(),
                        kouphonic::tray::Action::Exit if view.get_shutdown_failed()=>view.invoke_acknowledge_exit(),
                        kouphonic::tray::Action::Exit if !view.get_closing()=>view.invoke_exit(),
                        _=>(),
                    }
                }
                if lifecycle.phase.get()==StartupPhase::Visible || view.get_closing() {
                    presence.recover_failure(&view);
                    if activation_pending.get() || restore_pending.get() {
                        let restored = presence.restore(&view, !view.get_closing());
                        restore_pending.set(false);
                        if activation_pending.replace(false) {
                            super::notification_root::report(
                                &view,
                                super::notifications::Owner::WindowLifecycle,
                                if restored {
                                    "Kouphonic is already running. The existing window has been restored."
                                } else {
                                    "Kouphonic is already running, but its window could not be restored. Choose Show Kouphonic to retry."
                                },
                            );
                        }
                    }
                }
                if view.get_closing() {
                    presence.finish_opening(&view);
                    lifecycle.reveal_for_close(&view);
                    gain.borrow_mut().pending = None;
                    gain.borrow_mut().feedback = None;
                    transport.borrow_mut().pending = None;
                    view.set_transport_stoppable(false);
                }
                // Layout visibility alone stays true in the tray. Suspend the
                // lyric timer and artwork demand while retaining original
                // scope/transport owners and continuing the cleanup poll.
                let window_active = lifecycle.phase.get() == StartupPhase::Visible
                    && !presence.hidden()
                    && view.window().is_visible()
                    && !view.get_closing()
                    && !kouphonic::window::is_minimized(view.window());
                lyric_binding.set_window_active(window_active);
                collections.set_window_active(&view, window_active);
                eq_editor.graph_binding().set_window_active(window_active);
                // Completion is read first: its subsequent snapshot includes
                // the final published shutdown outcome, never a prior poll.
                let finished = app.is_finished();
                let Some(snapshot) = app.snapshot() else {
                    return;
                };
                eq_editor.present(&snapshot);
                if view.get_closing() {
                    audio_ui::present(&view, &snapshot, &audio_editor);
                    if let Err(error) = media_controls.close() {
                        super::notification_root::report(&view, super::notifications::Owner::WindowLifecycle, error);
                    }
                    lyric_binding.close();
                    request_composed_close(&view, &app, &collections, &close_stop);
                    collections.present(&view, &snapshot);
                    let frontend_retired = collections.close_failure_ready();
                    match advance_composed_close_gate(&view, &app, &collections, close_stop.get()) {
                        CloseGate::Ready => (),
                        CloseGate::Failed { error, join } => {
                            if !finished {
                                present_preserved_close_failure(&view, &error, join);
                            }
                        }
                        CloseGate::Draining if !finished => {
                            if let Some(error) = collections.close_blocked() {
                                present_preserved_close_failure(&view, &error, false);
                            } else {
                                present_closing_progress(&view, &snapshot, &mut labels);
                            }
                        }
                        _ => (),
                    }
                    if present_composed_close_outcome(
                        &view,
                        finished,
                        frontend_retired,
                        snapshot.shutdown_error.as_deref(),
                    ) {
                        let _ = slint::quit_event_loop();
                    }
                    return;
                }
                let ready = snapshot.state == ApplicationState::Ready;
                // The tray retains the same hidden HWND and installed hooks.
                // Native frame/monitor geometry has no presentation consumer
                // while hidden; restore above refreshes it on that same turn.
                if !presence.hidden()
                    && let Some((width, height)) = kouphonic::window::client_minimum(view.window())
                {
                    if lifecycle.session_hook.borrow().is_none() {
                        match kouphonic::window::session_end_hook(view.window(),presence.session_owner()) {
                            Ok(hook)=>*lifecycle.session_hook.borrow_mut()=Some(hook),
                            Err(error)=>{
                                lifecycle.error.set(Some(error));view.invoke_exit();return;
                            }
                        }
                    }
                    view.set_minimum_client_width(width);
                    view.set_minimum_client_height(height);
                    // Winit creates its HWND only after the event loop starts.
                    // Attach once through the existing lifecycle poll, after
                    // this native geometry query confirms a usable handle.
                    if lifecycle.sizing_hook.borrow().is_none() && lifecycle.error.get().is_none() {
                        match kouphonic::window::SizingHook::install(
                            view.window(),
                            super::window_resize::callback(&view),
                        ) {
                            Ok(hook) => *lifecycle.sizing_hook.borrow_mut() = Some(hook),
                            Err(error) => {
                                lifecycle.error.set(Some(error));
                                transport.borrow_mut().pending = None;
                                view.set_transport_stoppable(false);
                                view.set_closing(true);
                                request_composed_close(&view, &app, &collections, &close_stop);
                                return;
                            }
                        }
                    }
                }
                let restoring = (snapshot.presentation_ready
                    || snapshot.state == ApplicationState::Error)
                    && lifecycle.phase.get() == StartupPhase::AwaitingPresentation;
                if restoring {
                    // Creation precedes the first show. The guard also covers a
                    // maximized restore (Win32 can map it while setting bounds).
                    if kouphonic::window::client_minimum(view.window()).is_none() {
                        return;
                    }
                    match kouphonic::window::StartupReveal::prepare(view.window()) {
                        Ok(guard) => *lifecycle.reveal.borrow_mut() = Some(guard),
                        Err(error) => {
                            lifecycle.error.set(Some(error));
                            super::notification_root::report(
                                &view,
                                super::notifications::Owner::Initialization,
                                error,
                            );
                            view.set_closing(true);
                            let _ = view.show();
                            request_composed_close(&view, &app, &collections, &close_stop);
                            return;
                        }
                    }
                    project_presentation(&view, snapshot.presentation);
                    kouphonic::window::apply_title_bar_theme(
                        view.window(),
                        snapshot.presentation.color_theme,
                    );
                    view.set_lyric_active_opacity(snapshot.lyric_preferences.active_opacity as i32);
                    view.set_lyric_inactive_opacity(
                        snapshot.lyric_preferences.inactive_opacity as i32,
                    );
                    view.set_lyric_follow_seconds(
                        snapshot.lyric_preferences.follow_inactivity_seconds as i32,
                    );
                    view.set_motion_speed_index(snapshot.motion_speed.index());
                    view.set_title_pixels(snapshot.columns[0] as f32);
                    view.set_artist_pixels(snapshot.columns[1] as f32);
                    view.set_album_pixels(snapshot.columns[2] as f32);
                    view.set_date_pixels(snapshot.columns[3] as f32);
                    if let Err(error) =
                        kouphonic::window::restore(view.window(), snapshot.window_geometry)
                    {
                        super::notification_root::report(
                            &view,
                            super::notifications::Owner::Initialization,
                            error,
                        );
                    }
                    kouphonic::window::synchronize_client(view.window());
                    ensure_usable_client_size(&view);
                    // Center the final size once, still cloaked, after any app
                    // scale correction. Never center again during visible polls.
                    kouphonic::window::center_normal(view.window());
                    view.set_shown_scene(view.get_target_scene());
                    last_geometry.set(snapshot.window_geometry);
                    lifecycle.phase.set(StartupPhase::AwaitingSynchronization);
                    if let Err(error) = view.show() {
                        super::notification_root::report(
                            &view,
                            super::notifications::Owner::Initialization,
                            error.to_string(),
                        );
                        request_composed_close(&view, &app, &collections, &close_stop);
                    }
                }
                if lifecycle.phase.get() == StartupPhase::AwaitingSynchronization
                    && !restoring
                    && kouphonic::window::client_is_synchronized(view.window())
                {
                    view.set_shown_scene(view.get_target_scene());
                    if let Err(error) = finish_startup_reveal(
                        &lifecycle.phase,
                        &lifecycle.reveal,
                        request_foreground,
                        |guard| {presence.begin_opening(&view);guard.reveal()},
                        || {
                            use std::io::Write;
                            let outcome = kouphonic::window::request_foreground_once(view.window());
                            if let Ok(message) = serde_json::to_string(&outcome) {
                                let _ = writeln!(
                                    std::io::stderr().lock(),
                                    "Kouphonic foreground: {message}"
                                );
                            }
                        },
                    ) {
                        lifecycle.error.set(Some(error));
                        super::notification_root::report(
                            &view,
                            super::notifications::Owner::Initialization,
                            error,
                        );
                        view.set_closing(true);
                        request_composed_close(&view, &app, &collections, &close_stop);
                        return;
                    }
                    view.set_motion_ready(true);
                }
                if lifecycle.phase.get() == StartupPhase::Visible && !view.get_window_opening() && !presence.hidden() {
                    save_presentation_sample(&app, &view, &last_geometry);
                    view.invoke_update_rail(
                        view.window().size().width as f32 / view.window().scale_factor(),
                    );
                }
                if view.get_ready() != ready {
                    view.invoke_retire_table_presses();
                }
                present_library_controls(&view, &snapshot);
                present_stable_labels(&view, &snapshot, &mut labels);
                view.set_exclusive(snapshot.requested_mode == OutputMode::Exclusive);
                view.set_exclusive_format_index(exclusive_format_index(snapshot.exclusive_format));
                sources::present_viewport(&view, &snapshot, &source_binding, &app);
                metadata_ui::present(&view, &snapshot, &metadata_editor, &app);
                super::field_settings_binding::present(&view, &snapshot, &field_editor);
                lyric_binding.present(&view, &snapshot);
                audio_ui::present(&view, &snapshot, &audio_editor);
                present_gain_snapshot(&view, &snapshot, &gain);
                present_error_snapshot(&view, &snapshot, &state, &gain);
                super::notification_root::present(&view, &snapshot);
                present_transport_snapshot(&view, &snapshot, &transport);
                view.set_transport_blocked(
                    snapshot.sources.removing
                        || snapshot.playback.as_ref().is_some_and(|p| {
                            matches!(
                                p.state,
                                DeviceState::StoppingIO
                                    | DeviceState::Closing
                                    | DeviceState::Closed
                            )
                        }),
                );
                view.set_playing(snapshot.playback.as_ref().is_some_and(|p| {
                    matches!(p.state, DeviceState::Playing | DeviceState::Draining)
                }));
                // Media commands use this turn's owner, blocked and playable
                // projections; pending tickets still protect newer UI intent.
                if let Err(error) = media_controls.poll(
                    &view, &snapshot, &transport,
                    !view.get_field_table_mode() && intent.get().is_some(),
                    |command| app.try_media_command(command),
                    |error| super::finish_action_feedback(&view, &state, error),
                ) {
                    super::notification_root::report(&view, super::notifications::Owner::WindowLifecycle, error);
                }
                let (key, cover) = artwork.borrow().media_cover(&snapshot, media_controls.active());
                if let Err(error) = media_controls.publish_media(&snapshot, key, cover) {
                    super::notification_root::report(&view, super::notifications::Owner::WindowLifecycle, error);
                }
                let mut display = state.borrow_mut();
                display.seek_target = snapshot
                    .playing
                    .zip(
                        snapshot
                            .playback
                            .as_ref()
                            .filter(|p| p.seek_available)
                            .map(|p| (p.generation, p.source_session)),
                    )
                    .map(|(track, (generation, session))| (track, generation, session));
                if snapshot.fields.ready() || view.get_field_table_mode() {
                    drop(display);
                    collections.present(&view, &snapshot);
                    update_play_availability(&view, &snapshot, false);
                    present_time_cached(&view, &snapshot, &mut labels);
                    if !view.get_can_seek() {
                        state.borrow_mut().seek_origin = None;
                    }
                    return;
                }
                let playing_index = model.index(snapshot.playing);
                if view.get_playing_index() != playing_index {
                    view.invoke_retire_table_presses();
                    view.set_playing_index(playing_index);
                }
                let was_pending = display.pending_sort_request.is_some();
                let sort_ready = reconcile_sort(&mut display, &snapshot);
                drop(display);
                if sort_ready && was_pending {
                    view.invoke_retire_table_presses();
                    view.set_sort_pending(false);
                }
                if !sort_ready {
                    view.set_can_play(false);
                    return;
                }
                let stamp = PageStamp {
                    query_generation: snapshot.query_generation,
                    db_generation: snapshot.database_generation,
                };
                let offsets =
                    viewport_offsets(view.get_song_scroll_y(), view.get_song_row_height());
                let stamp_changed = model.stamp.get() != stamp;
                let sources = if snapshot.viewport_pages.is_empty() {
                    snapshot.page.as_slice()
                } else {
                    snapshot.viewport_pages.as_slice()
                };
                if model.would_update(snapshot.count, stamp, sources, offsets) {
                    view.invoke_retire_table_presses();
                }
                if let Err(error) = model.update(snapshot.count, stamp, sources, offsets) {
                    super::notification_root::report(
                        &view,
                        super::notifications::Owner::Initialization,
                        error,
                    );
                    return;
                }
                collections.present(&view, &snapshot);
                if stamp_changed {
                    selected_global.set(None);
                }
                let mut display = state.borrow_mut();
                display.generation = snapshot.query_generation;
                display.count = snapshot.count;
                // One coalesced request; no per-row SQL or miss queue.
                if ready
                    && display.requested != Some((stamp.query_generation, offsets[0]))
                    && {
                        collections.prepare_song_hydration();
                        true
                    }
                    && app
                        .try_command(Command::Viewport {
                            offsets,
                            query_generation: stamp.query_generation,
                        })
                        .is_ok()
                {
                    display.requested = Some((stamp.query_generation, offsets[0]));
                }
                drop(display);
                advance_row_intent(&app, &view, &model, &intent, &selected_global, &snapshot);
                update_play_availability(&view, &snapshot, intent.get().is_some());
                let selected_index = model.index(snapshot.selected);
                if intent.get().is_none() {
                    if selected_index >= 0 {
                        if view.get_selected_index() != selected_index {
                            view.invoke_retire_table_presses();
                            view.set_selected_index(selected_index);
                        }
                        selected_global.set(snapshot.selected.map(|id| (id, selected_index)));
                    } else if let Some((id, index)) = selected_global
                        .get()
                        .filter(|(id, _)| Some(*id) == snapshot.selected)
                    {
                        let _ = id;
                        let selected = index.min(snapshot.count.saturating_sub(1) as i32);
                        if view.get_selected_index() != selected {
                            view.invoke_retire_table_presses();
                            view.set_selected_index(selected);
                        }
                    } else {
                        if view.get_selected_index() != -1 {
                            view.invoke_retire_table_presses();
                            view.set_selected_index(-1);
                        }
                    }
                }
                let playing_index = model.index(snapshot.playing);
                if view.get_playing_index() != playing_index {
                    view.invoke_retire_table_presses();
                    view.set_playing_index(playing_index);
                }
                present_selection_labels(&view, &snapshot, &model, &mut labels);
                present_time_cached(&view, &snapshot, &mut labels);
                if !view.get_can_seek() {
                    state.borrow_mut().seek_origin = None;
                }
            },
        );
    }
    let loop_result = slint::run_event_loop_until_quit();
    timer.stop();
    presence.finish_opening(&view);
    lyric_binding.close();
    let sizing_failed = lifecycle
        .sizing_hook
        .borrow()
        .as_ref()
        .is_some_and(|hook| hook.failed());
    let sizing_detach = lifecycle
        .sizing_hook
        .borrow_mut()
        .as_mut()
        .map_or(Ok(()), |hook| hook.detach());
    // A loop failure can bypass the ordinary Closing poll as well.
    lifecycle.reveal_for_close(&view);
    // Same original drain as committed Windows session end; no worker replacement.
    drain_original_application(&view, &app, &collections, &close_stop, &audio_editor);
    let session_detach=lifecycle.session_hook.borrow_mut().as_mut().map_or(Ok(()),|hook|hook.detach());
    let presence_retirement=presence.close(&view);
    let activation_retirement=activation.borrow_mut().take().map_or(Ok(()),|mut server|server.close());
    lifecycle.reveal.borrow_mut().take();
    input_modality.retire();
    let ui_retirement = kouphonic::ui_lifetime::retire(view, timer);
    if ui_retirement.is_err() {
        LYRIC_RETIREMENT_HOLD.with(|slot| *slot.borrow_mut() = Some(lyric_binding.clone()));
    }
    lifecycle.sizing_hook.borrow_mut().take();
    model.clear_pages();
    let renderer_retired = collections.finish_renderer_retirement();
    drop(collections);
    if !renderer_retired {
        RETIREMENT_HOLD.with(|slot| {
            *slot.borrow_mut() = Some(artwork_cleanup.clone());
        });
    }
    let app = Rc::try_unwrap(app).map_err(|_| "Application UI owners remained after close.")?;
    let application_retirement = app.join();
    if !renderer_retired {
        application_retirement?;
        return Err("Artwork renderer retirement failed; the original pool is retained and a replacement session is blocked.".into());
    }
    let cache_retirement = if application_retirement.is_ok() && ui_retirement.is_ok() {
        artwork_cleanup.borrow_mut().seal_cache_after_owner_retirement()
    } else { Ok(()) };
    drop(artwork_cleanup);
    application_retirement?;
    cache_retirement?;
    loop_result?;
    sizing_detach?;
    session_detach?;
    ui_retirement?;
    presence_retirement?;
    activation_retirement?;
    if let Some(error) = lifecycle.error.get() {
        return Err(error.into());
    }
    if sizing_failed {
        return Err("Native sizing wakeup failed.".into());
    }
    Ok(())
}

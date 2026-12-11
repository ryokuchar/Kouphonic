//! Slint presentation: a global viewport with two bounded page projections.
//! Callbacks and row_data perform no SQL or media I/O.
use kouphonic::{
    application::{Application, ApplicationSnapshot, Command},
    query::TrackId,
};
#[cfg(test)]
use kouphonic::{
    application::{ApplicationState, CommandAdmission, ExclusiveFormat, RowIntent},
    page::{MAX_PAGE_ROWS, PAGE_RESERVED_BYTES, Page, PageStamp},
    playback::device::{DeviceSnapshot, DeviceState, OutputMode},
};
use slint::{ComponentHandle, Model, ModelRc, SharedString};
#[cfg(test)]
use std::cell::Cell;
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

#[path = "ui/eq_binding.rs"]
pub(crate) mod eq_binding;
#[path = "ui/eq_coordinator.rs"]
mod eq_coordinator;
#[path = "ui/eq_editor.rs"]
pub(crate) mod eq_editor;
#[path = "ui/eq_gain_ui.rs"]
pub(crate) mod eq_gain_ui;
#[path = "ui/eq_graph.rs"]
pub(crate) mod eq_graph;
#[path = "ui/eq_graph_ui.rs"]
mod eq_graph_ui;
#[path = "ui/eq_graph_worker.rs"]
mod eq_graph_worker;
#[path = "ui/text_fallback.rs"]
mod text_fallback;
#[path = "ui/recovery_focus.rs"]
mod recovery_focus;
#[path = "ui/oss_notices.rs"]
mod oss_notices;
#[path = "ui/eq_popup_motion.rs"]
mod eq_popup_motion;
#[path = "ui/information.rs"]
mod information_ui;
#[path = "ui/eq_preview.rs"]
mod eq_preview;

#[cfg(test)]
thread_local! {
    static PROJECTION_WORK: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}
macro_rules! projection_work {
    ($status:expr) => {
        #[cfg(test)]
        PROJECTION_WORK.with(|work| {
            let (labels, statuses) = work.get();
            work.set((
                labels + usize::from(!$status),
                statuses + usize::from($status),
            ));
        });
    };
}

slint::slint! {
    export { OssRow, PopupPolicy, DestinationPickerRow, DestinationKind, DelimiterDraft, NotificationRow, InformationRow, InformationValue, ValueIntent, FieldCell, FieldTableColumn, FieldTableRow, GroupFieldRow, GroupValueRow, FieldSettingsRow, FieldFamilyDraft, LyricPanelRow, MainWindow, Palette, FocusPolicy, SongRow, UiColors, CardRect, WorkspaceScene, DividerSpec, SourceRow, ArtistSelectorRow, EqPointRow, EqScalarView, EqGraphTick, SongCell, SongPress, QueueChoice, QueueTrackRow, QueueRepeat, PlaylistRow, PlaylistAction, PlaylistDialogKind, PlaylistSubmission } from "main_window.slint";
}

#[path = "ui/artwork_session.rs"]
#[allow(dead_code)]
mod artwork_session;
#[path = "ui/window_resize.rs"]
mod window_resize;
#[path = "ui/window_redraw.rs"]
mod window_redraw;
#[path = "ui/collection_actions.rs"]
#[allow(dead_code)]
mod collection_actions;
#[path = "ui/collection_display.rs"]
mod collection_display;
#[path = "ui/collections_binding.rs"]
mod collections_binding;
#[path = "ui/feedback.rs"]
mod feedback;
#[path = "ui/field_display.rs"]
mod field_display;
#[path = "ui/field_groups.rs"]
mod field_groups_ui;
#[path = "ui/field_settings.rs"]
mod field_settings;
#[path = "ui/field_settings_binding.rs"]
mod field_settings_binding;
#[path = "ui/notification_binding.rs"]
mod notification_binding;
#[path = "ui/notification_root.rs"]
mod notification_root;
#[path = "ui/notifications.rs"]
mod notifications;
#[cfg(test)]
pub(crate) use field_settings_binding::TestEditor;
#[path = "ui/field_table.rs"]
mod field_table;
#[path = "ui/library_intent.rs"]
mod library_intent;
#[path = "ui/input_modality.rs"]
mod input_modality;
#[path = "ui/lifecycle.rs"]
mod lifecycle;
#[path = "ui/window_presence.rs"]
mod window_presence;
#[path = "ui/window_input.rs"]
mod window_input;
#[path = "ui/window_close.rs"]
mod window_close;
#[path = "ui/close_reveal.rs"]
mod close_reveal;
#[path = "ui/lyrics_binding.rs"]
mod lyrics_binding;
#[path = "ui/playlist_controller.rs"]
mod playlist_controller;
#[path = "ui/playlists.rs"]
#[allow(dead_code)]
mod playlist_presentation;
#[path = "ui/preferences_ui.rs"]
mod preferences_ui;
#[path = "ui/presentation.rs"]
mod presentation;
#[path = "ui/queue_binding.rs"]
#[allow(dead_code)]
mod queue_binding;
#[path = "ui/queue_display.rs"]
mod queue_display;
#[path = "ui/queue_pointer_watch.rs"]
mod queue_pointer_watch;
#[path = "ui/queue_presentation.rs"]
mod queue_presentation;
#[cfg(feature = "row-input-diagnostics")]
#[path = "ui/row_input_diagnostics.rs"]
mod row_input_diagnostics;
#[path = "ui/song_model.rs"]
mod song_model;
#[path = "ui/table_authority.rs"]
#[allow(dead_code)]
mod table_authority;
#[path = "ui/table_binding.rs"]
#[allow(dead_code)]
mod table_binding;
#[path = "ui/transport_ui.rs"]
mod transport_ui;
#[path = "ui/media_controls.rs"]
mod media_controls;
use feedback::*;
use library_intent::*;
#[cfg(not(windows))]
pub use lifecycle::run;
#[cfg(not(test))]
pub use lifecycle::run_owned as lifecycle_run_owned;
#[cfg(test)]
use kouphonic::ui_lifetime::{initialize, is_initialization_failure};
#[cfg(test)]
use lifecycle::{present_close_outcome, present_close_request, present_closing_progress};
use preferences_ui::*;
use presentation::*;
use song_model::*;
use transport_ui::*;

#[cfg(test)]
fn configure_window_palette(view: &MainWindow) {
    // Keep the reference colors for existing dark-mode render assertions.
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
}

#[derive(Default)]
struct DisplayState {
    generation: u64,
    count: u64,
    requested: Option<(u64, u64)>,
    last_error: Option<Arc<str>>,
    action_feedback: Option<SharedString>,
    pending_sort_request: Option<u64>,
    next_sort_request: u64,
    seek_target: Option<(TrackId, u64, u64)>,
    seek_origin: Option<(TrackId, u64, u64)>,
}
impl DisplayState {
    fn begin_seek(&mut self) {
        self.seek_origin = self.seek_target;
    }
    fn take_seek_target(&mut self) -> Option<(TrackId, u64, u64)> {
        self.seek_origin.take().or(self.seek_target)
    }
}
#[path = "ui_motion.rs"]
mod movement;

#[cfg(test)]
library_fixture_tests! {
    #[path = "../dev/tests/collection_composition_ui.rs"]
    mod collection_composition_tests;
}

#[cfg(test)]
pub(crate) fn checkpoint_test_window() -> MainWindow {
    tests::isolated_component()
}
#[cfg(test)]
pub(crate) fn checkpoint_test_present(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    checkpoint_test_present_pending(view, snapshot, false);
}
#[cfg(test)]
pub(crate) fn checkpoint_test_present_pending(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    pending: bool,
) {
    view.set_ready(snapshot.state == ApplicationState::Ready);
    view.set_transport_stoppable(snapshot.transport_stoppable);
    view.set_transport_blocked(
        snapshot.sources.removing
            || snapshot.playback.as_ref().is_some_and(|p| {
                matches!(
                    p.state,
                    DeviceState::StoppingIO | DeviceState::Closing | DeviceState::Closed
                )
            }),
    );
    library_intent::update_play_availability(view, snapshot, pending);
}
#[cfg(test)]
pub(crate) fn checkpoint_test_callbacks(view: &MainWindow, app: Rc<Application>) {
    transport_ui::register_transport_callbacks(
        view,
        &app,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
}

#[cfg(test)]
mod tests {
    pub(super) fn saved_audio(
        snapshot: &mut super::ApplicationSnapshot,
        mode: kouphonic::settings::audio::AudioMode,
        encoding: kouphonic::settings::audio::OutputEncoding,
    ) {
        let mut saved = snapshot.audio.session.saved();
        saved.revision += 1;
        saved.config.mode = mode;
        saved.config.exclusive_encoding = encoding;
        snapshot.audio.session.acknowledge_saved(saved).unwrap();
    }
    slint::slint! {
        export component EvictionProbe inherits Window {
            in property <[StandardListViewItem]> rows;
            out property <string> first-label: rows[0].text;
            out property <string> second-label: rows[128].text;
        }
    }

    #[test]
    fn startup_fallback_marker_preserves_cause_and_excludes_later_errors() {
        let error = initialize::<(), _>(Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Generated initialization cause",
        )))
        .unwrap_err();
        assert!(is_initialization_failure(error.as_ref()));
        assert_eq!(error.to_string(), "Generated initialization cause");
        let cause = error
            .source()
            .unwrap()
            .downcast_ref::<std::io::Error>()
            .unwrap();
        assert_eq!(cause.kind(), std::io::ErrorKind::PermissionDenied);
        let later: Box<dyn std::error::Error> =
            Box::new(std::io::Error::from(std::io::ErrorKind::Other));
        assert!(!is_initialization_failure(later.as_ref()));
        assert_eq!(initialize::<_, std::io::Error>(Ok(7)).unwrap(), 7);
    }

    #[test]
    fn viewport_eviction_invalidates_generated_row_bindings_without_new_page() {
        let _platform = isolated_component();
        let probe = EvictionProbe::new().unwrap();
        let model = Rc::new(ContinuousModel::new());
        probe.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
        let budget = PageBudget::new();
        let stamp = PageStamp {
            query_generation: 7,
            db_generation: 1,
        };
        let make_page = |offset, id, title| {
            let mut builder = budget.reserve().unwrap();
            builder
                .push_projection(TrackId::new(id).unwrap(), title, "Artist", "Album")
                .unwrap();
            builder.finish_at(stamp, offset)
        };
        let first = make_page(0, 1, "First");
        let second = make_page(128, 2, "Second");
        model
            .update(300, stamp, &[first, second], [0, 128])
            .unwrap();
        let first_label = model.row_data(0).unwrap().accessible_name;
        let second_label = model.row_data(128).unwrap().accessible_name;
        assert_eq!(probe.get_first_label(), first_label);
        assert_eq!(probe.get_second_label(), second_label);

        // Evict page zero while page 128 survives and the next page is pending.
        model.update(300, stamp, &[], [128, 256]).unwrap();
        assert_eq!(model.row_data(0).unwrap().accessible_name, "Loading song");
        assert_eq!(probe.get_first_label(), "Loading song");
        assert_eq!(probe.get_second_label(), second_label);
        assert!(model.identity(0).is_none());
        assert_eq!(model.identity(128).unwrap().0, TrackId::new(2).unwrap());

        model.update(300, stamp, &[], [0, 256]).unwrap();
        assert_eq!(probe.get_second_label(), "Loading song");
        assert_eq!(budget.metrics().used_slots, 0);
        let replacement = make_page(0, 3, "Replacement");
        model.update(300, stamp, &[replacement], [0, 128]).unwrap();
        assert_eq!(
            probe.get_first_label(),
            model.row_data(0).unwrap().accessible_name
        );
        assert_eq!(model.identity(0).unwrap().0, TrackId::new(3).unwrap());
    }

    #[test]
    fn projection_preparation_progress_and_actual_output_remain_truthful() {
        use kouphonic::playback::{
            conversion::AudioFormat,
            decoder::{DecoderIo, SeekPreparation},
            device::{DevicePreparation, EndpointPolicy, OutputInfo, PreparationPhase},
        };
        let view = isolated_component();
        let model = ContinuousModel::new();
        let mut labels = LabelProjection::default();
        let mut snapshot = projection_snapshot(DeviceState::Opening);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(
            view.get_output_label(),
            "Actual output: opening; negotiation pending"
        );
        let p = snapshot.playback.as_mut().unwrap();
        p.output_stop_acknowledged = false;
        p.preparation = Some(DevicePreparation {
            generation: 1,
            device_generation: 1,
            source_session: 1,
            target_frame: 144000,
            phase: PreparationPhase::Preparing,
            prefix: Some(SeekPreparation {
                target_frame: 144000,
                verified_prefix_bytes: 1024,
                newly_verified_bytes: 0,
                scanned_audio_bytes: 0,
                audio_bytes: 8192,
                ready: false,
            }),
            io: DecoderIo::default(),
        });
        p.output = Some(Arc::new(OutputInfo {
            requested_mode: OutputMode::Exclusive,
            actual_mode: OutputMode::Shared,
            endpoint_id: "Generated endpoint".into(),
            endpoint_policy: EndpointPolicy::Default,
            format: AudioFormat::float32(48000, 2, 3),
            buffer_frames: 128,
            period_frames: 48,
        }));
        snapshot.requested_mode = OutputMode::Exclusive;
        saved_audio(
            &mut snapshot,
            kouphonic::settings::audio::AudioMode::Exclusive,
            kouphonic::settings::audio::OutputEncoding::Float32,
        );
        project_labels(&view, &snapshot, &model, &mut labels);
        assert!(
            view.get_status()
                .contains("Seeking to 0:03: Preparing; 1024 / 8192")
        );
        assert!(
            view.get_output_label()
                .starts_with("Negotiated for preparation: Shared")
        );
        assert!(
            view.get_request_label()
                .starts_with("Saved preferences revision 2: Exclusive")
        );
        reset_work();
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .io
            .preparation
            .completed_bytes = 512;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (1, 1));
        assert!(view.get_status().contains("512 new, 0 revisited"));
        reset_work();
        for _ in 0..1000 {
            project_labels(&view, &snapshot, &model, &mut labels);
        }
        assert_eq!(work(), (0, 0));
        let p = snapshot.playback.as_mut().unwrap();
        p.preparation = None;
        p.state = DeviceState::Playing;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert!(view.get_output_label().starts_with("Actual: Shared"));
        let p = snapshot.playback.as_mut().unwrap();
        p.state = DeviceState::StoppingIO;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_output_label(), "Actual output: release pending");
        snapshot.playback.as_mut().unwrap().output_stop_acknowledged = true;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_output_label(), "Actual output: device released");
    }
    fn project_labels(
        view: &MainWindow,
        snapshot: &ApplicationSnapshot,
        model: &ContinuousModel,
        labels: &mut LabelProjection,
    ) {
        present_stable_labels(view, snapshot, labels);
        present_selection_labels(view, snapshot, model, labels);
        present_time_cached(view, snapshot, labels);
    }
    fn reset_work() {
        PROJECTION_WORK.with(|work| work.set((0, 0)));
    }
    fn work() -> (usize, usize) {
        PROJECTION_WORK.with(Cell::get)
    }
    #[test]
    fn projection_all_stationary_states_and_closing_do_no_repeated_label_work() {
        let view = isolated_component();
        let model = ContinuousModel::new();
        let mut labels = LabelProjection::default();
        for state in [
            DeviceState::Stopped,
            DeviceState::Paused,
            DeviceState::Playing,
            DeviceState::Error,
        ] {
            let snapshot = projection_snapshot(state);
            project_labels(&view, &snapshot, &model, &mut labels);
            reset_work();
            for _ in 0..1000 {
                project_labels(&view, &snapshot, &model, &mut labels);
            }
            assert_eq!(work(), (0, 0), "{state:?}");
        }
        let mut snapshot = projection_snapshot(DeviceState::Stopped);
        snapshot.state = ApplicationState::Error;
        snapshot.library_failure = Some("Generated fatal library error".into());
        view.set_notification_error("Retained warning".into());
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(
            view.get_status(),
            "Library unavailable — close and restart Kouphonic"
        );
        reset_work();
        for _ in 0..1000 {
            project_labels(&view, &snapshot, &model, &mut labels);
        }
        assert_eq!(work(), (0, 0));
        assert_eq!(view.get_error_message(), "Retained warning");
        view.set_notification_error("".into());
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_error_message(), "");
        assert!(view.get_status().starts_with("Library unavailable"));
        snapshot.state = ApplicationState::Closing;
        present_closing_progress(&view, &snapshot, &mut labels);
        reset_work();
        for _ in 0..1000 {
            present_closing_progress(&view, &snapshot, &mut labels);
        }
        assert_eq!(work(), (0, 0));
        snapshot.playback.as_mut().unwrap().output_stop_acknowledged = false;
        present_closing_progress(&view, &snapshot, &mut labels);
        assert_eq!(work(), (1, 1));
        assert!(view.get_status().contains("stopping output"));
        view.set_closing(true);
        assert!(!present_close_outcome(
            &view,
            true,
            Some("Generated late shutdown failure")
        ));
        assert!(view.get_shutdown_failed());
        assert_eq!(
            view.get_error_message(),
            "Shutdown failed: Generated late shutdown failure. Choose Acknowledge and exit, or close this window again, to exit with a failure status."
        );
    }
    #[test]
    fn projection_time_ticks_duration_discovery_and_drag_stay_current() {
        let view = isolated_component();
        let model = ContinuousModel::new();
        let mut labels = LabelProjection::default();
        let mut snapshot = projection_snapshot(DeviceState::Playing);
        snapshot.playing = Some(TrackId::new(1).unwrap());
        snapshot.duration_frames = None;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_duration_label(), "Duration unknown");
        assert!(!view.get_can_seek());
        reset_work();
        snapshot.playback.as_mut().unwrap().played_position_frames = 24000;
        // Publish the effective position alongside its consumed history.
        snapshot.playback.as_mut().unwrap().position_frames = 24000;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_position(), 0.5);
        assert_eq!(view.get_elapsed_label(), "0:00");
        assert_eq!(work(), (0, 0));
        snapshot.playback.as_mut().unwrap().played_position_frames = 48000;
        snapshot.playback.as_mut().unwrap().position_frames = 48000;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_elapsed_label(), "0:01");
        assert_eq!(view.get_time_label(), "0:01 / duration unknown");
        assert_eq!(work(), (2, 0));
        snapshot.duration_frames = Some(0);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_duration_label(), "0:00");
        assert!(view.get_can_seek());
        assert_eq!(view.get_seek_reason(), "");
        snapshot.duration_frames = Some(480000);
        project_labels(&view, &snapshot, &model, &mut labels);
        reset_work();
        snapshot.duration_frames = Some(504000);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_duration(), 10.5);
        assert_eq!(view.get_duration_label(), "0:10");
        assert_eq!(work(), (0, 0));
        view.set_seek_editing(true);
        view.set_position(7.0);
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .requested_position_frames = Some(144000);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_position(), 7.0);
        assert_eq!(view.get_elapsed_label(), "0:01");
        assert!(view.get_status().contains("Seeking to 0:03"));
        view.set_seek_editing(false);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_position(), 3.0);
        snapshot.playback.as_mut().unwrap().seek_available = false;
        view.set_seek_editing(true);
        project_labels(&view, &snapshot, &model, &mut labels);
        assert!(!view.get_seek_editing());
        snapshot.duration_frames = None;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_time_label(), "0:01 / duration unknown");
        assert_eq!(
            view.get_seek_reason(),
            "Seeking unavailable while duration is unknown."
        );
    }
    #[test]
    fn projection_labels_change_only_for_displayed_inputs_and_keep_warnings() {
        let view = isolated_component();
        let model = ContinuousModel::new();
        let mut labels = LabelProjection::default();
        let mut snapshot = projection_snapshot(DeviceState::Stopped);
        snapshot.import.request_id = 1;
        snapshot.import.status = kouphonic::import::ImportStatus::Scanning;
        snapshot.playing_title = "Unicode 音 title".into();
        snapshot.playing_artist = "Unicode 音 artist".into();
        view.set_notification_error("Retained settings/output warning".into());
        project_labels(&view, &snapshot, &model, &mut labels);
        reset_work();
        snapshot.gain = 0.7;
        snapshot.import.parsed += 1;
        snapshot.playback.as_mut().unwrap().submitted_content_frames += 256;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (0, 0));
        snapshot.import.discovered += 1;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (1, 0));
        assert!(view.get_import_label().contains("1 discovered"));
        reset_work();
        snapshot.requested_mode = OutputMode::Exclusive;
        snapshot.exclusive_format = ExclusiveFormat::Pcm16;
        saved_audio(
            &mut snapshot,
            kouphonic::settings::audio::AudioMode::Exclusive,
            kouphonic::settings::audio::OutputEncoding::Pcm16,
        );
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (1, 0));
        assert!(view.get_request_label().contains("Exclusive"));
        assert!(view.get_request_label().contains("Pcm16 encoding"));
        assert_eq!(view.get_output_label(), "Actual output: device released");
        reset_work();
        snapshot.playing_title = "Updated 音 title".into();
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (1, 0));
        assert_eq!(view.get_playing_label(), "Updated 音 title");
        assert_eq!(view.get_playing_detail(), "Unicode 音 artist");
        reset_work();
        snapshot.count = 17;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(work(), (1, 0));
        assert_eq!(view.get_page_label(), "17 songs");
        snapshot.selected = Some(TrackId::new(1).unwrap());
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_selected_label(), "");
        let budget = PageBudget::new();
        let source = page(&budget, 1, 1);
        model
            .update(17, source.stamp(), std::slice::from_ref(&source), [0, 128])
            .unwrap();
        project_labels(&view, &snapshot, &model, &mut labels);
        assert!(view.get_selected_label().starts_with('音'));
        drop(source);
        assert_eq!(budget.metrics().used_slots, 0);
        reset_work();
        for _ in 0..1000 {
            project_labels(&view, &snapshot, &model, &mut labels);
        }
        assert_eq!(work(), (0, 0));
        assert_eq!(view.get_error_message(), "Retained settings/output warning");
        model.pages.borrow_mut().clear();
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_selected_label(), "");
        snapshot.selected = None;
        project_labels(&view, &snapshot, &model, &mut labels);
        assert_eq!(view.get_selected_label(), "No song selected");
    }
    fn projection_snapshot(state: DeviceState) -> ApplicationSnapshot {
        ApplicationSnapshot {
            state: ApplicationState::Ready,
            sample_rate: 48000,
            duration_frames: Some(480000),
            playback: Some(DeviceSnapshot {
                generation: 1,
                source_session: 1,
                duration_frames: Some(480000),
                source_sample_rate: 48000,
                device_generation: 1,
                state,
                position_frames: 0,
                played_position_frames: 0,
                requested_position_frames: None,
                preparation: None,
                seek_available: true,
                clock_available: true,
                output_stop_acknowledged: true,
                worker_completed: false,
                failure: None,
                teardown_failure: None,
                output: None,
                silent_frames: 0,
                starvation_frames: 0,
                padding_frames: 0,
                submitted_content_frames: 0,
            }),
            ..Default::default()
        }
    }
    #[test]
    fn projection_unchanged_snapshots_do_no_label_work() {
        let view = isolated_component();
        let snapshot = projection_snapshot(DeviceState::Stopped);
        let mut labels = LabelProjection::default();
        present_stable_labels(&view, &snapshot, &mut labels);
        present_time_cached(&view, &snapshot, &mut labels);
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for _ in 0..1000 {
            present_stable_labels(&view, &snapshot, &mut labels);
            present_time_cached(&view, &snapshot, &mut labels);
        }
        let counts = PROJECTION_WORK.with(Cell::get);
        eprintln!(
            "1000 unchanged polls: time formatting={}, status assignments={}",
            counts.0, counts.1
        );
        assert_eq!(counts, (0, 0));
    }
    use super::*;
    use kouphonic::page::PageBudget;
    fn page(budget: &PageBudget, epoch: u64, id: i64) -> std::sync::Arc<Page> {
        let mut builder = budget.reserve().unwrap();
        builder
            .push_projection(
                TrackId::new(id).unwrap(),
                &"音".repeat(500),
                "Artist",
                "Album",
            )
            .unwrap();
        builder.finish(PageStamp {
            query_generation: epoch,
            db_generation: 1,
        })
    }
    #[test]
    fn borrowed_projection_batch_preserves_unicode_truncation_and_short_borrowing() {
        for (value, limit, expected, borrowed) in [
            ("", 1, "", true),
            ("short title", UI_TITLE_SCALARS, "short title", true),
            ("é🎵中", 3, "é🎵中", true),
            ("é🎵中x", 3, "é🎵…", false),
            ("a\u{301}bc", 3, "a\u{301}…", false),
        ] {
            let text = projected_text(value, limit);
            assert_eq!(text.as_ref(), expected);
            assert_eq!(matches!(&text, std::borrow::Cow::Borrowed(_)), borrowed);
            if borrowed {
                assert_eq!(text.as_ref().as_ptr(), value.as_ptr());
            }
        }
        for limit in [UI_TITLE_SCALARS, UI_ARTIST_SCALARS, UI_ALBUM_SCALARS, 32] {
            let exact = "🎵".repeat(limit);
            let text = projected_text(&exact, limit);
            assert!(matches!(&text, std::borrow::Cow::Borrowed(_)));
            assert_eq!(text.as_ref(), exact);
            let oversized = "🎵".repeat(limit + 1);
            assert_eq!(
                projected_text(&oversized, limit).as_ref(),
                format!("{}…", "🎵".repeat(limit - 1))
            );
        }
    }

    #[test]
    fn ui_projection_releases_backend_reservation_and_preserves_stable_ids() {
        let budget = PageBudget::new();
        let model = SongModel::new();
        let source = page(&budget, 7, i64::MAX);
        model.replace(&source).unwrap();
        assert_eq!(model.track(0, 7), Some(TrackId::new(i64::MAX).unwrap()));
        assert_eq!(model.track(0, 6), None);
        drop(source);
        assert_eq!(budget.metrics().used_slots, 0);
        let row = model.row_data(0).unwrap();
        assert!(row.title.ends_with('…'));
        assert!(model.payload_bytes.get() <= PAGE_RESERVED_BYTES);
        let next = page(&budget, 8, 2);
        model.replace(&next).unwrap();
        drop(next);
        assert_eq!(model.track(0, 7), None);
        assert_eq!(model.track(0, 8), Some(TrackId::new(2).unwrap()));
        assert_eq!(row.title, model.row_data(0).unwrap().title);
        model.clear();
        assert_eq!(model.row_count(), 0);
        assert_eq!(model.payload_bytes.get(), 0);
        assert_eq!(budget.metrics().used_slots, 0);
    }
    #[test]
    fn cached_rows_have_no_backend_or_query_work_and_survive_bounded_reset() {
        let budget = PageBudget::new();
        let source = page(&budget, 1, 1);
        let model = SongModel::new();
        model.replace(&source).unwrap();
        drop(source);
        let first = model.row_data(0).unwrap();
        for _ in 0..1000 {
            assert_eq!(model.row_data(0).unwrap().title, first.title);
        }
        assert!(model.row_data(MAX_PAGE_ROWS).is_none());
        model.clear();
        assert_eq!(first.artist, "Artist");
        assert!(model.row_data(0).is_none());
        assert_eq!(budget.metrics().used_slots, 0);
    }
    #[test]
    fn maximum_unicode_backend_page_has_separately_admitted_ui_owners() {
        let budget = PageBudget::new();
        let mut builder = budget.reserve().unwrap();
        for id in 1..=MAX_PAGE_ROWS {
            builder
                .push_projection_with_date(
                    TrackId::new(id as i64).unwrap(),
                    &"🎵".repeat(224),
                    &"🎵".repeat(128),
                    &"🎵".repeat(128),
                    &"🎵".repeat(32),
                )
                .unwrap();
        }
        let source = builder.finish(PageStamp {
            query_generation: 1,
            db_generation: 1,
        });
        assert_eq!(source.string_bytes(), PAGE_RESERVED_BYTES);
        let model = SongModel::new();
        model.replace(&source).unwrap();
        assert_eq!(model.row_count(), MAX_PAGE_ROWS);
        assert!(model.payload_bytes.get() <= PAGE_RESERVED_BYTES);
        let first = model.row_data(0).unwrap();
        assert_ne!(
            first.title.as_str().as_ptr(),
            source.rows()[0].title().as_ptr()
        );
        assert_eq!(
            first.title.as_str().as_ptr(),
            model.row_data(0).unwrap().title.as_str().as_ptr()
        );
        assert_eq!(first.title.chars().count(), UI_TITLE_SCALARS);
        assert!(
            first.accessible_name.len()
                <= 4 * (UI_TITLE_SCALARS + UI_ARTIST_SCALARS + UI_ALBUM_SCALARS + 32) + 6
        );
        drop(source);
        assert_eq!(budget.metrics().used_slots, 0);
        model.clear();
        assert_eq!(model.row_count(), 0);
    }
    #[test]
    fn output_intent_is_not_reported_as_confirmed_release() {
        let mut snapshot = DeviceSnapshot {
            generation: 9,
            source_session: 1,
            duration_frames: None,
            source_sample_rate: 44100,
            device_generation: 3,
            state: DeviceState::Paused,
            position_frames: 0,
            played_position_frames: 0,
            requested_position_frames: None,
            preparation: None,
            seek_available: true,
            clock_available: false,
            output_stop_acknowledged: false,
            worker_completed: false,
            failure: None,
            teardown_failure: None,
            output: None,
            silent_frames: 0,
            starvation_frames: 0,
            padding_frames: 0,
            submitted_content_frames: 0,
        };
        for state in [
            DeviceState::Paused,
            DeviceState::Stopped,
            DeviceState::StoppingIO,
            DeviceState::DeviceLost,
            DeviceState::Error,
            DeviceState::Ended,
            DeviceState::Closing,
        ] {
            snapshot.state = state;
            snapshot.output_stop_acknowledged = false;
            assert_eq!(
                actual_output_text(&snapshot),
                "Actual output: release pending"
            );
            snapshot.output_stop_acknowledged = true;
            assert_eq!(
                actual_output_text(&snapshot),
                "Actual output: device released"
            );
        }
        snapshot.state = DeviceState::Opening;
        assert_eq!(
            actual_output_text(&snapshot),
            "Actual output: opening; negotiation pending"
        );
    }
    #[test]
    fn seek_drag_keeps_original_track_and_session_while_accessible_commit_uses_current() {
        let first = (TrackId::new(1).unwrap(), 7, 100);
        let next = (TrackId::new(2).unwrap(), 9, 101);
        let mut display = DisplayState {
            seek_target: Some(first),
            ..Default::default()
        };
        display.begin_seek();
        display.seek_target = Some(next);
        assert_eq!(display.take_seek_target(), Some(first));
        assert_eq!(display.take_seek_target(), Some(next));
        display.seek_target = Some((TrackId::new(2).unwrap(), 9, 102));
        assert_eq!(
            display.take_seek_target(),
            Some((TrackId::new(2).unwrap(), 9, 102))
        );
        display.seek_target = None;
        assert_eq!(display.take_seek_target(), None);
    }
    pub(super) fn isolated_component() -> MainWindow {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        struct TestPlatform(Rc<MinimalSoftwareWindow>);
        impl slint::platform::Platform for TestPlatform {
            fn create_window_adapter(
                &self,
            ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
                Ok(self.0.clone())
            }
        }
        // Generated component semantics only; this creates no desktop window,
        // playback owner or event loop. Actual Winit/UIA QA is separate.
        slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
            RepaintBufferType::ReusedBuffer,
        ))))
        .unwrap();
        MainWindow::new().unwrap()
    }
    #[test]
    fn composed_window_constructs_and_drops_with_declared_main_stack_budget() {
        // The test harness normally supplies its own thread stack, which hid
        // the production main's 1 MiB overflow. Exercise the build-declared
        // reserve explicitly; actual PE admission/native launch remain separate.
        let reserve = env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES")
            .parse::<usize>()
            .unwrap();
        std::thread::Builder::new()
            .name("composed-window-stack-budget".into())
            .stack_size(reserve)
            .spawn(|| {
                let view = isolated_component();
                assert!(!view.get_closing());
                drop(view);
            })
            .unwrap()
            .join()
            .unwrap();
    }
    #[test]
    fn generated_slint_seek_cancellation_drops_late_release_and_immediate_commit_still_works() {
        let view = isolated_component();
        let committed = Rc::new(RefCell::new(Vec::new()));
        let observed = committed.clone();
        view.on_seek(move |seconds| observed.borrow_mut().push(seconds));
        view.set_duration(10.0);
        view.set_can_seek(true);
        view.set_seek_editing(true);
        view.invoke_release_seek(3.0);
        assert_eq!(*committed.borrow(), vec![3.0]);
        assert!(!view.get_seek_editing());
        view.set_seek_editing(true);
        view.set_can_seek(false);
        view.set_seek_editing(false); // cancellation during Stop
        view.set_can_seek(true); // a replacement track became playable
        view.invoke_release_seek(7.0);
        assert_eq!(*committed.borrow(), vec![3.0]);
        view.invoke_commit_seek(15.0); // immediate accessibility commit clamps
        assert_eq!(*committed.borrow(), vec![3.0, 10.0]);
        assert!(!view.get_seek_editing());
    }
    #[test]
    fn preparation_integration_ui_shows_consumed_requested_encoded_progress_and_pending_seek_eligibility()
     {
        use kouphonic::playback::{
            decoder::{DecoderIo, DecoderReads, SeekPreparation},
            device::{DevicePreparation, PreparationPhase},
        };
        let view = isolated_component();
        let mut snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            playing: Some(TrackId::new(1).unwrap()),
            sample_rate: 48000,
            playback: Some(DeviceSnapshot {
                generation: 2,
                source_session: 1,
                duration_frames: None,
                source_sample_rate: 48000,
                device_generation: 2,
                state: DeviceState::Opening,
                position_frames: 144000,
                played_position_frames: 96000,
                requested_position_frames: Some(144000),
                preparation: Some(DevicePreparation {
                    generation: 2,
                    device_generation: 2,
                    source_session: 1,
                    target_frame: 144000,
                    phase: PreparationPhase::Preparing,
                    prefix: Some(SeekPreparation {
                        target_frame: 144000,
                        scanned_audio_bytes: 2048,
                        verified_prefix_bytes: 2048,
                        newly_verified_bytes: 1024,
                        audio_bytes: 8192,
                        ready: false,
                    }),
                    io: DecoderIo {
                        preparation: DecoderReads {
                            completed_bytes: 1024,
                            ..Default::default()
                        },
                        retraversal: DecoderReads {
                            completed_bytes: 256,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                }),
                seek_available: true,
                clock_available: false,
                output_stop_acknowledged: false,
                worker_completed: false,
                failure: None,
                teardown_failure: None,
                output: None,
                silent_frames: 0,
                starvation_frames: 0,
                padding_frames: 0,
                submitted_content_frames: 0,
            }),
            ..Default::default()
        };
        view.set_notification_error("Retained playback diagnostic".into());
        present_time(&view, &snapshot);
        present_output_status(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / duration unknown");
        assert!(view.get_status().contains("Seeking to 0:03"));
        assert!(
            view.get_status()
                .contains("2048 / 8192 encoded bytes verified")
        );
        assert!(
            view.get_status()
                .contains("1024 new, 256 revisited bytes read")
        );
        assert!(!view.get_can_seek());
        snapshot.duration_frames = Some(480000);
        present_time(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / 0:10");
        assert!(view.get_can_seek());
        snapshot.playback.as_mut().unwrap().state = DeviceState::StoppingIO;
        present_time(&view, &snapshot);
        assert!(view.get_can_seek());
        snapshot.playback.as_mut().unwrap().seek_available = false;
        present_time(&view, &snapshot);
        assert!(!view.get_can_seek());
        assert_eq!(view.get_error_message(), "Retained playback diagnostic");
    }
    #[test]
    fn preparation_integration_ui_pending_target_survives_before_progress_and_does_not_replace_elapsed()
     {
        let view = isolated_component();
        let snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            playing: Some(TrackId::new(1).unwrap()),
            sample_rate: 48000,
            duration_frames: Some(480000),
            playback: Some(DeviceSnapshot {
                generation: 2,
                source_session: 1,
                duration_frames: Some(480000),
                source_sample_rate: 48000,
                device_generation: 1,
                state: DeviceState::StoppingIO,
                position_frames: 144000,
                played_position_frames: 96000,
                requested_position_frames: Some(144000),
                preparation: None,
                seek_available: true,
                clock_available: false,
                output_stop_acknowledged: false,
                worker_completed: false,
                failure: None,
                teardown_failure: None,
                output: None,
                silent_frames: 0,
                starvation_frames: 0,
                padding_frames: 0,
                submitted_content_frames: 0,
            }),
            ..Default::default()
        };
        present_time(&view, &snapshot);
        present_output_status(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / 0:10");
        assert_eq!(view.get_position(), 3.0);
        view.set_seek_editing(true);
        view.set_position(8.0);
        present_time(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / 0:10");
        assert!(view.get_status().contains("Seeking to 0:03"));
        assert!(view.get_can_seek());
        let mut closing = snapshot;
        closing.state = ApplicationState::Closing;
        closing.playback.as_mut().unwrap().output_stop_acknowledged = true;
        closing.error = Some("Output teardown diagnostic remains visible".into());
        present_closing_progress(&view, &closing, &mut LabelProjection::default());
        assert!(view.get_status().contains("output released; waiting"));
        assert!(view.get_error_message().contains("teardown diagnostic"));
        assert!(!present_close_outcome(&view, false, None));
    }
    #[test]
    fn duration_unknown_zero_discovery_and_accessible_commit_policy_preserve_errors() {
        let view = isolated_component();
        let committed = Rc::new(RefCell::new(Vec::new()));
        let observed = committed.clone();
        view.on_seek(move |seconds| observed.borrow_mut().push(seconds));
        let mut snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            playing: Some(TrackId::new(7).unwrap()),
            sample_rate: 48000,
            playback: Some(DeviceSnapshot {
                generation: 1,
                source_session: 1,
                duration_frames: None,
                source_sample_rate: 48000,
                device_generation: 1,
                state: DeviceState::Playing,
                position_frames: 96000,
                played_position_frames: 96000,
                requested_position_frames: None,
                preparation: None,
                seek_available: true,
                clock_available: true,
                output_stop_acknowledged: false,
                worker_completed: false,
                failure: None,
                teardown_failure: None,
                output: None,
                silent_frames: 0,
                starvation_frames: 0,
                padding_frames: 0,
                submitted_content_frames: 0,
            }),
            ..Default::default()
        };
        view.set_notification_error("Decoder seek failed: source limit.".into());
        present_time(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / duration unknown");
        assert!(!view.get_can_seek());
        assert!(view.get_seek_reason().contains("duration is unknown"));
        view.invoke_commit_seek(5.0); // same generated route as accessibility
        assert!(committed.borrow().is_empty());
        snapshot.duration_frames = Some(0);
        present_time(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / 0:00");
        assert!(view.get_can_seek());
        assert_eq!(view.get_seek_reason(), "");
        view.invoke_commit_seek(5.0);
        assert_eq!(*committed.borrow(), vec![0.0]);
        snapshot.duration_frames = Some(480000);
        present_time(&view, &snapshot);
        assert_eq!(view.get_time_label(), "0:02 / 0:10");
        assert!(view.get_can_seek());
        view.invoke_commit_seek(15.0);
        assert_eq!(*committed.borrow(), vec![0.0, 10.0]);
        assert_eq!(
            view.get_error_message(),
            "Decoder seek failed: source limit."
        );
        view.set_seek_editing(true);
        snapshot.duration_frames = None;
        present_time(&view, &snapshot);
        assert!(!view.get_seek_editing());
        view.invoke_release_seek(3.0);
        assert_eq!(*committed.borrow(), vec![0.0, 10.0]);
    }
    #[test]
    fn color_theme_selection_keeps_custom_and_standard_controls_in_sync() {
        use kouphonic::settings::{ColorTheme, PresentationSettings};
        use slint::language::ColorScheme;
        use slint::platform::Key;
        let view = isolated_component();
        let palette = view.global::<Palette>();
        let colors = view.global::<UiColors>();
        let context = i_slint_core::window::WindowInner::from_pub(view.window()).context();
        let assert_theme = |dark: bool| {
            assert_eq!(colors.get_dark(), dark);
            assert_eq!(colors.get_surface().red(), if dark { 44 } else { 255 });
            assert_eq!(
                palette.get_control_foreground().color().red(),
                if dark { 255 } else { 0 }
            );
        };
        let settle = || {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
            }
        };
        context.set_color_scheme(ColorScheme::Dark);
        assert_eq!(read_presentation(&view).color_theme, ColorTheme::System);
        assert_theme(true);

        project_presentation(
            &view,
            PresentationSettings {
                color_theme: ColorTheme::Light,
                ..Default::default()
            },
        );
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(2);
        view.show().unwrap();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        settle();
        assert_theme(false);

        view.invoke_focus_settings_category_index(5);
        settle();
        assert_eq!(view.get_settings_focused_category(), 5);
        key(&view, Key::Tab);
        settle();
        assert_eq!(view.get_settings_focused_field(), 7);
        key(&view, Key::DownArrow);
        settle();
        assert_eq!(read_presentation(&view).color_theme, ColorTheme::Dark);
        context.set_color_scheme(ColorScheme::Light);
        assert_theme(true);
        key(&view, Key::UpArrow);
        key(&view, Key::UpArrow);
        settle();
        assert_eq!(read_presentation(&view).color_theme, ColorTheme::System);
        assert_theme(false);
        context.set_color_scheme(ColorScheme::Dark);
        assert_theme(true);
        key(&view, Key::Tab);
        settle();
        assert_eq!(view.get_settings_focused_field(), 0);
        assert!(view.invoke_settings_tab(true));
        settle();
        assert_eq!(view.get_settings_focused_field(), 7);
        view.hide().unwrap();
    }
    pub(super) fn key(view: &MainWindow, key: slint::platform::Key) {
        let text = SharedString::from(key);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    }
    #[test]
    fn activation_first_enter_before_poll_and_ctrl_focus_emit_exact_stamped_rows() {
        let view = isolated_component();
        let budget = PageBudget::new();
        let mut builder = budget.reserve().unwrap();
        for id in [1, 2] {
            builder
                .push_projection(TrackId::new(id).unwrap(), "song", "", "")
                .unwrap();
        }
        let stamp = PageStamp {
            query_generation: 7,
            db_generation: 3,
        };
        let source = builder.finish(stamp);
        let model = Rc::new(SongModel::new());
        model.replace(&source).unwrap();
        view.set_rows(ModelRc::from(Rc::new(SongListModel(model.clone()))));
        view.set_song_data(ModelRc::from(model.clone()));
        view.set_ready(true);
        view.set_can_play(false); // actual pre-selection snapshot eligibility
        let activations = Rc::new(RefCell::new(Vec::new()));
        let observed = activations.clone();
        let checked = model.clone();
        view.on_activate_row(move |index| {
            if let Some(Command::Activate { track, stamp }) = activation_command(&checked, 7, index)
            {
                observed.borrow_mut().push((track, stamp));
            }
        });
        let toolbar = Rc::new(Cell::new(0));
        let observed = toolbar.clone();
        view.on_play(move || observed.set(observed.get() + 1));
        view.window()
            .set_size(slint::LogicalSize::new(1000.0, 700.0));
        view.show().unwrap();
        view.invoke_focus_songs();
        key(&view, slint::platform::Key::Return);
        assert_eq!(&*activations.borrow(), &[(TrackId::new(1).unwrap(), stamp)]);
        assert_eq!(
            toolbar.get(),
            0,
            "row activation never emits identity-free toolbar Play"
        );
        assert!(!view.get_can_play(), "no 100ms poll is needed");
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Control.into(),
            });
        key(&view, slint::platform::Key::End);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Control.into(),
            });
        assert_eq!(view.get_selected_index(), 0);
        for _ in 0..3 {
            key(&view, slint::platform::Key::Return);
        }
        assert_eq!(view.get_selected_index(), 1);
        assert!(
            activations.borrow()[1..]
                .iter()
                .all(|&(track, s)| track == TrackId::new(2).unwrap() && s == stamp)
        );
        view.set_closing(true);
        key(&view, slint::platform::Key::Return);
        assert_eq!(activations.borrow().len(), 4);
        view.set_closing(false);
        view.set_ready(false);
        key(&view, slint::platform::Key::Return);
        assert_eq!(activations.borrow().len(), 4);
        assert!(activation_command(&model, 6, 0).is_none());
        assert!(activation_command(&model, 7, -1).is_none());
        assert!(activation_command(&model, 7, 2).is_none());
        model.clear();
        assert!(activation_command(&model, 7, 0).is_none());
        view.hide().unwrap();
    }
    #[test]
    fn activation_first_pointer_double_click_before_poll_emits_identity_without_toolbar_play() {
        let view = isolated_component();
        let budget = PageBudget::new();
        let source = page(&budget, 5, 42);
        let model = Rc::new(SongModel::new());
        model.replace(&source).unwrap();
        view.set_rows(ModelRc::from(Rc::new(SongListModel(model.clone()))));
        view.set_song_data(ModelRc::from(model.clone()));
        view.set_ready(true);
        view.set_can_play(false);
        let activations = Rc::new(RefCell::new(Vec::new()));
        let observed = activations.clone();
        view.on_activate_row(move |index| {
            if let Some(Command::Activate { track, stamp }) = activation_command(&model, 5, index) {
                observed.borrow_mut().push((track, stamp));
            }
        });
        let plays = Rc::new(Cell::new(0));
        let observed = plays.clone();
        view.on_play(move || observed.set(observed.get() + 1));
        view.window()
            .set_size(slint::LogicalSize::new(1000.0, 700.0));
        view.show().unwrap();
        let _ = view.window().take_snapshot().unwrap();
        let position = slint::LogicalPosition::new(
            view.get_song_viewport_x() + 60.0,
            view.get_song_viewport_y() + 20.0,
        );
        for _ in 0..2 {
            view.window()
                .dispatch_event(slint::platform::WindowEvent::PointerPressed {
                    position,
                    button: slint::platform::PointerEventButton::Left,
                });
            view.window()
                .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                    position,
                    button: slint::platform::PointerEventButton::Left,
                });
        }
        assert_eq!(
            &*activations.borrow(),
            &[(TrackId::new(42).unwrap(), source.stamp())]
        );
        assert_eq!(plays.get(), 0);
        assert!(!view.get_can_play());
        view.hide().unwrap();
    }
    #[test]
    fn standard_song_list_keys_reach_all_bounded_rows_and_scroll_with_checked_ids() {
        let view = isolated_component();
        let budget = PageBudget::new();
        let mut builder = budget.reserve().unwrap();
        for index in 0..MAX_PAGE_ROWS {
            builder
                .push_projection(
                    TrackId::new(i64::MAX - 127 + index as i64).unwrap(),
                    &format!("Keyboard song {index:03}"),
                    "Artist",
                    "Album",
                )
                .unwrap();
        }
        let source = builder.finish(PageStamp {
            query_generation: 19,
            db_generation: 1,
        });
        let model = Rc::new(SongModel::new());
        model.replace(&source).unwrap();
        let adapter = Rc::new(SongListModel(model.clone()));
        assert_eq!(
            adapter.row_data(127).unwrap().text.as_str().as_ptr(),
            model
                .row_data(127)
                .unwrap()
                .accessible_name
                .as_str()
                .as_ptr()
        );
        let admitted = Rc::new(RefCell::new(Vec::new()));
        let observed = admitted.clone();
        let checked = model.clone();
        view.on_choose_row(move |index| {
            if let Some(Command::Select {
                track,
                query_generation,
            }) = selection_command(&checked, 19, index)
            {
                observed.borrow_mut().push((index, track, query_generation));
            }
        });
        view.set_rows(ModelRc::from(adapter));
        view.set_ready(true);
        view.window()
            .set_size(slint::LogicalSize::new(1080.0, 720.0));
        view.show().unwrap();
        view.invoke_focus_songs();
        assert!(view.get_song_list_focused());
        assert_eq!(view.get_selected_index(), 0);
        for index in 1..MAX_PAGE_ROWS {
            key(&view, slint::platform::Key::DownArrow);
            assert_eq!(view.get_selected_index(), index as i32);
        }
        assert_eq!(admitted.borrow().len(), MAX_PAGE_ROWS);
        assert_eq!(
            admitted.borrow()[127],
            (127, TrackId::new(i64::MAX).unwrap(), 19)
        );
        assert!(view.get_song_scroll_y() < 0.0);
        assert!(view.get_song_visible_height() > 0.0);
        key(&view, slint::platform::Key::UpArrow);
        assert_eq!(view.get_selected_index(), 126);
        key(&view, slint::platform::Key::Home);
        assert_eq!(view.get_selected_index(), 0);
        assert_eq!(view.get_song_scroll_y(), 0.0);
        key(&view, slint::platform::Key::PageDown);
        assert!(view.get_selected_index() > 0 && view.get_selected_index() < 127);
        key(&view, slint::platform::Key::PageUp);
        assert_eq!(view.get_selected_index(), 0);
        key(&view, slint::platform::Key::End);
        assert_eq!(view.get_selected_index(), 127);
        assert!(view.get_song_scroll_y() < 0.0);
        key(&view, slint::platform::Key::Tab);
        assert!(!view.get_song_list_focused());
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        key(&view, slint::platform::Key::Tab);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
        assert!(view.get_song_list_focused());
        assert!(selection_command(&model, 18, 127).is_none());
        assert!(selection_command(&model, 19, -1).is_none());
        assert!(selection_command(&model, 19, 128).is_none());
        model.clear();
        assert!(selection_command(&model, 19, 127).is_none());
        assert_eq!(view.get_rows().row_count(), 0);
        view.hide().unwrap();
    }
    /// Inspect rendered focus edges and title ink, rather than treating a
    /// negative scroll estimate or an offscreen flag as row containment.
    pub(super) fn assert_rendered_song_contained(view: &MainWindow) {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        slint::platform::update_timers_and_animations();
        let image = view.window().take_snapshot().unwrap();
        let scale = view.window().scale_factor();
        let left = (view.get_song_viewport_x() * scale).round() as usize;
        let top = (view.get_song_viewport_y() * scale).round() as usize;
        let bottom = ((view.get_song_viewport_y() + view.get_song_visible_height()) * scale).round()
            as usize;
        let width = image.width() as usize;
        let pixels = image.as_slice();
        let dark = |x: usize, y: usize| {
            let pixel = pixels[y * width + x];
            pixel.r > 150 && pixel.g > 150 && pixel.b > 150
        };
        let edge_ink = |x: usize, y: usize| {
            let pixel = pixels[y * width + x];
            // Font-derived rows can put a one-pixel edge at a half-pixel.
            // Accept its antialiasing, but exclude light row/background fills.
            pixel.b > 140 && pixel.g > 100 && i16::from(pixel.b) - i16::from(pixel.r) > 40
        };
        // At x=12px, the custom row has focus-edge ink but no title,
        // selector or scrollbar ink. Require BOTH horizontal focus edges.
        let edge_x = left + (12.0 * scale).round() as usize;
        let mut edges = Vec::new();
        for y in top..bottom {
            if edge_ink(edge_x, y) && (y == top || !edge_ink(edge_x, y - 1)) {
                edges.push(y);
            }
        }

        assert_eq!(
            edges.len(),
            2,
            "selected={} viewport={top}..{bottom} edges={edges:?} scroll={}",
            view.get_selected_index(),
            view.get_song_scroll_y()
        );
        let row_top = edges[0];
        let mut row_bottom = edges[1] + 1;
        // Measure the rendered edge's actual extent: the custom border is
        // two logical pixels; cyan edges are distinct from dark fills.
        while row_bottom < image.height() as usize && edge_ink(edge_x, row_bottom) {
            row_bottom += 1;
        }
        let expected_height = view.get_song_row_height() * scale;
        assert!(
            ((row_bottom - row_top) as f32 - expected_height).abs() <= 2.0,
            "focus row height {} vs {expected_height}",
            row_bottom - row_top
        );
        assert!(
            row_top + 1 >= top && row_bottom <= bottom + 1,
            "focus row {row_top}..{row_bottom} outside {top}..{bottom}"
        );
        let title_left = left + (20.0 * scale).round() as usize;
        let title_right = (left + (300.0 * scale).round() as usize).min(width);
        let inset = (5.0 * scale).round() as usize;
        let title_ink = (row_top + inset..row_bottom - inset)
            .flat_map(|y| (title_left..title_right).map(move |x| (x, y)))
            .filter(|(x, y)| dark(*x, *y))
            .count();
        assert!(
            title_ink > 10,
            "selected row title has no visible interior ink"
        );
        println!(
            "geometry selected={} viewport={top}..{bottom} focus={row_top}..{row_bottom} title_ink={title_ink}",
            view.get_selected_index()
        );
    }
    #[test]
    fn abrupt_song_jumps_render_full_focus_and_title_at_representative_sizes() {
        let view = isolated_component();
        configure_window_palette(&view);
        let budget = PageBudget::new();
        let mut builder = budget.reserve().unwrap();
        for index in 0..MAX_PAGE_ROWS {
            builder
                .push_projection(
                    TrackId::new(index as i64 + 1).unwrap(),
                    &format!("QA song {index:04}"),
                    "",
                    "",
                )
                .unwrap();
        }
        let source = builder.finish(PageStamp {
            query_generation: 20,
            db_generation: 1,
        });
        let model = Rc::new(SongModel::new());
        model.replace(&source).unwrap();
        view.set_rows(ModelRc::from(Rc::new(SongListModel(model))));
        view.set_ready(true);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: 1.25,
            });
        view.show().unwrap();
        for (width, height) in [
            (640.0, 480.0),
            (1000.0, 700.0),
            (1080.0, 720.0),
            (860.0, 620.0),
            (1280.0, 820.0),
        ] {
            view.set_wide_window(width >= 760.0);
            view.window()
                .set_size(slint::LogicalSize::new(width, height));
            view.invoke_focus_songs();
            for jump in [
                slint::platform::Key::Home,
                slint::platform::Key::End,
                slint::platform::Key::Home,
                slint::platform::Key::PageDown,
                slint::platform::Key::PageDown,
                slint::platform::Key::PageUp,
                slint::platform::Key::End,
                slint::platform::Key::Home,
            ] {
                key(&view, jump);
                assert_rendered_song_contained(&view);
            }
            key(&view, slint::platform::Key::End);
            assert_rendered_song_contained(&view);
            view.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(
                        view.get_song_viewport_x() + 60.0,
                        view.get_song_viewport_y() + 30.0,
                    ),
                    delta_x: 0.0,
                    delta_y: 100_000.0,
                });
            let _ = view.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
            assert_eq!(view.get_selected_index(), 127);
            assert_eq!(view.get_song_scroll_y(), 0.0);
            key(&view, slint::platform::Key::End); // same selection after pointer scroll-away
            assert_rendered_song_contained(&view);
            // Latest normal navigation wins even before layout realizes a row.
            key(&view, slint::platform::Key::Home);
            key(&view, slint::platform::Key::End);
            key(&view, slint::platform::Key::Home);
            assert_rendered_song_contained(&view);
            key(&view, slint::platform::Key::End);
            assert_rendered_song_contained(&view);
            // Standard Ctrl navigation moves focus only; the wrapper must not
            // pull the viewport back to the old selected row.
            view.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                    text: slint::platform::Key::Control.into(),
                });
            key(&view, slint::platform::Key::Home);
            view.window()
                .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                    text: slint::platform::Key::Control.into(),
                });
            let _ = view.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
            assert_eq!(view.get_selected_index(), 127);
            assert_eq!(view.get_song_scroll_y(), 0.0);
            key(&view, slint::platform::Key::End);
            assert_rendered_song_contained(&view);
        }
        view.hide().unwrap();
    }
    #[test]
    fn finished_shutdown_failure_stays_visible_and_distinct_from_operational_errors() {
        let view = isolated_component();
        view.set_closing(true);
        assert!(!present_close_outcome(
            &view,
            false,
            Some("settings save denied")
        ));
        assert!(!view.get_shutdown_failed());
        assert!(!present_close_outcome(
            &view,
            true,
            Some("settings save denied")
        ));
        assert!(view.get_shutdown_failed());
        assert!(view.get_error_message().contains("settings save denied"));
        assert!(view.get_error_message().contains("Acknowledge and exit"));
        assert!(view.get_error_message().contains("close this window again"));
        assert!(view.get_status().contains("acknowledgment required"));
    }
    #[test]
    fn ordinary_operational_error_does_not_require_shutdown_acknowledgment() {
        let view = isolated_component();
        view.set_closing(true);
        view.set_notification_error("Unsupported output format".into());
        assert!(present_close_outcome(&view, true, None));
        assert!(!view.get_shutdown_failed());
    }
    #[test]
    fn exclusive_choices_are_bounded_explicit_and_requested_labels_distinguish_container() {
        use kouphonic::settings::audio::{AudioMode, OutputEncoding};
        let view = isolated_component();
        view.set_ready(true);
        assert!(!view.get_exclusive_format_enabled());
        view.set_exclusive(true);
        assert!(view.get_exclusive_format_enabled());
        for (index, choice) in EXCLUSIVE_CHOICES.into_iter().enumerate() {
            assert_eq!(exclusive_format_index(choice), index as i32);
            assert_eq!(exclusive_format_choice(index as i32), Some(choice));
        }
        for encoding in OutputEncoding::CHOICES {
            let mut snapshot = ApplicationSnapshot::default();
            saved_audio(&mut snapshot, AudioMode::Exclusive, encoding);
            let text = requested_output_text(&snapshot);
            assert!(
                text.contains(&format!("{encoding:?} encoding"))
                    && text.contains("Exclusive")
                    && !text.contains("Shared")
            );
            saved_audio(&mut snapshot, AudioMode::Shared, encoding);
            assert!(
                requested_output_text(&snapshot)
                    .starts_with("Saved preferences revision 3: Shared")
            );
        }
        assert!(exclusive_format_choice(-1).is_none());
        assert!(exclusive_format_choice(5).is_none());
        let mut snapshot = ApplicationSnapshot {
            requested_mode: OutputMode::Exclusive,
            exclusive_format: ExclusiveFormat::Pcm24In32,
            requested_format: Some(kouphonic::playback::device::NativeFormat {
                rate: 44100,
                channels: 2,
                container_bits: 32,
                valid_bits: 24,
                channel_mask: 3,
                float: false,
            }),
            ..Default::default()
        };
        saved_audio(
            &mut snapshot,
            AudioMode::Exclusive,
            OutputEncoding::Pcm24In32,
        );
        assert!(requested_output_text(&snapshot).contains("Pcm24In32 encoding"));
        view.set_closing(true);
        assert!(!view.get_exclusive_format_enabled());
    }
    #[test]
    fn actual_output_layout_mask_distinguishes_side_back_and_preserves_release() {
        let mut snapshot = projection_snapshot(DeviceState::Playing);
        let p = snapshot.playback.as_mut().unwrap();
        p.output_stop_acknowledged = false;
        p.output = Some(Arc::new(kouphonic::playback::device::OutputInfo {
            requested_mode: OutputMode::Shared,
            actual_mode: OutputMode::Shared,
            endpoint_id: "synthetic".into(),
            endpoint_policy: kouphonic::playback::device::EndpointPolicy::Default,
            format: kouphonic::playback::conversion::AudioFormat::float32(48000, 6, 1551),
            buffer_frames: 128,
            period_frames: 48,
        }));
        let side = actual_output_text(p);
        assert!(side.contains("output mask 0x60F · FL/FR/FC/LFE/SL/SR"));
        Arc::make_mut(p.output.as_mut().unwrap())
            .format
            .channel_mask = 63;
        let back = actual_output_text(p);
        assert!(back.contains("output mask 0x3F · FL/FR/FC/LFE/BL/BR"));
        assert_ne!(side, back);
        p.state = DeviceState::Paused;
        p.output_stop_acknowledged = true;
        assert_eq!(actual_output_text(p), "Actual output: device released");
        p.state = DeviceState::Opening;
        assert_eq!(
            actual_output_text(p),
            "Actual output: opening; negotiation pending"
        );
    }
}

#[cfg(test)]
#[path = "ui_parity_tests.rs"]
mod parity_tests;

#[cfg(test)]
#[path = "ui_intent_tests.rs"]
mod intent_tests;

#[cfg(test)]
#[path = "ui_workspace_tests.rs"]
mod workspace_tests;

#[cfg(test)]
#[path = "ui_focus_tests.rs"]
mod focus_tests;

#[cfg(test)]
#[path = "ui_format_tests.rs"]
mod format_tests;

// GPL-3.0-only. Independent visible-output expectations, no desktop/device use.
#[cfg(test)]
mod independent_projection {
    use super::*;
    use kouphonic::import::ImportStatus;
    use kouphonic::playback::conversion::AudioFormat;
    use kouphonic::playback::device::{EndpointPolicy, OutputInfo};
    fn snapshot() -> ApplicationSnapshot {
        ApplicationSnapshot {
            state: ApplicationState::Ready,
            playing: Some(TrackId::new(1).unwrap()),
            sample_rate: 48000,
            duration_frames: Some(480000),
            playback: Some(DeviceSnapshot {
                generation: 1,
                source_session: 1,
                duration_frames: Some(480000),
                source_sample_rate: 48000,
                device_generation: 1,
                state: DeviceState::Stopped,
                position_frames: 0,
                played_position_frames: 0,
                requested_position_frames: None,
                preparation: None,
                seek_available: true,
                clock_available: true,
                output_stop_acknowledged: true,
                worker_completed: false,
                failure: None,
                teardown_failure: None,
                output: None,
                silent_frames: 0,
                starvation_frames: 0,
                padding_frames: 0,
                submitted_content_frames: 0,
            }),
            ..Default::default()
        }
    }
    fn project(view: &MainWindow, s: &ApplicationSnapshot, cache: &mut LabelProjection) {
        present_stable_labels(view, s, cache);
        present_time_cached(view, s, cache);
    }
    #[test]
    fn import_initialization_reset_cancellation_and_same_value_transitions_publish_once() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        view.set_import_label("Initial feedback".into());
        project(&view, &s, &mut cache);
        assert_eq!(view.get_import_label(), "Initial feedback");
        s.import.request_id = 1;
        s.import.status = ImportStatus::Completed;
        s.import.retired = true;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Completed: 0 discovered · 0 committed · 0 errors"
        );
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for _ in 0..1000 {
            project(&view, &s, &mut cache);
        }
        assert_eq!(PROJECTION_WORK.with(Cell::get), (0, 0));
        s.import.request_id = 0;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Completed: 0 discovered · 0 committed · 0 errors"
        );
        assert!(cache.import.is_none());
        s.import.request_id = 2;
        s.import.status = ImportStatus::Cancelled;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Cancelled: 0 discovered · 0 committed · 0 errors"
        );
        assert!(!view.get_import_active());
        // All three successful routes write the same property feedback;
        // publication detects its replacement without path-specific wiring.
        for _route in ["file", "folder", "pasted path"] {
            view.set_import_label(
                "Import request accepted. Waiting for the library worker…".into(),
            );
            project(&view, &s, &mut cache);
            assert_eq!(
                view.get_import_label(),
                "Import Cancelled: 0 discovered · 0 committed · 0 errors"
            );
        }
    }
    #[test]
    fn new_import_same_completion_summary_must_retire_callback_waiting_label() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        s.import.request_id = 11;
        s.import.status = ImportStatus::Completed;
        s.import.retired = true;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Completed: 0 discovered · 0 committed · 0 errors"
        );
        // This assignment is the exact successful Import callback feedback.
        view.set_import_label("Import request accepted. Waiting for the library worker…".into());
        // Two empty generated-folder scans can complete between 100 ms polls.
        // Only request ID changes; the independently expected terminal label is known.
        s.import.request_id = 12;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Completed: 0 discovered · 0 committed · 0 errors"
        );
        assert!(!view.get_import_active());
    }
    #[test]
    fn failed_import_admission_must_not_retain_callback_waiting_label() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        s.import.request_id = 11;
        s.import.status = ImportStatus::Completed;
        s.import.retired = true;
        project(&view, &s, &mut cache);
        view.set_import_label("Import request accepted. Waiting for the library worker…".into());
        // Application accepted the command; LibraryWorker rejects starting it.
        // The previous import progress is retained; error publication is separate.
        s.error = Some("Generated owner import rejection".into());
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_import_label(),
            "Import Completed: 0 discovered · 0 committed · 0 errors"
        );
    }
    #[test]
    fn displayed_time_follows_rate_and_unknown_known_changes_without_frame_changes() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        s.playback.as_mut().unwrap().played_position_frames = 96000;
        // Publish the effective position alongside its consumed history.
        s.playback.as_mut().unwrap().position_frames = 96000;
        project(&view, &s, &mut cache);
        assert_eq!(view.get_time_label(), "0:02 / 0:10");
        s.sample_rate = 24000;
        project(&view, &s, &mut cache);
        assert_eq!(view.get_time_label(), "0:04 / 0:20");
        assert_eq!(view.get_position(), 4.0);
        s.sample_rate = 0;
        project(&view, &s, &mut cache);
        assert_eq!(view.get_time_label(), "0:00 / duration unknown");
        assert!(!view.get_can_seek());
        s.sample_rate = 48000;
        s.duration_frames = Some(0);
        project(&view, &s, &mut cache);
        assert_eq!(view.get_time_label(), "0:02 / 0:00");
        s.duration_frames = Some(48000 * 3661);
        project(&view, &s, &mut cache);
        assert_eq!(view.get_duration_label(), "61:01");
    }
    #[test]
    fn actual_output_and_requested_encoding_transitions_are_complete() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        project(&view, &s, &mut cache);
        s.requested_mode = OutputMode::Exclusive;
        s.exclusive_format = ExclusiveFormat::Pcm24In32;
        tests::saved_audio(
            &mut s,
            kouphonic::settings::audio::AudioMode::Exclusive,
            kouphonic::settings::audio::OutputEncoding::Pcm24In32,
        );
        s.requested_format = Some(kouphonic::playback::device::NativeFormat {
            rate: 96000,
            channels: 2,
            container_bits: 32,
            valid_bits: 24,
            channel_mask: 3,
            float: false,
        });
        let p = s.playback.as_mut().unwrap();
        p.state = DeviceState::Opening;
        p.output_stop_acknowledged = false;
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_output_label(),
            "Actual output: opening; negotiation pending"
        );
        assert_eq!(
            view.get_request_label(),
            "Saved preferences revision 2: Exclusive · ForceF64 Off (adaptive) · Include LFE in downmix Off · Exclusive filters: SourceFollow rate (48000 Hz fixed value), Pcm24In32 encoding"
        );
        let p = s.playback.as_mut().unwrap();
        p.state = DeviceState::Playing;
        p.output = Some(Arc::new(OutputInfo {
            requested_mode: OutputMode::Exclusive,
            actual_mode: OutputMode::Shared,
            endpoint_id: "generated-only".into(),
            endpoint_policy: EndpointPolicy::Default,
            format: AudioFormat::float32(44100, 2, 3),
            buffer_frames: 256,
            period_frames: 441,
        }));
        project(&view, &s, &mut cache);
        assert_eq!(
            view.get_output_label(),
            "Actual: Shared · 44100 Hz · 2 ch · output mask 0x3 · FL/FR · 32 valid bits / 32-bit float"
        );
        Arc::make_mut(s.playback.as_mut().unwrap().output.as_mut().unwrap())
            .format
            .sample_rate = 96000;
        project(&view, &s, &mut cache);
        assert!(view.get_output_label().contains("96000 Hz"));
        s.playback.as_mut().unwrap().output_stop_acknowledged = true;
        s.playback.as_mut().unwrap().state = DeviceState::Stopped;
        project(&view, &s, &mut cache);
        assert_eq!(view.get_output_label(), "Actual output: device released");
        s.playback = None;
        project(&view, &s, &mut cache);
        assert_eq!(view.get_output_label(), "Actual output: device released");
        assert_eq!(view.get_status(), "Ready");
    }
    #[test]
    fn same_text_new_arc_and_selected_page_replacement_preserve_current_projection() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        s.playing_title = "Unicode 音 title".into();
        s.playing_artist = "Unicode 音 artist".into();
        project(&view, &s, &mut cache);
        s.playing_title = String::from("Unicode 音 title").into();
        s.playing_artist = String::from("Unicode 音 artist").into();
        project(&view, &s, &mut cache);
        assert_eq!(view.get_playing_label(), "Unicode 音 title");
        s.playing_artist = "Changed artist".into();
        project(&view, &s, &mut cache);
        assert_eq!(view.get_playing_detail(), "Changed artist");
        let model = ContinuousModel::new();
        let budget = kouphonic::page::PageBudget::new();
        let stamp = PageStamp {
            query_generation: 1,
            db_generation: 1,
        };
        s.selected = Some(TrackId::new(1).unwrap());
        for title in ["first title", "updated title"] {
            let mut b = budget.reserve().unwrap();
            b.push_projection(TrackId::new(1).unwrap(), title, "", "")
                .unwrap();
            let page = b.finish(stamp);
            model.pages.borrow_mut().clear();
            model
                .update(1, stamp, std::slice::from_ref(&page), [0, 128])
                .unwrap();
            present_selection_labels(&view, &s, &model, &mut cache);
            assert_eq!(view.get_selected_label(), title);
            drop(page);
            assert_eq!(budget.metrics().used_slots, 0);
        }
    }
    #[test]
    fn closing_batch_repeated_requests_preserve_projected_progress_and_failure() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        s.state = ApplicationState::Closing;
        s.playback = None;
        present_close_request(&view, "Closing — waiting for owned workers…");
        assert!(view.get_closing());
        assert_eq!(view.get_status(), "Closing — waiting for owned workers…");
        present_closing_progress(&view, &s, &mut cache);
        let projected = view.get_status();
        assert_eq!(projected, "Closing — waiting for storage owners…");
        for status in [
            "Closing — waiting for owned workers…",
            "Closing — stopping output and waiting for storage owners…",
        ] {
            present_close_request(&view, status);
            present_closing_progress(&view, &s, &mut cache);
            assert_eq!(view.get_status(), projected);
            assert_eq!(
                view.get_status().as_str().as_ptr(),
                projected.as_str().as_ptr()
            );
        }
        // Repeated requests must also preserve terminal acknowledgment copy.
        assert!(!present_close_outcome(
            &view,
            true,
            Some("Generated save failure")
        ));
        let failed = view.get_status();
        let error = view.get_error_message();
        present_close_request(&view, "Closing — waiting for owned workers…");
        assert_eq!(view.get_status(), failed);
        assert_eq!(view.get_error_message(), error);
        assert!(view.get_shutdown_failed());
    }

    #[test]
    fn closing_cache_does_not_hide_late_errors_or_output_ack_transitions() {
        let view = tests::isolated_component();
        let mut cache = LabelProjection::default();
        let mut s = snapshot();
        project(&view, &s, &mut cache);
        s.state = ApplicationState::Closing;
        s.playback.as_mut().unwrap().output_stop_acknowledged = false;
        present_closing_progress(&view, &s, &mut cache);
        assert_eq!(
            view.get_status(),
            "Closing — stopping output and waiting for owned workers…"
        );
        s.error = Some("Late generated cleanup failure".into());
        present_closing_progress(&view, &s, &mut cache);
        assert_eq!(view.get_error_message(), "Late generated cleanup failure");
        s.playback.as_mut().unwrap().output_stop_acknowledged = true;
        present_closing_progress(&view, &s, &mut cache);
        assert_eq!(
            view.get_status(),
            "Closing — output released; waiting for owned workers…"
        );
        s.playback = None;
        present_closing_progress(&view, &s, &mut cache);
        assert_eq!(view.get_status(), "Closing — waiting for storage owners…");
        view.set_closing(true);
        assert!(!present_close_outcome(&view, false, Some("late failure")));
        assert!(!present_close_outcome(&view, true, Some("late failure")));
        assert!(view.get_shutdown_failed());
        assert!(view.get_error_message().contains("Acknowledge and exit"));
    }
}

#[path = "ui_sources.rs"]
mod sources;

#[path = "ui_audio_settings.rs"]
mod audio_ui;
#[path = "ui_metadata.rs"]
pub(crate) mod metadata_ui;
#[cfg(test)]
#[path = "../dev/tests/settings_ux.rs"]
mod settings_ux_tests;

#[cfg(test)]
#[path = "../dev/tests/eq_editor_binding.rs"]
mod eq_binding_tests;
#[cfg(test)]
#[path = "../dev/tests/eq_editor_component.rs"]
mod eq_component_tests;
#[cfg(test)]
#[path = "../dev/tests/eq_graph_binding.rs"]
mod eq_graph_binding_tests;

#[cfg(test)]
pub(crate) fn with_eq_projection_integration(
    app: Rc<Application>,
    legacy_projection: bool,
    run: impl FnOnce(
        &MainWindow,
        &dyn Fn(&ApplicationSnapshot),
        &dyn Fn(),
        &dyn Fn() -> (eq_graph::Counters, u64, u64),
    ),
) {
    let view = tests::isolated_component();
    let coordinator = if legacy_projection {
        eq_coordinator::attach_legacy_projection(&view, app)
    } else {
        eq_coordinator::Coordinator::attach(&view, app)
    };
    let binding = coordinator.graph_binding();
    run(
        &view,
        &|snapshot| coordinator.present(snapshot),
        &|| binding.finish_graph_test(),
        &|| binding.graph_counters(),
    );
}

#[cfg(test)]
#[path = "../dev/tests/ui_publication.rs"]
mod publication_tests;

#[cfg(test)]
library_fixture_tests! {
    #[path = "../dev/tests/collection_ui_polish_root.rs"]
    mod collection_ui_polish_tests;
}

#[cfg(test)]
pub(crate) fn with_lyric_projection_integration(
    app: Rc<Application>,
    run: impl FnOnce(&MainWindow, &dyn Fn(&ApplicationSnapshot), &dyn Fn() -> bool),
) {
    let view = tests::isolated_component();
    let binding = lyrics_binding::Binding::register(&view, &app);
    run(&view, &|snapshot| binding.present(&view, snapshot), &|| {
        binding.timer_running()
    });
    binding.close();
}

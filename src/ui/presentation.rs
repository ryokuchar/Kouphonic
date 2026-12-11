//! Snapshot-to-view projection and bounded semantic memoization keys.
#[cfg(test)]
use super::PROJECTION_WORK;
use super::{ContinuousModel, MainWindow, audio_ui};
use kouphonic::{
    application::{ApplicationSnapshot, ApplicationState, ExclusiveFormat},
    playback::device::{DeviceSnapshot, DeviceState, OutputMode},
};
use slint::{Model, SharedString};
use std::sync::Arc;

// Fixed label keys only: no retained snapshots, pages, output endpoint strings,
// queues or additional timers. Time position still follows every owner poll.
#[derive(Default)]
pub(super) struct LabelProjection {
    pub(super) status: Option<StatusKey>,
    pub(super) output: Option<OutputKey>,
    pub(super) request: Option<RequestKey>,
    pub(super) playing: Option<(Arc<str>, Arc<str>)>,
    pub(super) import: Option<(ImportKey, SharedString)>,
    pub(super) count: Option<u64>,
    pub(super) selected: Option<SelectionLabel>,
    pub(super) elapsed: Option<u64>,
    pub(super) duration: Option<Option<u64>>,
}
#[derive(PartialEq)]
pub(super) enum SelectionLabel {
    None,
    Missing,
    Title(SharedString),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StatusKey {
    LibraryFailed,
    Application(ApplicationState),
    Playback(DeviceState, Option<u64>),
    Preparing(PreparationLabel),
    Closing(Option<bool>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PreparationLabel {
    pub(super) target_seconds: u64,
    pub(super) phase: kouphonic::playback::device::PreparationPhase,
    pub(super) progress: Option<(u64, u64, u64, u64)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputKey {
    Opening,
    Active {
        preparing: bool,
        mode: OutputMode,
        format: kouphonic::playback::conversion::AudioFormat,
    },
    Waiting,
    Released,
    Releasing,
}
pub(super) type RequestKey = kouphonic::settings::audio::AudioSettings;
#[derive(PartialEq, Eq)]
pub(super) struct ImportKey {
    request: u64,
    status: kouphonic::import::ImportStatus,
    reason: kouphonic::metadata::technical::ProbeStopReason,
    retired: bool,
    discovered: u64,
    committed: u64,
    errors: u64,
}
/// A fixed owner phase/cause, never a private path or provider error string.
pub(super) fn import_probe_text(
    p: kouphonic::import::ImportProgress,
    refresh: bool,
) -> Option<&'static str> {
    use kouphonic::{import::ImportStatus as S, metadata::technical::ProbeStopReason as R};
    Some(match (p.status, p.probe_stop_reason, refresh) {
        (S::WaitingForPlayback, _, false) => "Import waiting for decoder availability…",
        (S::WaitingForPlayback, _, true) => "Metadata reread waiting for decoder availability…",
        (S::RetiringProbe, R::AvailabilityExpired, _) => {
            "Decoder wait expired; waiting for the original request to retire…"
        }
        (S::RetiringProbe, R::DeliveryUnavailable, _) => {
            "The decoder owner did not service the request; waiting for the original request to retire…"
        }
        (S::RetiringProbe, R::UserCancel, _) => {
            "Cancellation requested; waiting for the original request to retire…"
        }
        (S::RetiringProbe, R::EngineClosing, _) => {
            "Closing; waiting for the original decoder request to retire…"
        }
        (S::Deferred, R::AvailabilityExpired, false) => {
            "Import deferred: decoder availability wait expired. Committed files were kept. Retry when playback is idle."
        }
        (S::Deferred, R::AvailabilityExpired, true) => {
            "Metadata reread deferred: decoder availability wait expired. Last-good metadata was kept. Retry when playback is idle."
        }
        (S::Deferred, R::DeliveryUnavailable, false) => {
            "Import deferred: the decoder owner did not service the request. Committed files were kept. Retry when the player is responsive."
        }
        (S::Deferred, R::DeliveryUnavailable, true) => {
            "Metadata reread deferred: the decoder owner did not service the request. Last-good metadata was kept. Retry when the player is responsive."
        }
        (S::Cancelled, R::EngineClosing, false) => {
            "Import cancelled because the decoder owner is closing."
        }
        (S::Cancelled, R::EngineClosing, true) => {
            "Metadata reread cancelled because the decoder owner is closing."
        }
        _ => return None,
    })
}
pub(super) fn changed<T: PartialEq>(previous: &mut Option<T>, next: T) -> bool {
    if previous.as_ref() == Some(&next) {
        false
    } else {
        *previous = Some(next);
        true
    }
}
pub(super) fn present_status(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    labels: &mut LabelProjection,
) {
    let key = if snapshot.library_failure.is_some() {
        StatusKey::LibraryFailed
    } else if let Some(p) = &snapshot.playback {
        // Only text inputs belong in this key. Frame-accurate position and
        // request/retirement authority continue through their own projections.
        let seconds =
            |frame| display_seconds(frame as f64 / f64::from(p.source_sample_rate.max(1)));
        if let Some(preparing) = p.preparation {
            StatusKey::Preparing(PreparationLabel {
                target_seconds: seconds(preparing.target_frame),
                phase: preparing.phase,
                progress: preparing.prefix.map(|prefix| {
                    (
                        prefix.verified_prefix_bytes,
                        prefix.audio_bytes,
                        preparing.io.preparation.completed_bytes,
                        preparing.io.retraversal.completed_bytes,
                    )
                }),
            })
        } else {
            StatusKey::Playback(
                p.state,
                p.requested_position_frames
                    .filter(|_| snapshot.settled_paused_position().is_none())
                    .map(seconds),
            )
        }
    } else {
        StatusKey::Application(snapshot.state)
    };
    if !changed(&mut labels.status, key) {
        return;
    }
    let text = match key {
        StatusKey::LibraryFailed => "Library unavailable — close and restart Kouphonic".into(),
        StatusKey::Application(state) => format!("{state:?}"),
        StatusKey::Playback(state, requested) => requested.map_or_else(
            || format!("{state:?}"),
            |target| format!("Seeking to {}: {state:?}", time_text_seconds(target)),
        ),
        StatusKey::Preparing(preparing) => {
            let target = time_text_seconds(preparing.target_seconds);
            preparing.progress.map_or_else(|| format!("Seeking to {target}: {:?}", preparing.phase),
                |progress| format!("Seeking to {target}: {:?}; {} / {} encoded bytes verified; {} new, {} revisited bytes read",
                    preparing.phase, progress.0, progress.1, progress.2, progress.3))
        }
        StatusKey::Closing(_) => unreachable!("Closing is projected by the close path"),
    };
    projection_work!(true);
    view.set_status(text.into());
}
pub(super) fn present_output_label(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    labels: &mut LabelProjection,
) {
    let key = output_key(snapshot.playback.as_ref());
    if changed(&mut labels.output, key) {
        projection_work!(false);
        view.set_output_label(output_text(key).into());
    }
}
pub(super) fn present_stable_labels(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    labels: &mut LabelProjection,
) {
    present_status(view, snapshot, labels);
    present_output_label(view, snapshot, labels);
    if changed(&mut labels.request, snapshot.audio.session.saved()) {
        projection_work!(false);
        view.set_request_label(requested_output_text(snapshot).into());
    }
    if changed(
        &mut labels.playing,
        (
            snapshot.playing_title.clone(),
            snapshot.playing_artist.clone(),
        ),
    ) {
        projection_work!(false);
        view.set_playing_label(snapshot.playing_title.as_ref().into());
        view.set_playing_detail(snapshot.playing_artist.as_ref().into());
    }
    let import = snapshot.import;
    view.set_import_active(import.request_id != 0 && !import.metadata_refresh && !import.retired);
    // Callback feedback can replace the property between polls. Cache both the
    // displayed inputs and the last published value so that feedback never
    // masquerades as an unchanged owner projection (including start rejection).
    if import.metadata_refresh {
        view.set_import_label("Metadata reread status and cancellation are in Settings.".into());
        labels.import = None;
    } else if import.request_id == 0 {
        labels.import = None; // Retain the visible summary, invalidate ownership.
    } else {
        let key = ImportKey {
            request: import.request_id,
            status: import.status,
            reason: import.probe_stop_reason,
            retired: import.retired,
            discovered: import.discovered,
            committed: import.committed,
            errors: import.errors,
        };
        if !labels
            .import
            .as_ref()
            .is_some_and(|(old, text)| *old == key && *text == view.get_import_label())
        {
            projection_work!(false);
            let phase = import_probe_text(import, false)
                .map_or_else(|| format!("Import {:?}:", import.status), str::to_owned);
            let text: SharedString = format!(
                "{phase} {} discovered · {} committed · {} errors{}",
                import.discovered,
                import.committed,
                import.errors,
                if import.finished() && !import.retired {
                    "; waiting for actual retirement"
                } else {
                    ""
                }
            )
            .into();
            view.set_import_label(text.clone());
            labels.import = Some((key, text));
        }
    }
}
pub(super) fn present_selection_labels(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    model: &ContinuousModel,
    labels: &mut LabelProjection,
) {
    if changed(&mut labels.count, snapshot.count) {
        projection_work!(false);
        view.set_page_label(format!("{} songs", snapshot.count).into());
    }
    // Cached row text is already a SharedString. Page admission/eviction may
    // change this title even when selected ID/count/stamp stay unchanged.
    let title = snapshot.selected.map_or(SelectionLabel::None, |id| {
        usize::try_from(model.index(Some(id)))
            .ok()
            .and_then(|index| model.row_data(index))
            .map_or(SelectionLabel::Missing, |row| {
                SelectionLabel::Title(row.title)
            })
    });
    if labels.selected.as_ref() != Some(&title) {
        projection_work!(false);
        view.set_selected_label(match &title {
            SelectionLabel::None => "No song selected".into(),
            SelectionLabel::Missing => "".into(),
            SelectionLabel::Title(text) => text.clone(),
        });
        labels.selected = Some(title);
    }
}
#[cfg(test)]
pub(super) fn present_output_status(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    let labels = &mut LabelProjection::default();
    present_status(view, snapshot, labels);
    present_output_label(view, snapshot, labels);
}
#[cfg(test)]
pub(super) fn present_library_status(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    present_library_controls(view, snapshot);
    present_status(view, snapshot, &mut LabelProjection::default());
}
pub(super) fn present_library_controls(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    let ready = snapshot.state == ApplicationState::Ready;
    view.set_ready(ready);
    view.set_library_failed(snapshot.library_failure.is_some());
    view.set_page_failed(ready && snapshot.page_failures.iter().any(Option::is_some));
}

pub(super) fn display_seconds(seconds: f64) -> u64 {
    seconds.max(0.0).min(u32::MAX as f64) as u64
}
pub(super) fn time_text(seconds: f64) -> String {
    time_text_seconds(display_seconds(seconds))
}
fn time_text_seconds(seconds: u64) -> String {
    projection_work!(false);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
#[cfg(test)]
pub(super) fn actual_output_text(playback: &DeviceSnapshot) -> String {
    output_text(output_key(Some(playback)))
}
fn output_key(playback: Option<&DeviceSnapshot>) -> OutputKey {
    let Some(playback) = playback else {
        return OutputKey::Released;
    };
    let preparing = playback.state == DeviceState::Opening && playback.preparation.is_some();
    if playback.state == DeviceState::Opening && !preparing {
        return OutputKey::Opening;
    }
    if preparing || matches!(playback.state, DeviceState::Playing | DeviceState::Draining) {
        if let Some(output) = playback
            .output
            .as_ref()
            .filter(|_| !playback.output_stop_acknowledged)
        {
            return OutputKey::Active {
                preparing,
                mode: output.actual_mode,
                format: output.format,
            };
        }
        return OutputKey::Waiting;
    }
    if playback.output_stop_acknowledged {
        OutputKey::Released
    } else {
        OutputKey::Releasing
    }
}
fn output_text(key: OutputKey) -> String {
    match key {
        OutputKey::Opening => "Actual output: opening; negotiation pending".into(),
        OutputKey::Waiting => "Actual output: waiting for active output".into(),
        OutputKey::Released => "Actual output: device released".into(),
        OutputKey::Releasing => "Actual output: release pending".into(),
        OutputKey::Active {
            preparing,
            mode,
            format,
        } => format!(
            "{}: {:?} · {} Hz · {} ch · output mask 0x{:X} · {} · {} valid bits / {}-bit {}",
            if preparing {
                "Negotiated for preparation"
            } else {
                "Actual"
            },
            mode,
            format.sample_rate,
            format.channels,
            format.channel_mask,
            output_layout_text(format.channel_mask),
            format.valid_bits,
            format.container_bits,
            if format.encoding == kouphonic::playback::conversion::SampleEncoding::Float {
                "float"
            } else {
                "PCM"
            }
        ),
    }
}

pub(super) fn output_layout_text(mask: u64) -> String {
    use kouphonic::pcm::Layout;
    u32::try_from(mask)
        .ok()
        .and_then(|mask| Layout::from_mask(mask).ok())
        .map_or_else(
            || "Layout unavailable".into(),
            |layout| {
                layout
                    .speakers()
                    .iter()
                    .map(|speaker| format!("{speaker:?}").to_uppercase())
                    .collect::<Vec<_>>()
                    .join("/")
            },
        )
}

pub(super) const EXCLUSIVE_CHOICES: [ExclusiveFormat; 5] = [
    ExclusiveFormat::Float32,
    ExclusiveFormat::Pcm16,
    ExclusiveFormat::Pcm24,
    ExclusiveFormat::Pcm24In32,
    ExclusiveFormat::Pcm32,
];
pub(super) fn exclusive_format_index(format: ExclusiveFormat) -> i32 {
    EXCLUSIVE_CHOICES
        .iter()
        .position(|choice| *choice == format)
        .unwrap() as i32
}
pub(super) fn exclusive_format_choice(index: i32) -> Option<ExclusiveFormat> {
    usize::try_from(index)
        .ok()
        .and_then(|index| EXCLUSIVE_CHOICES.get(index).copied())
}
#[cfg(test)]
pub(super) fn present_time(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    present_time_cached(view, snapshot, &mut LabelProjection::default());
}
pub(super) fn present_time_cached(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    labels: &mut LabelProjection,
) {
    let duration = (snapshot.sample_rate != 0)
        .then_some(snapshot.duration_frames)
        .flatten()
        .map(|frames| frames as f64 / f64::from(snapshot.sample_rate));
    let position = snapshot.playback.as_ref().map_or(0.0, |playback| {
        if snapshot.sample_rate == 0 {
            0.0
        } else {
            // Atomic paused/stopped admission validates an effective position
            // before any new audio is consumed. Keep consumed history separate.
            snapshot
                .settled_paused_position()
                .unwrap_or_else(|| {
                    if playback.requested_position_frames.is_some()
                        && matches!(playback.state, DeviceState::Opening | DeviceState::StoppingIO)
                    {
                        playback.played_position_frames
                    } else {
                        playback.position_frames
                    }
                }) as f64
                / f64::from(snapshot.sample_rate)
        }
    });
    let elapsed_changed = changed(&mut labels.elapsed, display_seconds(position));
    let duration_changed = changed(&mut labels.duration, duration.map(display_seconds));
    if elapsed_changed {
        view.set_elapsed_label(time_text(position).into());
    }
    if duration_changed {
        view.set_duration_label(
            duration
                .map_or_else(|| "Duration unknown".to_owned(), time_text)
                .into(),
        );
    }
    view.set_duration(duration.unwrap_or(0.0) as f32);
    if !view.get_seek_editing() {
        let target = snapshot
            .playback
            .as_ref()
            .and_then(|p| p.requested_position_frames)
            .filter(|_| snapshot.sample_rate != 0)
            .map(|frames| frames as f64 / f64::from(snapshot.sample_rate));
        view.set_position(target.unwrap_or(position) as f32);
    }
    if elapsed_changed || duration_changed {
        projection_work!(false);
        view.set_time_label(
            format!(
                "{} / {}",
                view.get_elapsed_label(),
                if duration.is_some() {
                    view.get_duration_label()
                } else {
                    "duration unknown".into()
                }
            )
            .into(),
        );
    }
    let reason = if snapshot.playing.is_some() && duration.is_none() {
        "Seeking unavailable while duration is unknown."
    } else {
        ""
    };
    view.set_seek_reason(reason.into());
    view.set_can_seek(
        snapshot.state == ApplicationState::Ready
            && duration.is_some()
            && snapshot.playback.as_ref().is_some_and(|p| p.seek_available),
    );
    if !view.get_can_seek() {
        view.set_seek_editing(false);
    }
}

pub(super) fn requested_output_text(snapshot: &ApplicationSnapshot) -> String {
    let saved = snapshot.audio.session.saved();
    format!(
        "Saved preferences revision {}: {}",
        saved.revision,
        audio_ui::preferences_text(saved.config),
    )
}

#[cfg(test)]
mod import_recovery_tests {
    use super::*;
    use kouphonic::{import::ImportStatus as S, metadata::technical::ProbeStopReason as R};

    #[test]
    fn composed_import_recovery_import_publisher_phase_cause_identity_and_retirement() {
        let view = super::super::tests::isolated_component();
        let mut labels = LabelProjection::default();
        let mut snapshot = ApplicationSnapshot::default();
        snapshot.import.request_id = 41;
        snapshot.import.discovered = 7;
        snapshot.import.committed = 3;
        snapshot.import.errors = 1;
        let cases = [
            (
                S::WaitingForPlayback,
                R::None,
                "Import waiting for decoder availability",
            ),
            (S::Scanning, R::None, "Import Scanning:"),
            (
                S::RetiringProbe,
                R::AvailabilityExpired,
                "Decoder wait expired; waiting for the original request",
            ),
            (
                S::RetiringProbe,
                R::DeliveryUnavailable,
                "The decoder owner did not service the request; waiting",
            ),
            (
                S::RetiringProbe,
                R::UserCancel,
                "Cancellation requested; waiting for the original request",
            ),
            (
                S::RetiringProbe,
                R::EngineClosing,
                "Closing; waiting for the original decoder request",
            ),
            (
                S::Deferred,
                R::AvailabilityExpired,
                "Import deferred: decoder availability wait expired. Committed files were kept.",
            ),
            (
                S::Deferred,
                R::DeliveryUnavailable,
                "Import deferred: the decoder owner did not service the request. Committed files were kept.",
            ),
            (S::Cancelled, R::UserCancel, "Import Cancelled:"),
            (
                S::Cancelled,
                R::EngineClosing,
                "Import cancelled because the decoder owner is closing.",
            ),
            (S::Failed, R::None, "Import Failed:"),
            (S::Completed, R::None, "Import Completed:"),
        ];
        for (status, reason, expected) in cases {
            snapshot.import.status = status;
            snapshot.import.probe_stop_reason = reason;
            present_stable_labels(&view, &snapshot, &mut labels);
            let text = view.get_import_label();
            assert!(text.contains(expected), "{text}");
            assert!(text.contains("7 discovered · 3 committed · 1 errors"));
            assert!(
                view.get_import_active(),
                "Original request has not retired: {status:?}"
            );
            view.set_import_label(
                "Import request accepted. Waiting for the library worker…".into(),
            );
            present_stable_labels(&view, &snapshot, &mut labels);
            assert_eq!(
                view.get_import_label(),
                text,
                "Callback overwrite must be repaired"
            );
        }
        // A new owner request with equal displayed inputs is still a cache miss.
        snapshot.import.request_id = 42;
        present_stable_labels(&view, &snapshot, &mut labels);
        assert_eq!(labels.import.as_ref().unwrap().0.request, 42);
        snapshot.import.retired = true;
        present_stable_labels(&view, &snapshot, &mut labels);
        assert!(!view.get_import_active());
        assert!(
            !view
                .get_import_label()
                .contains("waiting for actual retirement")
        );
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for _ in 0..1000 {
            present_stable_labels(&view, &snapshot, &mut labels);
        }
        assert_eq!(PROJECTION_WORK.with(|work| work.get()), (0, 0));
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    use kouphonic::playback::{
        conversion::AudioFormat,
        decoder::DecoderIo,
        device::{DevicePreparation, EndpointPolicy, OutputInfo, PreparationPhase},
    };

    fn snapshot() -> ApplicationSnapshot {
        ApplicationSnapshot {
            state: ApplicationState::Ready,
            playback: Some(DeviceSnapshot {
                generation: 1,
                source_session: 1,
                duration_frames: None,
                source_sample_rate: 48000,
                device_generation: 1,
                state: DeviceState::Opening,
                position_frames: 0,
                played_position_frames: 0,
                requested_position_frames: Some(48000),
                preparation: None,
                seek_available: false,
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
        }
    }

    #[test]
    fn rapid_seek_frames_coalesce_without_hiding_second_or_rate_changes() {
        let view = super::super::tests::isolated_component();
        let mut labels = LabelProjection::default();
        let mut snapshot = snapshot();
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 0:01: Opening");
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for frame in 48001..49001 {
            snapshot
                .playback
                .as_mut()
                .unwrap()
                .requested_position_frames = Some(frame);
            present_status(&view, &snapshot, &mut labels);
        }
        let work = PROJECTION_WORK.with(|work| work.get());
        println!(
            "RAPID_SEEK 1000 observations: formatting={} status_publications={}",
            work.0, work.1
        );
        assert_eq!(work, (0, 0));
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .requested_position_frames = Some(96000);
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 0:02: Opening");
        snapshot.playback.as_mut().unwrap().source_sample_rate = 24000;
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 0:04: Opening");
        snapshot.playback.as_mut().unwrap().source_sample_rate = 0;
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 1600:00: Opening");
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .requested_position_frames = None;
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Opening");
    }

    #[test]
    fn preparation_coalesces_hidden_io_but_publishes_phase_prefix_and_byte_changes() {
        use kouphonic::playback::decoder::SeekPreparation;
        let view = super::super::tests::isolated_component();
        let mut labels = LabelProjection::default();
        let mut snapshot = snapshot();
        snapshot.playback.as_mut().unwrap().preparation = Some(DevicePreparation {
            generation: 1,
            device_generation: 1,
            source_session: 1,
            target_frame: 48000,
            phase: PreparationPhase::Preparing,
            prefix: None,
            io: DecoderIo::default(),
        });
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 0:01: Preparing");
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for frame in 48001..49001 {
            let p = snapshot.playback.as_mut().unwrap();
            p.requested_position_frames = Some(frame + 48000);
            let prep = p.preparation.as_mut().unwrap();
            prep.target_frame = frame;
            prep.io.preparation.completed_bytes += 1;
            prep.io.retraversal.completed_bytes += 2;
            present_status(&view, &snapshot, &mut labels);
        }
        let work = PROJECTION_WORK.with(|work| work.get());
        println!(
            "HIDDEN_PREPARATION_IO 1000 observations: formatting={} status_publications={}",
            work.0, work.1
        );
        assert_eq!(work, (0, 0));
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .prefix = Some(SeekPreparation {
            target_frame: 48000,
            verified_prefix_bytes: 17,
            newly_verified_bytes: 0,
            scanned_audio_bytes: 0,
            audio_bytes: 9000,
            ready: false,
        });
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(
            view.get_status(),
            "Seeking to 0:01: Preparing; 17 / 9000 encoded bytes verified; 1000 new, 2000 revisited bytes read"
        );
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .io
            .preparation
            .completed_bytes += 1;
        present_status(&view, &snapshot, &mut labels);
        assert!(view.get_status().contains("1001 new, 2000 revisited"));
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .phase = PreparationPhase::Buffering;
        present_status(&view, &snapshot, &mut labels);
        assert!(view.get_status().contains("0:01: Buffering; 17 / 9000"));
        snapshot
            .playback
            .as_mut()
            .unwrap()
            .preparation
            .as_mut()
            .unwrap()
            .prefix
            .as_mut()
            .unwrap()
            .verified_prefix_bytes = 18;
        present_status(&view, &snapshot, &mut labels);
        assert!(
            view.get_status()
                .contains("18 / 9000 encoded bytes verified")
        );
        snapshot.playback.as_mut().unwrap().preparation = None;
        present_status(&view, &snapshot, &mut labels);
        assert_eq!(view.get_status(), "Seeking to 0:02: Opening");
    }

    #[test]
    fn output_coalesces_equal_playing_draining_labels_but_keeps_format_and_release_updates() {
        let view = super::super::tests::isolated_component();
        let mut labels = LabelProjection::default();
        let mut snapshot = snapshot();
        let p = snapshot.playback.as_mut().unwrap();
        p.state = DeviceState::Playing;
        p.output = Some(Arc::new(OutputInfo {
            requested_mode: OutputMode::Shared,
            actual_mode: OutputMode::Shared,
            endpoint_id: "Synthetic only".into(),
            endpoint_policy: EndpointPolicy::Default,
            format: AudioFormat::float32(48000, 2, 3),
            buffer_frames: 128,
            period_frames: 48,
        }));
        present_output_label(&view, &snapshot, &mut labels);
        assert_eq!(
            view.get_output_label(),
            "Actual: Shared · 48000 Hz · 2 ch · output mask 0x3 · FL/FR · 32 valid bits / 32-bit float"
        );
        PROJECTION_WORK.with(|work| work.set((0, 0)));
        for state in [DeviceState::Draining, DeviceState::Playing]
            .into_iter()
            .cycle()
            .take(1000)
        {
            snapshot.playback.as_mut().unwrap().state = state;
            present_output_label(&view, &snapshot, &mut labels);
        }
        let work = PROJECTION_WORK.with(|work| work.get());
        println!(
            "EQUAL_OUTPUT 1000 observations: formatting={} status_publications={}",
            work.0, work.1
        );
        assert_eq!(work, (0, 0));
        Arc::make_mut(snapshot.playback.as_mut().unwrap().output.as_mut().unwrap())
            .format
            .sample_rate = 96000;
        present_output_label(&view, &snapshot, &mut labels);
        assert!(view.get_output_label().contains("96000 Hz"));
        snapshot.playback.as_mut().unwrap().state = DeviceState::StoppingIO;
        present_output_label(&view, &snapshot, &mut labels);
        assert_eq!(view.get_output_label(), "Actual output: release pending");
        snapshot.playback.as_mut().unwrap().output_stop_acknowledged = true;
        present_output_label(&view, &snapshot, &mut labels);
        assert_eq!(view.get_output_label(), "Actual output: device released");
    }
}

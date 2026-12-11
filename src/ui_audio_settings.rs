//! Bounded audio editor; callbacks submit preferences, never transport commands.
use super::{
    MainWindow, notification_root::{CallbackReceipt, resolve_callback, resolve_receipt,
        setting_result, setting_result_with_action, update_setting_result},
    notifications::{Action, Owner, Severity},
};
use kouphonic::settings::audio::{
    AudioConfig, AudioMode, AudioSettings, ExclusiveRatePolicy, OutputEncoding,
};
use kouphonic::{
    application::{Application, ApplicationSnapshot, AudioApplyTarget,
        AudioReadbackTicket, AudioSaveState},
    playback::device::DeviceState,
};
use slint::{ComponentHandle, SharedString};
#[cfg(test)]
use std::cell::Cell;
use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};

#[cfg(test)]
thread_local! {
    // Complete status formats, status property assignments, editor projections.
    static AUDIO_WORK: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
}
macro_rules! audio_work {
    ($field:tt) => {
        #[cfg(test)]
        AUDIO_WORK.with(|work| {
            let mut counts = work.get();
            counts.$field += 1;
            work.set(counts);
        });
    };
}

#[derive(Default)]
pub(super) struct Editor {
    app: std::rc::Weak<Application>,
    draft: AudioSettings,
    saved: AudioSettings,
    loaded: bool,
    submitted: Option<u64>,
    check: Option<AudioReadbackTicket>,
    observed_state: AudioSaveState,
    sequence: u64,
    status: Option<StatusKey>,
    queued: [Option<Edit>; 6],
    projected: Option<AudioConfig>,
    rate_rejected: bool,
    awaiting_application: Option<u64>,
    edit_error: Option<CallbackReceipt>,
    message: Option<(u64, AudioSaveState, u64, Arc<str>)>,
    saved_notice: Option<PublishedSaveNotice>,
}

struct PublishedSaveNotice {
    receipt: CallbackReceipt,
    revision: u64,
    deferred_text: Arc<str>,
    display: SavedNotice,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SavedNotice {
    Deferred,
    Available(AudioApplyTarget),
    Applying(u64),
}
impl SavedNotice {
    fn content(self, deferred_text: &str) -> (Cow<'_, str>, Action) {
        match self {
            Self::Deferred => (Cow::Borrowed(deferred_text), Action::None),
            Self::Available(target) => (
                format!("Saved audio revision {}. Apply now to restart this track from the current position.", target.revision).into(),
                Action::ApplyAudio(target),
            ),
            Self::Applying(revision) => (
                format!("Applying audio settings revision {revision}…").into(),
                Action::None,
            ),
        }
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Mode(AudioMode),
    Precision(bool),
    Lfe(bool),
    RatePolicy(ExclusiveRatePolicy),
    Encoding(OutputEncoding),
    Rate(u32),
}
impl Edit {
    fn apply(self, config: &mut AudioConfig) {
        match self {
            Self::Mode(value) => config.mode = value,
            Self::Precision(value) => config.force_f64 = value,
            Self::Lfe(value) => config.include_lfe_in_downmix = value,
            Self::RatePolicy(value) => config.exclusive_rate = value,
            Self::Encoding(value) => config.exclusive_encoding = value,
            Self::Rate(value) => config.fixed_rate_hz = value,
        }
    }
}

impl Editor {
    fn waiting(&self) -> bool {
        self.queued.iter().any(Option::is_some)
    }

    fn hard_locked(&self) -> bool {
        matches!(self.observed_state, AudioSaveState::Uncertain
            | AudioSaveState::Checking | AudioSaveState::CommittedButUnsynchronized)
    }

    fn displayed_config(&self) -> AudioConfig {
        let mut config = if self.submitted.is_some() { self.draft } else { self.saved }.config;
        if !self.hard_locked() {
            for edit in self.queued.iter().flatten() {
                edit.apply(&mut config);
            }
        }
        config
    }

    fn project(&mut self, view: &MainWindow) -> Option<AudioConfig> {
        let locked = self.hard_locked();
        view.set_audio_edit_waiting(self.waiting());
        view.set_audio_saving(!locked && (self.submitted.is_some() || self.waiting()));
        view.set_audio_locked(locked);
        if self.loaded {
            let mut config = self.displayed_config();
            if self.rate_rejected {
                config.fixed_rate_hz = self.saved.config.fixed_rate_hz;
            }
            if self.projected.replace(config) != Some(config) {
                return Some(config);
            }
        }
        None
    }

    // Only one request enters the writer at a time. A later user edit belongs
    // to its own field, so it cannot replay another field from a failed write.
    fn submit_queued(&mut self, app: &Application) -> Result<(), String> {
        if !self.waiting() || self.submitted.is_some() || self.hard_locked() {
            return Ok(());
        }
        let config = self.displayed_config();
        if config == self.saved.config {
            self.queued.fill(None);
            return Ok(());
        }
        let Some(request) = self.sequence.checked_add(1) else {
            self.queued.fill(None);
            return Err("Audio settings were not saved: request sequence exhausted.".into());
        };
        let draft = AudioSettings { config, ..self.saved };
        match app.try_save_audio(draft, self.saved.revision, request) {
            Ok(()) => {
                self.sequence = request;
                self.draft = draft;
                self.submitted = Some(request);
                self.queued.fill(None);
                Ok(())
            }
            // The application has not admitted or executed this request.
            // The existing presentation poll retries transient lock contention.
            Err(kouphonic::application::CommandAdmission::Busy) => Ok(()),
            Err(error) => {
                self.queued.fill(None);
                Err(format!("Audio settings were not saved: {error:?}. Change the setting again to retry."))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputLifecycle {
    Rendering,
    Preparing,
    Opening,
    ReleasePending,
    Released,
}
impl OutputLifecycle {
    fn of(snapshot: &ApplicationSnapshot) -> Self {
        let Some(p) = &snapshot.playback else {
            return Self::Released;
        };
        if p.state == DeviceState::Opening {
            if p.preparation.is_some() {
                Self::Preparing
            } else {
                Self::Opening
            }
        } else if p.output_stop_acknowledged {
            Self::Released
        } else if matches!(p.state, DeviceState::Playing | DeviceState::Draining)
            && p.output.is_some()
        {
            Self::Rendering
        } else {
            Self::ReleasePending
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Rendering => "output active",
            Self::Preparing => "output negotiated for preparation",
            Self::Opening => "output opening; negotiation pending",
            Self::ReleasePending => "output release pending",
            Self::Released => "output released",
        }
    }
}
#[derive(PartialEq, Eq)]
struct StatusKey {
    saved: AudioSettings,
    applied: Option<AudioSettings>,
    lifecycle: OutputLifecycle,
    // Bounded text value equality accepts equal-content replacement Arcs, while
    // consumed source identity still invalidates an identical technical summary.
    source_session: Option<u64>,
    source: Arc<str>,
    last_confirmed: bool,
}
pub(super) fn preferences_text(config: AudioConfig) -> String {
    format!(
        "{:?} · ForceF64 {} · Include LFE in downmix {} · Exclusive filters{}: {:?} rate ({} Hz fixed value), {:?} encoding",
        config.mode,
        if config.force_f64 {
            "On"
        } else {
            "Off (adaptive)"
        },
        if config.include_lfe_in_downmix {
            "On"
        } else {
            "Off"
        },
        if config.mode == AudioMode::Shared {
            " retained/inactive in Shared"
        } else {
            ""
        },
        config.exclusive_rate,
        config.fixed_rate_hz,
        config.exclusive_encoding
    )
}
fn status_text(key: &StatusKey) -> String {
    audio_work!(0);
    let applied = key.applied.map_or_else(
        || "No applied session preferences".into(),
        |applied| {
            format!(
                "{} revision {}: {}",
                if key.lifecycle == OutputLifecycle::Rendering {
                    "Applied session preferences"
                } else {
                    "Last applied session preferences"
                },
                applied.revision,
                if applied.config == key.saved.config {
                    "same values as saved".into()
                } else {
                    preferences_text(applied.config)
                }
            )
        },
    );
    format!(
        "{} preferences revision {}: {}\n{} · {}\n{}",
        if key.last_confirmed {
            "Last confirmed local"
        } else {
            "Saved"
        },
        key.saved.revision,
        preferences_text(key.saved.config),
        applied,
        key.lifecycle.text(),
        key.source
    )
}
fn parse_edit(
    config: AudioConfig,
    field: i32,
    text: &str,
) -> Result<Option<Edit>, &'static str> {
    const INVALID_RATE: &str = "Fixed rate was not saved. Enter an integer from 7350 to 384000 Hz.";
    let edit = match (field, text) {
        (0, "0") => Edit::Mode(AudioMode::Shared),
        (0, "1") => Edit::Mode(AudioMode::Exclusive),
        (1, "0" | "1") => Edit::Precision(text == "1"),
        (2, "0" | "1") => Edit::Lfe(text == "1"),
        (3..=5, _) if config.mode != AudioMode::Exclusive => return Ok(None),
        (3, "0") => Edit::RatePolicy(ExclusiveRatePolicy::SourceFollow),
        (3, "1") => Edit::RatePolicy(ExclusiveRatePolicy::Fixed),
        (4, _) => {
            let Some(encoding) = text.parse().ok().and_then(OutputEncoding::from_index) else {
                return Ok(None);
            };
            Edit::Encoding(encoding)
        }
        (5, _) if config.exclusive_rate == ExclusiveRatePolicy::Fixed => {
            if text.is_empty() || text.len() > 6 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(INVALID_RATE);
            }
            let rate = text.parse().map_err(|_| INVALID_RATE)?;
            AudioConfig { fixed_rate_hz: rate, ..config }.validate().map_err(|_| INVALID_RATE)?;
            Edit::Rate(rate)
        }
        _ => return Ok(None),
    };
    Ok(Some(edit))
}

fn project_config(view: &MainWindow, config: AudioConfig) {
    audio_work!(2);
    view.set_audio_exclusive(config.mode == AudioMode::Exclusive);
    view.set_audio_force_f64(config.force_f64);
    view.set_audio_include_lfe(config.include_lfe_in_downmix);
    view.set_audio_fixed(config.exclusive_rate == ExclusiveRatePolicy::Fixed);
    view.set_audio_encoding(config.exclusive_encoding.index());
    view.set_audio_rate(config.fixed_rate_hz.to_string().into());
}

fn show_edit_error(view: &MainWindow, editor: &RefCell<Editor>, error: &str) {
    let receipt = setting_result(view, Owner::AudioEdit, Severity::Error, error);
    editor.borrow_mut().edit_error = receipt;
}

pub(super) fn register(view: &MainWindow, app: &Rc<Application>) -> Rc<RefCell<Editor>> {
    let editor = Rc::new(RefCell::new(Editor {
        app: Rc::downgrade(app),
        ..Editor::default()
    }));
    {
        let handle = editor.clone();
        let app = app.clone();
        let weak = view.as_weak();
        view.on_audio_edit(move |field, text| {
            let Some(view) = weak.upgrade() else { return };
            let mut editor = handle.borrow_mut();
            if !editor.loaded || editor.hard_locked() || !view.get_ready() || view.get_closing() {
                return;
            }
            let config = editor.displayed_config();
            let (retired, error) = match parse_edit(config, field, text.as_str()) {
                Ok(Some(edit)) => {
                    let mut next = config;
                    edit.apply(&mut next);
                    let restore_rate = field == 5 && std::mem::take(&mut editor.rate_rejected);
                    if next != config {
                        editor.queued[field as usize] = Some(edit);
                        (editor.edit_error.take(), editor.submit_queued(&app).err())
                    } else if restore_rate {
                        (editor.edit_error.take(), None)
                    } else {
                        return;
                    }
                }
                Ok(None) => return,
                Err(error) => {
                    editor.rate_rejected = true;
                    (None, Some(error.into()))
                }
            };
            let projection = editor.project(&view);
            drop(editor);
            if let Some(config) = projection {
                project_config(&view, config);
            }
            if let Some(receipt) = retired {
                resolve_receipt(&view, receipt);
            }
            if let Some(error) = error {
                show_edit_error(&view, &handle, &error);
            }
        });
    }
    {
        let editor = editor.clone();
        let app = app.clone();
        let weak = view.as_weak();
        view.on_audio_check_saved_outcome(move || {
            let Some(view) = weak.upgrade() else { return };
            let mut editor = editor.borrow_mut();
            if !editor.loaded || editor.observed_state != AudioSaveState::Uncertain
                || editor.check.is_some() || !view.get_ready() || view.get_closing() { return; }
            let Some(id) = editor.submitted else { return };
            let result = app.try_readback_audio(id);
            if let Ok(ticket) = result { editor.check = Some(ticket); }
            drop(editor);
            match result {
                Ok(_) => {
                    view.set_audio_checking(true);
                    view.set_audio_check_available(false);
                    let message = "Checking the original audio save outcome…";
                    view.set_audio_message(message.into());
                    setting_result(&view, Owner::Audio, Severity::Progress, message);
                }
                Err(error) => {
                    let message = format!("Audio outcome check was not admitted: {error:?}. Original submission retained.");
                    view.set_audio_message(message.as_str().into());
                    setting_result(&view, Owner::Audio, Severity::Error, &message);
                }
            }
        });
    }
    editor
}
pub(super) fn present(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    handle: &Rc<RefCell<Editor>>,
) {
    let audio = &snapshot.audio;
    let saved = audio.session.saved();
    // Disabling a focused rate field also ends its edit. Capture its text
    // before projecting an unresolved earlier receipt and disabling the control.
    if matches!(audio.save_state, AudioSaveState::Uncertain | AudioSaveState::CommittedButUnsynchronized)
        && handle.borrow().submitted == Some(audio.save_request)
        && !handle.borrow().hard_locked()
    {
        view.invoke_finish_audio_input();
    }
    let mut editor = handle.borrow_mut();
    editor.sequence = editor.sequence.max(audio.save_request);
    editor.saved = saved;
    if snapshot.presentation_ready && !editor.loaded {
        if audio.save_state.editor_locked()
            && let Some(attempt) = audio.save_attempt
        {
            editor.draft = AudioSettings { revision: attempt.expected_revision, ..attempt.candidate };
            editor.submitted = Some(attempt.request_id);
        } else {
            editor.draft = saved;
        }
        editor.loaded = true;
    }
    let awaiting_check = editor.check.is_some_and(|ticket| {
        ticket.request_id == audio.save_request && ticket.check_epoch > audio.check_epoch
    });
    if !awaiting_check
        && editor.check.is_some_and(|ticket| {
            ticket.request_id == audio.save_request
                && audio.check_epoch >= ticket.check_epoch
                && audio.save_state != AudioSaveState::Checking
        })
    {
        editor.check = None;
    }
    let matching = editor.submitted == Some(audio.save_request);
    if !awaiting_check
        && matching
        && audio.save_state.retires_submission()
        && audio.save_attempt.is_some_and(|attempt| {
            attempt.request_id == audio.save_request
                && attempt.expected_revision == editor.draft.revision
                && editor.draft.config == attempt.candidate.config
        })
    {
        editor.submitted = None;
    }
    if editor.submitted.is_none() || matching {
        editor.observed_state = audio.save_state;
    }
    let checking = awaiting_check || audio.save_state == AudioSaveState::Checking;
    let check_available =
        matching && audio.save_state == AudioSaveState::Uncertain && editor.check.is_none();
    let key = StatusKey {
        saved,
        applied: audio.session.active(),
        lifecycle: OutputLifecycle::of(snapshot),
        source_session: snapshot.playback.as_ref().map(|p| p.source_session),
        source: audio.active_source.clone(),
        last_confirmed: audio.save_state.editor_locked(),
    };
    let status = if editor.status.as_ref() != Some(&key) {
        let text: SharedString = status_text(&key).into();
        editor.status = Some(key);
        Some(text)
    } else {
        None
    };
    let mut message = None;
    let mut notice = None;
    if !awaiting_check && (editor.submitted.is_none() || matching) {
        let key = (
            audio.save_request,
            audio.save_state,
            audio.check_epoch,
            audio.save_message.clone(),
        );
        if editor.message.as_ref() != Some(&key) {
            message = Some(SharedString::from(audio.save_message.as_ref()));
            editor.message = Some(key);
            if audio.save_request != 0 {
                match audio.save_state {
                    AudioSaveState::Committed => notice = Some(Severity::Info),
                    AudioSaveState::Pending if editor.submitted.is_none() => {
                        notice = Some(Severity::Progress);
                    }
                    AudioSaveState::Failed | AudioSaveState::Uncertain
                    | AudioSaveState::CommittedButUnsynchronized => {
                        notice = Some(Severity::Error);
                    }
                    _ => {}
                }
            }
        }
    }
    let queued_error = editor.app.upgrade().and_then(|app| {
        if editor.waiting() && (app.is_finished()
            || (view.get_closing() && editor.hard_locked() && !checking))
        {
            editor.queued.fill(None);
            Some("Queued audio edits could not be saved before close.".into())
        } else {
            editor.submit_queued(&app).err()
        }
    });
    let projection = editor.project(view);
    let newer_edit = editor.submitted.is_some() || editor.waiting()
        || editor.edit_error.is_some() || queued_error.is_some();
    if notice == Some(Severity::Info) {
        editor.awaiting_application = Some(saved.revision);
    }
    let applied = editor.awaiting_application.filter(|revision| {
        audio.session.active().is_some_and(|active| active.revision == *revision)
    });
    if applied.is_some() {
        editor.awaiting_application = None;
    }
    let uncertain = matches!(editor.observed_state, AudioSaveState::Uncertain | AudioSaveState::Checking);
    let saved_display = if !newer_edit && audio.applying_revision == Some(saved.revision) {
        SavedNotice::Applying(saved.revision)
    } else if let Some(target) = audio.apply_target.filter(|target| {
        !newer_edit && audio.save_state == AudioSaveState::Committed && target.revision == saved.revision
    }) {
        SavedNotice::Available(target)
    } else {
        SavedNotice::Deferred
    };
    let previous_saved_notice = editor.saved_notice.take();
    drop(editor);

    let saved_notice = if let Some(revision) = applied
        && !newer_edit && audio.save_state == AudioSaveState::Committed && audio.session.active() == Some(saved)
    {
        let text = format!("Audio settings revision {revision} applied.");
        if notice == Some(Severity::Info) {
            setting_result(view, Owner::Audio, Severity::Info, &text);
        } else if let Some(published) = previous_saved_notice.filter(|published| published.revision == revision) {
            update_setting_result(view, published.receipt, &text, Action::None);
        }
        None
    } else if let Some(severity) = notice {
        if severity == Severity::Info {
            if newer_edit {
                resolve_callback(view, Owner::Audio);
                None
            } else {
                let (text, action) = saved_display.content(&audio.save_message);
                setting_result_with_action(view, Owner::Audio, severity, &text, action)
                    .map(|receipt| PublishedSaveNotice {
                        receipt,
                        revision: saved.revision,
                        deferred_text: audio.save_message.clone(),
                        display: saved_display,
                    })
            }
        } else {
            setting_result(view, Owner::Audio, severity, &audio.save_message);
            None
        }
    } else {
        previous_saved_notice.map(|mut published| {
            let display = if published.revision == saved.revision { saved_display } else { SavedNotice::Deferred };
            if published.display != display {
                let (text, action) = display.content(&published.deferred_text);
                update_setting_result(view, published.receipt, &text, action);
                published.display = display;
            }
            published
        })
    };
    handle.borrow_mut().saved_notice = saved_notice;
    if let Some(error) = queued_error {
        show_edit_error(view, handle, &error);
    }
    if let Some(projection) = projection {
        project_config(view, projection);
    }
    view.set_audio_uncertain(uncertain);
    view.set_audio_checking(checking);
    view.set_audio_check_available(check_available);
    if let Some(status) = status {
        audio_work!(1);
        view.set_audio_status(status);
    }
    if let Some(message) = message {
        view.set_audio_message(message);
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use std::path::PathBuf;
    #[test]
    fn audio_ui_checkbox_accessibility_changes_save_automatically() {
        use slint::private_unstable_api::re_exports::{
            AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
        };
        fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
            {
                return Some(item);
            }
            let mut child = item.first_child();
            while let Some(current) = child {
                if let Some(found) = find(current.clone(), label) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        fn capture(view: &MainWindow, phase: &str) {
            slint::platform::update_timers_and_animations();
            let image = view.window().take_snapshot().unwrap();
            if let Some(directory) = std::env::var_os("KOUPHONIC_NATIVE_REPAIR_PIXELS") {
                use std::io::Write;
                let directory = PathBuf::from(directory);
                assert!(directory.is_absolute() && directory.starts_with(std::env::current_dir().unwrap().join("dev/artifacts/state-semantics-20261031-r1/frontend/native-discrepancies-r1")));
                let mut f = std::io::BufWriter::new(
                    std::fs::File::create_new(directory.join(format!("audio-{phase}.ppm")))
                        .unwrap(),
                );
                write!(f, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
                for p in image.as_slice() {
                    f.write_all(&[p.r, p.g, p.b]).unwrap();
                }
            }
        }
        let sandbox = crate::test_support::Sandbox::new("audio-autosave-widget");
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(1);
        view.window()
            .set_size(slint::LogicalSize::new(1000., 1000.));
        view.show().unwrap();
        let editor = register(&view, &app);
        present(&view, &snapshot(&app), &editor);
        view.invoke_audio_edit(2, "1".into());

        wait(|| {
            present(&view, &snapshot(&app), &editor);
            editor.borrow().submitted.is_none()
        });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            use slint::Model;
            assert!(!view.get_audio_force_f64());
            assert!(view.get_audio_include_lfe());
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            assert!(find(root.clone(), "Save audio settings").is_none());
            assert!(find(root.clone(), "Discard audio edits").is_none());
            let precision = find(root.clone(), "Force high precision (float64)").unwrap();
            let lfe = find(root, "Include LFE in downmix").unwrap();
            capture(&view, "before-autosave");
            for (item, expected) in [(&precision, "true"), (&lfe, "false")] {
                item.accessible_action(&AccessibilityAction::Default);
                assert!(view.get_audio_saving());
                wait(|| {
                    present(&view, &snapshot(&app), &editor);
                    editor.borrow().submitted.is_none()
                });
                assert_eq!(
                    item.accessible_string_property(AccessibleStringProperty::Checked).as_deref(),
                    Some(expected)
                );
            }
            capture(&view, "after-autosave");
            let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
            let saved = serde_json::from_slice::<kouphonic::settings::Settings>(&bytes).unwrap();
            assert!(saved.audio.config.force_f64);
            assert!(!saved.audio.config.include_lfe_in_downmix);
            // The lifecycle retries charged model publication after previous
            // generations retire. Drive that same projection with frames.
            wait(|| {
                super::super::notification_root::project(&view);
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
                view.get_notification_rows().row_data(0).is_some_and(|row| {
                    !row.error && row.text == view.get_audio_message()
                        && row.text.contains("next explicit Play or Resume")
                })
            });
            assert!(snapshot(&app).playback.is_none());
        }));
        view.hide().unwrap();
        drop(editor);
        drop(view);
        let app = Rc::try_unwrap(app).ok().unwrap();
        app.request_close();
        wait(|| app.is_finished());
        app.join().unwrap();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
    #[test]
    fn audio_settings_copy_describes_current_capture_and_conditional_import() {
        let panel = include_str!("audio_settings.slint");
        assert!(
            panel.contains("Audio preferences")
                && panel.contains("Output mode")
                && panel.contains("ComboBox")
        );
        assert!(panel.contains("Automatic Next keeps session preferences"));
        assert!(
            !panel.contains("not connected")
                && !panel.contains("After integration")
                && !panel.contains("Planned output")
        );
        let ui = include_str!("main_window.slint");
        assert!(ui.contains("Your music files stay on disk"));
        assert!(
            !ui.contains("Add local FLAC or PCM WAV")
                && !ui.contains("Add a local FLAC or PCM WAV")
        );
    }
    fn playback() -> DeviceSnapshot {
        DeviceSnapshot {
            generation: 1,
            source_session: 1,
            duration_frames: Some(48000),
            source_sample_rate: 48000,
            device_generation: 1,
            state: DeviceState::Playing,
            position_frames: 0,
            played_position_frames: 0,
            requested_position_frames: None,
            preparation: None,
            seek_available: true,
            clock_available: true,
            output_stop_acknowledged: false,
            worker_completed: false,
            failure: None,
            teardown_failure: None,
            output: Some(Arc::new(kouphonic::playback::device::OutputInfo {
                requested_mode: OutputMode::Shared,
                actual_mode: OutputMode::Shared,
                endpoint_id: "synthetic".into(),
                endpoint_policy: kouphonic::playback::device::EndpointPolicy::Default,
                format: kouphonic::playback::conversion::AudioFormat::float32(48000, 2, 3),
                buffer_frames: 128,
                period_frames: 48,
            })),
            silent_frames: 0,
            starvation_frames: 0,
            padding_frames: 0,
            submitted_content_frames: 0,
        }
    }
    #[test]
    fn audio_settings_notices_distinguish_saved_from_applied_and_do_not_repeat() {
        use slint::Model;
        let view = super::super::tests::isolated_component();
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut snapshot = ApplicationSnapshot {
            presentation_ready: true,
            playback: Some(playback()),
            ..Default::default()
        };
        present(&view, &snapshot, &editor);
        assert_eq!(view.get_notification_rows().row_count(), 0);

        let mut saved = snapshot.audio.session.saved();
        saved.config.force_f64 = true;
        let saved = saved.saved_after(snapshot.audio.session.saved()).unwrap();
        snapshot.audio.session.acknowledge_saved(saved).unwrap();
        snapshot.audio.save_request = 1;
        snapshot.audio.save_state = AudioSaveState::Committed;
        snapshot.audio.save_message = "Saved audio revision 2. Applies on the next explicit Play or Resume.".into();
        present(&view, &snapshot, &editor);
        let saved_row = view.get_notification_rows().row_data(0).unwrap();
        assert!(saved_row.text.contains("next explicit Play or Resume"));
        assert!(!saved_row.error);
        assert!(saved_row.action.is_empty());
        present(&view, &snapshot, &editor);
        assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, saved_row.id);

        let target = AudioApplyTarget {
            revision: saved.revision,
            generation: 1,
            source_session: 1,
            transport_action: 1,
        };
        snapshot.audio.apply_target = Some(target);
        present(&view, &snapshot, &editor);
        let actionable = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(actionable.id, saved_row.id);
        assert_eq!(actionable.action, "Apply now");
        assert!(actionable.text.contains("current position"));
        let committed_message = snapshot.audio.save_message.clone();
        snapshot.audio.save_message = "Saving a newer audio revision…".into();
        snapshot.audio.save_request = 2;
        snapshot.audio.save_state = AudioSaveState::Pending;
        editor.borrow_mut().submitted = Some(2);
        present(&view, &snapshot, &editor);
        let waiting = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(waiting.id, saved_row.id);
        assert_eq!(waiting.text, committed_message.as_ref());
        assert!(waiting.action.is_empty());

        editor.borrow_mut().submitted = None;
        snapshot.audio.save_request = 1;
        snapshot.audio.save_state = AudioSaveState::Committed;
        snapshot.audio.save_message = committed_message;
        present(&view, &snapshot, &editor);
        let committed = view.get_notification_rows().row_data(0).unwrap();
        snapshot.audio.apply_target = None;
        snapshot.audio.applying_revision = Some(saved.revision);
        present(&view, &snapshot, &editor);
        let applying = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(applying.id, committed.id);
        assert!(applying.action.is_empty());
        assert_eq!(applying.text, "Applying audio settings revision 2…");

        let capture = snapshot.audio.session.begin_explicit().unwrap();
        snapshot.audio.session.acknowledge_applied(capture).unwrap();
        present(&view, &snapshot, &editor);
        let rows = view.get_notification_rows();
        assert_eq!(rows.row_count(), 1);
        let applied = rows.row_data(0).unwrap();
        assert_eq!(applied.text, "Audio settings revision 2 applied.");
        assert_eq!(committed.id, applied.id);
        assert!(!applied.error);

        snapshot.audio.save_request = 2;
        snapshot.audio.save_state = AudioSaveState::Failed;
        snapshot.audio.save_message = "Audio settings were not saved.".into();
        present(&view, &snapshot, &editor);
        let failed = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(failed.text, "Audio settings were not saved.");
        assert!(failed.error);
    }

    #[test]
    fn audio_applied_receipt_preserves_newer_edit_rejection() {
        use slint::Model;
        let view = super::super::tests::isolated_component();
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut state = ApplicationSnapshot {
            presentation_ready: true,
            playback: Some(playback()),
            ..Default::default()
        };
        let initial = state.audio.session.saved();
        let mut config = initial.config;
        config.force_f64 = true;
        let saved = AudioSettings { config, ..initial }.saved_after(initial).unwrap();
        state.audio.session.acknowledge_saved(saved).unwrap();
        state.audio.save_request = 1;
        state.audio.save_state = AudioSaveState::Committed;
        state.audio.save_message = "Saved audio revision 2.".into();
        present(&view, &state, &editor);

        show_edit_error(&view, &editor, "Fixed rate was not saved.");
        let rejected = view.get_notification_rows().row_data(0).unwrap();
        let capture = state.audio.session.begin_explicit().unwrap();
        state.audio.session.acknowledge_applied(capture).unwrap();
        for _ in 0..3 {
            present(&view, &state, &editor);
            assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, rejected.id);
        }
        assert!(view.get_audio_status().contains("Applied session preferences revision 2"));
    }

    #[test]
    fn audio_settings_notices_do_not_reopen_a_dismissed_save_on_application() {
        use slint::Model;
        let view = super::super::tests::isolated_component();
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut snapshot = ApplicationSnapshot {
            presentation_ready: true,
            playback: Some(playback()),
            ..Default::default()
        };
        let initial = snapshot.audio.session.saved();
        let mut draft = initial;
        draft.config.force_f64 = true;
        snapshot.audio.session.acknowledge_saved(draft.saved_after(initial).unwrap()).unwrap();
        snapshot.audio.save_request = 1;
        snapshot.audio.save_state = AudioSaveState::Committed;
        present(&view, &snapshot, &editor);
        let receipt = editor.borrow().saved_notice.as_ref().unwrap().receipt;
        resolve_receipt(&view, receipt);
        assert_eq!(view.get_notification_rows().row_count(), 0);

        let capture = snapshot.audio.session.begin_explicit().unwrap();
        snapshot.audio.session.acknowledge_applied(capture).unwrap();
        present(&view, &snapshot, &editor);
        assert_eq!(view.get_notification_rows().row_count(), 0);
        assert!(view.get_audio_status().contains("Applied session preferences revision 2"));
    }

    #[test]
    fn audio_settings_status_saved_applied_released_and_ack_lifecycle() {
        let view = super::super::tests::isolated_component();
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut snapshot = ApplicationSnapshot {
            presentation_ready: true,
            playback: Some(playback()),
            ..Default::default()
        };
        let old = snapshot.audio.session.begin_explicit().unwrap();
        present(&view, &snapshot, &editor);
        assert!(
            view.get_audio_status()
                .contains("No applied session preferences")
        );
        snapshot.audio.session.acknowledge_applied(old).unwrap();
        let mut saved = snapshot.audio.session.saved();
        saved.config.force_f64 = true;
        saved.config.include_lfe_in_downmix = true;
        saved = saved.saved_after(snapshot.audio.session.saved()).unwrap();
        snapshot.audio.session.acknowledge_saved(saved).unwrap();
        present(&view, &snapshot, &editor);
        let text = view.get_audio_status();
        assert!(text.contains(
            "Saved preferences revision 2: Shared · ForceF64 On · Include LFE in downmix On"
        ));
        assert!(text.contains("Applied session preferences revision 1: Shared · ForceF64 Off (adaptive) · Include LFE in downmix Off"));
        assert!(text.contains("Exclusive filters retained/inactive in Shared"));
        assert_eq!(
            snapshot.audio.session.automatic_next(),
            Some(old.settings())
        );
        // Pause, EOF and device loss all use actual release acknowledgment,
        // regardless of the OutputInfo retained for diagnostics.
        for state in [
            DeviceState::Paused,
            DeviceState::Ended,
            DeviceState::DeviceLost,
        ] {
            let p = snapshot.playback.as_mut().unwrap();
            p.state = state;
            p.output_stop_acknowledged = true;
            present(&view, &snapshot, &editor);
            assert!(
                view.get_audio_status()
                    .contains("Last applied session preferences revision 1")
            );
            assert!(view.get_audio_status().contains("output released"));
        }
        let failed = snapshot.audio.session.begin_explicit().unwrap();
        let p = snapshot.playback.as_mut().unwrap();
        p.state = DeviceState::Opening;
        present(&view, &snapshot, &editor);
        assert!(
            view.get_audio_status()
                .contains("Last applied session preferences revision 1")
        );
        assert!(
            view.get_audio_status()
                .contains("output opening; negotiation pending")
        );
        let resume = snapshot.audio.session.begin_explicit().unwrap();
        assert!(snapshot.audio.session.acknowledge_applied(failed).is_err());
        snapshot.audio.session.acknowledge_applied(resume).unwrap();
        let p = snapshot.playback.as_mut().unwrap();
        p.state = DeviceState::Playing;
        p.output_stop_acknowledged = false;
        present(&view, &snapshot, &editor);
        assert!(
            view.get_audio_status()
                .contains("Applied session preferences revision 2")
        );
        assert!(!view.get_audio_status().contains("Pending explicit"));
        snapshot.audio.session.stop().unwrap();
        snapshot.playback.as_mut().unwrap().output_stop_acknowledged = true;
        present(&view, &snapshot, &editor);
        assert!(
            view.get_audio_status()
                .contains("No applied session preferences")
        );
    }
    #[test]
    fn audio_settings_cache_uses_semantic_values_source_and_request_fences() {
        let view = super::super::tests::isolated_component();
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut snapshot = ApplicationSnapshot {
            presentation_ready: true,
            playback: Some(playback()),
            ..Default::default()
        };
        present(&view, &snapshot, &editor);
        AUDIO_WORK.with(|work| work.set((0, 0, 0)));
        snapshot.audio.active_source = String::from(snapshot.audio.active_source.as_ref()).into();
        present(&view, &snapshot, &editor);
        assert_eq!(AUDIO_WORK.with(Cell::get), (0, 0, 0));
        for change in 0..4 {
            match change {
                0 => snapshot.playback.as_mut().unwrap().source_session += 1,
                1 => snapshot.audio.active_source = "New technical source".into(),
                2 => snapshot.playback.as_mut().unwrap().state = DeviceState::StoppingIO,
                _ => snapshot.playback.as_mut().unwrap().output_stop_acknowledged = true,
            }
            AUDIO_WORK.with(|work| work.set((0, 0, 0)));
            present(&view, &snapshot, &editor);
            assert_eq!(AUDIO_WORK.with(Cell::get), (1, 1, 0));
        }
        // Local callback owns feedback until a new exact request observation.
        view.set_audio_message("Local admission failure".into());
        present(&view, &snapshot, &editor);
        assert_eq!(view.get_audio_message(), "Local admission failure");
        editor.borrow_mut().submitted = Some(7);
        view.set_audio_message("Saving…".into());
        snapshot.audio.save_request = 6;
        present(&view, &snapshot, &editor);
        assert_eq!(view.get_audio_message(), "Saving…");
        assert_eq!(editor.borrow().submitted, Some(7));
        snapshot.audio.save_request = 7;
        snapshot.audio.save_pending = true;
        snapshot.audio.save_state = AudioSaveState::Pending;
        snapshot.audio.save_attempt = Some(kouphonic::application::AudioSaveAttempt {
            request_id: 7,
            expected_revision: 1,
            baseline: snapshot.audio.session.saved(),
            candidate: snapshot.audio.session.saved(),
        });
        present(&view, &snapshot, &editor);
        assert_eq!(editor.borrow().submitted, Some(7));
        // Terminal completion can have the same label and saved values. Request
        // identity and pending retirement, not label inequality, release Save.
        snapshot.audio.save_pending = false;
        snapshot.audio.save_state = AudioSaveState::Failed;
        present(&view, &snapshot, &editor);
        assert!(editor.borrow().submitted.is_none() && !view.get_audio_saving());
        editor.borrow_mut().submitted = Some(8);
        view.set_audio_message("Saving…".into());
        snapshot.audio.save_request = 8;
        snapshot.audio.save_attempt.as_mut().unwrap().request_id = 8;
        present(&view, &snapshot, &editor);
        assert!(editor.borrow().submitted.is_none());
        assert_eq!(
            view.get_audio_message(),
            snapshot.audio.save_message.as_ref()
        );
        view.set_section(2);
        present(&view, &snapshot, &editor);
        assert!(view.get_audio_status().contains("New technical source"));
    }
    #[test]
    fn audio_settings_stationary_full_present_counts_hidden_and_visible() {
        let view = super::super::tests::isolated_component();
        let snapshot = ApplicationSnapshot {
            presentation_ready: true,
            ..Default::default()
        };
        let editor = Rc::new(RefCell::new(Editor::default()));
        present(&view, &snapshot, &editor);
        for section in [0, 2] {
            view.set_section(section);
            AUDIO_WORK.with(|work| work.set((0, 0, 0)));
            for _ in 0..1000 {
                present(&view, &snapshot, &editor);
            }
            let counts = AUDIO_WORK.with(Cell::get);
            eprintln!(
                "AUDIO_STATIONARY section={section} polls=1000 status_formats={} status_setters={} editor_projections={}",
                counts.0, counts.1, counts.2
            );
            assert_eq!(counts, (0, 0, 0));
        }
    }
    fn wait(mut condition: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
    }
    #[test]
    fn audio_autosave_rate_to_click_and_close_preserve_each_committed_edit() {
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::private_unstable_api::re_exports::{
            AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
        };
        let sandbox = crate::test_support::Sandbox::new("audio-rate-to-click-close");
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| snapshot(&app).state == ApplicationState::Ready);
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(1);
        view.set_motion_speed_index(3);
        view.window().set_size(slint::LogicalSize::new(1280., 1050.));
        view.show().unwrap();
        view.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        let editor = register(&view, &app);
        let render = || {
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
        };
        let control = |label: &str| {
            use std::ops::ControlFlow;
            ItemRc::new_root(WindowInner::from_pub(view.window()).component())
                .visit_descendants(|item| {
                    if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label)
                        .as_deref() == Some(label)
                    {
                        ControlFlow::Break(item.clone())
                    } else {
                        ControlFlow::Continue(())
                    }
                })
                .unwrap_or_else(|| panic!("Missing visible control {label}"))
        };
        present(&view, &snapshot(&app), &editor);
        view.invoke_audio_edit(0, "1".into());
        view.invoke_audio_edit(3, "1".into());
        wait(|| {
            present(&view, &snapshot(&app), &editor);
            !view.get_audio_saving()
        });
        let initial = snapshot(&app).audio.session.saved();
        assert_eq!(initial.config.exclusive_rate, ExclusiveRatePolicy::Fixed);

        view.invoke_focus_settings_rate();
        render();
        let rate = control("Exclusive fixed rate in Hz");
        rate.accessible_action(&AccessibilityAction::SetValue("96000".into()));
        assert!(!view.get_audio_saving(), "typing keeps a provisional draft");
        let lfe = control("Include LFE in downmix");
        let geometry = lfe.geometry();
        let origin = lfe.map_to_window(geometry.origin);
        let position = slint::LogicalPosition::new(origin.x + geometry.size.width / 2., origin.y + geometry.size.height / 2.);
        assert!(position.y > 0. && position.y < 1000.);
        view.window().dispatch_event(WindowEvent::PointerMoved { position });
        view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
        render();
        view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        render();
        assert_eq!(view.get_audio_rate(), "96000");
        assert!(view.get_audio_include_lfe(), "the same click also toggles the checkbox");
        assert!(view.get_audio_edit_waiting(), "the second edit waits for the original receipt");
        view.invoke_audio_edit(5, "invalid".into());
        assert_eq!(view.get_audio_rate(), initial.config.fixed_rate_hz.to_string());

        view.invoke_focus_settings_rate();
        render();
        rate.accessible_action(&AccessibilityAction::SetValue("192000".into()));
        view.invoke_choose_settings_category(3);
        assert_eq!(view.get_audio_rate(), "192000", "leaving Playback commits the field");
        view.invoke_choose_settings_category(1);
        view.invoke_focus_settings_rate();
        render();
        rate.accessible_action(&AccessibilityAction::SetValue("176400".into()));
        super::super::lifecycle::present_close_request(&view, "Closing");
        assert!(view.get_audio_edit_waiting());
        wait(|| {
            present(&view, &snapshot(&app), &editor);
            !view.get_audio_edit_waiting()
        });
        app.request_close();
        view.hide().unwrap();
        drop(rate);
        drop(lfe);
        drop(view);
        Rc::try_unwrap(app).ok().unwrap().join().unwrap();
        let saved = kouphonic::settings::load_settings(&sandbox.paths).unwrap().audio;
        assert_eq!(saved.revision, initial.revision + 2);
        assert_eq!(saved.config.fixed_rate_hz, 176400);
        assert!(saved.config.include_lfe_in_downmix);
    }

    #[test]
    fn audio_autosave_failed_write_is_not_folded_into_later_edit() {
        let sandbox = crate::test_support::Sandbox::new("audio-failed-queued");
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| snapshot(&app).state == ApplicationState::Ready);
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        let editor = register(&view, &app);
        present(&view, &snapshot(&app), &editor);

        let path = sandbox.paths.settings_path();
        let initial = std::fs::read(&path).ok();
        let incompatible = br#"{"schema_version":3}"#;
        std::fs::write(&path, incompatible).unwrap();
        view.invoke_audio_edit(1, "1".into());
        view.invoke_audio_edit(2, "1".into());
        wait(|| snapshot(&app).audio.save_state == AudioSaveState::Failed);
        assert_eq!(std::fs::read(&path).unwrap(), incompatible);
        if let Some(initial) = initial {
            std::fs::write(&path, initial).unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        wait(|| {
            present(&view, &snapshot(&app), &editor);
            !view.get_audio_saving()
        });
        assert!(!view.get_audio_force_f64());
        assert!(view.get_audio_include_lfe());
        assert_eq!(snapshot(&app).audio.session.saved().revision, 2);
        app.request_close();
        drop(view);
        Rc::try_unwrap(app).ok().unwrap().join().unwrap();
        let saved = kouphonic::settings::load_settings(&sandbox.paths).unwrap().audio;
        assert!(!saved.config.force_f64 && saved.config.include_lfe_in_downmix);
    }

    fn snapshot(app: &Application) -> ApplicationSnapshot {
        let start = std::time::Instant::now();
        loop {
            if let Some(snapshot) = app.snapshot() {
                return snapshot;
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
    }
    #[test]
    fn a1_audio_ui_check_epoch_reopen_and_fault_lock_keep_original_submission() {
        let sandbox = crate::test_support::Sandbox::new("a1-ui-epoch");
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        let editor = register(&view, &app);
        let mut state = snapshot(&app);
        let baseline = state.audio.session.saved();
        let mut candidate = baseline;
        candidate.config.force_f64 = true;
        candidate.config.fixed_rate_hz = 96000;
        candidate = candidate.saved_after(baseline).unwrap();
        state.audio.save_request = 501;
        state.audio.save_state = AudioSaveState::Uncertain;
        state.audio.save_pending = true;
        state.audio.save_attempt = Some(kouphonic::application::AudioSaveAttempt {
            request_id: 501,
            expected_revision: baseline.revision,
            baseline,
            candidate,
        });
        state.audio.check_epoch = 1;
        present(&view, &state, &editor);
        let original = editor.borrow().draft;
        view.invoke_audio_edit(1, "0".into());


        assert_eq!(editor.borrow().draft, original);
        assert_eq!(editor.borrow().submitted, Some(501));
        assert!(view.get_audio_locked() && view.get_audio_check_available());
        assert!(
            view.get_audio_status()
                .contains("Last confirmed local preferences")
        );
        editor.borrow_mut().check = Some(AudioReadbackTicket {
            request_id: 501,
            check_epoch: 2,
        });
        view.set_audio_message("Checking local admission".into());
        present(&view, &state, &editor);
        assert!(view.get_audio_checking() && !view.get_audio_check_available());
        assert_eq!(view.get_audio_message(), "Checking local admission");
        // Completion can skip a Checking snapshot and repeat identical copy.
        state.audio.check_epoch = 2;
        present(&view, &state, &editor);
        assert!(editor.borrow().check.is_none() && view.get_audio_check_available());
        view.set_section(0);
        present(&view, &state, &editor);
        view.set_section(2);
        view.set_settings_category(1);
        present(&view, &state, &editor);
        assert_eq!(view.get_audio_rate(), "96000");
        state.audio.save_state = AudioSaveState::CommittedButUnsynchronized;
        state.audio.save_pending = false;
        present(&view, &state, &editor);
        view.invoke_audio_check_saved_outcome();

        assert!(
            view.get_audio_locked()
                && !view.get_audio_saving()
                && !view.get_audio_check_available()
        );
        assert_eq!(editor.borrow().submitted, Some(501));
        assert_eq!(view.get_audio_rate(), "96000");
        let reattached = Rc::new(RefCell::new(Editor::default()));
        present(&view, &state, &reattached);
        assert_eq!(reattached.borrow().submitted, Some(501));
        assert_eq!(reattached.borrow().draft.config, candidate.config);
        assert_eq!(reattached.borrow().sequence, 501);
        drop(editor);
        drop(reattached);
        drop(view);
        let app = Rc::try_unwrap(app).ok().unwrap();
        app.request_close();
        wait(|| app.is_finished());
        app.join().unwrap();
    }

    #[test]
    fn a1_audio_check_keyboard_focus_uses_enabled_recovery_action() {
        fn settle(view: &MainWindow) {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
            }
        }
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(1);
        view.set_audio_locked(true);
        view.set_audio_uncertain(true);
        view.set_audio_check_available(true);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.show().unwrap();
        settle(&view);
        view.invoke_focus_settings_last();
        settle(&view);
        assert_eq!(view.get_settings_focused_field(), 6);
        assert!(view.invoke_settings_tab(true));
        settle(&view);
        assert_eq!(view.get_settings_focused_category(), 1);
        view.invoke_focus_settings_category_index(5);
        settle(&view);
        assert!(view.invoke_settings_tab(false));
        settle(&view);
        assert_eq!(view.get_settings_focused_field(), 6);
        view.set_audio_check_available(false);
        view.set_audio_checking(true);
        view.invoke_focus_settings_last();
        settle(&view);
        assert_eq!(view.get_settings_focused_category(), 5);
        view.set_audio_uncertain(false);
        view.set_audio_checking(false);
        view.invoke_focus_settings_last();
        settle(&view);
        assert_eq!(view.get_settings_focused_category(), 5);
        view.hide().unwrap();
    }

    #[test]
    fn a1_audio_actual_durable_fault_generated_ax_and_original_application_join() {
        use slint::private_unstable_api::re_exports::{
            AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
        };
        fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
            {
                return Some(item);
            }
            let mut child = item.first_child();
            while let Some(current) = child {
                if let Some(found) = find(current.clone(), label) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        let sandbox = crate::test_support::Sandbox::new("a1-ui-actual-fault");
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(1);
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        view.show().unwrap();
        let editor = register(&view, &app);
        present(&view, &snapshot(&app), &editor);
        let original = snapshot(&app).audio.session.saved();
        app.test_fail_next_audio_ack();
        view.invoke_audio_edit(1, "1".into());

        wait(|| {
            let state = snapshot(&app);
            present(&view, &state, &editor);
            state.audio.save_state == AudioSaveState::CommittedButUnsynchronized
        });
        let candidate = std::fs::read(sandbox.paths.settings_path()).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Parse the observed fixture bytes. load_settings would acquire a
            // second installation guard while the real application still owns it.
            assert!(
                serde_json::from_slice::<kouphonic::settings::Settings>(&candidate)
                    .unwrap()
                    .audio
                    .config
                    .force_f64
            );
            assert_eq!(snapshot(&app).audio.session.saved(), original);
            assert!(snapshot(&app).audio.session.active().is_none());
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            for label in ["Force high precision (float64)", "Include LFE in downmix"] {
                let item = find(root.clone(), label).expect("actual generated Audio control");
                assert_eq!(
                    item.accessible_string_property(AccessibleStringProperty::Enabled)
                        .as_deref(),
                    Some("false"),
                    "{label}"
                );
                item.accessible_action(&AccessibilityAction::Default);
            }
            view.invoke_audio_check_saved_outcome();
            view.invoke_audio_edit(1, "0".into());


            assert!(view.get_audio_force_f64());
            assert!(editor.borrow().submitted.is_some());
            assert_eq!(
                std::fs::read(sandbox.paths.settings_path()).unwrap(),
                candidate
            );
        }));
        view.hide().unwrap();
        drop(editor);
        drop(view);
        let app = Rc::try_unwrap(app).ok().unwrap();
        app.request_close();
        wait(|| app.is_finished());
        assert!(app.join().is_err());
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            candidate
        );
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
        let restarted = Application::start_at(sandbox.paths.clone()).unwrap();
        wait(|| {
            restarted
                .snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        assert!(snapshot(&restarted).audio.session.saved().config.force_f64);
        assert_eq!(snapshot(&restarted).audio.save_state, AudioSaveState::Idle);
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            candidate
        );
        restarted.request_close();
        wait(|| restarted.is_finished());
        restarted.join().unwrap();
    }
    #[test]
    fn audio_settings_autosave_validates_rates_and_restores_the_previous_value_on_failure() {
        use slint::Model;
        let sandbox = crate::test_support::Sandbox::new("audio-autosave-validation");
        let view = super::super::tests::isolated_component();
        let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        wait(|| snapshot(&app).state == ApplicationState::Ready);
        view.set_ready(true);
        let editor = register(&view, &app);
        present(&view, &snapshot(&app), &editor);
        let save_change = |field, value: &str| {
            view.invoke_audio_edit(field, value.into());
            assert!(view.get_audio_saving());
            wait(|| {
                present(&view, &snapshot(&app), &editor);
                editor.borrow().submitted.is_none()
            });
        };
        save_change(0, "1");
        save_change(3, "1");
        let initial = snapshot(&app).audio.session.saved();
        view.invoke_audio_edit(0, "1".into());
        assert!(editor.borrow().submitted.is_none());
        for value in ["", "7349", "384001", "48000.5", "-48000", "４８０００", " 48000"] {
            view.invoke_audio_edit(5, value.into());
            assert!(editor.borrow().submitted.is_none());
            assert_eq!(view.get_audio_rate(), "48000");
            let row = view.get_notification_rows().row_data(0).unwrap();
            assert!(row.error && row.text.contains("7350 to 384000 Hz"));
            assert_eq!(snapshot(&app).audio.session.saved(), initial);
        }
        save_change(5, "96000");
        save_change(1, "1");
        let saved = snapshot(&app);
        assert_eq!(saved.audio.session.saved().config.fixed_rate_hz, 96000);
        assert!(saved.audio.session.saved().config.force_f64);
        assert!(saved.playback.is_none());
        assert_eq!(saved.metadata.refresh.request_id, 0);
        assert!(view.get_audio_status().contains("No applied session preferences"));

        let original = br#"{"schema_version":3,"preserve":"fixture"}"#;
        std::fs::write(sandbox.paths.settings_path(), original).unwrap();
        save_change(1, "0");
        assert!(view.get_audio_force_f64());
        let row = view.get_notification_rows().row_data(0).unwrap();
        assert!(row.error && row.text.contains("not saved"));
        assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), original);
        view.set_closing(true);
        view.invoke_audio_edit(1, "0".into());
        assert!(view.get_audio_force_f64() && editor.borrow().submitted.is_none());
        drop(view);
        drop(editor);
        let app = Rc::try_unwrap(app).ok().unwrap();
        app.request_close();
        wait(|| app.is_finished());
        assert!(app.join().is_err());
        assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), original);
    }

    mod layout {
        slint::slint! {
            import { AudioSettingsPanel } from "audio_settings.slint";
            import { SettingsCheck } from "settings_controls.slint";
            import { ScrollView } from "std-widgets.slint";
            import { UiColors } from "workspace.slint";
            export { Palette } from "std-widgets.slint";
            export component CheckProbe inherits Window {
                width: 360px; height: 80px;
                in property <bool> value;
                in property <bool> available: true;
                callback requested(bool);
                public function focus-check() { check.focus(); }
                check := SettingsCheck { width: parent.width; label: "Owned checkbox"; checked: root.value; enabled: root.available; toggled(value) => { root.requested(value); } }
            }
            export component Probe inherits Window {
                in property <int> text-size: 14;
                default-font-size: root.text-size * 1px; default-font-family: "Segoe UI";
                background: UiColors.window;
                out property <bool> labels-contained: panel.labels-contained;
                out property <length> panel-width: panel.width;
                out property <length> panel-height: panel.height;
                out property <length> panel-bottom: panel.panel-bottom;
                out property <length> controls-height: panel.controls-height;
                out property <length> rate-y: panel.rate-y;
                out property <length> rate-height: panel.rate-height;
                out property <length> scroll-y: scroll.content-y;
                public function focus-rate() { panel.focus-rate(); }
                public function top() { parking.focus(); scroll.content-y=0px; }
                parking := FocusScope {}
                scroll := ScrollView {
                    width: root.width; height: root.height; horizontal-scrollbar-policy: always-off;
                    content-width: self.visible-width; content-height: max(self.visible-height,panel.height);
                    panel := AudioSettingsPanel {
                        width: max(0px,parent.visible-width - 14px);
                        available: true; exclusive: true; fixed: true; encoding: 4; rate: "384000";
                        reveal(y,h) => { let top = scroll.absolute-position.y; let delta = y < top ? top - y : y + h > top + scroll.visible-height ? top + scroll.visible-height - y - h : 0px; scroll.content-y=clamp(scroll.content-y + delta,min(0px,scroll.visible-height - scroll.content-height),0px); }
                    }
                }
            }
        }
    }
    #[test]
    fn native_repair_settings_check_owner_reset_and_equal_refusal_across_input_routes() {
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::private_unstable_api::re_exports::{
            AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
        };
        let platform = super::super::tests::isolated_component();
        drop(platform);
        let view = layout::CheckProbe::new().unwrap();
        view.window().set_size(slint::LogicalSize::new(360., 80.));
        view.show().unwrap();
        let mut pending = vec![ItemRc::new_root(
            WindowInner::from_pub(view.window()).component(),
        )];
        let mut found = None;
        while let Some(item) = pending.pop() {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some("Owned checkbox")
            {
                found = Some(item.clone());
            }
            let mut child = item.first_child();
            while let Some(current) = child {
                child = current.next_sibling();
                pending.push(current);
            }
        }
        let item = found.unwrap();
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        view.on_requested(move |value| {
            assert!(value);
            count.set(count.get() + 1);
        });
        let check = |phase: &str| {
            slint::platform::update_timers_and_animations();
            let _ = view.window().take_snapshot().unwrap();
            assert!(!view.get_value());
            assert_eq!(
                item.accessible_string_property(AccessibleStringProperty::Checked)
                    .as_deref(),
                Some("false"),
                "owner reconciliation at {phase}, callbacks={}",
                calls.get()
            );
        };
        check("initial");
        item.accessible_action(&AccessibilityAction::Default);
        check("AX refusal");
        view.invoke_focus_check();
        for event in [
            WindowEvent::KeyPressed { text: " ".into() },
            WindowEvent::KeyReleased { text: " ".into() },
        ] {
            view.window().dispatch_event(event);
        }
        check("keyboard refusal");
        let g = item.geometry();
        let p = item.map_to_window(g.origin);
        let position =
            slint::LogicalPosition::new(p.x + g.size.width / 2., p.y + g.size.height / 2.);
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        check("pointer refusal");
        assert_eq!(
            calls.get(),
            3,
            "one real callback per AX/keyboard/pointer input; projection emits none"
        );
        let weak = view.as_weak();
        let count = calls.clone();
        view.on_requested(move |value| {
            count.set(count.get() + 1);
            weak.upgrade().unwrap().set_value(value);
        });
        item.accessible_action(&AccessibilityAction::Default);
        assert!(view.get_value());
        assert_eq!(calls.get(), 4);
        view.set_value(false);
        check("owner reset");
        assert_eq!(calls.get(), 4);
        view.set_available(false);
        item.accessible_action(&AccessibilityAction::Default);
        check("disabled action");
        assert_eq!(calls.get(), 4);
        view.hide().unwrap();
    }
    #[test]
    fn audio_settings_ui_wrapped_controls_minimum_window_max_fonts_and_focus_scroll() {
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_section(2);
        view.show().unwrap();
        let mut widths = Vec::new();
        for font in [10, 14, 40] {
            for rail in [false, true] {
                for (w, h) in [(624., 441.), (1000., 700.)] {
                    project_presentation(
                        &view,
                        kouphonic::settings::PresentationSettings {
                            fonts: kouphonic::settings::FontSettings {
                                regular: font,
                                large: 40,
                                sidebar: 40,
                                current_lyric: 64,
                                other_lyrics: 64,
                            },
                            sidebar_expanded: rail,
                            ..Default::default()
                        },
                    );
                    view.window().set_size(slint::LogicalSize::new(w, h));
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    widths.push((font, view.get_settings_content_width(), h));
                    view.invoke_scroll_section(1_000_000.);
                    let _ = view.window().take_snapshot().unwrap();
                    assert!(view.get_settings_scroll_y() < 0.);
                }
            }
        }
        view.hide().unwrap();
        drop(view);
        let probe = layout::Probe::new().unwrap();
        probe
            .global::<layout::Palette>()
            .set_color_scheme(slint::language::ColorScheme::Dark);
        probe.show().unwrap();
        for (index, (font, width, height)) in widths.into_iter().enumerate() {
            probe.set_text_size(font as i32);
            probe
                .window()
                .set_size(slint::LogicalSize::new(width + 14., height));
            probe.invoke_top();
            slint::platform::update_timers_and_animations();
            let _ = probe.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
            let image = probe.window().take_snapshot().unwrap();
            assert!(probe.get_panel_width() <= width + 0.5);
            assert!(probe.get_labels_contained(), "font {font}, width {width}");
            assert!(probe.get_panel_bottom() <= probe.get_panel_height() + 0.5);
            assert!(probe.get_controls_height() >= 32.);
            if let Some(directory) = std::env::var_os("KOUPHONIC_AUDIO_LAYOUT_DIR") {
                use std::io::Write;
                let directory = PathBuf::from(directory);
                assert!(
                    directory.is_absolute()
                        && directory.starts_with(
                            std::env::current_dir()
                                .unwrap()
                                .join("dev/artifacts/decoder-audio-settings-20261018-r1")
                        )
                );
                let mut file = std::io::BufWriter::new(
                    std::fs::File::create_new(directory.join(format!("layout-{index}.ppm")))
                        .unwrap(),
                );
                write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
                for p in image.as_slice() {
                    file.write_all(&[p.r, p.g, p.b]).unwrap();
                }
                file.flush().unwrap();
            }
            probe.invoke_focus_rate();
            let _ = probe.window().take_snapshot().unwrap();
            // The field is fully revealed when it receives focus.
            assert!(probe.get_rate_y() + probe.get_rate_height().min(height) <= height + 0.5);
            assert!(probe.get_rate_y() >= -0.5 && probe.get_rate_y() < height);
            if let Some(directory) = std::env::var_os("KOUPHONIC_AUDIO_LAYOUT_DIR") {
                use std::io::Write;
                let image = probe.window().take_snapshot().unwrap();
                let mut file = std::io::BufWriter::new(
                    std::fs::File::create_new(
                        PathBuf::from(directory).join(format!("rate-{index}.ppm")),
                    )
                    .unwrap(),
                );
                write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
                for p in image.as_slice() {
                    file.write_all(&[p.r, p.g, p.b]).unwrap();
                }
                file.flush().unwrap();
            }
            println!(
                "AUDIO_LAYOUT font={font} width={width} panel={} rate_y={} scroll_y={}",
                probe.get_panel_height(),
                probe.get_rate_y(),
                probe.get_scroll_y()
            );
        }
        probe.hide().unwrap();
    }
}

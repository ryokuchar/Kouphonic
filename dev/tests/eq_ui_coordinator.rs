// GPL-3.0-only. UI owner-adapter controls; no Application startup/files/device.
use super::*;

// Legacy EQ receipt fixtures drive the same editor and the real Application
// mailbox. Current processing-document tests require canonical write facts.
pub(in crate::ui) fn attach_legacy_projection(view: &MainWindow, app: Rc<Application>) -> Coordinator {
    struct LegacyOwner(Rc<Application>);
    impl Owner for LegacyOwner {
        fn action(&self, action: ProfileAction, revision: DocumentRevision) -> Result<OperationToken, CommandAdmission> {
            self.0.action(action, revision)
        }
        fn take(&self, token: OperationToken) -> Result<Option<EqOperationStatus>, CommandAdmission> {
            self.0.take(token)
        }
        fn readback(&self, token: OperationToken) -> Result<(), CommandAdmission> {
            self.0.readback(token)
        }
    }
    Coordinator::attach_owner(view, Rc::new(LegacyOwner(app)))
}
use kouphonic::playback::device::{DeviceSnapshot, DeviceState};

#[test]
fn eq_copy_policy_loaded_notice_is_independent_of_english_wording() {
    let (view, _owner, c, mut snapshot) = setup();
    snapshot.eq.save_message =
        EqNotice::profiles_loaded("Loaded profile wording changed without an operation.");
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().is_empty());
}

#[test]
fn eq_copy_policy_no_receipt_notice_is_independent_of_english_wording() {
    let (view, _owner, c, mut snapshot) = setup();
    snapshot.eq.audio_message =
        EqNotice::no_applied_receipt("No matching native receipt yet; wording changed.");
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().is_empty());
}

#[test]
fn eq_copy_policy_equal_words_keep_explanations_visible_and_category_changes_project() {
    let (view, owner, c, mut snapshot) = setup();
    let words = "Profiles loaded; no save requested.";
    snapshot.eq.save_message = EqNotice::profiles_loaded(words);
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().is_empty());
    snapshot.eq.save_message = EqNotice::explanation(words);
    c.present(&snapshot);
    assert_eq!(view.get_eq_effective_status().as_str(), words);
    snapshot.eq.save_message = EqNotice::profiles_durable("Durable wording can change.");
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().is_empty());
    snapshot.eq.audio_message = "No native EQ Applied receipt has been acknowledged.".into();
    c.present(&snapshot);
    assert!(view
        .get_eq_effective_status()
        .contains("No native EQ Applied"));
    assert!(owner.takes.borrow().is_empty());
    assert!(owner.admissions.borrow().is_empty());
}

#[test]
fn eq_copy_policy_compiler_failure_survives_neutral_save_projection_without_token_authority() {
    let (view, owner, c, mut snapshot) = setup();
    snapshot.eq.compiler_failure = Some(CompilerOwnerFailure::Panicked);
    c.present(&snapshot);
    assert!(view
        .get_eq_effective_status()
        .contains("compiler owner panicked"));
    snapshot.eq.save_message = EqNotice::profiles_durable("Another actual Saved projection.");
    snapshot.eq.audio_message = EqNotice::no_applied_receipt("New no-receipt copy.");
    c.present(&snapshot);
    assert!(view
        .get_eq_effective_status()
        .contains("compiler owner panicked"));
    assert!(view.get_eq_status().contains("No confirmed applied"));
    assert!(owner.takes.borrow().is_empty());
    assert!(owner.admissions.borrow().is_empty());
}

#[test]
fn eq_coordinator_omits_routine_saved_boilerplate_but_keeps_actionable_status() {
    let (view, _owner, c, mut snapshot) = setup();
    snapshot.eq.save_message = EqNotice::profiles_durable(
        "Profiles saved durably. DSP admission and native Applied status are reported separately.",
    );
    snapshot.eq.audio_message =
        EqNotice::no_applied_receipt("No native EQ Applied receipt has been acknowledged.");
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().is_empty());
    assert!(view.get_eq_status().contains("Saved:"));
    assert!(view
        .get_eq_status()
        .contains("No confirmed applied EQ snapshot"));
    snapshot.eq.save_message = "Readback required; existing settings were preserved.".into();
    snapshot.eq.audio_message = "Output tuple refused; previous Applied profile retained.".into();
    c.present(&snapshot);
    assert!(view.get_eq_effective_status().contains("Readback required"));
    assert!(view
        .get_eq_effective_status()
        .contains("Output tuple refused"));
    assert!(view
        .get_eq_effective_status()
        .contains("previous Applied profile retained"));
}

#[test]
fn eq_deferred_coordinator_observes_status_only_changes_and_defers_hidden_work() {
    let (view, owner, c, mut snapshot) = setup();
    let old = crate::ui::eq_graph::tests::publication(
        &[(1000., 6., 1.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    let (old, _) = crate::ui::eq_graph_binding_tests::graph_receipt_fixture(old, 1);
    let mut saved = old.saved;
    let mut profile = saved.profiles.as_slice()[0].clone();
    profile.enabled = false;
    profile.revision = ProfileRevision::new(2).unwrap();
    let mut points = profile.points.clone().into_vec();
    points[0].gain_db = PointGainDb::new(-3.).unwrap();
    profile.points = BoundedVec::new(points).unwrap();
    saved.revision = DocumentRevision::new(2).unwrap();
    saved.profiles = BoundedVec::new(vec![profile.clone()]).unwrap();
    snapshot.eq.saved = Arc::new(saved.clone());
    snapshot.eq.desired = snapshot.eq.saved.clone();
    snapshot.eq.applied = old.applied.map(Arc::new);
    snapshot.eq.audio_message = "Unchanged owner status for projection memoization control.".into();
    let mut d = DeferredEqStatus {
        document: saved.revision,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    };
    snapshot.eq.deferred = Some(d);
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(view
        .get_eq_effective_status()
        .contains("EQ saved. Live update"));
    let main = view.get_eq_composite_path();
    let dashed = view.get_eq_disabled_preview_path();
    assert!(!main.is_empty() && !dashed.is_empty());
    assert!(
        view.get_eq_actual_path().is_empty(),
        "owner Applied DTO without coefficient proof cannot invent an overlay"
    );
    let gain = view.get_eq_gain_status();
    let formats = c.binding.gain_formats();
    let counters = c.binding.graph_counters();
    let intent = IntentStamp {
        revision: DspRevision::new(3).unwrap(),
        document: d.document,
        profile: d.profile,
        profile_revision: d.profile_revision,
        target: d.target,
    };
    for (state, expected) in [
        (
            DeferredStartState::StartupPending(intent),
            "native acceptance are pending",
        ),
        (
            DeferredStartState::StartupFailed {
                intent,
                reason: DspReason::NumericalFault,
            },
            "startup failed: numerical DSP fault",
        ),
    ] {
        d.start = state;
        snapshot.eq.deferred = Some(d);
        c.present(&snapshot); // All former memoization fields are identical.
        assert!(view.get_eq_effective_status().contains(expected));
        assert_eq!(view.get_eq_composite_path(), main);
        assert_eq!(view.get_eq_disabled_preview_path(), dashed);
        assert_eq!(view.get_eq_gain_status(), gain);
        assert_eq!(c.binding.gain_formats(), formats);
        assert_eq!(c.binding.graph_counters(), counters);
        assert!(view.get_eq_status().contains("Applied:"));
    }
    snapshot.eq.deferred = None;
    c.present(&snapshot);
    assert!(!view.get_eq_effective_status().contains("startup failed"));
    assert_eq!(c.binding.graph_counters(), counters);
    view.invoke_eq_close();
    let hidden = c.binding.graph_counters();
    d.start = DeferredStartState::AwaitingNewPlayback;
    snapshot.eq.deferred = Some(d);
    c.present(&snapshot);
    d.reason = LiveDeferralReason::Unqualified;
    snapshot.eq.deferred = Some(d);
    c.present(&snapshot);
    assert_eq!(c.binding.graph_counters(), hidden);
    assert_eq!(c.binding.gain_formats(), formats);
    view.invoke_eq_open();
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(view
        .get_eq_effective_status()
        .contains("not qualified for switching during playback"));
    assert_eq!(
        c.binding.graph_counters().0.preview_compiles,
        counters.0.preview_compiles
    );
    assert_eq!(
        c.binding.graph_counters().0.evaluations,
        counters.0.evaluations
    );
    let token = view.invoke_eq_begin("1".into(), 3);
    view.invoke_eq_edit(token.clone(), "-6".into());
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(view.get_eq_graph_draft());
    assert!(view.get_eq_graph_status().contains("Draft composite"));
    assert!(view.get_eq_actual_path().is_empty());
    assert_eq!(view.get_eq_gain_status(), gain);
    assert_eq!(*snapshot.eq.saved, saved);
    assert!(owner.admissions.borrow().is_empty());
    view.invoke_eq_cancel(token);
}

struct FakeOwner {
    processing_supported: Cell<bool>,
    document_admissions: RefCell<Vec<(ProcessingDocumentAction, DocumentRevision)>>,
    admissions: RefCell<Vec<(ProfileAction, DocumentRevision)>>,
    next_admission: Cell<Result<OperationToken, CommandAdmission>>,
    result: RefCell<Option<EqOperationStatus>>,
    takes: RefCell<Vec<OperationToken>>,
    take_error: Cell<Option<CommandAdmission>>,
    readbacks: RefCell<Vec<OperationToken>>,
}
impl Default for FakeOwner {
    fn default() -> Self {
        Self {
            processing_supported: Cell::new(false),
            document_admissions: RefCell::default(),
            admissions: RefCell::default(),
            next_admission: Cell::new(Ok(OperationToken::new(41).unwrap())),
            result: RefCell::default(),
            takes: RefCell::default(),
            take_error: Cell::new(None),
            readbacks: RefCell::default(),
        }
    }
}
impl Owner for FakeOwner {
    fn supports_processing_documents(&self) -> bool {
        self.processing_supported.get()
    }
    fn document_action(
        &self,
        action: ProcessingDocumentAction,
        revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission> {
        self.document_admissions
            .borrow_mut()
            .push((action, revision));
        self.next_admission.get()
    }
    fn action(
        &self,
        action: ProfileAction,
        revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission> {
        self.admissions.borrow_mut().push((action, revision));
        self.next_admission.get()
    }
    fn take(&self, token: OperationToken) -> Result<Option<EqOperationStatus>, CommandAdmission> {
        self.takes.borrow_mut().push(token);
        if let Some(error) = self.take_error.take() {
            return Err(error);
        }
        Ok(self.result.borrow_mut().take())
    }
    fn readback(&self, token: OperationToken) -> Result<(), CommandAdmission> {
        self.readbacks.borrow_mut().push(token);
        Ok(())
    }
}

#[test]
fn eq_coordinator_terminal_snapshot_busy_defers_close_until_consumed_once() {
    let (view, owner, c, mut snapshot) = setup();
    for phase in [
        EqOperationPhase::Saved,
        EqOperationPhase::NoChange,
        EqOperationPhase::Rejected,
        EqOperationPhase::Interrupted,
        EqOperationPhase::Superseded,
    ] {
        let before_actions = owner.admissions.borrow().len();
        let before_takes = owner.takes.borrow().len();
        preamp(&view, "1.23456789");
        let terminal = status(phase, Some(1));
        snapshot.eq.operations[0] = Some(terminal.clone());
        *owner.result.borrow_mut() = Some(terminal);
        for _ in 0..6 {
            owner.take_error.set(Some(CommandAdmission::Busy));
            c.present(&snapshot);
            assert!(c.state.borrow().pending.is_some());
            assert!(view.get_eq_pending());
        }
        view.invoke_eq_close();
        assert!(view.get_eq_visible());
        owner.take_error.set(Some(CommandAdmission::Busy));
        c.present(&snapshot);
        assert!(c.state.borrow().pending.is_some());
        assert!(view.get_eq_pending());
        c.present(&snapshot);
        assert!(c.state.borrow().pending.is_none());
        let durable = matches!(phase, EqOperationPhase::Saved | EqOperationPhase::NoChange);
        assert_eq!(view.get_eq_visible(), !durable);
        assert!(owner.result.borrow().is_none());
        if !durable {
            assert!(view.get_eq_draft(), "the rejected edit remains available");
            view.invoke_eq_close();
        }
        view.invoke_eq_open();
        assert!(view.get_eq_visible());
        assert!(!view.get_eq_pending());
        c.present(&snapshot);
        assert_eq!(owner.takes.borrow().len(), before_takes + 8);
        assert_eq!(owner.admissions.borrow().len(), before_actions + 1);
        assert!(view.get_eq_status().contains("No confirmed applied"));
    }
}
#[test]
fn eq_settings_notices_show_live_refusal_without_claiming_applied() {
    use slint::Model;
    let (view, owner, coordinator, mut snapshot) = setup();
    preamp(&view, "1.23456789");
    let operation = status(EqOperationPhase::Saved, Some(1));
    snapshot.eq.operations[0] = Some(operation.clone());
    *owner.result.borrow_mut() = Some(operation);
    let profile = snapshot.eq.saved.active_profile().unwrap();
    snapshot.eq.deferred = Some(DeferredEqStatus {
        document: snapshot.eq.saved.revision,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    });
    coordinator.present(&snapshot);
    let first = view.get_notification_rows().row_data(0).unwrap();
    assert!(first.text.starts_with("EQ saved. Live update"));
    assert!(first.error);
    assert_eq!(view.get_notification_rows().row_count(), 1);
    assert_eq!(view.get_eq_applied_frames(), "");
    coordinator.present(&snapshot);
    assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, first.id);

    snapshot.eq.apply_target = Some(EqApplyTarget {
        revision: snapshot.eq.saved.revision,
        generation: 4,
        source_session: 5,
        transport_action: 6,
    });
    coordinator.present(&snapshot);
    let actionable = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(actionable.id, first.id);
    assert_eq!(actionable.action, "Apply now");
    assert_eq!(actionable.action_token, "apply-eq:1:4:5:6");
    snapshot.eq.apply_target = None;
    snapshot.eq.applying_revision = Some(snapshot.eq.saved.revision);
    coordinator.present(&snapshot);
    let restarting = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(restarting.id, first.id);
    assert!(restarting.text.contains("Restarting playback"));
    assert!(restarting.action.is_empty());

    let profile = snapshot.eq.saved.active_profile().unwrap();
    let intent = IntentStamp {
        revision: DspRevision::new(1).unwrap(),
        document: snapshot.eq.saved.revision,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
    };
    snapshot.eq.deferred.as_mut().unwrap().start = DeferredStartState::StartupFailed {
        intent,
        reason: DspReason::ResourceLimit,
    };
    coordinator.present(&snapshot);
    let failed = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(failed.id, first.id);
    assert!(failed.error && failed.text.contains("could not start playback"));
    coordinator.present(&snapshot);
    assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, failed.id);

    snapshot.eq.deferred = None;
    snapshot.eq.processing_operation = Some(ProcessingOperationObservation {
        token: OperationToken::new(41).unwrap(),
        document: snapshot.eq.saved.revision,
        phase: ProcessingOperationPhase::Applied,
    });
    owner.processing_supported.set(true);
    coordinator.present(&snapshot);
    assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, failed.id,
        "an application operation phase cannot replace a native write receipt");
    owner.processing_supported.set(false);
    coordinator.present(&snapshot);
    let applied = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(applied.id, first.id);
    assert_eq!(applied.text, "EQ settings applied to playback.");
    assert!(!applied.error);
}

#[test]
fn repeated_eq_saves_replace_applied_text_without_replacing_the_notice_row() {
    use slint::Model;
    let (view, owner, coordinator, mut snapshot) = setup();
    let mut notice_id = None;
    for (raw_token, value) in [(41, "1.5"), (42, "2.5")] {
        let token = OperationToken::new(raw_token).unwrap();
        owner.next_admission.set(Ok(token));
        preamp(&view, value);
        let base = snapshot.eq.saved.revision;
        let saved = snapshot.eq.saved.apply_action(&owner.admissions.borrow().last().unwrap().0).unwrap();
        let document = saved.revision;
        snapshot.eq.saved = Arc::new(saved);
        snapshot.eq.desired = snapshot.eq.saved.clone();
        let operation = EqOperationStatus {
            token, base_revision: base, ..status(EqOperationPhase::Saved, Some(document.get()))
        };
        *owner.result.borrow_mut() = Some(operation.clone());
        snapshot.eq.operations[0] = Some(operation);
        snapshot.eq.processing_operation = None;
        snapshot.playback = None;
        coordinator.present(&snapshot);
        let saved = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(saved.text, EqNotice::WAITING_FOR_PLAYBACK_TEXT);
        assert_eq!(&saved.id, notice_id.get_or_insert_with(|| saved.id.clone()));

        snapshot.eq.processing_operation = Some(ProcessingOperationObservation {
            token, document, phase: ProcessingOperationPhase::AwaitingWrite,
        });
        coordinator.present(&snapshot);
        assert_eq!(view.get_notification_rows().row_data(0).unwrap().text, saved.text);

        snapshot.playback = Some(notice_playback(DeviceState::Playing));
        coordinator.present(&snapshot);
        let applying = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(view.get_notification_rows().row_count(), 1);
        assert!(applying.text.contains("Applying to playback"));
        assert_eq!(applying.id, saved.id);

        snapshot.eq.processing_operation = Some(ProcessingOperationObservation {
            token, document, phase: ProcessingOperationPhase::Applied,
        });
        coordinator.present(&snapshot);
        let applied = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(applied.id, applying.id);
        assert_eq!(applied.text, "EQ settings applied to playback.");
    }
}

#[test]
fn eq_notice_waits_for_play_or_resume_then_reports_real_progress_in_place() {
    use slint::Model;

    let (view, _, coordinator, mut snapshot) = setup();
    let document = snapshot.eq.saved.revision;
    coordinator.awaiting_application.set(Some(document));
    let observe = |phase| Some(ProcessingOperationObservation {
        token: OperationToken::new(41).unwrap(), document, phase,
    });
    let pending = |reason, kind| ProcessingOperationPhase::PendingUnsent {
        reason,
        watch: ProcessingProgressWatch { kind, sequence: 1 },
    };
    snapshot.eq.processing_operation = observe(pending(
        ProcessingPendingReason::SourceCoherence, ProcessingProgressKind::SourceReady,
    ));
    let row = || {
        let rows = view.get_notification_rows();
        assert_eq!(rows.row_count(), 1);
        rows.row_data(0).unwrap()
    };
    coordinator.present(&snapshot);
    let id = row().id;
    for state in [DeviceState::Stopped, DeviceState::Ended, DeviceState::Paused] {
        snapshot.playback = Some(notice_playback(state));
        coordinator.present(&snapshot);
        assert_eq!(row().text, EqNotice::WAITING_FOR_PLAYBACK_TEXT);
        assert_eq!(row().id, id);
    }

    // Play can be in source lookup before a device snapshot is available.
    snapshot.playback = None;
    snapshot.transport_stoppable = true;
    coordinator.present(&snapshot);
    assert!(row().text.contains("Applying to playback"));
    assert_eq!(row().id, id);

    // The original owner's explicit-Resume wait can precede device Pause.
    snapshot.playback = Some(notice_playback(DeviceState::Playing));
    snapshot.eq.processing_operation = observe(pending(
        ProcessingPendingReason::PausedUntilExplicitResume, ProcessingProgressKind::ExplicitResume,
    ));
    coordinator.present(&snapshot);
    assert_eq!(row().text, EqNotice::WAITING_FOR_PLAYBACK_TEXT);
    snapshot.playback = Some(notice_playback(DeviceState::Opening));
    snapshot.eq.processing_operation = observe(ProcessingOperationPhase::AwaitingWrite);
    coordinator.present(&snapshot);
    assert!(row().text.contains("Applying to playback"));
    assert_eq!(row().id, id);

    snapshot.transport_stoppable = false;
    snapshot.playback = Some(notice_playback(DeviceState::Stopped));
    snapshot.eq.processing_operation = observe(ProcessingOperationPhase::Interrupted);
    coordinator.present(&snapshot);
    assert!(row().text.contains("was interrupted"));
    snapshot.eq.processing_operation = None;
    coordinator.present(&snapshot);
    assert!(row().text.contains("was interrupted"));
    assert_eq!(row().id, id);
}

fn notice_playback(state: DeviceState) -> DeviceSnapshot {
    DeviceSnapshot {
        generation: 1,
        source_session: 1,
        duration_frames: Some(48000),
        source_sample_rate: 48000,
        device_generation: 1,
        state,
        position_frames: 0,
        played_position_frames: 0,
        requested_position_frames: None,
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
    }
}

#[test]
fn newer_durable_eq_document_revokes_old_notice_action_in_place() {
    use slint::Model;
    let (view, _, coordinator, mut snapshot) = setup();
    let document = snapshot.eq.saved.revision;
    let profile = snapshot.eq.saved.active_profile().unwrap();
    snapshot.eq.deferred = Some(DeferredEqStatus {
        document,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    });
    snapshot.eq.apply_target = Some(EqApplyTarget {
        revision: document,
        generation: 4,
        source_session: 5,
        transport_action: 6,
    });
    coordinator.awaiting_application.set(Some(document));
    coordinator.present(&snapshot);
    let deferred = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(deferred.action, "Apply now");

    Arc::make_mut(&mut snapshot.eq.saved).revision = DocumentRevision::new(2).unwrap();
    coordinator.present(&snapshot);
    let saved = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(saved.id, deferred.id);
    assert_eq!(saved.text, "Newer EQ settings saved.");
    assert!(saved.action.is_empty());
}

#[test]
fn a_late_eq_save_receipt_cannot_revoke_a_newer_apply_action() {
    use slint::Model;
    let (view, _, coordinator, mut snapshot) = setup();
    let older = snapshot.eq.saved.revision;
    let document = DocumentRevision::new(older.get() + 1).unwrap();
    Arc::make_mut(&mut snapshot.eq.saved).revision = document;
    snapshot.eq.desired = snapshot.eq.saved.clone();
    let profile = snapshot.eq.saved.active_profile().unwrap();
    snapshot.eq.deferred = Some(DeferredEqStatus {
        document,
        profile: profile.id,
        profile_revision: profile.revision,
        target: profile.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    });
    snapshot.eq.apply_target = Some(EqApplyTarget {
        revision: document, generation: 4, source_session: 5, transport_action: 6,
    });
    coordinator.awaiting_application.set(Some(document));
    coordinator.present(&snapshot);
    let before = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!(before.action, "Apply now");

    let late = status(EqOperationPhase::Saved, Some(older.get()));
    coordinator.present_save_notice(Some(&late), true, document);
    coordinator.present(&snapshot);
    let after = view.get_notification_rows().row_data(0).unwrap();
    assert_eq!((after.id, after.action_token, after.text), (before.id, before.action_token, before.text));
}

fn status(phase: EqOperationPhase, revision: Option<u64>) -> EqOperationStatus {
    EqOperationStatus {
        token: OperationToken::new(41).unwrap(),
        base_revision: DocumentRevision::new(1).unwrap(),
        document_revision: revision.map(|v| DocumentRevision::new(v).unwrap()),
        phase,
        failure: None,
        message: format!("Fixture {phase:?}").into(),
        dsp_state: None,
        owners_pending: false,
    }
}
fn setup() -> (MainWindow, Rc<FakeOwner>, Coordinator, ApplicationSnapshot) {
    let view = crate::ui::tests::isolated_component();
    let owner = Rc::new(FakeOwner::default());
    let coordinator = Coordinator::attach_owner(&view, owner.clone());
    let snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        ..Default::default()
    };
    coordinator.present(&snapshot);
    view.invoke_eq_open();
    (view, owner, coordinator, snapshot)
}

#[test]
fn eq_processing_document_root_keeps_submitted_latch_until_the_same_request_is_observed() {
    let (view, owner, c, snapshot) = setup();
    owner.processing_supported.set(true);
    c.present(&snapshot);
    assert!(view.get_eq_processing_edit_available());
    view.invoke_eq_processing_bypass_requested(true);
    assert_eq!(
        owner.document_admissions.borrow().as_slice(),
        &[(
            ProcessingDocumentAction::SetBypassed(true),
            DocumentRevision::new(1).unwrap()
        )]
    );
    assert!(c.state.borrow().processing.is_some());
    for _ in 0..4 {
        c.present(&snapshot);
    }
    assert!(!view.get_eq_processing_edit_available());
    assert!(!view.get_eq_processing_bypassed());
    view.invoke_eq_processing_bypass_requested(true);
    assert_eq!(owner.document_admissions.borrow().len(), 1);
    assert!(owner.admissions.borrow().is_empty());
}

#[test]
fn eq_processing_document_root_requires_consumed_terminal_save_and_keeps_actual_separate() {
    let (view, owner, c, mut snapshot) = setup();
    owner.processing_supported.set(true);
    c.present(&snapshot);
    view.invoke_eq_processing_bypass_requested(true);
    let terminal = status(EqOperationPhase::Saved, Some(2));
    let mut saved = (*snapshot.eq.saved).clone();
    saved.processing_bypassed = true;
    saved.revision = DocumentRevision::new(2).unwrap();
    snapshot.eq.saved = Arc::new(saved);
    snapshot.eq.desired = snapshot.eq.saved.clone();
    snapshot.eq.operations[0] = Some(terminal.clone());
    *owner.result.borrow_mut() = Some(terminal);
    owner.take_error.set(Some(CommandAdmission::Busy));
    c.present(&snapshot);
    assert!(c.state.borrow().processing.is_some());
    assert!(!view.get_eq_processing_edit_available());
    assert!(view.get_eq_processing_bypassed());
    assert!(view
        .get_eq_processing_status()
        .contains("no successful content-write receipt"));
    c.present(&snapshot);
    assert!(c.state.borrow().processing.is_none());
    assert!(view.get_eq_processing_edit_available());
    let takes = owner.takes.borrow().len();
    c.present(&snapshot);
    assert_eq!(owner.takes.borrow().len(), takes);
    assert_eq!(owner.document_admissions.borrow().len(), 1);
    assert!(owner.result.borrow().is_none());
}

#[test]
fn eq_processing_document_uncertainty_uses_original_readback_without_replacement_replay() {
    let (view, owner, c, mut snapshot) = setup();
    owner.processing_supported.set(true);
    c.present(&snapshot);
    view.invoke_eq_processing_bypass_requested(true);
    snapshot.eq.operations[0] = Some(status(EqOperationPhase::Uncertain, Some(2)));
    c.present(&snapshot);
    assert!(view.get_eq_readback_available());
    assert!(!view.get_eq_processing_edit_available());
    view.invoke_eq_retry_readback();
    assert_eq!(
        owner.readbacks.borrow().as_slice(),
        &[OperationToken::new(41).unwrap()]
    );
    assert_eq!(owner.document_admissions.borrow().len(), 1);
    assert!(c.state.borrow().processing.is_some());
    assert!(!view.get_eq_processing_bypassed());
}

#[test]
fn eq_coordinator_initial_saved_popup_lifecycle_keeps_preview_across_first_owner_poll() {
    use slint::platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        EventLoopProxy, Platform,
    };
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
    };
    use std::{sync::mpsc, time::{Duration, Instant}};
    type Event = Box<dyn FnOnce() + Send>;
    struct Proxy(mpsc::Sender<Event>);
    impl EventLoopProxy for Proxy {
        fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
            Ok(())
        }
        fn invoke_from_event_loop(&self, event: Event) -> Result<(), slint::EventLoopError> {
            self.0
                .send(event)
                .map_err(|_| slint::EventLoopError::EventLoopTerminated)
        }
    }
    struct LifecyclePlatform {
        clock: Rc<Cell<Duration>>,
        send: mpsc::Sender<Event>,
    }
    impl Platform for LifecyclePlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.clock.get()
        }
        fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
            Some(Box::new(Proxy(self.send.clone())))
        }
    }
    fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item.is_visible()
            && !item.supported_accessibility_actions().is_empty()
            && item
            .accessible_string_property(AccessibleStringProperty::Label)
            .as_deref()
            == Some(label)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            if let Some(found) = find(item.clone(), label) {
                return Some(found);
            }
            child = item.next_sibling();
        }
        None
    }
    fn invoke(view: &MainWindow, label: &str) {
        find(
            ItemRc::new_root(WindowInner::from_pub(view.window()).component()),
            label,
        )
        .unwrap_or_else(|| panic!("missing real control: {label}"))
        .accessible_action(&AccessibilityAction::Default);
    }
    let clock = Rc::new(Cell::new(Duration::ZERO));
    let (send, receive) = mpsc::channel::<Event>();
    slint::platform::set_platform(Box::new(LifecyclePlatform {
        clock: clock.clone(),
        send,
    }))
    .unwrap();
    // Actual component button/timers/worker event delivery; no graph helper,
    // direct graph callback, manual coefficient injection or desktop window.
    for after_dispatch in [true, false] {
        for enabled in [true, false] {
            let view = MainWindow::new().unwrap();
            let owner = Rc::new(FakeOwner::default());
            let c = Rc::new(Coordinator::attach_owner(&view, owner.clone()));
            let mut saved = EqDocument::default();
            let mut profile = EqProfile::flat(
                ProfileId::new(2).unwrap(),
                ProfileName::new("QA Unicode 音楽").unwrap(),
            );
            profile.revision = ProfileRevision::new(4).unwrap();
            profile.enabled = enabled;
            profile.preamp_applied_db = PreampDb::new(0.123456789123).unwrap();
            profile.preamp_without_db = PreampDb::new(-0.23456789123).unwrap();
            profile.points = BoundedVec::new(
                [(1, 1000.123456789123, -3.), (2, 3000., -0.123456789123)]
                    .into_iter()
                    .map(|(id, hz, gain)| EqPoint {
                        id: PointId::new(id).unwrap(),
                        frequency_hz: FrequencyHz::new(hz).unwrap(),
                        gain_db: PointGainDb::new(gain).unwrap(),
                        q: QualityFactor::new(1.000000000123).unwrap(),
                    })
                    .collect(),
            )
            .unwrap();
            saved.revision = DocumentRevision::new(4).unwrap();
            saved.active_profile_id = profile.id;
            saved.next_profile_id = ProfileId::new(4).unwrap();
            saved.next_point_id = PointId::new(3).unwrap();
            saved.profiles =
                BoundedVec::new(vec![saved.profiles.as_slice()[0].clone(), profile]).unwrap();
            let snapshot = Rc::new(RefCell::new(ApplicationSnapshot {
                state: ApplicationState::Ready,
                ..Default::default()
            }));
            snapshot.borrow_mut().eq.saved = Arc::new(saved.clone());
            snapshot.borrow_mut().eq.desired = Arc::new(saved.clone());
            c.present(&snapshot.borrow()); // Initial Ready projection while hidden.
            view.set_ready(true);
            view.show().unwrap();
            view.window().set_size(slint::LogicalSize::new(1280., 800.));
            view.set_shown_scene(view.get_target_scene());
            let _ = view.window().take_snapshot().unwrap();
            let lifecycle = slint::Timer::default();
            let owner_tick = c.clone();
            let owner_snapshot = snapshot.clone();
            lifecycle.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(100),
                move || {
                    owner_tick.present(&owner_snapshot.borrow());
                },
            );
            let base = clock.get();
            let tick = |millis| {
                clock.set(base + Duration::from_millis(millis));
                slint::platform::update_timers_and_animations();
            };
            if !after_dispatch {
                tick(99);
            }
            invoke(&view, "Equalizer and ReplayGain");
            slint::platform::update_timers_and_animations();
            assert!(view.get_eq_visible());
            assert_eq!(view.get_eq_profile_control_index(), 1);
            assert_eq!(view.get_eq_profile_control_value(), "QA Unicode 音楽");
            if after_dispatch {
                tick(16); // Actual Binding single-shot dispatches the first preview.
                let queued = receive
                    .recv_timeout(Duration::from_secs(3))
                    .expect("first worker posts a real UI event");
                tick(100); // First owner poll races the queued completion.
                queued();
                tick(116); // Settle any accidentally scheduled replacement too.
            } else {
                tick(100); // First owner poll precedes the display-frame timer.
                tick(115);
                receive
                    .recv_timeout(Duration::from_secs(3))
                    .expect("first worker event")();
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while view.get_eq_composite_path().is_empty() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let Ok(event) = receive.recv_timeout(remaining) else {
                    break;
                };
                event();
            }
            assert!(
                !view.get_eq_composite_path().is_empty(),
                "N4: initial Saved graph stayed markers-only: after_dispatch={after_dispatch}, enabled={enabled}: {}",
                view.get_eq_graph_status()
            );
            assert!(view
                .get_eq_graph_status()
                .contains("Saved EQ preview composite"));
            assert!(!view.get_eq_graph_status().contains("markers only"));
            assert!(view.get_eq_actual_path().is_empty());
            assert_eq!(!view.get_eq_disabled_preview_path().is_empty(), !enabled);
            let settled = c.binding.graph_counters();
            assert_eq!(
                settled.0.preview_compiles,
                if enabled { 1 } else { 2 },
                "the first owner poll must preserve the original preview work"
            );
            assert_eq!(settled.1, 1, "one composite path publication");
            for i in 2..6 {
                tick(i * 100);
            }
            for event in receive.try_iter() {
                event();
            }
            assert_eq!(c.binding.graph_counters(), settled);
            invoke(&view, "Close equalizer");
            assert!(!view.get_eq_visible());
            let hidden = c.binding.graph_counters();
            for i in 6..10 {
                tick(i * 100);
            }
            for event in receive.try_iter() {
                event();
            }
            assert_eq!(c.binding.graph_counters(), hidden);
            assert!(owner.admissions.borrow().is_empty());
            assert_eq!(
                *snapshot.borrow().eq.saved,
                saved,
                "hydration preserves exact durable values"
            );
            lifecycle.stop();
            view.hide().unwrap();
            drop(c);
            drop(view);
            tick(1000);
        }
    }
}

#[test]
fn eq_coordinator_stopped_disabled_draft_preview_uses_p_without_owner_save_or_applied() {
    let (view, owner, c, mut snapshot) = setup();
    let source = crate::ui::eq_graph::tests::publication(
        &[(1000., 6., 1.), (15000., 3., 2.)],
        kouphonic::pcm::Precision::F32,
        48000,
        false,
    );
    let mut saved = (*snapshot.eq.saved).clone();
    let mut profile = saved.profiles.as_slice()[0].clone();
    saved.revision = DocumentRevision::new(2).unwrap();
    profile.revision = ProfileRevision::new(2).unwrap();
    profile.points = source.intent.shape.points;
    saved.profiles = BoundedVec::new(vec![profile]).unwrap();
    saved.next_point_id = PointId::new(3).unwrap();
    snapshot.eq.saved = Arc::new(saved.clone());
    snapshot.eq.desired = snapshot.eq.saved.clone();
    c.present(&snapshot);
    c.binding.finish_graph_test();
    let flat = view.get_eq_composite_path();
    let dashed = view.get_eq_disabled_preview_path();
    assert!(!flat.is_empty() && !dashed.is_empty());
    assert_ne!(flat, dashed);
    assert!(view.get_eq_actual_path().is_empty());
    assert!(view
        .get_eq_graph_status()
        .contains("actual output may differ"));
    assert!(view
        .get_eq_graph_status()
        .contains("Display preview; not Applied"));
    let cold = c.binding.graph_counters();
    assert_eq!(
        cold.0.preview_compiles, 2,
        "disabled plus separately enabled response, without certificates"
    );
    let token = view.invoke_eq_begin("1".into(), 3);
    for value in ["7", "8", "9"] {
        view.invoke_eq_edit(token.clone(), value.into());
    }
    assert_eq!(
        c.binding.graph_counters().0,
        cold.0,
        "coefficient work and sampling wait for one display frame"
    );
    assert_eq!(
        c.binding.graph_counters().1,
        cold.1,
        "selection highlighting does not rebuild the composite path"
    );
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(view.get_eq_graph_draft());
    assert_ne!(view.get_eq_disabled_preview_path(), dashed);
    assert_eq!(view.get_eq_composite_path(), flat);
    assert!(view.get_eq_actual_path().is_empty());
    assert_eq!(
        c.binding.graph_counters().0.preview_compiles,
        cold.0.preview_compiles + 2
    );
    assert!(
        owner.admissions.borrow().is_empty(),
        "preview compilation must never submit a profile save"
    );
    assert_eq!(*snapshot.eq.saved, saved);
    view.invoke_eq_cancel(token);
    c.binding
        .set_preview_tuple(24000, kouphonic::pcm::Precision::F64);
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(view.get_eq_graph_status().contains("24000 Hz, f64"));
    assert!(!view
        .get_eq_graph_status()
        .contains("actual output may differ"));
    let finished = c.binding.graph_counters();
    view.invoke_eq_close();
    for _ in 0..20 {
        c.present(&snapshot);
    }
    c.binding.finish_graph_test();
    assert_eq!(
        c.binding.graph_counters(),
        finished,
        "hidden owner polls do no compilation or sampling"
    );
}

#[test]
fn eq_coordinator_application_default_projection_is_not_an_applied_curve_and_hidden_does_no_work() {
    let (view, _owner, c, snapshot) = setup();
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(!view.get_eq_composite_path().is_empty());
    assert!(view.get_eq_actual_path().is_empty());
    assert!(view
        .get_eq_graph_status()
        .contains("Display preview; not Applied"));
    let before = c.binding.graph_counters();
    for _ in 0..50 {
        c.present(&snapshot);
    }
    c.binding.finish_graph_test();
    assert_eq!(c.binding.graph_counters(), before);
    view.invoke_eq_close();
    assert!(!view.get_eq_visible());
    for _ in 0..50 {
        c.present(&snapshot);
    }
    c.binding.finish_graph_test();
    assert_eq!(c.binding.graph_counters(), before);
    println!("default actual Application projection, visible/hidden 50 polls each: {before:?}");
}

#[test]
fn eq_coordinator_retains_only_matching_rounded_preview_across_scalar_revision_and_draft() {
    let (view, _owner, c, mut snapshot) = setup();
    let p = crate::ui::eq_graph::tests::publication(
        &[(300., 6., 2.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    // Actual P response plus synthetic UI cache only. This is intentionally not
    // an I-created EqCoefficientProjection or an Applied output receipt.
    *c.candidate_response.borrow_mut() = Some(ResponseCopy {
        geometry: Weak::new(),
        profile: p.intent.shape.profile,
        response: p.saved_or_draft.unwrap(),
    });
    let mut doc = (*snapshot.eq.saved).clone();
    let mut profile = doc.profiles.as_slice()[0].clone();
    doc.revision = DocumentRevision::new(2).unwrap();
    profile.enabled = true;
    profile.points = p.intent.shape.points;
    doc.next_point_id = PointId::new(2).unwrap();
    doc.profiles = BoundedVec::new(vec![profile.clone()]).unwrap();
    snapshot.eq.saved = Arc::new(doc.clone());
    snapshot.eq.desired = snapshot.eq.saved.clone();
    c.present(&snapshot);
    c.binding.finish_graph_test();
    let main = view.get_eq_composite_path();
    let initial = c.binding.graph_counters();
    assert!(!main.is_empty());
    assert!(view.get_eq_actual_path().is_empty());
    assert!(view
        .get_eq_graph_status()
        .contains("retained coefficient preview"));
    assert!(!view
        .get_eq_graph_status()
        .contains("Compiler candidate response"));
    profile.revision = ProfileRevision::new(3).unwrap();
    profile.preamp_applied_db = PreampDb::new(1.25).unwrap();
    doc.revision = DocumentRevision::new(3).unwrap();
    doc.profiles = BoundedVec::new(vec![profile]).unwrap();
    snapshot.eq.saved = Arc::new(doc);
    snapshot.eq.desired = snapshot.eq.saved.clone();
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert_eq!(view.get_eq_composite_path(), main);
    assert_eq!(c.binding.graph_counters(), initial);
    let token = view.invoke_eq_begin("1".into(), 2);
    view.invoke_eq_edit(token.clone(), "301".into());
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!(
        !view.get_eq_composite_path().is_empty(),
        "changed draft receives fresh P display coefficients"
    );
    assert_ne!(
        view.get_eq_composite_path(),
        main,
        "old response cannot become a changed draft"
    );
    assert!(view.get_eq_graph_status().contains("Draft"));
    assert!(view.get_eq_actual_path().is_empty());
    assert!(c.binding.graph_counters().0.evaluations > initial.0.evaluations);
    let draft = c.binding.graph_counters();
    view.invoke_eq_cancel(token);
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert_eq!(view.get_eq_composite_path(), main);
    assert!(c.binding.graph_counters().0.evaluations >= draft.0.evaluations);
    assert_eq!(
        c.binding.graph_counters().0.preview_compiles,
        draft.0.preview_compiles,
        "restored saved P coefficients are reused without design"
    );
    println!(
        "retained response before={initial:?}, restored={:?}; no fabricated candidate or Applied",
        c.binding.graph_counters()
    );
}
fn preamp(view: &MainWindow, text: &str) -> slint::SharedString {
    let token = view.invoke_eq_begin("".into(), 0);
    view.invoke_eq_edit(token.clone(), text.into());
    view.invoke_eq_finish(token.clone(), false);
    token
}

#[test]
fn eq_coordinator_canonical_span_refresh_cannot_invent_a_coefficient_receipt() {
    let (view, _owner, c, mut snapshot) = setup();
    let p = crate::ui::eq_graph::tests::publication(
        &[(300., 6., 2.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    let (owner, publication) = crate::ui::eq_graph_binding_tests::graph_receipt_fixture(p, 1);
    let mut saved = owner.saved;
    saved.revision = DocumentRevision::new(2).unwrap();
    snapshot.eq.saved = Arc::new(saved);
    snapshot.eq.desired = snapshot.eq.saved.clone();
    snapshot.eq.applied = owner.applied.map(Arc::new);
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!((view.get_eq_applied_frames().as_str() == "16"));
    assert!(view.get_eq_actual_path().is_empty());
    // A synthetic legacy binding publication exercises the negative fence,
    // without constructing or claiming an I-produced coefficient projection.
    assert_eq!(
        c.binding.inject_graph(publication),
        Err(crate::ui::eq_graph::GraphError::Identity),
        "an unpaired legacy coefficient publication must be refused"
    );
    c.binding.finish_graph_test();
    assert!(
        view.get_eq_actual_path().is_empty(),
        "legacy graph injection has no paired processing receipt"
    );
    let main = view.get_eq_composite_path();
    let before = c.binding.graph_counters();
    let mut applied = (**snapshot.eq.applied.as_ref().unwrap()).clone();
    applied.accepted_span.span.frames = 32;
    snapshot.eq.applied = Some(Arc::new(applied));
    c.present(&snapshot);
    c.binding.finish_graph_test();
    assert!((view.get_eq_applied_frames().as_str() == "32"));
    assert!(
        view.get_eq_actual_path().is_empty(),
        "canonical DTO alone is not a coefficient receipt"
    );
    assert_eq!(view.get_eq_composite_path(), main);
    assert_eq!(c.binding.graph_counters(), before);
}

library_fixture_tests! {
    #[test]
    fn root_processing_pair_requires_current_output_and_full_document_identity() {
        use slint::Model;
        use std::num::NonZeroU64;
        let (view, owner, coordinator, mut snapshot) = setup();
        owner.processing_supported.set(true);
        let (geometry, compiled) = crate::ui::eq_graph::tests::publication_with_coefficients(
            &[(1000., 6., 1.)], kouphonic::pcm::Precision::F32, 48000, true,
        );
        let (model, _) = crate::ui::eq_graph_binding_tests::graph_receipt_fixture(geometry, 1);
        let applied = model.applied.unwrap();
        let key = Arc::new(applied.key.clone());
        let intent = ProcessingIntent::capture(&model.saved, key.dsp_revision).unwrap();
        let span = applied.accepted_span.span;
        let transaction = NativeTransactionId::new(
            NonZeroU64::new(key.identity.output_epoch).unwrap(),
            NonZeroU64::new(key.identity.device_generation).unwrap(),
            NonZeroU64::new(1).unwrap(),
        );
        let extent = NativeTransactionExtent::new(transaction, span).unwrap();
        let content = ContentWriteSpan::new(extent, key.identity, span, span).unwrap();
        let observation = ProcessingWriteObservation::new(
            content, intent, RepresentationIncarnation::new(NonZeroU64::new(1).unwrap()),
            SourceBindingSerial::new(1).unwrap(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered),
        ).unwrap();
        snapshot.eq.processing_applied = Some(observation);
        snapshot.eq.processing_applied_key = Some(key.clone());
        snapshot.eq.saved = Arc::new(model.saved);
        snapshot.eq.desired = snapshot.eq.saved.clone();
        snapshot.eq.coefficients = kouphonic::application::EqCoefficientProjection::test_applied(&applied, &compiled);
        snapshot.eq.applied = Some(Arc::new(applied));
        coordinator.present_eq(&snapshot.eq);
        coordinator.binding.finish_graph_test();
        assert!(view.get_eq_actual_path().is_empty());
        assert!(coordinator.current_processing_pair(&snapshot.eq).is_none(), "no current output");
        coordinator.awaiting_application.set(Some(key.document_revision));
        coordinator.present_apply_notice(&snapshot.eq);
        let applied = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(applied.text, "EQ settings applied to playback.",
            "the output can finish between polls after an authenticated write");
        let output = (
            key.identity.output_epoch, key.identity.device_generation,
            key.identity.source_generation, key.rate, u64::from(key.layout.mask()),
        );
        coordinator.current_output.set(Some(output));
        assert!(coordinator.current_processing_pair(&snapshot.eq).is_some());
        coordinator.present_eq(&snapshot.eq);
        coordinator.binding.finish_graph_test();
        assert!(!view.get_eq_actual_path().is_empty(),
            "the same coefficient receipt must be projected once the output matches");
        for field in 0..5 {
            let mut wrong = output;
            match field {
                0 => wrong.0 += 1,
                1 => wrong.1 += 1,
                2 => wrong.2 += 1,
                3 => wrong.3 += 1,
                _ => wrong.4 ^= 1,
            }
            coordinator.current_output.set(Some(wrong));
            assert!(coordinator.current_processing_pair(&snapshot.eq).is_none(), "output field={field}");
        }
        coordinator.present_eq(&snapshot.eq);
        coordinator.binding.finish_graph_test();
        assert!(view.get_eq_actual_path().is_empty());
        coordinator.current_output.set(Some(output));
        coordinator.present_eq(&snapshot.eq);
        coordinator.binding.finish_graph_test();
        assert!(!view.get_eq_actual_path().is_empty(),
            "the same receipt remains usable if its matching output becomes current again");
        let mut wrong_key = (*key).clone();
        wrong_key.document_revision = DocumentRevision::new(2).unwrap();
        snapshot.eq.processing_applied_key = Some(Arc::new(wrong_key));
        assert!(coordinator.current_processing_pair(&snapshot.eq).is_none(), "same source but foreign intent");
        snapshot.eq.processing_applied_key = None;
        assert!(coordinator.current_processing_pair(&snapshot.eq).is_none(), "receipt without full effective key");
    }
}

#[test]
fn eq_coordinator_maps_tokens_and_holds_early_terminal_until_saved_publication_without_applied() {
    let (view, owner, c, mut snapshot) = setup();
    let token = preamp(&view, "1.23456789123");
    assert_eq!(token.as_str(), "1");
    assert_eq!(owner.admissions.borrow().len(), 1);
    assert!(
        matches!(&owner.admissions.borrow()[0],(ProfileAction::SetPreamp{value,..},r) if value.get()==1.23456789123 && r.get()==1)
    );
    *owner.result.borrow_mut() = Some(status(EqOperationPhase::Saved, Some(2)));
    c.present(&snapshot);
    assert!(view.get_eq_pending());
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert_eq!(
        owner.takes.borrow().as_slice(),
        &[OperationToken::new(41).unwrap()]
    );
    c.present(&snapshot);
    assert_eq!(
        owner.takes.borrow().len(),
        1,
        "taken result must remain in the single retained UI slot"
    );
    let mut doc = (*snapshot.eq.saved).clone();
    doc.revision = DocumentRevision::new(2).unwrap();
    snapshot.eq.saved = Arc::new(doc);
    snapshot.eq.desired = snapshot.eq.saved.clone();
    c.present(&snapshot);
    assert!(!view.get_eq_pending());
    assert!((view.get_eq_saved_revision().as_str() == "2"));
    assert!(view.get_eq_status().contains("No confirmed applied"));
    view.invoke_eq_finish(token, true);
    c.present(&snapshot);
    assert_eq!(owner.admissions.borrow().len(), 1);
}

#[test]
fn eq_coordinator_uncertain_requires_explicit_same_owner_token_readback_and_rejection_keeps_draft()
{
    use slint::Model;
    let (view, owner, c, mut snapshot) = setup();
    preamp(&view, "2.123456789123");
    snapshot.eq.operations[0] = Some(status(EqOperationPhase::Uncertain, Some(2)));
    c.present(&snapshot);
    assert!(view.get_eq_pending());
    assert!(view.get_eq_readback_available());
    c.present(&snapshot);
    assert!(owner.readbacks.borrow().is_empty());
    view.invoke_eq_retry_readback();
    assert_eq!(
        owner.readbacks.borrow().as_slice(),
        &[OperationToken::new(41).unwrap()]
    );
    assert_eq!(
        owner.admissions.borrow().len(),
        1,
        "readback is not another replacement/action"
    );
    c.present(&snapshot);
    assert_eq!(
        owner.readbacks.borrow().len(),
        1,
        "snapshot cannot retry readback"
    );
    let mut rejection = status(EqOperationPhase::Rejected, Some(2));
    rejection.failure = Some(SaveFailure::Storage);
    *owner.result.borrow_mut() = Some(rejection);
    c.present(&snapshot);
    assert!(!view.get_eq_pending());
    assert!(!view.get_eq_readback_available());
    assert_eq!(
        view.get_eq_scalars().row_data(0).unwrap().text.as_str(),
        "2.123456789123"
    );
    assert!((view.get_eq_saved_revision().as_str() == "1"));
}

#[test]
fn eq_coordinator_busy_keeps_exact_unsent_draft_and_startup_does_not_publish_default_as_loaded() {
    use slint::Model;
    let view = crate::ui::tests::isolated_component();
    let owner = Rc::new(FakeOwner::default());
    let c = Coordinator::attach_owner(&view, owner.clone());
    c.present(&ApplicationSnapshot::default());
    view.invoke_eq_open();
    assert!(!view.get_eq_available());
    let snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        ..Default::default()
    };
    c.present(&snapshot);
    owner.next_admission.set(Err(CommandAdmission::Busy));
    let token = preamp(&view, "3.123456789123");
    assert!(!view.get_eq_pending());
    assert_eq!(
        view.get_eq_scalars().row_data(0).unwrap().text.as_str(),
        "3.123456789123"
    );
    c.present(&snapshot);
    assert_eq!(owner.admissions.borrow().len(), 1, "no automatic replay");
    owner
        .next_admission
        .set(Ok(OperationToken::new(41).unwrap()));
    view.invoke_eq_finish(token, false);
    assert!(view.get_eq_pending());
    assert_eq!(owner.admissions.borrow().len(), 2);
}

#[test]
fn eq_coordinator_nochange_releases_ui_without_new_revision_or_fabricated_audio_receipt() {
    let (view, owner, c, snapshot) = setup();
    preamp(&view, "1");
    *owner.result.borrow_mut() = Some(status(EqOperationPhase::NoChange, Some(1)));
    c.present(&snapshot);
    assert!(!view.get_eq_pending());
    assert!((view.get_eq_saved_revision().as_str() == "1"));
    assert!(view.get_eq_status().contains("No confirmed applied"));
    assert!(c.state.borrow().pending.is_none());
}

#[test]
fn recovery_profile_dialog_direct_callbacks_preserve_draft_and_never_submit_owner() {
    for kind in [1,2,3] {
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(move || {
        let (view,owner,c,mut snapshot)=setup();
        let saved=snapshot.eq.saved.apply_action(&ProfileAction::New).unwrap();
        snapshot.eq.saved=Arc::new(saved.clone());snapshot.eq.desired=Arc::new(saved);
        c.present(&snapshot);
        view.invoke_eq_action(kind,"".into());
        assert_eq!(view.get_eq_dialog(),kind);
        if kind!=2 {view.invoke_eq_name_edited("Retained profile draft 音".into());}
        if kind==3 {view.invoke_eq_dialog_copy_edited(true);}
        let name=view.get_eq_dialog_name();let copy=view.get_eq_dialog_copy_current();
        view.set_collection_recovery_notice("Recovery covers profile dialog".into());
        view.invoke_eq_name_edited("Changed under cover".into());view.invoke_eq_dialog_copy_edited(!copy);
        view.invoke_eq_dialog_create();view.invoke_eq_action(10,"".into());view.invoke_eq_action(12,"".into());view.invoke_eq_action(13,"".into());view.invoke_eq_close();
        assert!(owner.admissions.borrow().is_empty());assert!(c.state.borrow().pending.is_none());
        assert_eq!(view.get_eq_dialog(),kind);assert_eq!(view.get_eq_dialog_name(),name);assert_eq!(view.get_eq_dialog_copy_current(),copy);
        view.invoke_dismiss_collection_recovery();
        if kind==3 {view.invoke_eq_dialog_create();}else{view.invoke_eq_action(if kind==1 {10}else{12},"".into());}
        assert_eq!(owner.admissions.borrow().len(),1,"the retained explicit confirmation remains usable");
        c.binding.finish_graph_test();
        }).unwrap().join().unwrap();
    }
}

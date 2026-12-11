// GPL-3.0-only. Included in the existing Kouphonic binary unit target.
use super::*;

fn deferred(v: &EditorViewModel) -> DeferredEqStatus {
    let p = v
        .saved
        .profiles
        .as_slice()
        .iter()
        .find(|p| p.id == v.saved.active_profile_id)
        .unwrap();
    DeferredEqStatus {
        document: v.saved.revision,
        profile: p.id,
        profile_revision: p.revision,
        target: p.target_loudness,
        reason: LiveDeferralReason::ResourceLimit,
        last_admitted: None,
        start: DeferredStartState::AwaitingNewPlayback,
    }
}
#[test]
fn eq_deferred_editor_distinguishes_live_refusal_startup_progress_failure_and_disabled_saved() {
    let mut v = view(0);
    let owner_text = v.effective_status.clone();
    let mut d = deferred(&v);
    let intent = IntentStamp {
        revision: DspRevision::new(4).unwrap(),
        document: d.document,
        profile: d.profile,
        profile_revision: d.profile_revision,
        target: d.target,
    };
    let mut e = Editor::new(OperationToken::new(1).unwrap());
    for (start, reason, expected) in [
        (
            DeferredStartState::AwaitingNewPlayback,
            LiveDeferralReason::ResourceLimit,
            "high-load configuration",
        ),
        (
            DeferredStartState::AwaitingNewPlayback,
            LiveDeferralReason::Unqualified,
            "not qualified for switching",
        ),
        (
            DeferredStartState::StartupPending(intent),
            LiveDeferralReason::Unqualified,
            "native acceptance are pending",
        ),
        (
            DeferredStartState::StartupFailed {
                intent,
                reason: DspReason::NumericalFault,
            },
            LiveDeferralReason::Unqualified,
            "startup failed: numerical DSP fault",
        ),
    ] {
        d.start = start;
        d.reason = reason;
        v.deferred = Some(d);
        e.publish(v.clone(), None, &mut |_| {
            panic!("presentation must not submit")
        });
        let text = e.effective_status();
        assert!(text.contains(expected), "{text}");
        assert!(text.ends_with(&owner_text));
        assert!(text.len() < 700);
        assert!(!e.view().unwrap().saved.profiles.as_slice()[0].enabled);
        if start == DeferredStartState::AwaitingNewPlayback {
            for boundary in [
                "Play after Stop/end",
                "start a track manually",
                "Pause/Resume, seek and automatic Next",
                "Startup qualification is required",
            ] {
                assert!(text.contains(boundary), "{text}");
            }
        } else {
            assert!(!text.contains("Saved settings await"));
        }
        assert!(!text.contains("will be applied"));
        assert!(e.status().contains("No confirmed applied"));
    }
    v.deferred = None;
    e.publish(v.clone(), None, &mut |_| panic!("no submit"));
    assert_eq!(e.effective_status(), owner_text);
}
#[test]
fn eq_deferred_editor_refuses_stale_saved_identity_and_wrong_startup_capture() {
    let mut v = view(0);
    let d = deferred(&v);
    let exact = IntentStamp {
        revision: DspRevision::new(4).unwrap(),
        document: d.document,
        profile: d.profile,
        profile_revision: d.profile_revision,
        target: d.target,
    };
    for field in 0..9 {
        let mut stale = d;
        let mut intent = exact;
        match field {
            0 => stale.document = DocumentRevision::new(99).unwrap(),
            1 => stale.profile = ProfileId::new(99).unwrap(),
            2 => stale.profile_revision = ProfileRevision::new(99).unwrap(),
            3 => stale.target = TargetLoudness::Minus23Lufs,
            4 => intent.document = DocumentRevision::new(99).unwrap(),
            5 => intent.profile = ProfileId::new(99).unwrap(),
            6 => intent.profile_revision = ProfileRevision::new(99).unwrap(),
            7 | 8 => intent.target = TargetLoudness::Minus23Lufs,
            _ => unreachable!(),
        }
        if field >= 4 {
            stale.start = if field == 8 {
                DeferredStartState::StartupFailed {
                    intent,
                    reason: DspReason::Busy,
                }
            } else {
                DeferredStartState::StartupPending(intent)
            };
        }
        v.deferred = Some(stale);
        let mut e = Editor::new(OperationToken::new(1).unwrap());
        e.publish(v.clone(), None, &mut |_| panic!("no submit"));
        assert_eq!(
            e.effective_status(),
            v.effective_status,
            "stale field {field}"
        );
    }
}

fn view(points: usize) -> EditorViewModel {
    let mut saved = EqDocument::default();
    let mut p = saved.profiles.as_slice()[0].clone();
    for i in 0..points {
        p.points
            .try_push(EqPoint {
                id: PointId::new(i as u64 + 1).unwrap(),
                frequency_hz: FrequencyHz::new(if i == 0 { 1000.123456789123 } else { 1000. })
                    .unwrap(),
                gain_db: PointGainDb::new(0.).unwrap(),
                q: QualityFactor::new(1.000000000123).unwrap(),
            })
            .unwrap();
    }
    saved.profiles = BoundedVec::new(vec![p]).unwrap();
    saved.next_point_id = PointId::new(points as u64 + 1).unwrap();
    EditorViewModel {
        saved,
        dsp: None,
        applied: None,
        deferred: None,
        effective_status: "No gain receipt.".into(),
    }
}
fn editor(points: usize) -> Editor {
    let mut e = Editor::new(OperationToken::new(100).unwrap());
    e.publish(view(points), None, &mut |_| panic!("unexpected submit"));
    e.open();
    e
}
fn point_field(field: PointField) -> Field {
    Field::Point(PointId::new(1).unwrap(), field)
}
fn saved(e: &mut Editor, op: &ProfileOperation, change: impl FnOnce(&mut EqDocument)) {
    let mut v = e.view().unwrap().clone();
    v.saved.revision = DocumentRevision::new(v.saved.revision.get() + 1).unwrap();
    change(&mut v.saved);
    let result = SaveResult {
        token: op.token,
        document_revision: v.saved.revision,
        disposition: SaveDisposition::Durable,
    };
    e.publish(v, Some(&result), &mut |_| Admission::Accepted);
}

#[test]
fn eq_editor_exact_focus_round_trip_is_noop_for_all_scalar_fields() {
    let mut e = editor(1);
    for field in [
        point_field(PointField::Frequency),
        point_field(PointField::Gain),
        point_field(PointField::Q),
        Field::Preamp(PreampBranch::Applied),
        Field::Preamp(PreampBranch::WithoutGain),
    ] {
        let original = e.scalar(field).unwrap();
        let token = e.begin(field).unwrap();
        assert_eq!(e.display_text(field), present_number(original));
        assert_eq!(
            e.transaction.as_ref().unwrap().original.to_bits(),
            original.to_bits()
        );
        assert!(!e.transaction.as_ref().unwrap().dirty);
        e.complete(token, &mut |_| panic!("focus-only write"));
        e.blur(token, &mut |_| panic!("late blur"));
        assert_eq!(e.scalar(field).unwrap().to_bits(), original.to_bits());
    }
}

#[test]
fn eq_editor_field_switch_releases_clean_focus_and_keeps_unfinished_text_silently() {
    let mut e = editor(2);
    let frequency = point_field(PointField::Frequency);
    let gain = point_field(PointField::Gain);
    let second_row = Field::Point(PointId::new(2).unwrap(), PointField::Frequency);
    let preamp = Field::Preamp(PreampBranch::Applied);

    let first = e.begin(frequency).unwrap();
    assert!(e.can_begin(gain));
    let next = e.begin(gain).unwrap();
    assert_ne!(first, next);
    e.edit_text(first, "200");
    e.complete(first, &mut |_| panic!("old focus cannot save"));
    e.edit_text(next, "4.25");
    assert!(!e.can_begin(second_row));
    assert!(!e.can_begin(preamp));
    assert!(e.begin(second_row).is_err());
    assert!(e.begin(preamp).is_err());
    assert!(e.notice.is_empty());
    assert_eq!(e.display_text(gain), "4.25");
    assert_eq!(e.scalar(gain), Some(0.));

    e.complete(next, &mut |_| Admission::Accepted);
    let next = e.begin(second_row).unwrap();
    e.edit_text(next, "1200");
    assert!(e.begin(preamp).is_err());
    assert_eq!(e.notice, "Saving editor operation…");
    assert_eq!(e.display_text(second_row), "1200");
    e.cancel(next);
    assert!(e.begin(preamp).is_ok());
}

#[test]
fn eq_editor_compact_generated_text_preserves_fine_values_and_explicit_typed_precision() {
    let mut e = editor(1);
    let field = point_field(PointField::Q);
    let original = e.scalar(field).unwrap();
    let token = e.begin(field).unwrap();
    for _ in 0..37 {
        e.step(token, 1);
    }
    assert_eq!(e.display_text(field), "1.37");
    assert!((e.preview_scalar(field).unwrap() - (original + 0.37)).abs() < 1e-13);
    e.cancel(token);
    assert_eq!(e.scalar(field).unwrap().to_bits(), original.to_bits());
    let token = e.begin(field).unwrap();
    e.edit_text(token, "1.23456789123");
    assert_eq!(e.display_text(field), "1.23456789123");
    let mut operations = Vec::new();
    e.complete(token, &mut |op| {
        operations.push(op);
        Admission::Accepted
    });
    assert_eq!(operations.len(), 1);
    assert!(
        matches!(operations[0].action, ProfileAction::SetPoint { value, .. } if value.to_bits() == 1.23456789123_f64.to_bits())
    );
    assert_eq!(e.display_text(field), "1.23");
    for value in [-0.00001, 0., -3.0000000000000004, 20000., 0.1] {
        let text = present_number(value);
        assert!(!text.contains('e') && text != "-0");
        assert!(text.split('.').nth(1).is_none_or(|s| s.len() <= 2));
    }
}

#[test]
fn eq_editor_new_named_and_copy_are_separate_single_operations_and_cancel_is_inert() {
    for copy in [false, true] {
        let mut e = editor(1);
        let source = e.profile().unwrap().clone();
        e.navigate(Navigation::NewDialog, &mut |_| panic!("open cannot save"));
        assert!(matches!(
            e.dialog,
            Some(Dialog::New {
                copy_current: false,
                ..
            })
        ));
        e.dialog_name("  New Unicode 音  ");
        e.dialog_copy_current(copy);
        let mut operations = Vec::new();
        e.accept_dialog(&mut |op| {
            operations.push(op);
            Admission::Accepted
        });
        assert_eq!(operations.len(), 1);
        assert!(e.pending() && e.dialog.is_none());
        let created = e
            .view()
            .unwrap()
            .saved
            .apply_operation(&operations[0])
            .unwrap();
        assert_eq!(created.revision.get(), 2);
        assert_eq!(created.profiles.as_slice()[0], source);
        let new = &created.profiles.as_slice()[1];
        assert_eq!(new.name.as_str(), "New Unicode 音");
        if copy {
            assert!(
                matches!(operations[0].action, ProfileAction::Duplicate { profile, .. } if profile == source.id)
            );
            assert_eq!(new.points.as_slice().len(), 1);
            assert!(
                new.points.as_slice().iter().all(|p| !source
                    .points
                    .as_slice()
                    .iter()
                    .any(|old| old.id == p.id))
            );
        } else {
            assert!(matches!(
                operations[0].action,
                ProfileAction::NewNamed { .. }
            ));
            assert!(new.points.as_slice().is_empty());
            assert_eq!(new.rg_mode, ReplayGainMode::TrackFallbackAlbum);
        }
    }
    let mut e = editor(1);
    e.navigate(Navigation::NewDialog, &mut |_| panic!("open"));
    e.cancel_dialog();
    assert!(!e.pending() && e.dialog.is_none());
    e.navigate(Navigation::NewDialog, &mut |_| panic!("open"));
    e.dialog_name("Flat");
    e.accept_dialog(&mut |_| panic!("duplicate name"));
    assert!(e.dialog.is_some() && e.notice.contains("exact name"));
    e.dialog_name("New");
    e.dialog_copy_current(true);
    let mut changed = e.view().unwrap().clone();
    let mut p = changed.saved.profiles.as_slice()[0].clone();
    p.revision = ProfileRevision::new(2).unwrap();
    changed.saved.profiles = BoundedVec::new(vec![p]).unwrap();
    changed.saved.revision = DocumentRevision::new(2).unwrap();
    e.publish(changed, None, &mut |_| panic!("publish"));
    e.accept_dialog(&mut |_| panic!("changed source cannot be copied"));
    assert!(e.notice.contains("Source profile changed"));
}
#[test]
fn eq_editor_enter_release_blur_timer_commit_only_once_and_escape_discards_late_events() {
    let mut e = editor(1);
    let token = e.begin(point_field(PointField::Q)).unwrap();
    e.edit_text(token, "1.234567891234");
    let mut ops = Vec::new();
    for _ in 0..4 {
        e.complete(token, &mut |op| {
            ops.push(op);
            Admission::Accepted
        });
    }
    e.blur(token, &mut |_| panic!("late blur"));
    assert_eq!(ops.len(), 1);
    saved(&mut e, &ops[0], |_| {});
    let second = e.begin(point_field(PointField::Gain)).unwrap();
    e.edit_text(second, "7.23");
    e.escape();
    assert!(e.visible);
    e.complete(second, &mut |_| panic!("escaped release"));
    e.blur(second, &mut |_| panic!("escaped blur"));
    e.escape();
    assert!(!e.visible);
}
#[test]
fn eq_editor_invalid_draft_is_quiet_until_an_invalid_commit_and_navigation_reverts() {
    let mut e = editor(1);
    for text in [
        "", " ", "1,2", "NaN", "inf", "1 Hz", "1e9999", "1e", "0", "20000.1", ".x", "1000\0",
    ] {
        let token = e.begin(point_field(PointField::Frequency)).unwrap();
        e.edit_text(token, text);
        assert!(e.transaction.as_ref().unwrap().value.is_none(), "{text:?}");
        assert!(e.notice.is_empty(), "typing alone must not publish a notice");
        e.complete(token, &mut |_| panic!("invalid commit"));
        assert!(e.notice.contains("finite decimal"));
        assert!(e.transaction.is_some());
        e.navigate(Navigation::EditDialog, &mut |_| {
            panic!("invalid navigation write")
        });
        assert!(e.transaction.is_none());
        assert!(matches!(e.dialog, Some(Dialog::Edit { .. })));
        e.cancel_dialog();
    }
    assert_eq!(parse_decimal("+1.25e3"), Some(1250.));
    assert_eq!(parse_decimal(".5"), Some(0.5));
}
#[test]
fn eq_editor_busy_retains_one_exact_draft_and_uncertain_blocks_retry() {
    let mut e = editor(1);
    let token = e.begin(point_field(PointField::Frequency)).unwrap();
    e.edit_text(token, "1234.56789123");
    // Busy is the result of explicit Enter, never an implicit Close save.
    e.complete(token, &mut |_| Admission::Busy);
    assert!(e.visible);
    assert_eq!(e.transaction.as_ref().unwrap().text, "1234.56789123");
    let mut op = None;
    e.complete(token, &mut |operation| {
        op = Some(operation);
        Admission::Accepted
    });
    let op = op.unwrap();
    e.navigate(Navigation::Close, &mut |_| panic!("Close cannot resubmit"));
    let result = SaveResult {
        token: op.token,
        document_revision: DocumentRevision::new(2).unwrap(),
        disposition: SaveDisposition::Uncertain,
    };
    e.publish(e.view().unwrap().clone(), Some(&result), &mut |_| {
        panic!("uncertain must not retry")
    });
    assert!(e.pending());
    assert!(!e.editable());
    e.complete(token, &mut |_| panic!("late timer"));
    saved(&mut e, &op, |_| {});
    assert!(!e.visible);
}
#[test]
fn eq_editor_confirmed_navigation_waits_for_matching_durable_result_before_modal() {
    let mut e = editor(1);
    let token = e.begin(point_field(PointField::Gain)).unwrap();
    e.edit_text(token, "2.3456789");
    let mut ops = Vec::new();
    e.complete(token, &mut |op| {
        ops.push(op);
        Admission::Accepted
    });
    e.navigate(Navigation::EditDialog, &mut |_| {
        panic!("navigation cannot save")
    });
    assert!(e.dialog.is_none());
    assert_eq!(ops.len(), 1);
    let stale = SaveResult {
        token: OperationToken::new(99).unwrap(),
        document_revision: DocumentRevision::new(2).unwrap(),
        disposition: SaveDisposition::Durable,
    };
    e.publish(e.view().unwrap().clone(), Some(&stale), &mut |_| {
        panic!("stale ACK")
    });
    assert!(e.pending());
    saved(&mut e, &ops[0], |_| {});
    assert!(!e.pending());
    assert!(matches!(e.dialog, Some(Dialog::Edit { .. })));
    e.cancel_dialog();
    assert!(e.dialog.is_none());
}
#[test]
fn eq_editor_selection_overlaps_sorting_and_draft_does_not_reorder() {
    let mut e = editor(4);
    let one = PointId::new(1).unwrap();
    let two = PointId::new(2).unwrap();
    assert_eq!(
        e.rows().iter().map(|p| p.id.get()).collect::<Vec<_>>(),
        vec![2, 3, 4, 1]
    );
    e.select(two, false);
    e.select(two, false);
    assert_eq!(e.selected, None);
    e.select(two, true);
    e.select(two, true);
    assert_eq!(e.selected, Some(two));
    assert_eq!(e.marker_hit(&[one, two]), Some(two));
    e.select(two, false);
    assert_eq!(e.marker_hit(&[one, two]), Some(two));
    let t = e.begin(point_field(PointField::Frequency)).unwrap();
    e.edit_text(t, "20");
    assert_eq!(e.rows()[3].id, one);
    assert_eq!(
        e.preview_scalar(point_field(PointField::Frequency)),
        Some(20.)
    );
}
#[test]
fn eq_editor_capacity_last_profile_and_explicit_dialog_actions() {
    let mut e = editor(32);
    e.navigate(
        Navigation::Action(ProfileAction::AddPoint {
            profile: ProfileId::new(1).unwrap(),
        }),
        &mut |_| panic!("capacity"),
    );
    assert_eq!(e.rows().len(), 32);
    assert!(e.notice.contains("32"));
    e.navigate(Navigation::DeleteDialog, &mut |_| panic!("opening modal"));
    assert!(e.dialog.is_none());
    e.navigate(Navigation::EditDialog, &mut |_| panic!("opening modal"));
    e.dialog_name("New name");
    assert!(!e.pending());
    let mut ops = Vec::new();
    e.accept_dialog(&mut |op| {
        ops.push(op);
        Admission::Accepted
    });
    assert_eq!(ops.len(), 1);
    assert!(matches!(ops[0].action, ProfileAction::Rename { .. }));
}
#[test]
fn eq_editor_rejected_save_retains_correction_with_fresh_token_and_exact_text() {
    let mut e = editor(1);
    let token = e.begin(point_field(PointField::Q)).unwrap();
    e.edit_text(token, "2.123456789");
    e.complete(token, &mut |_| Admission::Accepted);
    let result = SaveResult {
        token,
        document_revision: DocumentRevision::new(1).unwrap(),
        disposition: SaveDisposition::Rejected(SaveFailure::Invalid),
    };
    e.publish(e.view().unwrap().clone(), Some(&result), &mut |_| {
        panic!("rejection retry")
    });
    let correction = e.transaction.as_ref().unwrap();
    assert_ne!(correction.token, token);
    assert_eq!(correction.text, "2.123456789");
    e.complete(token, &mut |_| panic!("old blur after rejection"));
}
#[test]
fn eq_editor_slider_log_steps_only_actual_input_and_token_exhaustion_is_checked() {
    let mut e = editor(1);
    let field = point_field(PointField::Frequency);
    let t = e.begin(field).unwrap();
    assert_eq!(e.transaction.as_ref().unwrap().original, 1000.123456789123);
    e.slider(t, 0.);
    assert_eq!(e.preview_scalar(field), Some(20.));
    e.slider(t, 1.);
    assert_eq!(e.preview_scalar(field), Some(20000.));
    e.cancel(t);
    let t = e.begin(point_field(PointField::Q)).unwrap();
    e.step(t, 1);
    assert!((e.preview_scalar(point_field(PointField::Q)).unwrap() - 1.010000000123).abs() < 1e-14);
    let mut exhausted = Editor::new(OperationToken::new(u64::MAX).unwrap());
    exhausted.publish(view(1), None, &mut |_| Admission::Accepted);
    let last = exhausted.begin(field).unwrap();
    exhausted.cancel(last);
    assert!(exhausted.begin(field).is_err());
}

#[test]
fn eq_editor_bounded_invalid_input_and_repeated_snapshot_preserves_dirty_state() {
    let mut e = editor(1);
    let t = e.begin(point_field(PointField::Gain)).unwrap();
    e.edit_text(t, &"9".repeat(10000));
    assert_eq!(e.transaction.as_ref().unwrap().text.len(), MAX_EDIT_BYTES);
    assert!(e.transaction.as_ref().unwrap().value.is_none());
    e.edit_text(t, "0.123456789123");
    e.publish(e.view().unwrap().clone(), None, &mut |_| {
        panic!("snapshot is not commit")
    });
    assert_eq!(e.transaction.as_ref().unwrap().text, "0.123456789123");
    assert_eq!(e.transaction.as_ref().unwrap().token, t);
}

#[test]
fn eq_editor_unicode_name_overflow_cannot_silently_accept_truncated_input_or_outside_close() {
    let mut e = editor(0);
    e.navigate(Navigation::EditDialog, &mut |_| panic!("modal opening"));
    e.dialog_name(&"😀".repeat(65));
    e.accept_dialog(&mut |_| panic!("truncated oversized name accepted"));
    assert!(e.dialog.is_some());
    assert!(e.notice.contains("256"));
    e.navigate(Navigation::Close, &mut |_| panic!("modal outside click"));
    assert!(e.visible);
    assert!(e.dialog.is_some());
    e.cancel_dialog();
    e.navigate(Navigation::Close, &mut |_| panic!("close with no edit"));
    assert!(!e.visible);
}

#[test]
fn eq_editor_add_selection_waits_for_saved_allocated_id_then_delete_clears_it() {
    let mut e = editor(0);
    let profile = e.profile().unwrap().id;
    let mut operations = Vec::new();
    e.navigate(
        Navigation::Action(ProfileAction::AddPoint { profile }),
        &mut |op| {
            operations.push(op);
            Admission::Accepted
        },
    );
    assert!(e.selected.is_none());
    assert!(e.rows().is_empty());
    saved(&mut e, &operations[0], |doc| {
        let mut p = doc.profiles.as_slice()[0].clone();
        p.points
            .try_push(EqPoint {
                id: doc.next_point_id,
                frequency_hz: FrequencyHz::new(1000.).unwrap(),
                gain_db: PointGainDb::new(0.).unwrap(),
                q: QualityFactor::new(1.).unwrap(),
            })
            .unwrap();
        doc.next_point_id = PointId::new(2).unwrap();
        doc.profiles = BoundedVec::new(vec![p]).unwrap();
    });
    let point = PointId::new(1).unwrap();
    assert_eq!(e.selected, Some(point));
    e.navigate(
        Navigation::Action(ProfileAction::DeletePoint { profile, point }),
        &mut |op| {
            operations.push(op);
            Admission::Accepted
        },
    );
    saved(&mut e, &operations[1], |doc| {
        let mut p = doc.profiles.as_slice()[0].clone();
        p.points = BoundedVec::default();
        doc.profiles = BoundedVec::new(vec![p]).unwrap();
    });
    assert!(e.selected.is_none());
    assert!(e.rows().is_empty());
}

#[test]
fn eq_editor_revision_change_preserves_draft_but_never_silently_rebases_its_intent() {
    let mut e = editor(1);
    let t = e.begin(point_field(PointField::Gain)).unwrap();
    e.edit_text(t, "1.23456789");
    let mut newer = e.view().unwrap().clone();
    newer.saved.revision = DocumentRevision::new(2).unwrap();
    e.publish(newer, None, &mut |_| panic!("publication is not submit"));
    let mut operation = None;
    e.complete(t, &mut |op| {
        operation = Some(op);
        Admission::Accepted
    });
    assert_eq!(
        operation.unwrap().base_document_revision.get(),
        1,
        "owner must reject or explicitly reconcile stale intent"
    );
}

#[test]
fn eq_editor_scalar_ack_continues_only_one_latest_completed_draft() {
    let mut e = editor(1);
    let field = point_field(PointField::Frequency);
    let first = e.begin(field).unwrap();
    e.edit_text(first, "15000.125");
    let mut ops = Vec::new();
    e.complete(first, &mut |op| {
        ops.push(op);
        Admission::Accepted
    });
    assert!(e.pending() && e.editable());
    let second = e.begin(field).unwrap();
    assert_ne!(first, second);
    assert_eq!(e.transaction.as_ref().unwrap().original, 15000.125);
    for _ in 0..5 {
        e.step(second, 1);
        e.complete(second, &mut |op| {
            ops.push(op);
            Admission::Accepted
        });
    }
    assert_eq!(ops.len(), 1, "bounded single submitted operation");
    assert_eq!(e.display_text(field), "15005.12");
    assert!(e.notice.contains("Saving"));
    let op = ops[0].clone();
    let mut v = e.view().unwrap().clone();
    v.saved.revision = DocumentRevision::new(2).unwrap();
    let mut p = v.saved.profiles.as_slice()[0].clone();
    let mut points = p.points.clone().into_vec();
    points[0].frequency_hz = FrequencyHz::new(15000.125).unwrap();
    p.points = BoundedVec::new(points).unwrap();
    v.saved.profiles = BoundedVec::new(vec![p]).unwrap();
    let ack = SaveResult {
        token: op.token,
        document_revision: v.saved.revision,
        disposition: SaveDisposition::Durable,
    };
    e.publish(v.clone(), None, &mut |_| panic!("snapshot is not an ACK"));
    assert!(e.pending());
    let wrong = SaveResult {
        token: OperationToken::new(999).unwrap(),
        ..ack.clone()
    };
    e.publish(v.clone(), Some(&wrong), &mut |_| panic!("wrong ACK"));
    e.publish(v.clone(), Some(&ack), &mut |op| {
        ops.push(op);
        Admission::Accepted
    });
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[1].token, second);
    assert_eq!(ops[1].base_document_revision.get(), 2);
    assert!(matches!(
        ops[1].action,
        ProfileAction::SetPoint {
            value: 15005.125,
            ..
        }
    ));
    e.complete(first, &mut |_| panic!("stale completion"));
    e.publish(v, Some(&ack), &mut |_| panic!("duplicate ACK"));
    assert!(e.pending());
}

#[test]
fn eq_editor_scalar_ack_does_not_finish_an_active_gesture_or_rebase_an_unrelated_snapshot() {
    for unrelated in [false, true] {
        let mut e = editor(1);
        let field = point_field(PointField::Gain);
        let first = e.begin(field).unwrap();
        e.edit_text(first, "1");
        e.complete(first, &mut |_| Admission::Accepted);
        let second = e.begin(field).unwrap();
        e.step(second, 1);
        // Invalidate an earlier completion by continuing the same gesture.
        e.complete(second, &mut |_| panic!("pending"));
        e.step(second, 1);
        let mut v = e.view().unwrap().clone();
        v.saved.revision = DocumentRevision::new(if unrelated { 3 } else { 2 }).unwrap();
        let mut p = v.saved.profiles.as_slice()[0].clone();
        let mut points = p.points.clone().into_vec();
        points[0].gain_db = PointGainDb::new(1.).unwrap();
        p.points = BoundedVec::new(points).unwrap();
        v.saved.profiles = BoundedVec::new(vec![p]).unwrap();
        let ack = SaveResult {
            token: first,
            document_revision: DocumentRevision::new(2).unwrap(),
            disposition: SaveDisposition::Durable,
        };
        e.publish(v, Some(&ack), &mut |_| panic!("gesture not complete"));
        assert_eq!(
            e.transaction.as_ref().unwrap().base_revision.get(),
            if unrelated { 1 } else { 2 }
        );
        let mut op = None;
        e.complete(second, &mut |submitted| {
            op = Some(submitted);
            Admission::Accepted
        });
        assert_eq!(
            op.unwrap().base_document_revision.get(),
            if unrelated { 1 } else { 2 }
        );
    }
}

#[test]
fn eq_editor_scalar_rejection_preserves_newer_invalid_text_and_uncertain_requires_explicit_retry() {
    for uncertain in [false, true] {
        let mut e = editor(1);
        let field = point_field(PointField::Q);
        let first = e.begin(field).unwrap();
        e.edit_text(first, "2.123456789");
        e.complete(first, &mut |_| Admission::Accepted);
        let second = e.begin(field).unwrap();
        e.edit_text(second, "3.123456789");
        e.complete(second, &mut |_| panic!("pending"));
        e.edit_text(second, "3e-");
        let result = SaveResult {
            token: first,
            document_revision: DocumentRevision::new(1).unwrap(),
            disposition: if uncertain {
                SaveDisposition::Uncertain
            } else {
                SaveDisposition::Rejected(SaveFailure::Invalid)
            },
        };
        e.publish(e.view().unwrap().clone(), Some(&result), &mut |_| {
            panic!("no automatic retry")
        });
        let t = e.transaction.as_ref().unwrap();
        assert_eq!(t.token, second);
        assert_eq!(t.text, "3e-");
        assert!(t.value.is_none());
        assert_eq!(e.editable(), !uncertain);
        assert_eq!(e.pending(), uncertain);
        e.complete(first, &mut |_| panic!("stale blur"));
    }
}

#[test]
fn eq_editor_scalar_wait_serializes_one_structural_intent_and_cancel_discards_followup() {
    let mut e = editor(1);
    let field = point_field(PointField::Gain);
    let first = e.begin(field).unwrap();
    e.edit_text(first, "1");
    e.complete(first, &mut |_| Admission::Accepted);
    let second = e.begin(field).unwrap();
    e.edit_text(second, "2");
    e.complete(second, &mut |_| panic!("pending"));
    e.cancel(second);
    e.complete(second, &mut |_| panic!("late timer"));
    e.navigate(Navigation::NewDialog, &mut |_| panic!("serialize"));
    assert!(!e.editable() && e.dialog.is_none());
    saved(
        &mut e,
        &ProfileOperation {
            token: first,
            base_document_revision: DocumentRevision::new(1).unwrap(),
            action: ProfileAction::SetPoint {
                profile: ProfileId::new(1).unwrap(),
                point: PointId::new(1).unwrap(),
                field: PointField::Gain,
                value: 1.,
            },
        },
        |_| {},
    );
    assert!(!e.pending());
    assert!(matches!(e.dialog, Some(Dialog::New { .. })));
}

fn scalar_followup_ack(
    e: &mut Editor,
    token: OperationToken,
    field: PointField,
    value: f64,
    submit: &mut impl FnMut(ProfileOperation) -> Admission,
) {
    let mut v = e.view().unwrap().clone();
    let mut p = v.saved.profiles.as_slice()[0].clone();
    let mut points = p.points.clone().into_vec();
    match field {
        PointField::Frequency => points[0].frequency_hz = FrequencyHz::new(value).unwrap(),
        PointField::Gain => points[0].gain_db = PointGainDb::new(value).unwrap(),
        PointField::Q => points[0].q = QualityFactor::new(value).unwrap(),
    }
    p.points = BoundedVec::new(points).unwrap();
    p.revision = ProfileRevision::new(p.revision.get() + 1).unwrap();
    let mut profiles = v.saved.profiles.clone().into_vec();
    profiles[0] = p;
    v.saved.profiles = BoundedVec::new(profiles).unwrap();
    v.saved.revision = DocumentRevision::new(v.saved.revision.get() + 1).unwrap();
    let ack = SaveResult {
        token,
        document_revision: v.saved.revision,
        disposition: SaveDisposition::Durable,
    };
    e.publish(v, Some(&ack), submit);
}

#[test]
fn eq_editor_scalar_uncertain_readback_retains_b_until_an_explicit_retry() {
    let mut e = editor(1);
    let first = e.begin(point_field(PointField::Gain)).unwrap();
    e.edit_text(first, "1");
    e.complete(first, &mut |_| Admission::Accepted);
    let b = e.begin(point_field(PointField::Q)).unwrap();
    e.edit_text(b, "2.125");
    e.complete(b, &mut |_| panic!("pending A"));
    assert!(e.can_begin(point_field(PointField::Q)));
    assert!(!e.can_begin(point_field(PointField::Frequency)));
    assert!(e.begin(point_field(PointField::Frequency)).is_err());
    assert_eq!(e.transaction.as_ref().unwrap().token, b);
    assert_eq!(e.transaction.as_ref().unwrap().text, "2.125");
    let uncertain = SaveResult {
        token: first,
        document_revision: e.view().unwrap().saved.revision,
        disposition: SaveDisposition::Uncertain,
    };
    e.publish(e.view().unwrap().clone(), Some(&uncertain), &mut |_| {
        panic!("uncertain retry")
    });
    assert!(!e.can_begin(point_field(PointField::Q)));
    e.complete(b, &mut |_| panic!("uncertain completion"));
    e.edit_text(b, "3");
    assert_eq!(e.transaction.as_ref().unwrap().text, "2.125");
    e.publish(e.view().unwrap().clone(), None, &mut |_| {
        panic!("snapshot is not readback")
    });
    assert!(e.pending() && !e.editable());
    scalar_followup_ack(&mut e, first, PointField::Gain, 1., &mut |_| {
        panic!("readback must not auto-submit B")
    });
    assert!(!e.pending() && e.editable());
    assert_eq!(e.transaction.as_ref().unwrap().token, b);
    assert_eq!(e.transaction.as_ref().unwrap().base_revision.get(), 2);
    assert!(e.can_begin(point_field(PointField::Q)));
    assert!(!e.can_begin(point_field(PointField::Frequency)));
    let mut retried = None;
    e.complete(b, &mut |op| {
        retried = Some(op);
        Admission::Accepted
    });
    let retried = retried.unwrap();
    assert_eq!(retried.token, b);
    assert_eq!(retried.base_document_revision.get(), 2);
    assert!(matches!(
        retried.action,
        ProfileAction::SetPoint {
            field: PointField::Q,
            value: 2.125,
            ..
        }
    ));
    scalar_followup_ack(&mut e, b, PointField::Q, 2.125, &mut |_| {
        panic!("no extra submit")
    });
    assert!(!e.pending());
    assert_eq!(e.scalar(point_field(PointField::Q)), Some(2.125));
}

#[test]
fn eq_editor_scalar_uncancelled_b_completes_before_queued_dialog_or_profile_selection() {
    for profile_action in [false, true] {
        let mut e = editor(1);
        let mut v = e.view().unwrap().clone();
        let second = EqProfile::flat(
            ProfileId::new(2).unwrap(),
            ProfileName::new("Second profile").unwrap(),
        );
        v.saved.profiles.try_push(second).unwrap();
        v.saved.next_profile_id = ProfileId::new(3).unwrap();
        e.publish(v, None, &mut |_| panic!("publication"));
        let a = e.begin(point_field(PointField::Gain)).unwrap();
        e.edit_text(a, "1");
        e.complete(a, &mut |_| Admission::Accepted);
        let b = e.begin(point_field(PointField::Q)).unwrap();
        e.edit_text(b, "2.125");
        e.complete(b, &mut |_| panic!("pending A"));
        let navigation = if profile_action {
            Navigation::Action(ProfileAction::Select {
                profile: ProfileId::new(2).unwrap(),
            })
        } else {
            Navigation::NewDialog
        };
        e.navigate(navigation, &mut |_| panic!("B must wait for A"));
        assert!(!e.editable());
        assert!(e.dialog.is_none());
        let mut followups = Vec::new();
        scalar_followup_ack(&mut e, a, PointField::Gain, 1., &mut |op| {
            followups.push(op);
            Admission::Accepted
        });
        assert_eq!(followups.len(), 1);
        assert_eq!(followups[0].token, b);
        assert_eq!(followups[0].base_document_revision.get(), 2);
        assert!(matches!(
            followups[0].action,
            ProfileAction::SetPoint {
                field: PointField::Q,
                value: 2.125,
                ..
            }
        ));
        assert!(e.pending() && e.dialog.is_none());
        scalar_followup_ack(&mut e, b, PointField::Q, 2.125, &mut |op| {
            followups.push(op);
            Admission::Accepted
        });
        assert_eq!(e.scalar(point_field(PointField::Q)), Some(2.125));
        if profile_action {
            assert_eq!(followups.len(), 2);
            assert_eq!(followups[1].base_document_revision.get(), 3);
            assert!(
                matches!(followups[1].action,ProfileAction::Select{profile} if profile.get()==2)
            );
            assert!(e.pending() && e.dialog.is_none());
            assert_eq!(
                e.profile().unwrap().id.get(),
                1,
                "selection is not durable yet"
            );
        } else {
            assert_eq!(followups.len(), 1);
            assert!(!e.pending());
            assert!(matches!(e.dialog, Some(Dialog::New { .. })));
        }
    }
}

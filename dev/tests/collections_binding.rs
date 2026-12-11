use super::*;
#[path = "support/startup_close_owner_20261102.rs"]
mod startup_close_owner;
#[path = "ui_continuity_collections.rs"]
mod ui_continuity;
#[cfg(feature = "row-input-diagnostics")]
#[path = "navigation_stage_root.rs"]
mod navigation_stage;
use slint::platform::{
    Platform, WindowAdapter, WindowEvent,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use std::time::{Duration, Instant};

fn state_semantics_queue_fixture(name: &str) -> crate::test_support::Sandbox {
    let sb = crate::test_support::Sandbox::new(name);
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let stamp = db.create_user_queue(CollectionName::new("Modal authority").unwrap()).unwrap();
    let stamp = db.append_member(stamp, TrackId::new(1).unwrap()).unwrap();
    db.select_queue(db.collection_state().unwrap(), stamp, None).unwrap();
    db.close().unwrap();
    sb
}

#[test]
fn native_hidden_queue_coordinator_retires_follow_without_transport_or_selection_change() {
    let sb = state_semantics_queue_fixture("queue-native-hidden-projection");
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || owner.queue_display.row_data(0).is_some_and(|r| !r.token.is_empty()));
        assert!(view.get_metadata_card_visible());
        let before = latest_snapshot(&owner.app);
        let row = owner.queue_display.row_data(0).unwrap();
        let press = view.invoke_queue_member_begin(row.token.clone());
        assert!(!press.is_empty());
        let command = owner.app.test_latest_command_id();
        view.invoke_queue_manual_activity();
        assert!(owner.queue_follow_probe().2, "An original finite inactivity timer must exist");
        owner.set_window_active(view, false);
        assert_eq!(owner.queue_display.row_count(), 0);
        assert!(!owner.queue_follow_probe().2);
        assert!(owner.queue_follow_probe().0.is_none());
        for _ in 0..4 {
            owner.present(view, &before);
            assert_eq!(owner.queue_display.row_count(), 0);
            assert!(!owner.queue_follow_probe().2);
        }
        assert!(!view.invoke_queue_member_consume(press, row.token.clone()));
        assert_eq!(owner.app.test_latest_command_id(), command);
        owner.set_window_active(view, true);
        assert_eq!(owner.queue_display.row_count(), 0);
        owner.present(view, &before);
        let resumed = owner.queue_display.row_data(0).unwrap();
        assert_eq!(resumed.title, row.title);
        assert_ne!(resumed.token, row.token);
        assert!(owner.queue_display.capture_member(&row.token).is_none());
        let after = latest_snapshot(&owner.app);
        assert_eq!(after.queues.selected, before.queues.selected);
        assert_eq!(after.selected, before.selected);
        assert!(after.playback.is_none());
        assert_eq!(owner.app.test_latest_command_id(), command);
    });
}

#[test]
fn state_semantics_f3_modal_callbacks_reject_held_and_fresh_queue_actions() {
    let sb = state_semantics_queue_fixture("queue-modal-callbacks");
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || owner.queue_display.row_data(0).is_some_and(|r| !r.token.is_empty()));
        let token = owner.queue_display.row_data(0).unwrap().token;
        let key = view.invoke_queue_member_begin(token.clone());
        assert!(!key.is_empty());
        let command = owner.app.test_latest_command_id();
        for modal in 0..4 {
            match modal { 0 => view.set_eq_visible(true), 1 => view.set_metadata_dialog_open(true), 2 => view.set_field_popup(true), _ => view.set_source_confirm_open(true) }
            assert!(view.invoke_queue_member_begin(token.clone()).is_empty(), "modal {modal} must reject a new Down");
            assert!(!view.invoke_queue_member_consume(key.clone(), token.clone()));
            view.invoke_queue_member_activated(token.clone());
            assert_eq!(owner.app.test_latest_command_id(), command, "modal {modal} must reject fresh callback activation");
            match modal { 0 => view.set_eq_visible(false), 1 => view.set_metadata_dialog_open(false), 2 => view.set_field_popup(false), _ => view.set_source_confirm_open(false) }
        }
        assert!(latest_snapshot(&owner.app).playback.is_none());
    });
}

#[test]
fn state_semantics_f3_unobserved_modal_roundtrip_never_revives_original_press() {
    let sb = state_semantics_queue_fixture("queue-modal-roundtrip");
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || owner.queue_display.row_data(0).is_some_and(|r| !r.token.is_empty()));
        let token = owner.queue_display.row_data(0).unwrap().token;
        let key = view.invoke_queue_member_begin(token.clone());
        assert!(!key.is_empty());
        let command = owner.app.test_latest_command_id();
        // No layout/frame/poll between these changes: equality on Up is not
        // evidence that the operational interaction context stayed unchanged.
        view.set_eq_visible(true);
        view.set_eq_visible(false);
        assert!(!view.invoke_queue_member_consume(key, token.clone()), "a modal roundtrip retires the original Down even before a frame");
        assert_eq!(owner.app.test_latest_command_id(), command);
        let fresh = view.invoke_queue_member_begin(token.clone());
        assert!(!fresh.is_empty());
        let equal = latest_snapshot(&owner.app);
        for _ in 0..8 { owner.queue.present(view, &equal); }
        // Number/label projection is independent of operational interaction
        // authority and must not discard an otherwise unchanged row press.
        view.set_queue_has_current(true);
        view.set_queue_number_sample("0".into());
        assert!(view.invoke_queue_member_consume(fresh.clone(), token.clone()), "a new post-modal gesture remains usable");
        let accepted = owner.app.test_latest_command_id();
        assert!(accepted > command);
        assert!(!view.invoke_queue_member_consume(fresh, token));
        assert_eq!(owner.app.test_latest_command_id(), accepted);
    });
}

#[test]
fn state_semantics_f3_queue_row_ax_enabled_and_default_action_follow_modal_policy() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner};
    fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item.accessible_string_property(AccessibleStringProperty::Label).as_deref() == Some(label) { return Some(item); }
        let mut child = item.first_child();
        while let Some(item) = child {
            if let Some(found) = find(item.clone(), label) { return Some(found); }
            child = item.next_sibling();
        }
        None
    }
    let sb = state_semantics_queue_fixture("queue-modal-ax");
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || owner.queue_display.row_data(0).is_some_and(|r| !r.token.is_empty()));
        render(window);
        let title = owner.queue_display.row_data(0).unwrap().title;
        let queue = find(ItemRc::new_root(WindowInner::from_pub(view.window()).component()), "Queue tracks").expect("actual Queue list accessibility owner");
        let row = find(queue, title.as_str()).expect("actual generated QueueTrackEntry accessibility item");
        assert_eq!(row.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(), Some("true"));
        let command = owner.app.test_latest_command_id();
        view.set_eq_visible(true);
        assert_eq!(row.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(), Some("false"), "Queue AX must project modal unavailability");
        row.accessible_action(&AccessibilityAction::Default);
        assert_eq!(owner.app.test_latest_command_id(), command, "AX default action must not start background Queue playback");
        view.set_eq_visible(false);
        assert_eq!(row.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(), Some("true"));
        row.accessible_action(&AccessibilityAction::Default);
        assert!(owner.app.test_latest_command_id() > command, "a fresh post-modal AX action remains usable");
    });
}

#[test]
fn state_semantics_f1_old_reveal_completion_cannot_cancel_successor_page_demand() {
    let sb = crate::test_support::Sandbox::new("follow-successor-completion");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 400).unwrap();
    let mut stamp = db.create_user_queue(CollectionName::new("Follow ownership").unwrap()).unwrap();
    for id in 1..=400 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.select_queue(db.collection_state().unwrap(), stamp, None).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || !owner.queue_display.busy() && owner.queue_display.row_count() == 400);
        owner.stop_continuation();
        view.set_motion_speed_index(1);
        view.set_collection_motion(true);
        render(window);
        let stamp = latest_snapshot(&owner.app).queues.rows.iter().find(|r| r.name.as_ref() == "Follow ownership").unwrap().stamp;
        owner.queue_display.bind(Some(stamp), Some(kouphonic::collections::CollectionMember {track: TrackId::new(1).unwrap(), ordinal: 0}));
        owner.service_queue_follow();
        let old = owner.queue_follow_key_for_test();
        assert!(!old.is_empty(), "A's real binding must publish a reveal before the handoff");
        let reveals = owner.queue_follow_probe().1;
        owner.queue_display.bind(Some(stamp), Some(kouphonic::collections::CollectionMember {track: TrackId::new(400).unwrap(), ordinal: 399}));
        // Service original rank/seek replies, but hold B's rich page before its
        // actual admission. No clock delay or backend completion is fabricated.
        let started = Instant::now();
        let held = loop {
            while let Some(completion) = owner.app.take_collection_completion() { owner.completion(view, completion); }
            owner.service_queue_follow();
            owner.schedule();
            let index = owner.pending.borrow().iter().position(|p| p.client == Client::QueueDisplay && matches!(p.request.as_ref(), Some(w::Request::RichMembers { .. })));
            if let Some(index) = index { break owner.pending.borrow_mut().remove(index); }
            owner.dispatch();
            assert!(started.elapsed() < Duration::from_secs(15), "B's original page demand did not arrive");
            std::thread::yield_now();
        };
        let target = owner.queue_display.current_target().expect("B's rank was acknowledged");
        assert_eq!(target.member.track, TrackId::new(400).unwrap());
        assert!(!owner.queue_display.follow_ready(target));
        view.invoke_queue_follow_finished(old.clone().into());
        view.invoke_queue_follow_finished(old.into());
        owner.pending.borrow_mut().push(held);
        let started = Instant::now();
        while owner.queue_follow_probe().1 == reveals {
            while let Some(completion) = owner.app.take_collection_completion() { owner.completion(view, completion); }
            owner.service_queue_follow(); owner.schedule(); owner.dispatch();
            assert!(started.elapsed() < Duration::from_secs(2), "Old animation completion stranded B's current follow demand");
            std::thread::yield_now();
        }
        assert_eq!(owner.queue_follow_probe().1, reveals + 1);
        assert_eq!(owner.queue_display.current_target(), Some(target));
    });
}

#[test]
fn state_semantics_f2_corrected_queue_create_resolves_attempt_notice() {
    let sb = crate::test_support::Sandbox::new("queue-notice-corrected-create");
    composed_root(&sb, |owner, view, model, window| {
        let revision = view.get_queue_revision();
        view.invoke_queue_created("   ".into(), revision.clone());
        assert!(!view.get_queue_notice().is_empty(), "invalid attempt precondition");
        let validation = view.get_queue_notice();
        assert!(view.get_notification_rows().iter().any(|r| r.text == validation));
        view.invoke_queue_created("Corrected Queue".into(), revision);
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.rows.iter().any(|r| r.name.as_ref() == "Corrected Queue"));
        turn(owner, view, model, window);
        assert!(view.get_queue_notice().is_empty(), "Successful correction must retire the obsolete attempt notice: {}", view.get_queue_notice());
        assert!(!view.get_notification_rows().iter().any(|r| r.text == validation), "matching Create also resolves its global validation");
    });
}

#[test]
fn native_repair_corrected_queue_rename_resolves_only_its_global_validation() {
    let sb = crate::test_support::Sandbox::new("native-rename-global-validation");
    composed_root(&sb, |owner, view, model, window| {
        let texts = || view.get_notification_rows().iter().map(|r| r.text.to_string()).collect::<Vec<_>>();
        super::super::notification_root::report(view, super::super::notifications::Owner::Transport, "Unrelated membership-loss notice");
        view.invoke_queue_created("Rename target".into(), view.get_queue_revision());
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.rows.iter().any(|r| r.name.as_ref() == "Rename target"));
        turn(owner, view, model, window);
        let choice = view.get_queue_choices().iter().find(|r| r.name == "Rename target").unwrap();
        view.invoke_queue_renamed(choice.token.clone(), "   ".into(), view.get_queue_revision());
        let validation = view.get_queue_notice().to_string();
        assert!(texts().contains(&validation));
        view.invoke_queue_renamed(choice.token, "Corrected Native Ω".into(), view.get_queue_revision());
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.rows.iter().any(|r| r.name.as_ref() == "Corrected Native Ω"));
        turn(owner, view, model, window);
        assert!(view.get_queue_notice().is_empty());
        assert!(!texts().contains(&validation), "matching durable Rename must resolve its global validation row: {:?}", texts());
        assert!(texts().iter().any(|s| s == "Unrelated membership-loss notice"));
    });
}

#[test]
fn native_repair_queue_global_resolution_waits_for_exact_ack_and_preserves_newer_errors() {
    let sb = crate::test_support::Sandbox::new("native-rename-exact-global-receipt");
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_queue_created("Receipt target".into(), view.get_queue_revision());
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.rows.iter().any(|r| r.name.as_ref() == "Receipt target"));
        turn(owner, view, model, window);
        owner.stop_continuation();
        let choice = view.get_queue_choices().iter().find(|r| r.name == "Receipt target").unwrap();
        view.invoke_queue_renamed(choice.token.clone(), " ".into(), view.get_queue_revision());
        let old = view.get_notification_rows().iter().last().unwrap();
        view.invoke_queue_renamed(choice.token, "Receipt corrected".into(), view.get_queue_revision());
        let ticket = QueueTicket(owner.app.test_latest_command_id());
        assert!(view.get_notification_rows().iter().any(|r| r.id == old.id), "admission is not completed correction");
        super::super::notification_root::report(view, super::super::notifications::Owner::Queue, "Independent later Queue failure");
        view.invoke_queue_created(" ".into(), view.get_queue_revision());
        let newer = view.get_notification_rows().iter().last().unwrap();
        let inline = view.get_queue_notice();
        assert_ne!(old.id, newer.id);
        let start = Instant::now();
        let ack = loop {
            if let Some(ack) = latest_snapshot(&owner.app).queues.acknowledgment.filter(|a| a.ticket == ticket) { break ack; }
            assert!(start.elapsed() < Duration::from_secs(15)); std::thread::yield_now();
        };
        assert_eq!(ack.outcome, QueueOutcome::Completed);
        owner.queue.accept_ack(view, ack);
        owner.queue.accept_ack(view, ack); // Duplicate completion has no new authority.
        let rows: Vec<_> = view.get_notification_rows().iter().collect();
        assert!(!rows.iter().any(|r| r.id == old.id));
        assert!(rows.iter().any(|r| r.id == newer.id));
        assert!(rows.iter().any(|r| r.text == "Independent later Queue failure"));
        assert_eq!(view.get_queue_notice(), inline, "old ACK cannot retire a new inline refusal");
    });
}

#[test]
fn state_semantics_f2_queue_owner_error_resolves_only_on_owner_recovery() {
    let sb = crate::test_support::Sandbox::new("queue-notice-owner-recovery");
    composed_root(&sb, |owner, view, _model, _window| {
        let mut snapshot = latest_snapshot(&owner.app);
        snapshot.queues.persistence_error = Some("Original persistence failure".into());
        owner.queue.present(view, &snapshot);
        assert_eq!(view.get_queue_notice(), "Original persistence failure");
        view.invoke_queue_created("   ".into(), view.get_queue_revision());
        owner.queue.present(view, &snapshot);
        assert_eq!(view.get_queue_notice(), "Original persistence failure", "a callback cannot replace a current owner error");
        snapshot.queues.persistence_error = None;
        owner.queue.present(view, &snapshot);
        assert_ne!(view.get_queue_notice(), "Original persistence failure", "recovered owner error is no longer current");
    });
}

#[test]
fn state_semantics_f2_old_ack_preserves_new_validation_but_retires_its_wait_notice() {
    let sb = crate::test_support::Sandbox::new("queue-notice-exact-ack");
    composed_root(&sb, |owner, view, model, window| {
        owner.stop_continuation();
        let revision = view.get_queue_revision();
        view.invoke_queue_created("First accepted".into(), revision.clone());
        let first = QueueTicket(owner.app.test_latest_command_id());
        view.invoke_queue_created("   ".into(), revision.clone());
        let validation = view.get_queue_notice();
        assert!(!validation.is_empty());
        let start = Instant::now();
        let first_ack = loop {
            if let Some(ack) = latest_snapshot(&owner.app).queues.acknowledgment.filter(|a| a.ticket == first) { break ack; }
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        };
        assert_eq!(first_ack.outcome, QueueOutcome::Completed);
        owner.queue.accept_ack(view, first_ack);
        assert_eq!(view.get_queue_notice(), validation, "a newer validation refusal is independent of the old ACK");
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.rows.iter().any(|r| r.name.as_ref() == "First accepted"));
        view.invoke_queue_created("Second accepted".into(), view.get_queue_revision());
        let second = QueueTicket(owner.app.test_latest_command_id());
        assert!(view.get_queue_notice().is_empty(), "fresh accepted correction retires validation");
        view.invoke_queue_created("Busy attempt".into(), view.get_queue_revision());
        assert!(view.get_queue_notice().contains("pending"));
        owner.queue.accept_ack(view, first_ack);
        assert!(view.get_queue_notice().contains("pending"), "wrong ACK cannot retire the wait notice");
        // Observe the original real owner's terminal result, rather than
        // treating the callback's optimistic display as a durable completion.
        until(owner, view, model, window, || latest_snapshot(&owner.app).queues.acknowledgment.is_some_and(|a| a.ticket == second));
        turn(owner, view, model, window);
        assert!(view.get_queue_notice().is_empty(), "matching retirement resolves a wait notice");
    });
}

#[path = "support/artwork_input.rs"]
mod artwork_input;

#[test]
fn queue_preferences_recovery_root_retries_original_readback_and_rejects_stale_or_unavailable() {
    let sb = crate::test_support::Sandbox::new("preferences-recovery-root");
    let mut fixture = Application::preference_recovery_fixture(&sb);
    let app = fixture.app();
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let model = Rc::new(ContinuousModel::new());
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    macro_rules! step {
        () => {{
            let snapshot = fixture.tick();
            owner.present(&view, &snapshot);
            render(&window);
            std::thread::yield_now();
        }};
    }
    macro_rules! settle {
        ($condition:expr) => {{
            let deadline = Instant::now() + Duration::from_secs(20);
            while !$condition {
                assert!(
                    Instant::now() < deadline,
                    "preference root did not settle: {:?}",
                    owner.error_message()
                );
                step!();
            }
        }};
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle!(owner.deletion.borrow().startup_ready() && owner.table.live.get().is_some());
        let old = latest_snapshot(&app).queues.preferences;
        assert_eq!(view.get_repeat_mode(), super::super::QueueRepeat::Off);
        let authority = fixture.transport_authority();
        view.invoke_repeat_requested(super::super::QueueRepeat::Queue);
        fixture.process_commands();
        fixture.lose_pending_reply();
        settle!(
            app.snapshot()
                .unwrap()
                .queues
                .preference_readback_request
                .is_some()
                && view.get_collection_recovery_available()
        );
        let uncertain = latest_snapshot(&app);
        let request = uncertain.queues.preference_request;
        assert_eq!(uncertain.queues.preference_readback_request, Some(request));
        assert_eq!(uncertain.queues.preferences, old);
        assert_eq!(view.get_repeat_mode(), super::super::QueueRepeat::Off);
        assert!(!view.get_autoplay());
        assert!(view.get_playback_preferences_pending());
        assert!(!view.get_collection_recovery_notice().is_empty());
        let baseline = fixture.queued();
        view.invoke_autoplay_requested(true);
        assert_eq!(
            fixture.queued(),
            baseline,
            "Uncertainty must block a fresh replacement"
        );
        for _ in 0..12 {
            step!();
        }
        assert_eq!(
            fixture.readbacks, 0,
            "ordinary turns cannot issue explicit Retry"
        );
        // The capability is genuinely live here. Neither a stale display ID,
        // an unavailable facade, nor the root's fatal-SQL route may use it.
        let mut stale = uncertain.clone();
        stale.queues.preference_readback_request = Some(request + 1);
        owner.queue.present(&view, &stale);
        view.invoke_collection_recovery_retry();
        assert!(fixture.queued_readback().is_none());
        owner.queue.present(&view, &uncertain);
        fixture.unavailable(true);
        let before = fixture.queued();
        owner.queue.retry_preferences(&view, &app);
        view.invoke_collection_recovery_retry();
        assert_eq!(fixture.queued(), before);
        owner.fatal_sql.set(true);
        view.invoke_collection_recovery_retry();
        assert_eq!(fixture.queued(), before);
        assert!(!owner.recovery_available());
        owner.fatal_sql.set(false);
        fixture.unavailable(false);
        // One still-unreadable explicit readback retains the same uncertainty;
        // ordinary turns cannot turn this into an automatic retry campaign.
        view.invoke_collection_recovery_retry();
        assert_eq!(fixture.queued_readback().unwrap().1, request);
        settle!(
            fixture.readbacks == 1
                && !latest_snapshot(&app).queues.preference_pending
                && view.get_collection_recovery_available()
        );
        let unresolved_readback = latest_snapshot(&app);
        assert_eq!(
            unresolved_readback.queues.preference_readback_request,
            Some(request)
        );
        assert_eq!(unresolved_readback.queues.preferences, old);
        for _ in 0..12 {
            step!();
        }
        assert_eq!(fixture.readbacks, 1);
        fixture.restore_candidate();
        let before = std::fs::read(sb.paths.settings_path()).unwrap();
        view.invoke_collection_recovery_retry();
        let (ticket, actual_request) = fixture
            .queued_readback()
            .expect("real root Retry must submit readback");
        assert_eq!(actual_request, request);
        assert_eq!(fixture.transport_authority(), authority);
        let pending = fixture.queued();
        // Late old acknowledgment must not free the matching readback slot.
        owner.queue.accept_ack(
            &view,
            kouphonic::application::QueueAcknowledgment {
                ticket: uncertain.queues.acknowledgment.unwrap().ticket,
                operation: 0,
                outcome: QueueOutcome::Completed,
            },
        );
        owner
            .queue
            .accept_ack(&view, unresolved_readback.queues.acknowledgment.unwrap());
        view.invoke_collection_recovery_retry();
        assert_eq!(fixture.queued(), pending);
        assert_eq!(fixture.queued_readback(), Some((ticket, request)));
        assert_eq!(view.get_repeat_mode(), super::super::QueueRepeat::Off);
        settle!(
            latest_snapshot(&app).queues.preferences.revision == old.revision + 1
                && view.get_repeat_mode() == super::super::QueueRepeat::Queue
                && view.get_collection_recovery_notice().is_empty()
        );
        let durable = latest_snapshot(&app);
        assert_eq!(durable.queues.preference_readback_request, None);
        assert!(!durable.queues.preference_pending);
        assert_eq!(fixture.preference_writes, 1);
        assert_eq!(fixture.readbacks, 2);
        assert_eq!(std::fs::read(sb.paths.settings_path()).unwrap(), before);
        assert_eq!(before, fixture.candidate_bytes());
        assert!(!view.get_playback_preferences_pending());
        assert!(!view.get_collection_recovery_available());
        // An old display capability cannot revive after its original readback.
        owner.queue.present(&view, &uncertain);
        view.invoke_collection_recovery_retry();
        assert!(fixture.queued_readback().is_none());
    }));
    owner.fatal_sql.set(false);
    fixture.recover_for_teardown();
    owner.begin_close(&view);
    settle!(owner.close_ready());
    model.clear_pages();
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    drop(app);
    drop(fixture);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn queue_preferences_recovery_known_rejection_does_not_offer_readback() {
    let sb = crate::test_support::Sandbox::new("preferences-recovery-rejected");
    let mut fixture = Application::preference_recovery_fixture(&sb);
    let app = fixture.app();
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let model = Rc::new(ContinuousModel::new());
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    macro_rules! step {
        () => {{
            let snapshot = fixture.tick();
            owner.present(&view, &snapshot);
            render(&window);
            std::thread::yield_now();
        }};
    }
    macro_rules! settle {
        ($condition:expr) => {{
            let deadline = Instant::now() + Duration::from_secs(20);
            while !$condition {
                assert!(Instant::now() < deadline);
                step!();
            }
        }};
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        settle!(owner.deletion.borrow().startup_ready() && owner.table.live.get().is_some());
        let old = latest_snapshot(&app).queues.preferences;
        let invalid = b"unsupported previous generated settings document";
        std::fs::write(sb.paths.settings_path(), invalid).unwrap();
        view.invoke_autoplay_requested(true);
        settle!(
            latest_snapshot(&app).queues.preference_request != 0
                && !latest_snapshot(&app).queues.preference_pending
                && latest_snapshot(&app).queues.persistence_error.is_some()
        );
        assert_eq!(
            latest_snapshot(&app).queues.preference_readback_request,
            None
        );
        assert_eq!(latest_snapshot(&app).queues.preferences, old);
        assert!(!view.get_autoplay());
        assert!(!view.get_collection_recovery_available());
        assert!(view.get_collection_recovery_notice().is_empty());
        view.invoke_collection_recovery_retry();
        assert!(fixture.queued_readback().is_none());
        assert_eq!(fixture.readbacks, 0);
        assert_eq!(fixture.preference_writes, 1);
        assert_eq!(std::fs::read(sb.paths.settings_path()).unwrap(), invalid);
    }));
    fixture.recover_for_teardown();
    owner.begin_close(&view);
    settle!(owner.close_ready());
    model.clear_pages();
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    drop(app);
    drop(fixture);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}
struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
fn render(window: &MinimalSoftwareWindow) {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        let size = window.size();
        let mut pixels =
            vec![slint::Rgb8Pixel::default(); size.width as usize * size.height as usize];
        renderer.render(&mut pixels, size.width as usize);
    });
}
fn turn(
    owner: &Coordinator,
    view: &MainWindow,
    model: &ContinuousModel,
    window: &MinimalSoftwareWindow,
) {
    if let Some(snapshot) = owner.app.snapshot() {
        view.set_ready(snapshot.state == ApplicationState::Ready);
        if !snapshot.fields.ready() && !view.get_field_table_mode() {
            let pages = if snapshot.viewport_pages.is_empty() {
                snapshot.page.as_slice()
            } else {
                snapshot.viewport_pages.as_slice()
            };
            let stamp = PageStamp {
                query_generation: snapshot.query_generation,
                db_generation: snapshot.database_generation,
            };
            let offsets = super::super::viewport_offsets(
                view.get_song_scroll_y(), view.get_song_row_height(),
            );
            if model.would_update(snapshot.count, stamp, pages, offsets) {
                view.invoke_retire_table_presses();
                model.update(snapshot.count, stamp, pages, offsets).unwrap();
            }
        }
        owner.present(view, &snapshot);
    }
    render(window);
    std::thread::yield_now();
}
#[track_caller]
fn until(
    owner: &Coordinator,
    view: &MainWindow,
    model: &ContinuousModel,
    window: &MinimalSoftwareWindow,
    mut condition: impl FnMut() -> bool,
) {
    let begin = Instant::now();
    let caller = std::panic::Location::caller();
    while !condition() {
        assert!(
            begin.elapsed() < Duration::from_secs(20),
            "Composed controller did not settle at caller line {}: error={:?}, section={}/{}, table_live={}, selection_scope={}, selection_busy={}, catalog_page={}, deletion_startup={}, pending={}, ready={}, main_visible={}, lyrics_visible={}, track_active={}, fields_enabled={}, fields_ready={}, modal={}, busy={}, sort_pending={}, total={:?}, count_dirty={}, state={:?}",
            caller.line(),
            owner.error_message(),
            owner.section.get(),
            view.get_section(),
            owner.table.live.get().is_some(),
            owner.selection.borrow().scope().is_some(),
            owner.selection.borrow().busy(),
            owner.catalog.borrow().page().is_some(),
            owner.deletion.borrow().startup_ready(),
            owner.pending.borrow().len(),
            view.get_ready(), view.get_main_content_visible(), view.get_lyrics_visible(), view.get_track_viewport_active(), owner.fields.enabled.get(), owner.app.snapshot().is_some_and(|s| s.fields.ready()), view.get_collection_modal(), view.get_collection_busy(), view.get_sort_pending(), owner.playlist_total.get(), owner.count_dirty.get(), owner.app.snapshot().map(|s| (s.state, s.library_failure.clone()))
        );
        turn(owner, view, model, window);
    }
}

// Actual application/router/Slint root, with original owned teardown even if a
// regression assertion fails. Never opens a native window or playback endpoint.
fn composed_root(
    sb: &crate::test_support::Sandbox,
    test: impl FnOnce(&Coordinator, &MainWindow, &ContinuousModel, &MinimalSoftwareWindow),
) {
    composed_root_with_start(
        sb,
        |sb| Application::start_at(sb.paths.clone()).unwrap(),
        test,
    );
}
fn composed_root_with_start(
    sb: &crate::test_support::Sandbox,
    start: impl FnOnce(&crate::test_support::Sandbox) -> Application,
    test: impl FnOnce(&Coordinator, &MainWindow, &ContinuousModel, &MinimalSoftwareWindow),
) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let app = Rc::new(start(sb));
    let model = Rc::new(ContinuousModel::new());
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        until(&owner, &view, &model, &window, || {
            owner.fields.enabled.get()
                && view.get_fields_available()
                && owner.fields.display.borrow().count.is_some_and(|n| {
                    owner.fields.rows.row_count() as u64 == n
                        && (n == 0 || !owner.table.visible.borrow().is_empty())
                })
                && owner.table.live.get().is_some()
                && owner.table.summary_current.get()
                && owner
                    .table
                    .visible
                    .borrow()
                    .iter()
                    .all(|row| row.checked.is_some())
                && !owner.table.actions.borrow().pending()
                && owner.deletion.borrow().startup_ready()
        });
        test(&owner, &view, &model, &window);
    }));
    if !owner.closing.get() {
        assert!(!owner.close_failure_ready());
    }
    let artwork_already_joined = owner.art_closed.get();
    owner.begin_close(&view);
    if result.is_err() && owner.art.borrow().can_retry_cleanup() {
        // End deterministic fault injection through the same explicit original-
        // owner path before unwinding the fixture. Never fabricate join proof.
        view.invoke_collection_recovery_retry();
    }
    if !artwork_already_joined {
        assert!(
            !owner.close_failure_ready(),
            "The original artwork join has not been observed yet"
        );
    }
    until(&owner, &view, &model, &window, || owner.close_ready());
    assert!(owner.close_failure_ready());
    app.request_close();
    until(&owner, &view, &model, &window, || app.is_finished());
    model.clear_pages();
    view.set_rows(ModelRc::default());
    view.set_song_data(ModelRc::default());
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    Rc::try_unwrap(app)
        .ok()
        .expect("original application owner")
        .join()
        .unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}
fn table_input(owner: &Coordinator, view: &MainWindow, index: usize, action: i32, shift: bool) {
    let row = owner
        .table
        .visible
        .borrow()
        .iter()
        .find(|row| row.index == index)
        .copied();
    let press = super::super::SongPress {
        valid: true,
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        identity: row
            .filter(|_| action != 4)
            .map(|r| format!("t:{}", r.track.get()))
            .unwrap_or_default()
            .into(),
        index: if action == 4 { -1 } else { index as i32 },
        checked: if action == 4 {
            false
        } else {
            row.unwrap().checked.unwrap()
        },
        action,
        shift,
        ..Default::default()
    };
    let accepted = view.invoke_table_press_validate(press);
    assert!(
        accepted.valid,
        "Actual root input was refused: index={index}, action={action}, modal={}, busy={}, ready={}, pending={}",
        view.get_collection_modal(),
        view.get_collection_busy(),
        view.get_ready(),
        owner.table.actions.borrow().pending()
    );
    view.invoke_table_intent(accepted, 0.0, 0.0);
}
fn settled_checks(owner: &Coordinator) -> bool {
    owner.table.summary_current.get()
        && !owner.table.actions.borrow().pending()
        && !owner.summary_dirty.get()
        && owner
            .table
            .visible
            .borrow()
            .iter()
            .all(|row| row.checked.is_some())
        && !owner.pending.borrow().iter().any(|p| {
            matches!(
                p.route,
                Route::Table(_, _) | Route::Summary(_) | Route::Point(_, _)
            )
        })
}
fn current_picker(
    owner: &Coordinator,
    view: &MainWindow,
    model: &ContinuousModel,
    window: &MinimalSoftwareWindow,
) -> slint::SharedString {
    until(owner, view, model, window, || {
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    view.get_picker_session()
}
fn create_picker_destination(view: &MainWindow, kind: crate::ui::DestinationKind, name: &str) {
    let session = view.get_picker_session();
    view.invoke_picker_draft_edited(session.clone(), kind, name.into());
    let request = view.invoke_picker_issue_request(session.clone());
    assert!(!request.is_empty(), "The current picker must issue a submission");
    view.invoke_picker_create(session, kind, name.into(), request);
    assert!(view.get_picker_pending(), "Create was refused: {}", view.get_error_message());
}
fn current_detail_count(owner: &Coordinator) -> Option<u64> {
    if owner.fields.enabled.get() {
        owner.fields.display.borrow().count
    } else {
        owner.dense.borrow().count()
    }
}

fn open_first_detail(
    owner: &Coordinator,
    view: &MainWindow,
    model: &ContinuousModel,
    window: &MinimalSoftwareWindow,
    count: u64,
) {
    view.invoke_navigate(1);
    until(owner, view, model, window, || {
        view.get_collections_available()
            && view
                .get_playlist_rows()
                .row_data(0)
                .is_some_and(|row| row.ready)
    });
    let row = view.get_playlist_rows().row_data(0).unwrap();
    view.invoke_playlist_opened(row.token, view.get_playlist_revision());
    until(owner, view, model, window, || {
        current_detail_count(owner) == Some(count)
            && owner.table.live.get().is_some()
            && !owner.table.visible.borrow().is_empty()
            && settled_checks(owner)
    });
}

#[test]
fn native_detail_row_actions_preserve_header_through_dismiss_navigation_and_remove() {
    let sb = crate::test_support::Sandbox::new("detail-modal-header");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Modal header").unwrap())
        .unwrap();
    for id in 1..=3 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_first_detail(owner, view, model, window, 3);
        let heading = "Playlist – Modal header";
        assert_eq!(view.get_detail_heading().as_str(), heading);
        assert!(view.get_detail_actions_enabled());
        let original_scope = owner.table.live.get().unwrap();
        let original_stamp = owner.detail.borrow().as_ref().unwrap().stamp;
        let library_revision = latest_snapshot(&owner.app).database_generation;
        table_input(owner, view, 1, 1, false);
        until(owner, view, model, window, || {
            view.get_collection_modal()
                && owner.table.actions.borrow().menu().is_some_and(|m| {
                    m.ready && view.get_song_menu_capture() == format!("m:{}", m.serial)
                })
        });
        assert!(view.get_detail_available());
        assert_eq!(owner.table.live.get(), Some(original_scope));
        assert_eq!(
            owner.detail.borrow().as_ref().unwrap().stamp,
            original_stamp
        );
        assert_eq!(
            latest_snapshot(&owner.app).database_generation,
            library_revision
        );
        assert_eq!(current_detail_count(owner), Some(3));
        assert_eq!(
            view.get_detail_heading().as_str(),
            heading,
            "Opening a modal must disable interaction without declaring the existing playlist unavailable"
        );
        assert!(!view.get_detail_actions_enabled());
        let row = owner.table.visible.borrow()[1];
        let underlying = super::super::SongPress {
            valid: true,
            identity: format!("t:{}", row.track.get()).into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            index: row.index as i32,
            checked: row.checked.unwrap(),
            action: 2,
            ..Default::default()
        };
        assert!(!view.invoke_table_press_validate(underlying).valid);
        view.invoke_dismiss_song_menu();
        until(owner, view, model, window, || {
            !view.get_collection_modal()
                && owner.table.actions.borrow().menu().is_none()
                && settled_checks(owner)
        });
        assert_eq!(view.get_detail_heading().as_str(), heading);
        assert!(view.get_detail_actions_enabled());
        assert_eq!(owner.table.live.get(), Some(original_scope));

        view.invoke_playlist_back();
        until(owner, view, model, window, || {
            view.get_section() == 1
                && view.get_collections_available()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready && r.name == "Modal header")
        });
        open_first_detail(owner, view, model, window, 3);
        assert_eq!(view.get_detail_heading().as_str(), heading);
        let before_remove = owner.detail.borrow().as_ref().unwrap().stamp;
        table_input(owner, view, 1, 1, false);
        until(owner, view, model, window, || {
            view.get_collection_modal()
                && owner.table.actions.borrow().menu().is_some_and(|m| {
                    m.ready && view.get_song_menu_capture() == format!("m:{}", m.serial)
                })
        });
        assert_eq!(view.get_detail_heading().as_str(), heading);
        view.invoke_choose_song_menu(3);
        until(owner, view, model, window, || {
            !view.get_collection_modal()
                && view.get_detail_available()
                && current_detail_count(owner) == Some(2)
                && owner.table.visible.borrow().len() == 2
                && settled_checks(owner)
        });
        assert_eq!(view.get_detail_heading().as_str(), heading);
        assert!(view.get_detail_actions_enabled());
        assert_eq!(
            owner
                .table
                .visible
                .borrow()
                .iter()
                .map(|r| r.track.get())
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        let after_remove = owner.detail.borrow().as_ref().unwrap().stamp;
        assert_eq!(after_remove.id, before_remove.id);
        assert!(after_remove.revision > before_remove.revision);
        assert_eq!(after_remove.library_revision, library_revision);
        assert_eq!(latest_snapshot(&owner.app).count, 4);
        assert!(owner.error_message().is_none());

        view.invoke_playlist_back();
        until(owner, view, model, window, || {
            view.get_section() == 1
                && view.get_collections_available()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready && r.name == "Modal header")
        });
        open_first_detail(owner, view, model, window, 2);
        assert_eq!(view.get_detail_heading().as_str(), heading);
        // The actual authoritative unavailable input must still select the
        // unavailable label and disable actions. No SQL stamp is bypassed.
        view.set_detail_available(false);
        render(window);
        assert_eq!(view.get_detail_heading().as_str(), "Playlist unavailable");
        assert!(!view.get_detail_actions_enabled());
        view.set_detail_available(true);
        render(window);
        assert_eq!(view.get_detail_heading().as_str(), heading);
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    let catalog = db.playlist_catalog(None).unwrap();
    assert_eq!(catalog.rows.len(), 1);
    assert_eq!(catalog.rows[0].name.as_str(), "Modal header");
    let members = db.membership_page(catalog.rows[0].stamp, None).unwrap();
    assert_eq!(
        members
            .rows
            .iter()
            .map(|r| r.track.get())
            .collect::<Vec<_>>(),
        vec![1, 3]
    );
    assert_eq!(db.count(&query(0, false)).unwrap(), 4);
    db.close().unwrap();
}

// Request a real bounded SQL page without running the root action scheduler.
// This lets activation assertions inspect its original Driver before any
// publication/playback, and keeps all tests endpoint-free.
fn cold_song_arrival(owner: &Coordinator, view: &MainWindow, index: i32) {
    let index = index as u64;
    owner.fields.display.borrow_mut().viewport(index, 1).unwrap();
    let start = Instant::now();
    let page = loop {
        {
            let mut display = owner.fields.display.borrow_mut();
            if let Some(slot) = display.pages.iter().position(|p| {
                (p.start()..p.start() + p.rows().len() as u64).contains(&index)
            }) {
                break display.pages.swap_remove(slot);
            }
            if owner.free(Client::Display) && let Some((local, request)) = display.next() {
                assert!(owner.enqueue(Client::Display, Route::FieldDisplay(local), request));
            }
        }
        owner.dispatch();
        if let Some(completion) = owner.app.take_collection_completion() {
            owner.completion(view, completion);
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    };
    let projection = super::super::field_table::ProjectedPage::new(
        &page, page.start(), &owner.fields.budget,
    ).unwrap();
    let total = owner.fields.display.borrow().count.unwrap();
    view.invoke_retire_table_presses();
    owner.fields.rows.replace_compatible(page.stamp(), total as usize, [Some(projection), None]).unwrap();
}
fn admit(app: &Application, command: impl Fn() -> kouphonic::application::Command) {
    let start = Instant::now();
    loop {
        match app.try_command(command()) {
            Ok(()) => return,
            Err(
                kouphonic::application::CommandAdmission::Busy
                | kouphonic::application::CommandAdmission::Full,
            ) => (),
            Err(error) => panic!("Unexpected test command refusal: {error:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::yield_now();
    }
}
pub(super) use crate::test_support::latest_snapshot;

#[test]
fn final_hooks_cold_songs_keep_original_selection_across_page_only_retirement() {
    let sb = crate::test_support::Sandbox::new("final-cold-songs");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        assert!(owner.fields.rows.handle(299).is_none());
        view.invoke_request_table_keyboard(299, 2);
        let original = match &owner.keyboard.borrow().target() {
            Some(target) => {
                assert_eq!(target.index, 299);
                owner.keyboard_navigation.get()
            }
            _ => panic!("Cold key was not captured"),
        };
        let ticket = owner.keyboard_row_ticket.get().unwrap();
        view.invoke_retire_table_presses();
        assert_eq!(owner.keyboard_navigation.get(), original);
        assert!(owner.keyboard.borrow().target().is_some());
        cold_song_arrival(owner, view, 299);
        let track = owner.fields.rows.handle(299).unwrap().track;
        owner.advance_keyboard(view);
        assert!(owner.keyboard.borrow().target().is_none());
        assert_eq!(view.get_selected_index(), 299);
        until(owner, view, model, window, || {
            latest_snapshot(&owner.app).selected == Some(track)
        });
        assert_eq!(latest_snapshot(&owner.app).row_ack.unwrap().ticket, ticket);
        assert_eq!(owner.keyboard_navigation.get(), original);
    });
}

#[test]
fn final_hooks_cold_activation_keeps_original_grant_and_stop_cannot_be_bypassed() {
    let sb = crate::test_support::Sandbox::new("final-cold-activation");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        let before: Vec<_> = latest_snapshot(&owner.app)
            .queues
            .rows
            .iter()
            .map(|r| r.stamp)
            .collect();
        view.invoke_request_table_keyboard(299, 3);
        let original = owner.keyboard_preparation_ticket.get().unwrap();
        assert!(owner.keyboard.borrow().target().is_some());
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(false));
        // A later Stop invalidates the original preparation. Page arrival must
        // never allocate a new action after this transport boundary.
        admit(&owner.app, || kouphonic::application::Command::Stop);
        cold_song_arrival(owner, view, 299);
        owner.advance_keyboard(view);
        assert!(owner.keyboard.borrow().target().is_none());
        assert!(owner.action.borrow().is_some());
        assert_eq!(owner.action.borrow().as_ref().unwrap().ticket(), original);
        until(owner, view, model, window, || {
            owner.action.borrow().is_none()
                && owner.app.queue_preparation_cleanup_status() == Ok(true)
        });
        assert_eq!(
            latest_snapshot(&owner.app)
                .queues
                .rows
                .iter()
                .map(|r| r.stamp)
                .collect::<Vec<_>>(),
            before
        );
        assert!(latest_snapshot(&owner.app).playback.is_none());
    });
}

#[test]
fn final_hooks_new_key_navigation_and_modal_retire_unsubmitted_authority() {
    let sb = crate::test_support::Sandbox::new("final-cold-supersession");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_request_table_keyboard(299, 2);
        view.invoke_request_table_keyboard(298, 2);
        assert_eq!(owner.keyboard.borrow().target().unwrap().index, 298);
        // A matching page for a superseded target never selects it.
        cold_song_arrival(owner, view, 299);
        owner.advance_keyboard(view);
        assert_eq!(view.get_selected_index(), 298);
        view.invoke_request_table_keyboard(0, 3);
        assert!(owner.keyboard.borrow().target().is_some());
        view.invoke_navigate(1);
        view.invoke_navigate(0);
        assert!(owner.keyboard.borrow().target().is_none());
        assert!(owner.keyboard_retirement.borrow().is_some());
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(false));
        until(owner, view, model, window, || {
            owner.keyboard_retirement.borrow().is_none()
        });
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(true));
        view.invoke_request_table_keyboard(299, 2);
        view.invoke_open_queue_popup(false);
        assert!(owner.keyboard.borrow().target().is_none());
        view.invoke_retire_queue_popup();
    });
}

#[test]
fn final_hooks_detail_cold_selection_and_activation_use_real_table_callback() {
    let sb = crate::test_support::Sandbox::new("final-cold-detail");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 270).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Cold detail").unwrap())
        .unwrap();
    for id in 1..=270 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_first_detail(owner, view, model, window, 270);
        assert!(owner.fields.rows.handle(269).is_none());
        view.invoke_jump_detail(269);
        assert_eq!(owner.keyboard.borrow().target().unwrap().index, 269);
        view.invoke_retire_table_presses();
        assert!(owner.keyboard.borrow().target().is_some());
        until(owner, view, model, window, || {
            view.get_detail_selected() == 269 && owner.keyboard.borrow().target().is_none()
        });
        assert!(owner.keyboard.borrow().target().is_none());
        // Retire the rich model while retaining its actual original field page.
        let stamp = owner.fields.display.borrow().stamp().unwrap();
        let pages = owner.fields.rows.replace_compatible(stamp, 270, [None, None]).unwrap();
        view.invoke_request_table_keyboard(269, 3);
        let original = owner.keyboard_preparation_ticket.get().unwrap();
        assert!(owner.keyboard.borrow().target().is_some());
        owner.fields.rows.replace_compatible(stamp, 270, pages).unwrap();
        assert!(owner.keyboard.borrow().target().is_some());
        owner.advance_keyboard(view);
        assert!(owner.keyboard.borrow().target().is_none());
        assert_eq!(owner.action.borrow().as_ref().unwrap().ticket(), original);
        // Cancel before publication: this test never starts a playback endpoint.
        owner.action.borrow_mut().as_mut().unwrap().cancel();
        until(owner, view, model, window, || {
            owner.action.borrow().is_none()
        });
        assert!(latest_snapshot(&owner.app).playback.is_none());
    });
}

fn take_unsent(owner: &Coordinator, matches: impl Fn(Route) -> bool) -> Pending {
    let mut pending = owner.pending.borrow_mut();
    let index = pending.iter().position(|p| matches(p.route)).unwrap();
    let request = pending.remove(index);
    assert!(
        request.request.is_some(),
        "Injection must precede Application admission"
    );
    request
}
fn root_request_until(
    owner: &Coordinator,
    view: &MainWindow,
    matches: impl Fn(&w::Request) -> bool,
) -> Pending {
    let start = Instant::now();
    loop {
        while let Some(completion) = owner.app.take_collection_completion() {
            owner.completion(view, completion);
        }
        owner.schedule();
        let found = owner
            .pending
            .borrow()
            .iter()
            .position(|p| p.request.as_ref().is_some_and(&matches));
        if let Some(index) = found {
            return owner.pending.borrow_mut().remove(index);
        }
        owner.dispatch();
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Root request did not arrive: {:?}",
            owner.error_message()
        );
        std::thread::yield_now();
    }
}

#[test]
fn final_hooks_action_terminal_failure_keeps_driver_until_exact_retry_and_ack() {
    let sb = crate::test_support::Sandbox::new("final-action-terminal");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        table_input(owner, view, 0, 1, false);
        current_picker(owner, view, model, window);
        create_picker_destination(view, crate::ui::DestinationKind::Playlist, "Never replayed");
        let ticket = owner.action.borrow().as_ref().unwrap().ticket();
        let held = root_request_until(owner, view, |r| {
            matches!(r, w::Request::Action(w::actions::Request::Continue(_)))
        });
        let Some(w::Request::Action(w::actions::Request::Continue(token))) = held.request else {
            panic!()
        };
        owner.not_admitted(held.route);
        owner.action.borrow_mut().as_mut().unwrap().cancel();
        owner.schedule();
        let held = take_unsent(owner, |r| matches!(r, Route::Action(_)));
        assert!(
            matches!(held.request, Some(w::Request::Action(w::actions::Request::Retire(t))) if t == token)
        );
        owner.failed(
            view,
            held.route,
            "Injected original Retire failure before execution",
        );
        owner.schedule();
        let held = take_unsent(owner, |r| matches!(r, Route::Action(_)));
        assert!(
            matches!(held.request, Some(w::Request::Action(w::actions::Request::Outcome(t))) if t == token)
        );
        owner.failed(
            view,
            held.route,
            "Injected original Outcome failure before execution",
        );
        assert!(owner.close_blocked().is_some());
        for _ in 0..20 {
            owner.schedule();
        }
        assert!(owner.free(Client::Actions));
        assert_eq!(owner.action.borrow().as_ref().unwrap().ticket(), ticket);
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(false));
        assert!(!owner.close_failure_ready());
        view.invoke_collection_recovery_retry();
        until(owner, view, model, window, || {
            owner.action.borrow().is_none()
        });
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(true));
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    db.close().unwrap();
}

#[test]
fn final_hooks_deletion_failure_recovers_original_receipt_without_continue_replay() {
    let sb = crate::test_support::Sandbox::new("final-delete-terminal");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.create_playlist(CollectionName::new("Preserved playlist").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_collections_available()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready)
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        owner.prepare_delete(owner.lookup(&row.token, &view.get_playlist_revision(), false));
        until(owner, view, model, window, || {
            owner.deletion.borrow().capture_ready()
        });
        owner.deletion.borrow_mut().confirm().unwrap();
        let held = root_request_until(owner, view, |r| {
            matches!(
                r,
                w::Request::PlaylistsSelection(p::Request::ContinueDelete(_))
            )
        });
        let Some(w::Request::PlaylistsSelection(p::Request::ContinueDelete(token))) = held.request
        else {
            panic!()
        };
        let receipt = owner.deletion.borrow().receipt().unwrap();
        owner.not_admitted(held.route);
        owner.deletion.borrow_mut().cancel();
        owner.schedule();
        let held = take_unsent(owner, |r| matches!(r, Route::Deletion(_)));
        assert!(
            matches!(held.request, Some(w::Request::PlaylistsSelection(p::Request::CancelDelete(t))) if t == token)
        );
        owner.failed(
            view,
            held.route,
            "Injected CancelDelete failure before execution",
        );
        assert!(owner.close_blocked().is_some());
        assert!(!owner.deletion.borrow().close_ready());
        assert_eq!(owner.deletion.borrow().receipt(), Some(receipt));
        view.invoke_collection_recovery_retry();
        let start = Instant::now();
        while !owner.deletion.borrow().close_ready() {
            while let Some(completion) = owner.app.take_collection_completion() {
                owner.completion(view, completion);
            }
            owner.schedule();
            for pending in owner
                .pending
                .borrow()
                .iter()
                .filter(|p| matches!(p.route, Route::Deletion(_)))
            {
                assert!(!matches!(
                    pending.request,
                    Some(w::Request::PlaylistsSelection(
                        p::Request::ContinueDelete(_) | p::Request::BeginDelete(_)
                    ))
                ));
            }
            owner.dispatch();
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
        assert_eq!(
            owner.deletion.borrow().terminal_outcome().unwrap().deleted,
            0
        );
        assert!(owner.close_blocked().is_none());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.close().unwrap();
}

#[test]
fn final_hooks_receipt_conflict_preserves_bytes_and_close_uses_real_retirement() {
    let sb = crate::test_support::Sandbox::new("final-receipt-conflict");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let path = sb.paths.data_dir().join("queue-operation.json");
    let conflict = b"generated preserved root conflict\0\xff";
    composed_root(&sb, |owner, view, model, window| {
        std::fs::write(&path, conflict).unwrap();
        table_input(owner, view, 0, 1, false);
        current_picker(owner, view, model, window);
        create_picker_destination(view, crate::ui::DestinationKind::Playlist, "Conflicting receipt");
        until(owner, view, model, window, || {
            owner.interaction_close_ready()
        });
        assert_eq!(std::fs::read(&path).unwrap(), conflict);
        assert_eq!(owner.app.queue_preparation_cleanup_status(), Ok(true));
        assert!(owner.error_message().is_some());
        assert!(owner.close_blocked().is_none());
        assert!(!owner.close_failure_ready());
    });
    assert_eq!(std::fs::read(&path).unwrap(), conflict);
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    db.close().unwrap();
}

#[test]
fn final_hooks_staging_errors_are_bounded_retryable_and_owner_free_capture_recovers() {
    let sb = crate::test_support::Sandbox::new("final-staging");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.create_playlist(CollectionName::new("Staging").unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_collections_available()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready)
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        owner.playlist_action(
            PlaylistAction::AddQueue,
            &row.token,
            &view.get_playlist_revision(),
            false,
        );
        owner.schedule();
        let request = take_unsent(owner, |r| matches!(r, Route::StageCapture));
        owner.not_admitted(request.route);
        until(owner, view, model, window, || {
            owner.staging.borrow().is_none() && !view.get_collection_busy()
        });
        owner.playlist_action(
            PlaylistAction::AddQueue,
            &row.token,
            &view.get_playlist_revision(),
            false,
        );
        until(owner, view, model, window, || {
            matches!(
                owner.source.borrow().as_ref(),
                Some(Source::Playlists { .. })
            )
        });
        let original = owner.staging.borrow().as_ref().unwrap().capture;
        view.invoke_retire_queue_popup();
        owner.schedule();
        let request = take_unsent(owner, |r| matches!(r, Route::StageRetire));
        owner.failed(
            view,
            request.route,
            "Injected retirement failure before execution",
        );
        let serial = owner.serials.get();
        for _ in 0..20 {
            owner.schedule();
        }
        assert_eq!(owner.serials.get(), serial);
        assert!(owner.close_blocked().is_some());
        assert_eq!(owner.staging.borrow().as_ref().unwrap().capture, original);
        let progress_before_close = owner.owner_progress.get();
        owner.begin_close(view);
        owner.schedule();
        let request = take_unsent(owner, |r| matches!(r, Route::StageRetire));
        owner.failed(view, request.route, "Injected Closing retry failure");
        for _ in 0..20 {
            owner.terminal_wakeup(TerminalWake::Closing);
            owner.schedule();
        }
        assert!(
            !owner
                .pending
                .borrow()
                .iter()
                .any(|p| matches!(p.route, Route::StageRetire))
        );
        assert!(!owner.close_failure_ready());
        assert!(owner.close_blocked().is_some());
        assert_eq!(
            owner.owner_progress.get(),
            progress_before_close,
            "Scheduling/failures cannot manufacture owner progress"
        );
        let start = Instant::now();
        while !owner.art_closed.get() {
            owner.poll_artwork_join();
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert_eq!(owner.owner_progress.get(), progress_before_close + 1);
        assert!(
            !owner.staging.borrow().as_ref().unwrap().halted,
            "The original artwork join admits the second terminal attempt"
        );
        owner.schedule();
        let request = take_unsent(owner, |r| matches!(r, Route::StageRetire));
        owner.failed(
            view,
            request.route,
            "Injected final automatic retry failure",
        );
        for _ in 0..20 {
            owner.poll_artwork_join();
            owner.schedule();
        }
        assert_eq!(owner.owner_progress.get(), progress_before_close + 1);
        assert!(owner.staging.borrow().as_ref().unwrap().halted);
        // The explicit gesture starts a new bounded episode on the same capture.
        view.invoke_collection_recovery_retry();
        until(owner, view, model, window, || {
            owner.staging.borrow().is_none()
        });
        assert!(owner.owner_progress.get() > 0);
    });
}

#[test]
fn final_r3_sql_unavailable_keeps_explicit_artwork_retry_and_joins_original_owner() {
    let sb = crate::test_support::Sandbox::new("final-r3-artwork-retry");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    let original_artwork = RefCell::new(None);
    composed_root(&sb, |owner, view, model, window| {
        let original = owner.artwork_cleanup_owner();
        assert!(Rc::ptr_eq(&original, &owner.art));
        original.borrow_mut().inject_cleanup_spawn_failures(3);
        *original_artwork.borrow_mut() = Some(original.clone());
        let progress_before_close = owner.owner_progress.get();
        // A genuine original grant return supplies the other-owner release
        // edge after the initial spawn failure and one Closing retry fail.
        assert!(model.identity(299).is_none());
        view.invoke_request_table_keyboard(299, 3);
        assert!(owner.keyboard.borrow().target().is_some());
        owner.begin_close(view);
        assert!(original.borrow().can_retry_cleanup());
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
                && owner.control.borrow().is_none()
                && owner.table.actions.borrow().quiescent()
                && owner.selection.borrow().close_ready()
                && owner.deletion.borrow().close_ready()
                && owner.keyboard_retirement.borrow().is_none()
        });
        assert_eq!(
            owner.owner_progress.get(),
            progress_before_close + 1,
            "Only the exact grant acknowledgment released an owner"
        );
        assert!(original.borrow().can_retry_cleanup());
        assert!(original.borrow().shutdown.is_none());
        assert_eq!(
            original.borrow().terminal_disposition(),
            TerminalDisposition::PreservedFailure
        );
        assert!(!owner.close_failure_ready());
        // Inject the frontend SQL-unavailable disposition over a healthy SQL
        // fixture. SQL stays alive for actual original Application teardown.
        owner.fatal_sql.set(true);
        owner.terminal_wakeup(TerminalWake::SqlUnavailable);
        let progress = owner.owner_progress.get();
        for _ in 0..20 {
            turn(owner, view, model, window);
        }
        assert_eq!(owner.owner_progress.get(), progress);
        assert!(view.get_collection_recovery_available());
        assert!(!view.get_collection_recovery_notice().is_empty());
        assert!(original.borrow().can_retry_cleanup());
        assert!(!owner.art_closed.get());
        assert!(!owner.close_ready());
        view.invoke_collection_recovery_retry();
        assert!(!original.borrow().can_retry_cleanup());
        until(owner, view, model, window, || owner.art_closed.get());
        assert!(Rc::ptr_eq(&original, &owner.artwork_cleanup_owner()));
        let art = original.borrow();
        assert!(
            art.shutdown.is_some(),
            "Original cleanup owner must actually join"
        );
        assert_eq!(art.shutdown.as_ref().unwrap().usage.jobs, 0);
        // Painted images retain their charge until the renderer is destroyed.
        assert!(art.shutdown.as_ref().unwrap().usage.retained <= crate::metadata::artwork::RETAINED_BYTES);
        assert!(
            art.cleanup_error().is_some(),
            "Retain failure evidence after the real join"
        );
        drop(art);
        assert!(owner.pending.borrow().is_empty() && owner.control.borrow().is_none());
        assert!(owner.close_failure_ready());
        assert!(owner.close_ready());
        assert!(!owner.recovery_available());
    });
    // composed_root destroys the real component/model graph before running the
    // unchanged pool retirement gate. Retaining Session is not retaining pixels.
    let original = original_artwork.into_inner().unwrap();
    assert_eq!(original.borrow().pool.usage().slots, 0);
    assert_eq!(original.borrow().pool.usage().bytes, 0);
    assert!(!original.borrow().pool.has_pending());
    assert!(original.borrow().shutdown.is_some());
}

#[test]
fn repaired_root_destination_load_page_select_and_checked_create_preserve_capture() {
    use crate::ui::DestinationKind;
    let sb = crate::test_support::Sandbox::new("root-destination-repair");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    for n in 0..129 {
        db.create_playlist(CollectionName::new(&format!("Destination {n:03}")).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        table_input(owner, view, 0, 0, false);
        until(owner, view, model, window, || {
            owner.checked.get() == 1 && settled_checks(owner)
        });
        table_input(owner, view, 2, 0, true);
        until(owner, view, model, window, || {
            owner.checked.get() == 3 && settled_checks(owner)
        });
        // Full artwork/title-cell action captures only row four, despite checks.
        table_input(owner, view, 3, 1, false);
        let session = current_picker(owner, view, model, window);
        until(owner, view, model, window, || {
            view.get_picker_playlists().row_count() == 128 && !view.get_picker_next().is_empty()
        });
        let capture = owner.table.actions.borrow().menu().unwrap();
        assert_eq!(capture.kind, s::CaptureKind::SingleRow(TrackId::new(4).unwrap()));
        let first = view.get_picker_playlists().row_data(0).unwrap();
        view.invoke_picker_page_requested(
            session.clone(), DestinationKind::Playlist, view.get_picker_next(), view.get_picker_playlist_revision(),
        );
        until(owner, view, model, window, || {
            view.get_picker_playlists().row_count() == 1 && !view.get_picker_previous().is_empty()
        });
        assert_eq!(view.get_picker_session(), session);
        assert_eq!(owner.table.actions.borrow().menu().unwrap().token, capture.token);
        view.invoke_picker_page_requested(
            session.clone(), DestinationKind::Playlist, view.get_picker_previous(), view.get_picker_playlist_revision(),
        );
        until(owner, view, model, window, || {
            view.get_picker_playlists().row_count() == 128
                && view.get_picker_playlists().row_data(0).is_some_and(|row| row.ready)
        });
        let current = view.get_picker_playlists().row_data(0).unwrap();
        assert_eq!(current.label, first.label);
        assert_ne!(current.token, first.token, "Old destination page token must be stale");
        let request = view.invoke_picker_issue_request(session.clone());
        view.invoke_picker_append(session, DestinationKind::Playlist, current.token, view.get_picker_playlist_revision(), request);
        assert!(view.get_picker_pending());
        until(owner, view, model, window, || {
            owner.interaction_close_ready()
                && !view.get_collection_busy()
                && settled_checks(owner)
        });
        assert_eq!(owner.checked.get(), 3);
        // Footer captures the SQL checked set, then the actual dialog creates.
        table_input(owner, view, 0, 4, false);
        current_picker(owner, view, model, window);
        assert_eq!(owner.table.actions.borrow().menu().unwrap().kind, s::CaptureKind::Checked);
        create_picker_destination(view, DestinationKind::Playlist, "Checked Mix");
        until(owner, view, model, window, || {
            owner.interaction_close_ready() && !view.get_collection_modal()
        });
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    let first = db.playlist_catalog(None).unwrap();
    let destination = first
        .rows
        .iter()
        .find(|row| row.name.as_str() == "Destination 000")
        .unwrap();
    let members = db.membership_page(destination.stamp, None).unwrap();
    assert_eq!(members.rows.len(), 1);
    assert_eq!(members.rows[0].track, TrackId::new(4).unwrap());
    let second = db.playlist_catalog(first.next_after).unwrap();
    let created = second
        .rows
        .iter()
        .find(|row| row.name.as_str() == "Checked Mix")
        .unwrap();
    let members = db.membership_page(created.stamp, None).unwrap();
    assert_eq!(
        members
            .rows
            .iter()
            .map(|row| row.track.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    db.close().unwrap();
}

#[test]
fn repaired_root_detail_shift_scroll_sort_reset_and_consumed_marker() {
    let sb = crate::test_support::Sandbox::new("root-detail-repair");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 270).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Detail").unwrap())
        .unwrap();
    for id in 1..=270 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_first_detail(owner, view, model, window, 270);
        table_input(owner, view, 0, 0, false);
        until(owner, view, model, window, || {
            owner.checked.get() == 1 && settled_checks(owner)
        });
        table_input(owner, view, 2, 0, true);
        until(owner, view, model, window, || {
            owner.checked.get() == 3 && settled_checks(owner)
        });
        assert_eq!(
            owner
                .table
                .visible
                .borrow()
                .iter()
                .take(4)
                .map(|r| r.checked)
                .collect::<Vec<_>>(),
            vec![Some(true), Some(true), Some(true), Some(false)]
        );
        let scope = owner.table.live.get();
        let scroll = -128.0 * view.get_detail_row_height();
        view.invoke_scroll_detail_to(scroll);
        render(window);
        until(owner, view, model, window, || {
            owner
                .table
                .visible
                .borrow()
                .first()
                .is_some_and(|r| r.index == 128)
                && settled_checks(owner)
        });
        assert!(
            owner
                .table
                .visible
                .borrow()
                .iter()
                .all(|r| r.checked == Some(false))
        );
        view.invoke_scroll_detail_to(0.0);
        render(window);
        until(owner, view, model, window, || {
            owner
                .table
                .visible
                .borrow()
                .first()
                .is_some_and(|r| r.index == 0)
                && settled_checks(owner)
        });
        assert_eq!(
            owner
                .table
                .visible
                .borrow()
                .iter()
                .take(3)
                .map(|r| r.checked)
                .collect::<Vec<_>>(),
            vec![Some(true); 3]
        );
        table_input(owner, view, 1, 0, false);
        until(owner, view, model, window, || {
            owner.checked.get() == 2 && settled_checks(owner)
        });
        assert_eq!(owner.table.visible.borrow()[1].checked, Some(false));
        assert_eq!(owner.table.live.get(), scope);
        // Cached display revision stays fixed while consumed playback changes.
        let revision = owner.fields.display.borrow().revision;
        let mut snapshot = latest_snapshot(&owner.app);
        snapshot.playing = Some(TrackId::new(1).unwrap());
        snapshot.queues.target = Some(TrackId::new(3).unwrap());
        owner.publish_fields(view, &snapshot);
        assert_eq!(view.get_detail_playing(), 0);
        snapshot.playing = Some(TrackId::new(2).unwrap());
        owner.publish_fields(view, &snapshot);
        assert_eq!(view.get_detail_playing(), 1);
        snapshot.playing = None;
        owner.publish_fields(view, &snapshot);
        assert_eq!(view.get_detail_playing(), -1);
        assert_eq!(owner.fields.display.borrow().revision, revision);
        // Same IDs, changed physical sampling size still issues a fresh demand.
        let old_edge = owner.artwork_edge.get();
        let size = view.window().size();
        view.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
        owner.publish_fields(view, &snapshot);
        let scaled_edge = owner.artwork_edge.get();
        view.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
        view.window().set_size(size);
        assert!(scaled_edge > old_edge);
        assert_eq!(owner.table.live.get(), scope);
        assert_eq!(owner.checked.get(), 2);
        until(owner, view, model, window, || {
            settled_checks(owner) && !view.get_table_header_authority().is_empty()
        });
        view.invoke_field_sort("1".into(), view.get_table_scope(), view.get_table_header_authority());
        until(owner, view, model, window, || {
            owner.table.live.get().is_some()
                && owner.table.live.get() != scope
                && settled_checks(owner)
        });
        view.set_detail_selected(2);
        view.invoke_scroll_detail_to(scroll);
        view.invoke_playlist_back();
        open_first_detail(owner, view, model, window, 270);
        assert_eq!(view.get_detail_sort_column(), -1);
        assert!(!view.get_detail_sort_descending());
        assert_eq!(view.get_detail_selected(), -1);
        assert_eq!(view.get_detail_scroll_y(), 0.0);
        assert_eq!(owner.detail_order.get(), MemberOrder::Stored);
        view.invoke_navigate(0);
        until(owner, view, model, window, || {
            owner.table.live.get().is_some()
                && owner.section.get() == 0
                && matches!(
                    owner.scope_source.borrow().as_ref(),
                    Some(s::Source::Songs(_))
                )
                && view.get_songs_visible()
                && !owner.table.visible.borrow().is_empty()
                && settled_checks(owner)
        });
        table_input(owner, view, 0, 0, false);
        until(owner, view, model, window, || {
            owner.checked.get() == 1 && settled_checks(owner)
        });
        let songs_scope = owner.table.live.get();
        // A later mutation can request a caption refresh for an inactive detail.
        // Its real Summary reply must not replace the active Songs selection.
        owner.detail_refresh.set(true);
        until(owner, view, model, window, || {
            !owner.detail_refresh.get()
                && !owner
                    .pending
                    .borrow()
                    .iter()
                    .any(|p| matches!(p.route, Route::DetailSummary(_, _)))
        });
        assert_eq!(owner.table.live.get(), songs_scope);
        assert_eq!(owner.checked.get(), 1);
        assert_eq!(owner.table.visible.borrow()[0].checked, Some(true));
    });
}

#[test]
fn repaired_root_detail_refreshes_stamp_after_source_revision_and_final_loss() {
    use kouphonic::application::Command;
    let sb = crate::test_support::Sandbox::new("root-source-refresh");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 6).unwrap();
    let scan = db.begin_root(b"survivor", b"S\0").unwrap();
    for n in 3..6 {
        assert!(
            db.touch_seen(
                format!("synthetic-{n}").as_bytes(),
                Some(scan),
                &std::sync::atomic::AtomicBool::new(false)
            )
            .unwrap()
        );
    }
    db.complete_root(scan).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Sources").unwrap())
        .unwrap();
    for id in 1..=6 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_first_detail(owner, view, model, window, 6);
        let first = owner.table.live.get().unwrap();
        for (source_id, expected) in [(1, 3), (scan.id, 0)] {
            let old_request = latest_snapshot(&owner.app).sources.page_request;
            owner
                .app
                .try_command(Command::ListSources { after: 0 })
                .unwrap();
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app)
                    .sources
                    .page
                    .as_ref()
                    .is_some_and(|p| {
                        p.db_generation == latest_snapshot(&owner.app).database_generation
                    })
                    && latest_snapshot(&owner.app).sources.page_request != old_request
                    && !latest_snapshot(&owner.app).sources.pending
            });
            let snapshot = latest_snapshot(&owner.app);
            owner
                .app
                .try_command(Command::RequestSourceRemoval {
                    id: kouphonic::worker::SourceId::new(source_id).unwrap(),
                    page_request: snapshot.sources.page_request,
                })
                .unwrap();
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app).sources.confirmation.is_some()
            });
            let token = latest_snapshot(&owner.app)
                .sources
                .confirmation
                .unwrap()
                .token;
            owner
                .app
                .try_command(Command::ConfirmSourceRemoval { token })
                .unwrap();
            let prior = owner.table.live.get().unwrap();
            until(owner, view, model, window, || {
                owner
                    .table
                    .live
                    .get()
                    .is_some_and(|s| s.library_revision > prior.library_revision)
                    && current_detail_count(owner) == Some(expected)
            });
            let current = owner.table.live.get().unwrap();
            assert_eq!(
                current.library_revision,
                latest_snapshot(&owner.app).database_generation
            );
            assert_eq!(
                current.collection.unwrap(),
                owner.detail.borrow().as_ref().unwrap().stamp
            );
            assert!(view.get_detail_available());
            assert_eq!(view.get_section(), 4);
            if expected == 3 {
                until(owner, view, model, window, || {
                    owner.table.visible.borrow().len() == 3 && settled_checks(owner)
                });
                assert_eq!(
                    owner
                        .table
                        .visible
                        .borrow()
                        .iter()
                        .map(|r| r.track.get())
                        .collect::<Vec<_>>(),
                    vec![4, 5, 6]
                );
            }
        }
        assert_ne!(owner.table.live.get().unwrap().token, first.token);
        assert_eq!(owner.detail_model.row_count(), 0);
    });
}

#[test]
fn repaired_root_failed_open_recovers_delete_navigates_and_refusal_finishes_matching_dialog() {
    let sb = crate::test_support::Sandbox::new("root-refusal-delete");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Delete current").unwrap())
        .unwrap();
    for id in 1..=4 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        open_first_detail(owner, view, model, window, 4);
        let old = owner.table.live.get().unwrap();
        // Force one real backend OpenScope rejection with a stale retained
        // content stamp. Recovery must refresh Summary and regain authority.
        owner.detail.borrow_mut().as_mut().unwrap().stamp.revision += 1;
        owner.scope_spec.borrow_mut().take();
        until(owner, view, model, window, || {
            owner.table.live.get().is_some_and(|s| s.token != old.token)
                && owner.detail.borrow().as_ref().unwrap().stamp == stamp
                && current_detail_count(owner) == Some(4)
                && settled_checks(owner)
        });
        view.invoke_playlist_delete(view.get_detail_token(), view.get_table_scope());
        until(owner, view, model, window, || {
            matches!(owner.dialog.borrow().as_ref(), Some(Dialog::Delete(_)))
        });
        view.invoke_submit_playlist_dialog();
        until(owner, view, model, window, || {
            view.get_section() == 1
                && owner.deletion.borrow().close_ready()
                && view.get_collections_available()
                && view.get_playlist_total() == 0
        });
        assert!(owner.detail.borrow().is_none());
        view.invoke_playlist_create();
        for ch in "Refused".chars() {
            view.window().dispatch_event(WindowEvent::KeyPressed {
                text: ch.to_string().into(),
            });
            view.window().dispatch_event(WindowEvent::KeyReleased {
                text: ch.to_string().into(),
            });
        }
        render(window);
        view.invoke_submit_playlist_dialog();
        assert!(view.get_playlist_dialog_pending());
        let serial = view.get_playlist_dialog_serial();
        owner.not_admitted(Route::Mutation(serial + 1));
        assert!(
            view.get_playlist_dialog_pending(),
            "A different serial cannot complete this editor"
        );
        // The exact mutation is still unsubmitted. Seal ordinary admission;
        // dispatch must return the matching false result, without SQL replay.
        owner.app.begin_collection_close();
        until(owner, view, model, window, || {
            !view.get_playlist_dialog_pending()
        });
        assert!(matches!(
            owner.dialog.borrow().as_ref(),
            Some(Dialog::Create)
        ));
        assert_eq!(view.get_playlist_dialog_draft().as_str(), "Refused");
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    db.close().unwrap();
}

#[test]
fn repaired_root_sql_unavailable_returns_only_original_unacquired_grant() {
    let sb = crate::test_support::Sandbox::new("root-terminal-grant");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        let scope = owner.table.live.get().unwrap();
        owner.start_action(
            Input::Track {
                scope: scope.token,
                track: TrackId::new(1).unwrap(),
            },
            w::actions::Destination::CreatePlaylist(
                CollectionName::new("Never published").unwrap(),
            ),
            PreparedDestination::CreatePlaylist,
            None,
            false,
        );
        assert!(owner.action.borrow().is_some());
        assert!(!owner.app.queue_preparation_cleanup_status().unwrap());
        // Inject the protocol's SQL-unavailable edge before any SQL token is
        // acquired. SQL itself stays alive for genuine root teardown.
        owner.action.borrow_mut().as_mut().unwrap().terminal_wakeup(TerminalWake::SqlUnavailable);
        owner.advance_sql_free_action();
        assert!(
            owner.action.borrow().is_some(),
            "The original grant still awaits its exact acknowledgment"
        );
        until(owner, view, model, window, || {
            owner.action.borrow().is_none()
                && owner.app.queue_preparation_cleanup_status() == Ok(true)
        });
        assert!(
            owner
                .pending
                .borrow()
                .iter()
                .all(|p| !matches!(p.route, Route::Action(_)))
        );
        assert!(
            owner.action.borrow().is_none() && owner.app.queue_preparation_cleanup_status() == Ok(true),
            "An owner-free retained error is not a new live owner"
        );
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    db.close().unwrap();
}

#[test]
fn actual_root_scope_checkbox_create_detail_back_and_owned_close_without_device() {
    let sb = crate::test_support::Sandbox::new("root-collection-ui");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    db.close().unwrap();
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    let model = Rc::new(ContinuousModel::new());
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        until(&owner, &view, &model, &window, || {
            owner.table.live.get().is_some()
                && owner
                    .table
                    .visible
                    .borrow()
                    .first()
                    .is_some_and(|row| row.checked.is_some())
                && owner.table.summary_current.get()
                && !owner.table.actions.borrow().pending()
                && owner.deletion.borrow().startup_ready()
        });
        let row = owner.table.visible.borrow()[0];
        let press = super::super::SongPress {
            valid: true,
            identity: format!("t:{}", row.track.get()).into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            capture: "".into(),
            index: row.index as i32,
            checked: false,
            shift: false,
            action: 0,
        };
        let ticket = view.invoke_table_press_begin(press.clone());
        assert!(!ticket.is_empty());
        let accepted = view.invoke_table_press_consume(ticket, press);
        assert!(accepted.valid);
        view.invoke_table_intent(accepted, 0.0, 0.0);
        until(&owner, &view, &model, &window, || owner.checked.get() == 1);
        assert!(owner.table.cells.row_data(row.index).unwrap().checked);
        view.invoke_navigate(1);
        until(&owner, &view, &model, &window, || {
            owner.section.get() == 1
                && view.get_collections_available()
                && owner.catalog.borrow().page().is_some()
        });
        view.invoke_playlist_create();
        render(&window);
        for ch in ["M", "i", "x"] {
            view.window()
                .dispatch_event(WindowEvent::KeyPressed { text: ch.into() });
            view.window()
                .dispatch_event(WindowEvent::KeyReleased { text: ch.into() });
        }
        render(&window);
        assert_eq!(view.get_playlist_dialog_draft().as_str(), "Mix");
        view.invoke_submit_playlist_dialog();
        until(&owner, &view, &model, &window, || {
            view.get_playlist_rows().row_count() == 1
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready && r.name.as_str() == "Mix")
        });
        let playlist = view.get_playlist_rows().row_data(0).unwrap();
        let revision = view.get_playlist_revision();
        view.invoke_playlist_checked(playlist.token.clone(), true, revision.clone());
        until(&owner, &view, &model, &window, || {
            view.get_playlist_checked_count() == 1
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.checked)
        });
        let revision = view.get_playlist_revision();
        view.invoke_playlist_opened(playlist.token.clone(), revision);
        until(&owner, &view, &model, &window, || {
            view.get_section() == 4 && current_detail_count(&owner) == Some(0)
        });
        assert_eq!(view.get_detail_name().as_str(), "Mix");
        view.invoke_playlist_back();
        until(&owner, &view, &model, &window, || {
            view.get_section() == 1
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready && r.checked)
        });
    }));
    owner.begin_close(&view);
    until(&owner, &view, &model, &window, || owner.close_ready());
    app.request_close();
    until(&owner, &view, &model, &window, || app.is_finished());
    model.clear_pages();
    view.set_rows(ModelRc::default());
    view.set_song_data(ModelRc::default());
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    Rc::try_unwrap(app)
        .ok()
        .expect("Only original Application owner remains")
        .join()
        .unwrap();
    let reopened = crate::database::Database::open(sb.paths.clone()).unwrap();
    if result.is_ok() {
        let catalog = reopened.playlist_catalog(None).unwrap();
        assert_eq!(catalog.rows.len(), 1);
        assert_eq!(catalog.rows[0].name.as_str(), "Mix");
    }
    reopened.close().unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn actual_root_queue_titles_consumed_rank_and_catalog_rejection_preserve_models() {
    let sb = crate::test_support::Sandbox::new("root-queue-display");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 5).unwrap();
    let mut stamp = db
        .create_user_queue(CollectionName::new("Root queue").unwrap())
        .unwrap();
    for id in 1..=5 {
        stamp = db.append_member(stamp, TrackId::new(id).unwrap()).unwrap();
    }
    stamp = db.remove_member(stamp, TrackId::new(2).unwrap()).unwrap();
    db.select_queue(db.collection_state().unwrap(), stamp, None)
        .unwrap();
    db.create_playlist(CollectionName::new("Destination").unwrap())
        .unwrap();
    db.close().unwrap();
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    let model = Rc::new(ContinuousModel::new());
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        until(&owner, &view, &model, &window, || {
            view.get_queue_tracks().row_count() == 4
                && !owner.queue_display.busy()
                && owner.table.live.get().is_some()
        });
        assert!(
            view.get_queue_tracks()
                .row_data(0)
                .unwrap()
                .title
                .starts_with('曲')
        );
        assert_eq!(
            view.get_queue_tracks().row_data(1).unwrap().token.as_str(),
            "q:1:3:2"
        );
        assert_eq!(
            owner.queue_display.capture_member(view.get_queue_tracks().row_data(1).unwrap().token.as_str()),
            Some((stamp, kouphonic::collections::CollectionMember { track: TrackId::new(3).unwrap(), ordinal: 2 }))
        );
        assert!(owner.queue_display.capture_member("t:3").is_none());
        assert!(!view.get_queue_has_current());
        assert!(
            view.get_queue_tracks()
                .row_data(0)
                .unwrap()
                .relative_number
                .is_empty()
        );
        // Inject a consumed-owner presentation at the public snapshot boundary.
        // Prepared target differs deliberately; no playback/device is started.
        let start = Instant::now();
        loop {
            let mut snapshot = latest_snapshot(&app);
            snapshot.queues.current = Some(kouphonic::collections::CollectionMember {
                track: TrackId::new(3).unwrap(),
                ordinal: 2,
            });
            snapshot.queues.target = Some(TrackId::new(5).unwrap());
            owner.present(&view, &snapshot);
            render(&window);
            if !owner.queue_display.busy() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
        let rows = view.get_queue_tracks();
        assert_eq!(rows.row_data(0).unwrap().relative_number.as_str(), "-1");
        assert_eq!(rows.row_data(1).unwrap().relative_number.as_str(), "0");
        assert!(rows.row_data(1).unwrap().current);
        assert_eq!(rows.row_data(3).unwrap().relative_number.as_str(), "2");
        assert!(!rows.row_data(3).unwrap().current);
        let sample = view.get_queue_number_sample();
        assert_eq!(sample.as_str(), "-1\n0\n1\n2");
        let mut metric_snapshot = latest_snapshot(&app);
        metric_snapshot.queues.current = Some(kouphonic::collections::CollectionMember {
            track: TrackId::new(3).unwrap(),
            ordinal: 2,
        });
        metric_snapshot.queues.target = Some(TrackId::new(5).unwrap());
        // A test-only sentinel observes the actual Coordinator setter seam.
        // It is restored before geometry checks; production has no other writer.
        view.set_queue_number_sample("Unchanged publication sentinel".into());
        for _ in 0..100 {
            owner.present(&view, &metric_snapshot);
        }
        assert_eq!(
            view.get_queue_number_sample().as_str(),
            "Unchanged publication sentinel"
        );
        view.set_queue_number_sample(sample.clone());
        let old_font = view.get_song_font_size();
        view.set_song_font_size(14.0);
        render(&window);
        let small_width = view.get_queue_number_width();
        view.set_song_font_size(28.0);
        render(&window);
        assert!(small_width > 0.0);
        assert!(view.get_queue_number_width() > small_width * 1.5);
        owner.present(&view, &metric_snapshot);
        assert_eq!(view.get_queue_number_sample(), sample);
        view.set_song_font_size(old_font);
        metric_snapshot.queues.current = Some(kouphonic::collections::CollectionMember {
            track: TrackId::new(1).unwrap(),
            ordinal: 0,
        });
        owner.present(&view, &metric_snapshot);
        assert_eq!(view.get_queue_number_sample().as_str(), "0\n1\n2\n3");
        metric_snapshot.queues.current = None;
        owner.present(&view, &metric_snapshot);
        assert!(view.get_queue_number_sample().is_empty());
        metric_snapshot.queues.current = Some(kouphonic::collections::CollectionMember {
            track: TrackId::new(3).unwrap(),
            ordinal: 2,
        });
        owner.present(&view, &metric_snapshot);
        assert_eq!(view.get_queue_number_sample(), sample);
        let old_model = view.get_queue_choices();
        let old_revision = view.get_queue_revision();
        let mut invalid = latest_snapshot(&app);
        std::sync::Arc::make_mut(&mut invalid.queues.rows)[0].name = "x".repeat(513).into();
        owner.queue.present(&view, &invalid);
        assert_eq!(view.get_queue_revision(), old_revision);
        assert_eq!(
            view.get_queue_choices().row_data(0).unwrap().name,
            old_model.row_data(0).unwrap().name
        );
        invalid.queues.rows = vec![invalid.queues.rows[0].clone(); 18].into();
        owner.queue.present(&view, &invalid);
        assert_eq!(view.get_queue_revision(), old_revision);
        // Destination publication follows the same borrowed admission contract.
        // Drain the root, then obtain a genuine router projection lease. There
        // is still exactly one collection consumer; this test owns its request.
        until(&owner, &view, &model, &window, || {
            owner.pending.borrow().is_empty() && !owner.queue_display.busy()
        });
        let start = Instant::now();
        let mut request = w::Request::Playlists { after: None };
        loop {
            match app.try_collection_request(Client::QueueDisplay, 1 << 48, request) {
                Ok(()) => break,
                Err((
                    kouphonic::application::CommandAdmission::Busy
                    | kouphonic::application::CommandAdmission::Full,
                    retained,
                )) => request = *retained,
                Err(error) => panic!("Unexpected catalog refusal: {error:?}"),
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
        let completion = loop {
            if let Some(c) = app.take_collection_completion() {
                break c;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        };
        assert_eq!(completion.local_ticket, 1 << 48);
        let Payload::Catalog {
            rows,
            revision,
            next_after,
        } = completion.result.unwrap()
        else {
            panic!()
        };
        let mut row = rows[0].clone();
        let before_catalog = app.collection_page_budget().metrics().used_slots;
        owner.destinations.borrow_mut().reset(None);
        let (id, _) = owner.destinations.borrow_mut().next().unwrap();
        owner
            .destinations
            .borrow_mut()
            .accept(id, revision, next_after, rows, completion.lease)
            .unwrap();
        owner.publish_catalog(&view, true);
        let old_revision = view.get_playlist_revision();
        let old_model = view.get_playlist_destinations();
        row.name = " padded ".into();
        owner.destinations.borrow_mut().reset(None);
        let (id, _) = owner.destinations.borrow_mut().next().unwrap();
        owner
            .destinations
            .borrow_mut()
            .accept(id, 1, None, vec![row], None)
            .unwrap();
        owner.publish_catalog(&view, true);
        assert_eq!(view.get_playlist_revision(), old_revision);
        assert_eq!(
            view.get_playlist_destinations().row_data(0).unwrap().name,
            old_model.row_data(0).unwrap().name
        );
        assert_eq!(
            app.collection_page_budget().metrics().used_slots,
            before_catalog
        );
        view.set_playlist_destinations(ModelRc::default());
        assert_eq!(
            app.collection_page_budget().metrics().used_slots,
            before_catalog
        );
        drop(old_model);
        assert_eq!(
            app.collection_page_budget().metrics().used_slots,
            before_catalog - 1
        );
    }));
    owner.begin_close(&view);
    until(&owner, &view, &model, &window, || owner.close_ready());
    app.request_close();
    until(&owner, &view, &model, &window, || app.is_finished());
    model.clear_pages();
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    Rc::try_unwrap(app)
        .ok()
        .expect("Original app owner")
        .join()
        .unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

impl ReclaimProbe {
    fn one_live_scope() -> Self {
        Self {
            physical_sets: 1,
            peak_sets: 1,
            captures: 0,
            reclaimed_sets: 0,
            cleanup_replies: 0,
            removed_rows: 0,
            max_chunk: 0,
        }
    }
}

use crate::{pcm, playback, settings};
#[path = "support/application_live_output.rs"]
mod retirement_output;

#[test]
fn row_play_reclaims_retired_generations_after_restart_and_during_repeated_switches() {
    use crate::collections::SnapshotDestination;
    use kouphonic::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;

    let sb = crate::test_support::Sandbox::new("row-play-generation-reclaim");
    let music = sb.paths.root().join("generated-music");
    std::fs::create_dir(&music).unwrap();
    for name in ["one.wav", "two.wav"] {
        std::fs::write(
            music.join(name),
            crate::test_support::extensible_wav::pcm16(2, 3),
        )
        .unwrap();
    }
    let first = Application::start_at(sb.paths.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while latest_snapshot(&first).state != ApplicationState::Ready {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    admit(&first, || {
        kouphonic::application::Command::Import(music.clone())
    });
    loop {
        let snapshot = latest_snapshot(&first);
        if snapshot.count == 2 && snapshot.import.finished() && snapshot.import.retired {
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", snapshot.error);
        std::thread::yield_now();
    }
    first.request_close();
    first.join().unwrap();

    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    for index in 0..9 {
        let draft = db
            .begin_membership_snapshot(SnapshotDestination::ReplaceTemporary)
            .unwrap();
        db.stage_membership_chunk(draft, &[TrackId::new(1 + index % 2).unwrap()])
            .unwrap();
        db.seal_membership_snapshot(draft).unwrap();
        db.publish_membership_snapshot(draft).unwrap();
    }
    assert!(matches!(
        db.begin_membership_snapshot(SnapshotDestination::ReplaceTemporary),
        Err(crate::worker::LibraryError::Io(error))
            if error.get_ref().and_then(|cause| cause.downcast_ref::<crate::collections::CollectionError>())
                == Some(&crate::collections::CollectionError::Busy)
    ));
    db.close().unwrap();

    let trace = Arc::new(retirement_output::Trace::default());
    // Keep the short generated tracks playing after their first consumed frames.
    trace.consumption_ceiling.store(16, Ordering::Release);
    let sink = trace.clone();
    composed_root_with_start(
        &sb,
        move |sb| {
            Application::spawn_with_factory(sb.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                retirement_output::Factory {
                                    trace: sink.clone(),
                                    generation,
                                },
                            ),
                            retirement_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap()
        },
        |owner, view, model, window| {
            let mut previous = latest_snapshot(&owner.app).queues.selected;
            for index in (0..2).cycle().take(12) {
                until(owner, view, model, window, || {
                    !view.get_collection_busy()
                        && settled_checks(owner)
                        && owner.table.visible.borrow().iter().any(|row| row.index == index)
                });
                let track = owner
                    .table
                    .visible
                    .borrow()
                    .iter()
                    .find(|row| row.index == index)
                    .unwrap()
                    .track;
                table_input(owner, view, index, 3, false);
                until(owner, view, model, window, || {
                    let snapshot = latest_snapshot(&owner.app);
                    owner.action.borrow().is_none()
                        && owner.interaction_close_ready()
                        && snapshot.queues.selected != previous
                        && snapshot.queues.current.is_some_and(|member| member.track == track)
                        && snapshot
                            .playback
                            .as_ref()
                            .is_some_and(|p| p.state == DeviceState::Playing)
                });
                previous = latest_snapshot(&owner.app).queues.selected;
                assert!(view.get_collection_recovery_notice().is_empty());
                assert!(owner.error_message().is_none(), "{:?}", owner.error_message());
            }
        },
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert!(db.cleanup_collection_chunk().unwrap().removed_generation);
    assert!(!db.cleanup_collection_chunk().unwrap().removed_generation);
    db.close().unwrap();
}

#[test]
fn row_play_busy_admit_retires_original_capture_and_allows_close() {
    use crate::collections::{CollectionError, SnapshotDestination, SnapshotOutcome};

    let sb = crate::test_support::Sandbox::new("row-play-admit-refusal");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            settled_checks(owner)
                && owner.fields.enabled.get()
                && !owner.table.visible.borrow().is_empty()
        });
        let request = |request| {
            use kouphonic::application::CommandAdmission;
            assert!(owner.enqueue(Client::Actions, Route::Mutation(-1), request));
            let pending = take_unsent(owner, |route| matches!(route, Route::Mutation(-1)));
            let local = pending.local;
            let mut request = pending.request.unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match owner.app.try_collection_request(Client::Actions, local, request) {
                    Ok(()) => break,
                    Err((CommandAdmission::Busy | CommandAdmission::Full, original)) => {
                        request = *original;
                    }
                    Err((error, _)) => panic!("Competing draft request refused: {error:?}"),
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            loop {
                if let Some(completion) = owner.app.take_collection_completion() {
                    if completion.client == Client::Actions && completion.local_ticket == local {
                        break completion.result.unwrap();
                    }
                    owner.completion(view, completion);
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        // Keep a different original draft alive through the row's attempted
        // Admit so the SQL worker itself returns the typed Busy.
        let Payload::Draft(draft) =
            request(w::Request::Begin(SnapshotDestination::ReplaceTemporary))
        else {
            panic!("The competing draft was not admitted");
        };
        let busy = CollectionError::Busy.to_string();
        table_input(owner, view, 0, 3, false);
        until(owner, view, model, window, || {
            owner.error_message().as_deref() == Some(busy.as_str())
                && owner.interaction_close_ready()
                && owner.action.borrow().is_none()
                && owner.app.queue_preparation_cleanup_status() == Ok(true)
                && owner.table.actions.borrow().capture_drained()
        });
        assert!(view.get_collection_recovery_notice().is_empty());
        assert!(latest_snapshot(&owner.app).queues.selected.is_none());
        assert!(matches!(
            request(w::Request::RetireDraft(draft)),
            Payload::Outcome(SnapshotOutcome::Retired(None))
        ));
    });
}

#[test]
fn native06_root_repeated_create_add_play_keeps_original_scope_checks_and_capacity() {
    use kouphonic::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;
    let sb = crate::test_support::Sandbox::new("native06-root-cycles");
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    settings::save_settings(
        &sb.paths,
        &settings::Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let mut inputs = Vec::new();
    for id in 1..=3 {
        let path = sb.paths.root().join(format!("retirement-{id:03}.wav"));
        let frames = 48000u32 * 5;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + frames * 4).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48000u32.to_le_bytes());
        bytes.extend(192000u32.to_le_bytes());
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 4).to_le_bytes());
        bytes.resize(44 + frames as usize * 4, 0);
        std::fs::write(&path, bytes).unwrap();
        inputs.push(path);
    }
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    let mut queues = Vec::new();
    composed_root_with_start(
        &sb,
        move |sb| {
            let app = Application::spawn_with_factory(sb.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                retirement_output::Factory {
                                    trace: sink.clone(),
                                    generation,
                                },
                            ),
                            retirement_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while latest_snapshot(&app).state != ApplicationState::Ready {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            for (index, path) in inputs.into_iter().enumerate() {
                admit(&app, || {
                    kouphonic::application::Command::Import(path.clone())
                });
                loop {
                    let snapshot = latest_snapshot(&app);
                    if snapshot.count == index as u64 + 1
                        && snapshot.import.finished()
                        && snapshot.page.is_some()
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "generated import failed: {:?}",
                        snapshot.error
                    );
                    std::thread::yield_now();
                }
            }
            app
        },
        |owner, view, model, window| {
            let original_scope = owner.table.live.get().unwrap();
            owner
                .reclaim_probe
                .set(Some(ReclaimProbe::one_live_scope()));
            table_input(owner, view, 0, 0, false);
            until(owner, view, model, window, || settled_checks(owner));
            table_input(owner, view, 1, 0, false);
            until(owner, view, model, window, || {
                settled_checks(owner) && owner.checked.get() == 2
            });
            let expected_checks: Vec<_> = owner
                .table
                .visible
                .borrow()
                .iter()
                .map(|r| (r.track, r.checked))
                .collect();
            for cycle in 0..3 {
                for leg in 0..3 {
                    until(owner, view, model, window, || {
                        !view.get_collection_busy() && settled_checks(owner)
                    });
                    table_input(
                        owner,
                        view,
                        if leg == 0 { 0 } else { 2 },
                        match leg { 0 => 4, 1 => 1, _ => 3 },
                        false,
                    );
                    if leg != 2 {
                        let session = current_picker(owner, view, model, window);
                        let capture = owner.table.actions.borrow().menu().unwrap();
                        assert_eq!(matches!(capture.kind, s::CaptureKind::Checked), leg == 0);
                        let name = format!("Cycle {cycle}");
                        let kind = crate::ui::DestinationKind::Queue;
                        if leg == 0 {
                            create_picker_destination(view, kind, &name);
                        } else {
                            let row = view.get_picker_queues().iter().find(|r| r.label == name).unwrap();
                            assert!(row.ready && row.enabled);
                            let request = view.invoke_picker_issue_request(session.clone());
                            view.invoke_picker_append(session, kind, row.token, view.get_picker_queue_revision(), request);
                            assert!(view.get_picker_pending());
                        }
                    }
                    until(owner, view, model, window, || owner.action.borrow().is_some());
                    let ticket = owner.action.borrow().as_ref().unwrap().ticket();
                    until(owner, view, model, window, || {
                        owner.interaction_close_ready()
                            && !owner.table.actions.borrow().reclaiming()
                            && !owner.selection.borrow().reclaiming()
                            && latest_snapshot(&owner.app)
                                .queues
                                .acknowledgment
                                .is_some_and(|a| {
                                    a.ticket == ticket && a.outcome == QueueOutcome::Completed
                                })
                    });
                    assert_eq!(owner.table.live.get(), Some(original_scope));
                    assert_eq!(owner.checked.get(), 2);
                    assert_eq!(
                        owner
                            .table
                            .visible
                            .borrow()
                            .iter()
                            .map(|r| (r.track, r.checked))
                            .collect::<Vec<_>>(),
                        expected_checks
                    );
                    println!(
                        "native06 completed cycle={cycle}, leg={leg}, probe={:?}, error={:?}",
                        owner.reclaim_probe.get(),
                        owner.error_message()
                    );
                    assert!(
                        owner.error_message().is_none(),
                        "{:?}",
                        owner.error_message()
                    );
                    let probe = owner.reclaim_probe.get().unwrap();
                    assert_eq!(probe.captures, cycle * 3 + leg + 1);
                    assert_eq!(probe.reclaimed_sets, probe.captures);
                    assert_eq!(probe.physical_sets, 1);
                    let snapshot = latest_snapshot(&owner.app);
                    let queue = snapshot
                        .queues
                        .rows
                        .iter()
                        .find(|r| r.name.as_ref() == format!("Cycle {cycle}"))
                        .unwrap();
                    if leg != 2 {
                        assert_eq!(queue.count, Some(if leg == 0 { 2 } else { 3 }));
                    } else {
                        assert!(
                            snapshot
                                .queues
                                .rows
                                .iter()
                                .any(|r| r.temporary && r.count == Some(1))
                        );
                        until(owner, view, model, window, || {
                            latest_snapshot(&owner.app)
                                .playback
                                .as_ref()
                                .is_some_and(|p| p.state == DeviceState::Playing)
                        });
                        admit(&owner.app, || kouphonic::application::Command::Pause);
                        until(owner, view, model, window, || {
                            latest_snapshot(&owner.app)
                                .playback
                                .as_ref()
                                .is_some_and(|p| p.state == DeviceState::Paused)
                        });
                        let queue_id = match queue.stamp.id {
                            CollectionId::Queue(id) => id,
                            _ => panic!(),
                        };
                        let deadline = Instant::now() + Duration::from_secs(10);
                        loop {
                            match owner.app.try_queue_command(QueueCommand::Select(queue_id)) {
                                Ok(_) => break,
                                Err(
                                    kouphonic::application::CommandAdmission::Busy
                                    | kouphonic::application::CommandAdmission::Full,
                                ) => turn(owner, view, model, window),
                                Err(error) => panic!("queue switch admission: {error:?}"),
                            }
                            assert!(Instant::now() < deadline);
                        }
                        until(owner, view, model, window, || {
                            let snapshot = latest_snapshot(&owner.app);
                            snapshot.queues.selected == Some(queue_id) && !snapshot.queues.busy
                        });
                        queues.push(queue.stamp.id);
                    }
                }
            }
            let probe = owner.reclaim_probe.get().unwrap();
            println!("native06 root nine capture cycles: {probe:?}");
            assert_eq!(probe.captures, 9);
            assert_eq!(probe.reclaimed_sets, 9);
            assert_eq!(probe.peak_sets, 2);
            assert_eq!(probe.removed_rows, 12);
            assert_eq!(probe.max_chunk, 2);
        },
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert!(!trace.sessions.lock().unwrap().is_empty());
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().closed)
    );
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    for id in queues {
        let stamp = db.collection_summary(id).unwrap().stamp;
        let page = db.membership_page(stamp, None).unwrap();
        assert_eq!(
            page.rows.iter().map(|m| m.track.get()).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }
    db.close().unwrap();
}

#[test]
fn native06_root_large_capture_reclaims_in_bounded_turns_without_losing_checks() {
    let sb = crate::test_support::Sandbox::new("native06-root-large-reclaim");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        let original_scope = owner.table.live.get().unwrap();
        owner
            .reclaim_probe
            .set(Some(ReclaimProbe::one_live_scope()));
        let header = super::super::SongPress {
            valid: true,
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            capture: "h:all:0".into(),
            checked: false,
            index: -1,
            action: 10,
            ..Default::default()
        };
        let accepted = view.invoke_table_press_validate(header);
        assert!(accepted.valid);
        view.invoke_table_intent(accepted, 0., 0.);
        until(owner, view, model, window, || {
            settled_checks(owner) && owner.checked.get() == 300
        });
        table_input(owner, view, 0, 4, false);
        current_picker(owner, view, model, window);
        create_picker_destination(view, crate::ui::DestinationKind::Queue, "Large capture");
        until(owner, view, model, window, || {
            owner.interaction_close_ready()
                && !owner.table.actions.borrow().reclaiming()
                && !owner.selection.borrow().reclaiming()
        });
        let probe = owner.reclaim_probe.get().unwrap();
        println!("native06 root large bounded cleanup: {probe:?}");
        assert_eq!(probe.captures, 1);
        assert_eq!(probe.reclaimed_sets, 1);
        assert_eq!(probe.physical_sets, 1);
        assert_eq!(probe.removed_rows, 300);
        assert_eq!(probe.max_chunk, 128);
        assert_eq!(probe.cleanup_replies, 3);
        assert_eq!(owner.table.live.get(), Some(original_scope));
        assert_eq!(owner.checked.get(), 300);
        assert!(
            owner.error_message().is_none(),
            "{:?}",
            owner.error_message()
        );
        assert!(
            latest_snapshot(&owner.app)
                .queues
                .rows
                .iter()
                .any(|r| r.name.as_ref() == "Large capture" && r.count == Some(300))
        );
    });
}

#[test]
fn review_repair_staging_dismissals_reclaim_after_original_ack_with_live_checks() {
    let sb = crate::test_support::Sandbox::new("repair-staging-reclaim-r2");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let playlist = db
        .create_playlist(CollectionName::new("Retained playlist").unwrap())
        .unwrap();
    db.append_member(playlist, TrackId::new(1).unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_collections_available()
                && view
                    .get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready)
        });
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_checked(row.token, true, view.get_playlist_revision());
        until(owner, view, model, window, || {
            !owner.selection.borrow().busy() && owner.selection.borrow().checked_count() == 1
        });
        let scope = owner.selection.borrow().scope().unwrap();
        let original_checks = owner.selection.borrow().page_checks().to_vec();
        for attempt in 0..8 {
            let row = view.get_playlist_rows().row_data(0).unwrap();
            let bulk = attempt % 2 != 0;
            view.invoke_playlist_action(
                PlaylistAction::AddQueue,
                if bulk { view.get_playlist_capture() } else { row.token },
                view.get_playlist_revision(),
                bulk,
            );
            let session = current_picker(owner, view, model, window);
            let capture = owner.staging.borrow().as_ref().unwrap().capture.unwrap();
            assert!(!owner.selection.borrow().reclaiming());
            view.invoke_picker_dismissed(session);
            // Presentation dismissal retains the exact token until SQL replies.
            assert!(
                owner
                    .staging
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.retiring && s.capture == Some(capture))
            );
            assert!(!owner.selection.borrow().reclaiming());
            let mut cleanup_seen = false;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                if owner.selection.borrow().reclaiming() {
                    cleanup_seen = true;
                    assert!(view.get_collection_busy());
                    assert!(!view.get_collections_available());
                }
                if owner.staging.borrow().is_none()
                    && !view.get_collection_busy()
                    && !owner.selection.borrow().reclaiming()
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "staging {attempt}: {:?}",
                    owner.error_message()
                );
                turn(owner, view, model, window);
            }
            assert!(
                cleanup_seen,
                "Each actual retirement must reach bounded cleanup"
            );
            assert!(owner.action.borrow().is_none());
            assert!(
                owner.error_message().is_none(),
                "{:?}",
                owner.error_message()
            );
            assert_eq!(owner.selection.borrow().scope(), Some(scope));
            assert_eq!(owner.selection.borrow().checked_count(), 1);
            assert_eq!(owner.selection.borrow().page_checks(), original_checks);
        }
        assert!(latest_snapshot(&owner.app).queues.rows.is_empty());
        println!(
            "P1: eight alternating row/checked Add Queue dismissals retire and reclaim with original scope/checks"
        );
    });
}

// Deliver through the existing single root consumer, with optional controlled
// delivery faults only after observing the original real read completion.
fn review_repair_deliver_display_read(
    owner: &Coordinator,
    view: &MainWindow,
    local: u64,
    request: w::Request,
    before_delivery: impl FnOnce(),
    mut alter: impl FnMut(&mut CollectionCompletion),
) -> Option<String> {
    assert!(owner.enqueue(Client::QueueDisplay, Route::QueueDisplay(local), request));
    before_delivery();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut actual_refusal = None;
    while !owner.free(Client::QueueDisplay) {
        owner.dispatch();
        while let Some(mut completion) = owner.app.take_collection_completion() {
            if completion.client == Client::QueueDisplay {
                assert!(completion.admission.is_none());
                actual_refusal = completion.result.as_ref().err().map(|e| e.to_string());
                let alteration = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    alter(&mut completion);
                }));
                owner.completion(view, completion);
                if let Err(error) = alteration {
                    std::panic::resume_unwind(error);
                }
                continue;
            }
            owner.completion(view, completion);
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    actual_refusal
}

#[test]
fn review_repair_display_failure_epoch_fences_obsolete_and_preserves_current_errors() {
    let sb = crate::test_support::Sandbox::new("repair-display-errors-r2");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let old = db
        .create_user_queue(CollectionName::new("Epoch queue").unwrap())
        .unwrap();
    let current = db.append_member(old, TrackId::new(1).unwrap()).unwrap();
    assert_ne!(old, current);
    db.close().unwrap();
    composed_root(&sb, |owner, view, _model, _window| {
        let original_scope = owner.table.live.get();
        assert!(owner.error_message().is_none());
        let original_notice = view.get_playlist_notice();
        owner.queue_display.bind(Some(old), None);
        let (local, request) = owner.queue_display.next().unwrap();
        let refusal = review_repair_deliver_display_read(
            owner,
            view,
            local,
            request,
            || owner.queue_display.bind(Some(current), None),
            |_| {},
        )
        .unwrap();
        assert!(refusal.contains("Collection input changed"));
        assert!(owner.queue_display.error().is_none());
        assert!(owner.error_message().is_none());
        assert!(view.get_error_message().is_empty());
        assert_eq!(view.get_playlist_notice(), original_notice);
        let (next, current_request) = owner.queue_display.next().unwrap();
        assert!(matches!(current_request,w::Request::Count(stamp) if stamp==current));
        assert!(!owner.queue_display.failed(next + 100, "Unrelated failure"));
        assert!(
            owner.queue_display.next().is_none(),
            "Wrong local ID cannot consume current request"
        );
        owner.queue_display.not_admitted(next);
        // The same genuine SQL Stale refusal is visible when its epoch is current.
        owner.queue_display.bind(Some(old), None);
        let (local, request) = owner.queue_display.next().unwrap();
        let current_refusal =
            review_repair_deliver_display_read(owner, view, local, request, || {}, |_| {}).unwrap();
        assert_eq!(current_refusal, refusal);
        assert_eq!(
            owner.queue_display.error().as_deref(),
            Some(refusal.as_str())
        );
        assert_eq!(owner.error_message().as_deref(), Some(refusal.as_str()));
        assert_eq!(view.get_error_message().as_str(), refusal);
        // A controlled current delivery failure remains visible. SQL itself is
        // healthy; its real completed count-start read is observed before injection.
        owner.queue_display.bind(Some(current), None);
        let (local, request) = owner.queue_display.next().unwrap();
        let io_error = "App-local storage failed: injected current I/O delivery failure";
        assert!(
            review_repair_deliver_display_read(
                owner,
                view,
                local,
                request,
                || {},
                |completion| {
                    assert!(matches!(completion.result, Ok(Payload::OptionalNumber(_))));
                    completion.result = Err(io_error.into());
                }
            )
            .is_none()
        );
        assert_eq!(owner.queue_display.error().as_deref(), Some(io_error));
        assert_eq!(owner.error_message().as_deref(), Some(io_error));
        assert_eq!(view.get_error_message().as_str(), io_error);
        // Current protocol failures are also preserved, independent of strings.
        owner.queue_display.bind(None, None);
        owner.queue_display.bind(Some(current), None);
        let (local, request) = owner.queue_display.next().unwrap();
        review_repair_deliver_display_read(
            owner,
            view,
            local,
            request,
            || {},
            |completion| {
                assert!(matches!(completion.result, Ok(Payload::OptionalNumber(_))));
                completion.result = Ok(Payload::Done);
            },
        );
        assert_eq!(
            owner.queue_display.error().as_deref(),
            Some("Unexpected queue display response")
        );
        assert_eq!(
            owner.error_message().as_deref(),
            Some("Unexpected queue display response")
        );
        assert_eq!(
            view.get_error_message().as_str(),
            "Unexpected queue display response"
        );
        assert_eq!(owner.table.live.get(), original_scope);
        println!(
            "P2: actual obsolete/current Stale controls, unrelated local ID, current I/O-delivery and protocol controls pass"
        );
    });
}

#[path = "user_feedback_catalog.rs"]
mod feedback_catalog;
#[path = "collection_ui_improvement.rs"]
mod improvement;

#[path = "catalog_projection_improvement.rs"]
mod catalog_projection;

#[path = "collection_continuation.rs"]
mod continuation;

#[test]
fn composed_four_slots_evict_both_hidden_leases_before_competing_admission() {
    let sb = crate::test_support::Sandbox::new("composition-four-slot-eviction");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Generated retained page").unwrap())
        .unwrap();
    stamp = db.append_member(stamp, TrackId::new(1).unwrap()).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            owner.catalog.borrow().page().is_some()
                && !owner.selection.borrow().busy()
                && owner.pending.borrow().is_empty()
        });
        let retained_model = view.get_playlist_rows();
        view.set_playlist_rows(ModelRc::default());
        owner.catalog.borrow_mut().suspend_retained_projection();
        owner.queue_display.resume_projection(Some(stamp), None);
        for _ in 0..12 {
            let Some((local, request)) = owner.queue_display.next() else {
                break;
            };
            assert!(owner.enqueue(Client::QueueDisplay, Route::QueueDisplay(local), request));
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.free(Client::QueueDisplay) {
                owner.dispatch();
                if let Some(completion) = owner.app.take_collection_completion() {
                    owner.completion(view, completion);
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
        assert_eq!(owner.queue_display.row_count(), 1);
        owner.queue_display.suspend_projection();
        let budget = owner.app.collection_page_budget();
        assert_eq!(
            budget.metrics().used_slots,
            2,
            "one original charged page per hidden owner"
        );
        owner
            .app
            .try_collection_request(
                Client::Catalog,
                1_000_000,
                w::Request::Playlists { after: None },
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let completion = loop {
            if let Some(completion) = owner.app.take_collection_completion() {
                break completion;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert!(matches!(completion.result, Ok(Payload::Catalog { .. })));
        let held = budget.reserve().unwrap();
        assert_eq!(budget.metrics().used_slots, 4);
        assert!(budget.reserve().is_err());
        owner.prepare_song_hydration();
        assert_eq!(
            budget.metrics().used_slots,
            3,
            "original Slint model clone remains charged after hidden-owner eviction"
        );
        assert!(owner.catalog.borrow().page().is_none());
        render(window); // retire the actual old delegate/model bindings
        assert_eq!(
            budget.metrics().used_slots,
            3,
            "explicit external model owner still holds its lease"
        );
        drop(retained_model);
        assert_eq!(
            budget.metrics().used_slots,
            2,
            "hidden leases released; original completion still charged"
        );
        let admitted = budget.reserve().unwrap();
        assert_eq!(budget.metrics().used_slots, 3);
        drop(admitted);
        drop(held);
        drop(completion);
        assert_eq!(budget.metrics().used_slots, 0);
        assert_eq!(owner.queue_display.row_count(), 0);
        assert!(owner.catalog.borrow().page().is_none());
    });
}

#[test]
fn composed_header_selects_offscreen_songs_and_overview_with_truthful_full_summaries() {
    let sb = crate::test_support::Sandbox::new("composition-full-table-header");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 129).unwrap();
    for n in 0..129 {
        db.create_playlist(CollectionName::new(&format!("Generated{n}")).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            view.get_table_selection_ready()
        });
        let header = super::super::SongPress {
            valid: true,
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            capture: format!("h:all:{}", u8::from(view.get_table_selection_partial())).into(),
            checked: view.get_table_all_checked(),
            index: -1,
            action: 10,
            ..Default::default()
        };
        let accepted = view.invoke_table_press_validate(header.clone());
        assert!(accepted.valid && !accepted.checked);
        view.invoke_table_intent(accepted, 0., 0.);
        until(owner, view, model, window, || {
            view.get_table_selection_ready() && view.get_table_all_checked()
                && owner.checked.get() == 129 && settled_checks(owner)
        });
        assert_eq!(owner.checked.get(), 129);
        assert!(!view.get_table_selection_partial());
        assert!(
            !view.invoke_table_press_validate(header).valid,
            "old header cannot revive"
        );
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        assert_eq!(view.get_playlist_rows().row_count(), 128);
        let revision = view.get_playlist_revision();
        view.invoke_playlist_all(true, revision);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready() && view.get_playlist_page_checked()
                && !view.get_playlist_selection_pending()
                && owner.selection.borrow().checked_count() == 129
        });
        assert_eq!(
            owner.selection.borrow().checked_count(),
            129,
            "offscreen playlist included"
        );
        assert_eq!(view.get_playlist_checked_count(), 129);
        assert!(!view.get_playlist_page_partial());
        view.invoke_playlist_all(false, view.get_playlist_revision());
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready() && owner.selection.borrow().checked_count() == 0
        });
        assert!(!view.get_playlist_page_checked());
    });
}

#[test]
fn composed_native_play_catalog_failed_import_keeps_strict_footer_current() {
    use kouphonic::application::{Command, CommandAdmission, QueueCommand};
    use kouphonic::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;
    let sb = crate::test_support::Sandbox::new("native-play-catalog-root");
    // Match the existing generated-root host's neutral processing setup. This
    // case verifies queue/footer currency, not synthetic endpoint DSP capture.
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    settings::save_settings(
        &sb.paths,
        &settings::Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let mut inputs = Vec::new();
    for id in 1..=2 {
        let path = sb.paths.root().join(format!("catalog-{id}.wav"));
        let frames = 48000u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + frames * 4).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48000u32.to_le_bytes());
        bytes.extend(192000u32.to_le_bytes());
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 4).to_le_bytes());
        bytes.resize(44 + frames as usize * 4, 0);
        std::fs::write(&path, bytes).unwrap();
        inputs.push(path);
    }
    let rejected = sb.paths.root().join("rejected-generated-import");
    std::fs::create_dir(&rejected).unwrap();
    for name in ["invalid-a.flac", "invalid-b.flac"] {
        std::fs::write(rejected.join(name), b"Deliberately invalid generated media").unwrap();
    }
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    composed_root_with_start(
        &sb,
        move |sb| {
            let app = Application::spawn_with_factory(sb.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                retirement_output::Factory {
                                    trace: sink.clone(),
                                    generation,
                                },
                            ),
                            retirement_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while latest_snapshot(&app).state != ApplicationState::Ready {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            for (i, path) in inputs.into_iter().enumerate() {
                admit(&app, || Command::Import(path.clone()));
                loop {
                    let s = latest_snapshot(&app);
                    if s.count == i as u64 + 1
                        && s.import.finished()
                        && s.import.retired
                        && s.page.is_some()
                    {
                        break;
                    }
                    assert!(Instant::now() < deadline, "valid generated import: {s:?}");
                    std::thread::yield_now();
                }
            }
            app
        },
        |owner, view, model, window| {
            // Use the real production footer projection, as lifecycle does after
            // the coordinator turn. Do not assign can-play or use visible rows.
            let footer = |s: &ApplicationSnapshot| {
                super::super::library_intent::update_play_availability(view, s, false);
                view.set_transport_blocked(
                    s.sources.removing
                        || s.playback.as_ref().is_some_and(|p| {
                            matches!(
                                p.state,
                                DeviceState::StoppingIO
                                    | DeviceState::Closing
                                    | DeviceState::Closed
                            )
                        }),
                );
                render(window);
                view.get_dock_play_enabled()
            };
            macro_rules! queue {
                ($command:expr) => {{
                    let deadline = Instant::now() + Duration::from_secs(20);
                    let ticket = loop {
                        match owner.app.try_queue_command($command) {
                            Ok(ticket) => break ticket,
                            Err(CommandAdmission::Busy | CommandAdmission::Full) => {
                                turn(owner, view, model, window)
                            }
                            Err(error) => panic!("queue admission: {error:?}"),
                        }
                        assert!(Instant::now() < deadline);
                    };
                    until(owner, view, model, window, || {
                        let s = latest_snapshot(&owner.app);
                        if let Some(ack) = s.queues.acknowledgment.filter(|a| a.ticket == ticket) {
                            assert_eq!(
                                ack.outcome,
                                QueueOutcome::Completed,
                                "state={:?}, error={:?}, queues={:?}, playback={:?}",
                                s.state,
                                s.error,
                                s.queues,
                                s.playback
                            );
                        }
                        !s.queues.busy
                            && s.queues.acknowledgment.is_some_and(|a| {
                                a.ticket == ticket && a.outcome == QueueOutcome::Completed
                            })
                    });
                }};
            }
            let stamp = |name: &str| {
                latest_snapshot(&owner.app)
                    .queues
                    .rows
                    .iter()
                    .find(|r| r.name.as_ref() == name)
                    .unwrap()
                    .stamp
            };
            let queue_id = |stamp: CollectionStamp| match stamp.id {
                CollectionId::Queue(id) => id,
                _ => panic!("expected queue"),
            };
            let ready = |id, count| {
                let s = latest_snapshot(&owner.app);
                s.queues.selected == Some(id)
                    && !s.queues.busy
                    && s.queues.rows.iter().any(|r| {
                        r.stamp.id == CollectionId::Queue(id)
                            && r.stamp.library_revision == s.database_generation
                            && r.count == Some(count)
                    })
            };
            assert!(latest_snapshot(&owner.app).selected.is_none());
            assert!(!footer(&latest_snapshot(&owner.app)));
            for name in ["First live", "Second live", "Empty live"] {
                queue!(QueueCommand::Create(CollectionName::new(name).unwrap()));
                until(owner, view, model, window, || {
                    latest_snapshot(&owner.app)
                        .queues
                        .rows
                        .iter()
                        .any(|r| r.name.as_ref() == name)
                });
            }
            for (name, track) in [("First live", 1), ("First live", 2), ("Second live", 2)] {
                let before = stamp(name);
                queue!(QueueCommand::Append {
                    stamp: before,
                    track: TrackId::new(track).unwrap()
                });
                until(owner, view, model, window, || {
                    stamp(name).revision > before.revision
                });
            }
            let first = queue_id(stamp("First live"));
            let second = queue_id(stamp("Second live"));
            let empty = queue_id(stamp("Empty live"));
            queue!(QueueCommand::Select(first));
            until(owner, view, model, window, || ready(first, 2));
            let original = latest_snapshot(&owner.app);
            assert!(original.selected.is_none());
            assert!(footer(&original));
            for unavailable in [0, 1, 2] {
                let mut refused = original.clone();
                match unavailable {
                    0 => refused.state = ApplicationState::Starting,
                    1 => refused.queues.busy = true,
                    _ => refused.sources.removing = true,
                }
                assert!(!footer(&refused));
            }
            assert!(footer(&original));
            // Unknown/obsolete owner witnesses cannot borrow rich-row authority.
            for stale in [false, true] {
                let mut refused = original.clone();
                let row = std::sync::Arc::make_mut(&mut refused.queues.rows)
                    .iter_mut()
                    .find(|r| r.stamp.id == CollectionId::Queue(first))
                    .unwrap();
                if stale {
                    row.stamp.library_revision -= 1;
                } else {
                    row.count = None;
                }
                assert!(!footer(&refused));
            }
            assert!(footer(&original));
            view.invoke_navigate(1);
            until(owner, view, model, window, || {
                view.get_section() == 1 && owner.queue_display.row_count() != 0
            });
            let old_request = original.import.request_id;
            admit(&owner.app, || Command::Import(rejected.clone()));
            until(owner, view, model, window, || {
                let s = latest_snapshot(&owner.app);
                s.import.request_id > old_request && s.import.finished() && s.import.retired
            });
            let failed = latest_snapshot(&owner.app);
            assert_eq!(
                (
                    failed.import.discovered,
                    failed.import.committed,
                    failed.import.errors
                ),
                (2, 0, 2)
            );
            assert_eq!(
                failed.import.status,
                crate::import::ImportStatus::Incomplete
            );
            assert!(!failed.import.completion_fence);
            assert!(failed.database_generation > original.database_generation);
            until(owner, view, model, window, || ready(first, 2));
            assert_eq!(
                owner.queue_display.row_count(),
                0,
                "hidden projection supplies no visible-row witness"
            );
            assert!(footer(&latest_snapshot(&owner.app)));
            for (id, count) in [(first, 2), (second, 1), (empty, 0), (first, 2)] {
                queue!(QueueCommand::Select(id));
                until(owner, view, model, window, || ready(id, count));
                assert_eq!(footer(&latest_snapshot(&owner.app)), count > 0);
            }
            view.invoke_navigate(0);
            until(owner, view, model, window, || {
                owner.queue_display.row_count() == 2
                    && owner
                        .queue_display
                        .row_data(0)
                        .is_some_and(|r| !r.token.is_empty())
            });
            let current = latest_snapshot(&owner.app);
            assert!(
                current.selected.is_none(),
                "footer recovery does not need a Songs highlight"
            );
            assert!(footer(&current));
            assert!(
                !current
                    .playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Playing)
            );
        },
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().starts == 0)
    );
}

#[test]
fn composed_import_recovery_deferred_root_and_same_bytes_admit_after_retirement() {
    use kouphonic::application::{Command, CommandAdmission, QueueCommand};
    use kouphonic::import::{ImportIssue, ImportProgress, ImportStatus};
    use kouphonic::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;
    let sb = crate::test_support::Sandbox::new("import-d0-owned-retirement");
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    settings::save_settings(
        &sb.paths,
        &settings::Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let mut paths = Vec::new();
    for label in ["A", "B"] {
        let path = sb.paths.root().join(format!("generated-d0-{label}.wav"));
        let frames = 48000u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(48000u32.to_le_bytes());
        bytes.extend(192000u32.to_le_bytes());
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 4).to_le_bytes());
        bytes.resize(44 + frames as usize * 4, 0);
        let title = format!("D0 generated {label}");
        let mut info = b"INFOINAM".to_vec();
        let size = title.len() + 1;
        info.extend((size as u32).to_le_bytes());
        info.extend(title.as_bytes());
        info.push(0);
        if !size.is_multiple_of(2) {
            info.push(0);
        }
        bytes.extend(b"LIST");
        bytes.extend((info.len() as u32).to_le_bytes());
        bytes.extend(info);
        let riff_size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        // Optional one-shot packet capture: ordinary unit runs need no env/path.
        if let Some(out) = std::env::var_os("KOUPHONIC_D0_EVIDENCE_ROOT") {
            use std::io::Write;
            let out = std::fs::canonicalize(out).unwrap();
            let allowed = std::fs::canonicalize(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("dev/artifacts/ui-repair-20261026-r2/integration/import-d0-r1"),
            )
            .unwrap();
            assert!(out.starts_with(&allowed) && out != allowed);
            let mut copy = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(out.join(format!("fixture-{label}.wav")))
                .unwrap();
            copy.write_all(&bytes).unwrap();
        }
        paths.push(path);
    }
    let a = paths[0].clone();
    let b = paths[1].clone();
    let original_b = std::fs::read(&b).unwrap();
    let observation_b = crate::import_source::identify(&b).unwrap();
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    let startup_a = a.clone();
    composed_root_with_start(
        &sb,
        move |sb| {
            let app = Application::spawn_with_factory(sb.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(
                                retirement_output::Factory {
                                    trace: sink.clone(),
                                    generation,
                                },
                            ),
                            retirement_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            while latest_snapshot(&app).state != ApplicationState::Ready {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            admit(&app, || Command::Import(startup_a.clone()));
            loop {
                let s = latest_snapshot(&app);
                if s.import.finished() && s.import.retired && s.count == 1 && s.page.is_some() {
                    assert_eq!(
                        (s.import.status, s.import.committed, s.import.errors),
                        (ImportStatus::Completed, 1, 0)
                    );
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "D0 initial import did not complete"
                );
                std::thread::yield_now();
            }
            app
        },
        |owner, view, model, window| {
            let emit = |phase: &str, p: ImportProgress| {
                println!(
                    "D0 phase={phase} request={} status={:?} discovered={} parsed={} unchanged={} committed={} errors={} issue={:?} retired={} fence={}",
                    p.request_id,
                    p.status,
                    p.discovered,
                    p.parsed,
                    p.unchanged,
                    p.committed,
                    p.errors,
                    p.last_issue,
                    p.retired,
                    p.completion_fence
                );
            };
            let import = |path: &std::path::Path| {
                let old = latest_snapshot(&owner.app).import.request_id;
                admit(&owner.app, || Command::Import(path.to_owned()));
                until(owner, view, model, window, || {
                    let p = latest_snapshot(&owner.app).import;
                    p.request_id > old && p.finished() && p.retired
                });
                latest_snapshot(&owner.app).import
            };
            macro_rules! queue {
                ($command:expr) => {{
                    let deadline = Instant::now() + Duration::from_secs(20);
                    let ticket = loop {
                        match owner.app.try_queue_command($command) {
                            Ok(ticket) => break ticket,
                            Err(CommandAdmission::Busy | CommandAdmission::Full) => {
                                turn(owner, view, model, window)
                            }
                            Err(error) => panic!("D0 queue admission: {error:?}"),
                        }
                        assert!(Instant::now() < deadline);
                    };
                    until(owner, view, model, window, || {
                        let s = latest_snapshot(&owner.app);
                        if let Some(ack) = s.queues.acknowledgment.filter(|a| a.ticket == ticket) {
                            assert_eq!(
                                ack.outcome,
                                QueueOutcome::Completed,
                                "D0 command failed: {:?}",
                                s.error
                            );
                        }
                        !s.queues.busy
                            && s.queues.acknowledgment.is_some_and(|a| a.ticket == ticket)
                    });
                }};
            }
            queue!(QueueCommand::Create(
                CollectionName::new("D0 empty").unwrap()
            ));
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app)
                    .queues
                    .rows
                    .iter()
                    .any(|r| r.name.as_ref() == "D0 empty")
            });
            let empty = latest_snapshot(&owner.app)
                .queues
                .rows
                .iter()
                .find_map(|r| match r.stamp.id {
                    CollectionId::Queue(id) if r.name.as_ref() == "D0 empty" => Some(id),
                    _ => None,
                })
                .unwrap();
            // The release guard unwinds inside this closure before the existing
            // composed-root helper begins original-owner teardown on failure.
            let _release = retirement_output::Release(trace.clone());
            trace.hold.store(true, Ordering::Release);
            queue!(QueueCommand::PlayRow(TrackId::new(1).unwrap()));
            until(owner, view, model, window, || {
                latest_snapshot(&owner.app)
                    .playback
                    .as_ref()
                    .is_some_and(|p| {
                        p.state == DeviceState::Playing && p.played_position_frames >= 16
                    })
            });
            admit(&owner.app, || Command::Pause);
            until(owner, view, model, window, || {
                trace.entered.load(Ordering::Acquire)
            });
            assert_eq!(trace.active.load(Ordering::Acquire), 1);
            assert!(!trace.release.load(Ordering::Acquire));
            let cached = import(&a);
            emit("A_cached_while_retirement_held", cached);
            assert_eq!(
                (
                    cached.status,
                    cached.discovered,
                    cached.unchanged,
                    cached.committed,
                    cached.errors
                ),
                (ImportStatus::Completed, 1, 1, 0, 0)
            );
            assert!(!trace.release.load(Ordering::Acquire));
            use crate::metadata::technical::ProbeStopReason;
            let previous = latest_snapshot(&owner.app).import.request_id;
            admit(&owner.app, || Command::Import(b.clone()));
            until(owner, view, model, window, || {
                let p = latest_snapshot(&owner.app).import;
                p.request_id > previous && p.status == ImportStatus::WaitingForPlayback
            });
            let waiting = latest_snapshot(&owner.app).import;
            let mut labels = super::super::LabelProjection::default();
            let publish = |labels: &mut super::super::LabelProjection| {
                super::super::present_stable_labels(view, &latest_snapshot(&owner.app), labels);
            };
            publish(&mut labels);
            assert!(view.get_import_active());
            assert!(
                view.get_import_label()
                    .contains("Import waiting for decoder availability")
            );
            emit("B_waiting_same_original_request", waiting);
            // Pending Work has no provider/native operation. The responsive
            // active hook may acknowledge its expiry while the original output
            // is still held; no intermediate phase is guaranteed one UI poll.
            until(owner, view, model, window, || {
                let p = latest_snapshot(&owner.app).import;
                p.request_id == waiting.request_id && p.finished() && p.retired
            });
            assert!(!trace.release.load(Ordering::Acquire));
            assert_eq!(trace.active.load(Ordering::Acquire), 1);
            assert!(!trace.sessions.lock().unwrap()[0].lock().unwrap().closed);
            let busy = latest_snapshot(&owner.app).import;
            emit("B_deferred_after_original_request_retired", busy);
            publish(&mut labels);
            assert!(!view.get_import_active());
            assert!(view.get_import_label().contains(
                "Import deferred: decoder availability wait expired. Committed files were kept."
            ));
            assert_eq!(
                (
                    busy.status,
                    busy.discovered,
                    busy.parsed,
                    busy.unchanged,
                    busy.committed,
                    busy.errors,
                    busy.last_issue
                ),
                (ImportStatus::Deferred, 1, 0, 0, 0, 0, ImportIssue::None)
            );
            assert!(!busy.completion_fence);
            assert!(busy.retired && trace.entered.load(Ordering::Acquire));
            assert_eq!(busy.probe_stop_reason, ProbeStopReason::AvailabilityExpired);
            assert_eq!(std::fs::read(&b).unwrap(), original_b);
            assert_eq!(crate::import_source::identify(&b).unwrap(), observation_b);
            trace.release.store(true, Ordering::Release);
            until(owner, view, model, window, || {
                trace.sessions.lock().unwrap()[0].lock().unwrap().closed
            });
            queue!(QueueCommand::Select(empty));
            until(owner, view, model, window, || {
                let s = latest_snapshot(&owner.app);
                s.queues.selected == Some(empty)
                    && !s.queues.busy
                    && trace.active.load(Ordering::Acquire) == 0
                    && trace
                        .sessions
                        .lock()
                        .unwrap()
                        .iter()
                        .all(|v| v.lock().unwrap().closed)
            });
            let admitted = import(&b);
            emit("B_identical_after_original_retirement", admitted);
            assert_eq!(
                (
                    admitted.status,
                    admitted.discovered,
                    admitted.parsed,
                    admitted.unchanged,
                    admitted.committed,
                    admitted.errors,
                    admitted.last_issue
                ),
                (ImportStatus::Completed, 1, 1, 0, 1, 0, ImportIssue::None)
            );
            assert!(admitted.completion_fence && admitted.retired);
            assert_eq!(std::fs::read(&b).unwrap(), original_b);
            assert_eq!(crate::import_source::identify(&b).unwrap(), observation_b);
            until(owner, view, model, window, || {
                if owner.fields.enabled.get() {
                    owner.fields.display.borrow().count == Some(2)
                } else {
                    latest_snapshot(&owner.app).count == 2
                }
            });
        },
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().closed)
    );
}

fn controlled_header_pointer(view: &MainWindow, rect: super::super::CardRect, down: bool) {
    use slint::platform::PointerEventButton;
    assert!(rect.width > 0. && rect.height > 0.);
    let position = slint::LogicalPosition::new(rect.x + rect.width / 2., rect.y + rect.height / 2.);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        }
    } else {
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        }
    });
}
fn controlled_header_click(view: &MainWindow, rect: super::super::CardRect) {
    controlled_header_pointer(view, rect.clone(), true);
    controlled_header_pointer(view, rect, false);
}
fn controlled_header_accent(view: &MainWindow) -> (u8, u8, u8) {
    let color = view.global::<crate::ui::UiColors>().get_accent();
    (color.red(), color.green(), color.blue())
}

fn controlled_header_pixel(view: &MainWindow, rect: super::super::CardRect) -> (u8, u8, u8) {
    slint::platform::update_timers_and_animations();
    let image = view.window().take_snapshot().unwrap();
    // Inside the actual face, away from glyph/border/focus and rounded corners.
    let x = (rect.x + rect.width * 0.30).round() as usize;
    let y = (rect.y + rect.height * 0.30).round() as usize;
    assert!(x < image.width() as usize && y < image.height() as usize);
    let p = image.as_slice()[y * image.width() as usize + x];
    (p.r, p.g, p.b)
}
fn composed_controlled_catalog_case(total: u64) {
    let sb = crate::test_support::Sandbox::new("controlled-catalog-header");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    for i in 0..total {
        db.create_playlist(CollectionName::new(&format!("Controlled {i:03}")).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.window().set_size(slint::LogicalSize::new(950., 550.));
        view.set_song_font_size(40.);
        view.set_shown_scene(view.get_target_scene());
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        let unit = view.get_playlist_header_check_rect().height;
        if view.get_playlist_body_height() < unit {
            // Large labels can consume the whole short viewport, including
            // with one page. Leave room to hit a row while others are offscreen.
            println!(
                "CONTROLLED original paged body={} row-unit={unit}",
                view.get_playlist_body_height()
            );
            view.window().set_size(slint::LogicalSize::new(950., 850.));
            view.set_shown_scene(view.get_target_scene());
            until(owner, view, model, window, || {
                view.get_playlist_body_height() >= unit && view.get_playlist_selection_ready()
            });
            println!(
                "CONTROLLED visible paged body={} row-unit={unit}",
                view.get_playlist_body_height()
            );
        }
        let header = view.get_playlist_header_check_rect();
        let first = view.get_playlist_first_check_rect();
        assert!(
            first.height * total as f32 > view.get_playlist_body_height(),
            "scope must include offscreen rows"
        );
        assert_eq!(
            view.get_playlist_rows().row_count(),
            total.min(128) as usize
        );
        assert_eq!(view.get_playlist_total(), total as i32);
        assert_eq!(view.get_playlist_checked_count(), 0);
        assert!(!view.get_playlist_page_checked() && !view.get_playlist_page_partial());
        let empty = controlled_header_pixel(view, header.clone());
        let accent = controlled_header_accent(view);
        assert_ne!(empty, accent);
        let scroll = view.get_playlist_scroll_y();
        let settle = |checked: u64| {
            until(owner, view, model, window, || {
                view.get_playlist_selection_ready()
                    && !view.get_playlist_selection_pending()
                    && owner.selection.borrow().checked_count() == checked
            });
            assert_eq!(view.get_playlist_checked_count(), checked as i32);
            assert_eq!(view.get_playlist_page_checked(), checked == total);
            assert_eq!(
                view.get_playlist_page_partial(),
                checked > 0 && checked < total
            );
            assert_eq!(view.get_playlist_scroll_y(), scroll);
        };
        // Real header input -> C -> S Begin/Continue/Retire -> point/readback.
        // These next-input receipts detect the old true,true,false defect.
        let mut operation = 0;
        for desired in [true, false, true] {
            controlled_header_click(view, view.get_playlist_header_check_rect());
            settle(if desired { total } else { 0 });
            let receipt = owner.selection.borrow().all_progress().unwrap();
            assert!(receipt.operation > operation);
            operation = receipt.operation;
            assert_eq!(receipt.checked, desired);
            assert_eq!(receipt.total, Some(total));
            assert_eq!(receipt.checked_count, if desired { total } else { 0 });
            let pixel = controlled_header_pixel(view, view.get_playlist_header_check_rect());
            assert_eq!(pixel, if desired { accent } else { empty });
            assert!(
                view.get_playlist_rows()
                    .iter()
                    .all(|r| r.ready && r.checked == desired)
            );
            println!(
                "CONTROLLED catalog={total} desired={desired} count={} operation={} pixel={pixel:?}",
                receipt.checked_count, receipt.operation
            );
        }
        // Both row and header remain owner controlled on an unchanged page.
        controlled_header_click(view, view.get_playlist_first_check_rect());
        settle(total - 1);
        assert!(!view.get_playlist_rows().row_data(0).unwrap().checked);
        assert_ne!(
            controlled_header_pixel(view, view.get_playlist_first_check_rect()),
            accent
        );
        controlled_header_click(view, view.get_playlist_first_check_rect());
        settle(total);
        assert!(view.get_playlist_rows().row_data(0).unwrap().checked);
        assert_eq!(
            controlled_header_pixel(view, view.get_playlist_first_check_rect()),
            accent
        );
        // Publish a genuine stamped point edit while the old header press is
        // held; changing pointer target would cancel it for an unrelated reason.
        let held = view.get_playlist_header_check_rect();
        controlled_header_pointer(view, held.clone(), true);
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_checked(row.token, false, view.get_playlist_revision());
        settle(total - 1);
        controlled_header_pointer(view, held, false);
        assert!(!owner.selection.borrow().all_pending());
        for _ in 0..8 {
            turn(owner, view, model, window);
        }
        assert_eq!(owner.selection.borrow().checked_count(), total - 1);
        assert!(owner.selection.borrow().all_progress().is_none());
        controlled_header_click(view, view.get_playlist_header_check_rect());
        settle(total);
        assert!(owner.selection.borrow().all_progress().unwrap().checked);
        assert_eq!(
            controlled_header_pixel(view, view.get_playlist_header_check_rect()),
            accent
        );
        controlled_header_click(view, view.get_playlist_header_check_rect());
        settle(0);
        assert!(!owner.selection.borrow().all_progress().unwrap().checked);
        assert_eq!(
            controlled_header_pixel(view, view.get_playlist_header_check_rect()),
            empty
        );
    });
}
#[test]
fn composed_controlled_header_catalog_five_offscreen_real_owner() {
    composed_controlled_catalog_case(5);
}
#[test]
fn composed_controlled_header_catalog_129_offscreen_real_owner() {
    composed_controlled_catalog_case(129);
}
#[test]
fn composed_controlled_header_songs_and_detail_129_real_owner() {
    let sb = crate::test_support::Sandbox::new("controlled-songs-detail-header");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 129).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Controlled detail").unwrap())
        .unwrap();
    for id in 1..=129 {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.window().set_size(slint::LogicalSize::new(1150., 900.));
        view.set_song_font_size(22.);
        view.set_shown_scene(view.get_target_scene());
        for detail in [false, true] {
            if detail {
                open_first_detail(owner, view, model, window, 129);
            }
            until(owner, view, model, window, || {
                view.get_table_selection_ready() && settled_checks(owner)
            });
            let geometry = || {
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
                super::super::CardRect {
                    x,
                    y: y - h,
                    width: h,
                    height: h,
                }
            };
            let empty = controlled_header_pixel(view, geometry());
            let accent = controlled_header_accent(view);
            assert_ne!(empty, accent);
            assert_eq!(owner.checked.get(), 0);
            let settle = |checked: u64| {
                until(owner, view, model, window, || {
                    view.get_table_selection_ready()
                        && settled_checks(owner)
                        && owner.checked.get() == checked
                });
                assert_eq!(view.get_table_all_checked(), checked == 129);
                assert_eq!(
                    view.get_table_selection_partial(),
                    checked > 0 && checked < 129
                );
                assert!(!view.get_table_selection_pending());
            };
            for desired in [true, false, true] {
                controlled_header_click(view, geometry());
                settle(if desired { 129 } else { 0 });
                let receipt = owner.table.actions.borrow().all_progress().unwrap();
                assert_eq!(receipt.checked, desired);
                assert_eq!(receipt.total, Some(129));
                assert_eq!(
                    controlled_header_pixel(view, geometry()),
                    if desired { accent } else { empty }
                );
                println!(
                    "CONTROLLED detail={detail} desired={desired} count={}",
                    owner.checked.get()
                );
            }
            let head = geometry();
            let first = super::super::CardRect {
                y: head.y + head.height,
                ..head
            };
            controlled_header_click(view, first.clone());
            settle(128);
            assert_ne!(controlled_header_pixel(view, first), accent);
            controlled_header_click(view, geometry());
            settle(129);
            assert!(owner.table.actions.borrow().all_progress().unwrap().checked);
            controlled_header_click(view, geometry());
            settle(0);
            assert!(!owner.table.actions.borrow().all_progress().unwrap().checked);
            assert_eq!(controlled_header_pixel(view, geometry()), empty);
        }
    });
}

#[test]
fn navigation_songs_playlists_songs_restores_real_pointer_and_fresh_authority() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let sb = crate::test_support::Sandbox::new("navigation-songs-playlists-songs");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let playlist = db
        .create_playlist(CollectionName::new("Navigation fixture").unwrap())
        .unwrap();
    db.append_member(playlist, TrackId::new(1).unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        assert_eq!(view.get_section(), 0);
        until(owner, view, model, window, || {
            view.get_table_selection_ready()
                && settled_checks(owner)
                && !owner.table.visible.borrow().is_empty()
        });
        let old_scope = view.get_table_scope();
        let old_display = view.get_table_display();
        let selected = latest_snapshot(&owner.app).selected;
        let first = owner.table.visible.borrow()[0];
        let stale = super::super::SongPress {
            valid: true,
            scope: old_scope.clone(),
            display: old_display,
            identity: format!("t:{}", first.track.get()).into(),
            index: first.index as i32,
            action: 1,
            ..Default::default()
        };
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready() && view.get_playlist_rows().row_count() == 1
        });
        // No playlist row, action, checkbox, or dialog input occurs here.
        view.invoke_navigate(0);
        until(owner, view, model, window, || {
            owner.section.get() == 0
                && view.get_table_selection_ready()
                && settled_checks(owner)
                && !owner.table.visible.borrow().is_empty()
        });
        println!(
            "NAVIGATION modal={} busy={} ready={} fields={} scope={} old_scope={} error={:?}",
            view.get_collection_modal(),
            view.get_collection_busy(),
            view.get_ready(),
            view.get_fields_available(),
            view.get_table_scope(),
            old_scope,
            owner.error_message()
        );
        assert!(!view.get_collection_modal());
        assert!(!view.get_collection_busy());
        assert_eq!(latest_snapshot(&owner.app).selected, selected);
        assert!(!view.invoke_table_press_validate(stale).valid);
        let first = owner.table.visible.borrow()[0];
        let rect = super::super::CardRect {
            x: view.get_song_viewport_x() + view.get_song_row_height() + 30.,
            y: view.get_song_viewport_y() + view.get_song_row_height() * first.index as f32,
            width: 40.,
            height: view.get_song_row_height(),
        };
        // A physical click spans presentation turns. The ordinary test helper
        // retires presses before replacing its legacy model, so service the
        // unchanged actual controller directly between Down and Up here.
        for _ in 0..3 {
            owner.present(view, &latest_snapshot(&owner.app));
            render(window);
        }
        println!(
            "HIDDEN checks={:?} seen={:?}",
            owner.selection.borrow().page_checks(),
            owner.seen_checks.borrow()
        );
        let position = slint::LogicalPosition::new(rect.x + rect.width / 2., rect.y + rect.height / 2.);
        view.window().dispatch_event(WindowEvent::PointerMoved { position });
        view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
        owner.present(view, &latest_snapshot(&owner.app));
        render(window);
        view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
        let session = current_picker(owner, view, model, window);
        assert!(
            view.get_collection_modal(),
            "Title pointer must open the real destination picker"
        );
        assert_eq!(owner.table.actions.borrow().menu().unwrap().kind, s::CaptureKind::SingleRow(first.track));
        view.invoke_picker_dismissed(session);
        until(owner, view, model, window, || {
            !view.get_collection_modal() && owner.interaction_close_ready() && settled_checks(owner)
        });
        table_input(owner, view, first.index, 0, false);
        until(owner, view, model, window, || {
            settled_checks(owner) && owner.checked.get() == 1
        });
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    let catalog = db.playlist_catalog(None).unwrap();
    assert_eq!(catalog.rows[0].name.as_str(), "Navigation fixture");
    let members = db.membership_page(catalog.rows[0].stamp, None).unwrap();
    assert_eq!(members.rows.len(), 1);
    assert_eq!(members.rows[0].track, TrackId::new(1).unwrap());
    db.close().unwrap();
}

#[test]
fn controller_search_visits_keep_playlist_membership_order_and_reject_old_context() {
    let sb = crate::test_support::Sandbox::new("controller-search-visits");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Search visit").unwrap())
        .unwrap();
    for id in [3, 1] {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.fields.rows.row_count() == 4
                && !view.get_field_search_context().is_empty()
                && owner.table.selection_ready()
        });
        view.invoke_field_search("Artist".into(), view.get_field_search_context());
        until(owner, view, model, window, || {
            view.get_field_search_text() == "Artist"
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        assert_eq!(owner.fields.query.borrow().search(), "artist");
        assert_eq!(view.get_field_search_text(), "Artist");
        let open = || {
            view.invoke_navigate(1);
            until(owner, view, model, window, || {
                view.get_playlist_rows()
                    .row_data(0)
                    .is_some_and(|r| r.ready)
            });
            let row = view.get_playlist_rows().row_data(0).unwrap();
            view.invoke_playlist_opened(row.token, view.get_playlist_revision());
            until(owner, view, model, window, || {
                owner.fields.rows.row_count() == 2
                    && owner.fields.rows.handle(0).is_some()
                    && owner.table.selection_ready()
                    && settled_checks(owner)
                    && !view.get_playlist_search_context().is_empty()
            });
        };
        open();
        assert!(view.get_playlist_search_text().is_empty());
        assert!(owner.fields.query.borrow().group().is_none());
        assert_eq!(owner.detail_order.get(), MemberOrder::Stored);
        assert_eq!(
            owner.fields.rows.handle(0).unwrap().track,
            TrackId::new(3).unwrap()
        );
        let visit = view.get_playlist_search_context();
        let submit = |text: &str, context: slint::SharedString| {
            view.invoke_playlist_search(
                text.into(),
                view.get_detail_token(),
                view.get_table_scope(),
                view.get_table_display(),
                context,
            )
        };
        submit("no matching fixture text", visit.clone());
        until(owner, view, model, window, || {
            owner.fields.rows.row_count() == 0
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        assert_eq!(view.get_playlist_search_context(), visit);
        submit("", visit.clone());
        until(owner, view, model, window, || {
            owner.fields.rows.row_count() == 2
                && owner.fields.rows.handle(0).is_some()
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        assert_eq!(
            owner.fields.rows.handle(0).unwrap().track,
            TrackId::new(3).unwrap()
        );
        view.invoke_playlist_back();
        open();
        let new_visit = view.get_playlist_search_context();
        assert_ne!(visit, new_visit);
        assert!(view.get_playlist_search_text().is_empty());
        // All current scope/display/token values are supplied. Only the held
        // old visit identity differs, so rejection cannot rely on a stale row.
        submit("no matching fixture text", visit);
        assert!(owner.fields.query.borrow().search().is_empty());
        assert_eq!(owner.fields.rows.row_count(), 2);
        assert_eq!(view.get_playlist_search_context(), new_visit);
        assert!(owner.error_message().unwrap().contains("search changed"));
        view.invoke_navigate(0);
        // One normal turn requests the new scope; its asynchronous reply cannot
        // be consumed until a later turn. Old Playlist rows must already retire.
        owner.present(view, &latest_snapshot(&owner.app));
        assert!(owner.table.live.get().is_none());
        assert_eq!(owner.fields.rows.row_count(), 0);
        assert!(owner.fields.display.borrow().stamp().is_none());
        assert!(view.get_table_scope().is_empty());
        until(owner, view, model, window, || {
            view.get_field_search_text() == "Artist"
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        assert!(owner.fields.query.borrow().group().is_none());
        assert!(!view.get_group_tracks());
    });
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    let page = db.playlist_catalog(None).unwrap();
    let members = db.membership_page(page.rows[0].stamp, None).unwrap();
    assert_eq!(
        members
            .rows
            .iter()
            .map(|r| r.track.get())
            .collect::<Vec<_>>(),
        [3, 1]
    );
    db.close().unwrap();
}

#[test]
fn controller_zero_height_defers_hydration_and_resumes_same_scope() {
    let sb = crate::test_support::Sandbox::new("controller-zero-height");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Zero body fixture").unwrap())
        .unwrap();
    for id in [3, 1] {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.fields.rows.row_count() == 4
                && owner.fields.rows.handle(0).is_some()
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_rows()
                .row_data(0)
                .is_some_and(|r| r.ready)
        });
        view.set_song_font_size(40.);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.set_shown_scene(view.get_target_scene());
        render(window);
        let row = view.get_playlist_rows().row_data(0).unwrap();
        view.invoke_playlist_opened(row.token, view.get_playlist_revision());
        render(window);
        assert!(
            !view.get_track_viewport_active(),
            "real short font40 detail has zero track body"
        );
        until(owner, view, model, window, || {
            owner.section.get() == 4
                && owner.table.live.get().is_some()
                && owner.table.summary_current.get()
        });
        let scope = owner.table.live.get().unwrap();
        let targets = owner.fields.display.borrow().targets();
        for _ in 0..8 {
            owner.present(view, &latest_snapshot(&owner.app));
            render(window);
            assert!(!view.get_track_viewport_active());
            assert_eq!(
                owner.table.live.get(),
                Some(scope),
                "geometry does not grant or replace logical scope"
            );
            assert_eq!(owner.fields.display.borrow().targets(), targets);
            assert!(
                !owner
                    .pending
                    .borrow()
                    .iter()
                    .any(|p| matches!(p.route, Route::FieldDisplay(_))),
                "zero-area service must not issue rich field hydration"
            );
            assert_eq!(
                owner.fields.display.borrow().count,
                None,
                "the zero body must not prepare a page"
            );
            assert!(owner.table.visible.borrow().is_empty());
        }
        view.set_song_font_size(14.);
        view.window().set_size(slint::LogicalSize::new(1150., 900.));
        view.set_shown_scene(view.get_target_scene());
        render(window);
        assert!(view.get_track_viewport_active());
        until(owner, view, model, window, || {
            owner.fields.rows.row_count() == 2
                && owner.fields.rows.handle(0).is_some()
                && owner.table.selection_ready()
                && settled_checks(owner)
        });
        assert_eq!(owner.table.live.get(), Some(scope));
        assert_eq!(
            owner.fields.rows.handle(0).unwrap().track,
            TrackId::new(3).unwrap()
        );
        view.invoke_navigate(2);
        until(owner, view, model, window, || {
            owner.section.get() == 2 && owner.table.live.get().is_none()
        });
        assert!(!view.get_track_viewport_active());
        assert!(
            view.get_table_scope().is_empty(),
            "real page departure still retires authority"
        );
    });
}

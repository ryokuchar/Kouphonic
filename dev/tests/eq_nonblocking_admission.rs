//! RF-01: caller completion precedes lock-holder release; watchdogs are not latency targets.
use super::*;

fn client() -> Arc<Application> {
    Arc::new(Application {
        shared: crate::application::tests::shared(),
        owner: std::sync::Mutex::new((None, false)),
    })
}
fn uncertain(app: &Application) -> c::OperationToken {
    let token = app
        .try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision)
        .unwrap();
    let mut m = app.shared.eq.lock().unwrap();
    let slot = m
        .slots
        .iter_mut()
        .flatten()
        .find(|s| s.status.token == token)
        .unwrap();
    slot.operation = None;
    slot.status.phase = EqOperationPhase::Uncertain;
    m.uncertain = true;
    app.shared.work_pending.store(false, Ordering::Release);
    token
}
fn signature(app: &Application) -> String {
    let m = app.shared.eq.lock().unwrap();
    format!(
        "{}:{}:{}:{:?}",
        m.latest_token,
        m.latest_feedback,
        m.uncertain,
        m.slots
            .iter()
            .map(|s| s.as_ref().map(|s| (
                format!("{:?}", s.operation),
                format!("{:?}", s.status),
                s.retry_readback,
                s.ui_observed
            )))
            .collect::<Vec<_>>()
    )
}
fn while_held<R: Send + 'static>(
    app: &Arc<Application>,
    commands: bool,
    call: impl FnOnce(&Application) -> R + Send + 'static,
) -> R {
    let shared = app.shared.clone();
    let (ready, reached) = mpsc::sync_channel(1);
    let (release, held) = mpsc::sync_channel(1);
    let holder = thread::spawn(move || {
        if commands {
            let _guard = shared.commands.lock().unwrap();
            ready.send(()).unwrap();
            held.recv().unwrap();
        } else {
            let _guard = shared.eq.lock().unwrap();
            ready.send(()).unwrap();
            held.recv().unwrap();
        }
    });
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let client = app.clone();
    let (done, result) = mpsc::sync_channel(1);
    let caller = thread::spawn(move || {
        done.send(call(&client)).ok();
    });
    let completed_while_held = result.recv_timeout(Duration::from_secs(5));
    // Always release/join both originals, including when the API regresses.
    release.send(()).unwrap();
    holder.join().unwrap();
    caller.join().unwrap();
    completed_while_held.expect("try API blocked until command/mailbox holder was released")
}

#[test]
fn command_contention_rejects_action_before_any_reservation() {
    let app = client();
    let before = signature(&app);
    let result = while_held(&app, true, |app| {
        app.try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision)
    });
    assert_eq!(result, Err(CommandAdmission::Busy));
    assert_eq!(signature(&app), before);
    assert!(!app.shared.work_pending.load(Ordering::Acquire));
    assert!(app.shared.commands.try_lock().is_ok());
    let token = app
        .try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision)
        .unwrap();
    assert_eq!(token.get(), 1, "rejection must not consume a token");
    assert!(app.shared.work_pending.load(Ordering::Acquire));
    let m = app.shared.eq.lock().unwrap();
    assert_eq!(m.slots.iter().flatten().count(), 1);
    assert_eq!(m.slots.iter().flatten().next().unwrap().status.token, token);
}
#[test]
fn command_contention_rejects_readback_without_stranded_retry() {
    let app = client();
    let token = uncertain(&app);
    let before = signature(&app);
    assert_eq!(
        while_held(&app, true, move |app| app.try_retry_eq_readback(token)),
        Err(CommandAdmission::Busy)
    );
    assert_eq!(signature(&app), before);
    assert!(!app.shared.work_pending.load(Ordering::Acquire));
    app.try_retry_eq_readback(token).unwrap();
    assert!(app.shared.work_pending.load(Ordering::Acquire));
    let m = app.shared.eq.lock().unwrap();
    assert_eq!(m.latest_token, token.get());
    assert_eq!(m.slots.iter().flatten().count(), 1);
    assert!(m.slots.iter().flatten().next().unwrap().retry_readback);
}
#[test]
fn mailbox_contention_releases_command_reservation_without_mutation() {
    let app = client();
    let token = uncertain(&app);
    let before = signature(&app);
    let results = while_held(&app, false, move |app| {
        (
            app.try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision),
            app.try_retry_eq_readback(token),
            app.shared.commands.try_lock().is_ok(),
        )
    });
    assert_eq!(
        results,
        (
            Err(CommandAdmission::Busy),
            Err(CommandAdmission::Busy),
            true
        )
    );
    assert_eq!(signature(&app), before);
    assert!(!app.shared.work_pending.load(Ordering::Acquire));
}
#[test]
fn closed_full_and_invalid_rejections_leave_no_false_wake_or_token() {
    let app = client();
    app.shared.closing.store(true, Ordering::Release);
    let before = signature(&app);
    assert_eq!(
        app.try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision),
        Err(CommandAdmission::Closed)
    );
    assert_eq!(
        app.try_retry_eq_readback(c::OperationToken::new(1).unwrap()),
        Err(CommandAdmission::Closed)
    );
    assert_eq!(signature(&app), before);
    assert!(!app.shared.work_pending.load(Ordering::Acquire));
    app.shared.closing.store(false, Ordering::Release);
    for _ in 0..c::MAX_OUTSTANDING_OPERATIONS {
        app.try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision)
            .unwrap();
    }
    app.shared.work_pending.store(false, Ordering::Release);
    let before = signature(&app);
    assert_eq!(
        app.try_eq_action(c::ProfileAction::New, c::EqDocument::default().revision),
        Err(CommandAdmission::Full)
    );
    assert_eq!(
        app.try_retry_eq_readback(c::OperationToken::new(1).unwrap()),
        Err(CommandAdmission::Invalid)
    );
    assert_eq!(signature(&app), before);
    assert!(!app.shared.work_pending.load(Ordering::Acquire));
    assert!(app.shared.commands.try_lock().is_ok());
}

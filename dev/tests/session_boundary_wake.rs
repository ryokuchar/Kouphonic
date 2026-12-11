//! Original startup boundary/signal protocol. No endpoint, native client, SQL
//! proof, processing descriptor or Applied receipt is manufactured by these tests.
use super::*;
use std::{
    sync::{Condvar, atomic::AtomicU64},
    time::Duration,
};

struct Event {
    pending: Mutex<bool>,
    changed: Condvar,
    entered: mpsc::SyncSender<()>,
    wakes: AtomicU64,
    notification_error: Option<t::Error>,
}
impl t::Wake for Event {
    fn wake(&self) -> t::Result<()> {
        *self.pending.lock().unwrap() = true;
        self.wakes.fetch_add(1, Ordering::SeqCst);
        self.changed.notify_one();
        self.notification_error.map_or(Ok(()), Err)
    }
}
impl Signal for Event {
    fn wait(&self, _: u32) -> t::Result<bool> {
        let _ = self.entered.try_send(());
        let mut pending = self.pending.lock().unwrap();
        while !*pending {
            pending = self.changed.wait(pending).unwrap();
        }
        *pending = false;
        Ok(true)
    }
}
fn event(error: Option<t::Error>) -> (Arc<Event>, mpsc::Receiver<()>) {
    let (entered, receiver) = mpsc::sync_channel(4);
    (
        Arc::new(Event {
            pending: Mutex::new(false),
            changed: Condvar::new(),
            entered,
            wakes: AtomicU64::new(0),
            notification_error: error,
        }),
        receiver,
    )
}
fn cancel(output: Arc<dyn Signal>) -> Cancellation {
    let (decoder, _) = event(None);
    Cancellation::new(1, Signals { output, decoder })
}
struct OriginalWaiter {
    cancel: Cancellation,
    owner: Option<JoinHandle<t::Result<()>>>,
}
impl Drop for OriginalWaiter {
    fn drop(&mut self) {
        let _ = self.cancel.request();
        if let Some(owner) = self.owner.take() {
            let _ = owner.join();
        }
    }
}

#[test]
fn t_boundary_activation_wakes_original_blocked_start_gate_without_periodic_pump_or_extra_command()
{
    let boundary = Arc::new(t::boundary::Session::new().unwrap());
    let (output, entered) = event(None);
    let signal: Arc<dyn Signal> = output.clone();
    boundary.install_output_wake(&signal).unwrap();
    let gate = Arc::new(StartGate::new(DesiredState::Playing));
    gate.registration.set(boundary.clone()).ok().unwrap();
    let cancellation = cancel(signal.clone());
    let (done, completed) = mpsc::sync_channel(1);
    let (held_gate, held_cancel, held_signal) =
        (gate.clone(), cancellation.clone(), signal.clone());
    let owner = thread::spawn(move || {
        let result = held_gate.hold(&held_cancel, true, || held_signal.wait(u32::MAX));
        let _ = done.try_send(result);
        result
    });
    let mut original = OriginalWaiter {
        cancel: cancellation,
        owner: Some(owner),
    };
    entered
        .recv_timeout(Duration::from_secs(2))
        .expect("original output entered startup wait");
    assert!(gate.validated.load(Ordering::Acquire));
    assert!(!boundary.enabled());
    assert!(matches!(
        completed.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    // A signal by itself is no activation/Write/Start authority.
    t::Wake::wake(&*output).unwrap();
    entered
        .recv_timeout(Duration::from_secs(2))
        .expect("disabled boundary reenters original wait");
    assert!(matches!(
        completed.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    let policy = Arc::new(t::boundary::Policy::new(1, 0).unwrap());
    let word = policy.load();
    let expected = boundary.gate.snapshot();
    boundary.activate_captured(expected, policy, word).unwrap();
    // No periodic pump, cancellation, timeout-success or later user command.
    assert_eq!(
        completed
            .recv_timeout(Duration::from_secs(2))
            .expect("accepted activation wakes original waiter"),
        Ok(())
    );
    original.owner.take().unwrap().join().unwrap().unwrap();
    assert!(boundary.enabled());
    assert_eq!(boundary.activation_notification_error(), None);
}

#[test]
fn t_boundary_accepted_activation_keeps_exact_notification_error_and_grants_no_replay_or_start() {
    let boundary = Arc::new(t::boundary::Session::new().unwrap());
    let failure = t::Error::Device(-8001);
    let (output, _) = event(Some(failure));
    let signal: Arc<dyn Signal> = output.clone();
    boundary.install_output_wake(&signal).unwrap();
    let policy = Arc::new(t::boundary::Policy::new(1, 0).unwrap());
    let expected = boundary.gate.snapshot();
    let word = policy.load();
    // Accepted activation is never converted to an unaccepted/replayable Err.
    assert_eq!(
        boundary.activate_captured(expected, policy.clone(), word),
        Ok(())
    );
    assert!(boundary.enabled());
    assert_eq!(boundary.activation_notification_error(), Some(failure));
    assert!(std::ptr::eq(boundary.policy().unwrap(), policy.as_ref()));
    let gate = StartGate::new(DesiredState::Playing);
    gate.registration.set(boundary.clone()).ok().unwrap();
    let cancellation = cancel(signal.clone());
    assert_eq!(
        gate.hold(&cancellation, true, || panic!(
            "known notification failure cannot wait or grant Start"
        )),
        Err(failure)
    );
    assert!(!gate.validated.load(Ordering::Acquire));
    // Binding cannot be replaced to hide the original error/event.
    let (other, _) = event(None);
    let other: Arc<dyn Signal> = other;
    assert_eq!(
        boundary.install_output_wake(&other),
        Err(t::boundary::Error::Stale)
    );
    assert_eq!(boundary.activation_notification_error(), Some(failure));
}

#[test]
fn t_boundary_activation_refuses_canceled_or_retired_original_signal_without_reopening_or_waking() {
    let boundary = t::boundary::Session::new().unwrap();
    let (output, _) = event(None);
    let signal: Arc<dyn Signal> = output.clone();
    boundary.install_output_wake(&signal).unwrap();
    let expected = boundary.gate.snapshot();
    boundary.gate.cancel();
    let policy = Arc::new(t::boundary::Policy::new(1, 0).unwrap());
    assert_eq!(
        boundary.activate_captured(expected, policy.clone(), policy.load()),
        Err(t::boundary::Error::Stale)
    );
    assert!(!boundary.enabled());
    assert_eq!(output.wakes.load(Ordering::SeqCst), 0);
    let retired = t::boundary::Session::new().unwrap();
    retired.install_output_wake(&signal).unwrap();
    let weak = Arc::downgrade(&output);
    drop(signal);
    drop(output);
    assert!(
        weak.upgrade().is_none(),
        "retained boundary must not retain retired Signal/event payload"
    );
    let expected = retired.gate.snapshot();
    assert_eq!(
        retired.activate_captured(expected, policy.clone(), policy.load()),
        Err(t::boundary::Error::Stale)
    );
    assert!(!retired.enabled());
}

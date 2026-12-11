// GPL-3.0-only. Exact admission boundary, no decoder/output acquisition.
use super::*;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct Notice {
    calls: AtomicUsize,
    consume: Mutex<Option<mpsc::Receiver<Continuation>>>,
    observed: Mutex<Vec<Option<u64>>>,
}
impl t::Wake for Notice {
    fn wake(&self) -> t::Result<()> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(receiver) = self.consume.lock().unwrap().take() {
            let value = receiver
                .try_recv()
                .expect("Already executable before wake returns");
            self.observed.lock().unwrap().push(match value {
                Continuation::Next(input) | Continuation::PreparedNext { input, .. } => {
                    Some(input.request.stamp.source_generation)
                }
                Continuation::Finish | Continuation::Exhausted => None,
                Continuation::Rebind(descriptor) => Some(descriptor.successor.segment),
                Continuation::RebindPending { source, .. } => Some(source),
                Continuation::Discard { source } => Some(source),
                Continuation::RegisterBoundary(work) => {
                    work.refuse();
                    None
                }
            });
            assert!(matches!(
                receiver.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
        }
        Err(t::Error::Device(-151))
    }
}
impl Signal for Notice {
    fn wait(&self, _: u32) -> t::Result<bool> {
        Ok(false)
    }
}
fn request() -> Request {
    Request {
        stamp: provider::Stamp {
            source_generation: 1,
            session: 1,
            output_epoch: 1,
            device_generation: 1,
            settings_revision: 1,
            track_segment: 1,
            handoff_ticket: 0,
            decode_generation: 1,
            membership_revision: 1,
            query_revision: 1,
        },
        settings: AudioSettings::default(),
        target: None,
        gain: 0.0,
        muted: false,
    }
}
fn pair() -> (
    Port,
    Task<crate::platform::output_events::Factory>,
    Arc<Notice>,
) {
    let (factory, mut signals) = crate::platform::output_events::Factory::new(None, 1).unwrap();
    let notice = Arc::new(Notice::default());
    signals.decoder = notice.clone();
    let (port, task) = prepare(request(), factory, signals).unwrap();
    (port, task, notice)
}
fn next_input() -> engine::Input {
    use crate::metadata::technical as tech;
    let observation = crate::import_source::IdentifiedSource {
        path: "synthetic-never-opened.wav".into(),
        path_bytes: vec![1],
        path_key: vec![1],
        size: 1,
        mtime_ns: 1,
    };
    let facts = tech::Facts::new(
        &observation,
        tech::Stream {
            backend: tech::Backend::Symphonia,
            container: tech::Container::Wave,
            codec: tech::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 1,
            sample_rate: 48000,
            channel_mask: 3,
            native: tech::Native::F32,
            total_kind: tech::TotalKind::Exact,
            total_frames: Some(1),
            trim: tech::Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    )
    .unwrap();
    let mut request = request();
    request.stamp.source_generation = 2;
    request.stamp.handoff_ticket = 2;
    engine::Input {
        track: 2,
        observation,
        facts,
        request,
    }
}
#[test]
fn receipt_next_full_queue_preserves_one_original_identity_without_extra_wakes() {
    let (port, task, notice) = pair();
    assert_eq!(
        port.continue_with(Some(next_input()))
            .unwrap()
            .notification_error,
        Some(t::Error::Device(-151))
    );
    assert!(matches!(
        port.continue_with(Some(next_input())),
        Err(Fault::Transport(t::Error::Busy))
    ));
    assert!(matches!(
        port.continue_with(None),
        Err(Fault::Transport(t::Error::Busy))
    ));
    assert_eq!(notice.calls.load(Ordering::Acquire), 1);
    let Continuation::Next(input) = task.successors.try_recv().unwrap() else {
        panic!("Lost Next")
    };
    assert_eq!(input.request.stamp.source_generation, 2);
    assert_eq!(input.request.stamp.handoff_ticket, 2);
    assert!(matches!(
        task.successors.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    task.reject(Fault::Transport(t::Error::Canceled), true);
}
#[test]
fn receipt_consumer_can_take_next_before_failed_wake_returns() {
    let (port, mut task, notice) = pair();
    let (_, unused) = mpsc::sync_channel(1);
    *notice.consume.lock().unwrap() = Some(std::mem::replace(&mut task.successors, unused));
    assert_eq!(
        port.continue_with(Some(next_input()))
            .unwrap()
            .notification_error,
        Some(t::Error::Device(-151))
    );
    assert_eq!(*notice.observed.lock().unwrap(), vec![Some(2)]);
    task.reject(Fault::Transport(t::Error::Canceled), true);
}
#[test]
fn receipt_finish_full_queue_rejects_before_wake_and_preserves_accepted_work() {
    let (port, task, notice) = pair();
    let accepted = port.continue_with(None).unwrap();
    assert_eq!(accepted.notification_error, Some(t::Error::Device(-151)));
    assert!(matches!(
        port.continue_with(None),
        Err(Fault::Transport(t::Error::Busy))
    ));
    assert_eq!(notice.calls.load(Ordering::Acquire), 1);
    assert!(matches!(
        task.successors.try_recv(),
        Ok(Continuation::Finish)
    ));
    assert!(matches!(
        task.successors.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    task.reject(Fault::Transport(t::Error::Canceled), true);
    let mut port = port;
    let report = port.poll_retirement().unwrap().unwrap();
    assert!(report.reusable());
}
#[test]
fn receipt_consumer_can_take_finish_before_failed_wake_returns() {
    let (port, mut task, notice) = pair();
    let (_, unused) = mpsc::sync_channel(1);
    *notice.consume.lock().unwrap() = Some(std::mem::replace(&mut task.successors, unused));
    assert_eq!(
        port.continue_with(None).unwrap().notification_error,
        Some(t::Error::Device(-151))
    );
    assert_eq!(*notice.observed.lock().unwrap(), vec![None]);
    task.reject(Fault::Transport(t::Error::Canceled), true);
}
#[test]
fn receipt_disconnected_queue_is_nonadmission_without_notification() {
    let (port, task, notice) = pair();
    drop(task);
    assert!(matches!(port.continue_with(None), Err(Fault::Disconnected)));
    assert_eq!(notice.calls.load(Ordering::Acquire), 0);
}
#[test]
fn receipt_prepared_next_transfers_original_serial_without_renderer_commit() {
    let (port, task, notice) = pair();
    let boundary = port.boundary_handle();
    assert!(!boundary.enabled());
    let policy = Arc::new(t::boundary::Policy::new(44, 1).unwrap());
    port.activate_boundary_policy(policy.clone()).unwrap();
    assert_eq!(
        port.prepare_successor(next_input(), 1, policy.load())
            .unwrap()
            .notification_error,
        Some(t::Error::Device(-151))
    );
    assert_eq!(notice.calls.load(Ordering::Acquire), 1);
    let Continuation::PreparedNext {
        input,
        serial,
        policy: word,
    } = task.successors.try_recv().unwrap()
    else {
        panic!("Lost preparation")
    };
    assert_eq!(input.request.stamp.source_generation, 2);
    assert_eq!(serial, 1);
    assert_eq!(word, policy.load());
    assert_eq!(
        boundary.gate.snapshot().state(),
        t::boundary::State::Ineligible
    );
    boundary.gate.revoke(2).unwrap();
    assert!(matches!(
        port.prepare_successor(next_input(), serial, word),
        Err(Fault::Transport(t::Error::Stale))
    ));
    assert_eq!(
        notice.calls.load(Ordering::Acquire),
        1,
        "a stale captured serial never queues or wakes"
    );
    assert!(boundary.gate.authorize(serial).is_err());
    assert!(boundary.observed_terminal_policy().is_none());
    task.reject(Fault::Transport(t::Error::Canceled), true);
}

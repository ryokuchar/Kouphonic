//! Original per-task scalar diagnostics. No source/output acquisition or receipt.
use super::*;
use crate::{pcm, performance_support, playback, settings};
use std::sync::atomic::AtomicUsize;
#[path = "support/application_live_output.rs"]
mod output;

#[derive(Default)]
struct Spy(AtomicUsize);
impl t::Wake for Spy {
    fn wake(&self) -> t::Result<()> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}
impl Signal for Spy {
    fn wait(&self, _: u32) -> t::Result<bool> {
        panic!("outcome observation must not wait")
    }
}
fn pair(epoch: u64, source: u64) -> (Port, Task<output::Factory>, Arc<Spy>) {
    let spy = Arc::new(Spy::default());
    let request = Request {
        stamp: provider::Stamp {
            source_generation: source,
            session: source,
            output_epoch: epoch,
            device_generation: epoch,
            settings_revision: 1,
            track_segment: epoch,
            handoff_ticket: 0,
            decode_generation: source + 100,
            membership_revision: 1,
            query_revision: 1,
        },
        settings: AudioSettings::default(),
        target: None,
        gain: 1.0,
        muted: false,
    };
    let (port, task) = prepare(
        request,
        output::Factory {
            trace: Arc::default(),
            generation: epoch,
        },
        Signals {
            decoder: spy.clone(),
            output: spy.clone(),
        },
    )
    .unwrap();
    (port, task, spy)
}
#[test]
fn t_decoder_outcome_observation_is_original_nonadvancing_and_does_not_consume_rejection() {
    let (mut port, task, spy) = pair(31, 17);
    let (foreign, _foreign_task, _foreign_spy) = pair(32, 18);
    let strong = Arc::strong_count(&port.cancel.0);
    performance_support::begin_interval();
    let before = port.decoder_outcome_diagnostic();
    let again = port.decoder_outcome_diagnostic();
    let measured = performance_support::end_interval();
    assert_eq!(measured, (0, 0));
    assert_eq!(before, again);
    assert_eq!(
        (
            before.output_epoch,
            before.source_generation,
            before.decode_generation
        ),
        (31, 17, 117)
    );
    assert_eq!(before.stage, DecoderOutcomeStage::Pending);
    assert_eq!(before.outcome, None);
    assert!(!before.canceled);
    assert_eq!(spy.0.load(Ordering::Relaxed), 0);
    assert_eq!(Arc::strong_count(&port.cancel.0), strong);
    task.reject(Fault::Transport(t::Error::IncompatibleTuple), false);
    let rejected = port.decoder_outcome_diagnostic();
    assert_eq!(rejected.stage, DecoderOutcomeStage::RejectedBeforeRun);
    assert_eq!(
        rejected.outcome,
        Some(DecoderOutcomeKind::IncompatibleTuple)
    );
    assert_eq!(
        foreign.decoder_outcome_diagnostic().stage,
        DecoderOutcomeStage::Pending
    );
    let original = port.poll_retirement().unwrap().unwrap();
    assert!(matches!(
        original.decoder,
        Some(Fault::Transport(t::Error::IncompatibleTuple))
    ));
    assert!(
        !original.cursor.ended
            && !original.source_retired
            && !original.output_ack
            && !port.output_owner_joined()
    );
    assert!(!original.reusable());
    assert_eq!(spy.0.load(Ordering::Relaxed), 0);
}
#[test]
fn t_decoder_outcome_phases_preserve_cancellation_other_fault_and_returned_panic_classification() {
    let (port, task, _spy) = pair(41, 27);
    task.cancel.test_publish_decoder_drain();
    assert_eq!(
        port.decoder_outcome_diagnostic().stage,
        DecoderOutcomeStage::Draining
    );
    task.cancel.test_publish_decoder_outcome(
        DecoderOutcomeStage::PumpFixed,
        Some(&Fault::Transport(t::Error::Canceled)),
    );
    let fixed = port.decoder_outcome_diagnostic();
    assert_eq!(fixed.stage, DecoderOutcomeStage::PumpFixed);
    assert_eq!(fixed.outcome, Some(DecoderOutcomeKind::Canceled));
    task.cancel.test_publish_decoder_drain();
    assert_eq!(
        port.decoder_outcome_diagnostic(),
        fixed,
        "drain cannot overwrite a fixed outcome"
    );
    // A later actual unwind is a returned panic, not the earlier pump result.
    task.cancel
        .test_publish_decoder_outcome(DecoderOutcomeStage::Returned, Some(&Fault::DecoderPanicked));
    assert_eq!(
        port.decoder_outcome_diagnostic().outcome,
        Some(DecoderOutcomeKind::DecoderPanicked)
    );
    for (fault, expected) in [
        (None, DecoderOutcomeKind::Clean),
        (
            Some(Fault::Transport(t::Error::IncompatibleTuple)),
            DecoderOutcomeKind::IncompatibleTuple,
        ),
        (
            Some(Fault::Transport(t::Error::Clock)),
            DecoderOutcomeKind::OtherFault,
        ),
    ] {
        let (port, task, _) = pair(51, 37);
        task.cancel
            .test_publish_decoder_outcome(DecoderOutcomeStage::Returned, fault.as_ref());
        let observed = port.decoder_outcome_diagnostic();
        assert_eq!(observed.stage, DecoderOutcomeStage::Returned);
        assert_eq!(observed.outcome, Some(expected));
        assert!(!port.applied() && !port.ended() && !port.output_owner_joined());
    }
}

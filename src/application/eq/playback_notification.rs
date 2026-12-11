//! Presentation classification consumes T's original completion proof only.
//! A notice grants no continuation, output acquisition, retry or Applied truth.
use crate::playback::{
    device::{DeviceFailure, DeviceTeardownFailure, TerminalFailure},
    typed_transport::Error,
};

/// One informational occurrence, independently keyed from genuine errors.
/// The original raw TerminalFailure/report remains owned by playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackInterruptionNotice {
    generation: u64,
}
impl PlaybackInterruptionNotice {
    pub fn generation(self) -> u64 {
        self.generation
    }
    pub fn message(self) -> &'static str {
        "Playback briefly interrupted to change the output format for the next track."
    }
}

/// Classify a retained original event, even if the successor now owns display.
/// Never inspect a debug string or infer safe retirement from an error name.
pub(crate) fn completed_tuple_change_notice(
    event: &TerminalFailure,
    teardown: Option<DeviceTeardownFailure>,
) -> Option<PlaybackInterruptionNotice> {
    if teardown.is_some() || event.failure != DeviceFailure::Transport {
        return None;
    }
    let proof = event.completed_tuple_change?;
    let boundary = proof.boundary;
    let retired = boundary.retirement;
    let identity = boundary.identity;
    // T authenticates the decoder/output/cleanup cause from its original
    // report. Recheck the copied proof's complete identity and release fences
    // at this presentation boundary; absence/contradiction remains a failure.
    (event.generation != 0
        && event.generation == identity.output_epoch
        && retired.retired_generation == event.generation
        && identity.source_generation == retired.source_session
        && boundary.interruption == Some(Error::IncompatibleTuple)
        && proof.cursor.identity == Some(identity)
        && proof.cursor.ended
        && proof.cursor.physical_frame != 0
        && proof.submissions.content != 0
        && proof.submissions.starvation == 0
        && retired.consumed_identity == Some(identity)
        && retired.consumed_frame == Some(proof.cursor.source_frame)
        && retired.output_stop_acknowledged
        && retired.io_completed
        && retired.output_owner_joined
        && retired.reusable
        && retired.notification_error.is_none()
        && proof.output_released)
        .then_some(PlaybackInterruptionNotice {
            generation: event.generation,
        })
}

#[cfg(test)]
mod controls {
    use super::*;
    use crate::{
        pcm,
        playback::{
            device::{
                CompletedTupleChange, RetirementStamp, TargetRetirement, TerminalBoundaryReceipt,
            },
            typed_transport::{Cursor, Submissions, boundary::Policy},
        },
    };
    use std::sync::Arc;

    // A presentation-join fixture only. T's separate original-owner controls
    // establish which real reports may construct CompletedTupleChange.
    fn completed() -> TerminalFailure {
        let identity = pcm::Identity {
            source: 11,
            stream: 0,
            source_generation: 36,
            session: 36,
            spec_revision: 1,
            output_epoch: 35,
            device_generation: 35,
            settings_revision: 2,
            segment: 35,
            handoff_ticket: 0,
        };
        TerminalFailure {
            generation: 35,
            failure: DeviceFailure::Transport,
            detail: Some(Arc::from("Original retained report, unchanged")),
            completed_tuple_change: Some(CompletedTupleChange {
                boundary: TerminalBoundaryReceipt {
                    policy: Policy::new(1, 0).unwrap().load(),
                    identity,
                    retirement: TargetRetirement {
                        stamp: RetirementStamp {
                            operation: 0,
                            generation: 35,
                        },
                        retired_generation: 35,
                        source_session: 36,
                        consumed_identity: Some(identity),
                        consumed_frame: Some(2_880_000),
                        validated_frame: None,
                        control_origin: None,
                        output_stop_acknowledged: true,
                        io_completed: true,
                        output_owner_joined: true,
                        reusable: true,
                        notification_error: None,
                    },
                    interruption: Some(Error::IncompatibleTuple),
                },
                cursor: Cursor {
                    identity: Some(identity),
                    source_frame: 2_880_000,
                    output_frame: 2_880_000,
                    physical_frame: 2_880_000,
                    ended: true,
                },
                submissions: Submissions {
                    content: 2_880_000,
                    silence: 1920,
                    starvation: 0,
                    padding: 1920,
                },
                output_released: true,
            }),
        }
    }

    #[test]
    fn authenticated_tuple_completion_is_notice_without_mutating_raw_failure() {
        let event = completed();
        let raw = event.detail.as_ref().unwrap().clone();
        let notice = completed_tuple_change_notice(&event, None).unwrap();
        assert_eq!(notice.generation(), event.generation);
        assert_eq!(
            notice.message(),
            "Playback briefly interrupted to change the output format for the next track."
        );
        assert_eq!(event.failure, DeviceFailure::Transport);
        assert!(Arc::ptr_eq(event.detail.as_ref().unwrap(), &raw));
        assert!(event.completed_tuple_change.is_some());
    }

    #[test]
    fn debug_cause_or_foreign_partial_completion_cannot_become_notice() {
        let mut event = completed();
        event.completed_tuple_change = None;
        event.detail = Some(Arc::from("Transport(IncompatibleTuple)"));
        assert!(completed_tuple_change_notice(&event, None).is_none());

        type Mutation = fn(&mut TerminalFailure);
        let mutations: &[Mutation] = &[
            |e| e.generation += 1,
            |e| e.failure = DeviceFailure::WorkerPanicked,
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .identity
                    .output_epoch += 1
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .retired_generation += 1
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .source_session += 1
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .interruption = Some(Error::HandoffNotReady)
            },
            |e| e.completed_tuple_change.as_mut().unwrap().cursor.identity = None,
            |e| e.completed_tuple_change.as_mut().unwrap().cursor.ended = false,
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .cursor
                    .physical_frame = 0
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .cursor
                    .source_frame += 1
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .submissions
                    .content = 0
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .submissions
                    .starvation = 1
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .consumed_identity = None
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .consumed_frame = None
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .output_stop_acknowledged = false
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .io_completed = false
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .output_owner_joined = false
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .reusable = false
            },
            |e| {
                e.completed_tuple_change
                    .as_mut()
                    .unwrap()
                    .boundary
                    .retirement
                    .notification_error = Some(Error::Canceled)
            },
            |e| e.completed_tuple_change.as_mut().unwrap().output_released = false,
        ];
        for (index, mutate) in mutations.iter().enumerate() {
            let mut event = completed();
            mutate(&mut event);
            assert!(
                completed_tuple_change_notice(&event, None).is_none(),
                "unsafe partial/foreign completion {index}"
            );
        }
    }

    #[test]
    fn any_teardown_or_other_failure_retains_error_classification() {
        let event = completed();
        let teardown = DeviceTeardownFailure {
            stream_generation: event.generation,
            halt_error: None,
            clock_error: Some(DeviceFailure::Transport),
            close_error: None,
        };
        assert!(completed_tuple_change_notice(&event, Some(teardown)).is_none());
        let mut event = event;
        event.failure = DeviceFailure::InitialDspRejected(crate::eq_contract::DspReason::Stale);
        assert!(completed_tuple_change_notice(&event, None).is_none());
    }
}

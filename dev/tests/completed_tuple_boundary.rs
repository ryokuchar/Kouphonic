//! Original report qualification controls. These do not grant Queue admission.
use super::*;
use crate::playback::typed_transport as t;
use crate::{playback, settings};
#[path = "support/completed_tuple_boundary_join.rs"]
mod joined;
#[path = "support/application_live_output.rs"]
mod output;

fn completed() -> (s::serial::Retirement, TerminalBoundaryReceipt) {
    let identity = pcm::Identity {
        source: 11,
        source_generation: 36,
        session: 36,
        spec_revision: 1,
        output_epoch: 35,
        device_generation: 35,
        settings_revision: 2,
        segment: 35,
        ..Default::default()
    };
    let cursor = t::Cursor {
        identity: Some(identity),
        source_frame: 2_880_000,
        output_frame: 2_880_000,
        physical_frame: 2_881_920,
        ended: true,
    };
    let report = s::serial::Retirement {
        decoder: Some(s::Fault::Transport(t::Error::IncompatibleTuple)),
        source_cleanup: None,
        output: None,
        cursor,
        submissions: t::Submissions {
            content: 2_880_000,
            silence: 1920,
            starvation: 0,
            padding: 1920,
        },
        output_ack: true,
        source_retired: true,
        output_released: true,
    };
    let boundary = TerminalBoundaryReceipt {
        policy: t::boundary::Policy::new(1, 0).unwrap().load(),
        identity,
        retirement: TargetRetirement {
            stamp: RetirementStamp {
                operation: 0,
                generation: 35,
            },
            retired_generation: 35,
            source_session: 36,
            consumed_identity: Some(identity),
            consumed_frame: Some(cursor.source_frame),
            validated_frame: Some(0),
            control_origin: None,
            output_stop_acknowledged: true,
            io_completed: true,
            output_owner_joined: true,
            reusable: true,
            notification_error: None,
        },
        interruption: Some(t::Error::IncompatibleTuple),
    };
    (report, boundary)
}
#[test]
fn t_completed_tuple_change_retains_exact_consumption_and_terminal_padding() {
    let (report, boundary) = completed();
    let proof = CompletedTupleChange::from_original_report(35, boundary, &report, true, None, None)
        .unwrap();
    assert_eq!(proof.cursor, report.cursor);
    assert_eq!(proof.submissions, report.submissions);
    assert_eq!(proof.boundary, boundary);
    assert!(proof.output_released);
    assert!(matches!(
        report.decoder,
        Some(s::Fault::Transport(t::Error::IncompatibleTuple))
    ));
    assert_ne!(
        proof.cursor.physical_frame, proof.cursor.output_frame,
        "terminal silence is physical time, not consumed content"
    );
}
#[test]
fn t_completed_tuple_change_refuses_faults_nonterminal_foreign_and_incomplete_owners() {
    let changes: &[(&str, fn(&mut s::serial::Retirement))] = &[
        ("clock", |r| {
            r.output = Some(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::Clock),
                cleanup: None,
                close: None,
            })
        }),
        ("write", |r| {
            r.output = Some(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::WriteFailed),
                cleanup: None,
                close: None,
            })
        }),
        ("close", |r| {
            r.output = Some(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::Canceled),
                cleanup: None,
                close: Some(t::Error::Device(-1)),
            })
        }),
        ("source cleanup", |r| {
            r.source_cleanup = Some(t::Error::Invariant)
        }),
        ("cancellation", |r| {
            r.decoder = Some(s::Fault::Transport(t::Error::Canceled))
        }),
        ("different readiness", |r| {
            r.decoder = Some(s::Fault::Transport(t::Error::HandoffNotReady))
        }),
        ("nonterminal", |r| r.cursor.ended = false),
        ("unconsumed", |r| r.cursor.physical_frame = 0),
        ("no content ordinal", |r| r.cursor.output_frame = 0),
        ("empty source extent", |r| r.cursor.source_frame = 0),
        ("empty content", |r| r.submissions.content = 0),
        ("starvation", |r| r.submissions.starvation = 1),
        ("missing identity", |r| r.cursor.identity = None),
        ("foreign source", |r| {
            r.cursor.identity.as_mut().unwrap().source_generation += 1
        }),
        ("foreign epoch", |r| {
            r.cursor.identity.as_mut().unwrap().output_epoch += 1
        }),
        ("no ACK", |r| r.output_ack = false),
        ("source retained", |r| r.source_retired = false),
        ("output retained", |r| r.output_released = false),
    ];
    for (name, change) in changes {
        let (mut report, boundary) = completed();
        change(&mut report);
        assert!(
            CompletedTupleChange::from_original_report(35, boundary, &report, true, None, None)
                .is_none(),
            "{name}"
        );
    }
    let (report, boundary) = completed();
    for (joined, first, cancel) in [
        (false, None, None),
        (true, Some(t::Error::Device(-2)), None),
        (true, None, Some(t::Error::Device(-3))),
    ] {
        assert!(
            CompletedTupleChange::from_original_report(
                35, boundary, &report, joined, first, cancel
            )
            .is_none()
        );
    }
    let changes: &[fn(&mut TerminalBoundaryReceipt)] = &[
        |b| b.identity.segment += 1,
        |b| b.retirement.retired_generation += 1,
        |b| b.retirement.source_session += 1,
        |b| b.retirement.consumed_identity = None,
        |b| b.retirement.consumed_frame = Some(1),
        |b| b.retirement.output_stop_acknowledged = false,
        |b| b.retirement.io_completed = false,
        |b| b.retirement.output_owner_joined = false,
        |b| b.retirement.reusable = false,
        |b| b.retirement.notification_error = Some(t::Error::Device(-4)),
        |b| b.interruption = Some(t::Error::HandoffCapacity),
    ];
    for change in changes {
        let mut wrong = boundary;
        change(&mut wrong);
        assert!(
            CompletedTupleChange::from_original_report(35, wrong, &report, true, None, None)
                .is_none()
        );
    }
}

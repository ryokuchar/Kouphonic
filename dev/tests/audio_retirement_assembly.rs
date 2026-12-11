//! Common retirement policy without claiming persistent decoder-thread join.
use super::*;
use std::sync::Arc;
#[path = "support/audio_quality.rs"]
mod fixture;

fn assembled(case: usize) -> Finalized {
    let (writer, renderer, control) = fixture::transport(&fixture::segment());
    drop(writer);
    let mut decoder = DecodeExit {
        unbound_retirement: None,
        fault: None,
        cleanup: None,
        retired: true,
    };
    let mut output = OutputExit {
        fault: None,
        cursor: t::Cursor {
            source_frame: 23,
            output_frame: 29,
            physical_frame: 31,
            ..Default::default()
        },
        submissions: t::Submissions {
            content: 23,
            silence: 2,
            starvation: 3,
            padding: 5,
        },
        ack: true,
        renderer: Some(crate::playback::session::RendererOwner::new(renderer).unwrap()),
    };
    match case {
        0 => {}
        1 => decoder.fault = Some(Fault::Transport(t::Error::Canceled)),
        2 => decoder.fault = Some(Fault::DecoderPanicked),
        3 => decoder.cleanup = Some(t::Error::Invariant),
        4 => decoder.retired = false,
        5..=7 => {
            output.fault = Some(OpenFailure {
                primary: if case == 5 {
                    Fault::OutputPanicked
                } else {
                    Fault::Transport(t::Error::Device(-41))
                },
                cleanup: (case == 6).then_some(t::Error::Device(-42)),
                close: (case == 7).then_some(t::Error::Device(-43)),
            })
        }
        8 => output.ack = false,
        9 => {
            // Unopened output has no live endpoint requiring an ACK. Its
            // caller still owns the separate original-owner completion proof.
            output.renderer = None;
            output.ack = false;
        }
        _ => unreachable!(),
    }
    let facts = finalize(decoder, output);
    assert_eq!(
        Arc::strong_count(&control),
        1,
        "Final renderer owner must be returned"
    );
    facts
}

#[test]
fn both_reports_preserve_retirement_policy_and_final_observations() {
    for case in 0..10 {
        let joined: Joined = assembled(case).into();
        let task: Retirement = assembled(case).into();
        let expected = matches!(case, 0 | 1 | 9);
        assert_eq!(joined.reusable(), expected, "direct case {case}");
        assert_eq!(task.reusable(), expected, "persistent-task case {case}");
        assert_eq!(joined.cursor, task.cursor);
        assert_eq!(joined.cursor.source_frame, 23);
        assert_eq!(joined.cursor.output_frame, 29);
        assert_eq!(joined.cursor.physical_frame, 31);
        assert_eq!(joined.submissions, task.submissions);
        assert_eq!(
            joined.submissions,
            t::Submissions {
                content: 23,
                silence: 2,
                starvation: 3,
                padding: 5
            }
        );
        assert_eq!(joined.output_ack, task.output_ack);
        assert_eq!(joined.source_retired, task.source_retired);
        assert_eq!(joined.source_cleanup, task.source_cleanup);
        assert_eq!(joined.output_released, task.output_released);
    }
}

#[test]
fn finalization_keeps_primary_and_both_native_cleanup_causes() {
    let facts = finalize(
        DecodeExit {
            unbound_retirement: None,
            fault: Some(Fault::Disconnected),
            cleanup: Some(t::Error::Invariant),
            retired: false,
        },
        OutputExit {
            fault: Some(OpenFailure {
                primary: Fault::Transport(t::Error::Device(-51)),
                cleanup: Some(t::Error::Device(-52)),
                close: Some(t::Error::Device(-53)),
            }),
            cursor: Default::default(),
            submissions: Default::default(),
            ack: false,
            renderer: None,
        },
    );
    let report: Retirement = facts.into();
    assert!(!report.reusable());
    assert!(!report.output_released);
    assert!(matches!(report.decoder, Some(Fault::Disconnected)));
    assert_eq!(report.source_cleanup, Some(t::Error::Invariant));
    let output = report.output.unwrap();
    assert!(matches!(
        output.primary,
        Fault::Transport(t::Error::Device(-51))
    ));
    assert_eq!(output.cleanup, Some(t::Error::Device(-52)));
    assert_eq!(output.close, Some(t::Error::Device(-53)));
}

#[test]
fn setup_channel_close_follows_original_cancellation_and_retains_cleanup_error() {
    let canceled = || Fault::Transport(t::Error::Canceled);
    for decoder_canceled in [false, true] {
        let (decoder, output) = if decoder_canceled {
            (canceled(), Fault::Disconnected)
        } else {
            (Fault::Disconnected, canceled())
        };
        let result = finalize(
            DecodeExit {
                unbound_retirement: None,
                fault: Some(decoder),
                cleanup: None,
                retired: true,
            },
            OutputExit {
                fault: Some(OpenFailure {
                    primary: output,
                    cleanup: None,
                    close: Some(t::Error::Device(-53)),
                }),
                cursor: Default::default(),
                submissions: Default::default(),
                ack: false,
                renderer: None,
            },
        );
        assert!(!result.output_released);
        assert!(matches!(result.decoder, Some(Fault::Transport(t::Error::Canceled))));
        let output = result.output.unwrap();
        assert!(matches!(output.primary, Fault::Transport(t::Error::Canceled)));
        assert_eq!(output.close, Some(t::Error::Device(-53)));
    }
}

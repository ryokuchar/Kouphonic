//! GPL-3.0-only. Original-owner Gate B refusal/retirement/deferral controls.
use super::*;
fn terminal(f: &Case) -> ApplicationSnapshot {
    f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.worker_completed
                && (p.state == DeviceState::Ended
                    || p.failure.is_some()
                    || p.teardown_failure.is_some())
        })
    })
}
fn zero(f: &Case) {
    for s in f.trace.sessions.lock().unwrap().iter() {
        let s = s.lock().unwrap();
        assert_eq!((s.submitted, s.starts), (0, 0));
    }
}
pub(super) fn run(root: &Path, fixtures: &Path) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for (rate, bits) in [(96000, 24), (44100, 16)] {
        let source = format!("src-{rate}-{bits}-10001-track-minus6");
        for mode in [
            output::Mode::ForceF64,
            output::Mode::Endpoint,
            output::Mode::Period,
            output::Mode::Buffer,
            output::Mode::Encoding,
        ] {
            let case = format!("refusal-{rate}-{mode:?}");
            println!("GATE_B start {case}");
            let f = start_settings(
                &root.join(&case),
                fixtures,
                &source,
                Settings::default(),
                mode,
            );
            let v = terminal(&f);
            assert!(
                matches!(
                    v.playback.as_ref().unwrap().failure,
                    Some(DeviceFailure::InitialDspRejected(_))
                ),
                "{v:?}"
            );
            assert!(v.eq.applied.is_none());
            zero(&f);
            rows.push(serde_json::json!({"case":case,"failure":format!("{:?}",v.playback.unwrap().failure),"write_start_applied":false}));
            f.finish(false);
        }
        let case = format!("unsafe32-{rate}");
        let f = start_settings(
            &root.join(&case),
            fixtures,
            &source,
            Settings {
                eq: profile("unsafe32"),
                ..Default::default()
            },
            output::Mode::Normal,
        );
        let v = terminal(&f);
        assert!(v.eq.applied.is_none() && v.playback.as_ref().unwrap().failure.is_some());
        zero(&f);
        rows.push(serde_json::json!({"case":case,"failure":format!("{:?}",v.playback.unwrap().failure),"write_start_applied":false}));
        f.finish(false);
        for mode in [
            output::Mode::WriteFail,
            output::Mode::StartFail,
            output::Mode::CloseFail,
        ] {
            let case = format!("failure-{rate}-{mode:?}");
            let f = start_settings(
                &root.join(&case),
                fixtures,
                &source,
                Settings::default(),
                mode,
            );
            let v = terminal(&f);
            if mode == output::Mode::WriteFail {
                assert!(v.eq.applied.is_none());
                zero(&f)
            } else {
                assert!(
                    v.eq.applied
                        .as_ref()
                        .is_some_and(|a| a.accepted_span.matches(&a.key))
                )
            }
            assert!(
                v.playback.as_ref().unwrap().failure.is_some()
                    || v.playback.as_ref().unwrap().teardown_failure.is_some()
            );
            rows.push(serde_json::json!({"case":case,"applied":v.eq.applied.is_some(),"failure":format!("{:?}",v.playback.as_ref().unwrap().failure),"teardown":format!("{:?}",v.playback.as_ref().unwrap().teardown_failure)}));
            f.finish(mode == output::Mode::CloseFail);
        }
        for close in [false, true] {
            let case = format!("pending-{rate}-{}", if close { "close" } else { "stop" });
            let f = start_settings(
                &root.join(&case),
                fixtures,
                &source,
                Settings::default(),
                output::Mode::BarrierHold,
            );
            wait("actual Gate B initial barrier", || {
                f.trace.barrier_seen.load(Ordering::Acquire).then_some(())
            });
            assert!(f.view(|_| true).eq.applied.is_none());
            if close {
                f.app.as_ref().unwrap().request_close()
            } else {
                f.command(|| Command::Stop);
                f.view(|v| {
                    v.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Stopped
                            && p.worker_completed
                            && p.output_stop_acknowledged
                    })
                });
            }
            zero(&f);
            f.finish(false);
            rows.push(serde_json::json!({"case":case,"actual_barrier_pending":true,"write_start_applied":false,"original_join":true}));
        }
        let case = format!("live-deferral-{rate}");
        let f = start_settings(
            &root.join(&case),
            fixtures,
            &source,
            Settings::default(),
            output::Mode::Hold,
        );
        let first = f.view(|v| {
            v.eq.applied.is_some()
                && v.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Playing)
        });
        let old = first.eq.applied.unwrap();
        let rev = f.save(c::ProfileAction::SetPreamp {
            profile: old.key.profile_id,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(-3.).unwrap(),
        });
        let deferred = f.view(|v| v.eq.deferred.is_some_and(|d| d.document == rev));
        assert_eq!(deferred.eq.applied.as_ref().unwrap().key, old.key);
        f.command(|| Command::Pause);
        f.view(|v| {
            v.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed)
        });
        f.command(|| Command::Play);
        let resumed = f.view(|v| {
            v.eq.applied
                .as_ref()
                .is_some_and(|a| a.key.identity.output_epoch != old.key.identity.output_epoch)
        });
        assert_eq!(
            resumed.eq.applied.as_ref().unwrap().key.document_revision,
            old.key.document_revision
        );
        assert!(resumed.eq.deferred.is_some());
        let p = resumed.playback.as_ref().unwrap();
        f.command(|| Command::Seek {
            seconds: 0.01,
            track: resumed.playing.unwrap(),
            generation: p.generation,
            source_session: p.source_session,
        });
        let sought = f.view(|v| {
            v.eq.applied.as_ref().is_some_and(|a| {
                a.key.identity.output_epoch
                    != resumed
                        .eq
                        .applied
                        .as_ref()
                        .unwrap()
                        .key
                        .identity
                        .output_epoch
            })
        });
        assert_eq!(
            sought.eq.applied.as_ref().unwrap().key.document_revision,
            old.key.document_revision
        );
        assert!(sought.eq.deferred.is_some());
        rows.push(serde_json::json!({"case":case,"saved_revision":rev.get(),"resume_and_seek_retained_revision":old.key.document_revision.get(),"audio_kept_current":true}));
        f.finish(false);
        for damage in ["truncated7", "last-crc-bit"] {
            let source = format!("src-{rate}-{bits}-{damage}");
            let case = format!("source-fault-{rate}-{damage}");
            let f = start_settings(
                &root.join(&case),
                fixtures,
                &source,
                Settings::default(),
                output::Mode::Normal,
            );
            let v = terminal(&f);
            let p = v.playback.as_ref().unwrap();
            assert_eq!(p.state, DeviceState::Error);
            assert!(matches!(p.failure, Some(DeviceFailure::Source(_))), "{v:?}");
            assert!(p.output_stop_acknowledged && p.teardown_failure.is_none());
            assert!(p.submitted_content_frames < 10001 * 48000 / rate as u64);
            rows.push(serde_json::json!({"case":case,"failure":format!("{:?}",p.failure),"state":"Error","clean_end":false,"submitted_prefix":p.submitted_content_frames,"original_provider":true,"Applied":v.eq.applied.is_some()}));
            f.finish(false);
        }
        let other_bits = if bits == 24 { 16 } else { 24 };
        let source = format!("src-{rate}-{other_bits}-10001-mismatch");
        let case = format!("refusal-rate-depth-pair-{rate}");
        let f = start_settings(
            &root.join(&case),
            fixtures,
            &source,
            Settings::default(),
            output::Mode::Normal,
        );
        let v = terminal(&f);
        assert!(
            matches!(
                v.playback.as_ref().unwrap().failure,
                Some(DeviceFailure::InitialDspRejected(_))
            ),
            "{v:?}"
        );
        assert!(v.eq.applied.is_none());
        zero(&f);
        rows.push(serde_json::json!({"case":case,"failure":format!("{:?}",v.playback.unwrap().failure),"write_start_applied":false}));
        f.finish(false);
    }
    rows
}

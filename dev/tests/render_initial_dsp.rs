// GPL-3.0-only. Bounded pre-Start admission with synthetic source/native output.
use super::*;
use crate::playback::{output_policy as policy, session};
use std::sync::Mutex;

fn setup(bank: &Prepared) -> InitialDspSetup {
    let key = &bank.key;
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(
            &mut self,
            _: &crate::playback::typed_transport::worker::Segment,
        ) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let owner = session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("initial DSP synthetic fixture"),
    );
    let captured = contract::CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: key.source.clone(),
        metadata_revision: key.metadata_revision,
        availability: contract::LoudnessAvailability::Missing,
        snapshot: None,
    };
    let capture = owner.bind_loudness(1, captured).unwrap();
    InitialDspSetup {
        intent: source_runtime_full_intent(
            key,
            true,
            false,
            &[],
            bank.compiled.gain().requested_db,
        ),
        active_channels: 3,
        facts: Arc::new(session::source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: None,
            expected_runtime_policy: key.header_policy,
        }),
    }
}
fn decision() -> policy::Decision {
    let tuple = Tuple::new(
        48000,
        3,
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    policy::shared_decision(
        EndpointKey {
            id: "initial-dsp-fake".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48000,
            layout: tuple.layout(),
            native: pcm::NativeSample::F64,
        },
        Preferences::default(),
        tuple.wire(),
    )
    .unwrap()
}

#[test]
fn initial_dsp_ready_and_desired_without_prepared_cannot_write_or_start() {
    let bank = prepared(1, 1, pcm::Precision::F64, -6.0, &[]);
    let setup = setup(&bank);
    let (mut w, r, c, mut port) = rig();
    port.install_initial_dsp_intent(setup.intent.stamp())
        .unwrap();
    publish(&mut w, 1, 0, &[0.125; 64]);
    let waits = Arc::new(AtomicUsize::new(0));
    let count = waits.clone();
    let (returned, bytes, started, closed, clean) = session::initial_dsp_prestart_probe(
        r,
        c,
        decision(),
        identity(1),
        false,
        Some(setup),
        Some(Box::new(move || count.fetch_add(1, Ordering::Relaxed) < 2)),
    );
    assert_eq!(waits.load(Ordering::Relaxed), 3);
    assert!(bytes.is_empty());
    assert!(!started && !clean);
    assert_eq!(closed, 1);
    assert_eq!(returned.submissions().content, 0);
    assert!(port.take_reply().is_none());
}

#[test]
fn initial_dsp_actual_publication_installs_before_first_native_frames() {
    initial_dsp_publication(None);
}

#[test]
fn atomic_target_initial_dsp_paused_and_stopped_preserve_processing_before_first_write() {
    initial_dsp_publication(Some(session::DesiredState::Paused));
    initial_dsp_publication(Some(session::DesiredState::Stopped));
}

fn initial_dsp_publication(desired: Option<session::DesiredState>) {
    for fail in [false, true] {
        let bank = prepared(1, 1, pcm::Precision::F64, -6.0, &[]);
        let expected_gain = bank.compiled.gain().effective_db;
        let setup = setup(&bank);
        let (mut w, r, c, mut port) = rig();
        port.install_initial_dsp_intent(setup.intent.stamp())
            .unwrap();
        publish(&mut w, 1, 0, &[0.125; 64]);
        let port = Arc::new(Mutex::new(port));
        let publisher = port.clone();
        let mut bank = Some(bank);
        let waits = Arc::new(AtomicUsize::new(0));
        let count = waits.clone();
        let (r, bytes, started, closed, clean) = session::initial_dsp_target_prestart_probe(
            r,
            c,
            decision(),
            identity(1),
            fail,
            Some(setup),
            Some(Box::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
                assert!(
                    publisher
                        .lock()
                        .unwrap()
                        .submit(bank.take().unwrap())
                        .is_ok()
                );
                true
            })),
            desired,
        );
        assert_eq!(waits.load(Ordering::Relaxed), 1);
        assert_eq!(closed, 1);
        assert_eq!(started, !fail);
        assert_eq!(clean, !fail);
        let got = replies(&mut port.lock().unwrap());
        if fail {
            assert!(bytes.is_empty());
            assert_eq!(r.submissions().content, 0);
            assert!(!got.iter().any(|v| v.state == contract::DspState::Applied));
        } else {
            let output = bytes
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>();
            let oracle = prepared(1, 1, pcm::Precision::F64, expected_gain, &[]);
            let mut state = processing::eq::DspState::new(&oracle.compiled);
            let mut expected = [0.; 64];
            state
                .process_f64(&oracle.compiled, &[0.125; 64], &mut expected)
                .unwrap();
            // The original output probe deliberately supplies legacy final
            // gain0.9. Keep the P profile oracle and apply the existing PCM
            // packing contract, exactly as the real service path does.
            let mut packed = [0u8; 64 * 8];
            pcm::pack_float(
                pcm::PcmView::new(pcm::Samples::Interleaved(&expected), 32, oracle.key.layout)
                    .unwrap(),
                pcm::Encoding::Float64,
                pcm::Gain::new(0.9f64, false).unwrap(),
                oracle.compiled.active_channels(),
                &mut packed,
            )
            .unwrap();
            let expected = packed
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(bytes, packed);
            assert_eq!(output, expected);
            assert_eq!(r.submissions().content, 32);
            assert_eq!(r.submissions().silence, 0);
            assert!(
                got.iter()
                    .any(|v| v.state == contract::DspState::Applied
                        && v.span.unwrap().span.start == 0)
            );
        }
    }
}

#[test]
fn initial_dsp_supersession_uses_fresh_latest_state_and_returns_old_box() {
    let old = prepared(1, 1, pcm::Precision::F64, -6.0, &[]);
    let setup = setup(&old);
    let old_address = &*old as *const Prepared as usize;
    let mut latest = prepared(1, 2, pcm::Precision::F64, -3.0, &[]);
    latest.prepare_transition_from(&old).unwrap();
    let stamp = source_runtime_stamp(&latest.key);
    let (mut w, mut r, _, mut port) = rig();
    port.install_initial_dsp_intent(setup.intent.stamp())
        .unwrap();
    send(&mut port, old);
    assert_eq!(r.prepare_initial_dsp(&setup, identity(1)), Ok(true));
    // This control first establishes what an actual initial adoption means.
    assert_eq!(r.submissions().content, 0);
    assert!(port.take_reply().is_none());
    drop(r);

    let old = prepared(1, 1, pcm::Precision::F64, -6.0, &[]);
    let old_address_2 = &*old as *const Prepared as usize;
    let (mut w2, mut r2, _, mut port2) = rig();
    port2
        .install_initial_dsp_intent(setup.intent.stamp())
        .unwrap();
    send(&mut port2, old);
    // First poll consumes only the full old stamp; advance atomic fence before
    // polling, so even its queued Prepared cannot release the gate.
    port2.desire(stamp.revision).unwrap();
    assert_eq!(r2.prepare_initial_dsp(&setup, identity(1)), Ok(false));
    port2.desire_intent(stamp).unwrap();
    assert_eq!(r2.prepare_initial_dsp(&setup, identity(1)), Ok(false));
    let returned = port2.take_reply().unwrap();
    assert_eq!(returned.receipt.state, contract::DspState::Superseded);
    assert_eq!(
        &**returned.retired.as_ref().unwrap() as *const Prepared as usize,
        old_address_2
    );
    drop(returned);
    assert!(port2.submit(latest).is_ok());
    assert_eq!(r2.prepare_initial_dsp(&setup, identity(1)), Ok(true));
    publish(&mut w2, 1, 0, &[0.125; 64]);
    let mut out = Sink::new(64);
    crate::playback::pcm::assert_no_heap(|| r2.service(&mut out, 32, unity())).unwrap();
    assert!(
        replies(&mut port2)
            .iter()
            .any(|v| v.state == contract::DspState::Applied && v.revision == stamp.revision)
    );
    // Keep both actual original owners distinct; pointer address is never an ID.
    let _ = (&mut w, old_address);
}

#[test]
fn initial_dsp_refusal_is_current_bounded_and_does_not_release_to_flat() {
    let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    let setup = setup(&old);
    let (_, mut r, _, mut port) = rig();
    port.install_initial_dsp_intent(setup.intent.stamp())
        .unwrap();
    assert_eq!(
        port.reject_initial_dsp(
            setup.intent.stamp().revision,
            contract::DspReason::ResourceLimit
        ),
        Err(Error::Busy)
    );
    assert_eq!(r.prepare_initial_dsp(&setup, identity(1)), Ok(false));
    let newer = DspRevision::new(2).unwrap();
    port.desire(newer).unwrap();
    assert_eq!(
        port.reject_initial_dsp(
            setup.intent.stamp().revision,
            contract::DspReason::ResourceLimit
        ),
        Err(Error::Stale)
    );
    let mut stamp = setup.intent.stamp();
    stamp.revision = newer;
    port.desire_intent(stamp).unwrap();
    assert_eq!(r.prepare_initial_dsp(&setup, identity(1)), Ok(false));
    port.reject_initial_dsp(newer, contract::DspReason::NumericalAdmissionUnqualified)
        .unwrap();
    assert_eq!(
        r.prepare_initial_dsp(&setup, identity(1)),
        Err(Error::InitialDspRejected(
            contract::DspReason::NumericalAdmissionUnqualified
        ))
    );
    assert_eq!(r.submissions().content, 0);
    assert!(port.take_reply().is_none());
}

#[test]
fn initial_dsp_exact_actual_source_and_tuple_fences_refuse_before_service() {
    for wrong in 0..6 {
        let bank = prepared(1, 1, pcm::Precision::F64, -6.0, &[]);
        let mut setup = setup(&bank);
        if wrong == 0 {
            Arc::get_mut(&mut setup.facts)
                .unwrap()
                .expected_runtime_policy = Some(RuntimePolicyIdentity {
                policy_revision: std::num::NonZeroU32::new(1).unwrap(),
                runtime_set_sha256: [1; 32],
                decoder_policy_sha256: [2; 32],
            });
        }
        let (_, mut r, _, mut port) = rig();
        port.install_initial_dsp_intent(setup.intent.stamp())
            .unwrap();
        let mut candidate = bank;
        match wrong {
            1 => candidate.key.source.file_bytes += 1,
            2 => candidate.key.metadata_revision = std::num::NonZeroU64::new(99),
            3 => candidate.key.rate = 44100,
            4 => candidate.key.precision = pcm::Precision::F32,
            5 => candidate.key.profile_revision = ProfileRevision::new(99).unwrap(),
            _ => (),
        }
        send(&mut port, candidate);
        assert_eq!(
            r.prepare_initial_dsp(&setup, identity(1)),
            Err(Error::InitialDspRejected(contract::DspReason::Stale)),
            "fence{wrong}"
        );
        assert_eq!(r.submissions().content, 0);
        assert_eq!(
            port.take_reply().unwrap().receipt.state,
            contract::DspState::Rejected
        );
    }
}

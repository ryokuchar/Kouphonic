//! GPL-3.0-only. Provisional real-FLAC/SRC original Application, fake output only.
//! Child of Gate A harness: reuse its owned factory/lifecycle, no positive permit.
use super::*;
#[path = "eq_gate_b_controls_20261024.rs"]
mod controls;
fn configured(kind: &str) -> c::EqDocument {
    let mut d = match kind {
        "preamp" | "cuts" | "cuts-suppression" => profile(if kind == "preamp" {
            "preamp16"
        } else {
            "dense32"
        }),
        "applied" | "half" => profile("applied24"),
        _ => c::EqDocument::default(),
    };
    let id = d.active_profile_id;
    if matches!(
        kind,
        "suppression" | "half" | "single" | "cuts-suppression" | "mixed"
    ) {
        d = d
            .apply_action(&c::ProfileAction::SetSuppression {
                profile: id,
                enabled: true,
            })
            .unwrap();
    }
    if matches!(kind, "single" | "single-off" | "mixed" | "mixed-off") {
        d = d
            .apply_action(&c::ProfileAction::SetPreamp {
                profile: id,
                branch: c::PreampBranch::Applied,
                value: c::PreampDb::new(-3.).unwrap(),
            })
            .unwrap();
        for _ in 0..if kind.starts_with("mixed") { 32 } else { 1 } {
            d = d
                .apply_action(&c::ProfileAction::AddPoint { profile: id })
                .unwrap();
        }
        let points: Vec<_> = d
            .active_profile()
            .unwrap()
            .points
            .as_slice()
            .iter()
            .map(|p| p.id)
            .collect();
        for (i, point) in points.into_iter().enumerate() {
            for (field, value) in [
                (c::PointField::Frequency, 1000. + 20. * i as f64),
                (
                    c::PointField::Gain,
                    if kind.starts_with("single") {
                        3.
                    } else if i < 8 {
                        0.5
                    } else {
                        -0.25
                    },
                ),
                (c::PointField::Q, 0.707),
            ] {
                d = d
                    .apply_action(&c::ProfileAction::SetPoint {
                        profile: id,
                        point,
                        field,
                        value,
                    })
                    .unwrap();
            }
        }
        d = d
            .apply_action(&c::ProfileAction::SetEqEnabled {
                profile: id,
                enabled: true,
            })
            .unwrap();
    }
    d
}
fn record(
    f: &Case,
    fixtures: &Path,
    source: &str,
    case: &str,
    expected: u64,
    db: f64,
    bank: &str,
    volume: u8,
) -> serde_json::Value {
    let empty_native = source.ends_with("-0");
    // Return terminal failures promptly; classify each expected outcome below.
    let v = f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.worker_completed
                && (p.state == DeviceState::Ended
                    || p.failure.is_some()
                    || p.teardown_failure.is_some())
        })
    });
    let playback = v.playback.as_ref().unwrap();
    if empty_native {
        assert_eq!(playback.state, DeviceState::Error);
        assert!(matches!(
            playback.failure,
            Some(DeviceFailure::Source(
                crate::playback::PlaybackFailure::InvalidInput
            ))
        ));
        assert!(playback.output_stop_acknowledged && playback.teardown_failure.is_none());
        assert_eq!(playback.submitted_content_frames, 0);
        assert!(v.eq.applied.is_none());
        // Acquire may race source validation. Neither ownership order may write.
        let sessions = f.trace.sessions.lock().unwrap();
        assert!(sessions.len() <= 1);
        for s in sessions.iter() {
            let s = s.lock().unwrap();
            assert_eq!((s.submitted, s.starts, s.pre_eq.len()), (0, 0, 0));
        }
        return serde_json::json!({"case":case,"source":source,"expected_frames":0,"native_empty_timeline_refused":true,"failure":format!("{:?}",playback.failure),"clean_end":false,"output_acquires":sessions.len(),"initial_write":0,"Start":0,"Applied":false});
    }
    assert!(
        playback.failure.is_none() && playback.teardown_failure.is_none(),
        "{v:?}"
    );
    assert_eq!(playback.submitted_content_frames, expected);
    assert_eq!(playback.starvation_frames, 0);
    let sessions = f.trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let s = sessions[0].lock().unwrap();
    assert_eq!(s.pre_eq.len() as u64, expected * 2);
    if expected == 0 {
        assert_eq!(playback.state, DeviceState::Ended);
        assert_eq!(playback.duration_frames, Some(1));
        assert_eq!(playback.position_frames, 1);
        assert_eq!(s.starts, 0);
        assert!(s.samples.is_empty() && v.eq.applied.is_none());
        return serde_json::json!({"case":case,"source":source,"expected_frames":0,"empty_clean_end":true,"verified_source_extent":1,"terminal_source_position":playback.position_frames,"initial_write":0,"Start":0,"Applied":false});
    }
    let applied = v.eq.applied.as_ref().unwrap();
    assert!(applied.accepted_span.matches(&applied.key));
    assert_eq!(applied.key.precision, pcm::Precision::F32);
    assert_eq!(applied.key.source.stream.sample_rate, s.input_spec.rate);
    assert_eq!(
        applied.key.source.stream.native,
        crate::metadata::technical::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: if s.input_spec.rate == 96000 { 24 } else { 16 }
        }
    );
    let mut ordinal = 0;
    for (meta, offset, frames) in &s.pre_eq_spans {
        assert_eq!(meta.identity, applied.key.identity);
        assert_eq!(meta.rate, 48000);
        assert_eq!(meta.layout.mask(), 3);
        assert_eq!(meta.output_phase, pcm::Fraction::ZERO);
        assert_eq!(meta.output_span.start + *offset as u64, ordinal);
        assert_eq!(
            meta.source_frames_per_output_frame,
            pcm::Rational::new(u64::from(s.input_spec.rate), 48000).unwrap()
        );
        ordinal += *frames as u64;
    }
    assert_eq!(ordinal, expected);
    assert!(s.pre_eq.iter().all(|v| v.is_finite()));
    assert!(s.samples.len() >= s.pre_eq.len());
    assert!(s.samples.iter().all(|v| v.is_finite()));
    assert!(s.first_write < s.first_start && (expected <= 2400 || s.first_start < s.first_refill));
    assert_eq!(s.starts, 1);
    assert_eq!(s.render_allocations, 0);
    assert_eq!(s.render_requested_bytes, 0);
    let (limits, native) = s.resources.unwrap();
    assert_eq!(limits.slot_frames, 1200);
    assert_eq!(limits.prepared_bytes, 326400);
    assert_eq!(limits.prepared_frame_capacity, 20400);
    assert_eq!(native, 19200);
    let gain = v.eq.gains.applied().unwrap().facts();
    assert_eq!(gain.numerical().src_db, 6.);
    assert_eq!(gain.numerical().effective_db, db);
    let root = &f.root;
    fs::write(
        root.join("pre-eq-post-src.f32"),
        s.pre_eq
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(
        root.join("accepted-content.f32"),
        s.samples[..expected as usize * 2]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let config = crate::processing::ConversionConfig {
        source: s.input_spec,
        identity: applied.key.identity,
        output_rate: 48000,
        output_layout: pcm::Conventional::Stereo.layout(),
        encoding: pcm::Encoding::Float32,
        precision: s.decision.requested.precision,
        explicit_f64_stage: s.decision.requested.explicit_f64_stage,
        include_lfe: s.decision.requested.include_lfe,
        lossless_integer_decoder: true,
        // Conversion Plan does not own the independently authenticated render EQ.
        ordinary_eq: false,
        phase: crate::processing::FramePhase::ZERO,
        slot_frames: 1200,
        native_period_frames: 2400,
    };
    let plan = crate::processing::Plan::new(config).unwrap();
    let resources = plan.resources();
    assert_eq!(plan.representation(), pcm::Representation::F32);
    assert!(resources.src.taps > 0 && resources.filter_state_bytes > 0);
    serde_json::json!({"case":case,"source":source,"source_normalized_pcm":fixtures.join(format!("{source}.f32le")),"source_rate":s.input_spec.rate,"source_frames":s.input_spec.exact_presentation_total,"expected_frames":expected,"tap_frames":ordinal,"tap_kind":"attempted accepted-epoch post-SRC prepared content before EQ, complete positive content matches accepted writes","tap_spans":s.pre_eq_spans.iter().map(|(m,o,n)|serde_json::json!({"metadata":format!("{m:?}"),"identity_matches_applied":m.identity==applied.key.identity,"block_output_start":m.output_span.start,"offset":o,"frames":n})).collect::<Vec<_>>(),"applied_key":format!("{:?}",applied.key),"accepted_span":format!("{:?}",applied.accepted_span),"gain":format!("{gain:?}"),"db":db,"bank":bank,"volume":volume,"tap":root.join("pre-eq-post-src.f32"),"actual":root.join("accepted-content.f32"),"render_calls":s.render_calls,"render_allocations":s.render_allocations,"render_requested_bytes":s.render_requested_bytes,"slot_frames":limits.slot_frames,"pool_charge":limits.prepared_bytes,"native_staging":native,"conversion_reservations":format!("{resources:?}"),"first_write":s.first_write,"Start":s.first_start,"refill":s.first_refill,"provisional":true,"native_audio":false})
}
pub(crate) fn run() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        args.len() == 6
            && args[1] == "--run-gate-b-semantic"
            && args[2] == "--gate-b-fixtures"
            && args[4] == "--gate-b-output",
        "strict Gate B semantic arguments required before runtime/worker startup"
    );
    let fixtures = fs::canonicalize(&args[3]).unwrap();
    let base = fs::canonicalize(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("dev/target/playback-gate-b-implementation-20261024-r1"),
    )
    .unwrap();
    assert!(fixtures.starts_with(base));
    let output = PathBuf::from(&args[5]);
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    assert_eq!(output, root.join("data/report.json"));
    assert!(!root.join("data").exists() && !root.join("cases").exists());
    unsafe { crate::playback::runtime::initialize() };
    let runtime = crate::playback::runtime::get();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    assert_eq!(
        runtime.set_id(),
        "p4-abi2-r3-g1-flac-production-f3-20261018-ordinary-debug"
    );
    fs::create_dir(root.join("data")).unwrap();
    fs::create_dir(root.join("cases")).unwrap();
    let mut rows = Vec::new();
    for (rate, bits) in [(96000, 24), (44100, 16)] {
        for n in [
            0, 1, 2, 7, 146, 147, 148, 255, 256, 257, 511, 512, 513, 10001,
        ] {
            let source = format!("src-{rate}-{bits}-{n}");
            let case = format!("boundary-{rate}-{n}");
            println!("GATE_B start {case}");
            let f = start_settings(
                &root.join("cases").join(&case),
                &fixtures,
                &source,
                Settings {
                    eq: c::EqDocument::default(),
                    volume_percent: 100,
                    ..Default::default()
                },
                output::Mode::Normal,
            );
            let expected = n as u64 * 48000 / rate as u64;
            let row = record(&f, &fixtures, &source, &case, expected, 0., "flat", 100);
            f.finish(false);
            rows.push(row);
            fs::write(
                output.with_extension("partial.json"),
                serde_json::to_vec_pretty(&rows).unwrap(),
            )
            .unwrap();
        }
        for (kind, suffix, db, bank, volume) in [
            ("default", "", 0., "flat", 20),
            ("unavailable", "-unavailable", 0., "flat", 20),
            ("track", "-track-minus6", -6., "flat", 100),
            ("album", "-album-fallback-minus12", -12., "flat", 100),
            ("preamp", "", -6., "flat", 20),
            ("applied", "-track-minus6", -4., "flat", 67),
            ("suppression", "-suppression-plus6", -6., "flat", 100),
            ("half", "-known-half-peak", -4., "flat", 100),
            ("single", "-suppression-plus6", -9., "single", 100),
            ("single-off", "-suppression-plus6", 3., "single", 100),
            ("cuts", "", -6., "cuts32", 100),
            ("cuts-suppression", "", -6., "cuts32", 0),
            ("mixed", "-suppression-plus6", -10., "mixed32", 100),
            ("mixed-off", "-suppression-plus6", 3., "mixed32", 100),
        ] {
            let source = format!("src-{rate}-{bits}-10001{suffix}");
            let case = format!("gain-{rate}-{kind}");
            println!("GATE_B start {case}");
            let f = start_settings(
                &root.join("cases").join(&case),
                &fixtures,
                &source,
                Settings {
                    eq: configured(kind),
                    volume_percent: volume,
                    ..Default::default()
                },
                output::Mode::Normal,
            );
            let row = record(
                &f,
                &fixtures,
                &source,
                &case,
                10001 * 48000 / rate as u64,
                db,
                bank,
                volume,
            );
            f.finish(false);
            rows.push(row);
            fs::write(
                output.with_extension("partial.json"),
                serde_json::to_vec_pretty(&rows).unwrap(),
            )
            .unwrap();
        }
    }
    let negative = controls::run(&root.join("cases"), &fixtures);
    fs::write(&output,serde_json::to_vec_pretty(&serde_json::json!({"provisional_gate_b":true,"native_audio_or_gui":false,"cases":rows,"controls":negative,"all_original_owners_joined":true})).unwrap()).unwrap();
    println!("GATE_B complete {} original-owner cases", rows.len());
}

use super::*;

#[test]
fn defaults_round_trip_and_nonzero_identity_boundaries() {
    let doc = EqDocument::default();
    assert!(!doc.processing_bypassed);
    let json = serde_json::to_vec(&doc).unwrap();
    assert_eq!(serde_json::from_slice::<EqDocument>(&json).unwrap(), doc);
    let flat = &doc.profiles.as_slice()[0];
    assert_eq!(flat.name.as_str(), "Flat");
    assert!(!flat.enabled && !flat.suppress_boosts);
    assert_eq!(flat.rg_mode, ReplayGainMode::TrackFallbackAlbum);
    assert_eq!(flat.target_loudness.lufs(), -18);
    assert_eq!(flat.preamp_applied_db.get(), 0.0);
    assert_eq!(flat.preamp_without_db.get(), -10.0);
    assert!(flat.points.as_slice().is_empty());
    assert!(ProfileId::new(0).is_err());
    assert!(serde_json::from_str::<DocumentRevision>("0").is_err());
    assert_eq!(ProfileId::new(u64::MAX).unwrap().get(), u64::MAX);
    assert!(serde_json::from_str::<ProfileId>("18446744073709551616").is_err());
}

#[test]
fn processing_bypass_has_one_narrow_missing_field_rule_and_strict_present_values() {
    let document = EqDocument::default();
    let canonical = serde_json::to_string(&document).unwrap();
    let legacy = canonical.replace("\"processing_bypassed\":false,", "");
    assert_ne!(canonical, legacy);
    assert_eq!(
        serde_json::from_str::<EqDocument>(&legacy).unwrap(),
        document
    );
    for replacement in ["null", "0", "\"false\"", "[]", "{}"] {
        let malformed = canonical.replace(
            "\"processing_bypassed\":false",
            &format!("\"processing_bypassed\":{replacement}"),
        );
        assert!(serde_json::from_str::<EqDocument>(&malformed).is_err());
    }
    // Parse the real byte stream, never a JSON Value which collapses duplicates.
    let duplicate = canonical.replace(
        "\"processing_bypassed\":false",
        "\"processing_bypassed\":false,\"processing_bypassed\":false",
    );
    assert!(serde_json::from_str::<EqDocument>(&duplicate).is_err());
    let other_missing = legacy.replace("\"active_profile_id\":1,", "");
    assert_ne!(other_missing, legacy);
    assert!(serde_json::from_str::<EqDocument>(&other_missing).is_err());
}

#[test]
fn processing_intent_captures_global_bypass_without_mutating_profile_configuration() {
    let mut document = EqDocument::default();
    let profile_bytes = serde_json::to_vec(&document.profiles).unwrap();
    let active = document.active_profile_id;
    let live = ProcessingIntent::capture(&document, DspRevision::new(7).unwrap()).unwrap();
    let profile = document.active_profile().unwrap();
    assert!(!live.is_source_independent_passthrough(profile));
    document.processing_bypassed = true;
    document.revision = DocumentRevision::new(2).unwrap();
    let bypass = ProcessingIntent::capture(&document, DspRevision::new(8).unwrap()).unwrap();
    assert!(bypass.bypassed());
    assert!(bypass.is_source_independent_passthrough(document.active_profile().unwrap()));
    assert_ne!(bypass, live);
    assert_eq!(document.active_profile_id, active);
    assert_eq!(
        serde_json::to_vec(&document.profiles).unwrap(),
        profile_bytes
    );
    let mut mismatched = document.active_profile().unwrap().clone();
    mismatched.revision = ProfileRevision::new(2).unwrap();
    assert!(!bypass.is_source_independent_passthrough(&mismatched));
    let encoded = serde_json::to_vec(&document).unwrap();
    assert!(
        serde_json::from_slice::<EqDocument>(&encoded)
            .unwrap()
            .processing_bypassed
    );
}

fn processing_write_identity() -> pcm::Identity {
    pcm::Identity {
        source: 11,
        stream: 0,
        source_generation: 2,
        session: 3,
        spec_revision: 1,
        output_epoch: 4,
        device_generation: 5,
        settings_revision: 1,
        segment: 6,
        handoff_ticket: 0,
    }
}

#[test]
fn processing_observation_requires_nonempty_content_inside_the_whole_native_extent() {
    use std::num::NonZeroU64 as N;
    let identity = processing_write_identity();
    let id = NativeTransactionId::new(N::new(4).unwrap(), N::new(5).unwrap(), N::new(1).unwrap());
    let extent = NativeTransactionExtent::new(
        id,
        pcm::FrameSpan {
            start: 100,
            frames: 9600,
        },
    )
    .unwrap();
    let content = ContentWriteSpan::new(
        extent,
        identity,
        pcm::FrameSpan {
            start: 100,
            frames: 400,
        },
        pcm::FrameSpan {
            start: 0,
            frames: 400,
        },
    )
    .unwrap();
    assert_eq!(content.transaction(), id);
    for (physical, output) in [
        (
            pcm::FrameSpan {
                start: 100,
                frames: 0,
            },
            pcm::FrameSpan {
                start: 0,
                frames: 0,
            },
        ),
        (
            pcm::FrameSpan {
                start: 99,
                frames: 1,
            },
            pcm::FrameSpan {
                start: 0,
                frames: 1,
            },
        ),
        (
            pcm::FrameSpan {
                start: 9699,
                frames: 2,
            },
            pcm::FrameSpan {
                start: 0,
                frames: 2,
            },
        ),
        (
            pcm::FrameSpan {
                start: 100,
                frames: 2,
            },
            pcm::FrameSpan {
                start: 0,
                frames: 1,
            },
        ),
        (
            pcm::FrameSpan {
                start: 100,
                frames: 2,
            },
            pcm::FrameSpan {
                start: u64::MAX,
                frames: 2,
            },
        ),
    ] {
        assert!(ContentWriteSpan::new(extent, identity, physical, output).is_err());
    }
    let mut foreign = identity;
    foreign.device_generation += 1;
    assert!(
        ContentWriteSpan::new(
            extent,
            foreign,
            pcm::FrameSpan {
                start: 100,
                frames: 1
            },
            pcm::FrameSpan {
                start: 0,
                frames: 1
            }
        )
        .is_err()
    );
    assert!(
        NativeTransactionExtent::new(
            id,
            pcm::FrameSpan {
                start: u64::MAX,
                frames: 1
            }
        )
        .is_err()
    );
    let mut document = EqDocument::default();
    document.processing_bypassed = true;
    let intent = ProcessingIntent::capture(&document, DspRevision::new(1).unwrap()).unwrap();
    let rep = RepresentationIncarnation::new(N::new(1).unwrap());
    let serial = SourceBindingSerial::new(1).unwrap();
    let transition = ProcessingWriteObservation::new(
        content,
        intent,
        rep,
        serial,
        ProcessingSpanPhase::Transitioning {
            from: ProcessingMode::Filtered,
            to: ProcessingMode::Bypassed,
        },
    )
    .unwrap();
    assert_ne!(
        transition.phase(),
        ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Bypassed)
    );
    assert!(
        ProcessingWriteObservation::new(
            content,
            intent,
            rep,
            serial,
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered)
        )
        .is_err()
    );
}

#[test]
fn master_incarnation_requires_native_precision_facts_and_preserves_remaining_ramp() {
    use processing::MasterIncarnationFacts;
    use std::num::NonZeroU64 as N;
    let facts = MasterIncarnationFacts {
        id: MasterIncarnationId::new(N::new(1).unwrap()),
        identity: processing_write_identity(),
        representation: RepresentationIncarnation::new(N::new(2).unwrap()),
        source_binding: SourceBindingSerial::new(2).unwrap(),
        command_revision: N::new(9).unwrap(),
        precision: pcm::Precision::F32,
        actual_anchor: 0.5,
        target: 0.25,
        remaining_output_frames: 137,
        boundary_output_ordinal: 400,
    };
    let incarnation = MasterIncarnation::from_render_facts(facts).unwrap();
    assert_eq!(incarnation.remaining_output_frames(), 137);
    assert_eq!(incarnation.boundary_output_ordinal(), 400);
    assert_eq!(incarnation.command_revision().get(), 9);
    assert!(
        MasterIncarnation::from_render_facts(MasterIncarnationFacts {
            actual_anchor: 1.0 / 3.0,
            ..facts
        })
        .is_err()
    );
    assert!(
        MasterIncarnation::from_render_facts(MasterIncarnationFacts {
            target: f64::NAN,
            ..facts
        })
        .is_err()
    );
    assert!(
        MasterIncarnation::from_render_facts(MasterIncarnationFacts {
            precision: pcm::Precision::F64,
            actual_anchor: 1.0 / 3.0,
            ..facts
        })
        .is_ok()
    );
}

#[test]
fn new_profile_replaygain_requires_processing_while_explicit_neutral_remains_passthrough() {
    let doc = EqDocument::default();
    let blank = doc.profiles.as_slice()[0].clone();
    assert!(!blank.enabled && blank.points.as_slice().is_empty());
    assert!(!blank.is_source_independent_passthrough());
    // A neutral test fixture must state its Disabled premise explicitly. New
    // profile defaults cannot confer neutral or qualified processing admission.
    let mut neutral = blank.clone();
    neutral.rg_mode = ReplayGainMode::Disabled;
    assert!(!neutral.is_source_independent_passthrough());
    neutral.preamp_without_db = PreampDb::new(0.0).unwrap();
    assert!(neutral.is_source_independent_passthrough());
    neutral.preamp_applied_db = PreampDb::new(-7.0).unwrap();
    neutral.target_loudness = TargetLoudness::Minus23Lufs;
    assert!(neutral.is_source_independent_passthrough());
    neutral.preamp_without_db = PreampDb::new(1.0).unwrap();
    assert!(!neutral.is_source_independent_passthrough());
    neutral.preamp_without_db = PreampDb::new(0.0).unwrap();
    neutral.suppress_boosts = true;
    assert!(!neutral.is_source_independent_passthrough());
    for mode in [
        ReplayGainMode::Track,
        ReplayGainMode::Album,
        ReplayGainMode::TrackFallbackAlbum,
        ReplayGainMode::AlbumFallbackTrack,
    ] {
        let mut profile = blank.clone();
        profile.rg_mode = mode;
        assert!(!profile.is_source_independent_passthrough());
    }
    assert_eq!(ReplayGainMode::default(), ReplayGainMode::Disabled);
}

#[test]
fn persisted_replaygain_modes_require_explicit_unchanged_wire_values() {
    let doc = EqDocument::default();
    let template = serde_json::to_value(&doc.profiles.as_slice()[0]).unwrap();
    for (wire, mode) in [
        ("track", ReplayGainMode::Track),
        ("album", ReplayGainMode::Album),
        ("track_fallback_album", ReplayGainMode::TrackFallbackAlbum),
        ("album_fallback_track", ReplayGainMode::AlbumFallbackTrack),
        ("disabled", ReplayGainMode::Disabled),
    ] {
        let mut value = template.clone();
        value["rg_mode"] = wire.into();
        let restored: EqProfile = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(restored.rg_mode, mode);
        assert_eq!(serde_json::to_value(restored).unwrap(), value);
    }
    let mut missing = template.clone();
    missing.as_object_mut().unwrap().remove("rg_mode");
    assert!(serde_json::from_value::<EqProfile>(missing).is_err());
    for bad in [serde_json::Value::Null, "unknown".into()] {
        let mut value = template.clone();
        value["rg_mode"] = bad;
        assert!(serde_json::from_value::<EqProfile>(value).is_err());
    }
}

#[test]
fn bounded_sequences_reject_capacity_plus_one_without_mutating_full_value() {
    let mut full = BoundedVec::<u8, MAX_PROFILES>::new(vec![1; MAX_PROFILES]).unwrap();
    assert_eq!(full.try_push(2), Err(ContractError::Capacity));
    assert_eq!(full.as_slice(), &[1; MAX_PROFILES]);
    let json = serde_json::to_string(&vec![1u8; MAX_POINTS]).unwrap();
    assert_eq!(
        serde_json::from_str::<BoundedVec<u8, MAX_POINTS>>(&json)
            .unwrap()
            .as_slice()
            .len(),
        MAX_POINTS
    );
    let json = serde_json::to_string(&vec![1u8; MAX_POINTS + 1]).unwrap();
    assert!(serde_json::from_str::<BoundedVec<u8, MAX_POINTS>>(&json).is_err());
}

#[test]
fn profile_name_unicode_and_scalar_serialization_ranges() {
    assert_eq!(ProfileName::new("  Sound  ").unwrap().as_str(), "Sound");
    assert!(ProfileName::new(&"🎵".repeat(64)).is_ok());
    assert!(ProfileName::new(&"🎵".repeat(65)).is_err());
    assert!(ProfileName::new("bad\0name").is_err());
    assert!(ProfileName::new("bad\nname").is_err());
    assert!(ProfileName::new(" ").is_err());
    assert!(serde_json::from_str::<ProfileName>("\" Flat\"").is_err());
    for value in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        19.999,
        20000.001,
    ] {
        assert!(FrequencyHz::new(value).is_err());
    }
    assert!(FrequencyHz::new(20.0).is_ok());
    assert!(FrequencyHz::new(20000.0).is_ok());
    assert!(serde_json::from_str::<QualityFactor>("0.099").is_err());
    assert!(SamplePeak::new(0.0).is_err());
    assert!(SamplePeak::new(100.0).is_ok());
    assert!(ClassicGainDb::new(60.001).is_err());
    assert_eq!(R128Gain(i16::MIN).db(), -128.0);
    assert_eq!(R128Gain(i16::MAX).db(), 127.99609375);
}

#[test]
fn profile_point_precision_and_required_fields_survive_serde() {
    let mut doc = EqDocument::default();
    let mut profiles = doc.profiles.into_vec();
    let frequency = 1000.1234567891234;
    profiles[0]
        .points
        .try_push(EqPoint {
            id: PointId::new(1).unwrap(),
            frequency_hz: FrequencyHz::new(frequency).unwrap(),
            gain_db: PointGainDb::new(-0.123456789123456).unwrap(),
            q: QualityFactor::new(1.234567891234).unwrap(),
        })
        .unwrap();
    doc.profiles = BoundedVec::new(profiles).unwrap();
    let json = serde_json::to_vec(&doc).unwrap();
    let restored: EqDocument = serde_json::from_slice(&json).unwrap();
    assert_eq!(
        restored.profiles.as_slice()[0].points.as_slice()[0]
            .frequency_hz
            .get()
            .to_bits(),
        frequency.to_bits()
    );
    let mut value = serde_json::to_value(&doc).unwrap();
    value.as_object_mut().unwrap().remove("active_profile_id");
    assert!(serde_json::from_value::<EqDocument>(value).is_err());
    let mut value = serde_json::to_value(&doc).unwrap();
    value["unexpected"] = true.into();
    assert!(serde_json::from_value::<EqDocument>(value).is_err());
}

fn facts() -> technical::Facts {
    technical::Facts {
        format_revision: technical::FORMAT_REVISION,
        object_key: vec![1; 40],
        file_bytes: 1000,
        modified_ns: 9,
        stream: technical::Stream {
            backend: technical::Backend::Symphonia,
            container: technical::Container::Wave,
            codec: technical::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48000,
            channel_mask: 3,
            native: technical::Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: technical::TotalKind::Exact,
            total_frames: Some(100),
            trim: technical::Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    }
}

#[test]
fn source_and_header_facts_require_complete_matching_identity() {
    let facts = facts();
    let source = SourceVersion::from_facts(&facts).unwrap();
    assert!(source.matches_facts(&facts));
    let mut changed = facts.clone();
    changed.stream.stream_id += 1;
    assert!(!source.matches_facts(&changed));
    let policy = RuntimePolicyIdentity {
        policy_revision: std::num::NonZeroU32::new(1).unwrap(),
        runtime_set_sha256: [1; 32],
        decoder_policy_sha256: [2; 32],
    };
    let mut header = HeaderGainFacts {
        source: source.clone(),
        output_gain_q78: 1536,
        application: HeaderApplication::Unqualified,
        policy,
    };
    assert!(!header.qualifies(&source, policy, 1536));
    header.application = HeaderApplication::AppliedOnce;
    assert!(header.qualifies(&source, policy, 1536));
    assert!(!header.qualifies(&source, policy, 0));
    let mut changed_policy = policy;
    changed_policy.runtime_set_sha256[0] ^= 1;
    assert!(!header.qualifies(&source, changed_policy, 1536));
    assert!(!header.qualifies(&SourceVersion::from_facts(&changed).unwrap(), policy, 1536));
}

#[test]
fn encoded_loudness_accepts_exact_limit_and_rejects_empty_and_oversize() {
    let encoded = EncodedLoudness::from_slice(&[7; MAX_LOUDNESS_BYTES]).unwrap();
    assert_eq!(encoded.as_bytes(), &[7; MAX_LOUDNESS_BYTES]);
    assert_eq!(EncodedLoudness::from_slice(&[]), Err(ContractError::Empty));
    assert_eq!(
        EncodedLoudness::from_slice(&[7; MAX_LOUDNESS_BYTES + 1]),
        Err(ContractError::Capacity)
    );
}

#[test]
fn captured_snapshot_requires_current_source_revision_and_record_version() {
    let source = SourceVersion::from_facts(&facts()).unwrap();
    let empty = ClassicScope {
        gain: LoudnessKey::Missing,
        peak: LoudnessKey::Missing,
        peak_basis: PeakBasis::Unknown,
    };
    let mut captured = CapturedLoudness {
        track: TrackId::new(1).unwrap(),
        source: source.clone(),
        metadata_revision: NonZeroU64::new(1),
        availability: LoudnessAvailability::Available,
        snapshot: Some(LoudnessSnapshot {
            record_version: LOUDNESS_RECORD_VERSION,
            parser_policy: std::num::NonZeroU32::new(1).unwrap(),
            source,
            track: empty,
            album: empty,
            r128_track: LoudnessKey::Missing,
            r128_album: LoudnessKey::Missing,
            opus_header_q78: None,
            observed_header_policy: None,
        }),
    };
    assert!(captured.current_snapshot().is_some());
    captured.availability = LoudnessAvailability::Stale;
    assert!(captured.current_snapshot().is_none());
    captured.availability = LoudnessAvailability::Available;
    captured.snapshot.as_mut().unwrap().source.modified_ns += 1;
    assert!(captured.current_snapshot().is_none());
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    captured.snapshot.as_mut().unwrap().record_version += 1;
    assert!(captured.current_snapshot().is_none());
    captured.snapshot.as_mut().unwrap().record_version = LOUDNESS_RECORD_VERSION;
    captured.metadata_revision = None;
    assert!(captured.current_snapshot().is_none());
}

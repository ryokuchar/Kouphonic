// GPL-3.0-only. Real resolver/compiler facts through immutable display snapshots.

fn availability_facts(capture: &c::CapturedLoudness, mode: c::ReplayGainMode) -> EqGainFacts {
    let selection = loudness::resolve_gain(
        &profile(mode, c::TargetLoudness::Minus18Lufs),
        capture,
        None,
        None,
    );
    let numbers = numerical(&selection, true);
    EqGainFacts::from_prepared(selection, numbers, &capture.source, None, None).unwrap()
}

#[test]
fn gain_availability_preserves_unknown_partial_failed_stale_and_unsupported() {
    let source = source(false);
    for availability in [
        c::LoudnessAvailability::Missing,
        c::LoudnessAvailability::Partial,
        c::LoudnessAvailability::Failed,
        c::LoudnessAvailability::Stale,
        c::LoudnessAvailability::Unsupported,
    ] {
        // Even retained last-good values must not become current selected gain.
        let mut capture = captured(&source, Some(-7.0), Some(0.5), false);
        capture.availability = availability;
        let facts = availability_facts(&capture, c::ReplayGainMode::TrackFallbackAlbum);
        assert_eq!(
            facts.selection().availability,
            c::GainAvailability::MetadataUnavailable(availability)
        );
        assert!(facts.selection().selected.is_none());
        assert_eq!(
            facts.selection().preamp_branch,
            c::PreampBranch::WithoutGain
        );
        assert_eq!(facts.selection().requested_db, -3.0);
        assert_eq!(facts.numerical().requested_db, -3.0);
        assert_eq!(facts.numerical().effective_db, -3.0);
        assert!(!facts.numerical().peak_known);
        let key = key(&source, 1);
        let mut projection = EqGainProjection::default();
        let candidate = projection.set_candidate(key.clone(), facts.clone());
        let accepted = projection.accept_candidate(&key, span(1, 0, 32)).unwrap();
        assert_eq!(candidate.facts(), &facts);
        assert_eq!(accepted.facts(), &facts);
        assert!(candidate.accepted_span().is_none());
        assert_eq!(accepted.accepted_span(), Some(span(1, 0, 32)));
        let copied = projection.clone();
        assert!(Arc::ptr_eq(copied.applied().unwrap(), &accepted));
    }
}

#[test]
fn gain_availability_does_not_call_invalid_snapshot_or_parser_policy_absent() {
    let source = source(false);
    let base = captured(&source, Some(-7.0), Some(0.5), false);
    for fault in 0..5 {
        let mut capture = base.clone();
        match fault {
            0 => capture.snapshot = None,
            1 => capture.metadata_revision = None,
            2 => capture.snapshot.as_mut().unwrap().source.modified_ns += 1,
            3 => capture.snapshot.as_mut().unwrap().record_version += 1,
            _ => capture.snapshot.as_mut().unwrap().parser_policy = NonZeroU32::new(99).unwrap(),
        }
        let facts = availability_facts(&capture, c::ReplayGainMode::Track);
        assert_eq!(
            facts.selection().availability,
            if fault == 4 {
                c::GainAvailability::ParserPolicyUnsupported
            } else {
                c::GainAvailability::SnapshotUnavailable
            }
        );
        assert!(facts.selection().selected.is_none());
        assert_eq!(facts.selection().requested_db, -3.0);
        assert!(!facts.numerical().peak_known);
    }
}

#[test]
fn gain_availability_keeps_absence_invalid_conflict_ambiguity_and_valid_fallback_distinct() {
    let source = source(false);
    let base = captured(&source, Some(0.0), Some(0.5), false);
    let valid = base.snapshot.as_ref().unwrap().track;
    let provenance = match valid.gain {
        c::LoudnessKey::Valid { provenance, .. } => provenance,
        _ => unreachable!(),
    };
    for (gain, reason) in [
        (c::LoudnessKey::Missing, None),
        (
            c::LoudnessKey::Invalid {
                reason: c::LoudnessReason::Malformed,
                provenance,
            },
            Some(c::LoudnessReason::Malformed),
        ),
        (
            c::LoudnessKey::Conflict { provenance },
            Some(c::LoudnessReason::Conflict),
        ),
        (
            c::LoudnessKey::Unsupported {
                reason: c::LoudnessReason::AmbiguousStream,
                provenance: None,
            },
            Some(c::LoudnessReason::AmbiguousStream),
        ),
        (
            c::LoudnessKey::Unsupported {
                reason: c::LoudnessReason::UnsupportedCarrier,
                provenance: None,
            },
            Some(c::LoudnessReason::UnsupportedCarrier),
        ),
    ] {
        let mut capture = base.clone();
        capture.snapshot.as_mut().unwrap().track.gain = gain;
        let facts = availability_facts(&capture, c::ReplayGainMode::TrackFallbackAlbum);
        assert_eq!(facts.selection().availability, c::GainAvailability::Ready);
        assert!(facts.selection().selected.is_none());
        assert_eq!(facts.selection().diagnostics.as_slice(), reason.as_slice());
        assert_eq!(facts.selection().requested_db, -3.0);
        assert_eq!(facts.numerical().effective_db, -3.0);

        // The same first-scope problem still permits the existing valid fallback.
        for (mode, expected_scope) in [
            (c::ReplayGainMode::TrackFallbackAlbum, c::GainScope::Album),
            (c::ReplayGainMode::AlbumFallbackTrack, c::GainScope::Track),
        ] {
            let mut fallback = capture.clone();
            let snapshot = fallback.snapshot.as_mut().unwrap();
            if expected_scope == c::GainScope::Album {
                snapshot.album = valid;
            } else {
                snapshot.album = snapshot.track;
                snapshot.track = valid;
            }
            let facts = availability_facts(&fallback, mode);
            let selected = facts.selection().selected.unwrap();
            assert_eq!(selected.scope, expected_scope);
            assert_eq!(selected.raw_db, 0.0, "valid zero remains selected");
            assert_eq!(selected.matching_peak.unwrap().get(), 0.5);
            assert_eq!(facts.selection().preamp_branch, c::PreampBranch::Applied);
            assert_eq!(facts.selection().requested_db, 2.0);
            assert_eq!(facts.selection().diagnostics.as_slice(), reason.as_slice());
            assert_eq!(facts.numerical().requested_db, 2.0);
            assert!(facts.numerical().peak_known);
        }
    }
    let mut capture = base;
    capture.availability = c::LoudnessAvailability::Partial;
    let off = availability_facts(&capture, c::ReplayGainMode::Disabled);
    assert_eq!(off.selection().availability, c::GainAvailability::Disabled);
    assert_eq!(off.selection().requested_db, -3.0);
}

// GPL-3.0-only. Formatter and UI fence controls; private I/M snapshots are not forged.
use super::*;
use crate::ui::{eq_binding, eq_editor, eq_graph, eq_graph_binding_tests};

fn fixture() -> (EditorViewModel, GainSelection, GainResolution) {
    let p = eq_graph::tests::publication(
        &[(1000., 6., 1.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    let (mut view, _) = eq_graph_binding_tests::graph_receipt_fixture(p, 1);
    let actual = view.applied.as_ref().unwrap();
    let profile = &actual.profile;
    let selection = GainSelection {
        requested_mode: profile.rg_mode,
        availability: GainAvailability::Ready,
        target: profile.target_loudness,
        selected: Some(SelectedGain {
            scheme: GainScheme::R128,
            scope: GainScope::Track,
            provenance: KeyProvenance {
                carrier: Carrier::OpusTags,
                association: CarrierAssociation::SelectedStream,
                occurrences: 1,
            },
            raw_db: 0.,
            target_correction_db: 0.,
            matching_peak: None,
        }),
        preamp_branch: PreampBranch::Applied,
        preamp_db: profile.preamp_applied_db,
        requested_db: 0.1,
        diagnostics: BoundedVec::new(vec![]).unwrap(),
    };
    view.dsp = Some(DspReply {
        key: actual.key.clone(),
        state: DspState::Prepared,
        accepted_span: None,
        reason: None,
    });
    (
        view,
        selection,
        GainResolution {
            requested_db: 0.1,
            peak_db: 0.,
            eq_db: 6.,
            matrix_db: 0.,
            src_db: 0.,
            headroom_db: 6.,
            reduction_db: 6.1,
            effective_db: -6.,
            peak_known: false,
        },
    )
}
#[test]
fn gain_canonical_formatter_distinguishes_r128_zero_disabled_missing_peak_and_gain_terms() {
    let (mut view, mut selection, g) = fixture();
    let profile = &view.saved.profiles.as_slice()[0];
    let key = &view.dsp.as_ref().unwrap().key;
    assert!(valid(profile, &selection, g));
    let text = describe(
        "Candidate (Prepared; not Applied)",
        profile,
        key,
        &selection,
        g,
        EqHeaderGainStatus::Qualified { q78: 1536 },
    );
    for needle in [
        "Selected R128 Track",
        "raw G +0.000000",
        "reference -23 LUFS",
        "Peak unknown; assuming 1",
        "E +6.000000",
        "M +0.000000",
        "X +0.000000",
        "H +6.000000",
        "S 6.100000",
        "effective A -6.000000",
        "Decoder header +6.000000 dB applied once; not added again by host",
    ] {
        assert!(text.contains(needle), "missing {needle}: {text}");
    }
    selection.selected.as_mut().unwrap().matching_peak = Some(SamplePeak::new(0.5).unwrap());
    assert!(
        !valid(profile, &selection, g),
        "R128 cannot borrow a classic peak"
    );
    selection.selected = None;
    selection.preamp_branch = PreampBranch::WithoutGain;
    selection.preamp_db = profile.preamp_without_db;
    selection.requested_db = 0.;
    let numerical = GainResolution {
        requested_db: 0.,
        reduction_db: 6.,
        effective_db: -6.,
        ..g
    };
    let text = describe(
        "Candidate",
        profile,
        key,
        &selection,
        numerical,
        EqHeaderGainStatus::Unqualified,
    );
    assert!(text.contains("No selected optional gain; no G/C applied"));
    assert!(text.contains("Opus decoder header-gain accounting unqualified"));
    let mut profile = profile.clone();
    profile.rg_mode = ReplayGainMode::Disabled;
    selection.requested_mode = ReplayGainMode::Disabled;
    view.saved.profiles = BoundedVec::new(vec![profile.clone()]).unwrap();
    let text = describe(
        "Applied",
        &profile,
        key,
        &selection,
        numerical,
        EqHeaderGainStatus::Qualified { q78: 1536 },
    );
    assert!(text.contains("Optional gain Disabled; no G/C applied"));
    assert!(text.contains("Decoder header +6.000000 dB applied once"));
    assert!(!text.contains("Selected R128"));
}
#[test]
fn gain_canonical_classic_formatter_keeps_matching_peak_and_reference_separate_from_r128() {
    let (view, mut selection, g) = fixture();
    let profile = &view.saved.profiles.as_slice()[0];
    let key = &view.dsp.as_ref().unwrap().key;
    selection.selected = Some(SelectedGain {
        scheme: GainScheme::ClassicReplayGain,
        scope: GainScope::Track,
        provenance: KeyProvenance {
            carrier: Carrier::Id3v2 { major: 4 },
            association: CarrierAssociation::FileContainer,
            occurrences: 2,
        },
        raw_db: -7.,
        target_correction_db: -5.,
        matching_peak: Some(SamplePeak::new(0.5).unwrap()),
    });
    selection.requested_db = -11.9;
    let numerical = GainResolution {
        requested_db: -11.9,
        peak_db: -6.020599913279624,
        reduction_db: 0.,
        effective_db: -11.9,
        peak_known: true,
        ..g
    };
    assert!(valid(profile, &selection, numerical));
    let text = describe(
        "Candidate",
        profile,
        key,
        &selection,
        numerical,
        EqHeaderGainStatus::NotOpus,
    );
    for needle in [
        "Selected ClassicReplayGain Track",
        "reference -18 LUFS",
        "target -23 LUFS",
        "C -5.000000",
        "Matching sample peak 0.500000",
        "effective A -11.900000",
        "No Opus header gain",
    ] {
        assert!(text.contains(needle), "missing {needle}: {text}");
    }
    assert!(!text.contains("Selected R128"));
    assert!(!text.contains("Peak unknown"));
}

#[test]
fn gain_availability_brief_never_calls_unknown_or_rejected_metadata_absent() {
    let (view, mut selection, g) = fixture();
    let profile = &view.saved.profiles.as_slice()[0];
    selection.selected = None;
    for (availability, expected) in [
        (
            GainAvailability::MetadataUnavailable(LoudnessAvailability::Missing),
            "Gain metadata unknown",
        ),
        (
            GainAvailability::MetadataUnavailable(LoudnessAvailability::Partial),
            "Gain metadata partial",
        ),
        (
            GainAvailability::MetadataUnavailable(LoudnessAvailability::Failed),
            "Gain metadata read failed",
        ),
        (
            GainAvailability::MetadataUnavailable(LoudnessAvailability::Stale),
            "Gain metadata stale",
        ),
        (
            GainAvailability::MetadataUnavailable(LoudnessAvailability::Unsupported),
            "Gain metadata unsupported",
        ),
        (
            GainAvailability::SnapshotUnavailable,
            "Gain snapshot unavailable or stale",
        ),
        (
            GainAvailability::ParserPolicyUnsupported,
            "Gain parser policy unsupported",
        ),
        (GainAvailability::Disabled, "ReplayGain off"),
    ] {
        selection.availability = availability;
        let text = brief(
            "Saved gain",
            profile,
            &selection,
            g,
            EqHeaderGainStatus::NotOpus,
        );
        assert!(text.contains(expected), "{text}");
        assert!(!text.contains("No gain tag"), "{text}");
    }
    selection.availability = GainAvailability::Ready;
    for reason in [
        LoudnessReason::Malformed,
        LoudnessReason::Conflict,
        LoudnessReason::AmbiguousStream,
        LoudnessReason::UnsupportedCarrier,
        LoudnessReason::HeaderAccountingUnqualified,
    ] {
        selection.diagnostics = BoundedVec::new(vec![reason]).unwrap();
        let text = brief(
            "Applied",
            profile,
            &selection,
            g,
            EqHeaderGainStatus::NotOpus,
        );
        assert!(text.contains("No usable gain tag"), "{text}");
        assert!(text.contains(&format!("{reason:?}")), "{text}");
        assert!(!text.contains("No gain tag"), "{text}");
    }
    selection.diagnostics = BoundedVec::default();
    let absent = brief(
        "Saved gain",
        profile,
        &selection,
        g,
        EqHeaderGainStatus::NotOpus,
    );
    assert!(
        absent.contains("No gain tag for requested scope"),
        "{absent}"
    );
}

#[test]
fn gain_availability_brief_preserves_valid_zero_and_track_album_fallback_labels() {
    let (view, mut selection, g) = fixture();
    let profile = &view.saved.profiles.as_slice()[0];
    selection.selected.as_mut().unwrap().scheme = GainScheme::ClassicReplayGain;
    selection.diagnostics = BoundedVec::new(vec![LoudnessReason::Conflict]).unwrap();
    for scope in [GainScope::Track, GainScope::Album] {
        selection.selected.as_mut().unwrap().scope = scope;
        let text = brief(
            "Applied",
            profile,
            &selection,
            g,
            EqHeaderGainStatus::NotOpus,
        );
        assert!(
            text.contains(&format!("{scope:?} ReplayGain +0.00 dB")),
            "{text}"
        );
        assert!(
            text.contains("Conflict"),
            "fallback diagnostic survives: {text}"
        );
        assert!(!text.contains("No gain tag"), "{text}");
        assert!(!text.contains("No usable gain tag"), "{text}");
    }
}

#[test]
fn gain_canonical_key_fences_keep_deleted_applied_and_reject_stale_source_or_span() {
    let (mut view, _, _) = fixture();
    let key = view.dsp.as_ref().unwrap().key.clone();
    let span = view.applied.as_ref().unwrap().accepted_span;
    assert!(candidate_profile(&view, &key, None).is_some());
    assert!(candidate_profile(&view, &key, Some(span)).is_none());
    assert!(applied_profile(&view, &key, Some(span)).is_some());
    let mut stale = key.clone();
    stale.metadata_revision = std::num::NonZeroU64::new(99);
    assert!(candidate_profile(&view, &stale, None).is_none());
    assert!(applied_profile(&view, &stale, Some(span)).is_none());
    let mut replacement = view.saved.profiles.as_slice()[0].clone();
    replacement.id = ProfileId::new(2).unwrap();
    view.saved.profiles = BoundedVec::new(vec![replacement.clone()]).unwrap();
    view.saved.active_profile_id = replacement.id;
    view.saved.revision = DocumentRevision::new(2).unwrap();
    assert!(candidate_profile(&view, &key, None).is_none());
    assert!(
        applied_profile(&view, &key, Some(span)).is_some(),
        "canonical deleted applied profile stays independent"
    );
    let mut altered = span;
    altered.span.frames += 1;
    assert!(applied_profile(&view, &key, Some(altered)).is_none());
}
#[test]
fn gain_canonical_unavailable_projection_is_idle_hidden_and_never_claims_applied() {
    use slint::ComponentHandle;
    let view = crate::ui::tests::isolated_component();
    let binding = eq_binding::Binding::attach(&view, OperationToken::new(1).unwrap(), |_| {
        eq_editor::Admission::Accepted
    });
    let (owner, _, _) = fixture();
    binding.publish(owner, None);
    let facts = EqGainProjection::default();
    binding.publish_gain(&facts);
    assert_eq!(binding.gain_formats(), 0);
    view.invoke_eq_open();
    assert_eq!(binding.gain_formats(), 1);
    let cold = binding.graph_counters();
    for _ in 0..20 {
        binding.publish_gain(&facts);
    }
    assert_eq!(binding.gain_formats(), 1);
    assert_eq!(binding.graph_counters(), cold);
    assert!(
        view.get_eq_gain_status()
            .contains("Applied gain unavailable")
    );
    view.invoke_eq_close();
    binding.publish_gain(&facts);
    assert_eq!(binding.gain_formats(), 1);
    view.hide().unwrap();
}

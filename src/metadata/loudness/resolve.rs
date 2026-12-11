use crate::eq_contract::*;

/// Pure scope-first candidate selection. Actual decoder evidence is supplied by
/// the prepared source owner; a stored policy never qualifies the current decoder.
pub fn resolve_gain(
    profile: &EqProfile,
    captured: &CapturedLoudness,
    actual_header: Option<&HeaderGainFacts>,
    actual_policy: Option<RuntimePolicyIdentity>,
) -> GainSelection {
    let mut result = GainSelection {
        requested_mode: profile.rg_mode,
        availability: GainAvailability::Disabled,
        target: profile.target_loudness,
        selected: None,
        preamp_branch: PreampBranch::WithoutGain,
        preamp_db: profile.preamp_without_db,
        requested_db: profile.preamp_without_db.get(),
        diagnostics: BoundedVec::default(),
    };
    let note = |r: &mut GainSelection, reason| {
        let _ = r.diagnostics.try_push(reason);
    };
    if profile.rg_mode == ReplayGainMode::Disabled {
        return result;
    }
    if captured.availability != LoudnessAvailability::Available {
        result.availability = GainAvailability::MetadataUnavailable(captured.availability);
        return result;
    }
    result.availability = GainAvailability::SnapshotUnavailable;
    let Some(snapshot) = captured.current_snapshot() else {
        return result;
    };
    result.availability = GainAvailability::ParserPolicyUnsupported;
    if snapshot.parser_policy.get() != super::PARSER_POLICY {
        return result;
    }
    result.availability = GainAvailability::Ready;
    let opus = snapshot.source.stream.container == crate::metadata::technical::Container::Opus;
    if opus
        && !snapshot.opus_header_q78.is_some_and(|header| {
            actual_header
                .zip(actual_policy)
                .is_some_and(|(facts, policy)| facts.qualifies(&snapshot.source, policy, header))
        })
    {
        note(&mut result, LoudnessReason::HeaderAccountingUnqualified);
        return result;
    }
    let scopes: &[GainScope] = match profile.rg_mode {
        ReplayGainMode::Track => &[GainScope::Track],
        ReplayGainMode::Album => &[GainScope::Album],
        ReplayGainMode::TrackFallbackAlbum => &[GainScope::Track, GainScope::Album],
        ReplayGainMode::AlbumFallbackTrack => &[GainScope::Album, GainScope::Track],
        ReplayGainMode::Disabled => &[],
    };
    for scope in scopes {
        let (classic, r128) = match scope {
            GainScope::Track => (snapshot.track, snapshot.r128_track),
            GainScope::Album => (snapshot.album, snapshot.r128_album),
        };
        if opus {
            match r128 {
                LoudnessKey::Valid { value, provenance } => {
                    result.selected = Some(SelectedGain {
                        scheme: GainScheme::R128,
                        scope: *scope,
                        provenance,
                        raw_db: value.db(),
                        target_correction_db: f64::from(profile.target_loudness.lufs()) + 23.0,
                        matching_peak: None,
                    });
                }
                LoudnessKey::Invalid { reason, .. } | LoudnessKey::Unsupported { reason, .. } => {
                    note(&mut result, reason)
                }
                LoudnessKey::Conflict { .. } => note(&mut result, LoudnessReason::Conflict),
                LoudnessKey::Missing => {}
            }
        }
        if result.selected.is_none() {
            match classic.gain {
                LoudnessKey::Valid { value, provenance } => {
                    let matching_peak = match classic.peak {
                        LoudnessKey::Valid {
                            value,
                            provenance: peak,
                        } if peak.carrier == provenance.carrier
                            && peak.association == provenance.association
                            && (!opus || classic.peak_basis == PeakBasis::KnownHeaderAdjusted) =>
                        {
                            Some(value)
                        }
                        _ => None,
                    };
                    if matching_peak.is_none() {
                        note(&mut result, LoudnessReason::PeakBasisUnknown);
                    }
                    result.selected = Some(SelectedGain {
                        scheme: GainScheme::ClassicReplayGain,
                        scope: *scope,
                        provenance,
                        raw_db: value.get(),
                        target_correction_db: f64::from(profile.target_loudness.lufs()) + 18.0,
                        matching_peak,
                    });
                }
                LoudnessKey::Invalid { reason, .. } | LoudnessKey::Unsupported { reason, .. } => {
                    note(&mut result, reason)
                }
                LoudnessKey::Conflict { .. } => note(&mut result, LoudnessReason::Conflict),
                LoudnessKey::Missing => {}
            }
        }
        if let Some(selected) = result.selected {
            result.preamp_branch = PreampBranch::Applied;
            result.preamp_db = profile.preamp_applied_db;
            result.requested_db =
                selected.raw_db + selected.target_correction_db + result.preamp_db.get();
            break;
        }
    }
    result
}

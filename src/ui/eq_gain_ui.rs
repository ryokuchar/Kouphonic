// GPL-3.0-only. Formats canonical I/M/P facts; never resolves tags or computes gain.
use super::eq_editor::EditorViewModel;
use kouphonic::{
    application::{EqGainProjection, EqGainSnapshot, EqHeaderGainStatus},
    eq_contract::*,
    processing::eq::GainResolution,
};
use slint::SharedString;
use std::sync::Arc;

#[derive(PartialEq, Eq)]
struct Key {
    candidate: Option<usize>,
    applied_facts: Option<usize>,
    saved: DocumentRevision,
    dsp: Option<DspReply>,
    applied: Option<(DspKey, AcceptedOutputSpan)>,
}
#[derive(Default)]
pub struct GainUi {
    projection: EqGainProjection,
    key: Option<Key>,
    text: SharedString,
    pub formats: u64,
}
fn same(a: Option<&Arc<EqGainSnapshot>>, b: Option<&Arc<EqGainSnapshot>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            Arc::ptr_eq(a, b)
                || (a.key() == b.key()
                    && a.accepted_span() == b.accepted_span()
                    && a.facts() == b.facts())
        }
        _ => false,
    }
}
impl GainUi {
    /// Only two private-constructed shared snapshots; hidden calls format nothing.
    pub fn publish(&mut self, projection: &EqGainProjection) -> bool {
        if same(self.projection.candidate(), projection.candidate())
            && same(self.projection.applied(), projection.applied())
        {
            return false;
        }
        self.key = None;
        self.projection = projection.clone();
        true
    }
    pub fn project(&mut self, view: Option<&EditorViewModel>) -> SharedString {
        let Some(view) = view else {
            return "Gain provenance unavailable; no saved profile publication.".into();
        };
        let key = Key {
            candidate: self.projection.candidate().map(|p| Arc::as_ptr(p) as usize),
            applied_facts: self.projection.applied().map(|p| Arc::as_ptr(p) as usize),
            saved: view.saved.revision,
            dsp: view.dsp.clone(),
            applied: view
                .applied
                .as_ref()
                .map(|a| (a.key.clone(), a.accepted_span)),
        };
        if self.key.as_ref() == Some(&key) {
            return self.text.clone();
        }
        self.key = Some(key);
        self.formats = self.formats.saturating_add(1);
        let candidate = self.projection.candidate().and_then(|snapshot| {
            let profile = candidate_profile(view, snapshot.key(), snapshot.accepted_span())?;
            valid(
                profile,
                snapshot.facts().selection(),
                snapshot.facts().numerical(),
            )
            .then_some((snapshot, profile))
        });
        let applied = self.projection.applied().and_then(|snapshot| {
            let profile = applied_profile(view, snapshot.key(), snapshot.accepted_span())?;
            valid(
                profile,
                snapshot.facts().selection(),
                snapshot.facts().numerical(),
            )
            .then_some((snapshot, profile))
        });
        let mut text = if let Some((snapshot, profile)) = candidate {
            brief(
                "Saved gain",
                profile,
                snapshot.facts().selection(),
                snapshot.facts().numerical(),
                *snapshot.facts().header(),
            )
        } else {
            let reason = view.dsp.as_ref().and_then(|d| d.reason);
            format!(
                "Saved gain unavailable{}.",
                reason.map(|r| format!(" ({r:?})")).unwrap_or_default()
            )
        };
        text.push('\n');
        if let Some((snapshot, profile)) = applied {
            let deleted = !view
                .saved
                .profiles
                .as_slice()
                .iter()
                .any(|p| p.id == profile.id);
            text.push_str(&brief(
                if deleted {
                    "Applied (profile deleted from saved collection)"
                } else {
                    "Applied"
                },
                profile,
                snapshot.facts().selection(),
                snapshot.facts().numerical(),
                *snapshot.facts().header(),
            ));
        } else {
            text.push_str("Applied gain unavailable.");
        }
        self.text = if text.len() <= 4096 {
            text.into()
        } else {
            "Gain details unavailable: bounded display extent exceeded.".into()
        };
        self.text.clone()
    }
}
fn candidate_profile<'a>(
    view: &'a EditorViewModel,
    key: &DspKey,
    span: Option<AcceptedOutputSpan>,
) -> Option<&'a EqProfile> {
    if span.is_some()
        || key.document_revision != view.saved.revision
        || key.profile_id != view.saved.active_profile_id
        || !view.dsp.as_ref().is_some_and(|d| &d.key == key)
    {
        return None;
    }
    view.saved
        .profiles
        .as_slice()
        .iter()
        .find(|p| p.id == key.profile_id && p.revision == key.profile_revision)
}
fn applied_profile<'a>(
    view: &'a EditorViewModel,
    key: &DspKey,
    span: Option<AcceptedOutputSpan>,
) -> Option<&'a EqProfile> {
    let actual = view.applied.as_ref()?;
    (&actual.key == key
        && span == Some(actual.accepted_span)
        && actual.accepted_span.matches(key)
        && actual.profile.id == key.profile_id
        && actual.profile.revision == key.profile_revision)
        .then_some(&actual.profile)
}
fn valid(profile: &EqProfile, selection: &GainSelection, numerical: GainResolution) -> bool {
    let branch = if selection.selected.is_some() {
        PreampBranch::Applied
    } else {
        PreampBranch::WithoutGain
    };
    selection.target == profile.target_loudness
        && selection.requested_mode == profile.rg_mode
        && selection.preamp_branch == branch
        && selection.preamp_db
            == match branch {
                PreampBranch::Applied => profile.preamp_applied_db,
                PreampBranch::WithoutGain => profile.preamp_without_db,
            }
        && selection.requested_db.to_bits() == numerical.requested_db.to_bits()
        && selection
            .selected
            .is_none_or(|s| s.scheme != GainScheme::R128 || s.matching_peak.is_none())
}
fn brief(
    label: &str,
    profile: &EqProfile,
    selection: &GainSelection,
    gain: GainResolution,
    header: EqHeaderGainStatus,
) -> String {
    use std::fmt::Write;
    let mut text = format!("{label}: {}", profile.name.as_str());
    if let Some(selected) = selection.selected {
        let scheme = if selected.scheme == GainScheme::R128 {
            "R128"
        } else {
            "ReplayGain"
        };
        let scope = if selected.scope == GainScope::Track {
            "Track"
        } else {
            "Album"
        };
        let target = if selection.target == TargetLoudness::Minus18Lufs {
            -18
        } else {
            -23
        };
        let _ = write!(
            text,
            " · {scope} {scheme} {:+.2} dB · target {target} LUFS",
            selected.raw_db
        );
        if selected.matching_peak.is_none() {
            text.push_str(" · Peak unknown");
        }
    } else {
        text.push_str(unselected_status(selection));
    }
    let _ = write!(
        text,
        " · Preamp {:+.2} dB · Requested {:+.2} dB · Effective {:+.2} dB",
        selection.preamp_db.get(),
        selection.requested_db,
        gain.effective_db
    );
    if profile.suppress_boosts {
        text.push_str(" · Suppression on (best effort)");
    }
    match header {
        EqHeaderGainStatus::NotOpus => (),
        EqHeaderGainStatus::Unqualified => text.push_str(" · Opus header accounting unqualified"),
        EqHeaderGainStatus::Qualified { q78 } => {
            let _ = write!(
                text,
                " · Opus header {:+.2} dB (decoder)",
                f64::from(q78) / 256.
            );
        }
    }
    if !selection.diagnostics.as_slice().is_empty() {
        let _ = write!(text, " · {:?}", selection.diagnostics.as_slice());
    }
    text
}

fn unselected_status(selection: &GainSelection) -> &'static str {
    match selection.availability {
        GainAvailability::Disabled => " · ReplayGain off",
        GainAvailability::MetadataUnavailable(availability) => match availability {
            LoudnessAvailability::Missing => " · Gain metadata unknown (not captured)",
            LoudnessAvailability::Stale => " · Gain metadata stale",
            LoudnessAvailability::Unsupported => " · Gain metadata unsupported",
            LoudnessAvailability::Partial => " · Gain metadata partial",
            LoudnessAvailability::Failed => " · Gain metadata read failed",
            LoudnessAvailability::Available => " · Gain metadata unavailable",
        },
        GainAvailability::SnapshotUnavailable => " · Gain snapshot unavailable or stale",
        GainAvailability::ParserPolicyUnsupported => " · Gain parser policy unsupported",
        GainAvailability::Ready if !selection.diagnostics.as_slice().is_empty() => {
            " · No usable gain tag"
        }
        GainAvailability::Ready => " · No gain tag for requested scope",
    }
}

// Detailed numerical/provenance formatter remains a diagnostic test oracle.
#[cfg(test)]
fn describe(
    label: &str,
    profile: &EqProfile,
    key: &DspKey,
    selection: &GainSelection,
    g: GainResolution,
    header: EqHeaderGainStatus,
) -> String {
    use std::fmt::Write;
    let mut text = format!(
        "{label}: {} · profile {} revision {}, DSP {} · {:?} requested",
        profile.name.as_str(),
        profile.id.get(),
        profile.revision.get(),
        key.dsp_revision.get(),
        selection.requested_mode
    );
    if let Some(s) = selection.selected {
        let reference = if s.scheme == GainScheme::R128 {
            -23
        } else {
            -18
        };
        let _ = write!(
            text,
            " · Selected {:?} {:?}, {:?}/{:?}, {} occurrence(s) · raw G {:+.6} dB, reference {reference} LUFS, target {} LUFS, C {:+.6} dB",
            s.scheme,
            s.scope,
            s.provenance.carrier,
            s.provenance.association,
            s.provenance.occurrences,
            s.raw_db,
            if selection.target == TargetLoudness::Minus18Lufs {
                -18
            } else {
                -23
            },
            s.target_correction_db
        );
        if let Some(peak) = s.matching_peak {
            let _ = write!(
                text,
                " · Matching sample peak {:.6} (not true peak)",
                peak.get()
            );
        } else {
            text.push_str(" · Peak unknown; assuming 1");
        }
    } else {
        text.push_str(if selection.requested_mode == ReplayGainMode::Disabled {
            " · Optional gain Disabled; no G/C applied"
        } else {
            " · No selected optional gain; no G/C applied"
        });
        let target = if selection.target == TargetLoudness::Minus18Lufs {
            -18
        } else {
            -23
        };
        let _ = write!(
            text,
            " · Peak unknown; assuming 1 · Saved target {target} LUFS; correction C is unused"
        );
    }
    let _ = write!(
        text,
        " · {:?} preamp {:+.6} dB · requested R {:+.6} dB · E {:+.6}, M {:+.6}, X {:+.6}, H {:+.6}, P {:+.6}, S {:.6}, effective A {:+.6} dB · Suppress boosts {} (best effort)",
        selection.preamp_branch,
        selection.preamp_db.get(),
        selection.requested_db,
        g.eq_db,
        g.matrix_db,
        g.src_db,
        g.headroom_db,
        g.peak_db,
        g.reduction_db,
        g.effective_db,
        if profile.suppress_boosts { "ON" } else { "OFF" }
    );
    match header {
        EqHeaderGainStatus::NotOpus => text.push_str(" · No Opus header gain"),
        EqHeaderGainStatus::Unqualified => {
            text.push_str(" · Opus decoder header-gain accounting unqualified")
        }
        EqHeaderGainStatus::Qualified { q78 } => {
            let _ = write!(
                text,
                " · Decoder header {:+.6} dB applied once; not added again by host",
                f64::from(q78) / 256.
            );
        }
    }
    if !selection.diagnostics.as_slice().is_empty() {
        let _ = write!(
            text,
            " · Gain diagnostics {:?}",
            selection.diagnostics.as_slice()
        );
    }
    text
}
#[cfg(test)]
#[path = "../../dev/tests/eq_gain_ui.rs"]
mod tests;

//! Off-render display facts, copied from the actual resolver/compiler result.
//! No persistence, source/tag read, DSP arithmetic, raw capture or certificate.
use crate::{eq_contract as c, metadata::technical, processing::eq as p};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqHeaderGainStatus {
    NotOpus,
    Unqualified,
    Qualified { q78: i16 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct EqGainFacts {
    selection: c::GainSelection,
    numerical: p::GainResolution,
    header: EqHeaderGainStatus,
}
impl EqGainFacts {
    pub(crate) fn from_prepared(
        mut selection: c::GainSelection,
        numerical: p::GainResolution,
        source: &c::SourceVersion,
        header: Option<&c::HeaderGainFacts>,
        expected: Option<c::RuntimePolicyIdentity>,
    ) -> Result<Self, c::ContractError> {
        if source.object_key.as_slice().is_empty()
            || source.file_bytes > i64::MAX as u64
            || source.stream.validate().is_err()
        {
            return Err(c::ContractError::Identity);
        }
        if !selection.requested_db.is_finite()
            || !selection.preamp_db.get().is_finite()
            || [
                numerical.requested_db,
                numerical.peak_db,
                numerical.eq_db,
                numerical.matrix_db,
                numerical.src_db,
                numerical.headroom_db,
                numerical.reduction_db,
                numerical.effective_db,
            ]
            .into_iter()
            .any(|v| !v.is_finite())
            || selection
                .selected
                .is_some_and(|s| !s.raw_db.is_finite() || !s.target_correction_db.is_finite())
        {
            return Err(c::ContractError::Range);
        }
        // P receives this exact scalar from the canonical selection. No epsilon
        // join, recomputation of E/M/X/H/S/A or reinterpretation of target tags.
        if selection.requested_db.to_bits() != numerical.requested_db.to_bits() {
            return Err(c::ContractError::Identity);
        }
        let selected = selection.selected.is_some();
        if selection.preamp_branch
            != if selected {
                c::PreampBranch::Applied
            } else {
                c::PreampBranch::WithoutGain
            }
            || (selection.requested_mode == c::ReplayGainMode::Disabled && selected)
        {
            return Err(c::ContractError::Identity);
        }
        let peak_known = selection
            .selected
            .is_some_and(|s| s.matching_peak.is_some());
        if peak_known != numerical.peak_known || (!peak_known && numerical.peak_db != 0.0) {
            return Err(c::ContractError::Identity);
        }
        if selection.selected.is_some_and(|s| {
            s.scheme == c::GainScheme::R128
                && (s.matching_peak.is_some()
                    || source.stream.container != technical::Container::Opus)
        }) {
            return Err(c::ContractError::Identity);
        }
        let status = if source.stream.container == technical::Container::Opus {
            match header.zip(expected) {
                // The header value is the actual prepared provider credential.
                // Raw metadata/header equality was already checked by M's
                // resolver. Expected policy is independent of that credential.
                Some((header, policy))
                    if header.qualifies(source, policy, header.output_gain_q78) =>
                {
                    EqHeaderGainStatus::Qualified {
                        q78: header.output_gain_q78,
                    }
                }
                _ => EqHeaderGainStatus::Unqualified,
            }
        } else {
            if header.is_some() {
                return Err(c::ContractError::Identity);
            }
            EqHeaderGainStatus::NotOpus
        };
        if selected && status == EqHeaderGainStatus::Unqualified {
            return Err(c::ContractError::Identity);
        }
        // Keep only the bounded diagnostic values, not spare caller capacity.
        selection.diagnostics = c::BoundedVec::new(selection.diagnostics.as_slice().to_vec())?;
        Ok(Self {
            selection,
            numerical,
            header: status,
        })
    }
    pub fn selection(&self) -> &c::GainSelection {
        &self.selection
    }
    pub fn numerical(&self) -> p::GainResolution {
        self.numerical
    }
    pub fn header(&self) -> &EqHeaderGainStatus {
        &self.header
    }
}

#[derive(Debug)]
pub struct EqGainSnapshot {
    key: c::DspKey,
    facts: EqGainFacts,
    accepted_span: Option<c::AcceptedOutputSpan>,
}
impl EqGainSnapshot {
    /// I binds facts to this actual prepared key; no source/capture owner is
    /// retained by EqGainFacts. U can inspect, but cannot construct this record.
    pub(super) fn prepared(key: c::DspKey, facts: EqGainFacts) -> Arc<Self> {
        Arc::new(Self {
            key,
            facts,
            accepted_span: None,
        })
    }
    /// Explicit refusal in every build. A typed matching span is necessary but
    /// not evidence that native write occurred; I authenticates that event.
    pub(super) fn accepted(
        &self,
        span: c::AcceptedOutputSpan,
    ) -> Result<Arc<Self>, c::ContractError> {
        if !span.matches(&self.key) {
            return Err(c::ContractError::Identity);
        }
        Ok(Arc::new(Self {
            key: self.key.clone(),
            facts: self.facts.clone(),
            accepted_span: Some(span),
        }))
    }
    pub fn key(&self) -> &c::DspKey {
        &self.key
    }
    pub fn facts(&self) -> &EqGainFacts {
        &self.facts
    }
    pub fn accepted_span(&self) -> Option<c::AcceptedOutputSpan> {
        self.accepted_span
    }
    pub fn matches_applied(&self, applied: &c::AppliedProfileSnapshot) -> bool {
        self.key == applied.key && self.accepted_span == Some(applied.accepted_span)
    }
}

/// Only one candidate and one independent latest Applied. Frontend/Application
/// snapshot clones share these display records, not raw captures or DSP owners.
#[derive(Clone, Debug, Default)]
pub struct EqGainProjection {
    candidate: Option<Arc<EqGainSnapshot>>,
    applied: Option<Arc<EqGainSnapshot>>,
}
impl EqGainProjection {
    pub fn candidate(&self) -> Option<&Arc<EqGainSnapshot>> {
        self.candidate.as_ref()
    }
    pub fn applied(&self) -> Option<&Arc<EqGainSnapshot>> {
        self.applied.as_ref()
    }
    pub(super) fn set_candidate(
        &mut self,
        key: c::DspKey,
        facts: EqGainFacts,
    ) -> Arc<EqGainSnapshot> {
        let snapshot = EqGainSnapshot::prepared(key, facts);
        self.candidate = Some(snapshot.clone());
        snapshot
    }
    pub(super) fn clear_candidate(&mut self, key: &c::DspKey) -> bool {
        if self.candidate.as_ref().is_some_and(|s| s.key() == key) {
            self.candidate = None;
            true
        } else {
            false
        }
    }
    pub(super) fn accept_candidate(
        &mut self,
        key: &c::DspKey,
        span: c::AcceptedOutputSpan,
    ) -> Result<Arc<EqGainSnapshot>, c::ContractError> {
        let candidate = self
            .candidate
            .as_ref()
            .filter(|s| s.key() == key)
            .ok_or(c::ContractError::Identity)?;
        let accepted = candidate.accepted(span)?;
        self.applied = Some(accepted.clone());
        Ok(accepted)
    }
    /// B/source transfer has no candidate-compile receipt. I calls this only
    /// after the actual binding transfer/accepted span, using B's own facts.
    /// Rejection leaves both prior candidate and prior Applied untouched.
    pub(super) fn rebind_applied(
        &mut self,
        key: c::DspKey,
        facts: EqGainFacts,
        span: c::AcceptedOutputSpan,
    ) -> Result<Arc<EqGainSnapshot>, c::ContractError> {
        if !span.matches(&key) {
            return Err(c::ContractError::Identity);
        }
        let accepted = Arc::new(EqGainSnapshot {
            key,
            facts,
            accepted_span: Some(span),
        });
        self.applied = Some(accepted.clone());
        Ok(accepted)
    }
    /// Original-output retirement only; failed saves/compiles never call this.
    pub(super) fn clear_applied(&mut self, key: &c::DspKey) -> bool {
        if self.applied.as_ref().is_some_and(|s| s.key() == key) {
            self.applied = None;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{metadata::loudness, pcm};
    use std::num::{NonZeroU32, NonZeroU64};

    include!("../../../dev/tests/eq_gain_availability.rs");

    fn source(opus: bool) -> c::SourceVersion {
        let facts = technical::Facts {
            format_revision: technical::FORMAT_REVISION,
            object_key: vec![1; 40],
            file_bytes: 1000,
            modified_ns: 9,
            stream: technical::Stream {
                backend: if opus {
                    technical::Backend::OptionalFfmpeg
                } else {
                    technical::Backend::Symphonia
                },
                container: if opus {
                    technical::Container::Opus
                } else {
                    technical::Container::Wave
                },
                codec: if opus {
                    technical::Codec::Opus
                } else {
                    technical::Codec::Pcm
                },
                profile: 1,
                stream_id: 7,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: 48000,
                channel_mask: 3,
                native: technical::Native::F32,
                total_kind: technical::TotalKind::Exact,
                total_frames: Some(100),
                trim: technical::Trim::None,
                timebase_num: 1,
                timebase_den: 48000,
                capability_revision: 1,
                spec_revision: 1,
            },
        };
        c::SourceVersion::from_facts(&facts).unwrap()
    }
    fn policy() -> c::RuntimePolicyIdentity {
        c::RuntimePolicyIdentity {
            policy_revision: NonZeroU32::new(1).unwrap(),
            runtime_set_sha256: [1; 32],
            decoder_policy_sha256: [2; 32],
        }
    }
    fn header(source: &c::SourceVersion, q78: i16) -> c::HeaderGainFacts {
        c::HeaderGainFacts {
            source: source.clone(),
            output_gain_q78: q78,
            application: c::HeaderApplication::AppliedOnce,
            policy: policy(),
        }
    }
    fn captured(
        source: &c::SourceVersion,
        raw: Option<f64>,
        peak: Option<f64>,
        r128: bool,
    ) -> c::CapturedLoudness {
        let provenance = c::KeyProvenance {
            carrier: if source.stream.container == technical::Container::Opus {
                c::Carrier::OpusTags
            } else {
                c::Carrier::Id3v2 { major: 4 }
            },
            association: if source.stream.container == technical::Container::Opus {
                c::CarrierAssociation::SelectedStream
            } else {
                c::CarrierAssociation::FileContainer
            },
            occurrences: 1,
        };
        let empty = c::ClassicScope {
            gain: c::LoudnessKey::Missing,
            peak: c::LoudnessKey::Missing,
            peak_basis: c::PeakBasis::Unknown,
        };
        let track = c::ClassicScope {
            gain: raw.filter(|_| !r128).map_or(c::LoudnessKey::Missing, |v| {
                c::LoudnessKey::Valid {
                    value: c::ClassicGainDb::new(v).unwrap(),
                    provenance,
                }
            }),
            peak: peak.map_or(c::LoudnessKey::Missing, |v| c::LoudnessKey::Valid {
                value: c::SamplePeak::new(v).unwrap(),
                provenance,
            }),
            peak_basis: c::PeakBasis::Unknown,
        };
        let snapshot = c::LoudnessSnapshot {
            record_version: c::LOUDNESS_RECORD_VERSION,
            parser_policy: NonZeroU32::new(loudness::PARSER_POLICY).unwrap(),
            source: source.clone(),
            track,
            album: empty,
            r128_track: raw.filter(|_| r128).map_or(c::LoudnessKey::Missing, |v| {
                c::LoudnessKey::Valid {
                    value: c::R128Gain((v * 256.0) as i16),
                    provenance,
                }
            }),
            r128_album: c::LoudnessKey::Missing,
            opus_header_q78: (source.stream.container == technical::Container::Opus).then_some(0),
            observed_header_policy: None,
        };
        c::CapturedLoudness {
            track: crate::query::TrackId::new(1).unwrap(),
            source: source.clone(),
            metadata_revision: NonZeroU64::new(1),
            availability: c::LoudnessAvailability::Available,
            snapshot: Some(snapshot),
        }
    }
    fn profile(mode: c::ReplayGainMode, target: c::TargetLoudness) -> c::EqProfile {
        let mut p = c::EqDocument::default().profiles.as_slice()[0].clone();
        p.rg_mode = mode;
        p.target_loudness = target;
        p.preamp_applied_db = c::PreampDb::new(2.0).unwrap();
        p.preamp_without_db = c::PreampDb::new(-3.0).unwrap();
        p
    }
    fn numerical(selection: &c::GainSelection, suppress: bool) -> p::GainResolution {
        let layout = pcm::Conventional::Stereo.layout();
        let matrix = pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap();
        p::DspCompiler::new(p::DspCompiler::CACHE_BYTES)
            .unwrap()
            .compile(
                p::CompileRequest {
                    profile: p::ProfileDspSpec {
                        enabled: false,
                        bands: &[],
                        suppress_boosts: suppress,
                    },
                    gain: p::GainInput {
                        requested_db: selection.requested_db,
                        peak: selection
                            .selected
                            .and_then(|s| s.matching_peak)
                            .map_or(p::PeakInput::Unknown, |p| p::PeakInput::Matching(p.get())),
                    },
                    rate: 48000,
                    precision: pcm::Precision::F64,
                    matrix: p::MatrixBasis::from_matrix(&matrix, 48000, 48000).unwrap(),
                    basis: p::InputBasis {
                        source: 1,
                        header_policy: 1,
                        matrix: 1,
                        src: 1,
                    },
                    horizon: 64,
                },
                || false,
            )
            .unwrap()
            .gain()
    }
    fn key(source: &c::SourceVersion, revision: u64) -> c::DspKey {
        c::DspKey {
            token: c::OperationToken::new(revision).unwrap(),
            document_revision: c::DocumentRevision::new(revision).unwrap(),
            profile_id: c::ProfileId::new(1).unwrap(),
            profile_revision: c::ProfileRevision::new(revision).unwrap(),
            dsp_revision: c::DspRevision::new(revision).unwrap(),
            identity: pcm::Identity {
                source: 1,
                stream: 7,
                source_generation: 1,
                session: 1,
                spec_revision: 1,
                output_epoch: 1,
                device_generation: 1,
                settings_revision: 1,
                segment: revision,
                handoff_ticket: 0,
            },
            source: source.clone(),
            metadata_revision: NonZeroU64::new(revision),
            header_policy: None,
            rate: 48000,
            layout: pcm::Conventional::Stereo.layout(),
            precision: pcm::Precision::F64,
        }
    }
    fn span(epoch: u64, start: u64, frames: u64) -> c::AcceptedOutputSpan {
        c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(epoch).unwrap(),
            span: pcm::FrameSpan { start, frames },
        }
    }
    fn facts(source: &c::SourceVersion, peak: f64) -> EqGainFacts {
        let captured = captured(source, Some(0.0), Some(peak), false);
        let selection = loudness::resolve_gain(
            &profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            &captured,
            None,
            None,
        );
        let p = numerical(&selection, true);
        EqGainFacts::from_prepared(selection, p, source, None, None).unwrap()
    }

    #[test]
    fn prepared_facts_preserve_real_resolver_and_compiler_results() {
        for target in [
            c::TargetLoudness::Minus18Lufs,
            c::TargetLoudness::Minus23Lufs,
        ] {
            for r128 in [false, true] {
                let source = source(r128);
                let h = header(&source, 0);
                let capture = captured(&source, Some(0.0), Some(0.5), r128);
                let selection = loudness::resolve_gain(
                    &profile(c::ReplayGainMode::Track, target),
                    &capture,
                    r128.then_some(&h),
                    r128.then_some(policy()),
                );
                let p = numerical(&selection, true);
                let expected = selection.clone();
                let facts = EqGainFacts::from_prepared(
                    selection,
                    p,
                    &source,
                    r128.then_some(&h),
                    r128.then_some(policy()),
                )
                .unwrap();
                assert_eq!(facts.selection(), &expected);
                assert_eq!(facts.numerical(), p);
                if r128 {
                    assert_eq!(facts.header(), &EqHeaderGainStatus::Qualified { q78: 0 });
                    assert!(!p.peak_known);
                } else {
                    assert_eq!(facts.header(), &EqHeaderGainStatus::NotOpus);
                    assert!(p.peak_known);
                    assert!(p.peak_db < 0.0);
                }
            }
        }
    }
    #[test]
    fn disabled_and_missing_keep_without_gain_branch_and_unknown_peak() {
        let source = source(false);
        for mode in [c::ReplayGainMode::Disabled, c::ReplayGainMode::Track] {
            for target in [
                c::TargetLoudness::Minus18Lufs,
                c::TargetLoudness::Minus23Lufs,
            ] {
                let capture = captured(
                    &source,
                    (mode == c::ReplayGainMode::Disabled).then_some(-7.0),
                    Some(0.5),
                    false,
                );
                let selection =
                    loudness::resolve_gain(&profile(mode, target), &capture, None, None);
                let p = numerical(&selection, true);
                let facts = EqGainFacts::from_prepared(selection, p, &source, None, None).unwrap();
                assert!(facts.selection().selected.is_none());
                assert_eq!(
                    facts.selection().preamp_branch,
                    c::PreampBranch::WithoutGain
                );
                assert_eq!(facts.selection().requested_db, -3.0);
                assert!(!facts.numerical().peak_known);
                assert_eq!(facts.numerical().peak_db, 0.0);
            }
        }
    }
    #[test]
    fn nonfinite_and_mismatched_prepared_numbers_are_refused() {
        let source = source(false);
        let capture = captured(&source, Some(0.0), None, false);
        let selection = loudness::resolve_gain(
            &profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            &capture,
            None,
            None,
        );
        let base = numerical(&selection, false);
        for field in 0..8 {
            let mut p = base;
            let fields = [
                &mut p.requested_db,
                &mut p.peak_db,
                &mut p.eq_db,
                &mut p.matrix_db,
                &mut p.src_db,
                &mut p.headroom_db,
                &mut p.reduction_db,
                &mut p.effective_db,
            ];
            *fields.into_iter().nth(field).unwrap() = f64::NAN;
            assert_eq!(
                EqGainFacts::from_prepared(selection.clone(), p, &source, None, None),
                Err(c::ContractError::Range)
            );
        }
        let mut changed = base;
        changed.requested_db = changed.requested_db.next_up();
        assert_eq!(
            EqGainFacts::from_prepared(selection.clone(), changed, &source, None, None),
            Err(c::ContractError::Identity)
        );
        let mut bad = selection.clone();
        bad.selected.as_mut().unwrap().raw_db = f64::INFINITY;
        assert_eq!(
            EqGainFacts::from_prepared(bad, base, &source, None, None),
            Err(c::ContractError::Range)
        );
        let mut changed = base;
        changed.peak_known = true;
        assert_eq!(
            EqGainFacts::from_prepared(selection, changed, &source, None, None),
            Err(c::ContractError::Identity)
        );
    }
    #[test]
    fn header_qualification_never_uses_stored_or_mismatched_policy() {
        let source = source(true);
        let capture = captured(&source, None, None, false);
        let selection = loudness::resolve_gain(
            &profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            &capture,
            None,
            None,
        );
        let p = numerical(&selection, false);
        let h = header(&source, 1536);
        let facts =
            EqGainFacts::from_prepared(selection.clone(), p, &source, Some(&h), Some(policy()))
                .unwrap();
        assert_eq!(facts.header(), &EqHeaderGainStatus::Qualified { q78: 1536 });
        assert_eq!(facts.numerical(), p);
        let mut stale = h.clone();
        stale.source.modified_ns += 1;
        let mut unqualified = h.clone();
        unqualified.application = c::HeaderApplication::Unqualified;
        let mut wrong_policy = policy();
        wrong_policy.decoder_policy_sha256[0] ^= 1;
        for (h, expected) in [
            (None, Some(policy())),
            (Some(&h), None),
            (Some(&stale), Some(policy())),
            (Some(&unqualified), Some(policy())),
            (Some(&h), Some(wrong_policy)),
        ] {
            let facts =
                EqGainFacts::from_prepared(selection.clone(), p, &source, h, expected).unwrap();
            assert_eq!(facts.header(), &EqHeaderGainStatus::Unqualified);
        }
        let capture = captured(&source, Some(0.0), None, true);
        let zero = header(&source, 0);
        let selected = loudness::resolve_gain(
            &profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            &capture,
            Some(&zero),
            Some(policy()),
        );
        let p = numerical(&selected, false);
        assert!(selected.selected.is_some());
        assert_eq!(
            EqGainFacts::from_prepared(selected, p, &source, None, Some(policy())),
            Err(c::ContractError::Identity)
        );
    }
    #[test]
    fn snapshots_reject_bad_spans_and_keep_latest_applied_independent() {
        let source = source(false);
        let a = key(&source, 1);
        let b = key(&source, 2);
        let mut projection = EqGainProjection::default();
        let candidate = projection.set_candidate(a.clone(), facts(&source, 0.5));
        assert!(candidate.accepted_span().is_none());
        for span in [span(2, 0, 1), span(1, 0, 0), span(1, u64::MAX, 1)] {
            assert!(candidate.accepted(span).is_err());
        }
        let accepted_a = projection.accept_candidate(&a, span(1, 0, 32)).unwrap();
        let applied = c::AppliedProfileSnapshot {
            profile: profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            key: a.clone(),
            accepted_span: span(1, 0, 32),
        };
        assert!(accepted_a.matches_applied(&applied));
        let mut wrong_receipt = applied.clone();
        wrong_receipt.key.metadata_revision = NonZeroU64::new(99);
        assert!(!accepted_a.matches_applied(&wrong_receipt));
        projection.set_candidate(b.clone(), facts(&source, 2.0));
        assert!(projection.accept_candidate(&a, span(1, 32, 32)).is_err());
        assert!(!projection.clear_candidate(&a));
        assert!(Arc::ptr_eq(projection.applied().unwrap(), &accepted_a));
        assert_eq!(projection.candidate().unwrap().key(), &b);
        let mut b_source = source.clone();
        b_source.modified_ns += 1;
        let b_key = key(&b_source, 3);
        let rebound = projection
            .rebind_applied(b_key.clone(), facts(&b_source, 2.0), span(1, 64, 32))
            .unwrap();
        assert_eq!(rebound.key().source, b_source);
        assert!(rebound.facts().numerical().peak_db > 0.0);
        assert!(
            projection
                .rebind_applied(a.clone(), facts(&source, 0.5), span(2, 0, 32))
                .is_err()
        );
        assert!(Arc::ptr_eq(projection.applied().unwrap(), &rebound));
        assert!(!projection.clear_applied(&a));
        assert!(projection.clear_candidate(&b));
        assert!(Arc::ptr_eq(projection.applied().unwrap(), &rebound));
        assert!(projection.clear_applied(&b_key));
        assert!(projection.applied().is_none());
    }
    #[test]
    fn display_facts_do_not_retain_raw_capture_owners() {
        let source = source(false);
        let capture = Arc::new(captured(&source, Some(0.0), Some(0.5), false));
        let weak = Arc::downgrade(&capture);
        let selection = loudness::resolve_gain(
            &profile(c::ReplayGainMode::Track, c::TargetLoudness::Minus18Lufs),
            &capture,
            None,
            None,
        );
        let p = numerical(&selection, false);
        let facts = EqGainFacts::from_prepared(selection, p, &capture.source, None, None).unwrap();
        let snapshot = EqGainSnapshot::prepared(key(&source, 1), facts);
        drop(capture);
        assert!(weak.upgrade().is_none());
        let mut projection = EqGainProjection::default();
        projection.set_candidate(snapshot.key().clone(), snapshot.facts().clone());
        let copied = projection.clone();
        assert!(Arc::ptr_eq(
            projection.candidate().unwrap(),
            copied.candidate().unwrap()
        ));
    }
}

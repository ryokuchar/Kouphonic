//! Bounded, independent loudness domain. No audio analysis, tag writes, Play
//! reads, settings access or hidden scan. SQL owns freshness/publication.
mod codec;
mod framing;
mod number;
mod resolve;
use super::{MetadataError, technical::Facts};
use crate::{eq_contract::*, import_source::IdentifiedSource};
pub use codec::{decode, encode};
pub use resolve::resolve_gain;
use std::{num::NonZeroU32, sync::atomic::AtomicBool};

pub const PARSER_POLICY: u32 = 1;
pub const ADAPTER_ID: &str = "kouphonic-loudness/1;lofty/0.25.4";
const KEYS: [&str; 6] = [
    "REPLAYGAIN_TRACK_GAIN",
    "REPLAYGAIN_ALBUM_GAIN",
    "REPLAYGAIN_TRACK_PEAK",
    "REPLAYGAIN_ALBUM_PEAK",
    "R128_TRACK_GAIN",
    "R128_ALBUM_GAIN",
];
fn key(value: &str) -> Option<usize> {
    KEYS.iter().position(|k| k.eq_ignore_ascii_case(value))
}

/// Temporary original native values. Never persisted; at most 128 occurrences
/// within the existing 128 KiB parser/read budget.
struct Native {
    carrier: Carrier,
    association: CarrierAssociation,
    values: [Vec<String>; 6],
    unsupported: [Option<LoudnessReason>; 6],
    invalid: [Option<LoudnessReason>; 6],
    /// Foreign MP4 namespaces are not occurrences of the iTunes carrier.
    foreign_namespace: [bool; 6],
    qualified_namespace: [bool; 6],
    count: usize,
    framed_count: usize,
    counts: [u16; 6],
    bytes: usize,
}
impl Native {
    fn new(carrier: Carrier, association: CarrierAssociation) -> Self {
        Self {
            carrier,
            association,
            values: Default::default(),
            unsupported: [None; 6],
            invalid: [None; 6],
            foreign_namespace: [false; 6],
            qualified_namespace: [false; 6],
            count: 0,
            framed_count: 0,
            counts: [0; 6],
            bytes: 0,
        }
    }
    fn unavailable(
        &mut self,
        key: usize,
        reason: LoudnessReason,
        n: usize,
    ) -> Result<(), MetadataError> {
        self.record(key, n)?;
        self.unsupported[key] = Some(reason);
        Ok(())
    }
    fn record(&mut self, key: usize, n: usize) -> Result<(), MetadataError> {
        self.count += n;
        self.counts[key] = self.counts[key]
            .checked_add(n as u16)
            .ok_or(MetadataError::Limit("loudness occurrence count"))?;
        if self.count > super::MAX_TAGS {
            return Err(MetadataError::Limit("loudness occurrence count"));
        }
        Ok(())
    }
    fn push(&mut self, key: usize, value: &str) -> Result<(), MetadataError> {
        self.record(key, 1)?;
        self.push_recorded(key, value)
    }
    fn push_recorded(&mut self, key: usize, value: &str) -> Result<(), MetadataError> {
        self.bytes += value.len();
        if self.bytes > super::MAX_METADATA_BYTES {
            return Err(MetadataError::Limit("loudness occurrences"));
        }
        if value.len() > super::MAX_FIELD_BYTES {
            self.unsupported[key] = Some(LoudnessReason::Limit);
            return Ok(());
        }
        self.values[key].push(value.to_owned());
        Ok(())
    }
    fn contains(&self, key: usize) -> bool {
        !self.values[key].is_empty()
            || self.unsupported[key].is_some()
            || self.invalid[key].is_some()
            || self.foreign_namespace[key]
    }
    fn provenance(&self, key: usize) -> KeyProvenance {
        KeyProvenance {
            carrier: self.carrier,
            association: self.association,
            occurrences: self.counts[key].max(1),
        }
    }
    fn classic<T: Copy>(
        &self,
        key: usize,
        gain: bool,
        make: impl Fn(f64) -> Result<T, ContractError>,
    ) -> LoudnessKey<T> {
        let provenance = self.provenance(key);
        if self.foreign_namespace[key] && !self.qualified_namespace[key] {
            return LoudnessKey::Unsupported {
                reason: LoudnessReason::UnsupportedCarrier,
                provenance: None,
            };
        }
        if let Some(reason) = self.unsupported[key] {
            return LoudnessKey::Unsupported {
                reason,
                provenance: if reason == LoudnessReason::UnsupportedCarrier {
                    None
                } else {
                    Some(provenance)
                },
            };
        }
        if let Some(reason) = self.invalid[key] {
            return LoudnessKey::Invalid { reason, provenance };
        }
        if self.values[key].is_empty() {
            return LoudnessKey::Missing;
        }
        let mut normalized = None;
        let mut conflict = false;
        let mut failure = None;
        for raw in &self.values[key] {
            match number::Decimal::parse(raw, gain) {
                Ok(decimal)
                    if decimal.magnitude_at_most(if gain { 60 } else { 100 })
                        && (gain || decimal.positive()) =>
                {
                    if normalized.as_ref().is_some_and(|old| *old != decimal) {
                        conflict = true;
                    } else if normalized.is_none() {
                        normalized = Some(decimal);
                    }
                }
                Ok(_) => failure = Some(LoudnessReason::Malformed),
                Err(reason) => failure = Some(reason),
            }
        }
        if let Some(reason) = failure {
            return LoudnessKey::Invalid { reason, provenance };
        }
        if conflict {
            return LoudnessKey::Conflict { provenance };
        }
        match make(normalized.unwrap().value()) {
            Ok(value) => LoudnessKey::Valid { value, provenance },
            Err(_) => LoudnessKey::Invalid {
                reason: LoudnessReason::Malformed,
                provenance,
            },
        }
    }
    fn r128(&self, key: usize) -> LoudnessKey<R128Gain> {
        let provenance = self.provenance(key);
        if self.foreign_namespace[key] && !self.qualified_namespace[key] {
            return LoudnessKey::Unsupported {
                reason: LoudnessReason::UnsupportedCarrier,
                provenance: None,
            };
        }
        if !self.contains(key) {
            return LoudnessKey::Missing;
        }
        if self.carrier != Carrier::OpusTags {
            return LoudnessKey::Unsupported {
                reason: LoudnessReason::UnsupportedCarrier,
                provenance: Some(provenance),
            };
        }
        if let Some(reason) = self.unsupported[key] {
            return LoudnessKey::Unsupported {
                reason,
                provenance: Some(provenance),
            };
        }
        if self.values[key].len() != 1 {
            return LoudnessKey::Invalid {
                reason: LoudnessReason::Duplicate,
                provenance,
            };
        }
        match number::r128(&self.values[key][0]) {
            Ok(value) => LoudnessKey::Valid {
                value: R128Gain(value),
                provenance,
            },
            Err(reason) => LoudnessKey::Invalid { reason, provenance },
        }
    }
}
fn project(source: SourceVersion, carriers: &[Native], header: Option<i16>) -> LoudnessSnapshot {
    let scope = |gain, peak| {
        // A present malformed higher-priority gain blocks lower-carrier copies.
        let selected = carriers.iter().find(|c| c.contains(gain));
        ClassicScope {
            gain: selected.map_or(LoudnessKey::Missing, |c| {
                c.classic(gain, true, ClassicGainDb::new)
            }),
            peak: selected.map_or(LoudnessKey::Missing, |c| {
                c.classic(peak, false, SamplePeak::new)
            }),
            // Tags cannot certify their analyzer's header-adjusted PCM basis.
            peak_basis: PeakBasis::Unknown,
        }
    };
    let r128 = |k| {
        carriers
            .iter()
            .find(|c| c.contains(k))
            .map_or(LoudnessKey::Missing, |c| c.r128(k))
    };
    LoudnessSnapshot {
        record_version: LOUDNESS_RECORD_VERSION,
        parser_policy: NonZeroU32::new(PARSER_POLICY).unwrap(),
        source,
        track: scope(0, 2),
        album: scope(1, 3),
        r128_track: r128(4),
        r128_album: r128(5),
        opus_header_q78: header,
        observed_header_policy: None,
    }
}
pub fn read_source(
    source: &IdentifiedSource,
    facts: &Facts,
    cancel: &AtomicBool,
) -> DomainRead<LoudnessSnapshot> {
    read_source_after_text(source, facts, cancel, 0)
}
/// Independent serial parsing domains share the existing source-I/O allowance;
/// adding loudness must not double the per-attempt metadata read budget.
pub(crate) fn read_source_after_text(
    source: &IdentifiedSource,
    facts: &Facts,
    cancel: &AtomicBool,
    prior_bytes: usize,
) -> DomainRead<LoudnessSnapshot> {
    if !facts.matches(source) {
        return DomainRead::Failed(LoudnessReason::SourceChanged);
    }
    let result = (|| {
        super::check_cancel(cancel)?;
        let source_version = SourceVersion::from_facts(facts)
            .map_err(|_| MetadataError::Unsupported("loudness source identity bound"))?;
        let mut reader = super::reader::Reader::open_source(source, cancel)?;
        reader.bytes_read = prior_bytes;
        let (native, header) = framing::read(&mut reader, &facts.stream, cancel)?;
        if native.iter().map(|n| n.count).sum::<usize>() > super::MAX_TAGS
            || native.iter().map(|n| n.framed_count).sum::<usize>() > super::MAX_TAGS
        {
            return Err(MetadataError::Limit("combined loudness occurrences"));
        }
        super::check_cancel(cancel)?;
        let snapshot = project(source_version, &native, header);
        encode(&snapshot).map_err(|_| MetadataError::Limit("loudness snapshot encoding"))?;
        Ok(snapshot)
    })();
    match result {
        Ok(snapshot) => DomainRead::Complete(snapshot),
        Err(MetadataError::Unsupported(reason)) => {
            DomainRead::Partial(if reason.contains("multiplicity") {
                LoudnessReason::MultiplicityLost
            } else if reason.contains("encoding") || reason.contains("data type") {
                LoudnessReason::UnsupportedEncoding
            } else if reason.contains("association") || reason.contains("serial") {
                LoudnessReason::AmbiguousStream
            } else {
                LoudnessReason::UnsupportedCarrier
            })
        }
        Err(MetadataError::Canceled) => DomainRead::Failed(LoudnessReason::Canceled),
        Err(MetadataError::Io(_)) => DomainRead::Failed(LoudnessReason::Io),
        Err(MetadataError::Limit(_)) => DomainRead::Failed(LoudnessReason::Limit),
        Err(MetadataError::Invalid(_)) => DomainRead::Failed(LoudnessReason::Malformed),
        Err(_) => DomainRead::Failed(LoudnessReason::Parser),
    }
}

#[cfg(test)]
#[path = "../../dev/tests/loudness_metadata.rs"]
pub(crate) mod tests;

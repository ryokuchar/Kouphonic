//! Current-only binary codec. Maximum 395 bytes with a 128-byte object key,
//! all six key records and both runtime-policy digests; no raw strings survive.
use crate::{eq_contract::*, metadata::technical::*};
use std::num::NonZeroU32;

const BAD: ContractError = ContractError::Version;
struct Out(Vec<u8>);
impl Out {
    fn n(&mut self, value: u64, bytes: usize) {
        self.0.extend_from_slice(&value.to_le_bytes()[..bytes]);
    }
    fn flag(&mut self, v: bool) {
        self.n(u64::from(v), 1);
    }
}
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ContractError> {
        if n > self.0.len() {
            return Err(BAD);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn n(&mut self, n: usize) -> Result<u64, ContractError> {
        let mut b = [0; 8];
        b[..n].copy_from_slice(self.take(n)?);
        Ok(u64::from_le_bytes(b))
    }
    fn flag(&mut self) -> Result<bool, ContractError> {
        match self.n(1)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(BAD),
        }
    }
}
const REASONS: [LoudnessReason; 14] = [
    LoudnessReason::Malformed,
    LoudnessReason::Conflict,
    LoudnessReason::Duplicate,
    LoudnessReason::Limit,
    LoudnessReason::UnsupportedCarrier,
    LoudnessReason::MultiplicityLost,
    LoudnessReason::UnsupportedEncoding,
    LoudnessReason::AmbiguousStream,
    LoudnessReason::SourceChanged,
    LoudnessReason::Canceled,
    LoudnessReason::Io,
    LoudnessReason::Parser,
    LoudnessReason::HeaderAccountingUnqualified,
    LoudnessReason::PeakBasisUnknown,
];
fn reason_out(o: &mut Out, reason: LoudnessReason) {
    o.n(REASONS.iter().position(|r| *r == reason).unwrap() as u64, 1);
}
fn reason_in(i: &mut In<'_>) -> Result<LoudnessReason, ContractError> {
    REASONS.get(i.n(1)? as usize).copied().ok_or(BAD)
}
fn provenance_out(o: &mut Out, p: KeyProvenance) -> Result<(), ContractError> {
    if p.occurrences == 0 || p.occurrences > 128 {
        return Err(ContractError::Range);
    }
    let (code, version) = match p.carrier {
        Carrier::VorbisComments => (0, 0),
        Carrier::OpusTags => (1, 0),
        Carrier::Id3v2 { major } if matches!(major, 3 | 4) => (2, u16::from(major)),
        Carrier::Mp4ItunesFreeform => (3, 0),
        Carrier::Ape { version: 2000 } => (4, 2000),
        _ => return Err(ContractError::Version),
    };
    o.n(code, 1);
    o.n(u64::from(version), 2);
    o.n(
        match p.association {
            CarrierAssociation::SelectedStream => 0,
            CarrierAssociation::FileContainer => 1,
        },
        1,
    );
    o.n(u64::from(p.occurrences), 2);
    Ok(())
}
fn provenance_in(i: &mut In<'_>) -> Result<KeyProvenance, ContractError> {
    let code = i.n(1)?;
    let v = i.n(2)? as u16;
    let carrier = match (code, v) {
        (0, 0) => Carrier::VorbisComments,
        (1, 0) => Carrier::OpusTags,
        (2, 3 | 4) => Carrier::Id3v2 { major: v as u8 },
        (3, 0) => Carrier::Mp4ItunesFreeform,
        (4, 2000) => Carrier::Ape { version: v },
        _ => return Err(BAD),
    };
    let association = match i.n(1)? {
        0 => CarrierAssociation::SelectedStream,
        1 => CarrierAssociation::FileContainer,
        _ => return Err(BAD),
    };
    let occurrences = i.n(2)? as u16;
    if occurrences == 0 || occurrences > 128 {
        return Err(BAD);
    }
    Ok(KeyProvenance {
        carrier,
        association,
        occurrences,
    })
}
trait Value: Sized {
    fn out(&self, o: &mut Out);
    fn input(i: &mut In<'_>) -> Result<Self, ContractError>;
}
impl Value for ClassicGainDb {
    fn out(&self, o: &mut Out) {
        o.n(self.get().to_bits(), 8);
    }
    fn input(i: &mut In<'_>) -> Result<Self, ContractError> {
        Self::new(f64::from_bits(i.n(8)?))
    }
}
impl Value for SamplePeak {
    fn out(&self, o: &mut Out) {
        o.n(self.get().to_bits(), 8);
    }
    fn input(i: &mut In<'_>) -> Result<Self, ContractError> {
        Self::new(f64::from_bits(i.n(8)?))
    }
}
impl Value for R128Gain {
    fn out(&self, o: &mut Out) {
        o.n(self.0 as u16 as u64, 2);
    }
    fn input(i: &mut In<'_>) -> Result<Self, ContractError> {
        Ok(Self(i.n(2)? as u16 as i16))
    }
}
fn key_out<T: Value>(o: &mut Out, key: &LoudnessKey<T>) -> Result<(), ContractError> {
    match key {
        LoudnessKey::Missing => o.n(0, 1),
        LoudnessKey::Valid { value, provenance } => {
            o.n(1, 1);
            provenance_out(o, *provenance)?;
            value.out(o);
        }
        LoudnessKey::Invalid { reason, provenance } => {
            o.n(2, 1);
            provenance_out(o, *provenance)?;
            reason_out(o, *reason);
        }
        LoudnessKey::Conflict { provenance } => {
            o.n(3, 1);
            provenance_out(o, *provenance)?;
        }
        LoudnessKey::Unsupported { reason, provenance } => {
            o.n(4, 1);
            reason_out(o, *reason);
            o.flag(provenance.is_some());
            if let Some(p) = provenance {
                provenance_out(o, *p)?;
            }
        }
    }
    Ok(())
}
fn key_in<T: Value>(i: &mut In<'_>) -> Result<LoudnessKey<T>, ContractError> {
    Ok(match i.n(1)? {
        0 => LoudnessKey::Missing,
        1 => LoudnessKey::Valid {
            provenance: provenance_in(i)?,
            value: T::input(i)?,
        },
        2 => LoudnessKey::Invalid {
            provenance: provenance_in(i)?,
            reason: reason_in(i)?,
        },
        3 => LoudnessKey::Conflict {
            provenance: provenance_in(i)?,
        },
        4 => {
            let reason = reason_in(i)?;
            let provenance = if i.flag()? {
                Some(provenance_in(i)?)
            } else {
                None
            };
            LoudnessKey::Unsupported { reason, provenance }
        }
        _ => return Err(BAD),
    })
}
fn source_out(o: &mut Out, s: &SourceVersion) -> Result<(), ContractError> {
    let facts = Facts {
        format_revision: FORMAT_REVISION,
        object_key: s.object_key.as_slice().to_vec(),
        file_bytes: s.file_bytes,
        modified_ns: s.modified_ns,
        stream: s.stream.clone(),
    };
    facts.validate().map_err(|_| ContractError::Identity)?;
    o.n(s.object_key.as_slice().len() as u64, 1);
    o.0.extend_from_slice(s.object_key.as_slice());
    o.n(s.file_bytes, 8);
    o.n(s.modified_ns as u64, 8);
    let t = &s.stream;
    o.n(
        match t.backend {
            Backend::Symphonia => 0,
            Backend::OptionalFfmpeg => 1,
        },
        1,
    );
    let containers = [
        Container::Flac,
        Container::Wave,
        Container::Rf64,
        Container::Aiff,
        Container::Mp3,
        Container::Vorbis,
        Container::Adts,
        Container::Mp4,
        Container::Opus,
        Container::WavPack,
    ];
    o.n(
        containers.iter().position(|c| *c == t.container).unwrap() as u64,
        1,
    );
    let codecs = [
        Codec::Flac,
        Codec::Pcm,
        Codec::Mp3,
        Codec::Vorbis,
        Codec::AacLc,
        Codec::Alac,
        Codec::Opus,
        Codec::WavPack,
    ];
    o.n(codecs.iter().position(|c| *c == t.codec).unwrap() as u64, 1);
    for v in [
        t.profile,
        t.stream_id,
        t.stream_index,
        t.stream_count,
        t.default_audio_count,
        t.sample_rate,
        t.channel_mask,
    ] {
        o.n(u64::from(v), 4);
    }
    match t.native {
        Native::Integer {
            signed,
            container_bits,
            valid_bits,
        } => {
            o.n(0, 1);
            o.flag(signed);
            o.n(u64::from(container_bits), 1);
            o.n(u64::from(valid_bits), 1);
        }
        Native::F32 => o.n(1, 1),
        Native::F64 => o.n(2, 1),
    };
    o.n(
        match t.total_kind {
            TotalKind::Unknown => 0,
            TotalKind::Declared => 1,
            TotalKind::Exact => 2,
        },
        1,
    );
    o.flag(t.total_frames.is_some());
    if let Some(v) = t.total_frames {
        o.n(v, 8);
    }
    match t.trim {
        Trim::Unavailable => o.n(0, 1),
        Trim::None => o.n(1, 1),
        Trim::DecoderOwned { leading, trailing } => {
            o.n(2, 1);
            o.n(leading, 8);
            o.n(trailing, 8);
        }
        Trim::VorbisGranules => o.n(3, 1),
        Trim::BackendOwned => o.n(4, 1),
    };
    o.n(t.timebase_num, 8);
    o.n(t.timebase_den, 8);
    o.n(u64::from(t.capability_revision), 4);
    o.n(t.spec_revision, 8);
    Ok(())
}
fn source_in(i: &mut In<'_>) -> Result<SourceVersion, ContractError> {
    let n = i.n(1)? as usize;
    if n == 0 || n > MAX_OBJECT_KEY_BYTES {
        return Err(BAD);
    }
    let object_key = BoundedVec::new(i.take(n)?.to_vec())?;
    let file_bytes = i.n(8)?;
    let modified_ns = i.n(8)? as i64;
    let backend = match i.n(1)? {
        0 => Backend::Symphonia,
        1 => Backend::OptionalFfmpeg,
        _ => return Err(BAD),
    };
    let container = *[
        Container::Flac,
        Container::Wave,
        Container::Rf64,
        Container::Aiff,
        Container::Mp3,
        Container::Vorbis,
        Container::Adts,
        Container::Mp4,
        Container::Opus,
        Container::WavPack,
    ]
    .get(i.n(1)? as usize)
    .ok_or(BAD)?;
    let codec = *[
        Codec::Flac,
        Codec::Pcm,
        Codec::Mp3,
        Codec::Vorbis,
        Codec::AacLc,
        Codec::Alac,
        Codec::Opus,
        Codec::WavPack,
    ]
    .get(i.n(1)? as usize)
    .ok_or(BAD)?;
    let profile = i.n(4)? as u32;
    let stream_id = i.n(4)? as u32;
    let stream_index = i.n(4)? as u32;
    let stream_count = i.n(4)? as u32;
    let default_audio_count = i.n(4)? as u32;
    let sample_rate = i.n(4)? as u32;
    let channel_mask = i.n(4)? as u32;
    let native = match i.n(1)? {
        0 => Native::Integer {
            signed: i.flag()?,
            container_bits: i.n(1)? as u8,
            valid_bits: i.n(1)? as u8,
        },
        1 => Native::F32,
        2 => Native::F64,
        _ => return Err(BAD),
    };
    let total_kind = match i.n(1)? {
        0 => TotalKind::Unknown,
        1 => TotalKind::Declared,
        2 => TotalKind::Exact,
        _ => return Err(BAD),
    };
    let total_frames = if i.flag()? { Some(i.n(8)?) } else { None };
    let trim = match i.n(1)? {
        0 => Trim::Unavailable,
        1 => Trim::None,
        2 => Trim::DecoderOwned {
            leading: i.n(8)?,
            trailing: i.n(8)?,
        },
        3 => Trim::VorbisGranules,
        4 => Trim::BackendOwned,
        _ => return Err(BAD),
    };
    let stream = Stream {
        backend,
        container,
        codec,
        profile,
        stream_id,
        stream_index,
        stream_count,
        default_audio_count,
        sample_rate,
        channel_mask,
        native,
        total_kind,
        total_frames,
        trim,
        timebase_num: i.n(8)?,
        timebase_den: i.n(8)?,
        capability_revision: i.n(4)? as u32,
        spec_revision: i.n(8)?,
    };
    let source = SourceVersion {
        object_key,
        file_bytes,
        modified_ns,
        stream,
    };
    let mut check = Out(Vec::new());
    source_out(&mut check, &source)?;
    Ok(source)
}
fn scope_out(o: &mut Out, s: &ClassicScope) -> Result<(), ContractError> {
    key_out(o, &s.gain)?;
    key_out(o, &s.peak)?;
    o.flag(s.peak_basis == PeakBasis::KnownHeaderAdjusted);
    Ok(())
}
fn scope_in(i: &mut In<'_>) -> Result<ClassicScope, ContractError> {
    Ok(ClassicScope {
        gain: key_in(i)?,
        peak: key_in(i)?,
        peak_basis: if i.flag()? {
            PeakBasis::KnownHeaderAdjusted
        } else {
            PeakBasis::Unknown
        },
    })
}
fn key_provenance<T>(key: &LoudnessKey<T>) -> Option<KeyProvenance> {
    match key {
        LoudnessKey::Valid { provenance, .. }
        | LoudnessKey::Invalid { provenance, .. }
        | LoudnessKey::Conflict { provenance } => Some(*provenance),
        LoudnessKey::Unsupported { provenance, .. } => *provenance,
        LoudnessKey::Missing => None,
    }
}
fn validate_provenance(s: &LoudnessSnapshot) -> Result<(), ContractError> {
    let container = s.source.stream.container;
    if (container == Container::Opus) != s.opus_header_q78.is_some()
        || (container != Container::Opus && s.observed_header_policy.is_some())
    {
        return Err(ContractError::Identity);
    }
    let allowed = |p: KeyProvenance| {
        matches!(
            (container, p.carrier, p.association),
            (
                Container::Flac | Container::Vorbis,
                Carrier::VorbisComments,
                CarrierAssociation::SelectedStream,
            ) | (
                Container::Opus,
                Carrier::OpusTags,
                CarrierAssociation::SelectedStream
            ) | (
                Container::Mp3 | Container::Wave | Container::Rf64 | Container::Aiff,
                Carrier::Id3v2 { .. },
                CarrierAssociation::FileContainer,
            ) | (
                Container::Mp3 | Container::WavPack,
                Carrier::Ape { .. },
                CarrierAssociation::FileContainer,
            ) | (
                Container::Mp4,
                Carrier::Mp4ItunesFreeform,
                CarrierAssociation::FileContainer
            )
        )
    };
    for p in [
        key_provenance(&s.track.gain),
        key_provenance(&s.track.peak),
        key_provenance(&s.album.gain),
        key_provenance(&s.album.peak),
        key_provenance(&s.r128_track),
        key_provenance(&s.r128_album),
    ]
    .into_iter()
    .flatten()
    {
        if !allowed(p) {
            return Err(ContractError::Identity);
        }
    }
    if container != Container::Opus
        && [s.r128_track, s.r128_album]
            .iter()
            .any(|k| !matches!(k, LoudnessKey::Missing | LoudnessKey::Unsupported { .. }))
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}
pub fn encode(s: &LoudnessSnapshot) -> Result<EncodedLoudness, ContractError> {
    if s.record_version != LOUDNESS_RECORD_VERSION || s.parser_policy.get() != super::PARSER_POLICY
    {
        return Err(BAD);
    }
    validate_provenance(s)?;
    let mut o = Out(b"KRG\x01".to_vec());
    o.n(u64::from(s.parser_policy.get()), 4);
    source_out(&mut o, &s.source)?;
    scope_out(&mut o, &s.track)?;
    scope_out(&mut o, &s.album)?;
    key_out(&mut o, &s.r128_track)?;
    key_out(&mut o, &s.r128_album)?;
    o.flag(s.opus_header_q78.is_some());
    if let Some(v) = s.opus_header_q78 {
        o.n(v as u16 as u64, 2);
    }
    o.flag(s.observed_header_policy.is_some());
    if let Some(p) = s.observed_header_policy {
        o.n(u64::from(p.policy_revision.get()), 4);
        o.0.extend_from_slice(&p.runtime_set_sha256);
        o.0.extend_from_slice(&p.decoder_policy_sha256);
    }
    EncodedLoudness::from_slice(&o.0)
}
pub fn decode(bytes: &[u8]) -> Result<LoudnessSnapshot, ContractError> {
    if bytes.len() > MAX_LOUDNESS_BYTES {
        return Err(ContractError::Capacity);
    }
    let mut i = In(bytes);
    if i.take(4)? != b"KRG\x01" {
        return Err(BAD);
    }
    let parser_policy = NonZeroU32::new(i.n(4)? as u32).ok_or(BAD)?;
    let source = source_in(&mut i)?;
    let track = scope_in(&mut i)?;
    let album = scope_in(&mut i)?;
    let r128_track = key_in(&mut i)?;
    let r128_album = key_in(&mut i)?;
    let opus_header_q78 = if i.flag()? {
        Some(i.n(2)? as u16 as i16)
    } else {
        None
    };
    let observed_header_policy = if i.flag()? {
        Some(RuntimePolicyIdentity {
            policy_revision: NonZeroU32::new(i.n(4)? as u32).ok_or(BAD)?,
            runtime_set_sha256: i.take(32)?.try_into().unwrap(),
            decoder_policy_sha256: i.take(32)?.try_into().unwrap(),
        })
    } else {
        None
    };
    if !i.0.is_empty() {
        return Err(BAD);
    }
    let s = LoudnessSnapshot {
        record_version: LOUDNESS_RECORD_VERSION,
        parser_policy,
        source,
        track,
        album,
        r128_track,
        r128_album,
        opus_header_q78,
        observed_header_policy,
    };
    if encode(&s)?.as_bytes() != bytes {
        return Err(BAD);
    }
    Ok(s)
}

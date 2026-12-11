//! Decoder-owned OpusHead provenance. No metadata parser or gain processing.
//! Full authenticated origin headers qualify only in the exact bound runtime.
use super::*;
use crate::{eq_contract as eq, metadata::technical as t};
use kouphonic_ffmpeg_abi as abi;

#[cfg(any(test, feature = "native-owner-hooks"))]
const SET: &str = "playback-generalization-20261105-format-url-binding-r1";
#[cfg(any(test, feature = "native-owner-hooks"))]
const SDK: &str = "6CA8E7A81B5B0B5AF868AAF94569F06369E9E0F176F63BF0391FDDE0CA47C9C6";
#[cfg(any(test, feature = "native-owner-hooks"))]
const NODES: [(&str, u64, &str); 4] = [
    ("kouphonic_ffmpeg_adapter.dll", 997376, "2BC8CFAD48108B05795642E9D4DD09F8A3CAF86E3C5724837C9CD5A59A1572F3"),
    ("avcodec-62.dll", 1029120, "69FC6EC5D5B1BDDDE0AD5A538B8D0AEF0B0B1AFB2641FC22A044829537E47EC1"),
    ("avformat-62.dll", 652288, "BFD97400E69A378219059A75A31AC7A26128C4E9F7A0B01CAC8643BEA6517366"),
    ("avutil-60.dll", 1242112, "9F82441A9BC2167FA2CA685AC53E2E834476C5C741B8D13A4725CF5FA8B68AC9"),
];
const fn digest(hex: &[u8; 64]) -> [u8; 32] {
    const fn nibble(b: u8) -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'A'..=b'F' => b - b'A' + 10,
            _ => panic!("Invalid policy digest"),
        }
    }
    let mut out = [0; 32];
    let mut n = 0;
    while n < 32 {
        out[n] = (nibble(hex[n * 2]) << 4) | nibble(hex[n * 2 + 1]);
        n += 1;
    }
    out
}

/// Selected native allocation ownership, policy revision 64. Exact runtime/backend source
/// closure, including ADTS framing, completed-I/O priority and libopus Float32.
/// ADTS revision 3 and libopus component revision 2 are distinct predecessors.
/// Header declaration is excluded from its own digest; all nodes are checked.
const POLICY: eq::RuntimePolicyIdentity = eq::RuntimePolicyIdentity {
 policy_revision: std::num::NonZeroU32::new(91).unwrap(),
 runtime_set_sha256: digest(b"D406DB107A69D4BE585B2FFB1D5F7AC69A397D8C19C7E03FD99ED54096C435C2"),
 decoder_policy_sha256: digest(b"9B1EDCF591B64119A8CBC544FF0753BE993BDB99F77937B40F557E63230F4217"),
};

/// Historical compiled-manifest credential predicate used by the policy controls.
#[cfg(any(test, feature = "native-owner-hooks"))]
pub(super) fn manifest_matches(m: &kouphonic_ffmpeg_host::Manifest) -> bool {
    m.abi == 2
        && m.set_id == SET
        && m.adapter == NODES[0].0
        && m.sdk_manifest_sha256 == SDK
        && m.nodes.len() == NODES.len()
        && NODES.iter().all(|(name, bytes, hash)| {
            m.nodes.iter().filter(|n| n.name == *name).count() == 1
                && m.nodes.iter().any(|n| {
                    n.name == *name && n.bytes == *bytes && n.sha256.eq_ignore_ascii_case(hash)
                })
        })
}

#[cfg(any(test, feature = "native-owner-hooks"))]
pub(super) fn runtime_policy(
    m: &kouphonic_ffmpeg_host::Manifest,
    c: abi::Capabilities,
) -> Option<eq::RuntimePolicyIdentity> {
    (manifest_matches(m)
        && c.abi_version == 2
        && c.production_codecs == 31
        && c.boundary_codecs == 31
        && (c.avutil_version, c.avcodec_version, c.avformat_version) == (3934311, 4066151, 4064103))
        .then_some(POLICY)
}

// Policy31 preserves the native SDK/layout/grants and isolates stale Opus callbacks,
// with separate MD5 grant176 and transferred FFIOContext296. Native total remains open.
const OWNER_GEOMETRY: native_reservation::OwnerGeometry =
    native_reservation::OwnerGeometry::s1_format_url_r1();
pub(super) fn compiled_adapter_layout() -> serde_json::Value {
    let roots=OWNER_GEOMETRY.adapter_frame_roots().unwrap();
    serde_json::json!({"policy_revision":POLICY.policy_revision.get(),"adapter_static":OWNER_GEOMETRY.adapter_static_controls(),"shared_MOV_index_grant_v1":OWNER_GEOMETRY.mov_index_grant(false),"MOV_index_grant_v1":OWNER_GEOMETRY.mov_index_grant(true),"opus_pool_grant_v1":OWNER_GEOMETRY.opus_pool_grant(),"selected_Ogg_Packet_grant_v1":OWNER_GEOMETRY.packet_grant(),"selected_Ogg_assembly_grant_v1":OWNER_GEOMETRY.ogg_assembly_grant(),"selected_Ogg_control_grant_v1":OWNER_GEOMETRY.ogg_control_grant(),"common_decoder_request_v1":OWNER_GEOMETRY.common_decoder_grant(),"common_Frame_Packet_unadmitted":0,"common_Frame_Packet_requests_v1":OWNER_GEOMETRY.common_child_grants(),"typed_Rust_grant":OWNER_GEOMETRY.typed_source_grant(),"Frame_root_request":roots.root_requested(),"Frame_root_grant":roots.grant_requested(),"Frame_root_count":roots.capacity(),"MD5_source_grant":OWNER_GEOMETRY.md5_source_grant(),"AVIO_context_grant":OWNER_GEOMETRY.avio_context_grant(),"AVIO_buffer_grant":OWNER_GEOMETRY.avio_buffer_grant(),"Format_root_grant":OWNER_GEOMETRY.format_root_grant(),"Codec_root_grant":OWNER_GEOMETRY.codec_root_grant(),"AAC_elements_grant_v1":OWNER_GEOMETRY.aac_element_grant(),"AAC_transform_native_and_metadata_grants_v2":OWNER_GEOMETRY.aac_tx_grants(),"ALAC_scratch_grant_v1":OWNER_GEOMETRY.alac_scratch_grant(),"FLAC_scratch_grant_v1":OWNER_GEOMETRY.flac_scratch_grant(),"WavPack_block_grant_v1":OWNER_GEOMETRY.wavpack_block_grant(),"WavPack_table_grant_v1":OWNER_GEOMETRY.wavpack_table_grant(),"WavPack_PCM_grant_v1":OWNER_GEOMETRY.wavpack_pcm_grant(),"WavPack_PCM_controls_grant_v1":OWNER_GEOMETRY.wavpack_controls_grant(),"WavPack_extended_array_grant_v1":OWNER_GEOMETRY.wavpack_arrays_grant(),"WavPack_FramePool_grant_v1":OWNER_GEOMETRY.wavpack_framepool_grant(),"FLAC_FramePool_grant_v1":OWNER_GEOMETRY.flac_framepool_grant(),"Demux_tables_grant_v1":[OWNER_GEOMETRY.demux_tables_grant(false),OWNER_GEOMETRY.demux_tables_grant(true)],"Stream_objects_grant_v1":OWNER_GEOMETRY.stream_objects_grant(),"AAC_ALAC_FramePool_grant_v1":OWNER_GEOMETRY.mov_framepool_grant(),"AAC_ALAC_PCM_grant_v1":OWNER_GEOMETRY.mov_pcm_grant(),"AAC_ALAC_controls_grant_v1":OWNER_GEOMETRY.mov_controls_grant(),"FLAC_PCM_grant_v1":OWNER_GEOMETRY.flac_pcm_grant(),"FLAC_PCM_controls_grant_v1":OWNER_GEOMETRY.flac_controls_grant(),"Opus_state_grant":OWNER_GEOMETRY.opus_state_grant(),"Opus_control_request":56,"scope":"Compiled geometry; actual normal adapter layout is enforced by its own compile-time assertions. No native initialization or total admission."})
}
pub(super) fn owner_geometry(
    policy: Option<eq::RuntimePolicyIdentity>,
) -> native_reservation::OwnerGeometry {
    if policy.is_some_and(|p|Some(p)==ffmpeg::playback_profile_1012::identity()
        || Some(p)==ffmpeg::playback_profile_current::identity()
        || Some(p)==ffmpeg::playback_profile_successor::identity()
        || Some(p)==ffmpeg::playback_profile_policy::identity()
        || Some(p)==ffmpeg::flac_import_policy::identity()) {
        native_reservation::OwnerGeometry::application1005_heap()
    } else if policy == Some(POLICY) {
        OWNER_GEOMETRY
    } else {
        native_reservation::OwnerGeometry::legacy()
    }
}

use super::native_reservation::opus_model as checked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Observation {
    header: checked::Header,
    page_bytes: u32,
    serial: u32,
    fingerprint: [u8; 32],
}
#[cfg(test)]
thread_local! { static D09_PAGE_HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Captures complete original page coverage from the existing callback only.
/// Enabled after lazy ABI owner acquisition; non-Opus/BUSY paths allocate none.
#[derive(Default)]
pub(super) struct Origin {
    bytes: Vec<u8>,
    seen: Vec<u8>,
    extent: Option<usize>,
    covered: usize,
    observation: Option<Observation>,
    fault: Option<Error>,
    hash_capacity: usize,
}
impl Origin {
    pub fn enabled() -> Result<Self> {
        let mut origin = Self::default();
        origin
            .bytes
            .try_reserve_exact(checked::MAX_PAGE)
            .map_err(|_| {
                failure(
                    transport::SourceFault::ResourceLimit,
                    Cause::Limit,
                    "Opus original page allocation",
                )
            })?;
        origin.bytes.resize(checked::MAX_PAGE, 0);
        origin
            .seen
            .try_reserve_exact(checked::BITMAP_BYTES)
            .map_err(|_| {
                failure(
                    transport::SourceFault::ResourceLimit,
                    Cause::Limit,
                    "Opus coverage allocation",
                )
            })?;
        origin.seen.resize(checked::BITMAP_BYTES, 0);
        if origin.bytes.capacity() != checked::MAX_PAGE
            || origin.seen.capacity() != checked::BITMAP_BYTES
        {
            return Err(failure(
                transport::SourceFault::ResourceLimit,
                Cause::Limit,
                "Opus capture capacities",
            ));
        }
        Ok(origin)
    }
    pub fn check(&self) -> Result<()> {
        self.fault.clone().map_or(Ok(()), Err)
    }
    fn covered(&self, at: usize) -> bool {
        self.seen[at / 8] & (1 << (at % 8)) != 0
    }
    fn grammar(e: checked::Error) -> Error {
        match e.kind {
            checked::Kind::Invalid => failure(
                transport::SourceFault::Malformed,
                Cause::Malformed,
                e.message,
            ),
            checked::Kind::Unsupported => failure(
                transport::SourceFault::Unsupported,
                Cause::Unsupported,
                e.message,
            ),
            checked::Kind::Limit => failure(
                transport::SourceFault::ResourceLimit,
                Cause::Limit,
                e.message,
            ),
        }
    }
    pub fn observe(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        self.check()?;
        let result = self.observe_inner(offset, bytes);
        if let Err(e) = &result {
            self.fault = Some(e.clone());
        }
        result
    }
    fn observe_inner(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        if self.bytes.is_empty() || offset >= self.extent.unwrap_or(checked::MAX_PAGE) as u64 {
            return Ok(());
        }
        let start = offset as usize;
        let end = self.extent.unwrap_or(checked::MAX_PAGE);
        for (n, &byte) in bytes.iter().take(end - start).enumerate() {
            let at = start + n;
            if self.covered(at) {
                if self.bytes[at] != byte {
                    // Never expose conflicting captured bytes as a successful
                    // callback, even before lacing has established the extent.
                    return Err(failure(
                        transport::SourceFault::SourceChanged,
                        Cause::ConfigurationChanged,
                        "Conflicting original Opus ID page read",
                    ));
                }
            } else {
                self.bytes[at] = byte;
                self.seen[at / 8] |= 1 << (at % 8);
                if self.extent.is_some() {
                    self.covered += 1;
                }
            }
        }
        if self.extent.is_none() && (0..27).all(|n| self.covered(n)) {
            let head = 27 + usize::from(self.bytes[26]);
            if (0..head).all(|n| self.covered(n)) {
                let extent = checked::page_extent(&self.bytes[..head]).map_err(Self::grammar)?;
                self.extent = Some(extent);
                self.covered = (0..extent).filter(|&n| self.covered(n)).count();
            }
        }
        if let Some(extent) = self.extent {
            if self.covered == extent && self.observation.is_none() {
                let header =
                    checked::validate_page(&self.bytes[..extent]).map_err(Self::grammar)?;
                header
                    .admit_resources(checked::STATE_LIMIT)
                    .map_err(Self::grammar)?;
                #[cfg(test)]
                D09_PAGE_HASHES.with(|n| n.set(n.get() + 1));
                #[cfg(windows)]
                let hex = kouphonic_ffmpeg_host::hash(&self.bytes[..extent]).map_err(|_| {
                    failure(
                        transport::SourceFault::Internal,
                        Cause::Backend,
                        "Opus page fingerprint failed",
                    )
                })?;
                #[cfg(not(windows))]
                let hex = return Err(failure(
                    transport::SourceFault::Unsupported,
                    Cause::Unsupported,
                    "Opus fingerprint requires Windows CNG",
                ));
                self.hash_capacity = hex.capacity();
                if hex.len() != 64 || self.hash_capacity > 128 {
                    return Err(failure(
                        transport::SourceFault::ResourceLimit,
                        Cause::Limit,
                        "Opus fingerprint transient capacity",
                    ));
                }
                let mut fingerprint = [0; 32];
                for (at, out) in fingerprint.iter_mut().enumerate() {
                    *out = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).map_err(|_| {
                        failure(
                            transport::SourceFault::Internal,
                            Cause::Backend,
                            "Opus fingerprint encoding",
                        )
                    })?;
                }
                self.observation = Some(Observation {
                    header,
                    page_bytes: extent as u32,
                    serial: u32::from_le_bytes(self.bytes[14..18].try_into().unwrap()),
                    fingerprint,
                });
            }
        }
        Ok(())
    }
    pub fn summary(&self) -> Result<Option<Observation>> {
        self.check()?;
        Ok(self.observation)
    }
    pub fn header(&self) -> Option<checked::Header> {
        self.check().ok()?;
        // Original full-page coverage/CRC/fingerprint already authenticated
        // every header and extension byte before this immutable observation.
        Some(self.observation?.header)
    }
}

pub(super) fn capture(
    origin: &Origin,
    f: ffmpeg::OptionalFacts,
    observation: &IdentifiedSource,
    policy: Option<eq::RuntimePolicyIdentity>,
) -> Result<Option<eq::HeaderGainFacts>> {
    origin.check()?;
    let (Some(header), Some(policy)) = (origin.header(), policy) else {
        return Ok(None);
    };
    let output_gain_q78 = header.gain;
    // Join authenticated original roles to the exact admitted native stream.
    // The coherent tuple/policy and native profile gates remain separate.
    if f.container != abi::OGG
        || f.codec != abi::CODEC_OPUS
        || f.profile != 0
        || f.stream_index != 0
        || f.stream_count != 1
        || f.default_audio_count > 1
        || f.rate != 48000
        || f.native != pcm::NativeSample::F32
        || u64::from(f.mask) != header.mask()
        || f.mask.count_ones() != u32::from(header.channels)
        || (policy != POLICY&&!ffmpeg::opus_policy::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.gain)&&!ffmpeg::opus_seek_policy::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain)&&!ffmpeg::opus_processing_policy::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain)&&!ffmpeg::playback_profile_policy::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain,header.streams,header.coupled,header.mapping)&&!ffmpeg::playback_profile_successor::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain,header.streams,header.coupled,header.mapping)&&!ffmpeg::playback_profile_current::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain,header.streams,header.coupled,header.mapping)&&!ffmpeg::playback_profile_1012::accepts(policy,header.version,header.family,header.packet_bytes,header.channels,header.pre_skip,header.gain,header.streams,header.coupled,header.mapping))
    {
        return Ok(None);
    }
    let facts = t::Facts::new(
        observation,
        t::Stream {
            backend: t::Backend::OptionalFfmpeg,
            container: t::Container::Opus,
            codec: t::Codec::Opus,
            profile: f.profile,
            stream_id: f.stream_index,
            stream_index: f.stream_index,
            stream_count: f.stream_count,
            default_audio_count: f.default_audio_count,
            sample_rate: f.rate,
            channel_mask: f.mask,
            native: t::Native::F32,
            total_kind: if f.exact_total.is_some() {
                t::TotalKind::Exact
            } else {
                t::TotalKind::Unknown
            },
            total_frames: f.exact_total,
            trim: if f.trim_known {
                t::Trim::BackendOwned
            } else {
                t::Trim::Unavailable
            },
            timebase_num: f.timebase.numerator(),
            timebase_den: f.timebase.denominator(),
            capability_revision: 1,
            spec_revision: 1,
        },
    )
    .map_err(|_| stale())?;
    let source = eq::SourceVersion::from_facts(&facts).map_err(|_| stale())?;
    Ok(Some(eq::HeaderGainFacts {
        source,
        output_gain_q78,
        application: eq::HeaderApplication::AppliedOnce,
        policy,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn origin(q: i16, channels: u8) -> Origin {
        // Synthetic canonical page with an independent table CRC builder.
        // These unit tests never open media or load a native runtime.
        let mut bytes = [0; 47];
        bytes[..6].copy_from_slice(b"OggS\0\x02");
        bytes[14..18].copy_from_slice(&123u32.to_le_bytes());
        bytes[26..28].copy_from_slice(&[1, 19]);
        bytes[28..37].copy_from_slice(b"OpusHead\x01");
        bytes[37] = channels;
        bytes[38..40].copy_from_slice(&120u16.to_le_bytes());
        bytes[40..44].copy_from_slice(&48000u32.to_le_bytes());
        bytes[44..46].copy_from_slice(&q.to_le_bytes());
        // Table-based CRC fixture builder, independent of the capture bit loop.
        let table: [u32; 256] = std::array::from_fn(|n| {
            (0..8).fold((n as u32) << 24, |v, _| {
                (v << 1) ^ if v >> 31 != 0 { 0x04c11db7 } else { 0 }
            })
        });
        let crc = bytes.iter().fold(0u32, |v, b| {
            (v << 8) ^ table[((v >> 24) as u8 ^ b) as usize]
        });
        bytes[22..26].copy_from_slice(&crc.to_le_bytes());
        let mut origin = Origin::enabled().unwrap();
        for (at, slice) in bytes.chunks(7).enumerate() {
            origin.observe((at * 7) as u64, slice).unwrap();
        }
        origin
    }
    fn facts() -> ffmpeg::OptionalFacts {
        ffmpeg::OptionalFacts {seek_supported:false,
            container: abi::OGG,
            codec: abi::CODEC_OPUS,
            profile: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            native: pcm::NativeSample::F32,
            rate: 48000,
            mask: 3,
            exact_total: None,
            trim_known: false,
            timebase: pcm::Rational::new(1, 48000).unwrap(),
        }
    }
    fn observation() -> IdentifiedSource {
        IdentifiedSource {
            path: "synthetic-unused".into(),
            path_bytes: vec![],
            path_key: vec![1, 2, 3],
            size: 11461,
            mtime_ns: 123,
        }
    }
    fn caps() -> abi::Capabilities {
        abi::Capabilities {
            size: size_of::<abi::Capabilities>() as u32,
            abi_version: 2,
            boundary_codecs: 31,
            production_codecs: 31,
            avutil_version: 3934311,
            avcodec_version: 4066151,
            avformat_version: 4064103,
            av_sha_size: 0,
        }
    }
    #[test]
    fn frame_backing_exact_preload_manifest_predicate_accepts_final_and_refuses_sdk_drift() {
        let m = kouphonic_ffmpeg_host::approved().unwrap();
        // Calls the exact pure predicate used before StartupGate::begin().load().
        assert_eq!(m.sdk_manifest_sha256,SDK);
        assert!(manifest_matches(&m));
        assert_eq!(runtime_policy(&m,caps()),Some(POLICY));
        for digest in [
            "6BD96A196E68C948FB34CC1BC3F50E7595843FB5DAADB06CF206EBEF0743E96B",
            "C0B6F6C8E5DCAC7DE6F15FADD9C3DD523B73976AA1FE275F8297F8055ED306D1",
            "6BD96A196E68C948FB34CC1BC3F50E7595843FB5DAADB06CF206EBEF0743E960",
        ] {
            let mut changed=m.clone();changed.sdk_manifest_sha256=digest.into();
            assert!(!manifest_matches(&changed));assert_eq!(runtime_policy(&changed,caps()),None);
        }
        let mut wrong_adapter=m.clone();wrong_adapter.adapter="other.dll".into();assert!(!manifest_matches(&wrong_adapter));
        let mut wrong_count=m.clone();wrong_count.nodes.pop();assert!(!manifest_matches(&wrong_count));
        let mut wrong_abi=m.clone();wrong_abi.abi+=1;assert!(!manifest_matches(&wrong_abi));
        println!("PRELOAD_MANIFEST pure_final_buffer_SDK_accepted=true predecessor_6BD96A_stale_C0B6F6_and_tampered_digest_refused=true both_consumers_joined=true no_loader_or_source_io=true");
    }
    #[test]
    fn frame_backing_exact_runtime_and_replacement_policy() {
        let m = kouphonic_ffmpeg_host::approved().unwrap();
        assert_eq!(POLICY.policy_revision.get(),91);
        assert_eq!(OWNER_GEOMETRY,native_reservation::OwnerGeometry::s1_format_url_r1());
        assert_eq!(runtime_policy(&m, caps()), Some(POLICY));
        for index in 0..m.nodes.len() {
            let mut changed = m.clone();
            let replacement=if changed.nodes[index].sha256.starts_with('0'){"1"}else{"0"};
            changed.nodes[index].sha256.replace_range(..1, replacement);
            assert_eq!(runtime_policy(&changed, caps()), None);
        }
        let mut changed = m.clone();
        changed.set_id.push_str("-replacement");
        assert_eq!(runtime_policy(&changed, caps()), None);
        let mut changed = caps();
        changed.avcodec_version += 1;
        assert_eq!(runtime_policy(&m, changed), None);
    }
    #[test]
    fn signed_zero_and_exact_source_join() {
        for q in [0, 1536, -1536, 257, -257, 7680] {
            let captured = capture(&origin(q, 2), facts(), &observation(), Some(POLICY))
                .unwrap()
                .unwrap();
            assert!(captured.qualifies(&captured.source, POLICY, q));
            let mut changed = captured.source.clone();
            changed.object_key = eq::BoundedVec::new(vec![9]).unwrap();
            assert!(!captured.qualifies(&changed, POLICY, q));
            let mut changed = captured.source.clone();
            changed.modified_ns += 1;
            assert!(!captured.qualifies(&changed, POLICY, q));
            let mut changed = captured.source.clone();
            changed.stream.stream_index = 1;
            assert!(!captured.qualifies(&changed, POLICY, q));
            let mut changed = POLICY;
            changed.decoder_policy_sha256[0] ^= 1;
            assert!(!captured.qualifies(&captured.source, changed, q));
            assert!(!captured.qualifies(&captured.source, POLICY, q + 1));
        }
    }
    #[test]
    fn unknown_profile_or_runtime_never_qualifies() {
        assert!(
            capture(&Origin::default(), facts(), &observation(), Some(POLICY))
                .unwrap()
                .is_none()
        );
        assert!(
            capture(&origin(0, 2), facts(), &observation(), None)
                .unwrap()
                .is_none()
        );
        let mut changed = facts();
        changed.stream_count = 2;
        assert!(
            capture(&origin(0, 2), changed, &observation(), Some(POLICY))
                .unwrap()
                .is_none()
        );
        let mut changed = facts();
        changed.native = pcm::NativeSample::F64;
        assert!(
            capture(&origin(0, 2), changed, &observation(), Some(POLICY))
                .unwrap()
                .is_none()
        );
        assert!(
            capture(&origin(0, 1), facts(), &observation(), Some(POLICY))
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn seek_repeated_reads_preserve_and_conflict_revokes() {
        let mut original = origin(-1536, 2);
        let bytes = original.bytes[..47].to_vec();
        let before = capture(&original, facts(), &observation(), Some(POLICY)).unwrap();
        original.observe(0, &bytes).unwrap();
        assert_eq!(
            capture(&original, facts(), &observation(), Some(POLICY)).unwrap(),
            before
        );
        let mut changed = bytes.clone();
        changed[44] ^= 1;
        assert!(original.observe(0, &changed).is_err());
        assert!(original.observe(0, &bytes).is_err());
        assert!(capture(&original, facts(), &observation(), Some(POLICY)).is_err());
    }

    #[test]
    fn incomplete_or_corrupt_page_stays_unknown() {
        let complete = origin(0, 2);
        let mut short = Origin::enabled().unwrap();
        short.observe(0, &complete.bytes[..46]).unwrap();
        assert_eq!(short.header(), None);
        for at in [0, 4, 5, 6, 18, 22, 26, 27, 28, 36, 37, 44, 46] {
            let mut bytes = complete.bytes[..47].to_vec();
            bytes[at] ^= 1;
            let mut changed = Origin::enabled().unwrap();
            let _ = changed.observe(0, &bytes);
            assert_eq!(changed.header(), None, "Corrupted/noncanonical byte {at}");
        }
    }

    fn extended_page(extension: usize) -> Vec<u8> {
        let original = origin(257, 2);
        let mut packet = original.bytes[28..47].to_vec();
        packet[8] = 15;
        packet.resize(19 + extension, 0x83);
        let laces = packet.len() / 255 + 1;
        let mut page = vec![0; 27 + laces];
        page[..6].copy_from_slice(b"OggS\0\x02");
        page[14..18].copy_from_slice(&123u32.to_le_bytes());
        page[26] = laces as u8;
        page[27..].fill(255);
        page[26 + laces] = (packet.len() % 255) as u8;
        page.extend(packet);
        let table: [u32; 256] = std::array::from_fn(|n| {
            (0..8).fold((n as u32) << 24, |v, _| {
                (v << 1) ^ if v >> 31 != 0 { 0x04c11db7 } else { 0 }
            })
        });
        let crc = page.iter().fold(0u32, |v, b| {
            (v << 8) ^ table[((v >> 24) as u8 ^ b) as usize]
        });
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        page
    }
    #[test]
    fn d09_full_original_coverage_extensions_fingerprint_and_capacity() {
        for extension in [1, 333, 65024 - 19] {
            let page = extended_page(extension);
            let mut capture = Origin::enabled().unwrap();
            let hashes = D09_PAGE_HASHES.with(std::cell::Cell::get);
            // A body-first, holed observation must not grant provenance.
            capture
                .observe(282, page.get(282..).unwrap_or(&[]))
                .unwrap();
            assert_eq!(capture.summary().unwrap(), None);
            let fixed = page.len().min(282);
            capture.observe(1, &page[1..fixed]).unwrap();
            assert_eq!(capture.summary().unwrap(), None);
            capture.observe(0, &page[..1]).unwrap();
            let first = capture.summary().unwrap().unwrap();
            assert_eq!(first.page_bytes as usize, page.len());
            assert_eq!(first.header.version, 15);
            assert_eq!(capture.header(), Some(first.header));
            assert_eq!(capture.covered, page.len());
            assert_eq!(capture.bytes.capacity(), checked::MAX_PAGE);
            assert_eq!(capture.seen.capacity(), checked::BITMAP_BYTES);
            assert!(capture.hash_capacity <= 128);
            for _ in 0..3 {
                capture.observe(0, &page).unwrap();
            }
            assert_eq!(D09_PAGE_HASHES.with(std::cell::Cell::get), hashes + 1);
            capture.observe(page.len() as u64, &[0xff; 9]).unwrap();
            assert_eq!(capture.summary().unwrap(), Some(first));
            let mut changed = Origin::enabled().unwrap();
            let mut other = page.clone();
            *other.last_mut().unwrap() ^= 1;
            assert!(changed.observe(0, &other).is_err());
            assert!(changed.summary().is_err());
            // This is the real host CNG hash over all original bytes, not only
            // normalized header fields, and remains stable across repeats.
            assert_eq!(
                first.fingerprint,
                digest(
                    kouphonic_ffmpeg_host::hash(&page)
                        .unwrap()
                        .as_bytes()
                        .try_into()
                        .unwrap()
                )
            );
        }
        println!(
            "D09_HOST capture_heap={} Origin={} Observation={} OptionObservation={} Header={} registry3_plus_active1_observation_bytes={} CNG_hex_capacity_max=128",
            checked::MAX_PAGE + checked::BITMAP_BYTES,
            size_of::<Origin>(),
            size_of::<Observation>(),
            size_of::<Option<Observation>>(),
            size_of::<checked::Header>(),
            4 * size_of::<Option<Observation>>()
        );
    }
    #[test]
    fn d09_conflict_before_extent_is_immediate_and_sticky() {
        let mut capture = Origin::enabled().unwrap();
        capture.observe(40, &[7]).unwrap();
        let e = capture.observe(40, &[8]).unwrap_err();
        assert_eq!(e.fault, transport::SourceFault::SourceChanged);
        assert_eq!(e.diagnostic.cause, Cause::ConfigurationChanged);
        assert!(capture.observe(40, &[7]).is_err());
    }

    fn mapped_page(channels: u8, version: u8, alternate: bool) -> Vec<u8> {
        let mut packet = b"OpusHead".to_vec();
        packet.extend([version, channels]);
        packet.extend(120u16.to_le_bytes());
        packet.extend(48000u32.to_le_bytes());
        packet.extend((-257i16).to_le_bytes());
        packet.extend([1, if alternate { 3 } else { channels }, 0]);
        for c in 0..channels {
            packet.push(if alternate {
                if c % 3 == 0 { 255 } else { c % 3 }
            } else {
                c
            });
        }
        if version != 1 {
            packet.extend([0x83; 333]);
        }
        let laces = packet.len() / 255 + 1;
        let mut page = vec![0; 27 + laces];
        page[..6].copy_from_slice(b"OggS\0\x02");
        page[14..18].copy_from_slice(&123u32.to_le_bytes());
        page[26] = laces as u8;
        page[27..].fill(255);
        page[26 + laces] = (packet.len() % 255) as u8;
        page.extend(packet);
        recompute_page_crc(&mut page);
        page
    }
    fn recompute_page_crc(page: &mut [u8]) {
        page[22..26].fill(0);
        let table: [u32; 256] = std::array::from_fn(|n| {
            (0..8).fold((n as u32) << 24, |v, _| {
                (v << 1) ^ if v >> 31 != 0 { 0x04c11db7 } else { 0 }
            })
        });
        let crc = page.iter().fold(0u32, |v, b| {
            (v << 8) ^ table[((v >> 24) as u8 ^ b) as usize]
        });
        page[22..26].copy_from_slice(&crc.to_le_bytes());
    }
    #[test]
    fn mapped_roles_extensions_duplicate_unused_and_silence_join_full_original() {
        for channels in 1..=8 {
            for version in [1, 15] {
                for alternate in [false, true] {
                    let page = mapped_page(channels, version, alternate);
                    let mut original = Origin::enabled().unwrap();
                    for (at, part) in page.chunks(13).enumerate() {
                        original.observe((at * 13) as u64, part).unwrap();
                    }
                    let header = original.header().unwrap();
                    assert_eq!(header.channels, channels);
                    let mut f = facts();
                    f.mask = header.mask() as u32;
                    let captured = capture(&original, f, &observation(), Some(POLICY))
                        .unwrap()
                        .unwrap();
                    assert!(captured.qualifies(&captured.source, POLICY, -257));
                    assert_eq!(captured.application, eq::HeaderApplication::AppliedOnce);
                    let mut wrong_roles = f;
                    wrong_roles.mask <<= 2;
                    assert!(
                        capture(&original, wrong_roles, &observation(), Some(POLICY))
                            .unwrap()
                            .is_none()
                    );
                }
            }
        }
    }
    #[test]
    fn same_parsed_mapped_header_different_extension_revokes_original() {
        let page = mapped_page(8, 15, true);
        let mut changed = page.clone();
        *changed.last_mut().unwrap() ^= 1;
        recompute_page_crc(&mut changed);
        let mut first = Origin::enabled().unwrap();
        first.observe(0, &page).unwrap();
        let mut second = Origin::enabled().unwrap();
        second.observe(0, &changed).unwrap();
        assert_eq!(first.header(), second.header());
        assert_ne!(
            first.summary().unwrap().unwrap().fingerprint,
            second.summary().unwrap().unwrap().fingerprint
        );
        let error = first.observe(0, &changed).unwrap_err();
        assert_eq!(error.fault, transport::SourceFault::SourceChanged);
        assert_eq!(error.diagnostic.cause, Cause::ConfigurationChanged);
        assert!(first.observe(0, &page).is_err());
        assert!(first.summary().is_err());
    }
}

#[cfg(test)]
mod owner_geometry_controls {
    use super::*;
    #[test]
    fn native_owner_geometry_requires_the_exact_authenticated_compiled_policy() {
        assert_eq!(
            owner_geometry(None),
            native_reservation::OwnerGeometry::legacy()
        );
        let mut foreign = POLICY;
        foreign.decoder_policy_sha256[0] ^= 1;
        assert_eq!(
            owner_geometry(Some(foreign)),
            native_reservation::OwnerGeometry::legacy()
        );
        assert_eq!(owner_geometry(Some(POLICY)), OWNER_GEOMETRY);
    }
}

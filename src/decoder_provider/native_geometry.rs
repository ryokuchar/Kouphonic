//! Source-bound native owner geometry. No codec/output permission is granted.
//! Full WV frame/pool envelopes replace their legacy payload rows, rather than
//! adding another AVFrame or a second copy of the same native PCM payload.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "Historical models are constructed by geometry and reservation controls")
)]
enum Model {
    LegacyPartial,
    GuardedWavpack18Frames65536,
    R73AdtsGuardedWavpack18Frames65536,
    R75Wavpack18Frames150000,
    R80AacAlacWavpack18Frames150000,
    R84SelectedMovWavpack18Frames150000,
    S1aR15TypedOwner944,
    S1aR2R15TypedOwner944,
    S1FrameR2Root416,
    S1Md5R1Root88,
    S1AvioR1Context272,
    S1AvioBufferR1Context296,
    S1FormatR1Root592,
    S1CodecR1Root864,
    S1OpusR1State4710632,
    S1CommonR1Decoder240,
    S1CommonChildrenR1Roots728,
    S1OpusPoolR1,
    S1PoolControlsR1,
    S1FramePoolR1,
    S1BufferRefsR1,
    S1CowR1,
    S1PacketR1,
    S1PacketSuccessorR1,
    S1OggAssemblyR1,
    S1OggControlsR1,
    S1OggReadoutR1,
    S1OggStructuresR1,
    S1OggExtradataR1,
    S1CodecExtradataR1,
    S1PacketPropertiesR1,
    S1PacketSkipR1,
    S1PacketCopiesR1,
    S1PacketOwnerlessR1,
    S1PacketPropsR1,
    S1FrameDescriptorR1,
    S1FrameArrayR1,
    S1FrameArraySuccessorR1,
    S1FrameBackingR1,
    S1CodecPrivateR1,
    S1AacElementsR1,
    S1AlacScratchR1,
    S1FlacScratchR1,
    S1WavpackBlocksR1,
    S1WavpackTableR1,
    S1WavpackPcmR1,
    S1WavpackControlsR1,
    S1WavpackFramePoolR1,
    S1WavpackArraysR1,
    S1FlacFramePoolR1,
    S1FlacPcmR1,
    S1MovAudioR1,
    S1StreamObjectsR1,
    S1DemuxTablesR1,
    S1MovIndexR1,
    S1MovAacR1,
    S1FormatPacketsR1,
    S1FormatPrivateR1,
    S1MovStreamPrivateR1,
    S1FormatDefaultR1,
    S1FormatUrlR1,
    Application1005,
    Application1005Heap,
}

/// Matched native Ogg byte buffers only; not metadata, frame, packet/control or
/// allocator bookkeeping. One serial is authenticated before callback success.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OggBuffers {
    pub maximum_assembly_requested: usize,
    pub assembly_move_peak_requested: usize,
    pub saved_assembly_move_peak_requested: usize,
    pub avio_retained_requested: usize,
    pub avio_move_peak_requested: usize,
}
impl OggBuffers {
    pub(crate) fn matched() -> Option<Self> {
        // oggdec.c DECODER_BUFFER_SIZE/MAX_PAGE_SIZE, buf_realloc; mem.c's
        // existing per-allocation limit, not a selected packet-size guess.
        let ceiling = super::components::MAX_ALLOCATION_BYTES;
        let mut current = 65_307usize;
        let mut move_peak = current.checked_add(64)?;
        let mut saved_peak = move_peak.checked_mul(2)?;
        loop {
            let next = current.checked_mul(2)?;
            let request = next.checked_add(64)?;
            if request > ceiling {
                break;
            }
            let old = current.checked_add(64)?;
            move_peak = move_peak.max(old.checked_add(request)?);
            // Both ogg_get_length save/restore pairs are serial, not nested.
            // Saving duplicates current bufsize; it does not shrink during
            // the saved scan. Saved size<=old current size at every growth.
            saved_peak = saved_peak.max(old.checked_mul(2)?.checked_add(request)?);
            current = next;
        }
        let maximum_assembly_requested = current.checked_add(64)?;
        saved_peak = saved_peak.max(maximum_assembly_requested.checked_mul(2)?);
        // ffio_ensure_seekback(MAX_PAGE_SIZE), custom max_packet_size0 and
        // seekable0: requested page + IO_BUFFER_SIZE -1. Growth/shrink both
        // retain the original buffer until the successful replacement exists.
        let avio_retained_requested = 65_307usize.checked_add(32_768)?.checked_sub(1)?;
        Some(Self {
            maximum_assembly_requested,
            assembly_move_peak_requested: move_peak,
            saved_assembly_move_peak_requested: saved_peak,
            avio_retained_requested,
            avio_move_peak_requested: avio_retained_requested.checked_add(32_768)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OwnerGeometry(Model);
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "Historical constructors and grants remain available to verification controls")
)]
impl OwnerGeometry {
    // The closed child adds only its own grant/static cost; all older grants project exactly.
    const fn base_model(self)->Model {match self.0{Model::S1FormatDefaultR1 | Model::S1FormatUrlR1 | Model::Application1005 | Model::Application1005Heap=>Model::S1MovStreamPrivateR1,other=>other}}
    /// Current original Slot, independently bound by the loaded limits query.
    /// Historical component models and their recorded geometry remain intact.
    pub(crate) const fn application1005()->Self{Self(Model::Application1005)}
    pub(crate) const fn application1005_heap()->Self{Self(Model::Application1005Heap)}
    pub(crate) const fn s1_format_url_r1()->Self{Self(Model::S1FormatUrlR1)}
    pub(crate) const fn format_url_grant(self)->Option<usize>{if matches!(self.0,Model::S1FormatUrlR1 | Model::Application1005 | Model::Application1005Heap){Some(1)}else{None}}
    pub(crate) const fn s1_format_default_r1()->Self{Self(Model::S1FormatDefaultR1)}
    pub(crate) const fn format_default_grant(self)->Option<usize>{if matches!(self.0,Model::S1FormatDefaultR1 | Model::S1FormatUrlR1 | Model::Application1005 | Model::Application1005Heap){Some(3)}else{None}}

    pub(crate) const fn legacy() -> Self {
        Self(Model::LegacyPartial)
    }
    /// Only the exact compiled runtime/source binding may publish this fact.
    pub(crate) const fn guarded_wv18_65536() -> Self {
        Self(Model::GuardedWavpack18Frames65536)
    }
    /// Exact R73 controls: Session1232/State1208/Decoder1136, Io928.
    /// This becomes reachable only through a matching compiled policy binding.
    pub(crate) const fn r73_adts_guarded_wv18_65536() -> Self {
        Self(Model::R73AdtsGuardedWavpack18Frames65536)
    }
    pub(crate) const fn r75_wv18_150000() -> Self {
        Self(Model::R75Wavpack18Frames150000)
    }
    /// Exact merged R77/R80/R78 x64 layout: Session1360 contains
    /// State1336/Decoder1264 once; original canceled Arc remains separate.
    pub(crate) const fn r80_aac_alac_wv18_150000() -> Self {
        Self(Model::R80AacAlacWavpack18Frames150000)
    }
    /// Exact reviewed selected-only MOV constructor; unopened format stream
    /// controls remain. This factual model alone grants no profile permission.
    pub(crate) const fn r84_selected_mov_wv18_150000() -> Self {
        Self(Model::R84SelectedMovWavpack18Frames150000)
    }
    /// Exact S1a ABI2 successor: Io944, fixed Slot1520, typed grant34656.
    pub(crate) const fn s1a_r15_typed_owner944() -> Self {
        Self(Model::S1aR15TypedOwner944)
    }
    /// Follow-up protected primary/cleanup diagnostics add32 static bytes.
    pub(crate) const fn s1a_r2_r15_typed_owner944() -> Self {
        Self(Model::S1aR2R15TypedOwner944)
    }
    /// Policy23: original Frame root ticket, separate from native child/control rows.
    pub(crate) const fn s1_frame_r2_root416() -> Self {
        Self(Model::S1FrameR2Root416)
    }
    /// Policy24 adds the adapter's fixed FLAC MD5 state, not native codec hash children.
    pub(crate) const fn s1_md5_r1_root88() -> Self {
        Self(Model::S1Md5R1Root88)
    }
    /// Policy25 admits the fixed custom FFIOContext only, one before replacement.
    pub(crate) const fn s1_avio_r1_context272() -> Self { Self(Model::S1AvioR1Context272) }
    pub(crate) const fn s1_format_r1_root592() -> Self { Self(Model::S1FormatR1Root592) }
    pub(crate) const fn s1_codec_r1_root864() -> Self { Self(Model::S1CodecR1Root864) }
    pub(crate) const fn s1_opus_pool_r1()->Self{Self(Model::S1OpusPoolR1)}
    pub(crate) const fn opus_pool_grant(self)->Option<usize>{match self.base_model(){Model::S1OpusPoolR1=>Some(737376),Model::S1PoolControlsR1=>Some(737952),Model::S1FramePoolR1=>Some(738160),Model::S1BufferRefsR1=>Some(739024),Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1=>Some(2582880),_=>None}}
    pub(crate) const fn s1_ogg_controls_r1()->Self{Self(Model::S1OggControlsR1)}
    pub(crate) const fn s1_ogg_readout_r1()->Self{Self(Model::S1OggReadoutR1)}
    pub(crate) const fn s1_ogg_structures_r1()->Self{Self(Model::S1OggStructuresR1)}
    pub(crate) const fn s1_ogg_extradata_r1()->Self{Self(Model::S1OggExtradataR1)}
    pub(crate) const fn s1_codec_extradata_r1()->Self{Self(Model::S1CodecExtradataR1)}
    pub(crate) const fn s1_packet_properties_r1()->Self{Self(Model::S1PacketPropertiesR1)}
    pub(crate) const fn s1_packet_skip_r1()->Self{Self(Model::S1PacketSkipR1)}
    pub(crate) const fn s1_packet_copies_r1()->Self{Self(Model::S1PacketCopiesR1)}
    pub(crate) const fn s1_aac_elements_r1()->Self{Self(Model::S1AacElementsR1)}
    pub(crate) const fn s1_alac_scratch_r1()->Self{Self(Model::S1AlacScratchR1)}
    /// Policy82:100 MOV or33 shared-index requests; no earlier payload subtraction.
    pub(crate) const fn s1_mov_aac_r1()->Self{Self(Model::S1MovAacR1)}
    pub(crate) const fn s1_mov_stream_private_r1()->Self{Self(Model::S1MovStreamPrivateR1)}
    pub(crate) const fn mov_stream_private_grant(self,kind:super::Kind)->Option<usize>{if matches!(self.base_model(),Model::S1MovStreamPrivateR1)&&matches!(kind,super::Kind::Mp4){Some(54528)}else{None}}
    pub(crate) const fn s1_format_private_r1()->Self{Self(Model::S1FormatPrivateR1)}
    pub(crate) const fn format_private_grant(self,kind:super::Kind)->Option<usize>{if matches!(self.base_model(),Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1){match kind{super::Kind::Mp4=>Some(568),super::Kind::Flac=>Some(80),super::Kind::WavPack=>Some(160),_=>None}}else{None}}
    pub(crate) const fn s1_format_packets_r1()->Self{Self(Model::S1FormatPacketsR1)}
    pub(crate) const fn format_packet_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(208)}else{None}}
    pub(crate) const fn aac_tx_grants(self)->Option<[usize;2]>{if matches!(self.base_model(),Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some([4360016,895128])}else{None}}
    pub(crate) const fn s1_mov_index_r1()->Self{Self(Model::S1MovIndexR1)}
    pub(crate) const fn mov_index_grant(self,mp4:bool)->Option<usize>{if matches!(self.base_model(),Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(if mp4{100*8388608}else{33*8388608})}else{None}}
    pub(crate) const fn s1_demux_tables_r1()->Self{Self(Model::S1DemuxTablesR1)}
    pub(crate) const fn demux_tables_grant(self,mov:bool)->Option<usize>{if matches!(self.base_model(),Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(if mov{(6*32+1)*8388608+512}else{512})}else{None}}
    pub(crate) const fn s1_stream_objects_r1()->Self{Self(Model::S1StreamObjectsR1)}
    pub(crate) const fn stream_objects_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(70400)}else{None}}
    pub(crate) const fn s1_mov_audio_r1()->Self{Self(Model::S1MovAudioR1)}
    pub(crate) const fn mov_framepool_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(432)}else{None}}
    pub(crate) const fn mov_pcm_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(4195368)}else{None}}
    pub(crate) const fn mov_controls_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(6376)}else{None}}
    pub(crate) const fn s1_flac_pcm_r1()->Self{Self(Model::S1FlacPcmR1)}
    pub(crate) const fn flac_pcm_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(4195368)}else{None}}
    pub(crate) const fn flac_controls_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(6376)}else{None}}
    pub(crate) const fn s1_flac_framepool_r1()->Self{Self(Model::S1FlacFramePoolR1)}
    pub(crate) const fn flac_framepool_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(432)}else{None}}
    pub(crate) const fn s1_wavpack_arrays_r1()->Self{Self(Model::S1WavpackArraysR1)}
    pub(crate) const fn wavpack_arrays_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(672)}else{None}}
    pub(crate) const fn s1_wavpack_framepool_r1()->Self{Self(Model::S1WavpackFramePoolR1)}
    pub(crate) const fn wavpack_framepool_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(432)}else{None}}
    pub(crate) const fn s1_wavpack_controls_r1()->Self{Self(Model::S1WavpackControlsR1)}
    pub(crate) const fn wavpack_controls_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(13896)}else{None}}
    pub(crate) const fn s1_wavpack_pcm_r1()->Self{Self(Model::S1WavpackPcmR1)}
    pub(crate) const fn wavpack_pcm_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(21604488)}else{None}}
    pub(crate) const fn s1_wavpack_table_r1()->Self{Self(Model::S1WavpackTableR1)}
    pub(crate) const fn wavpack_table_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(280)}else{None}}
    pub(crate) const fn s1_wavpack_blocks_r1()->Self{Self(Model::S1WavpackBlocksR1)}
    pub(crate) const fn wavpack_block_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(18*68464)}else{None}}
    pub(crate) const fn s1_flac_scratch_r1()->Self{Self(Model::S1FlacScratchR1)}
    pub(crate) const fn flac_scratch_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(5013600)}else{None}}
    pub(crate) const fn alac_scratch_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(50331520)}else{None}}
    pub(crate) const fn aac_element_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(141934592)}else{None}}
    pub(crate) const fn s1_codec_private_r1()->Self{Self(Model::S1CodecPrivateR1)}
    pub(crate) const fn codec_private_requests(self)->Option<[usize;4]>{
        if matches!(self.base_model(),Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){return Some([35456,152,272,80]);}
        if matches!(self.base_model(),Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){return Some([35456,152,272,72]);}
        if matches!(self.base_model(),Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some([35456,152,264,72])}else{None}
    }
    pub(crate) const fn s1_frame_backing_r1()->Self{Self(Model::S1FrameBackingR1)}
    pub(crate) const fn s1_frame_array_successor_r1()->Self{Self(Model::S1FrameArraySuccessorR1)}
    pub(crate) const fn s1_frame_array_r1()->Self{Self(Model::S1FrameArrayR1)}
    pub(crate) const fn s1_frame_descriptor_r1()->Self{Self(Model::S1FrameDescriptorR1)}
    pub(crate) const fn s1_packet_props_r1()->Self{Self(Model::S1PacketPropsR1)}
    pub(crate) const fn s1_packet_ownerless_r1()->Self{Self(Model::S1PacketOwnerlessR1)}
    pub(crate) const fn ogg_control_grant(self)->Option<usize>{match self.base_model(){Model::S1OggControlsR1=>Some(56),Model::S1OggReadoutR1=>Some(65081),Model::S1OggStructuresR1=>Some(67417),Model::S1OggExtradataR1=>Some(132506),Model::S1CodecExtradataR1=>Some(197595),Model::S1PacketPropertiesR1=>Some(216795),Model::S1PacketSkipR1=>Some(218275),Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1=>Some(223875),Model::S1FrameArraySuccessorR1=>Some(222519),Model::S1FrameArrayR1=>Some(222471),Model::S1FrameDescriptorR1=>Some(222423),Model::S1PacketPropsR1=>Some(222263),Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1=>Some(220195),_=>None}}
    pub(crate) const fn s1_ogg_assembly_r1()->Self{Self(Model::S1OggAssemblyR1)}
    pub(crate) const fn ogg_assembly_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(25165824)}else{None}}
    pub(crate) const fn s1_packet_successor_r1()->Self{Self(Model::S1PacketSuccessorR1)}
    pub(crate) const fn s1_packet_r1()->Self{Self(Model::S1PacketR1)}
    pub(crate) const fn packet_grant(self)->Option<usize>{match self.base_model(){Model::S1PacketR1=>Some(16778848),Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1=>Some(80220024),_=>None}}
    pub(crate) const fn s1_cow_r1()->Self{Self(Model::S1CowR1)}
    pub(crate) const fn s1_buffer_refs_r1()->Self{Self(Model::S1BufferRefsR1)}
    pub(crate) const fn s1_frame_pool_r1()->Self{Self(Model::S1FramePoolR1)}
    pub(crate) const fn s1_pool_controls_r1()->Self{Self(Model::S1PoolControlsR1)}
    pub(crate) const fn matched_pool_controls(self)->bool{matches!(self.base_model(),Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1)}
    /// Exact selected containing BufferFrame and three Packet roots, count1 each.
    pub(crate) const fn s1_common_children_r1_roots728()->Self{Self(Model::S1CommonChildrenR1Roots728)}
    pub(crate) const fn common_child_grants(self)->Option<[usize;4]>{if matches!(self.base_model(),Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some([416,104,104,104])}else{None}}
    /// Versioned native sizes v1: D240 includes payload32, internal152 once; Frame/Packet728 excluded.
    pub(crate) const fn s1_common_r1_decoder240()->Self{Self(Model::S1CommonR1Decoder240)}
    pub(crate) const fn common_decoder_grant(self)->Option<usize>{
        if matches!(self.base_model(),Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){return Some(248);}
        if matches!(self.base_model(),Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(240)}else{None}
    }
    pub(crate) const fn s1_opus_r1_state4710632()->Self{Self(Model::S1OpusR1State4710632)}
    pub(crate) const fn opus_state_grant(self)->Option<usize>{if matches!(self.base_model(),Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(4_710_632)}else{None}}
    pub(crate) const fn codec_root_grant(self) -> Option<usize> {
        if matches!(self.base_model(),Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(864)}else{None}
    }
    pub(crate) const fn format_root_grant(self) -> Option<usize> {
        if matches!(self.base_model(),Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){return Some(632);}
        if matches!(self.base_model(),Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(592)}else{None}
    }
    pub(crate) const fn s1_avio_buffer_r1_context296() -> Self { Self(Model::S1AvioBufferR1Context296) }
    pub(crate) const fn avio_context_grant(self) -> Option<usize> {
        match self.base_model() { Model::S1AvioBufferR1Context296|Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1=>Some(296),Model::S1AvioR1Context272=>Some(272),_=>None }
    }
    pub(crate) const fn avio_buffer_grant(self) -> Option<usize> {
        if matches!(self.base_model(),Model::S1AvioBufferR1Context296|Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1){Some(3*8*1024*1024)}else{None}
    }
    pub(crate) const fn md5_source_grant(self) -> Option<usize> {
        if matches!(self.base_model(), Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1) {
            Some(176)
        } else {
            None
        }
    }
    pub(crate) const fn adapter_frame_roots(self) -> Option<AdapterFrameRoots> {
        if matches!(self.base_model(), Model::S1FrameR2Root416 | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1) {
            Some(AdapterFrameRoots {
                origin_reserved: false,
            })
        } else {
            None
        }
    }
    pub(crate) const fn adapter_static_controls(self) -> usize {
        if matches!(self.0,Model::Application1005Heap){return kouphonic_ffmpeg_host::storage_policy::KNOWN_STATIC;}
        if matches!(self.0,Model::Application1005){return 111184;}
        let base=match self.base_model() {
            Model::S1aR15TypedOwner944 => 1520,
            Model::S1aR2R15TypedOwner944 => 1552,
            Model::S1FrameR2Root416 => 1616,
            Model::S1Md5R1Root88 => 1680,
            Model::S1AvioR1Context272 => 1744,
            Model::S1AvioBufferR1Context296 => 1944,
            Model::S1FormatR1Root592 => 2008,
            Model::S1CodecR1Root864 => 2080,
            Model::S1OpusR1State4710632 => 2320,
            Model::S1CommonR1Decoder240 => 2528,
            Model::S1CommonChildrenR1Roots728 => 2880,
            Model::S1OpusPoolR1 => 3392,
            Model::S1PoolControlsR1 => 3760,
            Model::S1FramePoolR1 => 3848,Model::S1BufferRefsR1=>4552,Model::S1CowR1=>5592,Model::S1PacketR1=>7160,Model::S1PacketSuccessorR1=>8904,Model::S1OggAssemblyR1=>9160,Model::S1OggControlsR1=>9352,Model::S1OggReadoutR1=>9448,Model::S1OggStructuresR1=>9944,Model::S1OggExtradataR1=>10040,Model::S1CodecExtradataR1=>10144,Model::S1PacketPropertiesR1=>11640,Model::S1PacketSkipR1=>13136,Model::S1PacketCopiesR1=>13296,Model::S1PacketOwnerlessR1=>14896,Model::S1PacketPropsR1=>15328,Model::S1FrameDescriptorR1=>15952,Model::S1WavpackPcmR1=>38072,Model::S1WavpackControlsR1=>51200,Model::S1WavpackArraysR1=>52632,Model::S1FlacFramePoolR1=>52912,Model::S1FlacPcmR1=>60496,Model::S1MovAudioR1=>68360,Model::S1StreamObjectsR1=>79960,Model::S1DemuxTablesR1=>94224,Model::S1MovIndexR1=>107040,Model::S1FormatPacketsR1=>107472,Model::S1MovStreamPrivateR1=>109800,Model::S1FormatPrivateR1=>107648,Model::S1MovAacR1=>107056,Model::S1WavpackFramePoolR1=>51480,Model::S1WavpackTableR1=>35360,Model::S1WavpackBlocksR1=>35096,Model::S1FlacScratchR1=>33952,Model::S1AlacScratchR1=>33576,Model::S1AacElementsR1=>33096,Model::S1CodecPrivateR1=>18624,Model::S1FrameBackingR1=>18464,Model::S1FrameArraySuccessorR1=>16896,Model::S1FrameArrayR1=>16848,
            _ => 0,
        };
        if matches!(self.0,Model::S1FormatDefaultR1 | Model::S1FormatUrlR1){base+200+152+if matches!(self.0,Model::S1FormatUrlR1){200+152}else{0}}else{base}
    }
    pub(crate) const fn typed_source_grant(self) -> Option<usize> {
        if matches!(
            self.base_model(),
            Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        ) {
            Some(2 * 944 + 32768)
        } else {
            None
        }
    }
    pub(crate) const fn selected_mov_only(self) -> bool {
        matches!(
            self.base_model(),
            Model::R84SelectedMovWavpack18Frames150000
                | Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        )
    }
    pub(crate) const fn matched_r3_fixed_controls(self) -> bool {
        matches!(
            self.base_model(),
            Model::R80AacAlacWavpack18Frames150000
                | Model::R84SelectedMovWavpack18Frames150000
                | Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        )
    }
    pub(crate) const fn wv_all_seeks_reconstruct(self) -> bool {
        matches!(
            self.base_model(),
            Model::R75Wavpack18Frames150000
                | Model::R80AacAlacWavpack18Frames150000
                | Model::R84SelectedMovWavpack18Frames150000
                | Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        )
    }
    pub(crate) const fn wv_150000(self) -> bool {
        matches!(
            self.base_model(),
            Model::R75Wavpack18Frames150000
                | Model::R80AacAlacWavpack18Frames150000
                | Model::R84SelectedMovWavpack18Frames150000
                | Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        )
    }
    pub(crate) const fn guarded_wv(self) -> bool {
        matches!(
            self.base_model(),
            Model::GuardedWavpack18Frames65536
                | Model::R73AdtsGuardedWavpack18Frames65536
                | Model::R75Wavpack18Frames150000
                | Model::R80AacAlacWavpack18Frames150000
                | Model::R84SelectedMovWavpack18Frames150000
                | Model::S1aR15TypedOwner944
                | Model::S1aR2R15TypedOwner944
                | Model::S1FrameR2Root416
                | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1
        )
    }
    pub(crate) const fn rust_session_backing(self) -> usize {
        match self.base_model() {
            Model::S1aR15TypedOwner944
            | Model::S1aR2R15TypedOwner944
            | Model::S1FrameR2Root416
            | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1 => 0,
            // Original canceled Arc24 plus Session Arc header16+payload1232.
            Model::R73AdtsGuardedWavpack18Frames65536 => 1272,
            // The new merged actual native witness is required before binding.
            Model::R75Wavpack18Frames150000 => 1344,
            Model::R80AacAlacWavpack18Frames150000 | Model::R84SelectedMovWavpack18Frames150000 => {
                24 + 16 + 1360
            }
            _ => 936,
        }
    }
    pub(crate) const fn io_reconstruction_peak(self) -> usize {
        match self.base_model() {
            Model::S1aR15TypedOwner944
            | Model::S1aR2R15TypedOwner944
            | Model::S1FrameR2Root416
            | Model::S1Md5R1Root88 | Model::S1AvioR1Context272 | Model::S1AvioBufferR1Context296 | Model::S1FormatR1Root592 | Model::S1CodecR1Root864 | Model::S1OpusR1State4710632 | Model::S1CommonR1Decoder240 | Model::S1CommonChildrenR1Roots728 | Model::S1OpusPoolR1 | Model::S1PoolControlsR1 | Model::S1FramePoolR1 | Model::S1BufferRefsR1 | Model::S1CowR1 | Model::S1PacketR1 | Model::S1PacketSuccessorR1 | Model::S1OggAssemblyR1 | Model::S1OggControlsR1 | Model::S1OggReadoutR1 | Model::S1OggStructuresR1 | Model::S1OggExtradataR1 | Model::S1CodecExtradataR1 | Model::S1PacketPropertiesR1 | Model::S1PacketSkipR1 | Model::S1PacketCopiesR1 | Model::S1PacketOwnerlessR1 | Model::S1PacketPropsR1 | Model::S1FrameDescriptorR1 | Model::S1FrameArrayR1 | Model::S1FrameArraySuccessorR1 | Model::S1FrameBackingR1 | Model::S1CodecPrivateR1 | Model::S1AacElementsR1 | Model::S1AlacScratchR1 | Model::S1FlacScratchR1 | Model::S1WavpackBlocksR1 | Model::S1WavpackTableR1 | Model::S1WavpackPcmR1 | Model::S1WavpackControlsR1 | Model::S1WavpackFramePoolR1 | Model::S1WavpackArraysR1 | Model::S1FlacFramePoolR1 | Model::S1FlacPcmR1 | Model::S1MovAudioR1 | Model::S1StreamObjectsR1 | Model::S1DemuxTablesR1 | Model::S1MovIndexR1 | Model::S1MovAacR1 | Model::S1MovStreamPrivateR1 | Model::S1FormatPrivateR1 | Model::S1FormatPacketsR1 => 2 * 944,
            Model::R73AdtsGuardedWavpack18Frames65536
            | Model::R75Wavpack18Frames150000
            | Model::R80AacAlacWavpack18Frames150000
            | Model::R84SelectedMovWavpack18Frames150000 => 2 * 928,
            _ => 2 * 632,
        }
    }
}

/// Full source grant is acquired before native construction; phase is an alternative
/// projection of that same grant, never a second additive row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdapterFrameRoots {
    origin_reserved: bool,
}
impl AdapterFrameRoots {
    pub(crate) const fn root_requested(self) -> usize {
        416
    }
    pub(crate) const fn capacity(self) -> usize {
        2
    }
    pub(crate) const fn grant_requested(self) -> usize {
        832
    }
    pub(crate) const fn phase_count(self) -> usize {
        if self.origin_reserved { 2 } else { 1 }
    }
    pub(crate) const fn phase_requested(self) -> usize {
        self.phase_count() * 416
    }
    pub(crate) fn reserve_origin(&mut self) {
        self.origin_reserved = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LegacyFrame {
    pub selected_payload: usize,
    pub residual_payload: usize,
    pub residual_wrappers: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GuardedWvFrame {
    pub native_channels_bound: usize,
    pub native_samples_bound: usize,
    pub unit_requested: usize,
    pub fdec_and_pointer_growth_requested: usize,
    pub origin_reserved: bool,
    pub old_packet_payload: usize,
}
impl GuardedWvFrame {
    pub(crate) const fn before_construction() -> Self {
        Self::matched_frames(65_536)
    }
    pub(crate) const fn before_construction_150000() -> Self {
        Self::matched_frames(150_000)
    }
    // Only source-bound model constants call this. Native S32P/FLTP width4
    // remains independent from app ForceF64 staging. Alignment is per plane.
    const fn matched_frames(native_samples_bound: usize) -> Self {
        let payload = 18 * native_samples_bound.div_ceil(32) * 32 * 4;
        let arrays = 18 * 8 + (18 - 8) * 8;
        let cold_plane_controls = 18 * (88 + 48 + 24);
        let unit_requested = payload + arrays + cold_plane_controls + 104 + 168 + 64 + 416;
        Self {
            native_channels_bound: 18,
            native_samples_bound,
            unit_requested,
            fdec_and_pointer_growth_requested: 18 * 68_464 + 18 * 8 + 136,
            origin_reserved: false,
            old_packet_payload: 0,
        }
    }
    /// Full-envelope alternative: old/new frame sets may survive codec
    /// destruction, but two old/new heavy codec trees do not coexist there.
    pub(crate) fn frame_context_packet_controls_peak(self) -> Option<usize> {
        let frame_units: usize = if self.origin_reserved { 2 } else { 1 };
        self.unit_requested
            .checked_mul(frame_units)
            .and_then(|n| n.checked_add(self.fdec_and_pointer_growth_requested))
            // AVFrame416 is already inside each unit; AVPacket104 is not.
            .and_then(|n| n.checked_add(frame_units * 104))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameReservation {
    LegacyPartial(LegacyFrame),
    OwnedFlac(LegacyFrame),
    OwnedMovAudio(LegacyFrame),
    GuardedWv(GuardedWvFrame),
}
impl FrameReservation {
    /// Transfer the original adapter AVFrame416 from each containing phase unit.
    /// Codec-internal buffer_frame416 in FixedControls is a distinct owner.
    pub(crate) fn transfer_wavpack_arrays(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{p.unit_requested=p.unit_requested.checked_sub(18*8+10*8)?;Some(())},_=>None}}
    pub(crate) fn transfer_wavpack_framepool(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{p.unit_requested=p.unit_requested.checked_sub(168)?;Some(())},_=>None}}
    pub(crate) fn transfer_wavpack_controls(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{p.unit_requested=p.unit_requested.checked_sub(72+18*(88+48+24))?;Some(())},_=>None}}
    pub(crate) fn transfer_wavpack_pcm(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{let bytes=p.native_channels_bound.checked_mul(p.native_samples_bound.div_ceil(32))?.checked_mul(32)?.checked_mul(4)?;p.unit_requested=p.unit_requested.checked_sub(bytes)?;Some(())},_=>None}}
    pub(crate) fn transfer_wavpack_table(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{p.fdec_and_pointer_growth_requested=p.fdec_and_pointer_growth_requested.checked_sub(280)?;Some(())},_=>None}}
    pub(crate) fn transfer_wavpack_blocks(&mut self)->Option<()>{match self{Self::GuardedWv(p)=>{p.fdec_and_pointer_growth_requested=p.fdec_and_pointer_growth_requested.checked_sub(18*68464)?;Some(())},_=>None}}
    pub(crate) fn transfer_adapter_root(&mut self) -> Option<()> {
        match self {
            Self::LegacyPartial(p) | Self::OwnedFlac(p) | Self::OwnedMovAudio(p) => p.residual_wrappers = p.residual_wrappers.checked_sub(416)?,
            Self::GuardedWv(p) => p.unit_requested = p.unit_requested.checked_sub(416)?,
        }
        Some(())
    }
    pub(crate) const fn owned_mov_audio()->Self{Self::OwnedMovAudio(LegacyFrame{selected_payload:0,residual_payload:0,residual_wrappers:416+104})}
    pub(crate) const fn owned_flac()->Self{Self::OwnedFlac(LegacyFrame{selected_payload:0,residual_payload:0,residual_wrappers:416+104})}
    pub(crate) const fn legacy() -> Self {
        Self::LegacyPartial(LegacyFrame {
            selected_payload: 65_536 * 18 * 8,
            residual_payload: 0,
            residual_wrappers: 416 + 104,
        })
    }
    pub(crate) const fn guarded_wv() -> Self {
        Self::GuardedWv(GuardedWvFrame::before_construction())
    }
    pub(crate) const fn guarded_wv150000_pool112()->Self{let mut p=GuardedWvFrame::before_construction_150000();p.unit_requested+=8;Self::GuardedWv(p)}
    pub(crate) const fn guarded_wv150000() -> Self {
        Self::GuardedWv(GuardedWvFrame::before_construction_150000())
    }
    pub(crate) const fn all_seeks_reconstruct(self) -> bool {
        matches!(self, Self::GuardedWv(parts) if parts.native_samples_bound == 150_000)
    }
    pub(crate) fn legacy_parts(self) -> Option<LegacyFrame> {
        match self {
            Self::LegacyPartial(parts) | Self::OwnedFlac(parts) | Self::OwnedMovAudio(parts) => Some(parts),
            Self::GuardedWv(_) => None,
        }
    }
    pub(crate) fn selected(&mut self, codec: u32, bytes: usize) -> bool {
        match self {
            Self::OwnedFlac(_) if codec!=6=>return false,
            Self::OwnedFlac(_)=>(),
            Self::OwnedMovAudio(_) if !matches!(codec,1|2)=>return false,
            Self::OwnedMovAudio(_)=>(),
            Self::LegacyPartial(parts) => parts.selected_payload = bytes,
            // ABI2 CODEC_WAVPACK=4; this branch grants no other codec proof.
            Self::GuardedWv(_) if codec != 4 => return false,
            Self::GuardedWv(_) => (),
        }
        true
    }
    pub(crate) fn reserve_origin(&mut self, packet_payload: usize) -> Option<()> {
        match self {
            Self::LegacyPartial(parts) | Self::OwnedFlac(parts) | Self::OwnedMovAudio(parts) => {
                parts.residual_payload = parts
                    .residual_payload
                    .max(parts.selected_payload.checked_add(packet_payload)?);
            }
            Self::GuardedWv(parts) => {
                parts.origin_reserved = true;
                parts.old_packet_payload = parts.old_packet_payload.max(packet_payload);
                parts.frame_context_packet_controls_peak()?;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod ogg_buffer_controls {
    use super::*;
    #[test]
    fn native_ogg_original_allocation_guard_bounds_every_growth_and_saved_phase() {
        let bound = OggBuffers::matched().unwrap();
        assert_eq!(bound.maximum_assembly_requested, 8_359_360);
        assert_eq!(bound.assembly_move_peak_requested, 12_539_072);
        assert_eq!(bound.saved_assembly_move_peak_requested, 16_718_784);
        let mut before = 65_307usize;
        let mut accepted = 0;
        loop {
            let after = before * 2;
            if after + 64 > 8 * 1024 * 1024 {
                break;
            }
            // Independently enumerate every actual source doubling. A saved
            // scan's starting capacity cannot exceed its current old capacity.
            assert!(before + 64 + after + 64 <= bound.assembly_move_peak_requested);
            for saved in [65_307, before] {
                assert!(
                    saved + 64 + before + 64 + after + 64
                        <= bound.saved_assembly_move_peak_requested
                );
            }
            before = after;
            accepted += 1;
        }
        assert_eq!(accepted, 7);
        assert!(before + 64 <= 8 * 1024 * 1024 - 32);
        assert!(before * 2 + 64 > 8 * 1024 * 1024);
    }
    #[test]
    fn native_ogg_seekback_reserves_new_and_original_avio_buffers_before_free() {
        let bound = OggBuffers::matched().unwrap();
        assert_eq!(bound.avio_retained_requested, 98_074);
        assert_eq!(bound.avio_move_peak_requested, 130_842);
        assert!(bound.avio_retained_requested > 32_768);
        assert_eq!(
            bound.avio_move_peak_requested - bound.avio_retained_requested,
            32_768
        );
    }
}

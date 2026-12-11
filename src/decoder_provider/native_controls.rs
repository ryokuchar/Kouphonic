//! Matched x64 R3 fixed native allocation requests, not a complete native total.
//! Containing structures replace their public inline members. Codec children,
//! frames/pools, packets and demux variable tables/properties remain separate.
use super::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FixedControls {
    pub format_and_internal_packets: usize,
    pub custom_io: usize,
    pub format_private: usize,
    pub stream_roots_and_pointer_move: usize,
    pub mov_stream_private: usize,
    pub probe_codec_common: usize,
    pub selected_codec_common: usize,
}

impl FixedControls {
    #[cfg(test)]
    pub(super) fn matched(kind: Kind, probe_slots: usize) -> Option<Self> {
        Self::with_decoder_request(kind,probe_slots,208)
    }
    #[cfg(test)]
    pub(super) fn with_decoder_request(kind:Kind,probe_slots:usize,decoder:usize)->Option<Self>{Self::with_roots(kind,probe_slots,decoder,592)}
    pub(super) fn with_roots(kind:Kind,probe_slots:usize,decoder:usize,format:usize)->Option<Self>{
        // options.c allocates FormatContextInternal592, not its contained
        // FFFormatContext544; two independently allocated internal AVPackets.
        let format_and_internal_packets = format.checked_add(2 * 104)?;
        // FFIOContext272 includes the public AVIOContext200 once.
        let custom_io = 272;
        let format_private = match kind {
            Kind::Mp4 => 520,
            Kind::Adts => 0,
            Kind::Ogg => 40,
            Kind::WavPack => 112,
            Kind::Flac => 32,
        };
        // Actual adapter max_streams32 precedes avformat_open_input. Each
        // stream has FFStream864, CodecParameters176, its format AVCodecContext
        // 864 and StreamInfo104. The moving stream-pointer array retains old
        // and new requests; it is not a second set of stream payloads.
        let streams = 32usize;
        let stream_roots_and_pointer_move = streams
            .checked_mul(864 + 176 + 864 + 104)?
            .checked_add(streams.checked_add(streams - 1)?.checked_mul(8)?)?;
        let mov_stream_private = if kind == Kind::Mp4 {
            streams.checked_mul(1656)?
        } else {
            0
        };
        // Probe reuses each stream's format AVCodecContext above. Its actual
        // DecodeContext208 contains AVCodecInternal152; buffer_frame416 and
        // three packet104 allocations are independent. Codec-specific child
        // allocations are deliberately not covered by these common roots.
        let common = decoder.checked_add(416)?.checked_add(3 * 104)?;
        let probe_codec_common = probe_slots.checked_mul(common)?;
        // Selected Context::from_parameters owns another AVCodecContext864.
        // Its common roots may coexist with remaining format probe roots.
        let selected_codec_common = 864usize.checked_add(common)?;
        Some(Self {
            format_and_internal_packets,
            custom_io,
            format_private,
            stream_roots_and_pointer_move,
            mov_stream_private,
            probe_codec_common,
            selected_codec_common,
        })
    }

    pub(crate) fn requested_upper(self) -> Option<usize> {
        [
            self.format_and_internal_packets,
            self.custom_io,
            self.format_private,
            self.stream_roots_and_pointer_move,
            self.mov_stream_private,
            self.probe_codec_common,
            self.selected_codec_common,
        ]
        .into_iter()
        .try_fold(0usize, usize::checked_add)
    }
}

#[cfg(test)]
mod controls {
    use super::*;
    #[test]
    fn containing_native_controls_exclude_public_inline_members_and_reused_probe_contexts() {
        let mov = FixedControls::matched(Kind::Mp4, 32).unwrap();
        assert_eq!(mov.format_and_internal_packets, 800);
        assert_eq!(mov.custom_io, 272);
        assert_eq!(mov.stream_roots_and_pointer_move, 64_760);
        assert_eq!(mov.mov_stream_private, 52_992);
        assert_eq!(mov.probe_codec_common, 29_952);
        assert_eq!(mov.selected_codec_common, 1_800);
        assert_eq!(mov.requested_upper(), Some(151_096));
        let selected = FixedControls::matched(Kind::WavPack, 0).unwrap();
        assert_eq!(selected.probe_codec_common, 0);
        assert_eq!(selected.mov_stream_private, 0);
        assert_eq!(selected.requested_upper(), Some(67_744));
    }
}

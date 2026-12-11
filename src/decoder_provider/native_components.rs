//! Matched disjoint codec components: requested heap rows and the separately
//! qualified selected-LC retained-capacity row have explicit units. These are
//! not a complete codec/demux/allocator or process-memory total.
//!
//! Basis: D20/R24 matched-source rows and the x64 R66 layout witness. In
//! particular, ExtChannelElement contains ChannelElement, predictor and SBR
//! storage; none of those contained structs is added a second time.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KnownComponents {
    /// One codec's che[4][MAX_ELEM_ID=64] allocation geometry. Transform child
    /// allocations remain separate; an unused slot still contributes headroom.
    pub aac_extended_elements: usize,
    /// Complete R56 containing AACDecContext, including its packet CRC state.
    /// Conservative for the earlier admitted context35424 as well.
    pub aac_context: usize,
    pub aac_float_dsp: usize,
    /// Qualified retained-capacity upper for the matched selected AAC-LC TX
    /// paths. Constructor transients and arbitrary preselected probe profiles
    /// are not included; keep this separate from requested-component maxima.
    pub aac_lc_retained_tx_capacity_upper: usize,
    /// Conservative source-only requested heap peak for the frozen x64 float
    /// LC transform constructor, including completed/partial trees and work.
    /// This already contains retained TX children; never add the row above.
    pub aac_lc_transform_constructor_peak_upper: usize,
    /// Two independently retained av_fast_malloc buffers. The stereo32 case
    /// and eight-channel main case are alternatives, so take their maximum.
    pub flac_fast_scratch: usize,
    /// ALAC scratch is initialized before selected frame/channel admission.
    pub alac_scratch: usize,
    /// This maximum combines alternative codec kinds, never sums them as if
    /// each had its own simultaneous selected owner.
    pub maximum_joined_codec_components: usize,
    pub wavpack_block_control: usize,
    pub tx_context_control: usize,
}

pub(super) const AAC_CONTEXT_BYTES: usize = 35_456;
pub(super) const AAC_EXTENDED_ELEMENT_BYTES: usize = 554_432;
pub(super) const AAC_ELEMENT_SLOTS: usize = 4 * 64;
pub(super) const WAVPACK_FRAME_CONTEXT_BYTES: usize = 68_464;
pub(super) const TX_CONTEXT_BYTES: usize = 160;
pub(super) const MAX_ALLOCATION_BYTES: usize = 8 * 1024 * 1024;

const fn fast_capacity(demand: usize) -> usize {
    let grown = demand + demand / 16 + 32;
    if grown > MAX_ALLOCATION_BYTES {
        MAX_ALLOCATION_BYTES
    } else {
        grown
    }
}

impl KnownComponents {
    /// Rebuild the common requested-component maximum after ownership transfers.
    /// Removing a row from the formerly largest codec can expose another codec
    /// as the maximum. LC transform phases and WV controls remain separate.
    pub const fn recompute_requested_alternative_maximum(&mut self) {
        let aac = self.aac_context + self.aac_extended_elements + self.aac_float_dsp;
        let scratch = if self.alac_scratch > self.flac_fast_scratch {
            self.alac_scratch
        } else {
            self.flac_fast_scratch
        };
        self.maximum_joined_codec_components = if aac > scratch { aac } else { scratch };
    }

    /// Selected LC-only requested component envelope. TX constructor peak
    /// already includes completed children: use this phase bound, not their sum.
    /// Generic nonselected MOV probes remain separately and partially quoted.
    pub const fn selected_lc_requested_component_peak_upper(self) -> usize {
        self.aac_context
            + self.aac_extended_elements
            + self.aac_float_dsp
            + self.aac_lc_transform_constructor_peak_upper
    }

    /// Potential components kept by the original slot before native facts.
    /// Generic-probe common rows are partial. The LC-only child/phase rows stay
    /// distinct; selected layout/max_samples facts do not qualify other probes.
    pub const fn all_available() -> Self {
        let aac_extended_elements = AAC_ELEMENT_SLOTS * AAC_EXTENDED_ELEMENT_BYTES;
        let aac_float_dsp = 96;
        let aac_context = AAC_CONTEXT_BYTES;
        let aac_lc_retained_tx_capacity_upper = 90_736 + 4_352 * AAC_ELEMENT_SLOTS;
        let aac_lc_transform_constructor_peak_upper = 67_749_110;
        let flac_main = fast_capacity(4 * 8 * 65_536);
        let flac_stereo32 = 2 * fast_capacity(8 * 65_536);
        let flac_fast_scratch = if flac_main > flac_stereo32 {
            flac_main
        } else {
            flac_stereo32
        };
        let alac_scratch = 50_331_520;
        // Common requested components only. The selected-LC transform phase
        // remains separate; generic-probe transforms/WV/frame/demux are unjoined.
        let mut components = Self {
            aac_extended_elements,
            aac_context,
            aac_float_dsp,
            aac_lc_retained_tx_capacity_upper,
            aac_lc_transform_constructor_peak_upper,
            flac_fast_scratch,
            alac_scratch,
            maximum_joined_codec_components: 0,
            wavpack_block_control: WAVPACK_FRAME_CONTEXT_BYTES,
            tx_context_control: TX_CONTEXT_BYTES,
        };
        components.recompute_requested_alternative_maximum();
        components
    }
}

#[cfg(test)]
mod controls {
    use super::*;

    #[test]
    fn residual_alternatives_change_winner_without_joining_lc_phase() {
        let mut row = KnownComponents::all_available();
        row.aac_context = 0;
        row.aac_extended_elements = 0;
        row.recompute_requested_alternative_maximum();
        assert_eq!(row.maximum_joined_codec_components, 50_331_520);
        assert_eq!(row.selected_lc_requested_component_peak_upper(), 67_749_206);
        // Independently remove each winning alternative. A constant ALAC
        // fallback, stale maximum or AAC-only calculation cannot pass this.
        row.alac_scratch = 0;
        row.recompute_requested_alternative_maximum();
        assert_eq!(row.maximum_joined_codec_components, 2_228_256);
        row.flac_fast_scratch = 0;
        row.recompute_requested_alternative_maximum();
        assert_eq!(row.maximum_joined_codec_components, 96);
        row.aac_context = 35_456;
        row.recompute_requested_alternative_maximum();
        assert_eq!(row.maximum_joined_codec_components, 35_552);
        row.aac_extended_elements = 141_934_592;
        row.recompute_requested_alternative_maximum();
        assert_eq!(row.maximum_joined_codec_components, 141_970_144);
        assert_eq!(row.aac_lc_transform_constructor_peak_upper, 67_749_110);
    }

    #[test]
    fn contained_aac_state_is_reserved_once_for_all_256_slots() {
        let row = KnownComponents::all_available();
        assert_eq!(row.aac_extended_elements, 141_934_592);
        assert_eq!(row.aac_context, 35_456);
        assert_eq!(row.aac_lc_retained_tx_capacity_upper, 1_204_848);
        assert_eq!(row.aac_lc_transform_constructor_peak_upper, 67_749_110);
        assert_eq!(
            row.selected_lc_requested_component_peak_upper(),
            209_719_254
        );
        // The phase envelope includes retained transforms; no extra T(256).
        assert_eq!(
            row.selected_lc_requested_component_peak_upper(),
            row.maximum_joined_codec_components + row.aac_lc_transform_constructor_peak_upper
        );
        assert_eq!(row.maximum_joined_codec_components, 141_970_144);
        // The CRC state32 is contained, not another allocation or40byte model.
        assert_eq!(row.aac_context - 35_424, 32);
        // Measured ChannelElement117568/SBR393856 are already contained.
        assert!(row.maximum_joined_codec_components > row.alac_scratch);
    }

    #[test]
    fn flac_growth_and_alac_scratch_are_not_per_allocation_limits() {
        let row = KnownComponents::all_available();
        assert_eq!(fast_capacity(524_288), 557_088);
        assert_eq!(row.flac_fast_scratch, 2_228_256);
        assert_eq!(row.alac_scratch, 50_331_520);
        assert!(row.alac_scratch > MAX_ALLOCATION_BYTES);
        assert_eq!(fast_capacity(MAX_ALLOCATION_BYTES), MAX_ALLOCATION_BYTES);
    }
}

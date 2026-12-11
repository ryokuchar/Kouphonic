//! Logical decoder owner bounds. No allocation or process-budget permission.
use symphonia::core::packet::Packet;
pub use symphonia_codec_vorbis::full_resource::{
    Budget as VorbisBudget, FullQuote as VorbisFullQuote,
};
#[derive(Clone, Copy, Debug)]
pub enum VorbisConstruction {
    ProvisionalProbe,
    Open(crate::Segment),
    Reconstruction(crate::Segment),
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct OriginalVorbisReceipt {
    pub codec: symphonia_codec_vorbis::full_resource::Receipt,
    pub construction: VorbisConstruction,
}
/// Read-only source-bound report from an original live decoder, not a permit.
pub struct VorbisResourceView<'a> {
    pub(crate) source: &'a crate::SourceIdentity,
    pub(crate) original: &'a OriginalVorbisReceipt,
    pub(crate) selected_header_bytes: usize,
}
impl VorbisResourceView<'_> {
    pub fn source_identity(&self) -> &crate::SourceIdentity {
        self.source
    }
    pub fn construction(&self) -> VorbisConstruction {
        self.original.construction
    }
    pub fn codec(&self) -> &symphonia_codec_vorbis::full_resource::Receipt {
        &self.original.codec
    }
    pub fn selected_parameter_header_bytes(&self) -> usize {
        self.selected_header_bytes
    }
    /// Reader track and original selected params are distinct retained copies.
    pub fn external_parameter_retained_bytes(&self) -> usize {
        self.selected_header_bytes * 2
    }
    /// Reconstruction additionally retains the newly selected local params
    /// until its preroll/commit function returns. The codec clone is in quote.
    pub fn external_parameter_constructor_peak_bytes(&self) -> usize {
        self.selected_header_bytes
            * match self.original.construction {
                VorbisConstruction::Reconstruction(_) => 3,
                _ => 2,
            }
    }
}
/// The source and prepared original params remain borrowed until the same
/// selected constructor finishes; public scalar facts cannot construct this.
pub(crate) struct OriginalConstructorReservation<'a> {
    prepared: symphonia_codec_vorbis::full_resource::Prepared<'a>,
    source: &'a crate::SourceIdentity,
    construction: VorbisConstruction,
    cancel: &'a crate::Cancellation,
    budget: VorbisBudget,
}
pub(crate) fn vorbis_fault(q: symphonia_codec_vorbis::resource::QuoteError) -> crate::Error {
    use symphonia_codec_vorbis::resource::QuoteErrorKind as K;
    match q.kind {
        K::Canceled => crate::Error::Canceled,
        K::InvalidHeader
        | K::InvalidExtent
        | K::InvalidOrderedRun
        | K::InvalidTree
        | K::InvalidLookup => crate::Error::Invalid("Vorbis original setup grammar"),
        K::UnsupportedZeroDimensionVq => {
            crate::Error::Unsupported("Vorbis referenced zero-dimensional VQ")
        }
        _ => crate::Error::VorbisResource(q),
    }
}
impl<'a> OriginalConstructorReservation<'a> {
    pub(crate) fn acquire(
        params: &'a symphonia::core::codecs::audio::AudioCodecParameters,
        source: &'a crate::SourceIdentity,
        construction: VorbisConstruction,
        cancel: &'a crate::Cancellation,
        budget: VorbisBudget,
    ) -> crate::Result<Self> {
        cancel.check().map_err(|_| crate::Error::Canceled)?;
        let prepared = symphonia_codec_vorbis::full_resource::prepare(params, cancel.flag())
            .map_err(vorbis_fault)?;
        Ok(Self {
            prepared,
            source,
            construction,
            cancel,
            budget,
        })
    }
    pub(crate) fn construct(
        self,
        opts: &symphonia::core::codecs::audio::AudioDecoderOptions,
    ) -> crate::Result<(
        Box<dyn symphonia::core::codecs::audio::AudioDecoder>,
        OriginalVorbisReceipt,
    )> {
        // These original identity bytes are still owned by the calling source;
        // the constructor consumes the exact borrowed Prepared, not a relookup.
        if self.source.object_key.is_empty() {
            return Err(crate::Error::Invalid("original source identity"));
        }
        let (decoder, codec) = symphonia_codec_vorbis::VorbisDecoder::try_new_admitted(
            self.prepared,
            opts,
            self.cancel.shared_flag(),
            self.budget,
            |value| fallible_box(value).ok(),
        )
        .map_err(|e| match e {
            symphonia_codec_vorbis::resource::ConstructionError::Quote(q) => vorbis_fault(q),
            symphonia_codec_vorbis::resource::ConstructionError::Backend(e) => {
                crate::Error::Backend(e)
            }
        })?;
        self.cancel.check().map_err(|_| crate::Error::Canceled)?;
        Ok((
            decoder,
            OriginalVorbisReceipt {
                codec,
                construction: self.construction,
            },
        ))
    }
}
/// Process-lifetime table ownership is separate from decoder retirement.
pub fn vorbis_fft_process_resources() -> (u32, u64) {
    let mask = symphonia::core::dsp::fft::initialized_fft_tables();
    (mask, symphonia::core::dsp::fft::fft_table_bytes(mask))
}
#[derive(Clone, Copy, Debug)]
pub struct VorbisControlLayouts {
    pub decoder_inline_bytes: usize,
    pub expanded_inline_bytes: usize,
    pub codec_box_bytes: usize,
    pub per_thread_scope_bytes: usize,
    pub per_thread_fault_bytes: usize,
    pub fft_static_controls_bytes: usize,
    pub single_stream_ogg_map_node_bytes: usize,
}
pub fn vorbis_control_layouts() -> VorbisControlLayouts {
    let (scope, fault) = symphonia_codec_vorbis::full_resource::thread_control_bytes();
    VorbisControlLayouts {
        decoder_inline_bytes: std::mem::size_of::<crate::Decoder>(),
        expanded_inline_bytes: std::mem::size_of::<crate::expanded::Expanded>(),
        codec_box_bytes: std::mem::size_of::<symphonia_codec_vorbis::VorbisDecoder>(),
        per_thread_scope_bytes: scope,
        per_thread_fault_bytes: fault,
        fft_static_controls_bytes: symphonia::core::dsp::fft::fft_static_control_bytes(),
        single_stream_ogg_map_node_bytes: 1904,
    }
}

/// Checked boxed backing for the original selected constructor. The upstream
/// codec keeps safe Rust; this owner uses the same System allocator/layout that
/// Box::drop will return. No pointer is published until value initialization.
pub(crate) fn fallible_box<T>(value: T) -> crate::Result<Box<T>> {
    let layout = std::alloc::Layout::new::<T>();
    if layout.size() == 0 {
        return Ok(Box::new(value));
    }
    let pointer = unsafe { std::alloc::alloc(layout) }.cast::<T>();
    if pointer.is_null() {
        return Err(crate::Error::Limit("boxed codec allocation"));
    }
    // SAFETY: non-null allocation has exactly T's size/alignment; initialization
    // cannot panic, and the resulting Box is its sole owning deallocator.
    unsafe {
        pointer.write(value);
        Ok(Box::from_raw(pointer))
    }
}

/// The existing integer bridge backing and bounded callback plane table only.
/// Codec buffers, demux/source owners and caller destinations are separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBorrowResourceBound {
    pub maximum_frames: usize,
    pub integer_backing_bytes: usize,
    pub plane_table_bytes: usize,
}
pub const fn native_borrow_resource_bound(channels: usize) -> Option<NativeBorrowResourceBound> {
    if channels == 0 || channels > crate::MAX_POSITIONED_CHANNELS {
        return None;
    }
    let by_samples = crate::MAX_NATIVE_SAMPLES / channels;
    Some(NativeBorrowResourceBound {
        maximum_frames: if by_samples < crate::MAX_OUTPUT_FRAMES {
            by_samples
        } else {
            crate::MAX_OUTPUT_FRAMES
        },
        integer_backing_bytes: crate::MAX_NATIVE_SAMPLES * std::mem::size_of::<i32>(),
        plane_table_bytes: crate::MAX_POSITIONED_CHANNELS * std::mem::size_of::<&[f64]>(),
    })
}

pub const MP3_TAIL_PACKET_SLOTS: usize = 8;
pub const MP3_TAIL_MAX_PACKET_BYTES: usize = 1441;

/// Encoded tail only. Existing codec/demux/source/PCM owners remain separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mp3TailResourceBound {
    pub packet_slots: usize,
    pub maximum_packet_bytes: usize,
    pub packet_descriptor_bytes: usize,
    pub descriptor_backing_bytes: usize,
    pub encoded_backing_bytes: usize,
    /// Inline Option<Mp3Tail> inside Decoder, not a separate heap allocation.
    pub inline_control_bytes: usize,
    /// A popped descriptor can live on the stack while its old queue slot is
    /// uninitialized. Its payload remains one of the original eight buffers.
    pub in_flight_descriptor_bytes: usize,
    pub heap_allocation_count: usize,
}
impl Mp3TailResourceBound {
    pub const fn retained_heap_bytes(self) -> usize {
        self.descriptor_backing_bytes + self.encoded_backing_bytes
    }
    /// Root admission supplies its actual simultaneous owner count. The core
    /// API itself does not impose a process-global decoder singleton.
    pub const fn retained_heap_for_owners(self, owners: usize) -> Option<usize> {
        self.retained_heap_bytes().checked_mul(owners)
    }
}

/// Uses this build's real Packet/control layouts. Allocator bookkeeping and
/// transient demux construction/native scratch are not included in this bound.
pub const fn mp3_tail_resource_bound() -> Mp3TailResourceBound {
    let descriptor = std::mem::size_of::<Packet>();
    Mp3TailResourceBound {
        packet_slots: MP3_TAIL_PACKET_SLOTS,
        maximum_packet_bytes: MP3_TAIL_MAX_PACKET_BYTES,
        packet_descriptor_bytes: descriptor,
        descriptor_backing_bytes: MP3_TAIL_PACKET_SLOTS * descriptor,
        encoded_backing_bytes: MP3_TAIL_PACKET_SLOTS * MP3_TAIL_MAX_PACKET_BYTES,
        inline_control_bytes: crate::expanded::mp3_tail_control_bytes(),
        in_flight_descriptor_bytes: descriptor,
        heap_allocation_count: MP3_TAIL_PACKET_SLOTS + 1,
    }
}

// Read-only borrowed preflight facts; constructor permission remains private.
pub use symphonia_codec_vorbis::resource::{
    BookQuote as VorbisBookQuote, QuoteError as VorbisQuoteError,
    QuoteErrorKind as VorbisQuoteErrorKind, SetupBooks as VorbisSetupBooks,
    SetupQuote as VorbisSetupQuote,
};

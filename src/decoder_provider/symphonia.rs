//! Symphonia native-borrow lifetime on the serial provider owner.
use super::*;

// A is retained through an Rc handle in SourceGuard; its payload is not inside
// this source allocation. This private unconstructed type measures that exact
// generic layout without allocating another authority or granting one.
pub(super) struct LayoutAuthority;
impl Authority for LayoutAuthority {
    fn validate(&mut self, _: &worker::Segment) -> Result<()> {
        unreachable!("Layout-only authority is never constructed")
    }
}
pub(super) const SOURCE_BOX_BYTES: usize = std::mem::size_of::<SymphoniaSource<LayoutAuthority>>();
pub(super) const SOURCE_GUARD_BYTES: usize = std::mem::size_of::<SourceGuard<LayoutAuthority>>();

pub(super) fn resource_accounting() -> serde_json::Value {
    let vorbis = decode::resources::vorbis_control_layouts();
    let (fft_mask, fft_backing) = decode::resources::vorbis_fft_process_resources();
    serde_json::json!({
        "source_box_requested_bytes":SOURCE_BOX_BYTES,
        "source_guard_contained_bytes":SOURCE_GUARD_BYTES,
        "decoder_contained_inline_bytes":std::mem::size_of::<decode::Decoder>(),
        "file_source_box_requested_bytes":std::mem::size_of::<io::FileSource>(),
        "optional_source_box_alternative_requested_bytes":super::ffmpeg::SOURCE_BOX_BYTES,
        "original_application_source_wrapper_root_bytes":super::SOURCE_WRAPPER_ROOT_BYTES,
        "shared_fft_heap_root_bytes_once":super::CORE_FFT_PROCESS_HEAP_ROOT_BYTES,
        "maximum_integer_native_bridge_backing_bytes":decode::resources::native_borrow_resource_bound(1).unwrap().integer_backing_bytes,
        "vorbis_codec_box_in_complete_codec_quote_bytes":vorbis.codec_box_bytes,
        "vorbis_thread_scope_inline_bytes":vorbis.per_thread_scope_bytes,
        "vorbis_thread_fault_inline_bytes":vorbis.per_thread_fault_bytes,
        "vorbis_fft_static_controls_bytes":vorbis.fft_static_controls_bytes,
        "vorbis_fft_initialized_mask":fft_mask,
        "vorbis_fft_process_persistent_backing_bytes":fft_backing,
        "vorbis_fft_all_six_table_backing_upper_bytes":16128,
        "ogg_single_stream_map_node_requested_bytes":vorbis.single_stream_ogg_map_node_bytes,
        "meaning":"Source Box includes Decoder/guard/Option/handles once. Core file-source Box, source/reader/header/packet buffers, code-specific heap and authority payloads are separate. Complete Vorbis quote already includes codec Box and internal header clone; two/three external parameter copies remain separate. Thread scope/fault are inline TLS, not heap. FFT tables remain shared process owners after every decoder drops. Logical requested layouts, not allocator/OS/stack/RSS or admission permission."
    })
}

pub(super) fn open_source<A: Authority + 'static>(
    source: io::FileSource,
    guard: SourceGuard<A>,
    expected_spec: decode::StreamSpec,
    expected_identity: decode::SourceIdentity,
    completion: Arc<Mutex<Option<decode::End>>>,
    permit: Permit,
) -> Box<dyn worker::Source> {
    // Every real A is represented only by the same retained Rc handle. Keep
    // the layout producer tied to this actual constructor instantiation.
    assert_eq!(std::mem::size_of::<SymphoniaSource<A>>(), SOURCE_BOX_BYTES);
    Box::new(SymphoniaSource {
        decoder: None,
        pending: Some(source),
        guard,
        backend_segment: None,
        expected_spec,
        expected_identity,
        completion,
        _permit: permit,
    })
}

struct SymphoniaSource<A: Authority> {
    decoder: Option<decode::Decoder>,
    pending: Option<io::FileSource>,
    guard: SourceGuard<A>,
    backend_segment: Option<decode::Segment>,
    expected_spec: decode::StreamSpec,
    expected_identity: decode::SourceIdentity,
    completion: Arc<Mutex<Option<decode::End>>>,
    _permit: Permit,
}
impl<A: Authority> SymphoniaSource<A> {
    fn fail(&mut self, error: Error) -> transport::SourceFault {
        self.guard.fail(error)
    }
    fn check(&mut self, fence: SourceFence) -> std::result::Result<(), transport::SourceFault> {
        self.guard.check_fence(fence)?;
        if let Err(error) = self.guard.check_cancel("Provider canceled") {
            return Err(self.fail(error));
        }
        if let Err(error) = self.guard.validate_authority() {
            return Err(self.fail(error));
        }
        if let Err(error) = self.guard.check_cancel("Provider canceled after authority") {
            return Err(self.fail(error));
        }
        Ok(())
    }
    fn initialize(&mut self, anchor: Option<u64>) -> Result<()> {
        let desired = self.guard.segment().decode_generation;
        let generation = if anchor.is_some() {
            desired.checked_sub(1).ok_or_else(stale)?
        } else {
            desired
        };
        let backend = decode::Segment {
            source_generation: self.guard.segment().identity.source_generation,
            decode_generation: generation,
            track_segment: self.guard.segment().identity.segment,
            handoff_ticket: (self.guard.segment().identity.handoff_ticket != 0)
                .then_some(self.guard.segment().identity.handoff_ticket),
        };
        let source = self.pending.take().ok_or_else(stale)?;
        let mut decoder =
            decode::Decoder::open(Box::new(source), self.guard.local_cancel().clone(), backend)
                .map_err(decode_error)?;
        if decoder.spec() != &self.expected_spec || decoder.identity() != &self.expected_identity {
            return Err(stale());
        }
        if let Some(target) = anchor {
            let receipt = decoder
                .seek(backend, target, desired)
                .map_err(decode_error)?;
            if receipt.requested_frame != target
                || receipt.segment.decode_generation != desired
                || decoder.position() != target
            {
                return Err(stale());
            }
        }
        if decoder.segment().decode_generation != desired {
            return Err(stale());
        }
        // Successful native reconstruction is not current admission. Preserve
        // actual earlier errors; only success reaches this publication fence.
        self.completion_guard()?;
        self.backend_segment = Some(decoder.segment());
        self.decoder = Some(decoder);
        Ok(())
    }
    fn completion_guard(&self) -> Result<()> {
        self.guard.publication_check(
            "Canceled before source success publication",
            "Canceled before source success publication",
        )
    }
}
enum ConsumeFailure {
    Provider(Error),
    Consumer(transport::Error),
}
impl<A: Authority> worker::Source for SymphoniaSource<A> {
    fn decode_generation(&self) -> u64 {
        self.guard.segment().decode_generation
    }
    fn consume(
        &mut self,
        expected: SourceFence,
        sink: &mut dyn ChunkConsumer,
    ) -> std::result::Result<ReadStatus, ReadFailure> {
        self.check(expected).map_err(ReadFailure::Source)?;
        if self.decoder.is_none()
            && let Err(e) = self.initialize(None)
        {
            return Err(ReadFailure::Source(self.fail(e)));
        }
        let spec = self.guard.segment().spec;
        let identity = self.guard.segment().identity;
        let backend = self.backend_segment.unwrap();
        let guard = &self.guard;
        let result =
            self.decoder
                .as_mut()
                .unwrap()
                .with_native(backend, MAX_CHUNK_FRAMES, |input| {
                    if guard.cancel_requested() {
                        return Err(ConsumeFailure::Consumer(transport::Error::Canceled));
                    }
                    guard
                        .validate_authority()
                        .map_err(ConsumeFailure::Provider)?;
                    guard
                        .check_cancel("Canceled before native span delivery")
                        .map_err(ConsumeFailure::Provider)?;
                    if input.chunk.segment != backend
                        || input.chunk.stream_id != identity.stream
                        || input.chunk.spec_revision != spec.revision
                        || input.chunk.frames == 0
                        || input.chunk.frames > MAX_CHUNK_FRAMES
                    {
                        return Err(ConsumeFailure::Provider(stale()));
                    }
                    let samples = match input.samples {
                        decode::NativePcm::I32(v) => {
                            processing::SuppliedSamples::I32(pcm::Samples::Interleaved(v))
                        }
                        decode::NativePcm::F32(v) => {
                            processing::SuppliedSamples::F32(pcm::Samples::Planar(v))
                        }
                        decode::NativePcm::F64(v) => {
                            processing::SuppliedSamples::F64(pcm::Samples::Planar(v))
                        }
                    };
                    sink.push(processing::Input {
                        samples,
                        frames: input.chunk.frames,
                        source_start: input.chunk.start_frame,
                        spec,
                        identity,
                    })
                    .map_err(ConsumeFailure::Consumer)
                });
        match result {
            Err(e) => Err(ReadFailure::Source(self.fail(decode_error(e)))),
            Ok(decode::NativeRead::Chunk {
                value: Err(ConsumeFailure::Provider(e)),
                ..
            }) => Err(ReadFailure::Source(self.fail(e))),
            Ok(decode::NativeRead::Chunk {
                value: Err(ConsumeFailure::Consumer(e)),
                ..
            }) => {
                self.fail(failure(
                    transport::SourceFault::Internal,
                    Cause::Consumer,
                    "Consumer rejected advanced native span",
                ));
                Err(ReadFailure::Consumer(e))
            }
            Ok(decode::NativeRead::Chunk { value: Ok(()), .. })
                if self.guard.cancel_requested() =>
            {
                Err(ReadFailure::Source(self.fail(failure(
                    transport::SourceFault::Canceled,
                    Cause::Canceled,
                    "Canceled returning native span",
                ))))
            }
            Ok(decode::NativeRead::Chunk { value: Ok(()), .. }) => {
                if let Err(error) = self.guard.validate_authority() {
                    return Err(ReadFailure::Source(self.fail(error)));
                }
                if let Err(error) = self.guard.check_cancel("Canceled returning native span") {
                    return Err(ReadFailure::Source(self.fail(error)));
                }
                Ok(ReadStatus::Chunk)
            }
            Ok(decode::NativeRead::End(end)) => {
                if let Err(error) = self.guard.validate_authority() {
                    return Err(ReadFailure::Source(self.fail(error)));
                }
                if end.segment != backend
                    || spec
                        .exact_presentation_total
                        .is_some_and(|n| n != end.observed_frames)
                {
                    return Err(ReadFailure::Source(self.fail(stale())));
                }
                if self.guard.cancel_requested() {
                    return Err(ReadFailure::Source(self.fail(failure(
                        transport::SourceFault::Canceled,
                        Cause::Canceled,
                        "Canceled returning EOF",
                    ))));
                }
                *self.completion.lock().unwrap_or_else(|e| e.into_inner()) = Some(end.clone());
                Ok(ReadStatus::VerifiedEnd {
                    source_end: end.observed_frames,
                })
            }
        }
    }
    /// Initial reconstruction only. Later seeks require a newly fenced provider source.
    fn seek(
        &mut self,
        expected: SourceFence,
        anchor: u64,
    ) -> std::result::Result<(), transport::SourceFault> {
        self.check(expected)?;
        if self.decoder.is_some() {
            return Err(transport::SourceFault::SourceChanged);
        }
        self.initialize(Some(anchor)).map_err(|e| self.fail(e))
    }
    fn retire(&mut self) -> std::result::Result<(), transport::SourceFault> {
        self.guard.local_cancel().request();
        // Every read completes synchronously on this serial owner; no operation is detached.
        self.decoder.take();
        self.pending.take();
        self.guard.mark_terminal();
        Ok(())
    }
}

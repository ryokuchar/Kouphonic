//! Test-only cursor adapter over the current typed provider, without an endpoint.
//! Its f32 normalization is limited to these independent 16-bit PCM oracles.
use crate::playback::{output_policy as policy, typed_transport as t};
use crate::{decoder_provider as p, import_source, pcm, processing};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use t::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, Source, SourceFence};

struct Authority;
impl p::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> p::Result<()> {
        Ok(())
    }
}
pub struct Format {
    pub channels: u16,
    pub total_frames: u64,
}
pub struct Work {
    pub read_calls: u64,
}
pub struct Decoder {
    provider: p::DecoderProvider<Authority>,
    segment: t::worker::Segment,
    source: Option<Box<dyn Source>>,
    control: Arc<t::Control>,
    cancel: Arc<AtomicBool>,
    buffered: Vec<f32>,
    offset: usize,
    cursor: u64,
    total: Option<u64>,
    reads: u64,
}
impl Decoder {
    /// Unit tests never call the unsafe early loader. A separately owned original
    /// startup may install the accepted runtime before invoking the same oracles.
    pub fn open(path: &Path, cancel: Arc<AtomicBool>) -> p::Result<Self> {
        Self::open_with_runtime(path, cancel, crate::playback::runtime::get())
    }
    pub fn open_with_runtime(
        path: &Path,
        cancel: Arc<AtomicBool>,
        runtime: Arc<p::OptionalRuntime>,
    ) -> p::Result<Self> {
        let mut provider = p::DecoderProvider::with_runtime(Authority, runtime);
        let observation = import_source::identify(path).expect("Synthetic source observation");
        let inspection = provider.inspect(observation, Default::default())?;
        let spec = inspection.spec().expect("Admitted technical spec");
        assert!(matches!(spec.native, pcm::NativeSample::Integer(i) if i.valid_bits() == 16));
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "metadata-pcm-no-endpoint".into(),
                generation: 1,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            policy::Preferences::default(),
            policy::Tuple::new(
                spec.rate,
                spec.layout.mask(),
                pcm::Encoding::Float32,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap();
        let segment = provider.register(
            inspection,
            p::Stamp {
                source_generation: 1,
                session: 1,
                output_epoch: 2,
                device_generation: 1,
                settings_revision: 1,
                track_segment: 1,
                handoff_ticket: 0,
                decode_generation: 1,
                membership_revision: 1,
                query_revision: 1,
            },
            decision,
        )?;
        let (_, _, control) = t::transport(
            &segment.decision,
            t::Fence {
                epoch: 2,
                device: 1,
                session: 1,
                settings: 1,
            },
            128,
            128,
        )
        .unwrap();
        let source = provider
            .open(&segment, control.cancellation(2))
            .expect("Admitted typed source");
        Ok(Self {
            provider,
            total: spec.exact_presentation_total,
            segment,
            source: Some(source),
            control,
            cancel,
            buffered: Vec::new(),
            offset: 0,
            cursor: 0,
            reads: 0,
        })
    }
    pub fn format(&self) -> Format {
        Format {
            channels: self.segment.spec.layout.channels() as u16,
            total_frames: self.total.unwrap_or(0),
        }
    }
    pub fn total_frames_known(&self) -> bool {
        self.total.is_some()
    }
    pub fn position(&self) -> u64 {
        self.cursor
    }
    pub fn work(&self) -> Work {
        Work {
            read_calls: self.reads,
        }
    }
    fn fence(&self) -> SourceFence {
        SourceFence {
            identity: self.segment.identity,
            decode_generation: self.segment.decode_generation,
        }
    }
    pub fn read(&mut self, output: &mut [f32]) -> Result<usize, t::SourceFault> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(t::SourceFault::Canceled);
        }
        let channels = self.segment.spec.layout.channels();
        assert!(!output.is_empty() && output.len().is_multiple_of(channels));
        if self.offset == self.buffered.len() {
            self.buffered.clear();
            self.offset = 0;
            let fence = self.fence();
            let mut sink = Sink {
                values: &mut self.buffered,
                channels,
                start: self.cursor,
            };
            self.reads += 1;
            match self.source.as_mut().unwrap().consume(fence, &mut sink) {
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!(source_end, self.cursor);
                    self.total = Some(source_end);
                    return Ok(0);
                }
                Ok(ReadStatus::Chunk) => assert!(!self.buffered.is_empty()),
                Err(ReadFailure::Source(e)) => return Err(e),
                Err(ReadFailure::Consumer(e)) => panic!("Fixture consumer failed: {e:?}"),
            }
        }
        let n = output.len().min(self.buffered.len() - self.offset);
        assert!(n.is_multiple_of(channels));
        output[..n].copy_from_slice(&self.buffered[self.offset..self.offset + n]);
        self.offset += n;
        self.cursor += (n / channels) as u64;
        Ok(n / channels)
    }
    pub fn seek_frame(&mut self, target: u64) -> Result<(), t::SourceFault> {
        self.source.as_mut().unwrap().retire()?;
        drop(self.source.take());
        let mut source = self
            .provider
            .open(&self.segment, self.control.cancellation(2))?;
        source.seek(self.fence(), target)?;
        self.source = Some(source);
        self.buffered.clear();
        self.offset = 0;
        self.cursor = target;
        Ok(())
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        if let Some(mut source) = self.source.take() {
            source.retire().expect("Synthetic source retirement");
            drop(source);
        }
        self.provider
            .unregister(self.segment.identity)
            .expect("Synthetic registration retirement");
    }
}
struct Sink<'a> {
    values: &'a mut Vec<f32>,
    channels: usize,
    start: u64,
}
impl ChunkConsumer for Sink<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> t::Result<()> {
        assert_eq!(input.source_start, self.start);
        assert_eq!(input.spec.layout.channels(), self.channels);
        let processing::SuppliedSamples::I32(samples) = input.samples else {
            panic!("Expected 16-bit integer native PCM")
        };
        for frame in 0..input.frames {
            for ch in 0..self.channels {
                let value = match samples {
                    pcm::Samples::Interleaved(s) => s[frame * self.channels + ch],
                    pcm::Samples::Planar(s) => s[ch][frame],
                };
                assert_eq!(value & 0xffff, 0);
                self.values.push((f64::from(value) / 2147483648.0) as f32);
            }
        }
        Ok(())
    }
}

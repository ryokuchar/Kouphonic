//! Synthetic callback-only ingress. No decoder/native profile qualification.
use super::*;
use t::worker::{ChunkConsumer, ReadFailure, ReadStatus, SourceFence};
struct CallbackSource {
    segment: Segment,
    done: bool,
    mode: u8,
}
impl Source for CallbackSource {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation + u64::from(self.mode == 1)
    }
    fn consume(
        &mut self,
        expected: SourceFence,
        sink: &mut dyn ChunkConsumer,
    ) -> Result<ReadStatus, ReadFailure> {
        if expected.identity != self.segment.identity
            || expected.decode_generation != self.decode_generation()
        {
            return Err(ReadFailure::Source(t::SourceFault::SourceChanged));
        }
        if self.done {
            return Ok(ReadStatus::VerifiedEnd { source_end: 128 });
        }
        self.done = true;
        if self.mode >= 3 {
            let low = if self.mode == 4 {
                1.0 / 2147483648.0
            } else {
                0.0
            };
            let left = [0.25 + low; 128];
            let right = [0.5 - low; 128];
            let planes = [&left[..], &right[..]];
            sink.push(processing::Input {
                samples: processing::SuppliedSamples::F64(pcm::Samples::Planar(&planes)),
                frames: 128,
                source_start: 0,
                spec: self.segment.spec,
                identity: expected.identity,
            })
            .map_err(ReadFailure::Consumer)?;
            return Ok(ReadStatus::Chunk);
        }
        // These samples model decoder-owned native PCM. Plane descriptors live
        // only inside this call, just like Decoder::with_native's callback.
        let left = [0.25f32; 128];
        let right = [0.5f32; 128];
        let planes = [&left[..], &right[..]];
        let frames = if self.mode == 2 { 0 } else { 128 };
        let result = sink.push(processing::Input {
            samples: processing::NativeSamples::F32(pcm::Samples::Planar(&planes)),
            frames,
            source_start: 0,
            spec: self.segment.spec,
            identity: expected.identity,
        });
        if self.mode == 2 {
            return Ok(ReadStatus::Chunk);
        } // deliberately ignore failure
        result.map_err(ReadFailure::Consumer)?;
        Ok(ReadStatus::Chunk)
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> Result<(), t::SourceFault> {
        Err(t::SourceFault::SeekLimit)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
struct CallbackFactory {
    mode: u8,
}
struct CallbackPin;
impl t::worker::Lease for CallbackPin {
    fn validate(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
impl Provider for CallbackFactory {
    fn validate(&mut self, _: &Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(CallbackPin))
    }
    fn open(&mut self, s: &Segment, _: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(CallbackSource {
            segment: s.clone(),
            done: false,
            mode: self.mode,
        }))
    }
}
fn callback_setup(mode: u8) -> (Worker<CallbackFactory>, t::Renderer) {
    let mut s = segment(
        1,
        128,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    s.spec.organization = pcm::Organization::Planar;
    if mode == 4 {
        s.spec.native = pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
        );
        s.decision.source.native = s.spec.native;
    }
    // This counter is deliberately unrelated to PCM source_generation (zero).
    s.decode_generation = 47;
    s.decision = policy::shared_decision(
        s.decision.endpoint.clone(),
        s.decision.source,
        policy::Preferences {
            precision: pcm::PrecisionPolicy::ForceF64,
            ..Default::default()
        },
        s.decision.wire,
    )
    .unwrap();
    let (writer, renderer, _) = t::transport(
        &s.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let mut worker = Worker::new(CallbackFactory { mode }, writer);
    worker.start(s, None).unwrap();
    (worker, renderer)
}
#[test]
fn callback_only_decoder_lifetime_pushes_directly_into_force_f64_pipeline() {
    let (mut worker, mut renderer) = callback_setup(0);
    fill(&mut worker, &Time::new());
    let mut device = Fake::default();
    let scalar = 1.0000000000001f64;
    renderer
        .service(&mut device, 128, pcm::Gain::new(scalar, false).unwrap())
        .unwrap();
    let output: Vec<f64> = device
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    for frame in output.as_chunks::<2>().0 {
        assert_eq!(frame, &[0.25 * scalar, 0.5 * scalar]);
    }
    assert_ne!(output[0], f64::from(output[0] as f32));
}
#[test]
fn distinct_backend_decode_generation_is_checked_before_callback_or_publication() {
    let (mut worker, renderer) = callback_setup(1);
    assert_eq!(worker.pump(&Time::new()), Err(t::Error::Stale));
    assert_eq!(renderer.timeline().submitted(), 0);
}
#[test]
fn provider_cannot_hide_callback_consumer_failure_as_successful_chunk() {
    let (mut worker, renderer) = callback_setup(2);
    assert_eq!(worker.pump(&Time::new()), Err(t::Error::Invariant));
    assert_eq!(worker.pump(&Time::new()), Err(t::Error::Invariant));
    assert_eq!(renderer.timeline().submitted(), 0);
}
#[test]
fn supplied_f64_callback_keeps_native_provenance_and_avoids_double_normalization() {
    for mode in [3, 4] {
        let (mut worker, mut renderer) = callback_setup(mode);
        fill(&mut worker, &Time::new());
        let mut device = Fake::default();
        renderer.service(&mut device, 128, unity()).unwrap();
        let output: Vec<f64> = device
            .bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| f64::from_le_bytes(*b))
            .collect();
        let low = if mode == 4 { 1.0 / 2147483648.0 } else { 0.0 };
        for frame in output.as_chunks::<2>().0 {
            assert_eq!(frame, &[0.25 + low, 0.5 - low]);
        }
        if mode == 4 {
            assert_ne!(output[0], f64::from(output[0] as f32));
        }
    }
}

//! Actual worker publication across a partial slot and original stop retirement.
use super::*;
use std::{cell::Cell, rc::Rc};
#[path = "support/audio_quality.rs"]
mod fixture;

struct Time;
impl Clock for Time {
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}
struct Pin;
impl Lease for Pin {
    fn validate(&mut self) -> core::result::Result<(), SourceFault> {
        Ok(())
    }
}
struct Factory {
    reads: Rc<Cell<usize>>,
    retires: Rc<Cell<usize>>,
}
impl Provider for Factory {
    fn validate(&mut self, _: &Segment) -> core::result::Result<(), SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> core::result::Result<Box<dyn Lease>, SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &Segment,
        _: Cancellation,
    ) -> core::result::Result<Box<dyn Source>, SourceFault> {
        Ok(Box::new(Synthetic {
            segment: segment.clone(),
            samples: (1..=512).map(|n| f64::from(n) / 4096.0).collect(),
            cursor: 0,
            reads: self.reads.clone(),
            retires: self.retires.clone(),
        }))
    }
}
struct Synthetic {
    segment: Segment,
    samples: Vec<f64>,
    cursor: usize,
    reads: Rc<Cell<usize>>,
    retires: Rc<Cell<usize>>,
}
impl Source for Synthetic {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(&mut self, identity: pcm::Identity) -> core::result::Result<Read<'_>, SourceFault> {
        assert_eq!(identity, self.segment.identity);
        self.reads.set(self.reads.get() + 1);
        if self.cursor == 256 {
            return Ok(Read::VerifiedEnd { source_end: 256 });
        }
        let frames = if self.cursor == 0 {
            73
        } else {
            (256 - self.cursor).min(128)
        };
        let start = self.cursor;
        self.cursor += frames;
        Ok(Read::Chunk(processing::Input {
            samples: processing::SuppliedSamples::F64(pcm::Samples::Interleaved(
                &self.samples[start * 2..self.cursor * 2],
            )),
            frames,
            source_start: start as u64,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> core::result::Result<(), SourceFault> {
        Err(SourceFault::Unsupported)
    }
    fn retire(&mut self) -> core::result::Result<(), SourceFault> {
        self.retires.set(self.retires.get() + 1);
        Ok(())
    }
}
#[derive(Default)]
struct Device {
    ticks: u64,
    bytes: Vec<u8>,
}
impl super::super::Device for Device {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.ticks, 48000))
    }
    fn write(&mut self, _: usize, bytes: &[u8]) -> Result<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn partial() -> (Worker<Factory>, Renderer, Arc<Control>) {
    let segment = fixture::segment();
    let (writer, renderer, control) = fixture::transport(&segment);
    let mut worker = Worker::new(
        Factory {
            reads: Rc::new(Cell::new(0)),
            retires: Rc::new(Cell::new(0)),
        },
        writer,
    );
    worker.start(segment, None).unwrap();
    for _ in 0..4 {
        worker.pump(&Time).unwrap();
    }
    let pending = worker.active.as_ref().unwrap().pending.as_ref().unwrap();
    assert_eq!((pending.offset, pending.meta.frames), (55, 128));
    assert_eq!(worker.provider.reads.get(), 2);
    (worker, renderer, control)
}

#[test]
fn partial_pool_block_keeps_its_remaining_samples_until_next_publication() {
    let (mut worker, mut renderer, control) = partial();
    assert_eq!(worker.pump(&Time), Ok(Progress::Produced));
    assert!(worker.active.as_ref().unwrap().pending.is_none());
    assert_eq!(
        worker.provider.reads.get(),
        2,
        "Pending PCM must not decode again"
    );
    let mut produced_end = false;
    for _ in 0..8 {
        if matches!(worker.pump(&Time).unwrap(), Progress::ProducedEnd(_)) {
            produced_end = true;
            break;
        }
    }
    assert!(produced_end);
    let mut device = Device::default();
    for _ in 0..2 {
        assert_eq!(
            renderer.service(&mut device, 128, pcm::Gain::new(1.0, false).unwrap()),
            Ok(128)
        );
        device.ticks += 128;
    }
    assert!(renderer.poll(&mut device).unwrap().ended);
    let expected: Vec<u8> = (1..=512)
        .flat_map(|n| (f64::from(n) / 4096.0).to_le_bytes())
        .collect();
    assert_eq!(device.bytes, expected);
    control.request(2).unwrap();
    renderer.quiesce(&mut device).unwrap();
    worker.retire().unwrap();
    assert_eq!(worker.provider.retires.get(), 1);
}

#[test]
fn canceled_partial_pool_block_stays_owned_until_output_ack_and_source_retire() {
    let (mut worker, mut renderer, control) = partial();
    control.request(2).unwrap();
    assert_eq!(worker.pump(&Time), Err(Error::Canceled));
    assert_eq!(worker.retire(), Err(Error::Busy));
    assert!(worker.active.as_ref().unwrap().pending.is_some());
    assert_eq!(worker.provider.retires.get(), 0);
    renderer.quiesce(&mut Device::default()).unwrap();
    worker.retire().unwrap();
    assert!(worker.active.is_none());
    assert_eq!(worker.provider.retires.get(), 1);
    assert_eq!(worker.provider.reads.get(), 2);
}

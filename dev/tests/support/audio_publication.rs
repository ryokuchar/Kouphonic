//! Source-bound synthetic ownership/equivalence controls; no device or media.
use super::*;
use t::worker::{ChunkConsumer, ReadFailure, ReadStatus, SourceFence};

fn marker(frame: u64, ch: usize) -> f64 {
    if frame % 97 == 0 && ch == 0 {
        -0.0
    } else {
        ((frame * 3 + ch as u64 * 7) % 511) as f64 / 1024.0
    }
}
struct Generated {
    segment: Segment,
    total: u64,
    position: u64,
    chunks: Arc<Cell<usize>>,
    retires: Arc<Cell<usize>>,
}
impl Source for Generated {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn consume(
        &mut self,
        fence: SourceFence,
        sink: &mut dyn ChunkConsumer,
    ) -> Result<ReadStatus, ReadFailure> {
        assert_eq!(fence.identity, self.segment.identity);
        assert_eq!(fence.decode_generation, self.segment.decode_generation);
        if self.position == self.total {
            return Ok(ReadStatus::VerifiedEnd {
                source_end: self.total,
            });
        }
        let frames = (self.total - self.position).min(512) as usize;
        let mut left = [0.0; 512];
        let mut right = [0.0; 512];
        for i in 0..frames {
            left[i] = marker(self.position + i as u64, 0);
            right[i] = marker(self.position + i as u64, 1);
        }
        let input = |samples| processing::Input {
            samples,
            frames,
            source_start: self.position,
            spec: self.segment.spec,
            identity: fence.identity,
        };
        match self.segment.spec.native {
            pcm::NativeSample::F64 => {
                let planes = [&left[..frames], &right[..frames]];
                sink.push(input(processing::NativeSamples::F64(pcm::Samples::Planar(
                    &planes,
                ))))
            }
            pcm::NativeSample::F32 => {
                let l = left.map(|x| x as f32);
                let r = right.map(|x| x as f32);
                let planes = [&l[..frames], &r[..frames]];
                sink.push(input(processing::NativeSamples::F32(pcm::Samples::Planar(
                    &planes,
                ))))
            }
            pcm::NativeSample::Integer(_) => {
                let l = left.map(|x| (x * 2147483648.0) as i32);
                let r = right.map(|x| (x * 2147483648.0) as i32);
                let planes = [&l[..frames], &r[..frames]];
                sink.push(input(processing::NativeSamples::I32(pcm::Samples::Planar(
                    &planes,
                ))))
            }
        }
        .map_err(ReadFailure::Consumer)?;
        // Challenge ownership after the callback borrow has ended.
        left.fill(f64::NAN);
        right.fill(f64::NAN);
        std::hint::black_box((&left, &right));
        self.position += frames as u64;
        self.chunks.set(self.chunks.get() + 1);
        Ok(ReadStatus::Chunk)
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> Result<(), t::SourceFault> {
        Err(t::SourceFault::SeekLimit)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        self.retires.set(self.retires.get() + 1);
        Ok(())
    }
}
struct GeneratedFactory {
    total: u64,
    chunks: Arc<Cell<usize>>,
    retires: Arc<Cell<usize>>,
}
struct GeneratedPin;
impl t::worker::Lease for GeneratedPin {
    fn validate(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
impl Provider for GeneratedFactory {
    fn validate(&mut self, _: &Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(GeneratedPin))
    }
    fn open(&mut self, s: &Segment, _: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(Generated {
            segment: s.clone(),
            total: self.total,
            position: 0,
            chunks: self.chunks.clone(),
            retires: self.retires.clone(),
        }))
    }
}
struct DigestDevice {
    ticks: u64,
    frames: u64,
    writes: usize,
    digest: u64,
    encoding: pcm::Encoding,
    stops: usize,
    gain: f64,
    muted: bool,
}
impl t::Device for DigestDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        Ok((self.ticks, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        let width = self.encoding.bytes();
        assert_eq!(bytes.len(), frames * 2 * width);
        for (i, sample) in bytes.chunks_exact(width).enumerate() {
            let value = marker(self.frames + (i / 2) as u64, i % 2);
            // Final pack intentionally canonicalizes both signed zeros.
            let expected = if self.muted || value == 0.0 {
                0.0
            } else {
                value * self.gain
            };
            match self.encoding {
                pcm::Encoding::Float64 => assert_eq!(sample, expected.to_le_bytes()),
                pcm::Encoding::Float32 => assert_eq!(sample, (expected as f32).to_le_bytes()),
                _ => assert_eq!(sample, ((expected * 2147483648.0) as i32).to_le_bytes()),
            }
            for b in sample {
                self.digest = self.digest.rotate_left(5) ^ u64::from(*b);
            }
        }
        self.frames += frames as u64;
        self.writes += 1;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.stops += 1;
        Ok(())
    }
}
fn generated_setup(
    mode: u8,
    total: u64,
    slot: usize,
    unknown: bool,
) -> (
    Worker<GeneratedFactory>,
    t::Renderer,
    Arc<t::Control>,
    Segment,
    DigestDevice,
) {
    let native = match mode {
        0 => pcm::NativeSample::F32,
        1 => pcm::NativeSample::F64,
        _ => pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
        ),
    };
    let encoding = match mode {
        0 => pcm::Encoding::Float32,
        1 => pcm::Encoding::Float64,
        _ => pcm::Encoding::Pcm32,
    };
    let mut a = segment(1, total, native, 48000, tuple(encoding));
    a.spec.organization = pcm::Organization::Planar;
    if unknown {
        a.spec.exact_presentation_total = None;
    }
    if mode == 1 {
        a.decision.requested.precision = pcm::PrecisionPolicy::ForceF64;
    }
    let (writer, renderer, control) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        slot,
        slot * 2,
    )
    .unwrap();
    let mut worker = Worker::new(
        GeneratedFactory {
            total,
            chunks: Arc::new(Cell::new(0)),
            retires: Arc::new(Cell::new(0)),
        },
        writer,
    );
    worker.start(a.clone(), None).unwrap();
    (
        worker,
        renderer,
        control,
        a,
        DigestDevice {
            ticks: 0,
            frames: 0,
            writes: 0,
            digest: 0,
            encoding,
            stops: 0,
            gain: 1.0,
            muted: false,
        },
    )
}

// Shared by the live correctness control and diagnostic-only before/after run.
fn workload(mode: u8, total: u64, slot: usize, unknown: bool) -> (usize, usize, u64) {
    let (mut worker, mut render, control, a, mut device) =
        generated_setup(mode, total, slot, unknown);
    let clock = Time::new();
    let mut eof = false;
    // Bounded pumps, with repeated full-ring backpressure before every service.
    for _ in 0..(total as usize / slot + 20) {
        for _ in 0..100 {
            match worker.pump(&clock).unwrap() {
                Progress::ProducedEnd(id) => {
                    assert_eq!(id, a.identity);
                    eof = true;
                }
                // A successful source read also reports Blocked. Continue
                // pumping so publication/EOF can run before native service.
                Progress::Idle => break,
                _ => {}
            }
        }
        if device.frames == total {
            break;
        }
        let frames = (total - device.frames).min(slot as u64) as usize;
        assert_eq!(
            render.service(&mut device, frames, unity()).unwrap(),
            frames
        );
        device.ticks += frames as u64;
        let cursor = render.poll(&mut device).unwrap();
        assert_eq!(cursor.identity, Some(a.identity));
        assert_eq!(cursor.source_frame, device.frames);
        assert_eq!(cursor.output_frame, device.frames);
    }
    assert!(eof);
    assert_eq!(device.frames, total);
    assert!(render.terminal_consumed());
    assert_eq!(render.submissions().content, total);
    assert_eq!(render.submissions().silence, 0);
    assert_eq!(render.underruns, 0);
    let chunks = worker.provider_mut().chunks.get();
    assert_eq!(chunks, total.div_ceil(512) as usize);
    assert_eq!(worker.provider_mut().retires.get(), 1);
    control.request(2).unwrap();
    render.quiesce(&mut device).unwrap();
    worker.retire().unwrap();
    assert_eq!(device.stops, 1);
    assert!(worker.into_provider().is_ok());
    (chunks, device.writes, device.digest)
}
#[test]
fn audio_publication_exact_native_paths_split_backpressure_and_eof() {
    for mode in 0..3 {
        for slot in [256, 768] {
            for unknown in [false, true] {
                let result = workload(mode, 16391, slot, unknown);
                println!(
                    "mode={mode} slot={slot} unknown={unknown} chunks={} writes={} digest={:016x}",
                    result.0, result.1, result.2
                );
            }
        }
    }
}
#[test]
fn audio_publication_cancel_between_split_pumps_keeps_retirement_fences() {
    for mode in 0..3 {
        let (mut worker, mut render, control, _, mut device) =
            generated_setup(mode, 4096, 768, false);
        let clock = Time::new();
        for _ in 0..4 {
            worker.pump(&clock).unwrap();
        }
        // 512 + 256 transferred; the second scratch chunk still owns 256 frames.
        assert_eq!(worker.writer().queued_slots(), 1);
        assert_eq!(worker.provider_mut().chunks.get(), 2);
        control.request(2).unwrap();
        assert_eq!(worker.pump(&clock), Err(t::Error::Canceled));
        assert_eq!(worker.retire(), Err(t::Error::Busy));
        worker.retire_canceled_source().unwrap();
        worker.retire_canceled_source().unwrap();
        assert_eq!(worker.provider_mut().retires.get(), 1);
        assert_eq!(
            render.service(&mut device, 768, unity()),
            Err(t::Error::Canceled)
        );
        assert_eq!(device.writes, 0);
        render.quiesce(&mut device).unwrap();
        worker.retire().unwrap();
        assert!(worker.into_provider().is_ok());
    }
}

#[test]
fn audio_publication_gain_and_mute_remain_late() {
    for mode in 0..3 {
        let (mut worker, mut render, control, _, mut device) =
            generated_setup(mode, 2048, 768, false);
        for _ in 0..30 {
            worker.pump(&Time::new()).unwrap();
        }
        device.gain = 0.5;
        render
            .service(&mut device, 768, pcm::Gain::new(0.5, false).unwrap())
            .unwrap();
        device.ticks += 768;
        device.muted = true;
        render
            .service(&mut device, 768, pcm::Gain::new(1.0, true).unwrap())
            .unwrap();
        control.request(2).unwrap();
        render.quiesce(&mut device).unwrap();
        worker.retire().unwrap();
    }
}

#[test]
fn audio_publication_mixed_handoff_splits_scratch_before_commit() {
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let a = segment(1, 3000, native, 48000, tuple(pcm::Encoding::Pcm32));
    let b = segment(
        2,
        2001,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Pcm32),
    );
    let (writer, mut render, control) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        768,
        1536,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut worker = Worker::new(
        Factory {
            log: log.clone(),
            error: None,
            stale: Arc::new(AtomicBool::new(false)),
        },
        writer,
    );
    worker.start(a.clone(), None).unwrap();
    worker.next(b.clone()).unwrap();
    let clock = Time::new();
    assert!(fill(&mut worker, &clock).contains(&Progress::CommittedNext(b.identity)));
    let mut device = Fake::default();
    let mut remaining = 5001;
    while remaining > 0 {
        let frames = remaining.min(768);
        assert_eq!(
            render.service(&mut device, frames, unity()).unwrap(),
            frames
        );
        device.ticks += frames as u64;
        render.poll(&mut device).unwrap();
        fill(&mut worker, &clock);
        remaining -= frames;
    }
    for (i, bytes) in device.bytes.chunks_exact(4).enumerate() {
        let frame = i / 2;
        let (id, local) = if frame < 3000 {
            (1, frame)
        } else {
            (2, frame - 3000)
        };
        let expected = (value(id, local as u64, i % 2) * 2147483648.0) as i32
            + if id == 1 { (local % 11) as i32 } else { 0 };
        assert_eq!(i32::from_le_bytes(bytes.try_into().unwrap()), expected);
    }
    assert!(render.terminal_consumed());
    assert_eq!(render.underruns, 0);
    assert_eq!(render.boundary().unwrap().interruption, None);
    let events = log.lock().unwrap();
    assert!(
        events.iter().position(|s| s == "drop1").unwrap()
            < events.iter().position(|s| s == "open2").unwrap()
    );
    drop(events);
    control.request(2).unwrap();
    render.quiesce(&mut device).unwrap();
    worker.retire().unwrap();
    assert!(worker.into_provider().is_ok());
}

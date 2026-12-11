//! GPL-3.0-only. Actual typed worker progress; generated nonconstant integer PCM.
use super::*;
use std::{cell::Cell, rc::Rc};

struct Time(Cell<Duration>);
impl Clock for Time {
    fn now(&self) -> Duration {
        self.0.get()
    }
}
struct Pin;
impl Lease for Pin {
    fn validate(&mut self) -> core::result::Result<(), SourceFault> {
        Ok(())
    }
}
#[derive(Clone, Default)]
struct Counts {
    reads: Rc<Cell<usize>>,
    retires: Rc<Cell<usize>>,
}
struct Factory {
    counts: Counts,
    fault: bool,
}
struct Input {
    segment: Segment,
    samples: Vec<i32>,
    cursor: usize,
    counts: Counts,
    fault: bool,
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
        let frames = segment.spec.exact_presentation_total.unwrap() as usize;
        Ok(Box::new(Input {
            segment: segment.clone(),
            samples: (0..frames * 2)
                .map(|i| (((i * 7919) % 65521) as i32 - 32760) << 8)
                .collect(),
            cursor: 0,
            counts: self.counts.clone(),
            fault: self.fault,
        }))
    }
}
impl Source for Input {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(&mut self, identity: pcm::Identity) -> core::result::Result<Read<'_>, SourceFault> {
        assert_eq!(identity, self.segment.identity);
        self.counts.reads.set(self.counts.reads.get() + 1);
        if self.fault {
            return Err(SourceFault::Malformed);
        }
        let total = self.samples.len() / 2;
        if self.cursor == total {
            return Ok(Read::VerifiedEnd {
                source_end: total as u64,
            });
        }
        let start = self.cursor;
        let frames = (total - start).min(512);
        self.cursor += frames;
        Ok(Read::Chunk(processing::Input {
            samples: processing::SuppliedSamples::I32(pcm::Samples::Interleaved(
                &self.samples[start * 2..self.cursor * 2],
            )),
            frames,
            source_start: start as u64,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> core::result::Result<(), SourceFault> {
        Err(SourceFault::SeekLimit)
    }
    fn retire(&mut self) -> core::result::Result<(), SourceFault> {
        self.counts.retires.set(self.counts.retires.get() + 1);
        Ok(())
    }
}
fn setup(total: u64, fault: bool) -> (Worker<Factory>, Renderer, Arc<Control>, Time, Counts) {
    let spec = pcm::StreamSpec {
        rate: 96000,
        layout: pcm::Conventional::Stereo.layout(),
        native: pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 24, true, pcm::Alignment::Left).unwrap(),
        ),
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(total),
        trim_owner: pcm::TrimOwner::Ffmpeg,
        trim: pcm::TrimStatus::Unavailable,
        timebase: pcm::Rational::new(1, 96000).unwrap(),
        revision: 1,
    };
    let identity = pcm::Identity {
        source: 1,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: 1,
        ..Default::default()
    };
    let decision = crate::playback::output_policy::shared_decision(
        crate::playback::output_policy::EndpointKey {
            id: "synthetic-producer-no-device".into(),
            generation: 1,
        },
        crate::playback::output_policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        crate::playback::output_policy::Preferences::default(),
        crate::playback::output_policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float32,
            crate::playback::output_policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    assert_eq!(decision.processing_precision, pcm::Precision::F32);
    let (writer, renderer, control) = transport(
        &decision,
        Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        1200,
        2400,
    )
    .unwrap();
    let counts = Counts::default();
    let mut worker = Worker::new(
        Factory {
            counts: counts.clone(),
            fault,
        },
        writer,
    );
    worker.set_period_guard(480).unwrap();
    worker
        .start(
            Segment {
                spec,
                identity,
                decision,
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: true,
                decode_generation: 1,
            },
            None,
        )
        .unwrap();
    (
        worker,
        renderer,
        control,
        Time(Cell::new(Duration::ZERO)),
        counts,
    )
}
#[test]
fn producer_progress_chunk_with_pending_output_is_not_blocked() {
    let (mut worker, _, _, time, counts) = setup(96000, false);
    // The first chunk pays the real FIR startup delay. Observe the next actual
    // 512-frame source chunk rather than pretending the first retains256.
    worker.pump(&time).unwrap();
    assert!(worker.active.as_ref().unwrap().pipeline.pending_frames() > 0);
    assert_eq!(worker.pump(&time), Ok(Progress::Produced));
    let progress = worker.pump(&time).unwrap();
    assert_eq!(counts.reads.get(), 2);
    assert_eq!(
        worker.active.as_ref().unwrap().pipeline.pending_frames(),
        256
    );
    assert_ne!(
        progress,
        Progress::Blocked,
        "Successful512-frame read produced256 output frames; waiting here delays locally available work"
    );
    assert_eq!(progress, Progress::Advanced);
    assert!(!progress.needs_wait());
}

struct Device {
    ticks: u64,
    submitted: u64,
    bytes: Vec<u8>,
    halts: usize,
}
impl Device {
    fn new() -> Self {
        Self {
            ticks: 0,
            submitted: 0,
            bytes: Vec::with_capacity(2_000_000),
            halts: 0,
        }
    }
}
impl super::super::Device for Device {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.ticks, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> Result<()> {
        assert!(self.submitted - self.ticks + frames as u64 <= 2400);
        assert!(self.bytes.len() + bytes.len() <= self.bytes.capacity());
        self.bytes.extend_from_slice(bytes);
        self.submitted += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        self.halts += 1;
        Ok(())
    }
}
fn stop(
    worker: &mut Worker<Factory>,
    renderer: &mut Renderer,
    control: &Arc<Control>,
    device: &mut Device,
    counts: &Counts,
) {
    control.request(2).unwrap();
    assert_eq!(
        worker.pump(&Time(Cell::new(Duration::ZERO))),
        Err(Error::Canceled)
    );
    assert_eq!(worker.retire(), Err(Error::Busy));
    renderer.quiesce(device).unwrap();
    worker.retire().unwrap();
    assert_eq!(counts.retires.get(), 1);
    assert_eq!(device.halts, 1);
}
fn demand(legacy_backoff: bool) -> (u64, usize, usize) {
    let (mut worker, mut renderer, control, time, counts) = setup(192000, false);
    worker.expect_next();
    for _ in 0..200 {
        if worker.writer.queued_slots() >= 5 {
            break;
        }
        worker.pump(&time).unwrap();
    }
    assert_eq!(worker.writer.queued_slots(), 5);
    let mut device = Device::new();
    renderer
        .service(&mut device, 2400, pcm::Gain::new(1.0, false).unwrap())
        .unwrap();
    let mut allocation_calls = 0;
    let mut allocation_bytes = 0;
    let mut max_steps = 0;
    for tick in 1..=100 {
        time.0.set(Duration::from_millis(tick * 10));
        let mut steps = 0;
        loop {
            let before = counts.reads.get();
            if tick > 20 {
                crate::performance_support::begin_interval();
            }
            let result = worker.pump(&time);
            if tick > 20 {
                let (calls, bytes) = crate::performance_support::end_interval();
                allocation_calls += calls;
                allocation_bytes += bytes;
            }
            let progress = result.unwrap();
            steps += 1;
            assert!(counts.reads.get() - before <= 1);
            assert!(
                steps < 128,
                "A capacity boundary must stop productive pumping"
            );
            if progress.needs_wait() || legacy_backoff && progress == Progress::Advanced {
                break;
            }
        }
        max_steps = max_steps.max(steps);
        device.ticks += 480;
        if tick > 20 {
            crate::performance_support::begin_interval();
        }
        let result = renderer.service(&mut device, 480, pcm::Gain::new(1.0, false).unwrap());
        if tick > 20 {
            let (calls, bytes) = crate::performance_support::end_interval();
            allocation_calls += calls;
            allocation_bytes += bytes;
        }
        result.unwrap();
    }
    assert_eq!((allocation_calls, allocation_bytes), (0, 0));
    let starved = renderer.submissions().starvation;
    let reads = counts.reads.get();
    stop(&mut worker, &mut renderer, &control, &mut device, &counts);
    (starved, max_steps, reads)
}
#[test]
fn producer_progress_actual_transport_480_service_exposes_legacy_starvation_without_new_waits() {
    let old = demand(true);
    let repaired = demand(false);
    assert!(
        old.0 > 0,
        "Counterfactual old backoff must reproduce queue depletion"
    );
    assert_eq!(repaired.0, 0);
    assert!(repaired.1 < 128 && repaired.2 < 400);
    println!(
        "producer-demand legacy_starvation={} repaired_starvation={} max_productive_steps={} actual_reads={}",
        old.0, repaired.0, repaired.1, repaired.2
    );
}
fn capacity_backpressure(reservations: bool) {
    let (mut worker, mut renderer, control, time, counts) = setup(96000, false);
    if reservations {
        worker.expect_next();
    }
    let mut blocked = false;
    for _ in 0..200 {
        if worker.pump(&time).unwrap() == Progress::Blocked {
            blocked = true;
            break;
        }
    }
    assert!(
        blocked,
        "Setup must reach genuine capacity within a finite number of steps"
    );
    assert_eq!(
        worker.writer.queued_slots(),
        if reservations { 5 } else { 8 }
    );
    let a = worker.active.as_ref().unwrap();
    let pending = (
        a.pipeline.pending_frames(),
        a.pending.as_ref().map(|p| (p.offset, p.meta.frames)),
    );
    assert!(pending.0 > 0 || pending.1.is_some());
    let reads = counts.reads.get();
    crate::performance_support::begin_interval();
    for _ in 0..64 {
        let p = worker.pump(&time).unwrap();
        assert_eq!(p, Progress::Blocked);
        assert!(p.needs_wait());
    }
    let allocation = crate::performance_support::end_interval();
    assert_eq!(allocation, (0, 0));
    let a = worker.active.as_ref().unwrap();
    assert_eq!(
        (
            a.pipeline.pending_frames(),
            a.pending.as_ref().map(|p| (p.offset, p.meta.frames))
        ),
        pending
    );
    assert_eq!(counts.reads.get(), reads);
    let l = worker.writer.limits;
    assert_eq!(
        (
            l.slot_frames,
            l.buffer_frames,
            l.prepared_bytes,
            l.prepared_frame_capacity
        ),
        (1200, 2400, 326400, 20400)
    );
    let mut device = Device::new();
    stop(&mut worker, &mut renderer, &control, &mut device, &counts);
}
#[test]
fn producer_progress_capacity_reservations_are_bounded_and_cancelable_without_extra_reads() {
    capacity_backpressure(true);
}
#[test]
fn producer_progress_full_pool_without_consumption_waits_and_cancels_without_spinning() {
    capacity_backpressure(false);
}
#[test]
fn producer_progress_verified_eof_zero_retained_and_idle_wait_remain_bounded() {
    let (mut worker, mut renderer, control, time, counts) = setup(1, false);
    worker.expect_next();
    let mut end = false;
    let mut steps = 0;
    while steps < 36 {
        steps += 1;
        let p = worker.pump(&time).unwrap();
        if matches!(p, Progress::ProducedEnd(_)) {
            end = true;
            break;
        }
        assert_eq!(p, Progress::Advanced);
        assert!(!p.needs_wait());
    }
    assert!(end);
    assert_eq!(counts.reads.get(), 2);
    for _ in 0..32 {
        let p = worker.pump(&time).unwrap();
        assert_eq!(p, Progress::Idle);
        assert!(p.needs_wait());
    }
    assert_eq!(counts.reads.get(), 2);
    assert_eq!(renderer.submissions().content, 0);
    let mut device = Device::new();
    stop(&mut worker, &mut renderer, &control, &mut device, &counts);
}
#[test]
fn producer_progress_source_fault_stays_latched_without_eof_or_retry() {
    let (mut worker, mut renderer, control, time, counts) = setup(96000, true);
    for _ in 0..2 {
        assert_eq!(
            worker.pump(&time),
            Err(Error::Source(SourceFault::Malformed))
        );
    }
    assert_eq!(counts.reads.get(), 1);
    assert!(worker.active.as_ref().unwrap().verified_eof.is_none());
    control.request(2).unwrap();
    let mut device = Device::new();
    assert_eq!(worker.retire(), Err(Error::Busy));
    renderer.quiesce(&mut device).unwrap();
    worker.retire().unwrap();
    assert_eq!(counts.retires.get(), 1);
}
#[test]
fn producer_progress_cancel_after_advancement_prevents_pending_publication() {
    let (mut worker, mut renderer, control, time, counts) = setup(96000, false);
    assert_eq!(worker.pump(&time), Ok(Progress::Advanced));
    let reads = counts.reads.get();
    let mut device = Device::new();
    stop(&mut worker, &mut renderer, &control, &mut device, &counts);
    assert_eq!(counts.reads.get(), reads);
    assert_eq!(renderer.submissions().content, 0);
}

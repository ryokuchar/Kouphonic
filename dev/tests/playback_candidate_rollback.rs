// GPL-3.0-only. Actual serial Worker/Pipeline/Renderer rollback, fixed clock.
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
#[derive(Clone, Default)]
struct Counts {
    active: Rc<Cell<u32>>,
    retired: Rc<Cell<u32>>,
    discarded: Rc<Cell<u32>>,
}
struct Factory(Counts);
impl Provider for Factory {
    fn validate(&mut self, _: &Segment) -> core::result::Result<(), SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> core::result::Result<Box<dyn Lease>, SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        s: &Segment,
        _: Cancellation,
    ) -> core::result::Result<Box<dyn Source>, SourceFault> {
        assert_eq!(self.0.active.get(), 0, "one actual decoder at a time");
        self.0.active.set(1);
        let total = s.spec.exact_presentation_total.unwrap() as usize;
        Ok(Box::new(Input {
            s: s.clone(),
            samples: (0..total * 2)
                .map(|i| ((i % 97) as f64 - 48.0) / 2048.0)
                .collect(),
            at: 0,
            counts: self.0.clone(),
            retired: false,
        }))
    }
    fn discarded(&mut self, i: pcm::Identity) -> core::result::Result<(), SourceFault> {
        assert_eq!(i.source, 2);
        assert_eq!(self.0.active.get(), 0);
        self.0.discarded.set(self.0.discarded.get() + 1);
        Ok(())
    }
}
struct Input {
    s: Segment,
    samples: Vec<f64>,
    at: usize,
    counts: Counts,
    retired: bool,
}
impl Source for Input {
    fn decode_generation(&self) -> u64 {
        self.s.decode_generation
    }
    fn read(&mut self, i: pcm::Identity) -> core::result::Result<Read<'_>, SourceFault> {
        assert_eq!(i, self.s.identity);
        let total = self.samples.len() / 2;
        if self.at == total {
            return Ok(Read::VerifiedEnd {
                source_end: total as u64,
            });
        }
        let start = self.at;
        self.at = (self.at + 73).min(total);
        Ok(Read::Chunk(processing::Input {
            samples: processing::SuppliedSamples::F64(pcm::Samples::Interleaved(
                &self.samples[start * 2..self.at * 2],
            )),
            frames: self.at - start,
            source_start: start as u64,
            spec: self.s.spec,
            identity: i,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> core::result::Result<(), SourceFault> {
        Err(SourceFault::Unsupported)
    }
    fn retire(&mut self) -> core::result::Result<(), SourceFault> {
        assert!(!self.retired);
        self.retired = true;
        self.counts.active.set(0);
        self.counts.retired.set(self.counts.retired.get() + 1);
        Ok(())
    }
}
#[derive(Default)]
struct Output {
    frames: u64,
    bytes: Vec<u8>,
}
impl super::super::Device for Output {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.frames, 48000))
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> Result<()> {
        self.frames += n as u64;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn segment(source: u64, rate: u32, total: u64) -> Segment {
    let mut s = fixture::segment();
    s.spec.rate = rate;
    s.spec.timebase = pcm::Rational::new(1, rate as u64).unwrap();
    s.spec.exact_presentation_total = Some(total);
    s.identity.source = source as u128;
    s.identity.source_generation = source + 1;
    s.identity.segment = source + 10;
    s.identity.handoff_ticket = source - 1;
    s.decode_generation = source + 18;
    s.decision = crate::playback::output_policy::shared_decision(
        s.decision.endpoint.clone(),
        crate::playback::output_policy::Source {
            rate,
            layout: s.spec.layout,
            native: s.spec.native,
        },
        s.decision.requested,
        s.decision.wire,
    )
    .unwrap();
    s
}
fn produced(w: &mut Worker<Factory>) -> pcm::Identity {
    let mut last=Progress::Idle;
    for _ in 0..256 {
        last=w.pump(&Time).unwrap();
        if let Progress::ProducedEnd(end) = last {
            return end;
        }
    }
    panic!("bounded generated source did not finish: last={last:?}, active={:?}, next={:?}, interrupted={:?}, produced={:?}, queued={}, pending={}, target={}, first_pending={}",w.active.as_ref().map(|a|a.segment.identity),w.next.as_ref().map(|s|s.identity),w.interrupted,w.produced,w.writer.queued_slots(),w.staged_frames,w.target,w.first_pending)
}
fn run(discard: bool) -> (Vec<u8>, Cursor) {
    let a = segment(1, 44100, 257);
    let b = segment(2, 32000, 17);
    let c = segment(3, 96000, 513);
    let (mut writer, mut renderer, control) = fixture::transport(&a);
    let task = Arc::new(super::super::boundary::Session::new().unwrap());
    let policy = Arc::new(super::super::boundary::Policy::new(1, 0).unwrap());
    renderer
        .prepare_boundary_cutoff(&mut writer, task.clone(), a.identity)
        .unwrap();
    task.activate(policy.clone()).unwrap();
    let counts = Counts::default();
    let mut worker = Worker::new(Factory(counts.clone()), writer);
    worker.start(a.clone(), None).unwrap();
    worker.expect_next();
    produced(&mut worker);
    let phase = worker.phase;
    let deadline = worker.deadline;
    let end = worker.produced;
    if discard {
        worker.begin_speculation(b.identity).unwrap();
        worker.next(b.clone()).unwrap();
        worker.expect_next();
        produced(&mut worker);
        task.gate.invalidate().unwrap();
        worker.begin_discard(b.identity).unwrap();
        assert_eq!(worker.phase, phase);
        assert_eq!(worker.deadline, deadline);
        assert_eq!(
            worker.produced.map(|e| (
                e.identity,
                e.output_end,
                e.output_start,
                e.source_end,
                e.terminal
            )),
            end.map(|e| (
                e.identity,
                e.output_end,
                e.output_start,
                e.source_end,
                e.terminal
            ))
        );
        task.publish_native_discard(b.identity.source_generation);
        task.request_discard(b.identity.source_generation).unwrap();
        // This fixture has no compiler or processing owner. The distinct real
        // DSP-box/job join is exercised by render_candidate_discard and root.
        task.acknowledge_processing_discard(b.identity.source_generation);
        let mut output = Output::default();
        renderer.poll(&mut output).unwrap();
        assert!(task.render_discarded(b.identity.source_generation));
        assert!(task.discard_returns_complete(b.identity.source_generation));
        worker.complete_discard(b.identity).unwrap();
        task.finish_discard(b.identity.source_generation).unwrap();
        assert_eq!(counts.discarded.get(), 1);
    } else {
        task.gate.invalidate().unwrap();
    }
    worker.next(c.clone()).unwrap();
    worker.finish_next().unwrap();
    produced(&mut worker);
    let serial = task.gate.snapshot().authorization();
    worker
        .publish_successor_authorization(super::super::SuccessorAuthorization {
            serial,
            policy: policy.load(),
            predecessor: a.identity,
            successor: c.identity,
        })
        .unwrap();
    task.gate.authorize(serial).unwrap();
    let mut output = Output::default();
    let mut cursor = Cursor::default();
    for _ in 0..32 {
        renderer
            .service(&mut output, 128, pcm::Gain::new(1.0, false).unwrap())
            .unwrap();
        cursor = renderer.poll(&mut output).unwrap();
        if cursor.ended {
            break;
        }
    }
    assert!(cursor.ended);
    assert_eq!(cursor.identity, Some(c.identity));
    assert_eq!(renderer.submissions().starvation, 0);
    assert_eq!(counts.active.get(), 0);
    control.request(2).unwrap();
    renderer.quiesce(&mut output).unwrap();
    worker.retire().unwrap();
    assert_eq!(counts.retired.get(), if discard { 3 } else { 2 });
    (output.bytes, cursor)
}
#[test]
fn candidate_rollback_restores_original_src_phase_end_and_deadline_with_exact_a_c_output() {
    let baseline = run(false);
    let discarded = run(true);
    assert_eq!(discarded, baseline);
}

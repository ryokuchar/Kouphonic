//! Actual T Renderer + original Worker/Pipeline controls. Provider/driver are
//! deterministic in-memory test adapters, not decoder/device qualification.
use super::worker::{Clock, Lease, Provider, Read, Segment, Source, SourceFence, Worker};
use super::*;
use crate::playback::session::transport_plan::TransportPlan;
use std::time::Duration;
#[path = "support/exclusive_initial_bridge_diagnostic.rs"]
mod exclusive_initial_bridge_diagnostic;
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
    fn validate(&mut self) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
}
struct Factory;
impl Provider for Factory {
    fn validate(&mut self, _: &Segment) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> std::result::Result<Box<dyn Lease>, SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        s: &Segment,
        _: Cancellation,
    ) -> std::result::Result<Box<dyn Source>, SourceFault> {
        let frames = s.spec.exact_presentation_total.unwrap() as usize;
        Ok(Box::new(Input {
            segment: s.clone(),
            samples: (0..frames * s.spec.layout.channels())
                .map(|n| value(n as u64))
                .collect(),
            next: 0,
        }))
    }
}
fn value(n: u64) -> f64 {
    ((n % 2047) + 1) as f64 / 8192.0
}
struct Input {
    segment: Segment,
    samples: Vec<f64>,
    next: usize,
}
impl Source for Input {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(&mut self, identity: pcm::Identity) -> std::result::Result<Read<'_>, SourceFault> {
        assert_eq!(identity, self.segment.identity);
        let total = self.segment.spec.exact_presentation_total.unwrap() as usize;
        if self.next == total {
            return Ok(Read::VerifiedEnd {
                source_end: total as u64,
            });
        }
        let start = self.next;
        let frames = (total - start).min(128);
        self.next += frames;
        let c = self.segment.spec.layout.channels();
        Ok(Read::Chunk(processing::Input {
            samples: processing::SuppliedSamples::F64(pcm::Samples::Interleaved(
                &self.samples[start * c..self.next * c],
            )),
            frames,
            source_start: start as u64,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> std::result::Result<(), SourceFault> {
        Err(SourceFault::Unsupported)
    }
    fn retire(&mut self) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
}
#[derive(Default)]
struct Driver {
    ticks: u64,
    rate: u32,
    writes: Vec<usize>,
    bytes: Vec<u8>,
    write_error: bool,
    clock_error: bool,
}
impl Device for Driver {
    fn clock(&mut self) -> Result<(u64, u64)> {
        if self.clock_error {
            Err(Error::Clock)
        } else {
            Ok((self.ticks, self.rate as u64))
        }
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> Result<()> {
        if self.write_error {
            return Err(Error::WriteFailed);
        }
        self.writes.push(frames);
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn rig(
    buffer: usize,
    total: usize,
    rate: u32,
    mask: u32,
    encoding: pcm::Encoding,
) -> (Worker<Factory>, Renderer, Arc<Control>, Driver) {
    let mut segment = fixture::segment();
    let layout = pcm::Layout::from_mask(mask).unwrap();
    segment.spec.rate = rate;
    segment.spec.layout = layout;
    segment.spec.timebase = pcm::Rational::new(1, rate as u64).unwrap();
    segment.spec.exact_presentation_total = Some(total as u64);
    segment.decision = crate::playback::output_policy::shared_decision(
        segment.decision.endpoint.clone(),
        crate::playback::output_policy::Source {
            rate,
            layout,
            native: pcm::NativeSample::F64,
        },
        Preferences::default(),
        Tuple::new(
            rate,
            mask,
            encoding,
            crate::playback::output_policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    segment.decision.mode = Mode::Exclusive;
    let plan = TransportPlan::from_layout(
        rate,
        layout,
        encoding,
        buffer,
        buffer.min((rate / 100) as usize),
    )
    .unwrap();
    let (mut writer, mut renderer, control) = transport(
        &segment.decision,
        Fence {
            epoch: 1,
            device: 5,
            session: 3,
            settings: 7,
        },
        plan.slot_frames(),
        buffer,
    )
    .unwrap();
    writer.install_incremental_plan(plan).unwrap();
    renderer.enable_incremental(plan).unwrap();
    let mut worker = Worker::new(Factory, writer);
    worker.start(segment, None).unwrap();
    (
        worker,
        renderer,
        control,
        Driver {
            rate,
            ..Default::default()
        },
    )
}
fn assemble(worker: &mut Worker<Factory>, renderer: &mut Renderer, buffer: usize) {
    assert!(
        renderer
            .begin_assembly(buffer, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    for _ in 0..10000 {
        for _ in 0..4 {
            worker.pump(&Time).unwrap();
        }
        if renderer.assemble_turn(None).unwrap() == AssemblyTurn::Ready {
            return;
        }
    }
    panic!("deterministic original producer failed to complete transaction");
}
fn retire(
    mut worker: Worker<Factory>,
    mut renderer: Renderer,
    control: Arc<Control>,
    mut driver: Driver,
) {
    control.request(2).unwrap();
    renderer.quiesce(&mut driver).unwrap();
    worker.retire().unwrap();
    assert_eq!(control.acknowledged(), 2);
}
#[test]
fn t_runtime_exclusive_twelve_original_slots_recycle_into_one_exact_write() {
    let (mut w, mut r, c, mut d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    assemble(&mut w, &mut r, 2880);
    assert_eq!(r.timeline.submitted(), 0);
    assert!(d.writes.is_empty());
    assert_eq!(
        r.incremental
            .as_ref()
            .unwrap()
            .transaction
            .as_ref()
            .unwrap()
            .assembly
            .region_count(),
        1
    );
    assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
    assert_eq!(d.writes, [2880]);
    let expected: Vec<u8> = (0..5760).flat_map(|n| value(n).to_le_bytes()).collect();
    assert_eq!(d.bytes, expected);
    assert_eq!(r.submissions.content, 2880);
    assert_eq!(r.submissions.starvation, 0);
    retire(w, r, c, d);
}
#[test]
fn t_runtime_steady_forty_native_writes_keep_exact_content_and_bounded_history() {
    let (mut w, mut r, c, mut d) = rig(2880, 2880 * 41, 48000, 3, pcm::Encoding::Float64);
    r.poll(&mut d).unwrap();
    for n in 0..40u64 {
        assemble(&mut w, &mut r, 2880);
        assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
        d.ticks = (n + 1) * 2880;
        r.poll(&mut d).unwrap();
        assert_eq!(r.timeline.cursor().source_frame, d.ticks);
        assert!(r.timeline.intervals() <= 1);
    }
    let expected: Vec<u8> = (0..2880 * 40 * 2)
        .map(|n| n as u64)
        .flat_map(|n| value(n).to_le_bytes())
        .collect();
    assert_eq!(d.bytes, expected);
    assert_eq!(r.submissions.content, 2880 * 40);
    assert_eq!(d.writes.len(), 40);
    retire(w, r, c, d);
}
#[test]
fn t_runtime_failed_native_write_has_no_acceptance_and_cannot_replay() {
    let (mut w, mut r, c, mut d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    assemble(&mut w, &mut r, 2880);
    d.write_error = true;
    assert_eq!(r.submit_assembly(&mut d, 2880), Err(Error::WriteFailed));
    assert_eq!(r.timeline.submitted(), 0);
    assert_eq!(r.submissions, Submissions::default());
    assert_eq!(r.assemble_turn(None), Err(Error::WriteFailed));
    assert!(d.bytes.is_empty());
    retire(w, r, c, d);
}
#[test]
fn t_runtime_success_then_clock_failure_preserves_native_acceptance() {
    let (mut w, mut r, c, mut d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    assemble(&mut w, &mut r, 2880);
    r.submit_assembly(&mut d, 2880).unwrap();
    d.clock_error = true;
    assert_eq!(r.poll(&mut d), Err(Error::Clock));
    assert_eq!(r.timeline.submitted(), 2880);
    assert_eq!(r.submissions.content, 2880);
    assert_eq!(d.writes, [2880]);
    d.clock_error = false;
    retire(w, r, c, d);
}
#[test]
fn t_runtime_partial_cancellation_returns_original_slots_only_after_halt_ack() {
    let (mut w, mut r, c, mut d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
        .unwrap();
    for _ in 0..10 {
        w.pump(&Time).unwrap();
    }
    assert_ne!(r.assemble_turn(None).unwrap(), AssemblyTurn::Ready);
    c.request(2).unwrap();
    assert_eq!(c.acknowledged(), 0);
    assert_eq!(w.retire(), Err(Error::Busy));
    assert_eq!(r.assemble_turn(None), Err(Error::Canceled));
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
    assert_eq!(c.acknowledged(), 2);
    assert!(d.bytes.is_empty());
}
#[test]
fn t_runtime_short_verified_eof_padding_is_bounded_and_excluded_from_content() {
    let (mut w, mut r, c, mut d) = rig(2880, 173, 48000, 3, pcm::Encoding::Float64);
    assemble(&mut w, &mut r, 2880);
    r.submit_assembly(&mut d, 2880).unwrap();
    assert_eq!(r.submissions.content, 173);
    assert_eq!(r.submissions.padding, 2707);
    assert!(r.continuing_start_covered());
    assert!(d.bytes[173 * 16..].iter().all(|b| *b == 0));
    r.poll(&mut d).unwrap();
    d.ticks = 2880;
    r.poll(&mut d).unwrap();
    assert_eq!(r.timeline.cursor().source_frame, 173);
    assert!(r.terminal_consumed());
    retire(w, r, c, d);
}
#[test]
fn t_runtime_startup_requires_real_next_full_buffer_and_queued_guard() {
    let (mut w, mut r, c, mut d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    assemble(&mut w, &mut r, 2880);
    r.submit_assembly(&mut d, 2880).unwrap();
    assert!(!r.continuing_start_covered());
    assemble(&mut w, &mut r, 2880);
    // Exact counters alone cannot claim future source frames; actual q must be published.
    while r.control.queued_content_frames() < r.quantum() as u64 {
        w.pump(&Time).unwrap();
    }
    assert!(r.continuing_start_covered());
    assert_eq!(r.timeline.submitted(), 2880);
    assert_eq!(r.assembly_content_frames(), 2880);
    retire(w, r, c, d);
}
#[test]
fn t_runtime_actual_eight_and_eighteen_role_pipelines_cross_software_piece_count() {
    for (rate, mask, buffer, encoding) in [
        (192000, 0x63f, 11520, pcm::Encoding::Float32),
        (
            192000,
            pcm::KNOWN_SPEAKER_MASK,
            2880,
            pcm::Encoding::Float64,
        ),
    ] {
        let channels = mask.count_ones() as usize;
        let (mut w, mut r, c, mut d) = rig(buffer, buffer * 3, rate, mask, encoding);
        assemble(&mut w, &mut r, buffer);
        assert_eq!(r.submit_assembly(&mut d, buffer), Ok(buffer));
        let expected: Vec<u8> = (0..buffer * channels)
            .flat_map(|n| {
                if encoding == pcm::Encoding::Float32 {
                    (value(n as u64) as f32).to_le_bytes().to_vec()
                } else {
                    value(n as u64).to_le_bytes().to_vec()
                }
            })
            .collect();
        assert_eq!(d.bytes, expected);
        assert_eq!(r.submissions.starvation, 0);
        retire(w, r, c, d);
    }
}

struct IntegerFactory;
impl Provider for IntegerFactory {
    fn validate(&mut self, _: &Segment) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> std::result::Result<Box<dyn Lease>, SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &Segment,
        _: Cancellation,
    ) -> std::result::Result<Box<dyn Source>, SourceFault> {
        Ok(Box::new(IntegerInput {
            segment: segment.clone(),
            next: 0,
            values: (0..256)
                .map(|n| 123456789i32.wrapping_add(n * 29))
                .collect(),
        }))
    }
}
struct IntegerInput {
    segment: Segment,
    next: u64,
    values: Vec<i32>,
}
impl Source for IntegerInput {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(&mut self, identity: pcm::Identity) -> std::result::Result<Read<'_>, SourceFault> {
        let start = self.next;
        let frames = if let Some(total) = self.segment.spec.exact_presentation_total {
            if start == total {
                return Ok(Read::VerifiedEnd { source_end: total });
            }
            (total - start).min(128) as usize
        } else {
            128
        };
        self.next += frames as u64;
        Ok(Read::Chunk(processing::Input {
            samples: processing::SuppliedSamples::I32(pcm::Samples::Interleaved(
                &self.values[..frames * 2],
            )),
            frames,
            source_start: start,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> std::result::Result<(), SourceFault> {
        Err(SourceFault::Unsupported)
    }
    fn retire(&mut self) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
}
fn bridge_rig() -> (
    Worker<IntegerFactory>,
    Renderer,
    dsp::Port,
    Arc<Control>,
    pcm::Identity,
) {
    bridge_rig_total(None)
}
fn bridge_rig_total(
    total: Option<u64>,
) -> (
    Worker<IntegerFactory>,
    Renderer,
    dsp::Port,
    Arc<Control>,
    pcm::Identity,
) {
    let mut segment = fixture::segment();
    segment.spec.exact_presentation_total = total;
    segment.spec.native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    segment.lossless_integer = true;
    segment.decision = crate::playback::output_policy::shared_decision(
        segment.decision.endpoint.clone(),
        crate::playback::output_policy::Source {
            rate: 48000,
            layout: segment.spec.layout,
            native: segment.spec.native,
        },
        Preferences::default(),
        Tuple::new(
            48000,
            3,
            pcm::Encoding::Pcm32,
            crate::playback::output_policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    segment.decision.mode = Mode::Exclusive;
    let id = segment.identity;
    let plan =
        TransportPlan::from_layout(48000, segment.spec.layout, pcm::Encoding::Pcm32, 2880, 480)
            .unwrap();
    let (mut writer, mut r, c) = transport(
        &segment.decision,
        Fence {
            epoch: 1,
            device: 5,
            session: 3,
            settings: 7,
        },
        plan.slot_frames(),
        2880,
    )
    .unwrap();
    writer.install_incremental_plan(plan).unwrap();
    r.enable_incremental(plan).unwrap();
    let mut port = r.reserve_dsp(pcm::Precision::F64).unwrap();
    let mut w = Worker::new(IntegerFactory, writer);
    w.install_cutovers(port.take_worker_cutover_lane().unwrap())
        .unwrap();
    w.start(segment, None).unwrap();
    (w, r, port, c, id)
}
fn intent() -> crate::eq_contract::ProcessingIntent {
    crate::eq_contract::ProcessingIntent::capture(
        &crate::eq_contract::EqDocument::default(),
        crate::eq_contract::DspRevision::new(1).unwrap(),
    )
    .unwrap()
}
#[test]
fn t_bridge_preparation_reserves_actual_future_facts_without_applying_or_rebinding_source() {
    let (mut w, mut r, mut port, c, id) = bridge_rig();
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let previous = w.incarnation().unwrap();
    assert!(matches!(
        previous.supplied(),
        pcm::Representation::I32 { valid_bits: 32 }
    ));
    let future = w.prepare_bridge(id, intent()).unwrap();
    assert_eq!(future.previous, previous);
    assert_ne!(
        future.replacement.representation(),
        previous.representation()
    );
    assert_eq!(
        future.replacement.source_binding(),
        previous.source_binding()
    );
    assert_eq!(future.replacement.supplied(), pcm::Representation::F64);
    assert!(future.replacement.matches(*future.conversion));
    assert_eq!(w.incarnation().unwrap(), previous);
    assert_eq!(
        w.conversion_facts().unwrap().representation(),
        previous.supplied()
    );
    assert!(
        port.take_worker_cutover_lane().is_err(),
        "sole producer already moved to original worker"
    );
    w.discard_bridge(future.serial).unwrap();
    assert_eq!(w.incarnation().unwrap(), previous);
    c.request(2).unwrap();
    let mut d = Driver {
        rate: 48000,
        ..Default::default()
    };
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}
#[test]
fn t_bridge_frozen_native_transaction_retains_prepared_owner_without_early_W() {
    let (mut w, mut r, _port, c, id) = bridge_rig();
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let future = w.prepare_bridge(id, intent()).unwrap();
    assert!(
        r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    assert_eq!(w.commit_bridge(future.serial), Ok(false));
    assert_eq!(w.incarnation().unwrap(), future.previous);
    assert_eq!(
        w.conversion_facts().unwrap().representation(),
        future.previous.supplied()
    );
    assert_eq!(r.timeline.submitted(), 0);
    w.discard_bridge(future.serial).unwrap();
    c.request(2).unwrap();
    let mut d = Driver {
        rate: 48000,
        ..Default::default()
    };
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}

#[test]
fn t_bridge_one_original_request_finishes_after_partial_old_transaction_without_starvation() {
    let (mut w, mut r, _port, c, id) = bridge_rig();
    let mut d = Driver {
        rate: 48000,
        ..Default::default()
    };
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let future = w.prepare_bridge(id, intent()).unwrap();
    r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
        .unwrap();
    w.request_bridge_commit(future.serial).unwrap();
    let mut ready = false;
    for _ in 0..10000 {
        for _ in 0..4 {
            w.pump(&Time).unwrap();
            assert!(w.take_bridge_completion().is_none());
        }
        if r.assemble_turn(None).unwrap() == AssemblyTurn::Ready {
            ready = true;
            break;
        }
    }
    assert!(
        ready,
        "armed request must still supply all old PCM needed by partial native transaction"
    );
    for _ in 0..64 {
        w.pump(&Time).unwrap();
    }
    assert_eq!(w.incarnation().unwrap(), future.previous);
    assert_eq!(r.timeline.submitted(), 0);
    assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
    assert!(
        !r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
            .unwrap(),
        "next transaction yields the real pending worker"
    );
    let mut completed = false;
    for _ in 0..64 {
        w.pump(&Time).unwrap();
        if let Some((serial, result)) = w.take_bridge_completion() {
            assert_eq!(serial, future.serial);
            assert_eq!(result, Ok(()));
            completed = true;
            break;
        }
    }
    assert!(
        completed,
        "original commit must finish without Application replay"
    );
    assert_eq!(w.incarnation().unwrap(), future.replacement);
    assert!(w.take_bridge_completion().is_none());
    assert_eq!(d.writes, [2880]);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}
#[test]
fn t_bridge_discard_resolves_original_request_and_keeps_healthy_old_audio() {
    let (mut w, mut r, _port, c, id) = bridge_rig();
    let mut d = Driver {
        rate: 48000,
        ..Default::default()
    };
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let future = w.prepare_bridge(id, intent()).unwrap();
    r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
        .unwrap();
    w.request_bridge_commit(future.serial).unwrap();
    w.pump(&Time).unwrap();
    w.discard_bridge(future.serial).unwrap();
    assert_eq!(
        w.take_bridge_completion(),
        Some((future.serial, Err(Error::Canceled)))
    );
    assert!(w.fault().is_none());
    assert_eq!(w.incarnation().unwrap(), future.previous);
    assert_eq!(r.control.cutover_waiting.load(Ordering::Acquire), 0);
    let mut ready = false;
    for _ in 0..10000 {
        for _ in 0..4 {
            w.pump(&Time).unwrap();
        }
        if r.assemble_turn(None).unwrap() == AssemblyTurn::Ready {
            ready = true;
            break;
        }
    }
    assert!(ready);
    assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
    assert_eq!(r.submissions.content, 2880);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}
#[derive(Default)]
struct ProgressSignal {
    calls: std::sync::atomic::AtomicUsize,
    fail: AtomicBool,
}
impl Wake for ProgressSignal {
    fn wake(&self) -> Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            Err(Error::Device(88))
        } else {
            Ok(())
        }
    }
}
impl crate::playback::session::Signal for ProgressSignal {
    fn wait(&self, _: u32) -> Result<bool> {
        Ok(false)
    }
}
#[test]
fn t_service_progress_register_recheck_uses_its_original_output_channel() {
    let (w, mut r, c, d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
    let mut port = r.reserve_dsp(pcm::Precision::F64).unwrap();
    let signal = Arc::new(ProgressSignal::default());
    let application = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let app = application.clone();
    port.progress()
        .install_wake(Arc::new(move || {
            app.fetch_add(1, Ordering::SeqCst);
        }))
        .unwrap();
    let original_application_sequence = port.progress().snapshot();
    port.progress().subscribe(original_application_sequence);
    let hook = crate::playback::session::SignalProgress::install(
        port.service_progress().clone(),
        signal.clone(),
    )
    .unwrap();
    let watch = hook.snapshot().unwrap();
    let mut registered = None;
    assert!(
        hook.before_wait(watch, &mut registered).unwrap(),
        "first registration requires actual owner-turn predicate recheck"
    );
    assert!(!hook.before_wait(watch, &mut registered).unwrap());
    port.desire_processing(intent()).unwrap();
    assert!(signal.calls.load(Ordering::SeqCst) > 0);
    assert_eq!(application.load(Ordering::SeqCst), 0);
    assert!(hook.before_wait(watch, &mut registered).unwrap());
    let newer = hook.snapshot().unwrap();
    assert!(newer > watch);
    assert!(hook.before_wait(newer, &mut registered).unwrap());
    assert!(!hook.before_wait(newer, &mut registered).unwrap());
    hook.unsubscribe();
    drop(port);
    retire(w, r, c, d);
}
#[test]
fn t_service_progress_publication_before_registration_and_notification_failure_remain_observable() {
    for fail in [false, true] {
        let (w, mut r, c, d) = rig(2880, 10000, 48000, 3, pcm::Encoding::Float64);
        let mut port = r.reserve_dsp(pcm::Precision::F64).unwrap();
        let signal = Arc::new(ProgressSignal::default());
        let hook = crate::playback::session::SignalProgress::install(
            port.service_progress().clone(),
            signal.clone(),
        )
        .unwrap();
        let watch = hook.snapshot().unwrap();
        let mut registered = None;
        if fail {
            hook.before_wait(watch, &mut registered).unwrap();
            signal.fail.store(true, Ordering::SeqCst);
            port.desire_processing(intent()).unwrap();
            assert_eq!(hook.snapshot(), Err(Error::Device(88)));
            assert_eq!(
                hook.before_wait(watch, &mut registered),
                Err(Error::Device(88))
            );
        } else {
            port.desire_processing(intent()).unwrap();
            assert_eq!(signal.calls.load(Ordering::SeqCst), 0);
            assert!(
                hook.before_wait(watch, &mut registered).unwrap(),
                "a completed publication cannot disappear before registration"
            );
        }
        hook.unsubscribe();
        drop(port);
        retire(w, r, c, d);
    }
}

#[test]
fn t_bridge_source_eof_resolves_pending_for_successor_without_faulting_old_tail() {
    let (mut w, mut r, _port, c, id) = bridge_rig_total(Some(173));
    let mut d = Driver {
        rate: 48000,
        ..Default::default()
    };
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let future = w.prepare_bridge(id, intent()).unwrap();
    assert!(
        r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    w.request_bridge_commit(future.serial).unwrap();
    let mut completion = None;
    let mut ready = false;
    for _ in 0..10000 {
        for _ in 0..4 {
            w.pump(&Time).unwrap();
            if let Some(result) = w.take_bridge_completion() {
                assert!(completion.is_none());
                completion = Some(result);
            }
        }
        if r.assemble_turn(None).unwrap() == AssemblyTurn::Ready {
            ready = true;
            break;
        }
    }
    assert!(ready);
    assert_eq!(
        completion,
        Some((future.serial, Err(Error::HandoffNotReady)))
    );
    assert!(w.fault().is_none());
    assert_eq!(r.control.cutover_waiting.load(Ordering::Acquire), 0);
    assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
    assert_eq!(r.submissions.content, 173);
    assert_eq!(r.submissions.padding, 2707);
    assert!(r.continuing_start_covered());
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}

// Full control-plane captures describe only the synthetic provider used here.
// Actual worker facts/IDs and actual R allocations remain the admission producers.
fn control_document() -> crate::eq_contract::EqDocument {
    use crate::eq_contract as c;
    let mut doc = c::EqDocument::default();
    let mut profile = doc.profiles.as_slice()[0].clone();
    profile.rg_mode = c::ReplayGainMode::Disabled;
    profile.preamp_without_db = c::PreampDb::new(0.0).unwrap();
    doc.profiles = c::BoundedVec::new(vec![profile]).unwrap();
    doc
}
fn control_key(
    worker: worker::WorkerIncarnation,
    total: u64,
    token: u64,
) -> crate::eq_contract::DspKey {
    use crate::{eq_contract as c, metadata::technical as tech};
    let identity = worker.identity();
    let doc = control_document();
    let profile = doc.active_profile().unwrap();
    c::DspKey {
        token: c::OperationToken::new(token).unwrap(),
        document_revision: doc.revision,
        profile_id: profile.id,
        profile_revision: profile.revision,
        dsp_revision: c::DspRevision::new(1).unwrap(),
        identity,
        source: c::SourceVersion {
            object_key: c::BoundedVec::new(vec![identity.segment as u8]).unwrap(),
            file_bytes: total * 16,
            modified_ns: 0,
            stream: tech::Stream {
                backend: tech::Backend::Symphonia,
                container: tech::Container::Wave,
                codec: tech::Codec::Pcm,
                profile: 1,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: 48000,
                channel_mask: 3,
                native: tech::Native::F64,
                total_kind: tech::TotalKind::Exact,
                total_frames: Some(total),
                trim: tech::Trim::None,
                timebase_num: 1,
                timebase_den: 48000,
                capability_revision: 1,
                spec_revision: 1,
            },
        },
        metadata_revision: std::num::NonZeroU64::new(identity.segment),
        header_policy: None,
        rate: 48000,
        layout: pcm::Layout::from_mask(3).unwrap(),
        precision: pcm::Precision::F64,
    }
}
fn control_neutral(
    worker: worker::WorkerIncarnation,
    total: u64,
    token: u64,
) -> Box<dsp::ProcessingPrepared> {
    use crate::eq_contract as c;
    let doc = control_document();
    let intent = c::ProcessingIntent::capture(&doc, c::DspRevision::new(1).unwrap()).unwrap();
    let proof = c::PassthroughIntent::new(intent.stamp(), doc.active_profile().unwrap()).unwrap();
    let key = c::ProcessingDescriptorKey::new(
        control_key(worker, total, token),
        intent,
        worker.representation(),
        worker.source_binding(),
    )
    .unwrap();
    dsp::ProcessingPrepared::neutral(key, proof).unwrap()
}
fn control_initial(w: &Worker<Factory>, r: &mut Renderer, total: u64) -> dsp::Port {
    use crate::{eq_contract as c, playback::session::source};
    let worker = w.incarnation().unwrap();
    let key = control_key(worker, total, 1);
    let doc = control_document();
    let intent = c::ProcessingIntent::capture(&doc, c::DspRevision::new(1).unwrap()).unwrap();
    let mut port = r.reserve_dsp(pcm::Precision::F64).unwrap();
    port.install_initial_processing_intent(intent).unwrap();
    assert!(
        port.submit_processing(control_neutral(worker, total, 1))
            .is_ok()
    );
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let owner = source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable(
            "synthetic joined T control; no decoder runtime",
        ),
    );
    let captured = owner
        .bind_loudness(
            1,
            c::CapturedLoudness {
                track: crate::query::TrackId::new(1).unwrap(),
                source: key.source.clone(),
                metadata_revision: key.metadata_revision,
                availability: c::LoudnessAvailability::Missing,
                snapshot: None,
            },
        )
        .unwrap();
    let setup = dsp::InitialDspSetup {
        intent,
        facts: Arc::new(source::DspFacts {
        seek_supported:true,
            loudness: Some(captured),
            inspection_header: None,
            expected_runtime_policy: None,
        }),
        active_channels: 3,
    };
    r.install_preparation_worker(worker.identity(), worker)
        .unwrap();
    assert!(r.prepare_initial_dsp(&setup, worker.identity()).unwrap());
    port
}
fn control_open_b_without_pcm(w: &mut Worker<Factory>) -> worker::WorkerIncarnation {
    let mut b = fixture::segment();
    b.identity = pcm::Identity {
        source: 2,
        source_generation: 3,
        segment: 12,
        handoff_ticket: 1,
        ..b.identity
    };
    b.spec.exact_presentation_total = Some(10000);
    b.decision.mode = Mode::Exclusive;
    w.next(b).unwrap();
    for _ in 0..1000 {
        w.pump(&Time).unwrap();
        if let Ok(worker) = w.incarnation() {
            if worker.identity().source == 2 {
                return worker;
            }
        }
    }
    panic!("original source owner must construct B after real A EOF/retirement");
}
fn control_packet(
    port: &dsp::Port,
    w: &Worker<Factory>,
    old: Arc<dsp::ProcessingPreparationView>,
    token: u64,
) -> Box<dsp::ProcessingSourceReplacement> {
    let future = w.incarnation().unwrap();
    let reservation = port.reserve_processing_source().unwrap();
    dsp::ProcessingSourceReplacement::prepare(
        reservation,
        Arc::new(w.conversion_facts().unwrap()),
        future,
        [Some((old, control_neutral(future, 10000, token))), None],
    )
    .unwrap()
}
#[test]
fn t_control_zero_content_current_worker_publishes_preparation_without_acceptance() {
    let (w, mut r, c, d) = rig(2880, 173, 48000, 3, pcm::Encoding::Float64);
    let actual = w.incarnation().unwrap();
    let mut port = control_initial(&w, &mut r, 173);
    let basis = port
        .take_preparation_basis()
        .expect("actual Current Ready and selected bank must publish before first content");
    assert_eq!(
        basis.evidence,
        dsp::ProcessingPreparationEvidence::InitialPrepared(actual)
    );
    let owner = basis.owners[0].as_ref().unwrap();
    assert_eq!(owner.identity, actual.identity());
    assert_eq!(owner.representation, actual.representation());
    assert_eq!(owner.source_binding, actual.source_binding());
    assert_eq!(r.timeline.submitted(), 0);
    assert_eq!(r.submissions(), Submissions::default());
    assert!(port.take_processing_basis().is_none());
    assert!(port.take_processing_reply().is_none());
    assert!(d.writes.is_empty());
    c.request(2).unwrap();
    let mut d = d;
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    let mut w = w;
    w.retire().unwrap();
}
#[test]
fn t_control_sent_b_cancel_returns_original_without_b_pcm_or_new_write() {
    let (mut w, mut r, c, mut d) = rig(2880, 173, 48000, 3, pcm::Encoding::Float64);
    let mut port = control_initial(&w, &mut r, 173);
    let basis = port.take_preparation_basis().unwrap();
    let old = basis.owners[0].as_ref().unwrap().view.clone();
    let _future = control_open_b_without_pcm(&mut w);
    assert!(
        r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    assert_eq!(r.assemble_turn(None), Ok(AssemblyTurn::Advanced));
    assert!(r.current.is_none());
    assert!(r.ready.is_empty());
    let packet = control_packet(&port, &w, old, 2);
    let pointer = &*packet as *const _ as usize;
    let cancel = packet.cancellation_ticket();
    assert!(port.submit_processing_source(packet).is_ok());
    assert_eq!(
        cancel.cancel(),
        dsp::ProcessingSourceCancelResult::Requested
    );
    assert!(port.take_processing_source_return().is_none());
    assert_eq!(r.assemble_turn(None), Ok(AssemblyTurn::AwaitInput));
    let mut original = port
        .take_processing_source_return()
        .expect("inputless partial service must drain cancellation");
    assert_eq!(&*original as *const _ as usize, pointer);
    assert_eq!(
        original.disposition(),
        dsp::ProcessingSourceDisposition::Rejected(crate::eq_contract::DspReason::Stale)
    );
    assert!(original.take_unused()[0].is_some());
    assert_eq!(cancel.cancel(), dsp::ProcessingSourceCancelResult::Returned);
    assert_eq!(r.assembly_content_frames(), 173);
    assert_eq!(r.timeline.submitted(), 0);
    assert!(d.writes.is_empty());
    assert!(r.fault().is_none());
    drop(original);
    drop(cancel);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}
#[test]
fn t_control_cancellation_after_readiness_is_narrow_wait_then_accepts_fresh_b_packet() {
    let (mut w, mut r, c, mut d) = rig(2880, 173, 48000, 3, pcm::Encoding::Float64);
    let mut port = control_initial(&w, &mut r, 173);
    let basis = port.take_preparation_basis().unwrap();
    let old = basis.owners[0].as_ref().unwrap().view.clone();
    let future = control_open_b_without_pcm(&mut w);
    for _ in 0..100 {
        if r.control.queued_content_frames() >= 413 {
            break;
        }
        w.pump(&Time).unwrap();
    }
    assert!(
        r.begin_assembly(2880, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    assert_eq!(r.assemble_turn(None), Ok(AssemblyTurn::Advanced));
    let packet = control_packet(&port, &w, old.clone(), 2);
    let pointer = &*packet as *const _ as usize;
    let cancel = packet.cancellation_ticket();
    assert!(port.submit_processing_source(packet).is_ok());
    let cancel_on_pack = cancel.clone();
    let once = Arc::new(AtomicBool::new(false));
    let invoked = once.clone();
    r.before_pack_control = Some(Arc::new(move |identity| {
        if identity == future.identity() && !invoked.swap(true, Ordering::SeqCst) {
            assert_eq!(
                cancel_on_pack.cancel(),
                dsp::ProcessingSourceCancelResult::Requested
            );
        }
    }));
    assert_eq!(r.assemble_turn(None), Ok(AssemblyTurn::AwaitControl));
    assert!(once.load(Ordering::SeqCst));
    assert!(r.fault().is_none());
    assert_eq!(r.offset, 0);
    assert_eq!(r.assembly_content_frames(), 173);
    assert_eq!(r.timeline.submitted(), 0);
    assert!(d.writes.is_empty());
    assert_eq!(
        r.current.as_ref().unwrap().worker_incarnation(),
        Some(future)
    );
    r.before_pack_control = None;
    let mut original = port.take_processing_source_return().unwrap();
    assert_eq!(&*original as *const _ as usize, pointer);
    assert_eq!(
        original.disposition(),
        dsp::ProcessingSourceDisposition::Rejected(crate::eq_contract::DspReason::Stale)
    );
    drop(original.take_unused());
    drop(original);
    drop(cancel);
    let replacement = control_packet(&port, &w, old, 3);
    assert!(port.submit_processing_source(replacement).is_ok());
    let mut ready = false;
    for _ in 0..10000 {
        for _ in 0..4 {
            w.pump(&Time).unwrap();
        }
        if r.assemble_turn(None).unwrap() == AssemblyTurn::Ready {
            ready = true;
            break;
        }
    }
    assert!(ready);
    assert_eq!(r.submit_assembly(&mut d, 2880), Ok(2880));
    assert_eq!(r.submissions.content, 2880);
    assert_eq!(r.submissions.silence, 0);
    assert_eq!(d.writes, [2880]);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    r.retire_source_bindings(true).unwrap();
    w.retire().unwrap();
}

fn shared_idle_eof_rig(
    total: u64,
) -> (
    Worker<Factory>,
    Renderer,
    Arc<Control>,
    Driver,
    Arc<boundary::Session>,
) {
    let mut segment = fixture::segment();
    segment.spec.exact_presentation_total = Some(total);
    let plan = TransportPlan::from_layout(
        48000,
        segment.spec.layout,
        pcm::Encoding::Float64,
        2400,
        480,
    )
    .unwrap();
    let (mut writer, mut renderer, control) = transport(
        &segment.decision,
        Fence {
            epoch: 1,
            device: 5,
            session: 3,
            settings: 7,
        },
        plan.slot_frames(),
        2400,
    )
    .unwrap();
    writer.install_incremental_plan(plan).unwrap();
    renderer.enable_incremental(plan).unwrap();
    let policy = Arc::new(boundary::Policy::new(1, 0).unwrap());
    let session = Arc::new(boundary::Session::with_policy(
        Arc::new(boundary::Gate::new(1).unwrap()),
        policy,
    ));
    renderer
        .prepare_boundary_cutoff(&mut writer, session.clone(), segment.identity)
        .unwrap();
    let mut worker = Worker::new(Factory, writer);
    worker.set_period_guard(480).unwrap();
    worker.start(segment, None).unwrap();
    worker.expect_next();
    worker.prepare_exhaustion();
    (
        worker,
        renderer,
        control,
        Driver {
            rate: 48000,
            ..Default::default()
        },
        session,
    )
}
fn submit_shared_content(w: &mut Worker<Factory>, r: &mut Renderer, d: &mut Driver, total: u64) {
    r.poll(d).unwrap();
    for _ in 0..10000 {
        if r.submissions.content == total {
            return;
        }
        w.pump(&Time).unwrap();
        if !r.assembly_active()
            && !r
                .begin_assembly(2400, pcm::Gain::new(1.0, false).unwrap())
                .unwrap()
        {
            continue;
        }
        if !r.assembly_ready() {
            let _ = r.assemble_turn(None).unwrap();
        }
        if r.assembly_ready() {
            r.submit_assembly(d, 2400).unwrap();
        }
    }
    panic!("actual Shared prefix producer did not submit its exact content");
}
#[test]
fn t_shared_idle_verified_eof_closes_policy_only_after_actual_final_content_consumption() {
    let (mut w, mut r, c, mut d, session) = shared_idle_eof_rig(480);
    submit_shared_content(&mut w, &mut r, &mut d, 480);
    for _ in 0..16 {
        w.pump(&Time).unwrap();
    }
    r.poll(&mut d).unwrap();
    assert!(!r.terminal_consumed());
    assert!(session.observed_terminal_policy().is_none());
    assert!(
        !r.begin_assembly(2400, pcm::Gain::new(1.0, false).unwrap())
            .unwrap(),
        "empty Shared queue creates no positive native prefix"
    );
    d.ticks = 479;
    assert_eq!(r.poll(&mut d).unwrap().source_frame, 479);
    assert!(!r.terminal_consumed());
    assert!(session.observed_terminal_policy().is_none());
    let before_writes = d.writes.clone();
    let before = r.submissions();
    d.ticks = 480;
    let actual = r.poll(&mut d).unwrap();
    assert!(actual.ended);
    assert_eq!(actual.source_frame, 480);
    assert!(r.terminal_consumed());
    assert_eq!(r.timeline.consumed(), 480);
    assert!(session.observed_terminal_policy().is_some());
    assert_eq!(d.writes, before_writes);
    assert_eq!(r.submissions(), before);
    assert_eq!(
        before,
        Submissions {
            content: 480,
            ..Submissions::default()
        }
    );
    retire(w, r, c, d);
}
#[test]
fn t_shared_idle_end_published_after_exact_clock_consumption_needs_no_padding_or_stop_to_end() {
    let (mut w, mut r, c, mut d, session) = shared_idle_eof_rig(480);
    submit_shared_content(&mut w, &mut r, &mut d, 480);
    assert!(r.end.iter().all(Option::is_none));
    assert!(r.cutoff().unwrap().extent.is_none());
    d.ticks = 480;
    r.poll(&mut d).unwrap();
    // The provider still has to return its real verified EOF. Neither duration nor
    // submitted/clock equality may substitute that original End publication.
    assert!(!r.terminal_consumed());
    assert!(session.observed_terminal_policy().is_none());
    for _ in 0..16 {
        w.pump(&Time).unwrap();
    }
    let before_writes = d.writes.clone();
    let actual = r.poll(&mut d).unwrap();
    assert!(actual.ended);
    assert!(r.terminal_consumed());
    assert_eq!(actual.source_frame, 480);
    assert!(session.observed_terminal_policy().is_some());
    assert_eq!(d.writes, before_writes);
    assert_eq!(
        r.submissions(),
        Submissions {
            content: 480,
            ..Submissions::default()
        }
    );
    retire(w, r, c, d);
}

#[test]
fn t_prepared_bridge_reserves_all_constructor_owners_before_advertising_future() {
    let (mut w, _r, _d, _control, id) = bridge_rig();
    w.pump(&Time).unwrap();
    w.pump(&Time).unwrap();
    let old = w.conversion_facts().unwrap().resources();
    let future = w.prepare_bridge(id, intent()).unwrap();
    let charge = future.resources;
    let new = future.conversion.resources();
    assert_eq!(
        charge.processing_overlap_bytes,
        old.processing_scratch_bytes
            + old.filter_state_bytes
            + new.processing_scratch_bytes
            + new.filter_state_bytes
            + std::mem::size_of::<processing::Pipeline>()
            + processing::FloatBridge::INLINE_BYTES
    );
    assert_eq!(
        charge.session_control_heap_bytes,
        2 * crate::playback::session::SignalProgress::HEAP_RESERVATION
            + crate::playback::session::CURRENT_WORKER_PUBLICATION_HEAP_BYTES
    );
    assert_eq!(
        charge.conversion_owner_peak_bytes,
        charge.processing_overlap_bytes
            + charge.facts_owner_bytes
            + charge.cutover_owner_bytes
            + charge.session_control_heap_bytes
            + charge.publication_control_heap_bytes
    );
    assert!(
        charge.conversion_owner_peak_bytes <= worker::BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES
    );
    assert!(charge.software_peak_bytes <= pcm::POOL_BYTES);
    assert!(charge.software_peak_frames <= future.conversion.config().output_rate as usize / 2);
    // One retained reservation/facts owner: repeated preparation is an original
    // observation, not permission for another allocation or representation ID.
    let again = w.prepare_bridge(id, intent()).unwrap();
    assert!(Arc::ptr_eq(&future.conversion, &again.conversion));
    assert_eq!(future.serial, again.serial);
    assert_eq!(future.previous, w.incarnation().unwrap());
    assert_ne!(
        future.previous.representation(),
        future.replacement.representation()
    );
    w.discard_bridge(future.serial).unwrap();
    assert_eq!(w.incarnation().unwrap(), future.previous);
    // Returning the private preparation releases its original references;
    // externally retained immutable views keep their one allocation alive.
    assert_eq!(Arc::strong_count(&future.conversion), 2);
}

#[test]
fn t_bridge_constructor_reservation_accepts_exact_existing_allowance_and_refuses_one_byte_or_overflow()
 {
    let (w, _r, _d, _control, _id) = bridge_rig();
    let mut old = w.conversion_facts().unwrap().resources();
    let new = processing::Plan::for_processing(w.conversion_facts().unwrap().config())
        .unwrap()
        .resources();
    let initial = worker::BridgeResources::reserve(old, new, 0, 0).unwrap();
    old.processing_scratch_bytes +=
        worker::BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES - initial.conversion_owner_peak_bytes;
    let exact = worker::BridgeResources::reserve(old, new, 0, 0).unwrap();
    assert_eq!(
        exact.conversion_owner_peak_bytes,
        worker::BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES
    );
    old.processing_scratch_bytes += 1;
    assert!(matches!(
        worker::BridgeResources::reserve(old, new, 0, 0),
        Err(Error::Capacity)
    ));
    old.processing_scratch_bytes = usize::MAX;
    assert!(matches!(
        worker::BridgeResources::reserve(old, new, 0, 0),
        Err(Error::Capacity)
    ));
}

#[test]
fn t_bridge_existing_constructor_envelope_covers_constructed_known_role_and_rate_extremes() {
    let (w, _r, _d, _control, _id) = bridge_rig();
    let basis = w.conversion_facts().unwrap().config();
    for rate in [8_000, 48_000, 384_000] {
        for mask in [1, 3, pcm::KNOWN_SPEAKER_MASK] {
            let layout = pcm::Layout::from_mask(mask).unwrap();
            let plan =
                TransportPlan::from_layout(rate, layout, pcm::Encoding::Pcm32, 2880, 480).unwrap();
            let mut config = basis;
            config.source.rate = rate;
            config.source.layout = layout;
            config.output_rate = rate;
            config.output_layout = layout;
            config.slot_frames = plan.slot_frames();
            let original =
                processing::Pipeline::new(processing::Plan::new(config).unwrap()).unwrap();
            let old = original.conversion_facts().unwrap();
            assert!(matches!(
                old.representation(),
                pcm::Representation::I32 { .. }
            ));
            let replacement_plan = processing::Plan::for_processing(config).unwrap();
            let reserved = worker::BridgeResources::reserve(
                old.resources(),
                replacement_plan.resources(),
                0,
                0,
            )
            .unwrap();
            let replacement = original.prepare_float_bridge().unwrap();
            let actual = worker::BridgeResources::reserve(
                old.resources(),
                replacement.conversion_facts().unwrap().resources(),
                0,
                0,
            )
            .unwrap();
            assert_eq!(
                actual.conversion_owner_peak_bytes,
                reserved.conversion_owner_peak_bytes
            );
            assert!(actual.conversion_owner_peak_bytes <= pcm::SCRATCH_BYTES);
        }
    }
}

#[test]
fn t_production_graph_construction_gate_refuses_third_before_allocation_and_retains_abandoned_escaped_owners()
 {
    use crate::playback::session::construction::{self, Gate, Outcome, Reservation};
    use std::{
        num::NonZeroU64,
        sync::{Mutex, Weak},
    };
    struct Original {
        epoch: NonZeroU64,
        owners: Mutex<Option<[Weak<dsp::RenderProgress>; 3]>>,
        phase: std::sync::atomic::AtomicU8,
        returned: AtomicBool,
    }
    impl Reservation for Original {
        fn epoch(&self) -> NonZeroU64 {
            self.epoch
        }
        fn bind_progress(&self, owners: [&Arc<dsp::RenderProgress>; 3]) -> Result<()> {
            let mut bound = self.owners.lock().unwrap();
            if bound.is_some() {
                return Err(Error::Stale);
            }
            *bound = Some(owners.map(Arc::downgrade));
            Ok(())
        }
        fn construction_finished(&self, epoch: NonZeroU64, outcome: Outcome) {
            if epoch != self.epoch {
                return;
            }
            let desired = match outcome {
                Outcome::ReadyPublished => 1,
                Outcome::Abandoned => 2,
            };
            let _ = self
                .phase
                .compare_exchange(0, desired, Ordering::AcqRel, Ordering::Acquire);
        }
    }
    #[derive(Default)]
    struct Rows {
        rows: Mutex<[Option<Arc<Original>>; 2]>,
        token_allocations: AtomicU64,
    }
    impl Rows {
        fn reap(rows: &mut [Option<Arc<Original>>; 2]) {
            for row in rows {
                if row.as_ref().is_some_and(|token| {
                    let phase = token.phase.load(Ordering::Acquire);
                    let returned =
                        phase == 2 || phase == 1 && token.returned.load(Ordering::Acquire);
                    returned
                        && Arc::strong_count(token) == 1
                        && token.owners.lock().unwrap().as_ref().is_none_or(|owners| {
                            owners.iter().all(|owner| owner.strong_count() == 0)
                        })
                }) {
                    *row = None;
                }
            }
        }
        fn token(&self, epoch: NonZeroU64) -> Arc<Original> {
            self.rows
                .lock()
                .unwrap()
                .iter()
                .flatten()
                .find(|token| token.epoch == epoch)
                .unwrap()
                .clone()
        }
    }
    impl Gate for Rows {
        fn reserve(&self, epoch: NonZeroU64) -> Result<Arc<dyn Reservation>> {
            let mut rows = self.rows.lock().unwrap();
            Self::reap(&mut rows);
            if rows.iter().flatten().any(|token| token.epoch == epoch) {
                return Err(Error::Busy);
            }
            let row = rows
                .iter_mut()
                .find(|row| row.is_none())
                .ok_or(Error::Busy)?;
            // Physical row is held under the original mutex BEFORE token allocation.
            let token = Arc::new(Original {
                epoch,
                owners: Mutex::new(None),
                phase: std::sync::atomic::AtomicU8::new(0),
                returned: AtomicBool::new(false),
            });
            self.token_allocations.fetch_add(1, Ordering::Relaxed);
            *row = Some(token.clone());
            Ok(token)
        }
    }
    struct Graph {
        _writer: Writer,
        renderer: Renderer,
        control: Arc<Control>,
        port: dsp::Port,
    }
    fn build(
        epoch: NonZeroU64,
        owner: &mut construction::Owner,
        allocations: &AtomicU64,
    ) -> Result<Graph> {
        // Same production construction entrypoint; the hook is immediately before
        // the first real transport/Renderer allocation, never at a late Ready check.
        allocations.fetch_add(1, Ordering::Relaxed);
        let segment = fixture::segment();
        let plan = TransportPlan::from_layout(
            48000,
            segment.spec.layout,
            segment.decision.wire.tuple().encoding(),
            480,
            480,
        )
        .unwrap();
        let (mut writer, mut renderer, control) = transport(
            &segment.decision,
            Fence {
                epoch: epoch.get(),
                device: 5,
                session: 3,
                settings: 7,
            },
            plan.slot_frames(),
            480,
        )?;
        writer.install_incremental_plan(plan)?;
        renderer.enable_incremental(plan)?;
        let port = renderer.reserve_dsp(segment.decision.processing_precision)?;
        owner.bind(port.resource_progress_owners())?;
        Ok(Graph {
            _writer: writer,
            renderer,
            control,
            port,
        })
    }
    fn return_original(mut graph: Graph, token: &Original) {
        graph.control.request(token.epoch.get() + 1).unwrap();
        graph
            .renderer
            .quiesce(&mut Driver {
                rate: 48000,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(graph.control.acknowledged(), token.epoch.get() + 1);
        token.returned.store(true, Ordering::Release);
        drop(graph);
    }
    let rows = Arc::new(Rows::default());
    let gate: Arc<dyn Gate> = rows.clone();
    let allocations = AtomicU64::new(0);
    let epoch = |n| NonZeroU64::new(n).unwrap();
    let (first, mut first_owner) = construction::construct(Some(&gate), epoch(11), |owner| {
        build(epoch(11), owner, &allocations)
    })
    .unwrap();
    let first_progress = first.port.resource_progress_owners().map(Arc::clone);
    let first_token = rows.token(epoch(11));
    first_owner.publish_ready();
    let (second, mut second_owner) = construction::construct(Some(&gate), epoch(12), |owner| {
        build(epoch(12), owner, &allocations)
    })
    .unwrap();
    second_owner.publish_ready();
    let refuse = || {
        construction::construct(Some(&gate), epoch(13), |owner| {
            build(epoch(13), owner, &allocations)
        })
    };
    assert!(matches!(refuse(), Err(Error::Busy)));
    assert_eq!(allocations.load(Ordering::Relaxed), 2);
    assert_eq!(rows.token_allocations.load(Ordering::Relaxed), 2);
    first_token.construction_finished(epoch(99), Outcome::Abandoned);
    for progress in &first_progress {
        progress.unsubscribe();
    }
    assert!(matches!(refuse(), Err(Error::Busy)));
    return_original(first, &first_token);
    assert!(
        matches!(refuse(), Err(Error::Busy)),
        "retained original progress children still own the row"
    );
    drop(first_progress);
    assert!(
        matches!(refuse(), Err(Error::Busy)),
        "external original token is still retained"
    );
    drop(first_token);
    let mut escaped = None;
    let failure: Result<(Graph, construction::Owner)> =
        construction::construct(Some(&gate), epoch(13), |owner| {
            let graph = build(epoch(13), owner, &allocations)?;
            escaped = Some(graph.port.resource_progress_owners().map(Arc::clone));
            // An actual disconnected pre-Ready send: no positive output-retirement or
            // Ready acknowledgement may be substituted for this abandoned constructor.
            let (send, receive) = std::sync::mpsc::sync_channel::<()>(1);
            drop(receive);
            assert!(send.send(()).is_err());
            Err(Error::DeviceChanged)
        });
    assert!(matches!(failure, Err(Error::DeviceChanged)));
    assert_eq!(allocations.load(Ordering::Relaxed), 3);
    let abandoned = rows.token(epoch(13));
    assert_eq!(abandoned.phase.load(Ordering::Acquire), 2);
    assert!(!abandoned.returned.load(Ordering::Acquire));
    assert!(matches!(
        construction::construct(Some(&gate), epoch(14), |owner| build(
            epoch(14),
            owner,
            &allocations
        )),
        Err(Error::Busy)
    ));
    drop(escaped);
    assert!(matches!(
        construction::construct(Some(&gate), epoch(14), |owner| build(
            epoch(14),
            owner,
            &allocations
        )),
        Err(Error::Busy)
    ));
    drop(abandoned);
    let (last, mut last_owner) = construction::construct(Some(&gate), epoch(14), |owner| {
        build(epoch(14), owner, &allocations)
    })
    .unwrap();
    last_owner.publish_ready();
    assert_eq!(allocations.load(Ordering::Relaxed), 4);
    let second_token = rows.token(epoch(12));
    return_original(second, &second_token);
    drop(second_token);
    let last_token = rows.token(epoch(14));
    return_original(last, &last_token);
    drop(last_token);
    let mut final_rows = rows.rows.lock().unwrap();
    Rows::reap(&mut final_rows);
    assert!(final_rows.iter().all(Option::is_none));
}

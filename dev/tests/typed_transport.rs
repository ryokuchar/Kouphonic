use kouphonic::{
    pcm,
    playback::{output_policy as policy, typed_transport as t},
    processing,
};
use std::{
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use t::worker::{Clock, Progress, Provider, Read, Segment, Source, Worker};
#[path = "typed_transport_callback.rs"]
mod callback;
#[path = "support/audio_publication.rs"]
mod audio_publication;
#[path = "support/transport_buffer_reuse.rs"]
mod transport_buffer_reuse;
#[path = "support/seek_worker.rs"]
mod seek_worker;

struct Time(Cell<Duration>);
impl Time {
    fn new() -> Self {
        Self(Cell::new(Duration::ZERO))
    }
}
impl Clock for Time {
    fn now(&self) -> Duration {
        self.0.get()
    }
}
#[derive(Default)]
struct Fake {
    ticks: u64,
    bytes: Vec<u8>,
    writes: usize,
    stops: usize,
    fail: bool,
    freq: u64,
    halt_fail: bool,
    clock_fault: Option<t::Error>,
}
impl t::Device for Fake {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        if let Some(e) = self.clock_fault {
            return Err(e);
        }
        Ok((self.ticks, if self.freq == 0 { 48000 } else { self.freq }))
    }
    fn write(&mut self, _: usize, bytes: &[u8]) -> t::Result<()> {
        if self.fail {
            return Err(t::Error::WriteFailed);
        }
        self.bytes.extend_from_slice(bytes);
        self.writes += 1;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.stops += 1;
        if self.halt_fail {
            Err(t::Error::Cleanup {
                primary: None,
                stop: Some(-1),
                reset: Some(-2),
            })
        } else {
            Ok(())
        }
    }
}
enum Samples {
    F32(Vec<f32>),
    F64(Vec<f64>),
    I32(Vec<i32>),
}
struct Synth {
    s: Segment,
    data: Samples,
    pos: u64,
    log: Arc<Mutex<Vec<String>>>,
    retired: bool,
    error: Option<t::SourceFault>,
    chunk: usize,
}
fn value(id: u128, frame: u64, ch: usize) -> f64 {
    ((id as u64 * 17 + frame * 3 + ch as u64 * 5) % 400 + 1) as f64 / 1024.0
}
impl Source for Synth {
    fn decode_generation(&self) -> u64 {
        self.s.decode_generation
    }
    fn read(&mut self, id: pcm::Identity) -> Result<Read<'_>, t::SourceFault> {
        if id != self.s.identity {
            return Err(t::SourceFault::SourceChanged);
        }
        if let Some(e) = self.error {
            return Err(e);
        }
        let total = self.s.spec.exact_presentation_total.unwrap();
        if self.pos == total {
            return Ok(Read::VerifiedEnd { source_end: total });
        }
        let frames = (total - self.pos).min(self.chunk as u64) as usize;
        let start = self.pos;
        self.pos += frames as u64;
        let ch = self.s.spec.layout.channels();
        let range = start as usize * ch..self.pos as usize * ch;
        let samples = match &self.data {
            Samples::F32(x) => processing::NativeSamples::F32(pcm::Samples::Interleaved(&x[range])),
            Samples::F64(x) => processing::NativeSamples::F64(pcm::Samples::Interleaved(&x[range])),
            Samples::I32(x) => processing::NativeSamples::I32(pcm::Samples::Interleaved(&x[range])),
        };
        Ok(Read::Chunk(processing::Input {
            samples,
            frames,
            source_start: start,
            spec: self.s.spec,
            identity: id,
        }))
    }
    fn seek(
        &mut self,
        expected: t::worker::SourceFence,
        anchor: u64,
    ) -> Result<(), t::SourceFault> {
        assert_eq!(expected.identity, self.s.identity);
        assert_eq!(expected.decode_generation, self.s.decode_generation);
        self.pos = anchor;
        Ok(())
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        self.retired = true;
        self.log
            .lock()
            .unwrap()
            .push(format!("retire{}", self.s.identity.segment));
        Ok(())
    }
}
impl Drop for Synth {
    fn drop(&mut self) {
        self.log
            .lock()
            .unwrap()
            .push(format!("drop{}", self.s.identity.segment));
    }
}
struct Factory {
    log: Arc<Mutex<Vec<String>>>,
    error: Option<t::SourceFault>,
    stale: Arc<AtomicBool>,
}
struct Pin {
    id: u64,
    log: Arc<Mutex<Vec<String>>>,
    stale: Arc<AtomicBool>,
}
impl t::worker::Lease for Pin {
    fn validate(&mut self) -> Result<(), t::SourceFault> {
        if self.stale.load(Ordering::Acquire) {
            Err(t::SourceFault::SourceChanged)
        } else {
            Ok(())
        }
    }
}
impl Drop for Pin {
    fn drop(&mut self) {
        self.log.lock().unwrap().push(format!("unpin{}", self.id));
    }
}
impl Provider for Factory {
    fn validate(&mut self, _: &Segment) -> Result<(), t::SourceFault> {
        if self.stale.load(Ordering::Acquire) {
            Err(t::SourceFault::SourceChanged)
        } else {
            Ok(())
        }
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(Pin {
            id: s.identity.segment,
            log: self.log.clone(),
            stale: self.stale.clone(),
        }))
    }
    fn open(
        &mut self,
        s: &Segment,
        _cancel: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        self.log
            .lock()
            .unwrap()
            .push(format!("open{}", s.identity.segment));
        let n = s.spec.exact_presentation_total.unwrap() as usize * s.spec.layout.channels();
        let vals: Vec<f64> = (0..n)
            .map(|i| {
                value(
                    s.identity.source,
                    (i / s.spec.layout.channels()) as u64,
                    i % s.spec.layout.channels(),
                )
            })
            .collect();
        let data = match s.spec.native {
            pcm::NativeSample::F32 => Samples::F32(vals.iter().map(|x| *x as f32).collect()),
            pcm::NativeSample::F64 => Samples::F64(vals),
            pcm::NativeSample::Integer(spec) => Samples::I32(
                vals.iter()
                    .enumerate()
                    .map(|(i, x)| {
                        (*x * 2147483648.0) as i32
                            + if spec.valid_bits() == 32 {
                                ((i / s.spec.layout.channels()) % 11) as i32
                            } else {
                                0
                            }
                    })
                    .collect(),
            ),
        };
        Ok(Box::new(Synth {
            s: s.clone(),
            data,
            pos: 0,
            log: self.log.clone(),
            retired: false,
            error: self.error,
            chunk: 512,
        }))
    }
}
fn segment(
    id: u64,
    frames: u64,
    native: pcm::NativeSample,
    rate: u32,
    output: policy::Tuple,
) -> Segment {
    let layout = pcm::Layout::from_mask(3).unwrap();
    let spec = pcm::StreamSpec {
        rate,
        layout,
        native,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(frames),
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: pcm::Rational::new(1, rate as u64).unwrap(),
        revision: 1,
    };
    let identity = pcm::Identity {
        source: id as u128,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 7,
        segment: id,
        handoff_ticket: if id == 1 { 0 } else { id },
        ..Default::default()
    };
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "fake".into(),
            generation: 1,
        },
        policy::Source {
            rate,
            layout,
            native,
        },
        policy::Preferences::default(),
        output.wire(),
    )
    .unwrap();
    Segment {
        spec,
        identity,
        decision,
        membership_revision: 3,
        query_revision: 4,
        lossless_integer: true,
        decode_generation: 1,
    }
}
fn tuple(encoding: pcm::Encoding) -> policy::Tuple {
    policy::Tuple::new(48000, 3, encoding, policy::HeaderForm::Extensible).unwrap()
}
type Setup = (
    Worker<Factory>,
    t::Renderer,
    Arc<t::Control>,
    Time,
    Arc<Mutex<Vec<String>>>,
    Arc<AtomicBool>,
);
fn setup(a: &Segment, buffer: usize) -> Setup {
    setup_period(a, buffer, buffer)
}
fn setup_period(a: &Segment, buffer: usize, period: usize) -> Setup {
    let fence = t::Fence {
        epoch: 1,
        device: 1,
        session: 1,
        settings: 7,
    };
    let (writer, render, control) = t::transport(&a.decision, fence, 128, buffer).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let stale = Arc::new(AtomicBool::new(false));
    let mut worker = Worker::new(
        Factory {
            log: log.clone(),
            error: None,
            stale: stale.clone(),
        },
        writer,
    );
    worker.set_period_guard(period).unwrap();
    worker.start(a.clone(), None).unwrap();
    (worker, render, control, Time::new(), log, stale)
}
fn fill<P: Provider>(w: &mut Worker<P>, clock: &Time) -> Vec<Progress> {
    let mut all = Vec::new();
    for _ in 0..100 {
        let p = w.pump(clock).unwrap();
        all.push(p);
        if p == Progress::Idle {
            break;
        }
    }
    all
}
fn unity() -> pcm::Gain<f64> {
    pcm::Gain::new(1.0, false).unwrap()
}

#[test]
fn two_track_markers_cross_one_native_buffer_without_reopen_or_padding() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, log, _) = setup(&a, 192);
    w.next(b.clone()).unwrap();
    let p = fill(&mut w, &time);
    assert!(p.contains(&Progress::ProducedEnd(a.identity)));
    assert!(p.contains(&Progress::CommittedNext(b.identity)));
    let mut d = Fake::default();
    for _ in 0..4 {
        assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 192);
        d.ticks += 192;
        fill(&mut w, &time);
        r.poll(&mut d).unwrap();
    }
    assert_eq!(r.timeline().cursor().identity, Some(b.identity));
    assert_eq!(r.timeline().cursor().source_frame, 191);
    assert_eq!(r.service(&mut d, 156, unity()).unwrap(), 156);
    d.ticks += 156;
    r.poll(&mut d).unwrap();
    fill(&mut w, &time);
    r.poll(&mut d).unwrap();
    let expected: Vec<f32> = [(1, 577), (2, 347)]
        .into_iter()
        .flat_map(|(id, n)| (0..n).flat_map(move |f| (0..2).map(move |ch| value(id, f, ch) as f32)))
        .collect();
    let actual: Vec<f32> = d
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(r.underruns, 0);
    assert_eq!(d.stops, 0);
    assert!(r.timeline().cursor().ended);
    let l = log.lock().unwrap();
    assert!(
        l.iter().position(|s| s == "drop1").unwrap() < l.iter().position(|s| s == "open2").unwrap()
    );
}
#[test]
fn queued_integer_gain_and_mute_are_late_and_exact() {
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let a = segment(1, 256, native, 48000, tuple(pcm::Encoding::Pcm32));
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, pcm::Gain::new(0.5, false).unwrap())
        .unwrap();
    let first = i32::from_le_bytes(d.bytes[..4].try_into().unwrap());
    assert_eq!(first, (value(1, 0, 0) * 1073741824.0) as i32);
    r.service(&mut d, 128, pcm::Gain::new(1.0, true).unwrap())
        .unwrap();
    assert!(d.bytes[128 * 8..].iter().all(|x| *x == 0));
}
#[test]
fn pause_cursor_uses_consumed_clock_and_cancellation_has_no_stale_write() {
    let a = segment(
        1,
        900,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, c, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    d.ticks = 53;
    c.request(2).unwrap();
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::Canceled));
    let pos = r.quiesce(&mut d).unwrap();
    assert_eq!(pos.source_frame, 53);
    assert_eq!(c.acknowledged(), 2);
    assert_eq!(d.writes, 1);
    w.retire().unwrap();
}
#[test]
fn write_failure_is_sticky_and_does_not_commit_clock_spans() {
    let a = segment(
        1,
        400,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake {
        fail: true,
        ..Default::default()
    };
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::WriteFailed));
    assert_eq!(r.timeline().submitted(), 0);
    d.fail = false;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::WriteFailed));
    assert_eq!(d.writes, 0);
}
#[test]
fn incompatible_tuple_reports_interruption_and_never_opens_b() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, time, log, _) = setup(&a, 192);
    let b = segment(
        2,
        300,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Pcm16),
    );
    w.next(b).unwrap();
    assert!(fill(&mut w, &time).contains(&Progress::Interrupted(t::Error::IncompatibleTuple)));
    assert!(!log.lock().unwrap().contains(&"open2".into()));
}
#[test]
fn readiness_timeout_includes_old_source_retirement_and_cancels_successor() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, time, log, _) = setup(&a, 192);
    w.next(segment(
        2,
        400,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    ))
    .unwrap();
    loop {
        if matches!(w.pump(&time).unwrap(), Progress::ProducedEnd(_)) {
            break;
        }
    }
    time.0.set(Duration::from_millis(251));
    assert_eq!(
        w.pump(&time).unwrap(),
        Progress::Interrupted(t::Error::HandoffNotReady)
    );
    assert!(!log.lock().unwrap().contains(&"open2".into()));
}
#[test]
fn actual_period_guard_limits_readiness_independently_of_native_buffer() {
    for (period, ready) in [(48, true), (192, false)] {
        let a = segment(
            1,
            577,
            pcm::NativeSample::F32,
            48000,
            tuple(pcm::Encoding::Float32),
        );
        let b = segment(
            2,
            400,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float32),
        );
        let (mut worker, _, _, clock, log, _) = setup_period(&a, 192, period);
        worker.next(b.clone()).unwrap();
        while !matches!(worker.pump(&clock).unwrap(), Progress::ProducedEnd(_)) {}
        // A has 577 unconsumed frames. A 48-frame period leaves 11.02 ms;
        // confusing the 192-frame buffer with that period leaves only 8.02 ms.
        clock.0.set(Duration::from_millis(9));
        let progress = fill(&mut worker, &clock);
        assert_eq!(
            progress.contains(&Progress::CommittedNext(b.identity)),
            ready
        );
        assert_eq!(
            progress.contains(&Progress::Interrupted(t::Error::HandoffNotReady)),
            !ready
        );
        assert_eq!(log.lock().unwrap().contains(&"open2".into()), ready);
    }
}
#[test]
fn two_slot_capacity_is_a_reported_interruption() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, time, _, _) = setup(&a, 300);
    w.next(segment(
        2,
        900,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    ))
    .unwrap();
    assert!(fill(&mut w, &time).contains(&Progress::Interrupted(t::Error::HandoffCapacity)));
}
#[test]
fn changed_source_fails_without_backend_fallback_or_b_commit() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, time, log, stale) = setup(&a, 192);
    w.next(segment(
        2,
        400,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    ))
    .unwrap();
    loop {
        if matches!(w.pump(&time).unwrap(), Progress::ProducedEnd(_)) {
            break;
        }
    }
    stale.store(true, Ordering::Release);
    assert_eq!(
        w.pump(&time),
        Err(t::Error::Source(t::SourceFault::SourceChanged))
    );
    assert!(!log.lock().unwrap().contains(&"open2".into()));
}
#[test]
fn captured_settings_and_ticket_are_strict() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, _, _, _) = setup(&a, 192);
    let mut b = segment(
        2,
        400,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    b.identity.settings_revision = 8;
    assert_eq!(w.next(b.clone()), Err(t::Error::Stale));
    b.identity.settings_revision = 7;
    w.next(b.clone()).unwrap();
    assert_eq!(w.next(b), Err(t::Error::Stale));
}
#[test]
fn aggregate_prepared_bytes_and_time_reject_oversize_before_allocation() {
    let a = segment(
        1,
        1,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let fence = t::Fence {
        epoch: 1,
        device: 1,
        session: 1,
        settings: 7,
    };
    assert!(t::transport(&a.decision, fence, 2000, 128).is_err());
    let (w, _, _) = t::transport(&a.decision, fence, 128, 128).unwrap();
    assert_eq!(w.limits.prepared_frame_capacity, 2176);
    assert!(w.limits.prepared_bytes <= pcm::POOL_BYTES);
}

thread_local! {
    static WATCH: Cell<bool> = const { Cell::new(false) };
    static EVENTS: Cell<usize> = const { Cell::new(0) };
    static PCM_REQUEST_BYTES: Cell<usize> = const { Cell::new(0) };
    static PCM_REQUESTS: Cell<usize> = const { Cell::new(0) };
    static FAIL_REQUEST_BYTES: Cell<usize> = const { Cell::new(0) };
}
struct Allocator;
fn allocation_event(bytes: usize) {
    seek_worker::allocation_event(bytes);
    let _ = PCM_REQUEST_BYTES.try_with(|size| {
        if size.get() != 0 && size.get() == bytes {
            let _ = PCM_REQUESTS.try_with(|count| count.set(count.get() + 1));
        }
    });
}
fn event() {
    let _ = WATCH.try_with(|w| {
        if w.get() {
            let _ = EVENTS.try_with(|n| n.set(n.get() + 1));
        }
    });
}
unsafe impl std::alloc::GlobalAlloc for Allocator {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        event();
        allocation_event(l.size());
        let fail = FAIL_REQUEST_BYTES.try_with(|size| {
            if size.get() != 0 && size.get() == l.size() {
                size.set(0);
                true
            } else { false }
        }).unwrap_or(false);
        if fail { return std::ptr::null_mut(); }
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        event();
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, n: usize) -> *mut u8 {
        event();
        allocation_event(n);
        unsafe { std::alloc::System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
#[test]
fn unused_transport_slots_retain_no_speculative_pcm_payload() {
    for mask in [3, pcm::KNOWN_SPEAKER_MASK] {
        let output = policy::Tuple::new(
            48000, mask, pcm::Encoding::Float32, policy::HeaderForm::Extensible,
        ).unwrap();
        let a = segment(1, 1, pcm::NativeSample::F32, 48000, output);
        let fence = t::Fence { epoch: 1, device: 1, session: 1, settings: 7 };
        let slot_bytes = 240 * output.layout().channels() * 8;
        PCM_REQUESTS.set(0);
        PCM_REQUEST_BYTES.set(slot_bytes);
        let result = t::transport(&a.decision, fence, 240, 2880);
        PCM_REQUEST_BYTES.set(0);
        let requests = PCM_REQUESTS.get();
        let (writer, renderer, control) = result.unwrap();
        assert_eq!(requests, 0, "Unused slots must not allocate a guessed F64 bank");
        assert_eq!(writer.queued_slots(), 0);
        assert_eq!(writer.limits.prepared_bytes, 17 * slot_bytes,
            "Worst-case capacity reservation must remain unchanged");
        drop(writer);
        drop(renderer);
        assert_eq!(Arc::strong_count(&control), 1);
        println!("UNUSED_PCM mask={mask} speculative_allocations={requests} avoided_payload_bytes={}", 8 * slot_bytes);
    }
}

#[test]
fn short_sources_materialize_one_slot_in_the_selected_precision() {
    let integer = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    for (native, encoding, width) in [
        (pcm::NativeSample::F32, pcm::Encoding::Float32, 4),
        (pcm::NativeSample::F64, pcm::Encoding::Float64, 8),
        (integer, pcm::Encoding::Pcm32, 4),
    ] {
        let a = segment(1, 17, native, 48000, tuple(encoding));
        let (mut worker, mut renderer, control, time, _, _) = setup(&a, 128);
        PCM_REQUESTS.set(0);
        PCM_REQUEST_BYTES.set(128 * 2 * width);
        let mut ended = false;
        for _ in 0..16 {
            if matches!(worker.pump(&time).unwrap(), Progress::ProducedEnd(_)) {
                ended = true;
                break;
            }
        }
        PCM_REQUEST_BYTES.set(0);
        assert!(ended);
        assert_eq!(PCM_REQUESTS.get(), 1, "Only the populated movable slot needs storage");
        assert_eq!(worker.writer().queued_slots(), 1);
        let mut device = Fake { bytes: Vec::with_capacity(17 * 2 * width), ..Default::default() };
        EVENTS.set(0);
        WATCH.set(true);
        let submitted = renderer.service(&mut device, 17, unity());
        WATCH.set(false);
        assert_eq!(submitted, Ok(17));
        assert_eq!(EVENTS.get(), 0, "Render must neither allocate nor free payloads");
        let expected: Vec<u8> = (0..17).flat_map(|f| (0..2).flat_map(move |ch| {
            let sample = value(1, f, ch);
            match encoding {
                pcm::Encoding::Float32 => (sample as f32).to_le_bytes().to_vec(),
                pcm::Encoding::Float64 => sample.to_le_bytes().to_vec(),
                pcm::Encoding::Pcm32 => ((sample * 2147483648.0) as i32 + (f % 11) as i32).to_le_bytes().to_vec(),
                _ => unreachable!(),
            }
        })).collect();
        assert_eq!(device.bytes, expected);
        control.request(2).unwrap();
        renderer.quiesce(&mut device).unwrap();
        worker.retire().unwrap();
    }
}

#[test]
fn first_slot_allocation_failure_is_sticky_and_retires_original_source() {
    let a = segment(1, 700, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (mut worker, mut renderer, control, time, log, _) = setup(&a, 128);
    // Source, Pipeline and publication pool already exist. Fail only the first
    // movable-slot payload, which is now allocated by the decoder publisher.
    FAIL_REQUEST_BYTES.set(128 * 2 * 8);
    let failure = (0..16).find_map(|_| worker.pump(&time).err());
    let injection_consumed = FAIL_REQUEST_BYTES.replace(0) == 0;
    assert!(injection_consumed, "First publication must attempt its own payload allocation");
    let error = t::Error::Pcm(pcm::Error::Allocation);
    assert_eq!(failure, Some(error));
    assert_eq!(worker.pump(&time), Err(error), "Failed publication cannot replay");
    assert_eq!(worker.writer().queued_slots(), 0);
    assert_eq!(renderer.submissions().content, 0);
    assert_eq!(worker.retire(), Err(t::Error::Busy), "Source waits for actual output ACK");
    control.request(2).unwrap();
    let mut device = Fake::default();
    renderer.quiesce(&mut device).unwrap();
    worker.retire().unwrap();
    assert!(device.bytes.is_empty());
    assert!(log.lock().unwrap().contains(&"drop1".into()));
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
}

#[test]
fn render_and_stale_retirement_allocate_and_free_nothing() {
    let a = segment(
        1,
        700,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, c, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake {
        bytes: Vec::with_capacity(16384),
        ..Default::default()
    };
    EVENTS.set(0);
    WATCH.set(true);
    let result = r.service(&mut d, 128, unity());
    d.ticks = 31;
    let fence = c.request(2);
    let stopped = r.quiesce(&mut d);
    WATCH.set(false);
    assert_eq!(EVENTS.get(), 0);
    assert!(result.is_ok());
    assert!(fence.is_ok());
    assert_eq!(stopped.unwrap().source_frame, 31);
}
#[test]
fn native_back_51_expansion_uses_mask_order_and_positive_zeros() {
    let output = policy::Tuple::new(
        48000,
        63,
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let a = segment(1, 128, pcm::NativeSample::F64, 48000, output);
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    assert_eq!(r.service(&mut d, 128, unity()).unwrap(), 128);
    let samples: Vec<u64> = d
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| u64::from_le_bytes(*b))
        .collect();
    for (f, frame) in samples.as_chunks::<6>().0.iter().enumerate() {
        assert_eq!(frame[0], value(1, f as u64, 0).to_bits());
        assert_eq!(frame[1], value(1, f as u64, 1).to_bits());
        assert_eq!(&frame[2..], &[0; 4]);
    }
}
#[test]
fn repeated_seek_sessions_preserve_origin_and_do_not_accumulate_owners() {
    for generation in 2..34 {
        let mut a = segment(
            1,
            900,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float64),
        );
        a.identity.output_epoch = generation;
        let fence = t::Fence {
            epoch: generation,
            device: 1,
            session: 1,
            settings: 7,
        };
        let (writer, mut render, control) = t::transport(&a.decision, fence, 128, 128).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut worker = Worker::new(
            Factory {
                log: log.clone(),
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            writer,
        );
        worker.start(a.clone(), Some(211)).unwrap();
        let time = Time::new();
        fill(&mut worker, &time);
        let mut device = Fake::default();
        render.service(&mut device, 128, unity()).unwrap();
        device.ticks = 43;
        control.request(generation + 1).unwrap();
        assert_eq!(render.quiesce(&mut device).unwrap().source_frame, 254);
        worker.retire().unwrap();
        let first = f64::from_le_bytes(device.bytes[..8].try_into().unwrap());
        assert_eq!(first, value(1, 211, 0));
        assert_eq!(
            log.lock()
                .unwrap()
                .iter()
                .filter(|s| s.starts_with("open"))
                .count(),
            1
        );
        assert_eq!(
            log.lock()
                .unwrap()
                .iter()
                .filter(|s| s.starts_with("drop"))
                .count(),
            1
        );
    }
}
#[test]
fn device_clock_regression_and_changed_frequency_are_errors() {
    let a = segment(
        1,
        400,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    d.ticks = 30;
    r.poll(&mut d).unwrap();
    d.ticks = 29;
    assert_eq!(r.poll(&mut d), Err(t::Error::Clock));
    d.ticks = 40;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::Clock));
}
#[test]
fn trim_unknown_is_explicit_and_does_not_trim_amplitude() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, _, _, _) = setup(&a, 192);
    let mut b = segment(
        2,
        99,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    b.spec.trim = pcm::TrimStatus::Unavailable;
    w.next(b).unwrap();
    assert!(w.trim_unknown());
}
#[test]
fn boundary_qualification_covers_both_trim_and_exact_extent() {
    for case in 0..5 {
        let mut a = segment(
            1,
            577,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float64),
        );
        let mut b = segment(
            2,
            347,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float64),
        );
        match case {
            1 => a.spec.trim = pcm::TrimStatus::Unavailable,
            2 => b.spec.trim = pcm::TrimStatus::Unavailable,
            3 => a.spec.exact_presentation_total = None,
            4 => b.spec.exact_presentation_total = None,
            _ => (),
        }
        // The provider has an independent bounded fixture extent. Unknown
        // Facts are never replaced by a fabricated exact total.
        let (writer, _, _) = t::transport(
            &a.decision,
            t::Fence {
                epoch: 1,
                device: 1,
                session: 1,
                settings: 7,
            },
            128,
            192,
        )
        .unwrap();
        let mut worker = Worker::new(BoundarySilenceFactory, writer);
        worker.start(a, None).unwrap();
        worker.next(b).unwrap();
        assert_eq!(worker.trim_unknown(), case != 0);
    }
}
struct BoundarySilenceFactory;
impl Provider for BoundarySilenceFactory {
    fn validate(&mut self, _: &Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(Pin {
            id: 0,
            log: Arc::new(Mutex::new(Vec::new())),
            stale: Arc::new(AtomicBool::new(false)),
        }))
    }
    fn open(&mut self, s: &Segment, _: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        let frames = s.spec.exact_presentation_total.unwrap_or(577);
        let data = (0..frames)
            .flat_map(|frame| {
                (0..2).map(move |_| {
                    if frame < 17 || frame >= frames - 19 {
                        0.0
                    } else {
                        0.25
                    }
                })
            })
            .collect();
        Ok(Box::new(Synth {
            s: s.clone(),
            data: Samples::F64(data),
            pos: 0,
            log: Arc::new(Mutex::new(Vec::new())),
            retired: false,
            error: None,
            chunk: 512,
        }))
    }
}
#[test]
fn boundary_unknown_trim_preserves_intentional_leading_and_trailing_silence() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let mut b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    b.spec.trim = pcm::TrimStatus::Unavailable;
    let (writer, mut render, _) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        192,
    )
    .unwrap();
    let mut worker = Worker::new(BoundarySilenceFactory, writer);
    worker.start(a, None).unwrap();
    worker.next(b).unwrap();
    assert!(worker.trim_unknown());
    let clock = Time::new();
    fill(&mut worker, &clock);
    let mut device = Fake::default();
    for frames in [192, 192, 192, 192, 156] {
        assert_eq!(
            render.service(&mut device, frames, unity()).unwrap(),
            frames
        );
        device.ticks += frames as u64;
        render.poll(&mut device).unwrap();
        fill(&mut worker, &clock);
    }
    render.poll(&mut device).unwrap();
    let expected: Vec<f64> = [577, 347]
        .into_iter()
        .flat_map(|total| {
            (0..total).flat_map(move |frame| {
                [if frame < 17 || frame >= total - 19 {
                    0.0
                } else {
                    0.25
                }; 2]
            })
        })
        .collect();
    let actual: Vec<f64> = device
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|bytes| f64::from_le_bytes(*bytes))
        .collect();
    assert_eq!(actual, expected);
    assert!(render.timeline().cursor().ended);
    assert_eq!(render.underruns, 0);
}
#[test]
fn short_successor_is_committed_only_after_verified_eof() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, log, _) = setup(&a, 192);
    let b = segment(
        2,
        37,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    w.next(b.clone()).unwrap();
    let p = fill(&mut w, &time);
    assert!(p.contains(&Progress::CommittedNext(b.identity)));
    assert!(log.lock().unwrap().contains(&"retire2".into()));
    let mut d = Fake::default();
    for _ in 0..3 {
        assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 192);
        d.ticks += 192;
        r.poll(&mut d).unwrap();
    }
    assert_eq!(r.service(&mut d, 38, unity()).unwrap(), 38);
    d.ticks += 38;
    r.poll(&mut d).unwrap();
    assert_eq!(r.underruns, 0);
    assert_eq!(d.bytes.len(), (577 + 37) * 8);
}
#[test]
fn finite_three_track_chain_waits_for_old_consumption_before_third_open() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, log, _) = setup(&a, 192);
    let b = segment(
        2,
        577,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    w.next(b.clone()).unwrap();
    loop {
        if matches!(w.pump(&time).unwrap(), Progress::CommittedNext(_)) {
            break;
        }
    }
    let c = segment(
        3,
        347,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    assert_eq!(w.next(c.clone()), Err(t::Error::Busy));
    let mut d = Fake::default();
    for i in 0..6 {
        fill(&mut w, &time);
        assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 192);
        d.ticks += 192;
        r.poll(&mut d).unwrap();
        if i == 3 {
            w.next(c.clone()).unwrap();
        }
    }
    fill(&mut w, &time);
    assert!(log.lock().unwrap().contains(&"open3".into()));
    assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 192);
    d.ticks += 192;
    r.poll(&mut d).unwrap();
    fill(&mut w, &time);
    assert_eq!(r.service(&mut d, 157, unity()).unwrap(), 157);
    let actual: Vec<f32> = d
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let expected: Vec<f32> = [(1, 577), (2, 577), (3, 347)]
        .into_iter()
        .flat_map(|(id, n)| (0..n).flat_map(move |f| (0..2).map(move |ch| value(id, f, ch) as f32)))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(r.underruns, 0);
}
#[test]
fn stale_membership_at_commit_preserves_primary_source_error() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, _, _, time, _, stale) = setup(&a, 192);
    w.next(segment(
        2,
        347,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    ))
    .unwrap();
    loop {
        if matches!(w.pump(&time).unwrap(), Progress::ProducedEnd(_)) {
            break;
        }
    }
    w.pump(&time).unwrap();
    w.pump(&time).unwrap();
    w.pump(&time).unwrap();
    stale.store(true, Ordering::Release);
    assert_eq!(
        w.pump(&time),
        Err(t::Error::Source(t::SourceFault::SourceChanged))
    );
    assert_eq!(
        w.pump(&time),
        Err(t::Error::Source(t::SourceFault::SourceChanged))
    );
}

#[test]
fn lease_outlives_decoder_and_is_retired_only_after_consumption_on_worker() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, log, _) = setup(&a, 192);
    w.next(segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float32),
    ))
    .unwrap();
    fill(&mut w, &time);
    {
        let l = log.lock().unwrap();
        assert!(l.contains(&"drop1".into()));
        assert!(!l.contains(&"unpin1".into()));
    }
    let mut d = Fake::default();
    for _ in 0..3 {
        r.service(&mut d, 192, unity()).unwrap();
        d.ticks += 192;
        r.poll(&mut d).unwrap();
        fill(&mut w, &time);
    }
    assert!(!log.lock().unwrap().contains(&"unpin1".into()));
    r.service(&mut d, 192, unity()).unwrap();
    d.ticks += 2;
    r.poll(&mut d).unwrap();
    assert!(!log.lock().unwrap().contains(&"unpin1".into()));
    fill(&mut w, &time);
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
    assert!(!log.lock().unwrap().contains(&"unpin2".into()));
}
#[test]
fn terminal_padding_is_physical_time_only_and_not_a_boundary_underrun() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 192);
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    w.next(b.clone()).unwrap();
    fill(&mut w, &time);
    let mut d = Fake::default();
    for _ in 0..4 {
        r.service(&mut d, 192, unity()).unwrap();
        d.ticks += 192;
        r.poll(&mut d).unwrap();
        fill(&mut w, &time);
    }
    assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 156);
    assert!(d.bytes[924 * 8..].iter().all(|b| *b == 0));
    d.ticks += 192;
    let cursor = r.poll(&mut d).unwrap();
    assert_eq!(cursor.source_frame, 347);
    assert!(cursor.ended);
    assert_eq!(r.underruns, 0);
    assert_eq!(r.boundary().unwrap().interruption, None);
    assert_eq!(r.boundary().unwrap().to, b.identity);
    assert_eq!(r.timeline().consumed(), 960);
    assert_eq!(cursor.physical_frame, 924);
}
#[test]
fn cleanup_failure_withholds_stop_ack_and_keeps_source_and_lease_owned() {
    let a = segment(
        1,
        900,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, c, time, log, _) = setup(&a, 128);
    w.pump(&time).unwrap();
    c.request(2).unwrap();
    let mut d = Fake {
        halt_fail: true,
        ..Default::default()
    };
    assert!(r.quiesce(&mut d).is_err());
    assert_eq!(c.acknowledged(), 0);
    assert_eq!(w.retire(), Err(t::Error::Busy));
    assert!(!log.lock().unwrap().contains(&"drop1".into()));
    assert!(!log.lock().unwrap().contains(&"unpin1".into()));
    d.halt_fail = false;
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
}
#[test]
fn incompatible_successor_is_reopened_only_after_old_stop_and_retirement() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut w, mut r, c, time, log, _) = setup(&a, 192);
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Pcm16),
    );
    w.next(b).unwrap();
    fill(&mut w, &time);
    let mut candidate = w.take_restart().unwrap();
    assert!(w.take_restart().is_none());
    let mut d = Fake::default();
    assert!(!log.lock().unwrap().contains(&"open2".into()));
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
    let provider = w
        .into_provider()
        .unwrap_or_else(|_| panic!("owner did not retire"));
    drop(r);
    candidate.identity.output_epoch = 2;
    candidate.identity.handoff_ticket = 0;
    let (writer, mut reopened, _) = t::transport(
        &candidate.decision,
        t::Fence {
            epoch: 2,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        192,
    )
    .unwrap();
    let mut successor = Worker::new(provider, writer);
    successor.start(candidate, None).unwrap();
    fill(&mut successor, &time);
    assert_eq!(reopened.service(&mut d, 192, unity()).unwrap(), 192);
    assert_eq!(d.stops, 1);
    assert_eq!(d.bytes.len(), 192 * 4);
    let l = log.lock().unwrap();
    assert!(
        l.iter().position(|s| s == "unpin1").unwrap()
            < l.iter().position(|s| s == "open2").unwrap()
    );
}
#[test]
fn truncation_is_sticky_and_never_becomes_produced_or_consumed_eof() {
    let a = segment(
        1,
        500,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (writer, mut render, c) = t::transport(
        &a.decision,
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
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut w = Worker::new(
        Factory {
            log: log.clone(),
            error: Some(t::SourceFault::Truncated),
            stale: Arc::new(AtomicBool::new(false)),
        },
        writer,
    );
    w.start(a, None).unwrap();
    assert_eq!(
        w.pump(&Time::new()),
        Err(t::Error::Source(t::SourceFault::Truncated))
    );
    assert_eq!(
        w.pump(&Time::new()),
        Err(t::Error::Source(t::SourceFault::Truncated))
    );
    assert_eq!(render.timeline().submitted(), 0);
    assert!(!render.timeline().cursor().ended);
    c.request(2).unwrap();
    render.quiesce(&mut Fake::default()).unwrap();
    w.retire().unwrap();
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|s| s.starts_with("open"))
            .count(),
        1
    );
}
#[test]
fn zero_frame_track_has_no_invented_content_or_silent_skip() {
    let a = segment(
        1,
        0,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, _, time, log, _) = setup(&a, 128);
    assert!(fill(&mut w, &time).contains(&Progress::ProducedEnd(a.identity)));
    let mut d = Fake::default();
    let cursor = r.poll(&mut d).unwrap();
    assert!(cursor.ended);
    assert_eq!(cursor.source_frame, 0);
    fill(&mut w, &time);
    assert_eq!(d.writes, 0);
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
}
#[test]
fn old_control_and_queued_slots_cannot_affect_a_different_session() {
    let a = segment(
        1,
        500,
        pcm::NativeSample::F32,
        48000,
        tuple(pcm::Encoding::Float32),
    );
    let (mut old, mut old_render, old_control, time, _, _) = setup(&a, 128);
    fill(&mut old, &time);
    let (mut current, mut current_render, current_control, time, _, _) = setup(&a, 128);
    fill(&mut current, &time);
    old_control.request(2).unwrap();
    let mut d = Fake::default();
    assert_eq!(
        old_render.service(&mut d, 128, unity()),
        Err(t::Error::Canceled)
    );
    assert_eq!(d.writes, 0);
    assert_eq!(current_control.requested(), 1);
    assert_eq!(current_render.service(&mut d, 128, unity()).unwrap(), 128);
    assert_eq!(
        f32::from_le_bytes(d.bytes[..4].try_into().unwrap()),
        value(1, 0, 0) as f32
    );
    assert!(old.pump(&Time::new()).is_err());
}

// Independent transport oracle: sequence the accepted processing API without
// the transport, then concatenate phase-aligned retained views. This reuses
// reviewed DSP identity; it does not independently requalify SRC mathematics.
fn processed(s: &Segment, phase: processing::FramePhase) -> (Vec<f64>, processing::FramePhase) {
    let tuple = s.decision.wire.tuple();
    let p = s.decision.requested;
    let plan = processing::Plan::new(processing::ConversionConfig {
        source: s.spec,
        identity: s.identity,
        output_rate: tuple.rate(),
        output_layout: tuple.layout(),
        encoding: tuple.encoding(),
        precision: p.precision,
        explicit_f64_stage: p.explicit_f64_stage,
        include_lfe: p.include_lfe,
        lossless_integer_decoder: s.lossless_integer,
        ordinary_eq: false,
        phase,
        slot_frames: 128,
        native_period_frames: 192,
    })
    .unwrap();
    let mut pool = pcm::BlockPool::new(plan.pool_plan()).unwrap();
    let mut pipeline = processing::Pipeline::new(plan).unwrap();
    let mut factory = Factory {
        log: Arc::new(Mutex::new(Vec::new())),
        error: None,
        stale: Arc::new(AtomicBool::new(false)),
    };
    let (_, _, control) = t::transport(
        &s.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        192,
    )
    .unwrap();
    let mut source = factory.open(s, control.cancellation(1)).unwrap();
    let mut end = None;
    let mut out = Vec::new();
    loop {
        if pipeline.pending_frames() > 0 {
            let token = pool.checkout(pipeline.plan().representation()).unwrap();
            let meta = pipeline.publish(&mut pool, &token).unwrap().unwrap();
            let block = pool.prepared(&token, s.identity).unwrap();
            match block.samples().unwrap() {
                pcm::PreparedView::F32(p) => {
                    let mut v = vec![0.0f32; meta.frames * meta.layout.channels()];
                    p.copy_interleaved(&mut v).unwrap();
                    out.extend(v.into_iter().map(f64::from));
                }
                pcm::PreparedView::F64(p) => {
                    let mut v = vec![0.0f64; meta.frames * meta.layout.channels()];
                    p.copy_interleaved(&mut v).unwrap();
                    out.extend(v);
                }
                pcm::PreparedView::I32 { pcm: p, .. } => {
                    let mut v = vec![0i32; meta.frames * meta.layout.channels()];
                    p.copy_interleaved(&mut v).unwrap();
                    out.extend(v.into_iter().map(|x| f64::from(x) / 2147483648.0));
                }
            }
            pool.recycle(&token).unwrap();
            continue;
        }
        if let Some(n) = end {
            if let Some(a) = pipeline.completion().unwrap() {
                source.retire().unwrap();
                return (out, a.next);
            }
            pipeline.finish_after_verified_eof(s.identity, n).unwrap();
        } else {
            match source.read(s.identity).unwrap() {
                Read::Chunk(input) => pipeline.push(input).unwrap(),
                Read::VerifiedEnd { source_end } => {
                    end = Some(source_end);
                    pipeline
                        .finish_after_verified_eof(s.identity, source_end)
                        .unwrap();
                }
            }
        }
    }
}
#[test]
fn differing_rates_carry_nonzero_phase_and_match_sequenced_retained_pcm() {
    let a = segment(
        1,
        429,
        pcm::NativeSample::F32,
        44100,
        tuple(pcm::Encoding::Float64),
    );
    let b = segment(
        2,
        39,
        pcm::NativeSample::F64,
        8001,
        tuple(pcm::Encoding::Float64),
    );
    let (mut expected, phase) = processed(&a, processing::FramePhase::ZERO);
    assert_ne!(phase, processing::FramePhase::ZERO);
    let (second, after) = processed(&b, phase);
    expected.extend(second);
    // Independent small-integer count, including the carried fractional frame.
    let numerator = 429u128 * 48000 * 8001 + 39u128 * 48000 * 44100;
    let denominator = 44100u128 * 8001;
    assert_eq!(expected.len() / 2, (numerator / denominator) as usize);
    let (rem_num, rem_den) = after.parts();
    assert_eq!(rem_num * denominator, (numerator % denominator) * rem_den);
    let (mut w, mut r, _, time, _, _) = setup(&a, 192);
    w.next(b.clone()).unwrap();
    let p = fill(&mut w, &time);
    assert!(p.contains(&Progress::CommittedNext(b.identity)));
    let frames = expected.len() / 2;
    let mut d = Fake::default();
    for _ in 0..frames / 192 {
        assert_eq!(r.service(&mut d, 192, unity()).unwrap(), 192);
        d.ticks += 192;
        r.poll(&mut d).unwrap();
        fill(&mut w, &time);
    }
    if frames % 192 != 0 {
        r.service(&mut d, frames % 192, unity()).unwrap();
        d.ticks += (frames % 192) as u64;
        r.poll(&mut d).unwrap();
    }
    let actual: Vec<f64> = d
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(r.underruns, 0);
    assert_eq!(r.timeline().cursor().source_frame, 39);
    assert_eq!(r.boundary().unwrap().interruption, None);
}
#[test]
fn split_owner_threads_join_before_final_endpoint_storage_destruction() {
    let a = segment(
        1,
        700,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, mut renderer, control) = t::transport(
        &a.decision,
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
    let log = Arc::new(Mutex::new(Vec::new()));
    let worker_log = log.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let mut w = Worker::new(
            Factory {
                log: worker_log,
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            writer,
        );
        w.start(a, None).unwrap();
        fill(&mut w, &Time::new());
        ready_tx.send(()).unwrap();
        stop_rx.recv().unwrap();
        w.retire().unwrap();
        // Processing scratch/pool/token and source/lease destruction happen on
        // this original worker. Ring endpoints still return to the joined owner.
        drop(w);
    });
    let consumer = std::thread::spawn(move || {
        ready_rx.recv().unwrap();
        let mut d = Fake {
            bytes: Vec::with_capacity(16384),
            ..Default::default()
        };
        EVENTS.set(0);
        WATCH.set(true);
        let written = renderer.service(&mut d, 128, unity());
        d.ticks = 55;
        let request = control.request(2);
        let paused = renderer.quiesce(&mut d);
        WATCH.set(false);
        assert_eq!(EVENTS.get(), 0);
        assert!(written.is_ok());
        assert!(request.is_ok());
        assert_eq!(paused.unwrap().source_frame, 55);
        stop_tx.send(()).unwrap();
        renderer
    });
    let endpoint = consumer.join().unwrap();
    producer.join().unwrap();
    assert!(log.lock().unwrap().contains(&"unpin1".into()));
    // Host, outside both original worker/render threads, performs final queue
    // and moved-slot destruction only after witnessed original-owner joins.
    drop(endpoint);
}
#[cfg(windows)]
#[test]
fn independent_native_control_event_wakes_empty_and_full_transport_cancellation() {
    use t::Wake;
    for full in [false, true] {
        let a = segment(
            1,
            1800,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float64),
        );
        let (mut w, mut r, c, time, _, _) = setup(&a, 128);
        if full {
            fill(&mut w, &time);
            assert_eq!(w.writer().queued_slots(), 8);
        }
        let wake = t::native::ControlEvent::new().unwrap();
        assert!(!wake.wait(0).unwrap());
        let signal = wake.clone();
        let cancel = c.cancellation(1);
        assert!(!cancel.flag().load(Ordering::Acquire));
        std::thread::spawn(move || signal.wake().unwrap())
            .join()
            .unwrap();
        assert!(wake.wait(1000).unwrap());
        c.request_and_wake(2, &wake).unwrap();
        assert!(wake.wait(1000).unwrap());
        assert!(cancel.is_requested());
        assert!(cancel.flag().load(Ordering::Acquire));
        assert_eq!(w.pump(&time), Err(t::Error::Canceled));
        let mut device = Fake::default();
        r.quiesce(&mut device).unwrap();
        w.retire().unwrap();
    }
}
struct GateSource {
    inner: Box<dyn Source>,
    entered: Option<std::sync::mpsc::SyncSender<()>>,
    release: std::sync::mpsc::Receiver<()>,
    error: Option<t::SourceFault>,
}
impl Source for GateSource {
    fn decode_generation(&self) -> u64 {
        self.inner.decode_generation()
    }
    fn read(&mut self, id: pcm::Identity) -> Result<Read<'_>, t::SourceFault> {
        if let Some(entered) = self.entered.take() {
            entered.send(()).unwrap();
            self.release.recv().unwrap();
        }
        if let Some(error) = self.error {
            return Err(error);
        }
        self.inner.read(id)
    }
    fn seek(
        &mut self,
        expected: t::worker::SourceFence,
        anchor: u64,
    ) -> Result<(), t::SourceFault> {
        self.inner.seek(expected, anchor)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        self.inner.retire()
    }
}
struct GateFactory {
    inner: Factory,
    entered: Option<std::sync::mpsc::SyncSender<()>>,
    release: Option<std::sync::mpsc::Receiver<()>>,
    error: Option<t::SourceFault>,
}
impl Provider for GateFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.inner.pin(s)
    }
    fn open(
        &mut self,
        s: &Segment,
        cancel: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(GateSource {
            inner: self.inner.open(s, cancel)?,
            entered: self.entered.take(),
            release: self.release.take().unwrap(),
            error: self.error,
        }))
    }
}
#[test]
fn stop_ack_precedes_real_worker_retirement_and_preserves_returned_io_error() {
    for error in [None, Some(t::SourceFault::ReadIo(5))] {
        let a = segment(
            1,
            600,
            pcm::NativeSample::F64,
            48000,
            tuple(pcm::Encoding::Float64),
        );
        let (writer, mut render, control) = t::transport(
            &a.decision,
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
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let log = Arc::new(Mutex::new(Vec::new()));
        let worker_log = log.clone();
        let owner = std::thread::spawn(move || {
            let factory = GateFactory {
                inner: Factory {
                    log: worker_log,
                    error: None,
                    stale: Arc::new(AtomicBool::new(false)),
                },
                entered: Some(entered_tx),
                release: Some(release_rx),
                error,
            };
            let mut w = Worker::new(factory, writer);
            w.start(a, None).unwrap();
            let result = w.pump(&Time::new());
            w.retire().unwrap();
            result
        });
        entered_rx.recv().unwrap();
        control.request(2).unwrap();
        render.quiesce(&mut Fake::default()).unwrap();
        assert_eq!(control.acknowledged(), 2);
        assert!(!log.lock().unwrap().contains(&"drop1".into()));
        release_tx.send(()).unwrap();
        let expected = error.map_or(t::Error::Canceled, t::Error::Source);
        assert_eq!(owner.join().unwrap(), Err(expected));
        assert!(log.lock().unwrap().contains(&"unpin1".into()));
        assert_eq!(render.timeline().submitted(), 0);
    }
}
#[test]
fn resampled_seek_uses_feed_anchor_and_origin_suffix_instead_of_decode_ahead() {
    let mut a = segment(
        1,
        700,
        pcm::NativeSample::F64,
        44100,
        tuple(pcm::Encoding::Float64),
    );
    a.identity.output_epoch = 2;
    let (origin, _) = processed(&a, processing::FramePhase::ZERO);
    let (writer, mut renderer, c) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 2,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let mut w = Worker::new(
        Factory {
            log: Arc::new(Mutex::new(Vec::new())),
            error: None,
            stale: Arc::new(AtomicBool::new(false)),
        },
        writer,
    );
    w.start(a, Some(129)).unwrap();
    fill(&mut w, &Time::new());
    let mut d = Fake::default();
    renderer.service(&mut d, 128, unity()).unwrap();
    let actual: Vec<f64> = d
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    assert_eq!(actual, &origin[140 * 2..(140 + 128) * 2]);
    d.ticks = 53;
    c.request(3).unwrap();
    let paused = renderer.quiesce(&mut d).unwrap();
    assert_eq!(paused.output_frame, 193);
    assert_eq!(paused.source_frame, 177);
    w.retire().unwrap();
}
#[test]
fn integer_low_bits_and_f64_segments_share_one_output_without_float_queue_narrowing() {
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let a = segment(1, 577, native, 48000, tuple(pcm::Encoding::Pcm32));
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Pcm32),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 192);
    w.next(b).unwrap();
    fill(&mut w, &time);
    let mut d = Fake::default();
    for _ in 0..4 {
        r.service(&mut d, 192, unity()).unwrap();
        d.ticks += 192;
        r.poll(&mut d).unwrap();
        fill(&mut w, &time);
    }
    r.service(&mut d, 156, unity()).unwrap();
    let actual: Vec<i32> = d
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| i32::from_le_bytes(*b))
        .collect();
    let expected: Vec<i32> = [(1, 577), (2, 347)]
        .into_iter()
        .flat_map(|(id, n)| {
            (0..n).flat_map(move |f| {
                (0..2).map(move |ch| {
                    (value(id, f, ch) * 2147483648.0) as i32
                        + if id == 1 { (f % 11) as i32 } else { 0 }
                })
            })
        })
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(r.underruns, 0);
}

#[test]
fn native_51_keeps_lfe_and_all_speakers_when_downmix_toggle_changes() {
    for include_lfe in [pcm::IncludeLfe::Off, pcm::IncludeLfe::On] {
        let output = policy::Tuple::new(
            48000,
            63,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let mut a = segment(1, 128, pcm::NativeSample::F64, 48000, output);
        a.spec.layout = output.layout();
        let preferences = policy::Preferences {
            include_lfe,
            ..Default::default()
        };
        a.decision = policy::shared_decision(
            a.decision.endpoint.clone(),
            policy::Source {
                rate: 48000,
                layout: a.spec.layout,
                native: a.spec.native,
            },
            preferences,
            output.wire(),
        )
        .unwrap();
        let (mut w, mut r, _, time, _, _) = setup(&a, 128);
        fill(&mut w, &time);
        let mut d = Fake::default();
        r.service(&mut d, 128, pcm::Gain::new(0.5, false).unwrap())
            .unwrap();
        let samples: Vec<f64> = d
            .bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| f64::from_le_bytes(*b))
            .collect();
        for (f, frame) in samples.as_chunks::<6>().0.iter().enumerate() {
            for (ch, sample) in frame.iter().enumerate() {
                assert_eq!(*sample, value(1, f as u64, ch) * 0.5);
            }
        }
    }
}
#[test]
fn stalled_device_clock_exhausts_bounded_ledger_before_another_write() {
    let a = segment(
        1,
        20000,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, c, time, _, _) = setup(&a, 128);
    let mut d = Fake::default();
    for _ in 0..128 {
        fill(&mut w, &time);
        assert_eq!(r.service(&mut d, 128, unity()).unwrap(), 128);
    }
    fill(&mut w, &time);
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::LedgerFull));
    assert_eq!(d.writes, 128);
    assert_eq!(r.timeline().intervals(), 128);
    c.request(2).unwrap();
    r.quiesce(&mut d).unwrap();
    w.retire().unwrap();
}
#[test]
fn changed_device_clock_frequency_is_a_sticky_fault() {
    let a = segment(
        1,
        500,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    d.freq = 44100;
    assert_eq!(r.poll(&mut d), Err(t::Error::Clock));
    d.freq = 48000;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::Clock));
}
#[test]
fn force_f64_queue_preserves_integer_low_bits_until_float64_device_pack() {
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let mut a = segment(1, 128, native, 48000, tuple(pcm::Encoding::Float64));
    a.decision = policy::shared_decision(
        a.decision.endpoint.clone(),
        a.decision.source,
        policy::Preferences {
            precision: pcm::PrecisionPolicy::ForceF64,
            ..Default::default()
        },
        a.decision.wire,
    )
    .unwrap();
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    let actual: Vec<f64> = d
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    for f in 0..128 {
        for ch in 0..2 {
            let raw = (value(1, f, ch) * 2147483648.0) as i32 + (f % 11) as i32;
            assert_eq!(actual[f as usize * 2 + ch], f64::from(raw) / 2147483648.0);
        }
    }
    assert_ne!(actual[2], f64::from(actual[2] as f32));
}
#[test]
fn initialized_endpoint_mode_and_preferences_cannot_be_replaced_by_a_foreign_decision() {
    let a = segment(
        1,
        400,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    for change in 0..3 {
        let (writer, _, _) = t::transport(
            &a.decision,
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
        let mut foreign = a.clone();
        match change {
            0 => foreign.decision.endpoint.id = "foreign".into(),
            1 => foreign.decision.mode = policy::Mode::Exclusive,
            _ => foreign.decision.requested.precision = pcm::PrecisionPolicy::ForceF64,
        };
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut w = Worker::new(
            Factory {
                log: log.clone(),
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            writer,
        );
        assert_eq!(w.start(foreign, None), Err(t::Error::Stale));
        assert!(log.lock().unwrap().is_empty());
    }
}
#[cfg(windows)]
#[test]
fn device_invalidation_preserves_cursor_and_does_not_resume_or_submit_again() {
    let a = segment(
        1,
        1800,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, c, time, log, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    d.ticks = 47;
    r.poll(&mut d).unwrap();
    let lost = t::Error::Device(0x88890004u32 as i32);
    d.clock_fault = Some(lost);
    assert_eq!(r.service(&mut d, 128, unity()), Err(lost));
    assert_eq!(r.timeline().cursor().source_frame, 47);
    assert_eq!(d.writes, 1);
    assert_eq!(
        t::native::NativeOutput::classify(lost),
        Some(policy::Fault::DeviceInvalidated(0x88890004u32 as i32))
    );
    c.request(2).unwrap();
    assert_eq!(r.quiesce(&mut d), Err(lost));
    assert_eq!(c.acknowledged(), 0);
    assert_eq!(w.retire(), Err(t::Error::Busy));
    w.retire_canceled_source().unwrap();
    w.retire_canceled_source().unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.iter().filter(|e| *e == "retire1").count(), 1);
    assert!(!log.iter().any(|e| e == "unpin1"));
    assert!(!log.iter().any(|e| e == "drop1"));
}
struct IrregularFactory(Factory);
impl Provider for IrregularFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.0.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.0.pin(s)
    }
    fn open(&mut self, s: &Segment, _: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        self.0
            .log
            .lock()
            .unwrap()
            .push(format!("open{}", s.identity.segment));
        let data = (0..s.spec.exact_presentation_total.unwrap())
            .flat_map(|f| {
                (0..s.spec.layout.channels()).map(move |ch| value(s.identity.source, f, ch))
            })
            .collect();
        Ok(Box::new(Synth {
            s: s.clone(),
            data: Samples::F64(data),
            pos: 0,
            log: self.0.log.clone(),
            retired: false,
            error: None,
            chunk: 317,
        }))
    }
}
#[test]
fn real_sized_2400_frame_buffer_aggregates_irregular_chunks_into_two_next_slots() {
    let a = segment(
        1,
        6307,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let b = segment(
        2,
        3709,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, mut r, _) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        1200,
        2400,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut w = Worker::new(
        IrregularFactory(Factory {
            log,
            error: None,
            stale: Arc::new(AtomicBool::new(false)),
        }),
        writer,
    );
    w.start(a, None).unwrap();
    w.next(b.clone()).unwrap();
    let time = Time::new();
    let p = fill(&mut w, &time);
    assert_eq!(w.writer().queued_slots(), 5);
    assert!(!p.iter().any(|v| matches!(v, Progress::ProducedEnd(_))));
    assert!(!p.contains(&Progress::CommittedNext(b.identity)));
    assert_eq!(w.fault(), None);
    // Initial output service frees queue members so A can finish and B commit.
    let mut d = Fake::default();
    assert_eq!(r.service(&mut d, 2400, unity()).unwrap(), 2400);
    let p = fill(&mut w, &time);
    assert!(p.contains(&Progress::CommittedNext(b.identity)));
    d.ticks += 2400;
    r.poll(&mut d).unwrap();
    for _ in 0..3 {
        assert_eq!(r.service(&mut d, 2400, unity()).unwrap(), 2400);
        d.ticks += 2400;
        r.poll(&mut d).unwrap();
        fill(&mut w, &time);
    }
    assert_eq!(r.service(&mut d, 416, unity()).unwrap(), 416);
    d.ticks += 416;
    assert!(r.poll(&mut d).unwrap().ended);
    let expected: Vec<f64> = [(1, 6307), (2, 3709)]
        .into_iter()
        .flat_map(|(id, n)| (0..n).flat_map(move |f| (0..2).map(move |ch| value(id, f, ch))))
        .collect();
    let actual: Vec<f64> = d
        .bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(r.underruns, 0);
    assert_eq!(r.boundary().unwrap().interruption, None);
}
#[test]
fn final_clipping_counters_advance_only_after_successful_write() {
    let a = segment(
        1,
        256,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, pcm::Gain::new(100.0, false).unwrap())
        .unwrap();
    assert_eq!(r.packed_samples, 256);
    assert_eq!(r.clipped_samples, 254);
    d.fail = true;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::WriteFailed));
    assert_eq!(r.packed_samples, 256);
    assert_eq!(r.clipped_samples, 254);
}
#[test]
fn seek_suppressed_prefix_cannot_inflate_handoff_readiness_window() {
    let mut a = segment(
        1,
        500,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    a.identity.output_epoch = 2;
    let mut b = segment(
        2,
        300,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    b.identity.output_epoch = 2;
    let (writer, _, _) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 2,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        128,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut w = Worker::new(
        Factory {
            log: log.clone(),
            error: None,
            stale: Arc::new(AtomicBool::new(false)),
        },
        writer,
    );
    w.start(a, Some(490)).unwrap();
    w.next(b).unwrap();
    assert!(fill(&mut w, &Time::new()).contains(&Progress::Interrupted(t::Error::HandoffNotReady)));
    assert!(!log.lock().unwrap().iter().any(|e| e == "open2"));
}
#[test]
fn real_clock_starvation_is_an_interruption_not_a_clamped_continuous_boundary() {
    let a = segment(
        1,
        700,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, c, time, _, _) = setup(&a, 128);
    fill(&mut w, &time);
    let mut d = Fake::default();
    r.service(&mut d, 128, unity()).unwrap();
    d.ticks = 160;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::Underrun));
    assert_eq!(r.timeline().cursor().source_frame, 128);
    assert_eq!(d.writes, 1);
    assert_eq!(r.underruns, 1);
    c.request(2).unwrap();
    assert_eq!(r.quiesce(&mut d).unwrap().source_frame, 128);
    w.retire().unwrap();
}
struct SelectiveFactory {
    inner: Factory,
    old_source: Arc<AtomicBool>,
}
impl Provider for SelectiveFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> {
        self.inner.validate(s)
    }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(Pin {
            id: s.identity.segment,
            log: self.inner.log.clone(),
            stale: if s.identity.segment == 1 {
                self.old_source.clone()
            } else {
                self.inner.stale.clone()
            },
        }))
    }
    fn open(
        &mut self,
        s: &Segment,
        cancel: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        self.inner.open(s, cancel)
    }
}
#[test]
fn removed_old_source_stops_pair_after_decoder_retirement_before_consumption() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (writer, _, _) = t::transport(
        &a.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 7,
        },
        128,
        192,
    )
    .unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let changed = Arc::new(AtomicBool::new(false));
    let mut w = Worker::new(
        SelectiveFactory {
            inner: Factory {
                log: log.clone(),
                error: None,
                stale: Arc::new(AtomicBool::new(false)),
            },
            old_source: changed.clone(),
        },
        writer,
    );
    w.start(a, None).unwrap();
    w.next(b).unwrap();
    fill(&mut w, &Time::new());
    assert!(log.lock().unwrap().iter().any(|e| e == "drop1"));
    changed.store(true, Ordering::Release);
    assert_eq!(
        w.pump(&Time::new()),
        Err(t::Error::Source(t::SourceFault::SourceChanged))
    );
    assert!(!log.lock().unwrap().iter().any(|e| e == "unpin1"));
}
#[test]
fn consumed_nonterminal_segment_end_cannot_hide_a_real_gap_before_next_submission() {
    let a = segment(
        1,
        577,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let b = segment(
        2,
        347,
        pcm::NativeSample::F64,
        48000,
        tuple(pcm::Encoding::Float64),
    );
    let (mut w, mut r, _, time, _, _) = setup(&a, 192);
    w.next(b).unwrap();
    fill(&mut w, &time);
    let mut d = Fake::default();
    for _ in 0..3 {
        r.service(&mut d, 192, unity()).unwrap();
        d.ticks += 192;
        r.poll(&mut d).unwrap();
    }
    r.service(&mut d, 1, unity()).unwrap();
    d.ticks += 1;
    assert!(r.poll(&mut d).unwrap().ended);
    d.ticks += 32;
    assert_eq!(r.service(&mut d, 128, unity()), Err(t::Error::Underrun));
    assert_eq!(d.writes, 4);
    assert!(r.boundary().is_none());
}

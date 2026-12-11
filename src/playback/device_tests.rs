//! Deterministic output simulations; these tests do not acquire an audio device.
//! Mutexes and allocated write logs belong to this fake only, not native render.
use super::*;
use crate::test_support::Sandbox;
use std::{fs, time::Instant};

#[path = "device_lifecycle_tests.rs"]
mod lifecycle;
#[path = "device_publication_tests.rs"]
mod publication;

#[path = "../../dev/tests/output_padding_batch.rs"]
mod padding_batch;

#[path = "../../dev/tests/snapshot_output_round4.rs"]
mod snapshot_output_round4;

#[path = "../../dev/tests/device_staging_batch.rs"]
mod staging_batch;

#[path = "../../dev/tests/render_silence_suffix.rs"]
pub(super) mod silence_suffix;

const BUFFER: u32 = 128;
const CLOCK_ORIGIN: u64 = 9_876_543;

use crate::test_support::extensible_wav;

#[test]
fn extensible_layout_shared_exclusive_admission_and_distinct_channel_impulses() {
    for mode in [OutputMode::Shared, OutputMode::Exclusive] {
        for (channels, mask, admitted) in [(2, 3, true), (2, 5, false), (1, 4, true), (1, 1, false)]
        {
            let sandbox = Sandbox::new("extensible-layout");
            let path = sandbox.paths.data_dir().join("generated-impulses.wav");
            fs::write(&path, extensible_wav::pcm16(channels, mask)).unwrap();
            let simulation = Arc::new(Simulation::default());
            let target = AudioFormat::float32(44_100, channels, if channels == 1 { 4 } else { 3 });
            *simulation.target.lock().unwrap() = Some(target);
            let mut selected = request(mode, EndpointPolicy::Default);
            if mode == OutputMode::Exclusive {
                selected.exclusive_format = Some(NativeFormat::from_audio(target).unwrap());
            }
            let mut playback = player(&simulation, selected);
            playback.set_gain(1.0).unwrap();
            playback
                .play(
                    &path,
                    DecoderFormat {
                        sample_rate: 44_100,
                        channels,
                        bits_per_sample: 16,
                        total_frames: 256,
                    },
                )
                .unwrap();
            let observed = until(&playback, |s| {
                s.failure.is_some()
                    || simulation
                        .records
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|r| r.writes.iter().any(|w| w.iter().any(|s| *s != 0.0)))
            });
            let samples = simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .flat_map(|r| &r.writes)
                .find(|w| w.iter().any(|s| *s != 0.0))
                .cloned();
            playback.join().unwrap();
            if admitted {
                assert!(observed.failure.is_none(), "{observed:?}");
                let samples = samples.unwrap();
                for frame in 0..32 {
                    for channel in 0..usize::from(channels) {
                        let expected = match (frame, channel) {
                            (8, 0) => 0.5,
                            (24, 1) => -0.25,
                            _ => 0.0,
                        };
                        assert_eq!(
                            samples[frame * usize::from(channels) + channel],
                            expected,
                            "mode={mode:?} mask={mask}"
                        );
                    }
                }
            } else {
                assert_eq!(
                    observed.failure,
                    Some(DeviceFailure::Source(
                        super::super::PlaybackFailure::Unsupported
                    )),
                    "mode={mode:?} mask={mask}"
                );
            }
            let records = simulation.records.lock().unwrap();
            assert!(records.iter().all(|record| record.released));
            if !admitted {
                assert!(records.iter().all(|record| record.writes.is_empty()));
            }
        }
    }
}

#[derive(Default)]
struct Record {
    padding_calls: u64,
    available_calls: u64,
    clock_calls: u64,
    padding_clock_calls: u64,
    drain_on_padding: u32,
    padding_error: Option<NativeError>,
    padding: u32,
    consumed: u64,
    writes: Vec<Vec<f32>>,
    raw_writes: Vec<Vec<u8>>,
    started: bool,
    halted: bool,
    released: bool,
    starts: u64,
    halts: u64,
    closes: u64,
    drops: u64,
    write_calls: u64,
    owner: Option<thread::ThreadId>,
}
#[derive(Default)]
struct Simulation {
    records: Mutex<Vec<Record>>,
    wake: Mutex<Option<ControlWake>>,
    consume: AtomicU32,
    events: AtomicU32,
    waits: AtomicU64,
    blocked_events: AtomicBool,
    hold_halt: AtomicBool,
    halting: AtomicBool,
    clock_ahead: AtomicU64,
    panic_on_start: AtomicBool,
    fail_on_write: AtomicU64,
    write_errors: AtomicU64,
    open_error: Mutex<Option<NativeError>>,
    target: Mutex<Option<AudioFormat>>,
    attempts: AtomicU64,
    buffer_frames: AtomicU32,
    hold_events: AtomicBool,
    events_captured: AtomicBool,
}
impl Simulation {
    fn signal(&self) {
        if let Some(wake) = self.wake.lock().unwrap().as_ref() {
            wake.signal();
        }
    }
    fn consume(&self, frames: u32) {
        self.consume.fetch_add(frames, Ordering::Release);
        self.signal();
    }
    fn notify(&self, flags: u32) {
        self.events.fetch_or(flags, Ordering::Release);
        self.signal();
    }
    fn writes(&self, index: usize) -> usize {
        self.records.lock().unwrap()[index].writes.len()
    }
}

struct FakeDriver {
    simulation: Arc<Simulation>,
    index: usize,
    info: OutputInfo,
    wake: ControlWake,
}
impl FakeDriver {
    fn access<T>(&self, f: impl FnOnce(&mut Record) -> T) -> T {
        let mut records = self.simulation.records.lock().unwrap();
        let record = &mut records[self.index];
        assert_eq!(record.owner, Some(thread::current().id()));
        f(record)
    }
}
impl Driver for FakeDriver {
    fn info(&self) -> &OutputInfo {
        &self.info
    }
    fn start(&mut self) -> Result<(), NativeError> {
        assert!(
            !self.simulation.panic_on_start.load(Ordering::Acquire),
            "injected output panic"
        );
        self.access(|record| {
            record.starts += 1;
            record.started = true;
        });
        Ok(())
    }
    fn halt(&mut self) -> Result<(), NativeError> {
        self.simulation.halting.store(true, Ordering::Release);
        while self.simulation.hold_halt.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(1));
        }
        self.access(|record| {
            record.halts += 1;
            record.started = false;
            record.halted = true;
        });
        Ok(())
    }
    fn padding(&self) -> Result<u32, NativeError> {
        self.access(|record| {
            record.padding_calls += 1;
            record.padding_clock_calls = record.clock_calls;
            if let Some(error) = record.padding_error {
                return Err(error);
            }
            let drained = record.drain_on_padding.min(record.padding);
            record.drain_on_padding = 0;
            record.padding -= drained;
            record.consumed += u64::from(drained);
            Ok(record.padding)
        })
    }
    fn available_frames(&self) -> Result<u32, NativeError> {
        self.access(|record| record.available_calls += 1);
        let padding = self.padding()?;
        Ok(if self.info.actual_mode == OutputMode::Exclusive {
            if padding == 0 {
                self.info.buffer_frames
            } else {
                0
            }
        } else {
            self.info.buffer_frames - padding
        })
    }
    fn clock(&self) -> Result<NativeClock, NativeError> {
        Ok(NativeClock {
            position: CLOCK_ORIGIN
                + self.access(|record| {
                    record.clock_calls += 1;
                    record.consumed
                })
                + self.simulation.clock_ahead.load(Ordering::Acquire),
            frequency: u64::from(self.info.format.sample_rate),
            qpc_100ns: 0,
        })
    }
    fn write(&mut self, frames: u32, bytes: &[u8], silent: bool) -> Result<(), NativeError> {
        self.access(|record| record.write_calls += 1);
        if self.simulation.fail_on_write.load(Ordering::Acquire)
            == self.access(|record| record.writes.len() as u64 + 1)
        {
            self.simulation.write_errors.fetch_add(1, Ordering::Release);
            return Err(NativeError::Windows(-1));
        }
        assert_eq!(
            bytes.len(),
            frames as usize * self.info.format.frame_bytes().unwrap()
        );
        let samples: Vec<_> = unpack_native(bytes, self.info.format)
            .into_iter()
            .map(|sample| sample as f32)
            .collect();
        if silent {
            assert!(bytes.iter().all(|byte| *byte == 0));
        }
        self.access(|record| {
            assert!(!record.released);
            assert!(record.padding + frames <= self.info.buffer_frames);
            record.padding += frames;
            record.writes.push(samples);
            record.raw_writes.push(bytes.to_vec());
        });
        Ok(())
    }
    fn wait(&self, _timeout: u32) -> Result<(), NativeError> {
        self.simulation.waits.fetch_add(1, Ordering::Release);
        let credit = self.simulation.consume.swap(0, Ordering::AcqRel);
        self.access(|record| {
            if record.started {
                let consumed = credit.min(record.padding);
                record.padding -= consumed;
                record.consumed += u64::from(consumed);
            }
        });
        // Blocking for an absent audio event still has the independent control
        // wake. A broken wake would exceed the test deadline by a wide margin.
        self.wake
            .wait(if self.simulation.blocked_events.load(Ordering::Acquire) {
                60_000
            } else {
                2
            })?;
        Ok(())
    }
    fn events(&self) -> NativeEventFlags {
        let flags = self.simulation.events.swap(0, Ordering::AcqRel);
        if flags != 0 && self.simulation.hold_events.load(Ordering::Acquire) {
            self.simulation
                .events_captured
                .store(true, Ordering::Release);
            while self.simulation.hold_events.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        }
        NativeEventFlags {
            lost: flags & 1 != 0,
            default_changed: flags & 2 != 0,
        }
    }
    fn close(self) -> Result<(), NativeError> {
        self.access(|record| {
            assert!(record.halted);
            record.closes += 1;
            record.released = true;
        });
        Ok(())
    }
}
impl Drop for FakeDriver {
    fn drop(&mut self) {
        // Represents RAII destruction after partially initialized or panicking
        // owners, independently from the normal halt/close method evidence.
        self.access(|record| {
            record.drops += 1;
            record.released = true;
        });
    }
}

fn request(mode: OutputMode, endpoint: EndpointPolicy) -> OpenRequest {
    OpenRequest {
        mode,
        endpoint,
        exclusive_format: (mode == OutputMode::Exclusive).then_some(NativeFormat {
            rate: 44_100,
            channels: 2,
            container_bits: 32,
            valid_bits: 32,
            channel_mask: 3,
            float: true,
        }),
    }
}
fn player(simulation: &Arc<Simulation>, request: OpenRequest) -> DevicePlayback {
    DevicePlayback::with_driver(request, factory(simulation)).unwrap()
}
fn factory(
    simulation: &Arc<Simulation>,
) -> impl Fn(&OpenRequest, ControlWake) -> Result<FakeDriver, NativeError> + Send + 'static {
    let simulation = simulation.clone();
    move |request, wake| {
        simulation.attempts.fetch_add(1, Ordering::AcqRel);
        if let Some(error) = *simulation.open_error.lock().unwrap() {
            return Err(error);
        }
        let mut records = simulation.records.lock().unwrap();
        assert!(
            records.iter().all(|record| record.released),
            "overlapping output owners"
        );
        let index = records.len();
        records.push(Record {
            owner: Some(thread::current().id()),
            ..Record::default()
        });
        drop(records);
        *simulation.wake.lock().unwrap() = Some(wake.clone());
        let format = simulation
            .target
            .lock()
            .unwrap()
            .unwrap_or(AudioFormat::float32(44_100, 2, 3));
        Ok(FakeDriver {
            simulation: simulation.clone(),
            index,
            wake,
            info: OutputInfo {
                requested_mode: request.mode,
                actual_mode: request.mode,
                endpoint_id: format!("fake-endpoint-{index}"),
                endpoint_policy: request.endpoint.clone(),
                format,
                buffer_frames: match simulation.buffer_frames.load(Ordering::Acquire) {
                    0 => BUFFER,
                    value => value,
                },
                default_period_hns: 100_000,
                minimum_period_hns: 30_000,
                stream_period_hns: 100_000,
                alignment_retry: false,
            },
        })
    }
}
fn oracle(frame: u64, channel: usize, bias: i16) -> f32 {
    (((frame as i64 * 37 + channel as i64 * 101) % 20_001 - 10_000) as i16 + bias) as f32 / 32_768.0
}

fn gain_target_formats() -> [AudioFormat; 5] {
    let float = AudioFormat::float32(44_100, 2, 3);
    [
        float,
        AudioFormat {
            encoding: super::super::conversion::SampleEncoding::SignedInteger,
            container_bits: 16,
            valid_bits: 16,
            ..float
        },
        AudioFormat {
            encoding: super::super::conversion::SampleEncoding::SignedInteger,
            container_bits: 24,
            valid_bits: 24,
            ..float
        },
        AudioFormat {
            encoding: super::super::conversion::SampleEncoding::SignedInteger,
            container_bits: 32,
            valid_bits: 24,
            ..float
        },
        AudioFormat {
            encoding: super::super::conversion::SampleEncoding::SignedInteger,
            container_bits: 32,
            valid_bits: 32,
            ..float
        },
    ]
}

// Independent wire interpretation, including sign extension of packed24 and
// explicit rejection of nonzero unused low container bits. This fake does not
// call the production gain, quantization or packing helpers.
fn unpack_native(bytes: &[u8], format: AudioFormat) -> Vec<f64> {
    let width = usize::from(format.container_bits / 8);
    assert!(bytes.len().is_multiple_of(width));
    bytes
        .chunks_exact(width)
        .map(|wire| {
            if format.encoding == super::super::conversion::SampleEncoding::Float {
                return f64::from(f32::from_le_bytes(wire.try_into().unwrap()));
            }
            let container = match width {
                2 => i32::from(i16::from_le_bytes(wire.try_into().unwrap())),
                3 => i32::from_le_bytes([
                    wire[0],
                    wire[1],
                    wire[2],
                    if wire[2] & 0x80 == 0 { 0 } else { 0xff },
                ]),
                4 => i32::from_le_bytes(wire.try_into().unwrap()),
                _ => panic!("unsupported fake sample width"),
            };
            let unused = format.container_bits - format.valid_bits;
            let mask = (1_i64 << unused) - 1;
            assert_eq!(i64::from(container) & mask, 0, "{format:?}");
            f64::from(container >> unused) / (1_u64 << (format.valid_bits - 1)) as f64
        })
        .collect()
}

fn expected_native(sample: f64, gain: f64, format: AudioFormat) -> f64 {
    let scaled = (sample * gain).clamp(-1.0, 1.0);
    if format.encoding == super::super::conversion::SampleEncoding::Float {
        return f64::from(scaled as f32);
    }
    let magnitude = (1_u64 << (format.valid_bits - 1)) as f64;
    (scaled * magnitude)
        .round()
        .clamp(-magnitude, magnitude - 1.0)
        / magnitude
}

fn finite_float_fixture(sandbox: &Sandbox) -> (PathBuf, DecoderFormat) {
    let path = sandbox
        .paths
        .data_dir()
        .join("generated-finite-float17.wav");
    let frames = 17_u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + frames * 8).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&3_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&44_100_u32.to_le_bytes());
    bytes.extend_from_slice(&352_800_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u16.to_le_bytes());
    bytes.extend_from_slice(&32_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(frames * 8).to_le_bytes());
    for sample in 0..frames * 2 {
        let value = [-2.0_f32, 2.0, -1.5, 1.5][sample as usize % 4];
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(&path, bytes).unwrap();
    (
        path,
        DecoderFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 32,
            total_frames: u64::from(frames),
        },
    )
}
fn fixture(sandbox: &Sandbox, frames: u32, bias: i16) -> (PathBuf, DecoderFormat) {
    let path = sandbox
        .paths
        .data_dir()
        .join(format!("generated-日本語-{bias}.wav"));
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&44_100u32.to_le_bytes());
    bytes.extend_from_slice(&176_400u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(frames * 4).to_le_bytes());
    for frame in 0..frames {
        for channel in 0..2 {
            bytes.extend_from_slice(
                &((oracle(u64::from(frame), channel, bias) * 32_768.0) as i16).to_le_bytes(),
            );
        }
    }
    fs::write(&path, bytes).unwrap();
    (
        path,
        DecoderFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            total_frames: u64::from(frames),
        },
    )
}
fn until(
    playback: &DevicePlayback,
    mut predicate: impl FnMut(&DeviceSnapshot) -> bool,
) -> DeviceSnapshot {
    let start = Instant::now();
    loop {
        let snapshot = playback.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "device simulation deadline: {snapshot:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn first_write(playback: &DevicePlayback, simulation: &Simulation, index: usize) {
    until(playback, |_| {
        let records = simulation.records.lock().unwrap();
        records
            .get(index)
            .is_some_and(|record| !record.writes.is_empty() && record.started)
    });
}

#[test]
fn endpoint_free_stop_before_wait_and_close_preserve_acknowledgment() {
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    let hold = playback.shared.idle_wait_gate.arm();
    playback.set_gain(0.0).unwrap();
    until(&playback, |_| {
        playback
            .shared
            .idle_wait_gate
            .reached
            .load(Ordering::Acquire)
    });
    let stop = playback.stop().unwrap();
    drop(hold); // Stop signaled before the actual indefinite event wait.
    until(&playback, |s| {
        s.generation == stop && s.output_stop_acknowledged
    });
    let hold = playback.shared.idle_wait_gate.arm();
    playback.set_gain(0.0).unwrap();
    until(&playback, |_| {
        playback
            .shared
            .idle_wait_gate
            .reached
            .load(Ordering::Acquire)
    });
    playback.request_close();
    drop(hold);
    until(&playback, |s| {
        s.output_stop_acknowledged && playback.workers_finished()
    });
    playback.join().unwrap();
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 0);
}

#[test]
fn endpoint_free_wait_failure_is_terminal_but_stop_play_and_close_are_acknowledged() {
    let sandbox = Sandbox::new("idle-wait-failure");
    let (path, format) = fixture(&sandbox, 256, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    let hold = playback.shared.idle_wait_gate.arm();
    playback.set_gain(0.0).unwrap();
    until(&playback, |_| {
        playback
            .shared
            .idle_wait_gate
            .reached
            .load(Ordering::Acquire)
    });
    playback
        .shared
        .fail_idle_wait
        .store(true, Ordering::Release);
    drop(hold);
    let failure = Some(DeviceFailure::Native(NativeError::WaitFailed));
    until(&playback, |s| {
        s.state == DeviceState::Error && s.failure == failure
    });
    let calls = playback.shared.idle_wait_calls.load(Ordering::Acquire);
    let stop = playback.stop().unwrap();
    until(&playback, |s| {
        s.generation == stop && s.output_stop_acknowledged && s.failure == failure
    });
    let play = playback.play(&path, format).unwrap();
    until(&playback, |s| {
        s.generation == play && s.output_stop_acknowledged && s.failure == failure
    });
    assert_eq!(
        playback.shared.idle_wait_calls.load(Ordering::Acquire),
        calls
    );
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 0);
    playback.request_close();
    until(&playback, |s| {
        s.output_stop_acknowledged && playback.workers_finished()
    });
    playback.join().unwrap();
}

#[test]
fn endpoint_free_pause_stop_ended_and_open_error_accept_new_play() {
    let sandbox = Sandbox::new("idle-restart");
    let (path, format) = fixture(&sandbox, 173, 0);
    for state in [
        DeviceState::Paused,
        DeviceState::Stopped,
        DeviceState::Ended,
        DeviceState::Error,
    ] {
        let simulation = Arc::new(Simulation::default());
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        if state == DeviceState::Error {
            *simulation.open_error.lock().unwrap() = Some(NativeError::InvalidBuffer);
        }
        playback.play(&path, format).unwrap();
        match state {
            DeviceState::Paused | DeviceState::Stopped => {
                first_write(&playback, &simulation, 0);
                if state == DeviceState::Paused {
                    playback.pause().unwrap();
                } else {
                    playback.stop().unwrap();
                }
            }
            DeviceState::Ended => {
                until(&playback, |s| {
                    simulation.consume(BUFFER);
                    s.state == DeviceState::Ended && s.output_stop_acknowledged
                });
            }
            DeviceState::Error => {}
            _ => unreachable!(),
        }
        until(&playback, |s| {
            s.state == state && s.output_stop_acknowledged
        });
        let hold = playback.shared.idle_wait_gate.arm();
        playback.set_gain(0.0).unwrap();
        until(&playback, |_| {
            playback
                .shared
                .idle_wait_gate
                .reached
                .load(Ordering::Acquire)
        });
        let index = simulation.records.lock().unwrap().len();
        *simulation.open_error.lock().unwrap() = None;
        let generation = playback.play(&path, format).unwrap();
        drop(hold);
        first_write(&playback, &simulation, index);
        let snapshot = playback.snapshot();
        assert_eq!(snapshot.generation, generation);
        assert!(snapshot.failure.is_none(), "{snapshot:?}");
        playback.join().unwrap();
    }
}

#[test]
fn queued_padding_is_not_consumed_and_pause_resume_has_exact_source_origin() {
    let sandbox = Sandbox::new("device-consumed");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(0.5).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    // Even a hardware position ahead of this stream cannot count queued frames
    // as played; the independently reported endpoint padding is authoritative.
    simulation.clock_ahead.store(10_000, Ordering::Release);
    simulation.signal();
    until(&playback, |_| simulation.waits.load(Ordering::Acquire) > 2);
    assert_eq!(playback.snapshot().position_frames, 0);
    assert!(playback.snapshot().submitted_content_frames >= u64::from(BUFFER));
    simulation.consume(37);
    until(&playback, |snapshot| snapshot.position_frames == 37);
    let pause = playback.pause().unwrap();
    let paused = until(&playback, |snapshot| {
        snapshot.generation == pause
            && snapshot.output_stop_acknowledged
            && snapshot.worker_completed
    });
    assert_eq!(paused.state, DeviceState::Paused);
    assert_eq!(paused.position_frames, 37);
    assert!(simulation.records.lock().unwrap()[0].released);
    let writes = simulation.writes(0);
    thread::sleep(Duration::from_millis(15));
    assert_eq!(simulation.writes(0), writes);
    playback.resume().unwrap();
    first_write(&playback, &simulation, 1);
    let records = simulation.records.lock().unwrap();
    for (channel, value) in records[1].writes[0][..2].iter().enumerate() {
        assert_eq!(*value, oracle(37, channel, 0) * 0.5);
    }
    drop(records);
    playback.join().unwrap();
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|record| record.released)
    );
}

#[test]
fn eof_waits_for_final_content_and_silence_padding_to_drain() {
    let sandbox = Sandbox::new("device-drain");
    let (path, format) = fixture(&sandbox, 173, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Exclusive, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    until(&playback, |snapshot| snapshot.worker_completed);
    assert_ne!(playback.snapshot().state, DeviceState::Ended);
    assert_eq!(playback.snapshot().position_frames, 0);
    simulation.consume(BUFFER);
    until(&playback, |_| simulation.writes(0) >= 2);
    assert_eq!(playback.snapshot().position_frames, 128);
    simulation.consume(45);
    until(&playback, |snapshot| snapshot.position_frames == 173);
    assert_ne!(playback.snapshot().state, DeviceState::Ended);
    assert_eq!(simulation.records.lock().unwrap()[0].padding, 83);
    simulation.consume(83);
    let ended = until(&playback, |snapshot| {
        snapshot.state == DeviceState::Ended && snapshot.output_stop_acknowledged
    });
    assert_eq!(ended.position_frames, 173);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn absent_audio_events_do_not_block_stop_release_or_close() {
    let sandbox = Sandbox::new("device-control-wake");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.blocked_events.store(true, Ordering::Release);
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let before = Instant::now();
    let stop = playback.stop().unwrap();
    let stopped = until(&playback, |snapshot| {
        snapshot.generation == stop
            && snapshot.output_stop_acknowledged
            && snapshot.worker_completed
    });
    assert!(before.elapsed() < Duration::from_secs(1));
    assert_eq!(stopped.state, DeviceState::Stopped);
    assert_eq!(stopped.position_frames, 0);
    let count = simulation.writes(0);
    thread::sleep(Duration::from_millis(15));
    assert_eq!(simulation.writes(0), count);
    assert!(simulation.records.lock().unwrap()[0].released);
    let before = Instant::now();
    playback.join().unwrap();
    assert!(before.elapsed() < Duration::from_secs(1));
}

#[test]
fn coalesced_seek_and_replacement_start_with_only_current_pcm() {
    let sandbox = Sandbox::new("device-generations");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let (replacement, replacement_format) = fixture(&sandbox, 20_000, 1500);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    playback.seek(501).unwrap();
    playback.seek(3001).unwrap();
    playback.play(&replacement, replacement_format).unwrap();
    let generation = playback.seek(7003).unwrap();
    let current = until(&playback, |snapshot| {
        snapshot.generation == generation
            && matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
            && snapshot.submitted_content_frames >= 256
    });
    let index = current
        .output
        .unwrap()
        .endpoint_id
        .strip_prefix("fake-endpoint-")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    first_write(&playback, &simulation, index);
    let records = simulation.records.lock().unwrap();
    assert!(records[..index].iter().all(|record| record.released));
    assert_eq!(records[index].writes[0][0], oracle(7003, 0, 1500));
    assert_eq!(records[index].writes[0][1], oracle(7003, 1, 1500));
    drop(records);
    playback.join().unwrap();
}

#[test]
fn pinned_endpoint_ignores_default_change_and_loss_never_auto_routes() {
    let sandbox = Sandbox::new("device-pinned");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(
            OutputMode::Shared,
            EndpointPolicy::Pinned("fake-dac".into()),
        ),
    );
    let generation = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let waits = simulation.waits.load(Ordering::Acquire);
    simulation.notify(2);
    until(&playback, |_| {
        simulation.waits.load(Ordering::Acquire) > waits + 2
    });
    assert_eq!(playback.snapshot().generation, generation);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    simulation.notify(1);
    let lost = until(&playback, |snapshot| {
        snapshot.state == DeviceState::DeviceLost && snapshot.output_stop_acknowledged
    });
    assert_eq!(
        lost.failure,
        Some(DeviceFailure::Native(NativeError::DeviceLost))
    );
    simulation.notify(2);
    thread::sleep(Duration::from_millis(20));
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn normal_default_change_reopens_at_consumed_source_origin() {
    let sandbox = Sandbox::new("device-follow-default");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    let generation = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(53);
    until(&playback, |snapshot| snapshot.position_frames == 53);
    simulation.notify(2);
    first_write(&playback, &simulation, 1);
    assert!(playback.snapshot().generation > generation);
    assert_eq!(playback.snapshot().position_frames, 53);
    let records = simulation.records.lock().unwrap();
    assert!(records[0].released);
    assert_eq!(records[1].writes[0][0], oracle(53, 0, 0));
    drop(records);
    playback.join().unwrap();
}

#[test]
fn exclusive_acquisition_errors_never_open_shared_or_emit_pcm() {
    for error in [
        NativeError::UnsupportedFormat,
        NativeError::CompetingSessions(2),
    ] {
        let sandbox = Sandbox::new("device-exclusive-error");
        let (path, format) = fixture(&sandbox, 1000, 0);
        let simulation = Arc::new(Simulation::default());
        *simulation.open_error.lock().unwrap() = Some(error);
        let mut playback = player(
            &simulation,
            request(OutputMode::Exclusive, EndpointPolicy::Default),
        );
        playback.play(&path, format).unwrap();
        let failed = until(&playback, |snapshot| {
            snapshot.state == DeviceState::Error && snapshot.output_stop_acknowledged
        });
        assert_eq!(failed.failure, Some(DeviceFailure::Native(error)));
        assert!(failed.output.is_none());
        assert_eq!(failed.submitted_content_frames, 0);
        assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
        assert!(simulation.records.lock().unwrap().is_empty());
        playback.join().unwrap();
    }
}

#[test]
fn exclusive_rate_conversion_is_explicitly_rejected_and_resource_released() {
    let sandbox = Sandbox::new("device-exclusive-rate");
    let (path, format) = fixture(&sandbox, 1000, 0);
    let simulation = Arc::new(Simulation::default());
    *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48_000, 2, 3));
    let mut playback = player(
        &simulation,
        request(OutputMode::Exclusive, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let failed = until(&playback, |snapshot| {
        snapshot.state == DeviceState::Error && snapshot.output_stop_acknowledged
    });
    assert_eq!(
        failed.failure,
        Some(DeviceFailure::Native(NativeError::UnsupportedFormat))
    );
    assert_eq!(failed.submitted_content_frames, 0);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn source_mismatch_fails_before_pcm_and_releases_output() {
    let sandbox = Sandbox::new("device-source-mismatch");
    let (path, mut format) = fixture(&sandbox, 1000, 0);
    format.bits_per_sample = 24;
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let failed = until(&playback, |snapshot| {
        snapshot.state == DeviceState::Error
            && snapshot.output_stop_acknowledged
            && snapshot.worker_completed
    });
    assert_eq!(
        failed.failure,
        Some(DeviceFailure::Source(
            super::super::PlaybackFailure::FormatMismatch
        ))
    );
    assert_eq!(failed.submitted_content_frames, 0);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn output_worker_panic_is_terminal_and_raii_releases_driver() {
    let sandbox = Sandbox::new("device-output-panic");
    let (path, format) = fixture(&sandbox, 1000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.panic_on_start.store(true, Ordering::Release);
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let failed = until(&playback, |snapshot| {
        snapshot.failure == Some(DeviceFailure::WorkerPanicked) && snapshot.output_stop_acknowledged
    });
    assert_eq!(failed.state, DeviceState::Error);
    assert!(simulation.records.lock().unwrap()[0].released);
    assert!(matches!(
        playback.resume(),
        Err(DeviceControlError::WorkerPanicked)
    ));
    assert!(matches!(
        playback.join(),
        Err(DeviceControlError::WorkerPanicked)
    ));
}

#[test]
fn pause_resume_coalescing_preserves_final_consumed_capture_during_delayed_halt() {
    struct HaltGate(Arc<Simulation>);
    impl Drop for HaltGate {
        fn drop(&mut self) {
            self.0.hold_halt.store(false, Ordering::Release);
        }
    }
    let sandbox = Sandbox::new("device-coalesced-capture");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(37);
    until(&playback, |snapshot| snapshot.position_frames == 37);
    simulation.hold_halt.store(true, Ordering::Release);
    let gate = HaltGate(simulation.clone());
    playback.pause().unwrap();
    until(&playback, |_| simulation.halting.load(Ordering::Acquire));
    assert!(!playback.snapshot().output_stop_acknowledged);
    let resumed = playback.resume().unwrap();
    assert!(!playback.snapshot().output_stop_acknowledged);
    drop(gate);
    first_write(&playback, &simulation, 1);
    assert_eq!(playback.snapshot().generation, resumed);
    assert_eq!(playback.snapshot().position_frames, 37);
    let records = simulation.records.lock().unwrap();
    assert!(records[0].released);
    assert_eq!(records[1].writes[0][0], oracle(37, 0, 0));
    assert_eq!(records[1].writes[0][1], oracle(37, 1, 0));
    drop(records);
    playback.join().unwrap();
}

#[test]
fn shared_mix_rate_conversion_drains_and_reports_source_frame_endpoint() {
    let sandbox = Sandbox::new("device-shared-conversion");
    let (path, format) = fixture(&sandbox, 640, 0);
    let simulation = Arc::new(Simulation::default());
    *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48_000, 2, 3));
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let start = Instant::now();
    let ended = loop {
        let snapshot = playback.snapshot();
        assert!(snapshot.position_frames <= 640, "{snapshot:?}");
        if snapshot.state == DeviceState::Ended && snapshot.output_stop_acknowledged {
            break snapshot;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{snapshot:?}");
        simulation.consume(BUFFER);
        thread::sleep(Duration::from_millis(2));
    };
    let info = ended.output.unwrap();
    assert_eq!(info.requested_mode, OutputMode::Shared);
    assert_eq!(info.actual_mode, OutputMode::Shared);
    assert_eq!(info.format.sample_rate, 48_000);
    assert_eq!(ended.position_frames, 640);
    assert!(ended.submitted_content_frames > 640);
    let records = simulation.records.lock().unwrap();
    assert_eq!(records[0].padding, 0);
    assert!(records[0].released);
    drop(records);
    playback.join().unwrap();
}

#[test]
fn exclusive_selected_format_conversion_requires_explicit_opt_in() {
    let sandbox = Sandbox::new("device-exclusive-selected-conversion");
    let (path, format) = fixture(&sandbox, 640, 0);
    let simulation = Arc::new(Simulation::default());
    *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48_000, 2, 3));
    let mut selected = request(
        OutputMode::Exclusive,
        EndpointPolicy::Pinned("fake-dac".into()),
    );
    selected.exclusive_format.as_mut().unwrap().rate = 48_000;
    let mut playback = DevicePlayback::with_driver_policy(
        selected,
        ExclusiveConversion::SelectedFormat,
        factory(&simulation),
    )
    .unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let start = Instant::now();
    let ended = loop {
        let snapshot = playback.snapshot();
        if snapshot.state == DeviceState::Ended && snapshot.output_stop_acknowledged {
            break snapshot;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{snapshot:?}");
        simulation.consume(BUFFER);
        thread::sleep(Duration::from_millis(2));
    };
    let info = ended.output.unwrap();
    assert_eq!(info.requested_mode, OutputMode::Exclusive);
    assert_eq!(info.actual_mode, OutputMode::Exclusive);
    assert_eq!(info.format.sample_rate, 48_000);
    assert_eq!(ended.position_frames, 640);
    assert!(ended.submitted_content_frames > 640);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn failed_native_write_never_enters_consumed_clock_ledger() {
    let sandbox = Sandbox::new("device-failed-write-clock");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.fail_on_write.store(2, Ordering::Release);
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.clock_ahead.store(10_000, Ordering::Release);
    simulation.consume(37);
    let failed = until(&playback, |snapshot| {
        snapshot.state == DeviceState::Error && snapshot.output_stop_acknowledged
    });
    assert_eq!(
        failed.failure,
        Some(DeviceFailure::Native(NativeError::Windows(-1)))
    );
    assert_eq!(failed.position_frames, 37);
    assert_eq!(failed.submitted_content_frames, 128);
    assert_eq!(simulation.write_errors.load(Ordering::Acquire), 1);
    let records = simulation.records.lock().unwrap();
    assert_eq!(records[0].consumed, 37);
    assert_eq!(records[0].padding, 91);
    assert_eq!(records[0].writes.len(), 1);
    assert!(records[0].released);
    drop(records);
    playback.join().unwrap();
}

struct EventGate(Arc<Simulation>);
impl Drop for EventGate {
    fn drop(&mut self) {
        self.0.hold_events.store(false, Ordering::Release);
        self.0.signal();
    }
}
fn capture_event(playback: &DevicePlayback, simulation: &Arc<Simulation>, flags: u32) -> EventGate {
    simulation.events_captured.store(false, Ordering::Release);
    simulation.hold_events.store(true, Ordering::Release);
    let gate = EventGate(simulation.clone());
    simulation.notify(flags);
    until(playback, |_| {
        simulation.events_captured.load(Ordering::Acquire)
    });
    gate
}

#[test]
fn stale_endpoint_notifications_preserve_newer_pause_and_stop() {
    // Gate after the driver's flag capture, before the policy transaction.
    // Include stale loss and simultaneous loss/default beside the default repro.
    for flags in [1, 2, 3] {
        for stop in [false, true] {
            let sandbox = Sandbox::new("device-stale-control-event");
            let (path, format) = fixture(&sandbox, 20_000, 0);
            let simulation = Arc::new(Simulation::default());
            let mut playback = player(
                &simulation,
                request(OutputMode::Shared, EndpointPolicy::Default),
            );
            playback.set_gain(1.0).unwrap();
            playback.play(&path, format).unwrap();
            first_write(&playback, &simulation, 0);
            simulation.consume(37);
            until(&playback, |s| s.position_frames == 37);
            let gate = capture_event(&playback, &simulation, flags);
            let generation = if stop {
                playback.stop().unwrap()
            } else {
                playback.pause().unwrap()
            };
            drop(gate);
            let stopped = until(&playback, |s| {
                s.output_stop_acknowledged && s.worker_completed
            });
            assert_eq!(stopped.generation, generation);
            assert_eq!(
                stopped.state,
                if stop {
                    DeviceState::Stopped
                } else {
                    DeviceState::Paused
                }
            );
            assert_eq!(stopped.position_frames, if stop { 0 } else { 37 });
            assert_eq!(stopped.failure, None);
            assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
            assert!(simulation.records.lock().unwrap()[0].released);
            playback.join().unwrap();
        }
    }
}

#[test]
fn stale_default_notification_preserves_newer_seek_replacement_and_close() {
    for action in 0..3 {
        let sandbox = Sandbox::new("device-stale-source-event");
        let (path, format) = fixture(&sandbox, 20_000, 0);
        let (replacement, replacement_format) = fixture(&sandbox, 20_000, 1500);
        let simulation = Arc::new(Simulation::default());
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        playback.set_gain(1.0).unwrap();
        playback.play(&path, format).unwrap();
        first_write(&playback, &simulation, 0);
        let gate = capture_event(&playback, &simulation, 2);
        let generation = match action {
            0 => playback.seek(301).unwrap(),
            1 => playback.play(&replacement, replacement_format).unwrap(),
            _ => {
                playback.request_close();
                playback.snapshot().generation
            }
        };
        drop(gate);
        if action == 2 {
            // Output-stop and decoder completion can precede final owner close.
            // Wait for the terminal state instead of racing its publication.
            let closed = until(&playback, |s| {
                s.state == DeviceState::Closed && s.output_stop_acknowledged && s.worker_completed
            });
            assert_eq!(closed.generation, generation);
            assert_eq!(closed.state, DeviceState::Closed);
            assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
        } else {
            first_write(&playback, &simulation, 1);
            assert_eq!(playback.snapshot().generation, generation);
            assert_eq!(simulation.attempts.load(Ordering::Acquire), 2);
            let records = simulation.records.lock().unwrap();
            assert!(records[0].released);
            let (frame, bias) = if action == 0 { (301, 0) } else { (0, 1500) };
            assert_eq!(records[1].writes[0][0], oracle(frame, 0, bias));
            assert_eq!(records[1].writes[0][1], oracle(frame, 1, bias));
        }
        playback.join().unwrap();
    }
}

#[test]
fn simultaneous_current_loss_and_default_change_never_auto_reopens() {
    let sandbox = Sandbox::new("device-loss-default-priority");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    let generation = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.notify(3);
    let lost = until(&playback, |s| {
        s.state == DeviceState::DeviceLost && s.output_stop_acknowledged && s.worker_completed
    });
    assert_eq!(lost.generation, generation);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert_eq!(
        lost.failure,
        Some(DeviceFailure::Native(NativeError::DeviceLost))
    );
    playback.join().unwrap();
}

#[test]
fn physical_buffers_larger_than_conversion_chunks_are_byte_admitted_and_drained() {
    for (mode, rate, buffer) in [
        (OutputMode::Shared, 192_000, 9600),
        (OutputMode::Shared, 384_000, 19200),
        (OutputMode::Exclusive, 44_100, 9600),
    ] {
        let sandbox = Sandbox::new("device-large-physical-buffer");
        let (path, format) = fixture(&sandbox, 3000, 0);
        let simulation = Arc::new(Simulation::default());
        simulation.buffer_frames.store(buffer, Ordering::Release);
        *simulation.target.lock().unwrap() = Some(AudioFormat::float32(rate, 2, 3));
        let mut playback = player(&simulation, request(mode, EndpointPolicy::Default));
        playback.play(&path, format).unwrap();
        first_write(&playback, &simulation, 0);
        let start = Instant::now();
        let ended = loop {
            let s = playback.snapshot();
            assert_ne!(s.state, DeviceState::Error, "{s:?}");
            if s.state == DeviceState::Ended && s.output_stop_acknowledged {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{s:?}");
            simulation.consume(buffer);
            thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(ended.position_frames, 3000);
        let records = simulation.records.lock().unwrap();
        assert!(records[0].released);
        assert_eq!(records[0].padding, 0);
        assert_eq!(records[0].writes[0].len(), buffer as usize * 2);
        drop(records);
        playback.join().unwrap();
    }
}

#[test]
fn physical_buffer_over_staging_byte_limit_fails_before_source_publication() {
    let sandbox = Sandbox::new("device-physical-byte-limit");
    let (path, format) = fixture(&sandbox, 1000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation
        .buffer_frames
        .store((OUTPUT_BYTES / 8 + 1) as u32, Ordering::Release);
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let failed = until(&playback, |s| {
        s.state == DeviceState::Error && s.output_stop_acknowledged && s.worker_completed
    });
    assert_eq!(failed.failure, Some(DeviceFailure::Transport));
    assert_eq!(failed.submitted_content_frames, 0);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn gain_change_mutes_prepared_queue_on_next_native_submission() {
    let sandbox = Sandbox::new("device-queued-gain");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    playback.set_gain(0.0).unwrap();
    // Already submitted native PCM cannot be retroactively muted. Prepared
    // queued PCM uses the current render gain without reopening or reallocating.
    assert!(
        simulation.records.lock().unwrap()[0].writes[0]
            .iter()
            .any(|v| *v != 0.0)
    );
    let generation = playback.snapshot().generation;
    simulation.consume(BUFFER);
    until(&playback, |_| simulation.writes(0) > 1);
    assert!(
        simulation.records.lock().unwrap()[0].writes[1]
            .iter()
            .all(|v| *v == 0.0)
    );
    assert_eq!(playback.snapshot().generation, generation);
    playback.set_gain(0.5).unwrap();
    simulation.consume(BUFFER);
    until(&playback, |_| simulation.writes(0) > 2);
    for (channel, sample) in simulation.records.lock().unwrap()[0].writes[2][..2]
        .iter()
        .enumerate()
    {
        assert_eq!(*sample, oracle(256, channel, 0) * 0.5);
    }
    playback.join().unwrap();
}

#[test]
fn accumulated_nonzero_shared_pcm_fills_2400_frame_device_without_padding_each_chunk() {
    let sandbox = Sandbox::new("device-actual-queue-reserve");
    let (path, format) = fixture(&sandbox, 8000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2400, Ordering::Release);
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    assert_eq!(simulation.records.lock().unwrap()[0].writes[0].len(), 4800);
    until(&playback, |s| s.worker_completed);
    let start = Instant::now();
    let ended = loop {
        let s = playback.snapshot();
        if s.state == DeviceState::Ended && s.output_stop_acknowledged {
            break s;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{s:?}");
        simulation.consume(1200);
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(ended.position_frames, 8000);
    assert_eq!(ended.starvation_frames, 0);
    assert_eq!(ended.padding_frames, 0);
    assert_eq!(ended.silent_frames, 0);
    let records = simulation.records.lock().unwrap();
    let captured: Vec<f32> = records[0].writes.iter().flatten().copied().collect();
    assert_eq!(captured.len(), 16_000);
    for frame in 0..8000 {
        for channel in 0..2 {
            assert_eq!(
                captured[frame * 2 + channel],
                oracle(frame as u64, channel, 0)
            );
        }
    }
    drop(records);
    playback.join().unwrap();
}

#[test]
fn finite_float_source_headroom_survives_preparation_until_current_gain_in_all_formats() {
    for target in gain_target_formats() {
        let sandbox = Sandbox::new("device-finite-float-headroom");
        let (path, source) = finite_float_fixture(&sandbox);
        let simulation = Arc::new(Simulation::default());
        *simulation.target.lock().unwrap() = Some(target);
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        playback.set_gain(0.5).unwrap();
        playback.play(&path, source).unwrap();
        first_write(&playback, &simulation, 0);
        let captured = simulation.records.lock().unwrap()[0].raw_writes[0].clone();
        let samples = unpack_native(&captured, target);
        assert_eq!(samples.len(), 34, "{target:?}");
        for (index, actual) in samples.into_iter().enumerate() {
            let input = [-2.0, 2.0, -1.5, 1.5][index % 4];
            assert_eq!(
                actual,
                expected_native(input, 0.5, target),
                "{target:?}: {index}"
            );
        }
        simulation.consume(17);
        let ended = until(&playback, |s| {
            s.state == DeviceState::Ended && s.output_stop_acknowledged && s.worker_completed
        });
        assert_eq!(ended.position_frames, 17);
        assert_eq!(ended.submitted_content_frames, 17);
        assert_eq!(ended.starvation_frames, 0);
        assert_eq!(ended.padding_frames, 0);
        assert_eq!(ended.failure, None);
        assert!(simulation.records.lock().unwrap()[0].released);
        playback.join().unwrap();
    }
}

#[test]
fn prepared_queue_uses_current_gain_once_for_every_native_sample_format() {
    for target in gain_target_formats() {
        let sandbox = Sandbox::new("device-queued-gain-all-formats");
        let (path, source) = fixture(&sandbox, 20_000, 0);
        let simulation = Arc::new(Simulation::default());
        *simulation.target.lock().unwrap() = Some(target);
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        playback.set_gain(1.0).unwrap();
        let generation = playback.play(&path, source).unwrap();
        first_write(&playback, &simulation, 0);
        for (submission, gain) in [1.0_f32, 0.0, 0.5, 1.0].into_iter().enumerate() {
            if submission != 0 {
                playback.set_gain(gain).unwrap();
                simulation.consume(BUFFER);
                until(&playback, |_| simulation.writes(0) > submission);
            }
            let captured = simulation.records.lock().unwrap()[0].raw_writes[submission].clone();
            if gain == 0.0 {
                assert!(captured.iter().all(|byte| *byte == 0), "{target:?}");
            }
            let actual = unpack_native(&captured, target);
            assert_eq!(actual.len(), BUFFER as usize * 2);
            for (index, actual) in actual.into_iter().enumerate() {
                let frame = submission as u64 * u64::from(BUFFER) + index as u64 / 2;
                let input = f64::from(oracle(frame, index % 2, 0));
                assert_eq!(
                    actual,
                    expected_native(input, f64::from(gain), target),
                    "{target:?}, gain {gain}, source frame {frame}, channel {}",
                    index % 2
                );
            }
        }
        let latest = until(&playback, |s| {
            s.submitted_content_frames >= u64::from(BUFFER) * 4
        });
        assert_eq!(latest.generation, generation);
        assert_eq!(latest.starvation_frames, 0);
        assert_eq!(latest.padding_frames, 0);
        assert_eq!(latest.silent_frames, 0);
        assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
        // The first native submission retains its original gain; prepared
        // content uses the latest gain without modifying retained queue bytes.
        let first = simulation.records.lock().unwrap()[0].raw_writes[0].clone();
        assert_eq!(
            unpack_native(&first, target)[0],
            expected_native(f64::from(oracle(0, 0, 0)), 1.0, target)
        );
        playback.join().unwrap();
    }
}

#[path = "device_duration_tests.rs"]
mod duration;

#[path = "device_preparation_tests.rs"]
mod preparation;

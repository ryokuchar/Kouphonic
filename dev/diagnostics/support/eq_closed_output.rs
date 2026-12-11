//! Deterministic endpoint only. Decoder, provider, SQL authority and facade are
//! actual root production code. These clocks are not hardware/performance evidence.
use super::{
    pcm,
    playback::{output_policy as policy, session as s, typed_transport as t},
    settings::audio::{AudioMode, AudioSettings},
};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
#[derive(Default)]
pub struct Signal {
    flag: Mutex<bool>,
    wake: Condvar,
}
impl t::Wake for Signal {
    fn wake(&self) -> t::Result<()> {
        *self.flag.lock().unwrap() = true;
        self.wake.notify_all();
        Ok(())
    }
}
impl s::Signal for Signal {
    fn wait(&self, ms: u32) -> t::Result<bool> {
        let mut flag = self.flag.lock().unwrap();
        if !*flag {
            flag = self
                .wake
                .wait_timeout(flag, Duration::from_millis(u64::from(ms)))
                .unwrap()
                .0;
        }
        let value = *flag;
        *flag = false;
        Ok(value)
    }
}
#[derive(Default)]
pub struct Trace {
    pub buffer_frames: AtomicUsize,
    pub target_mask: AtomicUsize,
    pub injected_write_failures: AtomicUsize,
    pub injected_clock_failures: AtomicUsize,
    pub injected_notifications: AtomicUsize,
    pub fail_first_write: AtomicBool,
    pub fail_write_after: AtomicUsize,
    pub fail_clock_after: AtomicUsize,
    pub notification_after: AtomicUsize,
    pub sessions: Mutex<Vec<Arc<Mutex<Stats>>>>,
    pub active: AtomicUsize,
    pub hold: AtomicBool,
    // Optional generated-fixture clock offset; existing controls retain zero.
    pub hold_origin: AtomicUsize,
    pub entered: AtomicBool,
    pub release: AtomicBool,
    pub hold_setup: AtomicBool,
    pub setup_entered: AtomicBool,
}
pub struct Release(pub Arc<Trace>);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.release.store(true, Ordering::Release);
    }
}
pub struct Stats {
    pub halts: usize,
    pub starts: usize,
    pub writes: Vec<(u64, usize)>,
    pub submitted: u64,
    pub consumed: u64,
    pub samples: Vec<f64>,
    pub started: bool,
    pub closed: bool,
    pub revision: u64,
    pub precision: pcm::Precision,
}
pub struct Factory {
    pub trace: Arc<Trace>,
    pub generation: u64,
}
pub fn signals() -> s::Signals {
    s::Signals {
        decoder: Arc::new(Signal::default()),
        output: Arc::new(Signal::default()),
    }
}
pub struct Device {
    channels: usize,
    buffer_frames: usize,
    trace: Arc<Trace>,
    stats: Arc<Mutex<Stats>>,
    index: usize,
    owner: thread::ThreadId,
}
impl Device {
    fn check(&self) {
        assert_eq!(self.owner, thread::current().id());
    }
}
impl t::Device for Device {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.check();
        let stats = self.stats.lock().unwrap();
        let fail = self.trace.fail_clock_after.load(Ordering::Acquire);
        if fail != 0 && stats.submitted >= fail as u64 {
            self.trace
                .injected_clock_failures
                .fetch_add(1, Ordering::AcqRel);
            return Err(t::Error::Clock);
        }
        Ok((stats.consumed, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        self.check();
        let mut stats = self.stats.lock().unwrap();
        let fail = self.trace.fail_write_after.load(Ordering::Acquire);
        if self.trace.fail_first_write.load(Ordering::Acquire)
            || (fail != 0 && stats.writes.len() >= fail)
        {
            self.trace
                .injected_write_failures
                .fetch_add(1, Ordering::AcqRel);
            return Err(t::Error::WriteFailed);
        }
        let start = stats.submitted;
        assert!(stats.writes.len() < stats.writes.capacity());
        stats.writes.push((start, frames));
        assert_eq!(bytes.len(), frames * self.channels * 8);
        assert!(stats.submitted - stats.consumed + frames as u64 <= self.buffer_frames as u64);
        assert!(stats.samples.len() + bytes.len() / 8 <= stats.samples.capacity());
        for b in bytes.as_chunks::<8>().0 {
            stats.samples.push(f64::from_le_bytes(*b));
        }
        stats.submitted += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.check();
        self.stats.lock().unwrap().halts += 1;
        if self.index == 0 && self.trace.hold.load(Ordering::Acquire) {
            self.trace.entered.store(true, Ordering::Release);
            while !self.trace.release.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
            let mut stats = self.stats.lock().unwrap();
            stats.consumed =
                (self.trace.hold_origin.load(Ordering::Acquire) as u64 + 24).min(stats.submitted);
        }
        Ok(())
    }
}
impl s::Output for Device {
    fn start(&mut self) -> t::Result<()> {
        self.check();
        self.stats.lock().unwrap().started = true;
        self.stats.lock().unwrap().starts += 1;
        Ok(())
    }
    fn available(&mut self) -> t::Result<usize> {
        self.check();
        let stats = self.stats.lock().unwrap();
        Ok(self.buffer_frames - (stats.submitted - stats.consumed) as usize)
    }
    fn wait(&mut self, _: u32) -> t::Result<bool> {
        self.check();
        thread::sleep(Duration::from_millis(1));
        let mut stats = self.stats.lock().unwrap();
        if stats.started {
            let ceiling = if self.index == 0 && self.trace.hold.load(Ordering::Acquire) {
                self.trace.hold_origin.load(Ordering::Acquire) as u64 + 16
            } else {
                u64::MAX
            };
            let quantum = if self.buffer_frames > 64 { 16 } else { 4 };
            stats.consumed = (stats.consumed + quantum).min(stats.submitted).min(ceiling);
            let notification_after = self.trace.notification_after.load(Ordering::Acquire);
            if notification_after != 0 && stats.consumed >= notification_after as u64 {
                self.trace.notification_after.store(0, Ordering::Release);
                self.trace
                    .injected_notifications
                    .fetch_add(1, Ordering::AcqRel);
                return Err(t::Error::DeviceChanged);
            }
        }
        Ok(true)
    }
    fn close(self) -> t::Result<()> {
        self.check();
        assert!(!self.stats.lock().unwrap().closed);
        self.stats.lock().unwrap().closed = true;
        assert_eq!(self.trace.active.fetch_sub(1, Ordering::AcqRel), 1);
        Ok(())
    }
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        let fail = |primary| s::OpenFailure {
            primary,
            cleanup: None,
            close: None,
        };
        if self.trace.hold_setup.load(Ordering::Acquire) {
            self.trace.setup_entered.store(true, Ordering::Release);
            while !self.trace.release.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        }
        if cancel.requested() {
            return Err(fail(s::Fault::Transport(t::Error::Canceled)));
        }
        if settings.config.mode == AudioMode::Exclusive {
            return Err(fail(s::Fault::Policy(
                policy::Error::NoSupportedCandidate { probes: 1 },
            )));
        }
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "synthetic output".into(),
                generation: self.generation,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            settings.config.negotiation().unwrap().1,
            policy::Tuple::new(
                48000,
                match self.trace.target_mask.load(Ordering::Acquire) {
                    0 => spec.layout.mask(),
                    mask => mask as u32,
                },
                pcm::Encoding::Float64,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap();
        assert_eq!(
            self.trace.active.fetch_add(1, Ordering::AcqRel),
            0,
            "Original output must close before successor opens"
        );
        let stats = Arc::new(Mutex::new(Stats {
            halts: 0,
            starts: 0,
            // The unknown-total MP3 control submits over 9000 four-frame writes.
            // Reserve its finite trace before render; never grow on write.
            writes: Vec::with_capacity(16384),
            submitted: 0,
            consumed: 0,
            samples: Vec::with_capacity(262144),
            started: false,
            closed: false,
            revision: settings.revision,
            precision: decision.processing_precision,
        }));
        let mut sessions = self.trace.sessions.lock().unwrap();
        let index = sessions.len();
        sessions.push(stats.clone());
        drop(sessions);
        let buffer_frames = self.trace.buffer_frames.load(Ordering::Acquire).max(64);
        Ok(s::Opened {
            device: Device {
                channels: decision.wire.tuple().layout().channels(),
                buffer_frames,
                trace: self.trace,
                stats,
                index,
                owner: thread::current().id(),
            },
            decision,
            buffer_frames,
            period_frames: 16,
        })
    }
}

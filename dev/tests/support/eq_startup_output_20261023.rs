//! GPL-3.0-only. Deterministic silent endpoint; original SQL/provider/decoder.
//! Generated clock credit is qualitative test evidence, never native timing.
use super::*;
use crate::playback::{output_policy as policy, session as s, typed_transport as t};
pub(super) struct Factory {
    pub generation: u64,
    pub wake: Arc<dyn s::Signal>,
    pub endpoint: &'static str,
    pub scenario: Option<Arc<crate::application::startup_probe::Scenario>>,
}
pub(super) struct Device {
    submitted: u64,
    consumed: u64,
    started: bool,
    wake: Arc<dyn s::Signal>,
    scenario: Option<Arc<crate::application::startup_probe::Scenario>>,
    owner: std::thread::ThreadId,
}
impl Device {
    fn check(&self) {
        assert_eq!(self.owner, std::thread::current().id());
    }
}
impl t::Device for Device {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.check();
        Ok((self.consumed, 48000))
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> t::Result<()> {
        self.check();
        assert_eq!(bytes.len(), n * 8);
        assert!(bytes.iter().all(|b| *b == 0));
        assert!(self.submitted - self.consumed + n as u64 <= 2400);
        self.submitted += n as u64;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.check();
        self.started = false;
        Ok(())
    }
}
impl s::Output for Device {
    fn start(&mut self) -> t::Result<()> {
        self.check();
        self.started = true;
        Ok(())
    }
    fn available(&mut self) -> t::Result<usize> {
        self.check();
        Ok(2400 - (self.submitted - self.consumed) as usize)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.check();
        // A running output has independent period wakes, including while the
        // decoder has no successor work. An infinite notification-only wait
        // would freeze this synthetic clock one period before an isolated EOF.
        // This bounded qualitative clock is not a native timing measurement.
        let signaled = self.wake.wait(if self.started { ms.min(1) } else { ms })?;
        if self.started {
            let ceiling = self.scenario.as_ref().map_or(u64::MAX, |scenario| {
                scenario.clock_ceiling.load(std::sync::atomic::Ordering::Acquire)
            });
            self.consumed = (self.consumed + 480).min(self.submitted).min(ceiling);
            Ok(true)
        } else {
            Ok(signaled)
        }
    }
    fn close(self) -> t::Result<()> {
        self.check();
        Ok(())
    }
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn open(
        self,
        spec: crate::pcm::StreamSpec,
        settings: settings::audio::AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        let fail = |e| s::OpenFailure {
            primary: s::Fault::Transport(e),
            cleanup: None,
            close: None,
        };
        if cancel.requested() {
            return Err(fail(t::Error::Canceled));
        }
        let (mode, preferences) = settings
            .config
            .negotiation()
            .map_err(|_| fail(t::Error::Invariant))?;
        assert_eq!(mode, policy::Mode::Shared);
        let tuple = policy::Tuple::new(
            48000,
            3,
            crate::pcm::Encoding::Float32,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: self.endpoint.into(),
                generation: self.generation,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            preferences,
            tuple.wire(),
        )
        .unwrap();
        let invalid_geometry = self.scenario.as_ref().is_some_and(|scenario| {
            scenario.invalid_output_geometry.load(Ordering::Acquire)
        });
        Ok(s::Opened {
            device: Device {
                submitted: 0,
                consumed: 0,
                started: false,
                wake: self.wake,
                scenario: self.scenario,
                owner: std::thread::current().id(),
            },
            decision,
            period_frames: if invalid_geometry { 0 } else { 480 },
            buffer_frames: 2400,
        })
    }
}

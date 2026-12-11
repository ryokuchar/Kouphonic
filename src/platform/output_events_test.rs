//! Explicit integration/unit-test type erasure for deterministic endpoints. The native path is
//! the same notification adapter; the application retains its real engine.
use super::*;
use crate::{pcm, settings::audio::AudioSettings};
trait Endpoint: t::Device {
    #[cfg(test)]
    fn test_worker_probe(&self) -> Option<std::sync::Arc<t::diagnostic_events::EventLog>>;
    #[cfg(test)]
    fn test_transport_resources(&mut self, limits: t::Limits, native_bytes: usize);
    #[cfg(test)]
    fn test_initial_dsp_permitted(&self) -> bool;
    #[cfg(test)]
    fn test_startup_observe(&mut self, stage: s::StartupObservation);
    fn start(&mut self) -> t::Result<()>;
    fn available(&mut self) -> t::Result<usize>;
    fn wait(&mut self, ms: u32) -> t::Result<bool>;
    fn close(self: Box<Self>) -> t::Result<()>;
}
impl<D: s::Output> Endpoint for D {
    #[cfg(test)]
    fn test_worker_probe(&self) -> Option<std::sync::Arc<t::diagnostic_events::EventLog>> {
        s::Output::test_worker_probe(self)
    }
    #[cfg(test)]
    fn test_transport_resources(&mut self, limits: t::Limits, native_bytes: usize) {
        s::Output::test_transport_resources(self, limits, native_bytes)
    }
    #[cfg(test)]
    fn test_initial_dsp_permitted(&self) -> bool {
        s::Output::test_initial_dsp_permitted(self)
    }
    #[cfg(test)]
    fn test_startup_observe(&mut self, stage: s::StartupObservation) {
        s::Output::test_startup_observe(self, stage)
    }
    fn start(&mut self) -> t::Result<()> {
        s::Output::start(self)
    }
    fn available(&mut self) -> t::Result<usize> {
        s::Output::available(self)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        s::Output::wait(self, ms)
    }
    fn close(self: Box<Self>) -> t::Result<()> {
        s::Output::close(*self)
    }
}
type Plan = fn(
    &crate::playback::output_policy::Decision,
    crate::playback::output_policy::Source,
    &kouphonic_decoder_core::Cancellation,
) -> s::Result<crate::playback::output_policy::Decision>;
struct PlanEntry {
    serial: u64,
    endpoint: crate::playback::output_policy::EndpointKey,
    plan: Plan,
    owner: std::sync::Weak<SuccessorPlans>,
}
static PLANS: std::sync::Mutex<Vec<PlanEntry>> = std::sync::Mutex::new(Vec::new());
static NEXT_PLAN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Test fixture ownership of immutable planner facts. A successor decision can
/// be requested after its original output Device has actually closed. Retain
/// no device/event/source payload here; retire only with the fixture/factory.
#[derive(Default)]
pub struct SuccessorPlans {
    serials: std::sync::Mutex<Vec<u64>>,
    completed: std::sync::atomic::AtomicUsize,
}
impl SuccessorPlans {
    pub fn completed_calls(&self) -> usize {
        self.completed.load(Ordering::Acquire)
    }
}
impl Drop for SuccessorPlans {
    fn drop(&mut self) {
        let serials = self.serials.get_mut().unwrap();
        PLANS
            .lock()
            .unwrap()
            .retain(|p| !serials.contains(&p.serial));
    }
}
pub struct Device(Box<dyn Endpoint>, Option<std::sync::Arc<SuccessorPlans>>);
impl t::Device for Device {
    #[cfg(test)]
    fn test_pre_eq(
        &mut self,
        meta: pcm::BlockMeta,
        offset: usize,
        frames: usize,
        samples: pcm::PreparedView<'_>,
    ) {
        self.0.test_pre_eq(meta, offset, frames, samples)
    }
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.0.clock()
    }
    fn write(&mut self, n: usize, b: &[u8]) -> t::Result<()> {
        self.0.write(n, b)
    }
    fn halt(&mut self) -> t::Result<()> {
        self.0.halt()
    }
}
impl s::Output for Device {
    #[cfg(test)]
    fn test_worker_probe(&self) -> Option<std::sync::Arc<t::diagnostic_events::EventLog>> {
        self.0.test_worker_probe()
    }
    #[cfg(test)]
    fn test_transport_resources(&mut self, limits: t::Limits, native_bytes: usize) {
        self.0.test_transport_resources(limits, native_bytes)
    }
    #[cfg(test)]
    fn test_initial_dsp_permitted(&self) -> bool {
        self.0.test_initial_dsp_permitted()
    }
    #[cfg(test)]
    fn test_startup_observe(&mut self, stage: s::StartupObservation) {
        self.0.test_startup_observe(stage)
    }
    fn start(&mut self) -> t::Result<()> {
        self.0.start()
    }
    fn available(&mut self) -> t::Result<usize> {
        self.0.available()
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.0.wait(ms)
    }
    fn close(self) -> t::Result<()> {
        self.0.close()
    }
}
type Open = Box<
    dyn FnOnce(
            pcm::StreamSpec,
            AudioSettings,
            &s::Cancellation,
        ) -> Result<s::Opened<Device>, s::OpenFailure>
        + Send,
>;
pub struct Factory(Open);
impl Factory {
    pub fn wrap<F: s::OutputFactory>(factory: F) -> Self {
        Self(Box::new(move |spec, settings, cancel| {
            let o = factory.open(spec, settings, cancel)?;
            Ok(s::Opened {
                device: Device(Box::new(o.device), None),
                decision: o.decision,
                buffer_frames: o.buffer_frames,
                period_frames: o.period_frames,
            })
        }))
    }
    /// Opt-in deterministic fixture preserving its static planner after erasure.
    /// The exact endpoint+generation is registered through the original fixture
    /// owner, including planning after output release. Conflicting owners fail.
    pub fn wrap_with_successor_plan<F: s::OutputFactory>(
        factory: F,
        retention: std::sync::Arc<SuccessorPlans>,
    ) -> Self {
        Self(Box::new(move |spec, settings, cancel| {
            let o = factory.open(spec, settings, cancel)?;
            let serial = NEXT_PLAN.fetch_add(1, Ordering::Relaxed);
            let mut plans = PLANS.lock().unwrap();
            if serial == 0 || plans.iter().any(|p| p.endpoint == o.decision.endpoint) {
                drop(plans);
                let close = s::Output::close(o.device).err();
                return Err(s::OpenFailure {
                    primary: t::Error::Invariant.into(),
                    cleanup: None,
                    close,
                });
            }
            plans.push(PlanEntry {
                serial,
                endpoint: o.decision.endpoint.clone(),
                plan: F::successor_plan,
                owner: std::sync::Arc::downgrade(&retention),
            });
            drop(plans);
            retention.serials.lock().unwrap().push(serial);
            Ok(s::Opened {
                device: Device(Box::new(o.device), Some(retention)),
                decision: o.decision,
                buffer_frames: o.buffer_frames,
                period_frames: o.period_frames,
            })
        }))
    }
    pub fn new(endpoint: Option<String>, generation: u64) -> t::Result<(Self, s::Signals)> {
        let (_, signals) = NativeFactory::new(endpoint, generation)?;
        // Tests can reuse the wait signals, but an omitted fake factory must
        // never open the machine's default endpoint.
        let refuse = Self(Box::new(|_, _, cancel| {
            Err(s::OpenFailure {
                primary: if cancel.requested() {
                    t::Error::Canceled.into()
                } else {
                    s::Fault::InvalidRequest
                },
                cleanup: None,
                close: None,
            })
        }));
        Ok((refuse, signals))
    }
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn successor_plan(
        previous: &crate::playback::output_policy::Decision,
        source: crate::playback::output_policy::Source,
        cancel: &kouphonic_decoder_core::Cancellation,
    ) -> s::Result<crate::playback::output_policy::Decision> {
        let plan = PLANS
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.endpoint == previous.endpoint)
            .map(|p| (p.plan, p.owner.upgrade()));
        if previous.endpoint.id.starts_with("synthetic tuple-notice-") {
            eprintln!(
                "TEST_STATIC_PLAN generation={} found={}",
                previous.endpoint.generation,
                plan.is_some()
            );
        }
        if let Some((plan, owner)) = plan {
            let owner = owner.ok_or(t::Error::Invariant)?;
            let result = plan(previous, source, cancel);
            if previous.endpoint.id.starts_with("synthetic tuple-notice-") {
                eprintln!(
                    "TEST_STATIC_PLAN_RESULT generation={} source_rate={} wire_rate={} error={:?}",
                    previous.endpoint.generation,
                    source.rate,
                    previous.wire.tuple().rate(),
                    result.as_ref().err()
                );
            }
            owner.completed.fetch_add(1, Ordering::Release);
            return result;
        }
        previous
            .successor(source)
            .map_err(|_| t::Error::IncompatibleTuple.into())
    }

    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        self.0(spec, settings, cancel)
    }
}

//! Real COM setup owner. Query, every fresh client, render and close stay on the
//! original output thread. No fallback between Shared and Exclusive.
use super::*;
use crate::platform::{
    output_query::QueryEndpoint,
    typed_audio::{ControlEvent, NativeOutput, Opening},
};
/// Conservative read-only eligibility observation for finite native diagnostics.
/// A zero count is momentary and does not guarantee later Exclusive acquisition.
pub fn active_sessions(endpoint: Option<&str>, generation: u64) -> Result<(String, u32)> {
    let mut query = QueryEndpoint::open(endpoint, generation)
        .map_err(|e| Fault::Policy(policy::Error::Native(e)))?;
    let wire = query.mix_format().map_err(|e| match e {
        crate::platform::output_query::QueryError::Native(e) => Fault::Policy(policy::Error::Native(e)),
        crate::platform::output_query::QueryError::Format(e) => Fault::Policy(e),
    })?;
    let source = policy::Source { rate: wire.tuple().rate(), layout: wire.tuple().layout(), native: pcm::NativeSample::F32 };
    let decision = policy::shared_decision(query.key().clone(), source, policy::Preferences::default(), wire)?;
    let active = Opening::active_sessions(&decision)?;
    Ok((decision.endpoint.id, active))
}
impl Signal for ControlEvent {
    fn wait(&self, ms: u32) -> t::Result<bool> {
        ControlEvent::wait(self, ms)
    }
}
pub struct Factory {
    endpoint: Option<String>,
    generation: u64,
    control: ControlEvent,
}
impl Factory {
    pub fn new(endpoint: Option<String>, generation: u64) -> t::Result<(Self, Signals)> {
        let decoder = ControlEvent::new()?;
        let output = ControlEvent::new()?;
        Ok((
            Self {
                endpoint,
                generation,
                control: output.clone(),
            },
            Signals {
                decoder: Arc::new(decoder),
                output: Arc::new(output),
            },
        ))
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/support/output_opening_controls_20261109.rs"]
mod opening_controls;
pub struct Device {
    output: NativeOutput,
    control: ControlEvent,
}
impl t::Device for Device {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        t::Device::clock(&mut self.output)
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> t::Result<()> {
        t::Device::write(&mut self.output, n, bytes)
    }
    fn halt(&mut self) -> t::Result<()> {
        t::Device::halt(&mut self.output)
    }
}
impl Output for Device {
    fn start(&mut self) -> t::Result<()> {
        self.output.start()
    }
    fn available(&mut self) -> t::Result<usize> {
        self.output.available()
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.output.wait(Some(&self.control), ms)
    }
    fn close(self) -> t::Result<()> {
        self.output.close()
    }
}
fn failure(primary: impl Into<Fault>) -> OpenFailure {
    OpenFailure {
        primary: primary.into(),
        cleanup: None,
        close: None,
    }
}
// Setup only. The callback check is a bounded atomic read; it neither performs
// COM work nor changes user cancellation. A policy cancellation caused by the
// notification keeps its DeviceChanged identity rather than becoming user Stop.
struct OpeningControl<'a, C> {
    policy: policy::Control<'a>,
    cancel: &'a Cancellation,
    current: C,
}
impl<C: Fn() -> t::Result<()>> OpeningControl<'_, C> {
    fn check(&self) -> t::Result<()> {
        if self.cancel.requested() {
            Err(t::Error::Canceled)
        } else {
            (self.current)()
        }
    }
    fn result<T>(
        &self,
        result: std::result::Result<T, policy::Error>,
    ) -> std::result::Result<T, OpenFailure> {
        match result {
            Err(policy::Error::Canceled { .. }) if !self.cancel.requested() => {
                self.check().map_err(failure)?;
                result.map_err(failure)
            }
            _ => result.map_err(failure),
        }
    }
}
impl<C: Fn() -> t::Result<()>> policy::SearchControl for OpeningControl<'_, C> {
    fn elapsed(&self) -> std::time::Duration {
        policy::SearchControl::elapsed(&self.policy)
    }
    fn canceled(&self) -> bool {
        self.check().is_err()
    }
}
impl OutputFactory for Factory {
    type Device = Device;
    fn successor_plan(
        previous: &policy::Decision,
        source: policy::Source,
        cancel: &decoder_core::Cancellation,
    ) -> Result<policy::Decision> {
        if previous.mode == policy::Mode::Shared {
            return policy::shared_decision(
                previous.endpoint.clone(),
                source,
                previous.requested,
                previous.wire,
            )
            .map_err(Into::into);
        }
        let control = policy::Control::new(cancel.flag());
        let mut query =
            QueryEndpoint::open(Some(&previous.endpoint.id), previous.endpoint.generation)
                .map_err(|e| Fault::Policy(policy::Error::Native(e)))?;
        let mut search = policy::Search::with_hints(
            previous.endpoint.clone(),
            source,
            previous.requested,
            policy::Budget::default(),
            &[previous.wire],
        )?;
        let decision = search.next_supported(&mut query, &control)?;
        if decision.wire != previous.wire {
            return Err(t::Error::IncompatibleTuple.into());
        }
        // The already initialized output proves Initialize for this exact wire;
        // no second Exclusive stream or Initialize is attempted by this query.
        Ok(decision)
    }
    fn open(
        mut self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &Cancellation,
    ) -> std::result::Result<Opened<Device>, OpenFailure> {
        let endpoint = self.endpoint.take();
        self.open_checked(spec, settings, cancel, endpoint.as_deref(), || Ok(()))
    }
}
impl Factory {
    // The notification owner resolves Default once, then pins all setup work to
    // that exact opaque ID. A later default change fences, never redirects setup.
    pub(crate) fn open_checked(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &Cancellation,
        endpoint: Option<&str>,
        current: impl Fn() -> t::Result<()>,
    ) -> std::result::Result<Opened<Device>, OpenFailure> {
        let (mode, preferences) = settings
            .config
            .negotiation()
            .map_err(|_| failure(Fault::InvalidRequest))?;
        let budget = policy::Budget::default();
        let control = OpeningControl { policy: policy::Control::new(cancel.flag()), cancel, current };
        control.check().map_err(failure)?;
        let mut query = QueryEndpoint::open(endpoint, self.generation)
            .map_err(|e| failure(policy::Error::Native(e)))?;
        control.check().map_err(failure)?;
        let source = policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        };
        let mut search = if mode == policy::Mode::Exclusive {
            control.check().map_err(failure)?;
            // Observed endpoint geometry seeds candidate generation; it is not
            // Exclusive support/Initialize authority. A format this parser cannot
            // use supplies no hint and does not veto an independently valid
            // Exclusive source tuple. Actual native query failures stay errors.
            let hint = match query.mix_format() {
                Ok(wire) => Some(wire),
                Err(crate::platform::output_query::QueryError::Native(error)) => {
                    return Err(failure(policy::Error::Native(error)));
                }
                Err(crate::platform::output_query::QueryError::Format(_)) => None,
            };
            control.check().map_err(failure)?;
            Some(
                policy::Search::with_hints(
                    query.key().clone(),
                    source,
                    preferences,
                    budget,
                    hint.as_slice(),
                )
                .map_err(failure)?,
            )
        } else {
            None
        };
        let mut retry = None;
        loop {
            let decision = if let Some(search) = &mut search {
                if retry.is_none() {
                    control.result(search.next_supported(&mut query, &control))?;
                }
                control.result(search.initialization_candidate(query.key(), &control))?
            } else {
                control.result(policy::query_shared(&mut query, source, preferences, budget, &control))?
            };
            control.check().map_err(failure)?;
            // Explicit production Exclusive intent uses the actual driver
            // acquisition result. Session enumeration is diagnostic evidence,
            // not proof that Initialize is busy or permission to stop another
            // application. Native validation retains its noninterference skip.
            // No OS policy, endpoint volume or other session is changed here.
            let acquired = Opening::acquire(decision.clone()).map_err(failure)?;
            let duration = retry.take();
            control.check().map_err(failure)?;
            let opened = acquired.initialize_checked(duration, || control.check());
            match opened {
                Ok(output) => {
                    let info = output.info();
                    let admitted = if let Some(search) = &mut search {
                        search
                            .initialization_result(
                                policy::InitResult::Initialized {
                                    period_hns: info.period_hns,
                                },
                                &control,
                            )
                            .map(|_| ())
                    } else if cancel.requested() {
                        Err(policy::Error::Canceled {
                            cursor: None,
                            probes: 1,
                        })
                    } else {
                        Ok(())
                    };
                    if let Err(failed) = control.result(admitted) {
                        return Err(OpenFailure {
                            primary: failed.primary,
                            cleanup: output.close().err(),
                            close: None,
                        });
                    }
                    // Shared Initialize's hnsPeriodicity argument is zero; it
                    // is not the scheduling observation from GetDevicePeriod.
                    let scheduling_hns = if mode == policy::Mode::Shared {
                        info.default_period_hns
                    } else {
                        info.period_hns
                    };
                    let period = (u64::try_from(scheduling_hns)
                        .ok()
                        .and_then(|n| n.checked_mul(u64::from(decision.wire.tuple().rate())))
                        .map(|n| n.div_ceil(10_000_000))
                        .and_then(|n| usize::try_from(n).ok()))
                    .filter(|n| *n > 0);
                    let Some(period_frames) = period else {
                        return Err(OpenFailure {
                            primary: Fault::Transport(t::Error::Capacity),
                            cleanup: output.close().err(),
                            close: None,
                        });
                    };
                    return Ok(Opened {
                        device: Device {
                            output,
                            control: self.control,
                        },
                        decision,
                        buffer_frames: info.buffer_frames,
                        period_frames,
                    });
                }
                Err(open) => {
                    if open.cleanup.is_some() {
                        return Err(OpenFailure {
                            primary: Fault::Transport(open.primary),
                            cleanup: open.cleanup,
                            close: None,
                        });
                    }
                    let Some(search) = &mut search else {
                        return Err(failure(open.primary));
                    };
                    let Some(primary) = open.initialization else {
                        return Err(failure(open.primary));
                    };
                    match control.result(search
                        .initialization_result(
                            policy::InitResult::Rejected {
                                primary,
                                cleanup: Ok(()),
                            },
                            &control,
                        ))?
                    {
                        policy::InitDisposition::Retry(policy::Retry::NextCandidate) => {}
                        policy::InitDisposition::Retry(policy::Retry::FreshClientSameTuple) => {
                            retry = Some(
                                NativeOutput::aligned_duration(
                                    open.aligned_frames
                                        .ok_or_else(|| failure(t::Error::Capacity))?,
                                    decision.wire.tuple().rate(),
                                )
                                .map_err(failure)?,
                            );
                        }
                        policy::InitDisposition::Ready(_) => {
                            return Err(failure(t::Error::Invariant));
                        }
                    }
                }
            }
        }
    }
}

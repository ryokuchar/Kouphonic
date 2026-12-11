//! Control/decoder-side reservation of the original Rust session graph.
//! Application supplies the same bounded ledger/token used by Ready/retirement;
//! this module knows no Application state and grants no native/source authority.
use super::{Arc, t};
use std::num::NonZeroU64;

/// Reserve the physical original row atomically before allocating its token.
/// Busy must leave no third graph/token. Implementations must not panic.
pub(crate) trait Gate: Send + Sync + 'static {
    fn reserve(&self, epoch: NonZeroU64) -> t::Result<Arc<dyn Reservation>>;
}
/// Implement on the existing original session token; Arc unsizing allocates no
/// second payload. A token must retain bound Weak witnesses until last strong
/// graph disappearance, and external original token clones still retain its row.
pub(crate) trait Reservation: Send + Sync + 'static {
    fn epoch(&self) -> NonZeroU64;
    /// Once only, before Port/progress/callback/Renderer publication. This borrows
    /// the exact three original owners; retaining Weak witnesses allocates no
    /// progress payload and must be charged in the original token's backing.
    fn bind_progress(&self, owners: [&Arc<t::dsp::RenderProgress>; 3]) -> t::Result<()>;
    /// Exactly once from the original construction guard, never a render callback.
    /// Abandoned is not OutputRetired. Published still requires the normal exact
    /// output-retirement proof AND final strong disappearance before row release.
    /// A foreign epoch must not mutate/release a different original admission.
    fn construction_finished(&self, epoch: NonZeroU64, outcome: Outcome);
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Abandoned,
    ReadyPublished,
}
/// Stack-only original construction owner, declared before the graph locals.
/// It holds an Arc to the same admission, not an additional bookkeeping payload.
pub(crate) struct Owner {
    token: Option<Arc<dyn Reservation>>,
    bound: bool,
    epoch: NonZeroU64,
}
impl Owner {
    fn reserve(gate: Option<&Arc<dyn Gate>>, epoch: NonZeroU64) -> t::Result<Self> {
        let token = gate.map(|gate| gate.reserve(epoch)).transpose()?;
        let owner = Self {
            token,
            bound: false,
            epoch,
        };
        if owner
            .token
            .as_ref()
            .is_some_and(|token| token.epoch() != epoch)
        {
            return Err(t::Error::Stale);
        }
        Ok(owner)
    }
    pub(crate) fn bind(&mut self, owners: [&Arc<t::dsp::RenderProgress>; 3]) -> t::Result<()> {
        if self.bound {
            return Err(t::Error::Invariant);
        }
        if let Some(token) = &self.token {
            token.bind_progress(owners)?;
        }
        self.bound = true;
        Ok(())
    }
    /// Before an unbound Renderer can escape, move the same original guard to
    /// caller storage outside decode_run's unwind scope. That storage is moved
    /// into DecodeExit and released by finalize only AFTER Renderer destruction.
    /// No second token/Arc payload is allocated, and no render callback into A
    /// is introduced. Bound graphs retain their original Weak-witness protocol.
    pub(crate) fn retain_unbound_for_retirement(
        &mut self,
        slot: &mut Option<Self>,
    ) -> t::Result<()> {
        if self.bound || self.token.is_none() {
            return Ok(());
        }
        if slot.is_some() {
            return Err(t::Error::Invariant);
        }
        *slot = Some(Self {
            token: self.token.take(),
            bound: false,
            epoch: self.epoch,
        });
        Ok(())
    }
    /// Called only after the original Ready send was accepted. A disconnected
    /// receiver/failed send leaves the guard abandoned with all Weak witnesses.
    pub(crate) fn publish_ready(&mut self) {
        if self.bound
            && let Some(token) = self.token.take()
        {
            token.construction_finished(self.epoch, Outcome::ReadyPublished);
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            token.construction_finished(self.epoch, Outcome::Abandoned);
        }
    }
}
/// The production constructor and deterministic controls enter through this same
/// gate. Reservation precedes the first graph allocation in `build`; on error or
/// unwind, its graph locals drop before the original reservation is returned.
pub(crate) fn construct<G, E: From<t::Error>>(
    gate: Option<&Arc<dyn Gate>>,
    epoch: NonZeroU64,
    build: impl FnOnce(&mut Owner) -> Result<G, E>,
) -> Result<(G, Owner), E> {
    let mut owner = Owner::reserve(gate, epoch)?;
    let graph = build(&mut owner)?;
    Ok((graph, owner))
}
/// Inline size of the construction guard, excluding its existing Arc backing.
pub(crate) const CONSTRUCTION_OWNER_INLINE_BYTES: usize = std::mem::size_of::<Owner>();

#[derive(Default)]
pub(crate) struct Registration {
    gate: Option<Arc<dyn Gate>>,
    started: bool,
}
impl Registration {
    pub(super) fn install(&mut self, gate: Arc<dyn Gate>) -> t::Result<()> {
        if let Some(old) = &self.gate {
            return if Arc::ptr_eq(old, &gate) {
                Ok(())
            } else {
                Err(t::Error::Busy)
            };
        }
        if self.started {
            return Err(t::Error::Busy);
        }
        self.gate = Some(gate);
        Ok(())
    }
    pub(super) fn capture(&mut self) -> Option<Arc<dyn Gate>> {
        self.started = true;
        self.gate.clone()
    }
}

/// Invoke from A's resource controls with its REAL shared two-row gate. This
/// exercises the exact T constructor/retirement hooks, not a substitute ledger.
#[cfg(test)]
pub(crate) fn control_unbound_optional_dsp_failure(gate: Arc<dyn Gate>) {
    use super::{DecodeExit, OutputExit, transport_plan::TransportPlan};
    use crate::pcm;
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::atomic::{AtomicU64, Ordering},
    };
    #[derive(Default)]
    struct SoftwareOutput;
    impl t::Device for SoftwareOutput {
        fn clock(&mut self) -> t::Result<(u64, u64)> {
            Ok((0, 48000))
        }
        fn write(&mut self, _: usize, _: &[u8]) -> t::Result<()> {
            panic!("resource control cannot write")
        }
        fn halt(&mut self) -> t::Result<()> {
            Ok(())
        }
    }
    type Graph = (t::Writer, super::RendererOwner, Arc<t::Control>);
    fn build(
        epoch: NonZeroU64,
        original: &mut Owner,
        retained: &mut Option<Owner>,
        entries: &AtomicU64,
    ) -> t::Result<Graph> {
        entries.fetch_add(1, Ordering::Relaxed);
        let tuple = super::policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float32,
            super::policy::HeaderForm::Extensible,
        )
        .map_err(|_| t::Error::Invariant)?;
        let decision = super::policy::shared_decision(
            super::policy::EndpointKey {
                id: "T unbound fallback software output".into(),
                generation: 1,
            },
            super::policy::Source {
                rate: 48000,
                layout: tuple.layout(),
                native: pcm::NativeSample::F64,
            },
            super::policy::Preferences::default(),
            tuple.wire(),
        )
        .map_err(|_| t::Error::Invariant)?;
        let plan = TransportPlan::from_layout(48000, tuple.layout(), tuple.encoding(), 512, 128)
            .map_err(|_| t::Error::Capacity)?;
        let (mut writer, mut renderer, control) = super::RendererOwner::transport(
            &decision,
            t::Fence {
                epoch: epoch.get(),
                device: 1,
                session: 1,
                settings: 1,
            },
            plan.slot_frames(),
            512,
        ).map_err(|fault| match fault {
            super::Fault::Transport(error) => error,
            _ => t::Error::Invariant,
        })?;
        writer.install_incremental_plan(plan)?;
        renderer.enable_incremental(plan)?;
        // Inject the optional reserve_dsp failure before bind. The legitimate
        // ordinary-playback fallback still publishes its original Renderer;
        // there are deliberately no progress witnesses to protect this graph.
        let optional_dsp: t::Result<t::dsp::Port> = Err(t::Error::Capacity);
        assert!(matches!(optional_dsp, Err(t::Error::Capacity)));
        original.retain_unbound_for_retirement(retained)?;
        Ok((writer, renderer, control))
    }
    fn finish(graph: Graph, retained: Option<Owner>, epoch: NonZeroU64, panicked: bool) {
        let (writer, mut renderer, control) = graph;
        control.request(epoch.get() + 1).unwrap();
        renderer.quiesce(&mut SoftwareOutput).unwrap();
        assert_eq!(control.acknowledged(), epoch.get() + 1);
        drop(writer);
        assert_eq!(
            Arc::strong_count(&control),
            2,
            "actual Renderer still retained after decoder completion"
        );
        let decoder = DecodeExit {
            unbound_retirement: retained,
            fault: panicked.then_some(super::Fault::DecoderPanicked),
            cleanup: None,
            retired: !panicked,
        };
        let output = OutputExit {
            fault: None,
            cursor: Default::default(),
            submissions: Default::default(),
            ack: true,
            renderer: Some(renderer),
        };
        let _facts = super::retirement::finalize(decoder, output);
        assert_eq!(
            Arc::strong_count(&control),
            1,
            "original Renderer actually destroyed in finalizer"
        );
    }
    let epoch = |value| NonZeroU64::new(value).unwrap();
    let entries = AtomicU64::new(0);
    let mut first_retained = None;
    let (first, mut first_decoder_guard) = construct(Some(&gate), epoch(701), |owner| {
        build(epoch(701), owner, &mut first_retained, &entries)
    })
    .unwrap();
    first_decoder_guard.publish_ready(); // Unbound cannot fabricate ReadyPublished.
    drop(first_decoder_guard); // Decoder returned; original graph is still live.
    let mut second_retained = None;
    let mut second_graph = None;
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _: t::Result<((), Owner)> = construct(Some(&gate), epoch(702), |owner| {
            second_graph = Some(build(epoch(702), owner, &mut second_retained, &entries)?);
            panic!("injected decoder failure after original unbound Renderer escape");
        });
    }));
    assert!(panic.is_err());
    let mut replacement_retained = None;
    let next = construct(Some(&gate), epoch(703), |owner| {
        build(epoch(703), owner, &mut replacement_retained, &entries)
    });
    assert!(
        matches!(next, Err(t::Error::Busy)),
        "real A gate must retain both unbound graphs after decoder return/unwind"
    );
    assert_eq!(
        entries.load(Ordering::Relaxed),
        2,
        "rejected replacement never enters graph allocation"
    );
    finish(first, first_retained, epoch(701), false);
    let (replacement, mut replacement_guard) = construct(Some(&gate), epoch(703), |owner| {
        build(epoch(703), owner, &mut replacement_retained, &entries)
    })
    .unwrap();
    replacement_guard.publish_ready();
    drop(replacement_guard);
    assert_eq!(entries.load(Ordering::Relaxed), 3);
    finish(
        second_graph.take().unwrap(),
        second_retained,
        epoch(702),
        true,
    );
    finish(replacement, replacement_retained, epoch(703), false);
}

/// Test-only bridge: retain private RendererOwner visibility and run the exact
/// constructor inside the original A row, then return only scalar observations.
#[cfg(all(test, windows))]
pub(crate) fn control_renderer_owner_null(
    gate: Arc<dyn Gate>, epoch: NonZeroU64, decision: &super::policy::Decision,
) -> crate::owner_oom_support::Report {
    use crate::owner_oom_support as oom;
    oom::arm_current();let mut escaped=false;
    let result:super::Result<_>=construct(Some(&gate),epoch, |_| {
        let graph=super::RendererOwner::transport(decision,
            t::Fence{epoch:epoch.get(),device:1,session:1,settings:1},128,512)?;
        escaped=true;Ok(graph)
    });
    assert!(matches!(result,Err(super::Fault::Transport(t::Error::Capacity))));
    assert!(!escaped,"no Renderer/Ready transfer after actual NULL");
    let (thread,report)=oom::take_report();assert_eq!(thread,std::thread::current().id());
    oom::assert_clean(report);report
}

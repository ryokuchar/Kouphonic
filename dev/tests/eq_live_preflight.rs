//! Actual writer/compiler/R/native-write composition; synthetic deterministic output.
//! No hardware, timing, or positive resource-admission qualification.
use super::*;
use crate::{pcm, playback::output_policy as policy, playback::typed_transport as t};
use t::worker::{self, Provider, Source};
#[path = "eq_authenticated_factory.rs"]
pub(crate) mod authenticated_factory;
#[cfg(not(feature = "application-queue-tests"))]
#[path = "eq_live_preflight_boundaries.rs"]
mod boundaries;
#[path = "eq_failed_preflight_continuity.rs"]
mod failed_continuity;
#[path = "eq_resource_closure.rs"]
mod resource_closure;
#[path = "eq_saved_transition_table.rs"]
mod saved_transition_table;
#[path = "eq_unadmitted_shortcuts.rs"]
mod unadmitted_shortcuts;

struct Pin;
impl worker::Lease for Pin {
    fn validate(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
struct Input {
    segment: worker::Segment,
    at: u64,
    data: [f64; 256],
}
impl Source for Input {
    fn decode_generation(&self) -> u64 {
        1
    }
    fn read(&mut self, identity: pcm::Identity) -> Result<worker::Read<'_>, t::SourceFault> {
        assert_eq!(identity, self.segment.identity);
        if self.at == 8192 {
            return Ok(worker::Read::VerifiedEnd { source_end: 8192 });
        }
        let at = self.at;
        self.at += 32;
        Ok(worker::Read::Chunk(crate::processing::Input {
            samples: crate::processing::NativeSamples::F64(pcm::Samples::Interleaved(
                &self.data[..32 * self.segment.spec.layout.channels()],
            )),
            frames: 32,
            source_start: at,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: worker::SourceFence, anchor: u64) -> Result<(), t::SourceFault> {
        self.at = anchor;
        Ok(())
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
struct Factory;
impl Provider for Factory {
    fn validate(&mut self, _: &worker::Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &worker::Segment) -> Result<Box<dyn worker::Lease>, t::SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &worker::Segment,
        _: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(Input {
            segment: segment.clone(),
            at: 0,
            data: [0.125; 256],
        }))
    }
}
struct Output {
    rate: u32,
    frames: u64,
    fail: bool,
}
impl t::Device for Output {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        Ok((self.frames, u64::from(self.rate)))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        if self.fail {
            return Err(t::Error::WriteFailed);
        }
        assert!(!bytes.is_empty());
        self.frames += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        Ok(())
    }
}
struct Rig {
    worker: worker::Worker<Factory>,
    renderer: t::Renderer,
    control: Arc<t::Control>,
    out: Output,
    epoch: u64,
}
struct Retired(u64);
impl EqOutputRetirementProof for Retired {
    fn output_epoch(&self) -> NonZeroU64 {
        NonZeroU64::new(self.0).unwrap()
    }
    fn owner_joined(&self) -> bool {
        true
    }
    fn output_released(&self) -> bool {
        true
    }
    fn sources_retired(&self) -> bool {
        true
    }
    fn cleanup_safe(&self) -> bool {
        true
    }
}
impl Rig {
    fn new(owner: &mut Owner, ctx: &EqCompileContext) -> Self {
        let tuple = policy::Tuple::new(
            ctx.rate,
            ctx.layout.mask(),
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "I deferred fake output".into(),
                generation: ctx.identity.device_generation,
            },
            policy::Source {
                rate: ctx.rate,
                layout: ctx.layout,
                native: pcm::NativeSample::F64,
            },
            policy::Preferences::default(),
            tuple.wire(),
        )
        .unwrap();
        let (writer, mut renderer, control) = t::transport(
            &decision,
            t::Fence {
                epoch: ctx.identity.output_epoch,
                device: ctx.identity.device_generation,
                session: ctx.identity.session,
                settings: 1,
            },
            64,
            128,
        )
        .unwrap();
        owner.eq_runtime.compiler.lane = Some(renderer.reserve_dsp(pcm::Precision::F64).unwrap());
        owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(ctx.identity.output_epoch);
        let mut worker = worker::Worker::new(Factory, writer);
        worker.set_period_guard(32).unwrap();
        let spec = pcm::StreamSpec {
            rate: ctx.rate,
            layout: ctx.layout,
            native: pcm::NativeSample::F64,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(8192),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: pcm::Rational::new(1, u64::from(ctx.rate)).unwrap(),
            revision: 1,
        };
        worker
            .start(
                worker::Segment {
                    spec,
                    identity: ctx.identity,
                    decision,
                    membership_revision: 1,
                    query_revision: 1,
                    lossless_integer: false,
                    decode_generation: 1,
                },
                None,
            )
            .unwrap();
        Self {
            worker,
            renderer,
            control,
            out: Output {
                rate: ctx.rate,
                frames: 0,
                fail: false,
            },
            epoch: ctx.identity.output_epoch,
        }
    }
    fn step(&mut self, owner: &mut Owner) {
        for _ in 0..16 {
            self.worker.pump(&worker::Monotonic::default()).unwrap();
        }
        self.renderer
            .service(&mut self.out, 32, pcm::Gain::new(1.0, false).unwrap())
            .unwrap();
        service(owner);
    }
    fn retire_output(mut self, owner: &mut Owner) {
        let epoch = self.epoch;
        self.control.request(epoch + 1).unwrap();
        self.renderer.quiesce(&mut self.out).unwrap();
        self.worker.retire().unwrap();
        self.renderer.finish_source_retirement(true).unwrap();
        drop(self);
        wait(|| {
            service(owner);
            owner.eq_output_owner_retired(&Retired(epoch)).unwrap()
                == EqOutputRetirementAck::Retired
        });
        assert!(
            owner
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .all(Option::is_none)
        );
        assert!(owner.eq_runtime.compiler.lane.is_none());
    }
    fn close(self, owner: &mut Owner) {
        self.retire_output(owner);
        owner.eq_close_compiler();
    }
}
fn dense_document() -> c::EqDocument {
    let mut d = document();
    let id = d.active_profile_id;
    for _ in 1..32 {
        d = d
            .apply_action(&c::ProfileAction::AddPoint { profile: id })
            .unwrap();
    }
    let points = d.active_profile().unwrap().points.as_slice().to_vec();
    for (i, point) in points.iter().enumerate() {
        for (field, value) in [
            (c::PointField::Frequency, 1000.0 + i as f64 * 20.0),
            (c::PointField::Gain, -0.25),
        ] {
            d = d
                .apply_action(&c::ProfileAction::SetPoint {
                    profile: id,
                    point: point.id,
                    field,
                    value,
                })
                .unwrap();
        }
    }
    d
}
fn dense_context() -> Arc<EqCompileContext> {
    dense_context_for(1, -7.0, 1)
}
fn dense_context_for(marker: u8, gain: f64, epoch: u64) -> Arc<EqCompileContext> {
    let original = context(marker, gain);
    let mut captured = original.captured().clone();
    captured.source.stream.sample_rate = 384000;
    captured.source.stream.channel_mask = 0x63f;
    captured.source.stream.timebase_den = 384000;
    captured.source.stream.total_frames = Some(8192);
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    let layout = pcm::Layout::from_mask(0x63f).unwrap();
    let matrix = pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::On).unwrap();
    let mut identity = original.identity;
    identity.output_epoch = epoch;
    identity.device_generation = epoch;
    if marker == 2 {
        identity.handoff_ticket = 1;
    }
    Arc::new(
        EqCompileContext::from_matrix(
            Arc::new(captured),
            None,
            None,
            identity,
            &matrix,
            384000,
            NonZeroU64::new(1).unwrap(),
            128,
        )
        .unwrap(),
    )
}
fn ready(owner: &mut Owner, token: c::OperationToken) {
    wait(|| {
        service(owner);
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.token == token)
    });
}
fn started(sandbox: &Sandbox) -> (Owner, Rig, c::DspKey) {
    started_document(sandbox, dense_document())
}
fn started_document(sandbox: &Sandbox, document: c::EqDocument) -> (Owner, Rig, c::DspKey) {
    started_context(sandbox, document, dense_context())
}
fn started_context(
    sandbox: &Sandbox,
    document: c::EqDocument,
    ctx: Arc<EqCompileContext>,
) -> (Owner, Rig, c::DspKey) {
    let mut owner = owner(sandbox, document);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    ready(&mut owner, initial);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let mut rig = Rig::new(&mut owner, &ctx);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..32 {
        rig.step(&mut owner);
        if owner.view.eq.applied.is_some() {
            return (owner, rig, key);
        }
    }
    panic!("missing actual initial native Applied");
}
fn topology_edit(owner: &mut Owner, app: &Application, value: f64) -> c::OperationToken {
    let profile = owner.view.eq.saved.active_profile_id;
    let point = owner
        .view
        .eq
        .saved
        .active_profile()
        .unwrap()
        .points
        .as_slice()[0]
        .id;
    saved(
        owner,
        app,
        c::ProfileAction::SetPoint {
            profile,
            point,
            field: c::PointField::Gain,
            value,
        },
    )
}

#[test]
fn live_preflight_dense_refusal_keeps_actual_native_applied_and_admitted_profile() {
    let sandbox = Sandbox::new("eq-live-preflight-refusal");
    let (mut owner, mut rig, key) = started(&sandbox);
    let app = app(&owner);
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    let published = owner.eq_runtime.compiler.published_intent;
    let profile = owner
        .eq_runtime
        .compiler
        .intent_profile
        .as_ref()
        .unwrap()
        .clone();
    let token = topology_edit(&mut owner, &app, -0.5);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert_eq!(owner.eq_runtime.compiler.published_intent, published);
    assert!(Arc::ptr_eq(
        owner.eq_runtime.compiler.intent_profile.as_ref().unwrap(),
        &profile
    ));
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(!state(&owner, token).unwrap().owners_pending);
    let disk = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
    assert_eq!(disk.eq, *owner.view.eq.saved);
    let frames = rig.out.frames;
    for _ in 0..5 {
        rig.step(&mut owner);
    }
    assert!(rig.out.frames > frames);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    for _ in 0..3 {
        owner
            .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), false)
            .unwrap();
        assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    }
    app.try_take_eq_result(token).unwrap().unwrap();
    rig.close(&mut owner);
}

#[test]
fn live_preflight_rapid_save_and_pause_keep_original_owner_until_actual_completion() {
    let sandbox = Sandbox::new("eq-live-preflight-rapid-pause");
    let (mut owner, rig, _) = started(&sandbox);
    let app = app(&owner);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let first = topology_edit(&mut owner, &app, -0.5);
    wait(|| gate.reached.load(Ordering::Acquire));
    app.try_take_eq_result(first).unwrap().unwrap();
    let latest = topology_edit(&mut owner, &app, -0.75);
    assert!(state(&owner, first).unwrap().owners_pending);
    owner.eq_hold_paused_context();
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert!(matches!(owner.view.eq.processing_operation, Some(p) if
        p.token == latest && matches!(p.phase, c::ProcessingOperationPhase::PendingUnsent {
            reason: c::ProcessingPendingReason::PausedUntilExplicitResume, ..
        })
    ));
    assert!(state(&owner, first).unwrap().owners_pending);
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, first).is_none()
    });
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(state(&owner, latest).unwrap().owners_pending);
    owner.eq_cancel_explicit_pending();
    wait(|| {
        service(&mut owner);
        !state(&owner, latest).unwrap().owners_pending
    });
    rig.close(&mut owner);
}

#[test]
fn live_preflight_start_control_failure_is_bound_to_exact_attempt_even_same_intent() {
    let sandbox = Sandbox::new("eq-live-preflight-start-failure");
    let (mut owner, rig, _) = started(&sandbox);
    let app = app(&owner);
    let token = topology_edit(&mut owner, &app, -0.5);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    let old = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap();
    let newer = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap();
    let pending = owner.view.eq.deferred.unwrap();
    owner.eq_startup_control_failed(old);
    assert_eq!(owner.view.eq.deferred, Some(pending));
    owner.eq_startup_control_failed(newer);
    assert!(matches!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::StartupFailed {
            reason: c::DspReason::OutputRetired,
            ..
        }
    ));
    app.try_take_eq_result(token).unwrap().unwrap();
    rig.close(&mut owner);
}

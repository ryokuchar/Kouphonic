//! Actual P -> I -> R immutable-view ownership. Deterministic physical endpoint;
//! no public/live admission entrypoint, native timing or B readiness claim.
use super::*;
use transport::worker::{self, Provider, Source};
#[cfg(not(feature = "application-queue-tests"))]
#[path = "eq_gain_projection.rs"]
mod gain_projection;
#[path = "eq_output_publication.rs"]
mod output_publication;
#[path = "eq_production_publication.rs"]
mod production_publication;
#[path = "eq_source_exchange_consumer.rs"]
mod source_consumer;

struct Pin;
impl worker::Lease for Pin {
    fn validate(&mut self) -> Result<(), transport::SourceFault> {
        Ok(())
    }
}
struct Native {
    segment: worker::Segment,
    position: usize,
    data: [f64; 64],
}
impl Source for Native {
    fn decode_generation(&self) -> u64 {
        1
    }
    fn read(
        &mut self,
        identity: crate::pcm::Identity,
    ) -> Result<worker::Read<'_>, transport::SourceFault> {
        assert_eq!(identity, self.segment.identity);
        if self.position == 8192 {
            return Ok(worker::Read::VerifiedEnd { source_end: 8192 });
        }
        let start = self.position;
        self.position += 32;
        Ok(worker::Read::Chunk(crate::processing::Input {
            samples: crate::processing::NativeSamples::F64(crate::pcm::Samples::Interleaved(
                &self.data,
            )),
            frames: 32,
            source_start: start as u64,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: worker::SourceFence, anchor: u64) -> Result<(), transport::SourceFault> {
        self.position = anchor as usize;
        Ok(())
    }
    fn retire(&mut self) -> Result<(), transport::SourceFault> {
        Ok(())
    }
}
struct Factory;
impl Provider for Factory {
    fn validate(&mut self, _: &worker::Segment) -> Result<(), transport::SourceFault> {
        Ok(())
    }
    fn pin(
        &mut self,
        _: &worker::Segment,
    ) -> Result<Box<dyn worker::Lease>, transport::SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &worker::Segment,
        _: transport::Cancellation,
    ) -> Result<Box<dyn Source>, transport::SourceFault> {
        Ok(Box::new(Native {
            segment: segment.clone(),
            position: 0,
            data: [0.125; 64],
        }))
    }
}
#[derive(Default)]
struct Output {
    accepted: u64,
    last_sample: Option<f64>,
}
impl transport::Device for Output {
    fn clock(&mut self) -> transport::Result<(u64, u64)> {
        Ok((self.accepted, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> transport::Result<()> {
        assert_eq!(bytes.len(), frames * 16);
        if frames > 0 {
            self.last_sample = Some(f64::from_le_bytes(
                bytes[(frames - 1) * 16..(frames - 1) * 16 + 8]
                    .try_into()
                    .unwrap(),
            ));
        }
        self.accepted += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> transport::Result<()> {
        Ok(())
    }
}
struct Rig {
    renderer: transport::Renderer,
    worker: worker::Worker<Factory>,
    control: Arc<transport::Control>,
    output: Output,
    service_gain: f64,
    clock: worker::Monotonic,
    progress: [Option<worker::Progress>; 8],
    progress_len: usize,
    last_progress: Option<worker::Progress>,
}
impl Rig {
    fn new(owner: &mut Owner, ctx: &EqCompileContext) -> Self {
        let (writer, renderer, control, decision) = rig(owner, 1);
        let spec = crate::pcm::StreamSpec {
            rate: 48000,
            layout: ctx.layout,
            native: crate::pcm::NativeSample::F64,
            organization: crate::pcm::Organization::Interleaved,
            exact_presentation_total: Some(8192),
            trim_owner: crate::pcm::TrimOwner::Symphonia,
            trim: crate::pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: crate::pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        };
        let mut worker = worker::Worker::new(Factory, writer);
        worker.set_period_guard(32).unwrap();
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
            renderer,
            worker,
            control,
            output: Output::default(),
            service_gain: 1.0,
            clock: worker::Monotonic::default(),
            progress: [None; 8],
            progress_len: 0,
            last_progress: None,
        }
    }
    fn drive(&mut self, owner: &mut Owner, slices: usize) {
        for _ in 0..slices {
            self.render(1);
            service(owner);
        }
    }
    fn render(&mut self, slices: usize) {
        for _ in 0..slices {
            // A read can return Blocked before its separate publish pump. Give
            // this finite producer its bounded allowance; queue limits remain
            // authoritative and no render/thread/source capacity is increased.
            for _ in 0..16 {
                let progress = self.worker.pump(&self.clock).unwrap_or_else(|error| {
                    panic!(
                        "worker error {error:?}; progress={:?}; content/silence={:?}",
                        self.progress,
                        self.renderer.submissions()
                    )
                });
                self.last_progress = Some(progress);
                if matches!(
                    progress,
                    worker::Progress::ProducedEnd(_)
                        | worker::Progress::CommittedNext(_)
                        | worker::Progress::Interrupted(_)
                ) {
                    assert!(self.progress_len < self.progress.len());
                    self.progress[self.progress_len] = Some(progress);
                    self.progress_len += 1;
                }
                assert!(
                    !matches!(progress, worker::Progress::Interrupted(_)),
                    "actual worker interrupted: {progress:?}; progress={:?}; content/silence={:?}",
                    self.progress,
                    self.renderer.submissions()
                );
            }
            self.renderer
                .service(
                    &mut self.output,
                    32,
                    crate::pcm::Gain::new(self.service_gain, false).unwrap(),
                )
                .unwrap();
        }
    }
    fn until_applied(&mut self, owner: &mut Owner, key: &c::DspKey) {
        for _ in 0..128 {
            if owner
                .view
                .eq
                .applied
                .as_ref()
                .is_some_and(|a| &a.key == key)
            {
                return;
            }
            self.drive(owner, 1);
        }
        panic!("actual native-write fixture did not accept the requested key");
    }
    fn until_output(&mut self, owner: &mut Owner, revision: NonZeroU64) {
        for _ in 0..128 {
            if owner
                .view
                .eq
                .output
                .accepted
                .is_some_and(|receipt| receipt.revision == revision)
            {
                return;
            }
            self.drive(owner, 1);
        }
        panic!("actual real-content output ramp did not produce its matching receipt");
    }
    fn retire(mut self, owner: &mut Owner) {
        self.control.request(2).unwrap();
        self.renderer.quiesce(&mut self.output).unwrap();
        self.worker.retire().unwrap();
        self.renderer.finish_source_retirement(true).unwrap();
        drop(self);
        assert_eq!(
            owner.eq_output_owner_retired(&proof(1)).unwrap(),
            EqOutputRetirementAck::Retired
        );
    }
}
fn wait_candidate(owner: &mut Owner, token: c::OperationToken) {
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
fn gain(owner: &mut Owner, app: &Application, db: f64) -> c::OperationToken {
    // This private publication fixture audits descriptor ownership, not live
    // admission. Keep preparation explicit while the production gate is closed.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let token = saved(
        owner,
        app,
        c::ProfileAction::SetPreamp {
            profile: owner.view.eq.saved.active_profile_id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(db).unwrap(),
        },
    );
    app.try_take_eq_result(token).unwrap().unwrap();
    token
}
fn publish(owner: &mut Owner) -> (c::DspKey, std::sync::Weak<render::PreparationView>) {
    let candidate = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    let key = candidate.key.clone();
    let weak = Arc::downgrade(&candidate.prepared.preparation_view());
    // This fixture attaches its lane after initial preparation. Production's
    // Ready dispatcher attaches before preparation and publishes this already.
    owner
        .eq_runtime
        .compiler
        .lane
        .as_ref()
        .unwrap()
        .desire(key.dsp_revision)
        .unwrap();
    // Private same-module fixture invokes the real dormant publication path.
    // No production caller can construct this admission token.
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    (key, weak)
}

fn long_context() -> Arc<EqCompileContext> {
    let mut context = context(1, -7.0);
    let value = Arc::get_mut(&mut context).unwrap();
    let CaptureSource::Fixture(captured) = &mut value.capture else {
        panic!("fixture capture")
    };
    let captured = Arc::get_mut(captured).unwrap();
    captured.source.stream.total_frames = Some(8192);
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    context
}

#[test]
fn unsent_supersession_and_source_retirement_drop_views_after_real_compiler_completion() {
    let sandbox = Sandbox::new("eq-predecessor-unsent");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, first);
    let old = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .prepared
            .preparation_view(),
    );
    let second = gain(&mut owner, &app, -1.0);
    assert!(old.upgrade().is_none());
    wait_candidate(&mut owner, second);
    let ready = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .prepared
            .preparation_view(),
    );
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
    let third = gain(&mut owner, &app, -2.0);
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(ready.upgrade().is_none());
    assert!(!owner.eq_retire_compile_segment(ctx.identity));
    assert!(state(&owner, third).unwrap().owners_pending);
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, third).is_none()
    });
    assert!(owner.eq_retire_compile_segment(ctx.identity));
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn actual_lane_keeps_predecessor_through_busy_supersession_and_matching_return() {
    let sandbox = Sandbox::new("eq-predecessor-real-return");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, first);
    let mut rig = Rig::new(&mut owner, &ctx);
    let (a, old) = publish(&mut owner);
    rig.until_applied(&mut owner, &a);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, a);
    let second = gain(&mut owner, &app, -1.0);
    wait_candidate(&mut owner, second);
    assert!(
        old.upgrade().is_some(),
        "new saved/compiled candidate cannot retire audible A"
    );
    let (b, middle) = publish(&mut owner);
    let third = gain(&mut owner, &app, -2.0);
    wait_candidate(&mut owner, third);
    let candidate = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    let latest_view = candidate.prepared.preparation_view();
    let latest_box = &*candidate.prepared as *const render::Prepared;
    assert_eq!(
        owner.eq_submit_prepared(QualifiedLiveAdmission(())),
        Err(c::DspReason::Busy)
    );
    let retained = owner.eq_runtime.compiler.ready.as_ref().unwrap();
    assert_eq!(&*retained.prepared as *const _, latest_box);
    assert!(Arc::ptr_eq(
        &retained.prepared.preparation_view(),
        &latest_view
    ));
    drop(latest_view);
    assert!(old.upgrade().is_some());
    assert!(
        middle.upgrade().is_some(),
        "desire alone cannot free accepted B"
    );
    rig.drive(&mut owner, 1); // actual R rejects stale queued B and returns its Box
    assert!(middle.upgrade().is_none());
    assert!(state(&owner, b.token).is_none());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        1
    );
    let (c, latest) = publish(&mut owner);
    rig.until_applied(&mut owner, &c); // actual 960-frame ramp + new-only receipt
    assert!(old.upgrade().is_none());
    assert!(latest.upgrade().is_some());
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, c);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .count(),
        1
    );
    rig.retire(&mut owner);
    assert!(latest.upgrade().is_none());
    assert!(state(&owner, c.token).is_none());
}

#[test]
fn last_view_quota_blocks_new_compile_and_cancellation_preserves_running_ownership() {
    let sandbox = Sandbox::new("eq-predecessor-last-view-quota");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, first);
    let mut rig = Rig::new(&mut owner, &ctx);
    let mut held = Vec::new(); // test observers only; production stores no history
    for db in [0.0, -1.0, -2.0] {
        if db != 0.0 {
            let token = gain(&mut owner, &app, db);
            wait_candidate(&mut owner, token);
        }
        held.push(
            owner
                .eq_runtime
                .compiler
                .ready
                .as_ref()
                .unwrap()
                .prepared
                .preparation_view(),
        );
        publish(&mut owner);
        rig.drive(&mut owner, 34);
    }
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .count(),
        1
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        3
    );
    assert!(
        !owner.eq_descriptor_capacity(),
        "last view quota, not render-record count, governs"
    );
    let pending = gain(&mut owner, &app, -3.0);
    service(&mut owner);
    {
        let q = owner
            .eq_runtime
            .compiler
            .service
            .as_ref()
            .unwrap()
            .shared
            .queue
            .lock()
            .unwrap();
        assert_eq!(q.pending.as_ref().unwrap().key.token, pending);
        assert!(q.active.is_none() && q.result.is_none());
    }
    drop(held.remove(0));
    wait_candidate(&mut owner, pending);
    let unsent = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .prepared
            .preparation_view(),
    );
    assert!(owner.eq_retire_compile_segment(ctx.identity));
    assert!(state(&owner, pending).is_none());
    assert!(unsent.upgrade().is_none());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .count(),
        1
    );
    drop(held);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        1
    );
    assert!(owner.eq_descriptor_capacity());
    let running = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .next()
            .unwrap()
            .preparation,
    );
    rig.retire(&mut owner);
    assert!(running.upgrade().is_none());
}

pub(super) fn accounting_maximum() -> serde_json::Value {
    source_consumer::accounting_maximum()
}

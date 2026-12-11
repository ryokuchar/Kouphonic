//! Test-only Application coordinator / actual native Ready-Port bridge.
//! Synthetic capture/PCM and manually serviced coordinator; no UI/SQL source path.
use super::*;
use serde_json::{Value, json};

pub(crate) struct NativeApplicationCase {
    owner: Option<Owner>,
    application: Application,
    sandbox: Option<Sandbox>,
    a: Arc<EqCompileContext>,
    b: Arc<EqCompileContext>,
    endpoint: &'static str,
    initial: c::DspKey,
    initial_span: Option<c::AcceptedOutputSpan>,
    b_applied: Option<Arc<c::AppliedProfileSnapshot>>,
    b_requested: bool,
    b_queued: bool,
    promoted: bool,
    stale_a_refused: bool,
    refusal: Option<c::OperationToken>,
    refused: bool,
    continuity_preserved: bool,
    explicit_new_start_captured: bool,
    joined_cleanup: bool,
}
fn native_context(mut ready: crate::playback::session::Ready, marker: u8) -> Arc<EqCompileContext> {
    let mut captured = context(marker, -7.0).captured().clone();
    captured.source.stream.total_frames = ready.spec.exact_presentation_total;
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    let provider = crate::playback::session::source::Owner::new(
        NoReads,
        crate::decoder_provider::OptionalRuntime::unavailable(
            "native Application synthetic capture",
        ),
    );
    let capture = provider.bind_loudness(u64::from(marker), captured).unwrap();
    ready.dsp_facts = Some(Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
        loudness: Some(capture),
        inspection_header: None,
        expected_runtime_policy: None,
    }));
    Arc::new(
        EqCompileContext::from_ready(&ready, NonZeroU64::new(u64::from(marker)).unwrap()).unwrap(),
    )
}
fn observed_snapshot(
    ctx: &EqCompileContext,
    endpoint: &'static str,
) -> crate::playback::device::DeviceSnapshot {
    let mut s = paced::snapshot(ctx);
    s.source_session = ctx.identity.source_generation;
    Arc::make_mut(s.output.as_mut().unwrap()).endpoint_id = endpoint.into();
    s
}
impl NativeApplicationCase {
    pub(crate) fn new(
        renderer: &mut t::Renderer,
        a_ready: crate::playback::session::Ready,
        b_ready: crate::playback::session::Ready,
        endpoint: &'static str,
    ) -> (Self, t::dsp::InitialDspSetup) {
        assert_eq!(a_ready.identity.source_generation, 1);
        assert_eq!(b_ready.identity.source_generation, 2);
        assert_eq!(a_ready.identity.session, b_ready.identity.session);
        let a = native_context(a_ready, 1);
        let b = native_context(b_ready, 2);
        let sandbox = Sandbox::new("eq-application-native-generation2");
        let mut d = document();
        d = d
            .apply_action(&c::ProfileAction::SetReplayGainMode {
                profile: d.active_profile_id,
                mode: c::ReplayGainMode::Disabled,
            })
            .unwrap();
        let mut owner = owner(&sandbox, d);
        install(&mut owner, EqSegmentRole::Current, a.clone());
        owner.eq_runtime.compiler.lane = Some(renderer.reserve_dsp(pcm::Precision::F64).unwrap());
        owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(1);
        let token = owner
            .eq_prepare_saved_segment(EqSegmentRole::Current)
            .unwrap();
        ready(&mut owner, token);
        let initial = owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .key
            .clone();
        let intent = owner.eq_runtime.compiler.intent.unwrap();
        let processing_intent = owner.eq_runtime.compiler.processing_intent.unwrap();
        let CaptureSource::Ready(facts) = &a.capture else {
            panic!("actual Ready capture required")
        };
        let setup = t::dsp::InitialDspSetup {
            intent: processing_intent,
            facts: facts.clone(),
            active_channels: 3,
        };
        let lane = owner.eq_runtime.compiler.lane.as_mut().unwrap();
        lane.install_initial_output(
            c::OutputSetupIntent {
                revision: NonZeroU64::MIN,
                volume_sequence: 0,
                target: 1.0,
            },
            NonZeroU64::MIN,
            48000,
        )
        .unwrap();
        lane.install_initial_dsp_intent(intent).unwrap();
        owner
            .eq_runtime
            .compiler
            .ready
            .as_mut()
            .unwrap()
            .prepared
            .require_ordinary_scalar_cost()
            .unwrap();
        owner
            .eq_submit_prepared(QualifiedLiveAdmission(()))
            .unwrap();
        let application = app(&owner);
        (
            Self {
                owner: Some(owner),
                application,
                sandbox: Some(sandbox),
                a,
                b,
                endpoint,
                initial,
                initial_span: None,
                b_applied: None,
                b_requested: false,
                b_queued: false,
                promoted: false,
                stale_a_refused: false,
                refusal: None,
                refused: false,
                continuity_preserved: false,
                explicit_new_start_captured: false,
                joined_cleanup: false,
            },
            setup,
        )
    }
    /// Called on the original feeder/control owner. True queues the exact B once.
    pub(crate) fn poll(&mut self, started: bool, saw_b: bool) -> bool {
        let owner = self.owner.as_mut().unwrap();
        service(owner);
        if let Some(applied) = &owner.view.eq.applied {
            if applied.key == self.initial {
                self.initial_span = Some(applied.accepted_span);
            }
            if applied.key.identity == self.b.identity && self.b_applied.is_none() {
                self.b_applied = Some(applied.clone());
            }
        }
        if started && self.initial_span.is_some() && !self.b_requested {
            if owner.eq_runtime.compiler.timing_qualification.is_none() {
                owner.eq_runtime.compiler.timing_qualification =
                    Some(admission::TestQualification::new_for_endpoint(
                        owner,
                        observed_snapshot(&self.a, self.endpoint),
                        4_944_800,
                        self.endpoint,
                        500_000,
                    ));
            }
            if owner.eq_runtime.compiler.contexts[1].is_none() {
                install(owner, EqSegmentRole::Successor, self.b.clone());
            }
            if owner
                .eq_prepare_saved_segment(EqSegmentRole::Successor)
                .is_ok()
            {
                self.b_requested = true;
            }
        }
        let queue = !self.b_queued && owner.eq_runtime.compiler.source.submitted().is_some();
        self.b_queued |= queue;
        if saw_b
            && self.b_applied.is_some()
            && !self.promoted
            && owner.eq_retire_compile_segment(self.a.identity)
        {
            owner.eq_promote_compile_successor(self.b.identity).unwrap();
            let trace = owner
                .eq_runtime
                .compiler
                .timing_qualification
                .as_ref()
                .unwrap();
            assert!(
                trace
                    .native_contexts(owner, &observed_snapshot(&self.b, self.endpoint))
                    .is_ok()
            );
            assert_eq!(
                trace.native_contexts(owner, &observed_snapshot(&self.a, self.endpoint)),
                Err(c::DspReason::Stale)
            );
            self.stale_a_refused = true;
            self.promoted = true;
            // This legacy Ready/Port bridge covers retained intent on refusal.
            // Live acceptance is exercised through the real Application fixture.
            owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(
                c::LiveDeferralReason::Unqualified,
            ));
            self.refusal = Some(
                self.application
                    .try_eq_action(
                        c::ProfileAction::AddPoint {
                            profile: owner.view.eq.saved.active_profile_id,
                        },
                        owner.view.eq.desired.revision,
                    )
                    .unwrap(),
            );
        }
        if let Some(token) = self.refusal
            && state(owner, token).is_some_and(|s| s.phase == EqOperationPhase::Saved)
            && owner.view.eq.deferred.is_some()
            && !self.refused
        {
            let admitted = owner.eq_runtime.compiler.intent.unwrap();
            assert_eq!(
                owner.view.eq.applied.as_ref().unwrap().key,
                self.b_applied.as_ref().unwrap().key
            );
            assert_eq!(
                admitted.revision,
                self.b_applied.as_ref().unwrap().key.dsp_revision
            );
            assert!(
                owner
                    .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), false)
                    .unwrap()
                    .is_some()
            );
            self.continuity_preserved = owner.eq_runtime.compiler.intent == Some(admitted);
            let captured = owner
                .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
                .unwrap();
            self.explicit_new_start_captured = captured.is_some()
                && owner.eq_runtime.compiler.intent.unwrap().document
                    == owner.view.eq.saved.revision;
            self.refused = true;
        }
        assert!(owner.eq_live_admission().is_none());
        queue
    }
    pub(crate) fn finish(
        &mut self,
        joined: bool,
        released: bool,
        sources_retired: bool,
        safe: bool,
    ) -> Value {
        struct Proof {
            joined: bool,
            released: bool,
            sources: bool,
            safe: bool,
        }
        impl EqOutputRetirementProof for Proof {
            fn output_epoch(&self) -> NonZeroU64 {
                NonZeroU64::MIN
            }
            fn owner_joined(&self) -> bool {
                self.joined
            }
            fn output_released(&self) -> bool {
                self.released
            }
            fn sources_retired(&self) -> bool {
                self.sources
            }
            fn cleanup_safe(&self) -> bool {
                self.safe
            }
        }
        let owner = self.owner.as_mut().unwrap();
        owner.eq_runtime.compiler.timing_qualification = None;
        let proof = Proof {
            joined,
            released,
            sources: sources_retired,
            safe,
        };
        let retirement = owner.eq_output_owner_retired(&proof);
        self.joined_cleanup = matches!(retirement, Ok(EqOutputRetirementAck::Retired));
        owner.eq_close_compiler();
        self.application.request_close();
        owner.run();
        let clean = owner.view.shutdown_error.is_none();
        let result =
            json!({"joined_output_retired":self.joined_cleanup,"Application_close_clean":clean});
        drop(self.owner.take());
        drop(self.sandbox.take());
        result
    }
    pub(crate) fn summary(&self) -> Value {
        json!({"selected_B_generation":self.b.identity.source_generation,"transport_session":self.b.identity.session,
            "promoted_after_native_B":self.promoted,"stale_A_refused":self.stale_a_refused,
            "initial_key":format!("{:?}",self.initial),"B_key":self.b_applied.as_ref().map(|s|format!("{:?}",s.key)),
            "initial_span":self.initial_span.map(|s|json!({"start":s.span.start,"frames":s.span.frames})),
            "B_span":self.b_applied.as_ref().map(|s|json!({"start":s.accepted_span.span.start,"frames":s.accepted_span.span.frames})),
            "injected_unqualified_saved_live_refused":self.refused,"continuity_preserved":self.continuity_preserved,
            "explicit_new_start_captured_only":self.explicit_new_start_captured,"joined_cleanup":self.joined_cleanup,
            "scope":"manually serviced Application coordinator; native-probed Plan geometry and synthetic Ready/capture, actual Port/output_run; synthetic captures/PCM; initial test-only admission; no normal decoder/UI/startup permission"})
    }
    pub(crate) fn spans(&self) -> [c::AcceptedOutputSpan; 2] {
        [
            self.initial_span.unwrap(),
            self.b_applied.as_ref().unwrap().accepted_span,
        ]
    }
    pub(crate) fn assert_complete(&self) {
        assert!(
            self.promoted
                && self.stale_a_refused
                && self.b_applied.is_some()
                && self.refused
                && self.continuity_preserved
                && self.explicit_new_start_captured
                && self.joined_cleanup
        );
    }
}

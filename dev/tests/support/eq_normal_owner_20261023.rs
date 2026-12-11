//! GPL-3.0-only. Actual owner tick; measurement purpose has no deadline budget.
use super::*;
use crate::application::startup_probe::OwnerFacts;

impl Owner {
    pub(crate) fn eq_normal_probe_owner_tick(&mut self) {
        let Some(s) = self
            .eq_runtime
            .compiler
            .startup_scenario
            .clone()
            .filter(|s| s.empirical_live.load(Ordering::Acquire))
        else {
            return;
        };
        let Some(snapshot) = self.view.playback.clone().filter(|s| s.output.is_some()) else {
            return;
        };
        let Some(geometry) = self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .and_then(|c| c.negotiated)
        else {
            return;
        };
        let endpoint = snapshot.output.as_ref().unwrap().endpoint_id.clone();
        let existing = self.eq_runtime.compiler.timing_qualification.as_mut();
        let updated = existing.and_then(Arc::get_mut).is_some_and(|test| {
            if test.empirical_scenario.is_some()
                && test.scope.geometry == geometry
                && test.scope.endpoint_name() == endpoint
                && test.snapshot.generation == snapshot.generation
            {
                test.snapshot = snapshot.clone();
                true
            } else {
                false
            }
        });
        if !updated {
            self.eq_runtime.compiler.timing_qualification = Some(Arc::new(TestQualification {
                scope: ReviewedScope {
                    geometry,
                    routes: &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)],
                    render_ns: 0,
                    native_ns: 0,
                    scheduling_ns: 0,
                    numerical_policy: p::NUMERICAL_POLICY,
                    ramp_policy: p::RAMP_POLICY,
                    cost_policy: p::ORDINARY_COST_POLICY,
                    endpoint_id: "",
                    endpoint_owned: Some(endpoint),
                    empirical_only: true,
                    mode: crate::playback::device::OutputMode::Shared,
                },
                snapshot: snapshot.clone(),
                empirical_scenario: Some(s.clone()),
                events: Mutex::new(Vec::new()),
                owner_turns: Mutex::new(Vec::new()),
            }));
        }
        let runtime = &self.eq_runtime.compiler;
        let key = self.view.eq.applied.as_ref().map(|a| a.key.clone());
        let queue_idle = runtime.service.as_ref().is_some_and(|v| {
            let q = v.shared.queue.lock().unwrap();
            q.active.is_none() && q.pending.is_none() && q.result.is_none() && q.leased.is_none()
        });
        let anchors = runtime
            .render_records
            .iter()
            .flatten()
            .map(|r| r.key.clone())
            .collect::<Vec<_>>();
        let current = runtime.contexts[0]
            .as_ref()
            .map_or(0, |c| c.identity.source_generation);
        let stable = queue_idle
            && runtime.ready.is_none()
            && runtime.live_pending.is_none()
            && runtime.preflight.is_none()
            && !runtime.output.has_pending()
            && anchors.len() == 1
            && key.as_ref().is_some_and(|k| {
                runtime.source.live_stable(k, runtime.intent)
                    && k.identity.source_generation == current
                    && snapshot.source_session == current
            })
            && snapshot.state == crate::playback::device::DeviceState::Playing
            && self.eq_runtime.active.is_none()
            && !self.settings_work_pending();
        let facts = OwnerFacts {
            at_ns: s.ns(std::time::Instant::now()),
            stable,
            key,
            binding: runtime.source.live_binding().map(|v| v.get()),
            anchor_keys: anchors,
            preparation_owners: runtime
                .lane
                .as_ref()
                .map_or(0, render::Port::preparation_owners),
            current_source: current,
        };
        *s.owner_facts.lock().unwrap() = Some(facts);
    }
}

#[test]
fn empirical_scope_has_no_budget_and_does_not_skip_fact_or_policy_refusal() {
    let mut scope = ReviewedScope {
        geometry: ReadyGeometry {
            period_frames: 480,
            buffer_frames: 2400,
            input_native: crate::pcm::NativeSample::F64,
            output: crate::playback::output_policy::Tuple::new(
                48000,
                3,
                crate::pcm::Encoding::Float32,
                crate::playback::output_policy::HeaderForm::Extensible,
            )
            .unwrap(),
        },
        routes: &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)],
        render_ns: 0,
        native_ns: 0,
        scheduling_ns: 0,
        numerical_policy: p::NUMERICAL_POLICY,
        ramp_policy: p::RAMP_POLICY,
        cost_policy: p::ORDINARY_COST_POLICY,
        endpoint_id: "",
        endpoint_owned: Some("bounded deterministic endpoint".into()),
        empirical_only: true,
        mode: crate::playback::device::OutputMode::Shared,
    };
    assert!(reviewed_scope().is_some());
    assert!(scope.deadline().is_ok());
    assert_eq!(
        (scope.render_ns, scope.native_ns, scope.scheduling_ns),
        (0, 0, 0)
    );
    scope.empirical_only = false;
    assert!(scope.deadline().is_err());
    scope.empirical_only = true;
    scope.geometry.period_frames = 0;
    assert!(scope.deadline().is_err());
    scope.geometry.period_frames = 480;
    scope.cost_policy = 0;
    assert!(scope.deadline().is_err());
}

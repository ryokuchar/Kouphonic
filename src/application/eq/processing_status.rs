//! Only native transaction content observations establish the actual mode.
use super::*;
impl Owner {
    pub(super) fn eq_processing_replies(&mut self) {
        // R currently reserves nine canonical content regions plus one lane
        // cell. Drain before descriptor returns, after their acquire edge too.
        for _ in 0..10 {
            let Some(observation) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_processing_reply)
            else {
                break;
            };
            self.eq_processing_write(observation);
        }
    }
    fn eq_processing_write(&mut self, observation: c::ProcessingWriteObservation) {
        if self.eq_general_processing_write(observation) {
            return;
        }
        // A foreign/stale general incarnation cannot fall through into the
        // weaker historical fixture matcher. Production accepts the complete
        // descriptor join above exclusively for this observation lane.
        if !cfg!(test)
            || self
                .eq_runtime
                .compiler
                .contexts
                .iter()
                .flatten()
                .any(|c| c.incarnation.is_some() && c.identity == observation.content().identity())
        {
            return;
        }
        let content = observation.content();
        if self.eq_runtime.compiler.lane_epoch != Some(content.transaction().output_epoch())
            || !content.transaction().matches(content.identity())
        {
            return;
        }
        let Some(record) = self
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .find(|r| {
                let effective = r.binding.as_ref().map_or(&r.key, |b| &b.key);
                effective.identity == content.identity()
                    && r.processing_intent == observation.intent()
                    && effective.dsp_revision == observation.intent().stamp().revision
                    && effective.document_revision == observation.intent().stamp().document
                    && r.binding
                        .as_ref()
                        .is_none_or(|b| b.serial == observation.source_binding())
            })
        else {
            return;
        };
        if self.view.eq.processing_applied.is_some_and(|old| {
            let a = old.content();
            let b = content;
            a.transaction().output_epoch() > b.transaction().output_epoch()
                || (a.transaction().output_epoch() == b.transaction().output_epoch()
                    && (a.transaction().sequence() > b.transaction().sequence()
                        || (a.transaction() == b.transaction()
                            && a.physical().end().unwrap_or(u64::MAX)
                                >= b.physical().end().unwrap_or(0))))
        }) {
            return;
        }
        let key = record
            .binding
            .as_ref()
            .map_or(&record.key, |b| &b.key)
            .clone();
        let span = c::AcceptedOutputSpan {
            output_epoch: content.transaction().output_epoch(),
            span: content.content_output(),
        };
        self.view.eq.processing_applied = Some(observation);
        self.view.eq.processing_applied_key = Some(Arc::new(key.clone()));
        if let c::ProcessingSpanPhase::SettledNewOnly(mode) = observation.phase() {
            if mode == c::ProcessingMode::Filtered {
                self.view.eq.applied = Some(Arc::new(c::AppliedProfileSnapshot {
                    profile: record.profile.as_ref().clone(),
                    key: key.clone(),
                    accepted_span: span,
                }));
                self.view.eq.coefficients.applied =
                    record.coefficients.accepted_for(&key, span).ok();
            } else {
                // A dry/scalar span cannot claim the requested filter was heard.
                self.view.eq.applied = None;
                self.view.eq.coefficients.applied = None;
            }
            if let Some(gains) = record.gains.as_ref().filter(|g| g.key() == &key) {
                let _ = self
                    .view
                    .eq
                    .gains
                    .rebind_applied(key.clone(), gains.facts().clone(), span);
            } else if let Some(old) = self.view.eq.gains.applied().map(|g| g.key().clone()) {
                self.view.eq.gains.clear_applied(&old);
            }
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: key.token,
                document: key.document_revision,
                phase: c::ProcessingOperationPhase::Applied,
            });
            self.eq_deferred_applied(&key);
            self.eq_startup_applied(&key);
        } else {
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: key.token,
                document: key.document_revision,
                phase: c::ProcessingOperationPhase::AwaitingWrite,
            });
        }
    }
}

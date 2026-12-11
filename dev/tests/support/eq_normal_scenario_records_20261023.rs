//! GPL-3.0-only. Bounded off-render original-owner qualification records.
use super::*;

#[derive(Clone)]
pub(crate) struct OwnerFacts {
    pub at_ns: u64,
    pub stable: bool,
    pub key: Option<c::DspKey>,
    pub binding: Option<u64>,
    pub anchor_keys: Vec<c::DspKey>,
    pub preparation_owners: usize,
    pub current_source: u64,
}
#[derive(Clone)]
pub(crate) struct PreparedProbe {
    pub key: c::DspKey,
    pub at_ns: u64,
    pub shape: &'static str,
    pub response: String,
    pub certificates: Vec<usize>,
    pub builds: u64,
    pub designs: u64,
    pub hits: u64,
    pub class: serde_json::Value,
}
impl PreparedProbe {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"key":format!("{:?}",self.key),"token":self.key.token.get(),
            "revision":self.key.dsp_revision.get(),"at_ns":self.at_ns,"shape":self.shape,
            "response":self.response,"certificates":self.certificates,
            "builds":self.builds,"coefficient_designs":self.designs,"hits":self.hits,"class":self.class,
            "output_epoch":self.key.identity.output_epoch,"source_generation":self.key.identity.source_generation,
            "session":self.key.identity.session})
    }
}
impl OwnerFacts {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"at_ns":self.at_ns,"stable":self.stable,"key":self.key.as_ref().map(|k|format!("{k:?}")),
            "binding_serial":self.binding,"anchor_keys":self.anchor_keys.iter().map(|k|format!("{k:?}")).collect::<Vec<_>>(),
            "preparation_owners":self.preparation_owners,"current_source":self.current_source})
    }
}
impl Scenario {
    pub fn ns(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.trace_origin).as_nanos()).unwrap()
    }
    pub fn record(
        &self,
        kind: &'static str,
        token: u64,
        document: Option<u64>,
        key: Option<&c::DspKey>,
        at: Instant,
    ) {
        if !self.empirical_live.load(Ordering::Acquire) {
            return;
        }
        let mut events = self.events.lock().unwrap();
        if events.len() == 4096 {
            self.trace_overflow.store(true, Ordering::Release);
            return;
        }
        events.push(
            serde_json::json!({"event":kind,"at_ns":self.ns(at),"token":token,
            "document":document,"revision":key.map(|k|k.dsp_revision.get()),
            "output_epoch":key.map(|k|k.identity.output_epoch),
            "source_generation":key.map(|k|k.identity.source_generation),
            "session":key.map(|k|k.identity.session),"key":key.map(|k|format!("{k:?}"))}),
        );
        drop(events);
        self.pulse();
    }
    pub fn compiled(
        &self,
        key: &c::DspKey,
        stats: crate::processing::eq::CacheStats,
        view: &crate::playback::typed_transport::dsp::PreparationView,
        shape: &'static str,
    ) {
        if !self.empirical_live.load(Ordering::Acquire) {
            return;
        }
        let mut rows = self.prepared.lock().unwrap();
        if rows.len() == 128 {
            self.trace_overflow.store(true, Ordering::Release);
            return;
        }
        let bank = view.numerical();
        rows.push(PreparedProbe { key:key.clone(),at_ns:self.ns(Instant::now()),shape,
            response:format!("{:?}",bank.response_identity()),
            certificates:(0..32).filter_map(|i|bank.section_certificate(i).map(|v|Arc::as_ptr(v) as usize)).collect(),
            builds:stats.builds,designs:stats.coefficient_designs,hits:stats.hits,
            class:serde_json::json!({"bank_witness":bank.ordinary_scalar_cost_class().map(|w|serde_json::json!({
                "kind":format!("{:?}",w.kind()),"precision":format!("{:?}",w.precision()),
                "numerical_policy":w.numerical_policy(),"ramp_policy":w.ramp_policy(),"cost_policy":w.revision()})),
                "horizon":bank.horizon(),"quantum":bank.horizon().min(crate::processing::eq::ARITHMETIC_QUANTUM),
                "rate":bank.rate(),"channels":bank.channels(),"active_channels":bank.active_channels(),
                "eq_channels":bank.eq_channels(),"sections":bank.section_count()}) });
    }
    pub fn applied(&self, key: &c::DspKey, span: c::AcceptedOutputSpan) {
        self.record(
            "applied_receipt",
            key.token.get(),
            Some(key.document_revision.get()),
            Some(key),
            Instant::now(),
        );
        if !self.empirical_live.load(Ordering::Acquire) {
            return;
        }
        let mut events = self.events.lock().unwrap();
        if events.len() == 4096 {
            self.trace_overflow.store(true, Ordering::Release);
            return;
        }
        events.push(serde_json::json!({"event":"accepted_span","at_ns":self.ns(Instant::now()),
            "token":key.token.get(),"revision":key.dsp_revision.get(),"key":format!("{key:?}"),
            "output_epoch":span.output_epoch.get(),"span_start":span.span.start,"span_frames":span.span.frames}));
    }
    pub fn event_json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.events.lock().unwrap().clone())
    }
    pub fn event_at(&self, token: c::OperationToken, kind: &str) -> Option<u64> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|v| {
                v["token"].as_u64() == Some(token.get()) && v["event"].as_str() == Some(kind)
            })
            .filter_map(|v| v["at_ns"].as_u64())
            .min()
    }
    pub fn prepared_for(&self, token: c::OperationToken) -> Option<PreparedProbe> {
        self.prepared
            .lock()
            .unwrap()
            .iter()
            .find(|v| v.key.token == token)
            .cloned()
    }
    pub fn release_overlap(&self) {
        self.overlap_release.store(true, Ordering::Release);
        self.pulse();
    }
}

//! GPL-3.0-only. Fixed SPSC test-only decision/receipt trace and proposed envelope.
use super::*;
use serde_json::{Value, json};
use std::time::Instant;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub token: u64,
    pub revision: u64,
    pub document: u64,
    pub profile: u64,
    pub profile_revision: u64,
    pub identity: pcm::Identity,
}
impl Key {
    pub(crate) fn from(k: &contract::DspKey) -> Self {
        Self {
            token: k.token.get(),
            revision: k.dsp_revision.get(),
            document: k.document_revision.get(),
            profile: k.profile_id.get(),
            profile_revision: k.profile_revision.get(),
            identity: k.identity,
        }
    }
}
#[derive(Clone)]
pub(crate) struct ControlProof {
    pub epoch: Arc<AtomicU64>,
    pub version: u64,
    pub key: Key,
    pub no_other_work: bool,
}
impl ControlProof {
    pub(crate) fn capture(
        epoch: Arc<AtomicU64>,
        version: u64,
        key: &contract::DspKey,
        no_other_work: bool,
    ) -> Self {
        Self {
            epoch,
            version,
            key: Key::from(key),
            no_other_work,
        }
    }
}
#[derive(Clone, Copy, Debug)]
struct Record {
    at: Instant,
    seq: u64,
    event: &'static str,
    reason: &'static str,
    frame: u64,
    frames: usize,
    active: Option<Key>,
    second: Option<Key>,
    waiting: Option<Key>,
    queued: Option<Key>,
    latest: u64,
    phase: TopologyPhase,
    offset: u32,
    applied: bool,
    ramping: bool,
    ramp_offset: u32,
    source_valid: bool,
    source_idle: bool,
    free: usize,
    staged: usize,
    requested: usize,
    receipt: Option<Receipt>,
    returned: bool,
    normal: &'static str,
    proof_version: Option<u64>,
    observed_version: Option<u64>,
    no_other_work: bool,
    last_room: Option<(usize, usize, usize)>,
}
pub(crate) struct ProducerTrace {
    send: Producer<Record>,
    seq: Arc<AtomicU64>,
    overflow: Arc<AtomicBool>,
}
impl ProducerTrace {
    fn push(&mut self, mut r: Record) {
        r.seq = self.seq.fetch_add(1, Ordering::SeqCst);
        if self.send.push(r).is_err() {
            self.overflow.store(true, Ordering::Release);
        }
    }
}
pub(crate) struct Drain {
    render: Consumer<Record>,
    control: Consumer<Record>,
    overflow: Arc<AtomicBool>,
}
pub(crate) fn attach(renderer: &mut Renderer, port: &mut Port) -> Drain {
    let (rs, rr) = RingBuffer::new(2048);
    let (cs, cr) = RingBuffer::new(512);
    let seq = Arc::new(AtomicU64::new(1));
    let overflow = Arc::new(AtomicBool::new(false));
    renderer.dsp.as_mut().unwrap().probe = Some(ProducerTrace {
        send: rs,
        seq: seq.clone(),
        overflow: overflow.clone(),
    });
    port.probe = Some(ProducerTrace {
        send: cs,
        seq,
        overflow: overflow.clone(),
    });
    Drain {
        render: rr,
        control: cr,
        overflow,
    }
}
impl Drain {
    pub(crate) fn finish(mut self, origin: Instant) -> Value {
        let mut v = Vec::new();
        while let Ok(r) = self.render.pop() {
            v.push(r)
        }
        while let Ok(r) = self.control.pop() {
            v.push(r)
        }
        v.sort_by_key(|r| r.seq);
        let key = |k: Option<Key>| {
            k.map(|k|json!({"token":k.token,"revision":k.revision,"document":k.document,"profile":k.profile,"profile_revision":k.profile_revision,"identity":format!("{:?}",k.identity)}))
        };
        let rows=v.into_iter().map(|r|json!({"at_ns":r.at.duration_since(origin).as_nanos() as u64,"sequence":r.seq,"event":r.event,"reason":r.reason,"frame":r.frame,"frames":r.frames,"active":key(r.active),"second":key(r.second),"waiting":key(r.waiting),"queued":key(r.queued),"latest":r.latest,"phase":format!("{:?}",r.phase),"offset":r.offset,"applied":r.applied,"ramping":r.ramping,"ramp_offset":r.ramp_offset,"source_valid":r.source_valid,"source_idle":r.source_idle,"reply_free":r.free,"staged_len":r.staged,"requested_events":r.requested,"normal_proposal":r.normal,"proof_version":r.proof_version,"observed_control_version":r.observed_version,"proof_no_other_work":r.no_other_work,"last_room_check":r.last_room.map(|(free,staged,requested)|json!({"reply_free":free,"staged_len":staged,"requested_events":requested})),"receipt":r.receipt.map(|q|format!("{q:?}")),"receipt_token":r.receipt.map(|q|q.token.get()),"receipt_revision":r.receipt.map(|q|q.revision.get()),"receipt_state":r.receipt.map(|q|format!("{:?}",q.state)),"returned_owner":r.returned})).collect::<Vec<_>>();
        assert!(
            !self.overflow.load(Ordering::Acquire),
            "fixed select trace overflow"
        );
        json!({"render_capacity":2048,"control_capacity":512,"overflow":false,"records":rows})
    }
}
impl Prepared {
    pub(crate) fn proposed_normal_control(&mut self, p: ControlProof) {
        self.normal_proof = Some(p);
    }
}
impl Facade {
    pub(crate) fn proposed_normal(&self, candidate: Option<&Prepared>) -> &'static str {
        if self.second.is_some() || self.topology.processing() || self.topology.recovering() {
            return "UnverifiedAudibleOverlap";
        }
        if !self.applied {
            return "PriorAppliedPending";
        }
        if self.ramping
            || self.gain_pending
            || self.ramp_offset > 0 && self.accepted_ramp_frames < self.ramp_offset
        {
            return "RampPending";
        }
        if !self.sources.probe_idle() || self.active.as_ref().is_some_and(|p| p.source_pending()) {
            return "SourceExchangeOverlap";
        }
        if self.staged_len != 0 || self.replies.slots() != REPLY_CELLS {
            return "UnconsumedReceiptDependency";
        }
        let Some(active) = self.active.as_ref() else {
            return "NoActiveOwner";
        };
        let Some(c) = candidate else {
            return "NoCurrentCandidate";
        };
        let Some(p) = &c.normal_proof else {
            return "NoControlProof";
        };
        if p.epoch.load(Ordering::Acquire) != p.version {
            return "StaleControlVersion";
        }
        if !p.no_other_work {
            return "OtherControlWork";
        }
        let latest = self.latest.load(Ordering::Acquire);
        let prospective = c.key.dsp_revision.get() > latest && c.live.as_ref().is_some_and(|live| {
            matches!(live.ticket.phase(), LivePhase::Requested | LivePhase::Granted)
        });
        if p.key != Key::from(&c.key) || (c.key.dsp_revision.get() != latest && !prospective)
        {
            return "StaleCurrentOperation";
        }
        if c.effective_identity() != active.effective_identity() {
            return "SourceMismatch";
        }
        if c.compiled.rate() != 48000
            || c.compiled.channels() != 2
            || c.compiled.eq_channels() != 3
            || c.compiled.precision() != pcm::Precision::F64
            || c.compiled.horizon() != 2400
            || c.compiled.coefficient_view().len() != 32
            || c.ordinary_class().is_err()
        {
            return "UnqualifiedCostGeometry";
        }
        if self
            .waiting
            .as_ref()
            .is_some_and(|x| Key::from(&x.key) != p.key)
            || self
                .receive
                .peek()
                .ok()
                .is_some_and(|x| Key::from(&x.key) != p.key)
        {
            return "OtherCandidate";
        }
        if p.epoch.load(Ordering::Acquire) != p.version {
            return "StaleControlVersion";
        }
        "EligibleProposedNormal32V1"
    }
    pub(super) fn probe_record(
        &mut self,
        event: &'static str,
        reason: &'static str,
        requested: usize,
        receipt: Option<Receipt>,
        returned: bool,
    ) {
        if self.probe.is_none() {
            return;
        }
        let candidate = self
            .waiting
            .as_deref()
            .or_else(|| self.receive.peek().ok().map(|p| &**p));
        let r = Record {
            at: Instant::now(),
            seq: 0,
            event,
            reason,
            frame: self.probe_frame,
            frames: self.probe_frames,
            active: self.active.as_ref().map(|p| Key::from(&p.key)),
            second: self.second.as_ref().map(|p| Key::from(&p.key)),
            waiting: self.waiting.as_ref().map(|p| Key::from(&p.key)),
            queued: self.receive.peek().ok().map(|p| Key::from(&p.key)),
            latest: self.latest.load(Ordering::Acquire),
            phase: self.topology.staged.phase,
            offset: self.topology.offset,
            applied: self.applied,
            ramping: self.ramping,
            ramp_offset: self.ramp_offset,
            source_valid: self.sources.probe_source_valid(candidate),
            source_idle: self.sources.probe_idle(),
            free: self.replies.slots(),
            staged: self.staged_len,
            requested,
            receipt,
            returned,
            normal: self.proposed_normal(candidate),
            proof_version: candidate
                .and_then(|c| c.normal_proof.as_ref())
                .map(|p| p.version),
            observed_version: candidate
                .and_then(|c| c.normal_proof.as_ref())
                .map(|p| p.epoch.load(Ordering::Acquire)),
            last_room: self.probe_room.get(),
            no_other_work: candidate
                .and_then(|c| c.normal_proof.as_ref())
                .is_some_and(|p| p.no_other_work),
        };
        self.probe.as_mut().unwrap().push(r)
    }
}
impl Port {
    pub(super) fn probe_taken(&mut self, receipt: Receipt, returned: bool) {
        if let Some(p) = &mut self.probe {
            p.push(Record {
                at: Instant::now(),
                seq: 0,
                event: "reply_take",
                reason: "OriginalControlPop",
                frame: receipt.span.map_or(0, |s| s.span.start),
                frames: receipt.span.map_or(0, |s| s.span.frames as usize),
                active: None,
                second: None,
                waiting: None,
                queued: None,
                latest: self.latest.load(Ordering::Acquire),
                phase: TopologyPhase::Idle,
                offset: 0,
                applied: false,
                ramping: false,
                ramp_offset: 0,
                source_valid: false,
                source_idle: false,
                free: REPLY_CELLS - self.replies.slots(),
                staged: 0,
                requested: 0,
                receipt: Some(receipt),
                returned,
                normal: "ControlOnly",
                proof_version: None,
                observed_version: None,
                no_other_work: false,
                last_room: None,
            })
        }
    }
}

pub(crate) fn normal_current(renderer: &Renderer) -> &'static str {
    let f = renderer.dsp.as_ref().unwrap();
    let c = f
        .waiting
        .as_deref()
        .or_else(|| f.receive.peek().ok().map(|p| &**p));
    f.proposed_normal(c)
}

//! App-lifetime serial decoder owner support. A task completes on its original
//! worker; only the original output thread is replaced and joined per task.
//! The app owns and joins the persistent decoder thread when it closes/replaces it.
use super::*;

#[cfg(test)]
thread_local! {
    pub(crate) static CONTINUATION_NOTIFICATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub struct Port {
    gate: Arc<StartGate>,
    cancel: Cancellation,
    ready: mpsc::Receiver<Ready>,
    ready_notification_error: std::cell::Cell<Option<t::Error>>,
    cursors: Consumer<Observation>,
    last: t::Cursor,
    submissions: t::Submissions,
    started: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    gain: Arc<Level>,
    completion: mpsc::Receiver<Completion>,
    owner_joined: bool,
    successors: mpsc::SyncSender<Continuation>,
    bridge: mpsc::SyncSender<BridgeCommand>,
    dsp: mpsc::Receiver<t::Result<t::dsp::Port>>,
    source_retired: mpsc::Receiver<pcm::Identity>,
    source_events: Arc<AtomicBool>,
    boundary: Arc<t::boundary::Session>,
    #[cfg(test)]
    decoder_origin: (u64, u64),
}
/// Test-only original-owner observation. No completion channel, state advance,
/// wake, fault preference, cleanup/EOF receipt or successor permit is supplied.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecoderOutcomeStage {
    Pending = 0,
    /// A real drain pump returned Ok with IncompatibleTuple retained. Not final.
    Draining = 1,
    /// Main pump loop selected its fault before unconditional cancellation.
    /// A later cleanup unwind can still become a returned DecoderPanicked.
    PumpFixed = 2,
    /// The actual decode_run invocation returned/unwound. No output join implied.
    Returned = 3,
    RejectedBeforeRun = 4,
    OutputSetupFailedBeforeRun = 5,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecoderOutcomeKind {
    Clean = 0,
    IncompatibleTuple = 1,
    Canceled = 2,
    OtherFault = 3,
    DecoderPanicked = 4,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DecoderOutcomeSnapshot {
    pub output_epoch: u64,
    /// Initial Request origin; compatible source promotion never rewrites it.
    pub source_generation: u64,
    /// Initial Request decoder origin, not the latest planner/candidate's ID.
    pub decode_generation: u64,
    pub stage: DecoderOutcomeStage,
    pub outcome: Option<DecoderOutcomeKind>,
    /// Independently read original cancellation fence, never an ACK/join.
    pub canceled: bool,
}
#[cfg(test)]
impl Cancellation {
    pub(super) fn test_publish_decoder_drain(&self) {
        // Original decoder is the sole writer. Do not regress a later phase.
        let _ = self.0.decoder_outcome.compare_exchange(
            0,
            ((DecoderOutcomeStage::Draining as u8) << 4)
                | DecoderOutcomeKind::IncompatibleTuple as u8,
            Ordering::Release,
            Ordering::Relaxed,
        );
    }
    pub(super) fn test_publish_decoder_outcome(
        &self,
        stage: DecoderOutcomeStage,
        fault: Option<&Fault>,
    ) {
        let kind = match fault {
            None => DecoderOutcomeKind::Clean,
            Some(Fault::Transport(t::Error::IncompatibleTuple)) => {
                DecoderOutcomeKind::IncompatibleTuple
            }
            Some(Fault::Transport(t::Error::Canceled)) => DecoderOutcomeKind::Canceled,
            Some(Fault::DecoderPanicked) => DecoderOutcomeKind::DecoderPanicked,
            Some(_) => DecoderOutcomeKind::OtherFault,
        };
        self.0
            .decoder_outcome
            .store(((stage as u8) << 4) | kind as u8, Ordering::Release);
    }
}
/// Read-only copied setup/control state. Validation and an acquired output are
/// independent of Start/native write/consumption. Reading grants none of them.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StartupDiagnostic {
    pub requested: DesiredState,
    pub validated: bool,
    pub canceled: bool,
    pub started: bool,
    pub ended: bool,
    pub boundary_enabled: bool,
    pub physical_finished: bool,
    pub registration_required: bool,
}
pub struct Task<O: OutputFactory> {
    gate: Arc<StartGate>,
    request: Request,
    output: O,
    cancel: Cancellation,
    ready: mpsc::SyncSender<Ready>,
    cursors: Producer<Observation>,
    started: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    gain: Arc<Level>,
    completion: mpsc::SyncSender<Completion>,
    successors: mpsc::Receiver<Continuation>,
    bridge: mpsc::Receiver<BridgeCommand>,
    continuous: bool,
    atomic_admission: bool,
    dsp: mpsc::SyncSender<t::Result<t::dsp::Port>>,
    source_retired: SourceRetiredSink,
    output_setup: Option<crate::eq_contract::OutputSetupIntent>,
    pub(super) initial_dsp_setup: Option<InitialProcessingSetup>,
    pub(super) construction_gate: Option<Arc<dyn construction::Gate>>,
    boundary: Arc<t::boundary::Session>,
}
#[derive(Clone,Copy)]struct AttachmentRow{nonce:u64,stamp:provider::Stamp,identity:Option<pcm::Identity>,phase:u8}
#[derive(Default)]
pub(super) struct AttachmentSet{next:u64,rows:[Option<AttachmentRow>;2],pub(super) cleanup_failed:bool}
/// Reserved before SQL; drop rolls back only an unbound source admission.
pub(super) struct SourceAttachment{cancel:Cancellation,stamp:provider::Stamp,slot:usize,nonce:u64,thread:std::thread::ThreadId}
impl SourceAttachment{
    pub(super) fn matches_identity(&self,id:pcm::Identity)->bool{
        self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).rows[self.slot].is_some_and(|r|r.nonce==self.nonce&&r.identity==Some(id))}
    pub(super) fn admitted(self)->Result<Self>{self.update(0,1,None)?;Ok(self)}
    pub(super) fn bind(&self,s:&t::worker::Segment)->Result<()>{
        if !stamp_matches(self.stamp,s){return Err(t::Error::Stale.into());}self.update(1,2,Some(s.identity))
    }
    fn update(&self,from:u8,to:u8,identity:Option<pcm::Identity>)->Result<()>{
        if self.thread!=std::thread::current().id(){return Err(t::Error::Stale.into());}
        let mut rows=self.cancel.0.attachments.lock().map_err(|_|Fault::Disconnected)?;
        let row=rows.rows[self.slot].as_mut().ok_or(Fault::InvalidRequest)?;
        if row.nonce!=self.nonce||row.stamp!=self.stamp||row.phase!=from{return Err(t::Error::Stale.into());}
        row.phase=to;row.identity=identity;Ok(())
    }
    pub(super) fn retire(self)->Result<()>{
        if self.thread!=std::thread::current().id(){return Err(t::Error::Stale.into());}
        let mut rows=self.cancel.0.attachments.lock().map_err(|_|Fault::Disconnected)?;
        let row=rows.rows[self.slot].ok_or(Fault::InvalidRequest)?;
        if row.nonce!=self.nonce||row.stamp!=self.stamp||!matches!(row.phase,1|2){return Err(t::Error::Stale.into());}
        rows.rows[self.slot]=None;drop(rows);Ok(())
    }
}
impl Drop for SourceAttachment{fn drop(&mut self){let mut rows=self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner());
    if rows.rows[self.slot].is_some_and(|r|r.nonce==self.nonce&&r.phase<2){rows.rows[self.slot]=None;}}}
fn stamp_matches(s:provider::Stamp,segment:&t::worker::Segment)->bool{let i=segment.identity;
    i.source_generation==s.source_generation&&i.session==s.session&&i.output_epoch==s.output_epoch&&i.device_generation==s.device_generation&&
    i.settings_revision==s.settings_revision&&i.segment==s.track_segment&&i.handoff_ticket==s.handoff_ticket&&segment.decode_generation==s.decode_generation&&
    segment.membership_revision==s.membership_revision&&segment.query_revision==s.query_revision}
/// One owned source derivation from an actual completed Task permit.
#[cfg(feature = "native-owner-hooks")]
pub(crate) struct SourceTaskRetirementPermit{_attachment:SourceAttachment}
/// Original task allocation/full request, captured only from its actual Task.
pub(crate) struct TaskBinding{cancel:Cancellation,stamp:provider::Stamp,thread:std::thread::ThreadId}
/// Non-Clone receipt minted only after original decoder return, output join and
/// finalization. Port/Engine cancellation clones are signal-only, not source I/O.
pub(crate) struct TaskRetirementPermit {
    #[cfg_attr(not(feature = "native-owner-hooks"), allow(
        dead_code, reason = "The native verification hooks inspect the original binding"
    ))]
    binding: TaskBinding,
}
impl TaskBinding{
    pub(super) fn admission_failed(&self){self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).cleanup_failed=true;}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn observed_source_stamp(&self,id:pcm::Identity)->Option<provider::Stamp>{
        self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).rows.iter().flatten().find(|r|r.phase>=2&&r.identity==Some(id)).map(|r|r.stamp)
    }
    pub(super) fn admission_safe(&self)->bool{!self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).cleanup_failed}
    pub(super) fn retiring_stamps(&self)->[Option<provider::Stamp>;2]{self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).rows.map(|r|r.filter(|r|r.phase>=2).map(|r|r.stamp))}
    pub(super) fn admission_cancel(&self)->Cancellation{self.cancel.clone()}

    pub(super) fn reserve_source(&self,stamp:provider::Stamp)->Result<SourceAttachment>{
        if self.thread!=std::thread::current().id()||stamp.output_epoch!=self.stamp.output_epoch||stamp.session!=self.stamp.session||
            stamp.device_generation!=self.stamp.device_generation||stamp.settings_revision!=self.stamp.settings_revision{return Err(t::Error::Stale.into());}
        let mut set=self.cancel.0.attachments.lock().map_err(|_|Fault::Disconnected)?;
        if set.rows.iter().flatten().any(|r|r.stamp==stamp){return Err(t::Error::Stale.into());}
        let slot=set.rows.iter().position(Option::is_none).ok_or(t::Error::HandoffCapacity)?;
        set.next=set.next.checked_add(1).ok_or(t::Error::Capacity)?;let nonce=set.next;
        set.rows[slot]=Some(AttachmentRow{nonce,stamp,identity:None,phase:0});
        Ok(SourceAttachment{cancel:self.cancel.clone(),stamp,slot,nonce,thread:self.thread})
    }
    pub(crate) fn source_bound(&self,s:&t::worker::Segment)->bool{self.thread==std::thread::current().id()&&
        self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).rows.iter().flatten().any(|r|r.phase==2&&r.identity==Some(s.identity)&&stamp_matches(r.stamp,s))}
    #[cfg(feature = "native-owner-hooks")]
    pub(crate) fn native_cancel(&self)->decoder_core::Cancellation{self.cancel.native()}
    #[cfg(feature = "native-owner-hooks")]
    pub(crate) fn request_cancel(&self)->t::Result<()>{self.cancel.request()}
    pub(crate) fn owns_transport(&self,cancel:&t::Cancellation)->bool{
        self.cancel.0.transport.lock().unwrap_or_else(|e|e.into_inner()).as_ref()
            .is_some_and(|c|c.cancellation(self.stamp.output_epoch).same_original(cancel))
    }
    #[cfg(feature = "native-owner-hooks")]
    pub(crate) fn stamp(&self)->provider::Stamp{self.stamp}
}
#[cfg(feature = "native-owner-hooks")]
impl TaskRetirementPermit{
    pub(crate) fn authorizes(&self,binding:&TaskBinding,segment:&t::worker::Segment)->bool{
        let a=&self.binding;
        a.thread==std::thread::current().id()&&a.thread==binding.thread&&a.stamp==binding.stamp&&
        Arc::ptr_eq(&a.cancel.0,&binding.cancel.0)&&a.cancel.0.epoch==a.stamp.output_epoch&&binding.source_bound(segment)
    }
    pub(crate) fn derive_source(&self,binding:&TaskBinding,segment:&t::worker::Segment)->Result<SourceTaskRetirementPermit>{
        if !self.authorizes(binding,segment){return Err(t::Error::Stale.into());}
        let mut set=binding.cancel.0.attachments.lock().map_err(|_|Fault::Disconnected)?;
        let(slot,row)=set.rows.iter_mut().enumerate().find_map(|(i,r)|r.as_mut().filter(|r|r.phase==2&&r.identity==Some(segment.identity)).map(|r|(i,r))).ok_or(Fault::InvalidRequest)?;
        row.phase=3;
        Ok(SourceTaskRetirementPermit{_attachment:SourceAttachment{cancel:binding.cancel.clone(),stamp:row.stamp,slot,nonce:row.nonce,thread:binding.thread}})
    }
}
struct Completion {
    report: Retirement,
    owner_joined: bool,
}
#[derive(Clone)]
pub(super) struct SourceRetiredSink {
    send: mpsc::SyncSender<pcm::Identity>,
    enabled: Arc<AtomicBool>,
}
impl SourceRetiredSink {
    pub(super) fn publish(
        &self,
        identity: pcm::Identity,
    ) -> std::result::Result<(), t::SourceFault> {
        if !self.enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        self.send.try_send(identity).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => t::SourceFault::ResourceLimit,
            mpsc::TrySendError::Disconnected(_) => t::SourceFault::Internal,
        })
    }
}
/// One bounded independent original-worker command, including non-continuous
/// playback. Wake is the Application owner's preinstalled nonblocking callback.
pub(super) enum BridgeCommand {
    Prepare {
        identity: pcm::Identity,
        intent: crate::eq_contract::ProcessingIntent,
        reply: mpsc::SyncSender<t::Result<t::worker::PreparedBridge>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    },
    Commit {
        serial: crate::eq_contract::CutoverSerial,
        reply: mpsc::SyncSender<t::Result<bool>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    },
    Discard {
        serial: crate::eq_contract::CutoverSerial,
        reply: mpsc::SyncSender<t::Result<()>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    },
}
pub enum Continuation {
    RegisterBoundary(Box<crate::worker::playback_authority::BoundaryRegistrationWork>),
    Next(Box<engine::Input>),
    PreparedNext {
        input: Box<engine::Input>,
        serial: u64,
        policy: t::boundary::PolicyWord,
    },
    /// Exact same original candidate, revalidated by its Queue/SQL issuer.
    /// This transports no Input and cannot open another source.
    Rebind(t::SuccessorAuthorization),
    /// Same accepted source input before native B Ready. The decoder replaces
    /// only its captured scalar authorization on that exact original input;
    /// actual B identity still comes from original provider activation.
    RebindPending {
        source: u64,
        serial: u64,
        policy: t::boundary::PolicyWord,
        predecessor: pcm::Identity,
    },
    Discard {
        source: u64,
    },
    /// Revocable logical no-next result; unlike Finish this does not promote
    /// a terminal End or revoke preparation of a later current-policy target.
    Exhausted,
    Finish,
}
impl Continuation {
    pub(super) fn is_next(&self) -> bool {
        matches!(self, Self::Next(_) | Self::PreparedNext { .. })
    }
    pub(super) fn into_next(
        self,
    ) -> Option<(Box<engine::Input>, Option<(u64, t::boundary::PolicyWord)>)> {
        match self {
            Self::Next(input) => Some((input, None)),
            Self::PreparedNext {
                input,
                serial,
                policy,
            } => Some((input, Some((serial, policy)))),
            Self::Finish
            | Self::Rebind(_)
            | Self::Exhausted
            | Self::Discard { .. }
            | Self::RegisterBoundary(_)
            | Self::RebindPending { .. } => None,
        }
    }
}
/// Successful queue admission transfers preparation ownership even if wake
/// fails. It does not freeze PreparedNext's logical policy/render eligibility.
/// Retain the candidate until original discard/retirement/consumption proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContinuationReceipt {
    pub notification_error: Option<t::Error>,
}
/// This is actual task completion and output-thread join, not a claim that the
/// persistent decoder thread terminated. Its original join belongs to shutdown.
#[derive(Debug)]
pub struct Retirement {
    pub decoder: Option<Fault>,
    pub source_cleanup: Option<t::Error>,
    pub output: Option<OpenFailure>,
    pub cursor: t::Cursor,
    pub submissions: t::Submissions,
    pub output_ack: bool,
    pub source_retired: bool,
    pub output_released: bool,
}
impl Retirement {
    pub fn reusable(&self) -> bool {
        retirement::reusable(
            &self.decoder,
            &self.source_cleanup,
            &self.output,
            self.source_retired,
            self.output_released,
        )
    }
}
pub fn prepare<O: OutputFactory>(
    request: Request,
    output: O,
    signals: Signals,
) -> std::io::Result<(Port, Task<O>)> {
    request
        .validate()
        .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    let cancel = Cancellation::new(request.stamp.output_epoch, signals);
    let (ready_tx, ready_rx) = mpsc::sync_channel(2);
    let (next_tx, next_rx) = mpsc::sync_channel(1);
    let (bridge_tx, bridge_rx) = mpsc::sync_channel(1);
    let (cursor_tx, cursor_rx) = RingBuffer::new(4);
    let (completion_tx, completion_rx) = mpsc::sync_channel(1);
    let (dsp_tx, dsp_rx) = mpsc::sync_channel(1);
    let (source_tx, source_rx) = mpsc::sync_channel(2);
    let source_events = Arc::new(AtomicBool::new(false));
    let boundary = Arc::new(
        t::boundary::Session::new()
            .map_err(|e| std::io::Error::other(format!("Boundary setup: {e:?}")))?,
    );
    boundary
        .install_output_wake(&cancel.0.signals.output)
        .map_err(|error| std::io::Error::other(format!("Boundary output wake setup: {error:?}")))?;
    let started = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(StartGate::new(DesiredState::Playing));
    let state = Arc::new(AtomicU8::new(0));
    let gain = Arc::new(Level {
        gain: AtomicU64::new(request.gain.to_bits()),
        muted: AtomicBool::new(request.muted),
    });
    Ok((
        Port {
            gate: gate.clone(),
            cancel: cancel.clone(),
            ready: ready_rx,
            ready_notification_error: std::cell::Cell::new(None),
            cursors: cursor_rx,
            last: Default::default(),
            submissions: Default::default(),
            started: started.clone(),
            state: state.clone(),
            gain: gain.clone(),
            completion: completion_rx,
            owner_joined: false,
            successors: next_tx,
            bridge: bridge_tx,
            dsp: dsp_rx,
            source_retired: source_rx,
            source_events: source_events.clone(),
            boundary: boundary.clone(),
            #[cfg(test)]
            decoder_origin: (
                request.stamp.source_generation,
                request.stamp.decode_generation,
            ),
        },
        Task {
            gate,
            request,
            output,
            cancel,
            ready: ready_tx,
            cursors: cursor_tx,
            started,
            state,
            gain,
            completion: completion_tx,
            successors: next_rx,
            bridge: bridge_rx,
            continuous: false,
            atomic_admission: false,
            dsp: dsp_tx,
            source_retired: SourceRetiredSink {
                send: source_tx,
                enabled: source_events,
            },
            output_setup: None,
            initial_dsp_setup: None,
            construction_gate: None,
            boundary,
        },
    ))
}
impl Port {
    #[cfg(test)]
    pub(crate) fn decoder_outcome_diagnostic(&self) -> DecoderOutcomeSnapshot {
        let code = self.cancel.0.decoder_outcome.load(Ordering::Acquire);
        let stage = match code >> 4 {
            0 => DecoderOutcomeStage::Pending,
            1 => DecoderOutcomeStage::Draining,
            2 => DecoderOutcomeStage::PumpFixed,
            3 => DecoderOutcomeStage::Returned,
            4 => DecoderOutcomeStage::RejectedBeforeRun,
            5 => DecoderOutcomeStage::OutputSetupFailedBeforeRun,
            _ => unreachable!("original decoder stage encoding"),
        };
        let outcome = (stage != DecoderOutcomeStage::Pending).then(|| match code & 15 {
            0 => DecoderOutcomeKind::Clean,
            1 => DecoderOutcomeKind::IncompatibleTuple,
            2 => DecoderOutcomeKind::Canceled,
            3 => DecoderOutcomeKind::OtherFault,
            4 => DecoderOutcomeKind::DecoderPanicked,
            _ => unreachable!("original decoder outcome encoding"),
        });
        DecoderOutcomeSnapshot {
            output_epoch: self.cancel.0.epoch,
            source_generation: self.decoder_origin.0,
            decode_generation: self.decoder_origin.1,
            stage,
            outcome,
            canceled: self.cancel.requested(),
        }
    }
    /// One accepted original-owner request; notification failure does not
    /// permit replay. Keep this exact receiver through cancellation/retirement.
    pub fn register_boundary(
        &self,
        track: crate::query::TrackId,
        facts: crate::metadata::technical::Facts,
        proof: crate::worker::playback_authority::BoundaryProof,
    ) -> Result<(
        ContinuationReceipt,
        mpsc::Receiver<
            std::result::Result<
                crate::worker::playback_authority::BoundaryRegistrationReceipt,
                crate::worker::LibraryError,
            >,
        >,
    )> {
        let (reply, receiver) = mpsc::sync_channel(1);
        let receipt = self.send_continuation(Continuation::RegisterBoundary(Box::new(
            crate::worker::playback_authority::BoundaryRegistrationWork {
                track,
                facts,
                proof,
                reply,
            },
        )))?;
        Ok((receipt, receiver))
    }
    /// Original task's preallocated handle. Root/frontend and original SQL
    /// owners register it with exact authority before activate_boundary_policy.
    pub fn boundary_handle(&self) -> Arc<t::boundary::Session> {
        self.boundary.clone()
    }
    pub fn activate_boundary_policy(&self, policy: Arc<t::boundary::Policy>) -> t::Result<()> {
        self.boundary.activate(policy).map_err(|_| t::Error::Stale)
    }
    /// Snapshot only: no owner/payload clone, channel receive, subscription,
    /// state poll or authority mutation. Native write success remains separate.
    #[cfg(test)]
    pub(crate) fn startup_diagnostic(&self) -> StartupDiagnostic {
        let requested = match self.gate.desired.load(Ordering::Acquire) {
            value if value == DesiredState::Playing as u8 => DesiredState::Playing,
            value if value == DesiredState::Paused as u8 => DesiredState::Paused,
            _ => DesiredState::Stopped,
        };
        StartupDiagnostic {
            requested,
            validated: self.gate.validated.load(Ordering::Acquire),
            canceled: self.cancel.requested(),
            started: self.started.load(Ordering::Acquire),
            ended: self.state.load(Ordering::Acquire) == 2,
            boundary_enabled: self.boundary.enabled(),
            physical_finished: self.boundary.physical_finished(),
            registration_required: self.gate.registration.get().is_some(),
        }
    }
    /// Seek/buffering/initial DSP validated, independently of Start and cursor.
    pub fn target_ready(&self) -> bool {
        self.target_validated() && !self.cancel.requested()
    }
    /// Sticky seek/setup evidence, retained through cancellation. This is not
    /// permission to Start and never substitutes for a consumed clock cursor.
    pub fn target_validated(&self) -> bool {
        self.gate.validated.load(Ordering::Acquire)
    }
    /// Releases an already prepared target. Cancellation remains irreversible.
    pub fn play_prepared(&self) -> t::Result<()> {
        if !self.target_ready() {
            return Err(t::Error::Stale);
        }
        self.gate
            .desired
            .store(DesiredState::Playing as u8, Ordering::Release);
        self.cancel.0.signals.output.wake()
    }
    pub(crate) fn output_owner_joined(&self) -> bool {
        self.owner_joined
    }
    pub(crate) fn enable_source_retirement_events(&self) {
        self.source_events.store(true, Ordering::Release);
    }
    pub(crate) fn take_source_retired(&self) -> Option<pcm::Identity> {
        self.source_retired.try_recv().ok()
    }
    /// Independently consume the setup-only DSP lane. No compiler descriptor is
    /// created or automatically activated by this transport plumbing.
    pub fn take_dsp(&self) -> Option<t::Result<t::dsp::Port>> {
        self.dsp.try_recv().ok()
    }
    pub fn prepare_float_bridge(
        &self,
        identity: pcm::Identity,
        intent: crate::eq_contract::ProcessingIntent,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(
        ContinuationReceipt,
        mpsc::Receiver<t::Result<t::worker::PreparedBridge>>,
    )> {
        let (reply, receive) = mpsc::sync_channel(1);
        let receipt = self.send_bridge(BridgeCommand::Prepare {
            identity,
            intent,
            reply,
            wake,
        })?;
        Ok((receipt, receive))
    }
    /// The original queued request remains retained through old publication and
    /// an occupied render barrier. Its receiver completes true only after actual
    /// worker W publication; Busy never asks Application to replay this send.
    pub fn commit_float_bridge(
        &self,
        serial: crate::eq_contract::CutoverSerial,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(ContinuationReceipt, mpsc::Receiver<t::Result<bool>>)> {
        let (reply, receive) = mpsc::sync_channel(1);
        let receipt = self.send_bridge(BridgeCommand::Commit {
            serial,
            reply,
            wake,
        })?;
        Ok((receipt, receive))
    }
    pub fn discard_float_bridge(
        &self,
        serial: crate::eq_contract::CutoverSerial,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(ContinuationReceipt, mpsc::Receiver<t::Result<()>>)> {
        let (reply, receive) = mpsc::sync_channel(1);
        let receipt = self.send_bridge(BridgeCommand::Discard {
            serial,
            reply,
            wake,
        })?;
        Ok((receipt, receive))
    }
    fn send_bridge(&self, command: BridgeCommand) -> Result<ContinuationReceipt> {
        self.bridge.try_send(command).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => Fault::Transport(t::Error::Busy),
            mpsc::TrySendError::Disconnected(_) => Fault::Disconnected,
        })?;
        Ok(ContinuationReceipt {
            notification_error: self.cancel.0.signals.decoder.wake().err(),
        })
    }
    pub fn continue_with(&self, next: Option<engine::Input>) -> Result<ContinuationReceipt> {
        let next = next.map_or(Continuation::Finish, |input| {
            Continuation::Next(Box::new(input))
        });
        self.send_continuation(next)
    }
    /// Preparation ownership receipt only. Renderer still owns the original
    /// first-B-processing cut; original Queue/source issuer retains rich proof.
    pub fn prepare_successor(
        &self,
        input: engine::Input,
        serial: u64,
        policy: t::boundary::PolicyWord,
    ) -> Result<ContinuationReceipt> {
        if !self.boundary.enabled()
            || self.boundary.physical_finished()
            || !matches!(
                self.boundary.gate.snapshot().state(),
                t::boundary::State::Ineligible | t::boundary::State::Eligible
            )
            || self.boundary.gate.snapshot().authorization() != serial
            || self.boundary.policy().map(|p| p.load().mode()) != Some(policy.mode())
        {
            return Err(Fault::Transport(t::Error::Stale));
        }
        self.send_continuation(Continuation::PreparedNext {
            input: Box::new(input),
            serial,
            policy,
        })
    }
    pub fn rebind_successor(
        &self,
        descriptor: t::SuccessorAuthorization,
    ) -> Result<ContinuationReceipt> {
        let expected = self.boundary.gate.snapshot();
        if !self.boundary.enabled()
            || self.boundary.physical_finished()
            || expected.authorization() != descriptor.serial
            || !matches!(expected.state(), t::boundary::State::Ineligible)
            || self.boundary.policy().map(|p| p.load().mode()) != Some(descriptor.policy.mode())
        {
            return Err(Fault::Transport(t::Error::Stale));
        }
        self.send_continuation(Continuation::Rebind(descriptor))
    }
    pub fn rebind_pending_successor(
        &self,
        source: u64,
        serial: u64,
        policy: t::boundary::PolicyWord,
        predecessor: pcm::Identity,
    ) -> Result<ContinuationReceipt> {
        let expected = self.boundary.gate.snapshot();
        if source == 0
            || !self.boundary.enabled()
            || self.boundary.physical_finished()
            || expected.authorization() != serial
            || expected.state() != t::boundary::State::Ineligible
            || self.boundary.policy().map(|p| p.load().mode()) != Some(policy.mode())
        {
            return Err(Fault::Transport(t::Error::Stale));
        }
        self.send_continuation(Continuation::RebindPending {
            source,
            serial,
            policy,
            predecessor,
        })
    }
    pub fn prepare_exhaustion(&self) -> Result<ContinuationReceipt> {
        if !self.boundary.enabled()
            || !matches!(
                self.boundary.gate.snapshot().state(),
                t::boundary::State::Ineligible | t::boundary::State::Eligible
            )
        {
            return Err(Fault::Transport(t::Error::Stale));
        }
        self.send_continuation(Continuation::Exhausted)
    }
    pub fn discard_successor(&self, source: u64) -> Result<ContinuationReceipt> {
        if source == 0
            || !self.boundary.enabled()
            || !matches!(
                self.boundary.gate.snapshot().state(),
                t::boundary::State::Ineligible | t::boundary::State::PolicyDraining
            )
        {
            return Err(Fault::Transport(t::Error::Stale));
        }
        self.send_continuation(Continuation::Discard { source })
    }
    fn send_continuation(&self, next: Continuation) -> Result<ContinuationReceipt> {
        self.successors
            .try_send(next)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => Fault::Transport(t::Error::Busy),
                mpsc::TrySendError::Disconnected(_) => Fault::Disconnected,
            })?;
        // Successful send transfers preparation ownership, even after a failed
        // wake. It does not freeze the logical policy of PreparedNext.
        let wake = || self.cancel.0.signals.decoder.wake().err();
        #[cfg(test)]
        let notification_error = CONTINUATION_NOTIFICATION.with(|active| {
            let previous = active.replace(true);
            let result = wake();
            active.set(previous);
            result
        });
        #[cfg(not(test))]
        let notification_error = wake();
        Ok(ContinuationReceipt {
            notification_error,
        })
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub fn request_stop(&self) -> t::Result<()> {
        self.cancel.request()
    }
    pub(crate) fn request_stop_for_settings_restart(&self) -> t::Result<()> {
        self.cancel.0.settings_restart.store(true, Ordering::Release);
        self.request_stop()
    }
    pub fn applied(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }
    pub fn ended(&self) -> bool {
        self.state.load(Ordering::Acquire) == 2
    }
    pub fn take_ready(&self) -> Option<Ready> {
        let ready = self.ready.try_recv().ok();
        if ready.is_some() {
            // Capacity release is a real producer wake, including receive
            // racing the worker's transition from Full to kernel wait.
            if let Err(error) = self.cancel.0.signals.decoder.wake() {
                self.ready_notification_error
                    .set(self.ready_notification_error.get().or(Some(error)));
            }
        }
        ready
    }
    pub fn ready_notification_error(&self) -> Option<t::Error> {
        self.ready_notification_error.get()
    }
    pub fn set_gain(&self, gain: f64, muted: bool) -> t::Result<()> {
        pcm::Gain::new(gain, muted)?;
        self.gain.gain.store(gain.to_bits(), Ordering::Release);
        self.gain.muted.store(muted, Ordering::Release);
        Ok(())
    }
    pub fn submissions(&self) -> t::Submissions {
        self.submissions
    }
    pub fn cursor(&mut self) -> t::Cursor {
        for _ in 0..4 {
            match self.cursors.pop() {
                Ok(value) => {
                    self.last = value.cursor;
                    self.submissions = value.submissions;
                }
                Err(_) => break,
            }
        }
        self.last
    }
    pub fn take_retirement(&mut self) -> Option<Retirement> {
        let completion = self.completion.try_recv().ok()?;
        Some(self.accept_completion(completion))
    }
    fn accept_completion(&mut self, completion: Completion) -> Retirement {
        // Completion follows original output join (or rejection before spawn).
        // No producer remains: stale display telemetry must not overwrite it.
        self.cursor();
        self.owner_joined = completion.owner_joined;
        let result = completion.report;
        self.last = result.cursor;
        self.submissions = result.submissions;
        result
    }
    pub fn poll_retirement(&mut self) -> Result<Option<Retirement>> {
        match self.completion.try_recv() {
            Ok(completion) => Ok(Some(self.accept_completion(completion))),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(Fault::Disconnected),
        }
    }
}
impl Drop for Port {
    fn drop(&mut self) {
        let _ = self.cancel.request();
    }
}
impl<O: OutputFactory> Task<O> {
    pub(super) fn require_boundary_registration(&self) -> Result<()> {
        self.gate
            .registration
            .set(self.boundary.clone())
            .map_err(|_| Fault::InvalidRequest)
    }
    pub(super) fn atomic_admission(&mut self) {
        self.atomic_admission = true;
    }
    pub(super) fn desired_state(&mut self, desired: DesiredState) {
        self.gate.desired.store(desired as u8, Ordering::Release);
    }
    pub(super) fn capture_output_intent(
        &mut self,
        intent: crate::eq_contract::OutputSetupIntent,
    ) -> Result<()> {
        intent.validate().map_err(|_| Fault::InvalidRequest)?;
        if self.output_setup.is_some() {
            return Err(Fault::Transport(t::Error::Busy));
        }
        self.output_setup = Some(intent);
        Ok(())
    }
    pub(super) fn source_retired_sink(&self) -> SourceRetiredSink {
        self.source_retired.clone()
    }
    pub(super) fn continuous(&mut self) {
        self.continuous = true;
    }
    /// Queued task canceled before any provider/output acquisition.
    pub fn reject(self, fault: Fault, owner_safe: bool) {
        #[cfg(test)]
        self.cancel
            .test_publish_decoder_outcome(DecoderOutcomeStage::RejectedBeforeRun, Some(&fault));
        let _ = self.completion.send(Completion {
            owner_joined: false,
            report: Retirement {
                decoder: Some(fault),
                source_cleanup: None,
                output: None,
                cursor: Default::default(),
                submissions: Default::default(),
                output_ack: false,
                source_retired: owner_safe,
                output_released: true,
            },
        });
    }
    pub(super) fn original_binding(&self)->TaskBinding{
        TaskBinding{cancel:self.cancel.clone(),stamp:self.request.stamp,thread:std::thread::current().id()}
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancel.clone()
    }
    /// Called synchronously on the one provider owner. Native/decoder ownership
    /// cannot escape this call, including panic/failed cleanup paths.
    pub fn run<P: DecodeOwner>(self, factory: impl FnOnce() -> Result<P>) -> bool {
        self.run_checked(factory, || true)
    }
    /// The app-wide provider can be poisoned by a failed optional native close
    /// even when source creation failed. Check its actual state before reporting
    /// the task reusable; never hide that state behind a clean empty worker.
    pub fn run_checked<P: DecodeOwner>(
        self,
        factory: impl FnOnce() -> Result<P>,
        owner_safe: impl FnOnce() -> bool,
    ) -> bool {
        self.run_checked_task(factory,|_permit|owner_safe())
    }
    pub(super) fn run_checked_task<P:DecodeOwner>(self,factory:impl FnOnce()->Result<P>,
        owner_safe:impl FnOnce(Option<TaskRetirementPermit>)->bool)->bool {
        let (spec_tx, spec_rx) = mpsc::sync_channel(1);
        let (plan_tx, plan_rx) = mpsc::sync_channel(1);
        let (render_tx, render_rx) = mpsc::sync_channel(1);
        let output_done = Arc::new(AtomicBool::new(false));
        let (c, done) = (self.cancel.clone(), output_done.clone());
        let request = self.request;
        let terminal_ready_without_successor = self.atomic_admission
            || self.gate.desired.load(Ordering::Acquire) != DesiredState::Playing as u8;
        let owner = thread::Builder::new()
            .name("kouphonic-typed-output".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    output_run_gated(
                        self.output,
                        request.settings,
                        &c,
                        spec_rx,
                        plan_tx,
                        render_rx,
                        self.cursors,
                        &self.state,
                        &self.started,
                        &self.gain,
                        Some(&self.gate),
                    )
                }));
                let result = result.unwrap_or(OutputExit {
                    fault: Some(OpenFailure {
                        primary: Fault::OutputPanicked,
                        cleanup: Some(t::Error::Invariant),
                        close: None,
                    }),
                    cursor: Default::default(),
                    submissions: Default::default(),
                    ack: false,
                    renderer: None,
                });
                let _ = c.request();
                done.store(true, Ordering::Release);
                let _ = c.0.signals.decoder.wake();
                result
            });
        let mut owner_joined = false;
        let mut report = match owner {
            Err(_) => {
                #[cfg(test)]
                self.cancel.test_publish_decoder_outcome(
                    DecoderOutcomeStage::OutputSetupFailedBeforeRun,
                    Some(&Fault::Disconnected),
                );
                Retirement {
                    decoder: Some(Fault::Disconnected),
                    source_cleanup: None,
                    output: None,
                    cursor: Default::default(),
                    submissions: Default::default(),
                    output_ack: false,
                    source_retired: true,
                    output_released: true,
                }
            }
            Ok(owner) => {
                // Keep a no-DSP fallback's original reservation across decoder
                // unwind, then original output join and Renderer destruction.
                let mut unbound_retirement = None;
                let decoded = catch_unwind(AssertUnwindSafe(|| {
                    decode_run(
                        request,
                        factory,
                        &self.cancel,
                        spec_tx,
                        plan_rx,
                        render_tx,
                        self.ready,
                        &output_done,
                        self.continuous.then_some(self.successors),
                        Some(self.dsp),
                        self.output_setup,
                        self.initial_dsp_setup,
                        terminal_ready_without_successor,
                        Some(self.boundary),
                        Some(self.bridge),
                        self.construction_gate,
                        &mut unbound_retirement,
                    )
                }));
                let mut decoded = decoded.unwrap_or(DecodeExit {
                    unbound_retirement: None,
                    fault: Some(Fault::DecoderPanicked),
                    cleanup: None,
                    retired: false,
                });
                decoded.unbound_retirement = unbound_retirement;
                #[cfg(test)]
                self.cancel.test_publish_decoder_outcome(
                    DecoderOutcomeStage::Returned,
                    decoded.fault.as_ref(),
                );
                let _ = self.cancel.request();
                // Decoder task has unwound/returned on its original owner. Join
                // the original output before dropping the final queue endpoint.
                let output = owner.join().unwrap_or(OutputExit {
                    fault: Some(OpenFailure {
                        primary: Fault::OutputPanicked,
                        cleanup: Some(t::Error::Invariant),
                        close: None,
                    }),
                    cursor: Default::default(),
                    submissions: Default::default(),
                    ack: false,
                    renderer: None,
                });
                owner_joined = true;
                #[cfg(feature="ordinary-owner-verification")]
                crate::ordinary_owner_verification::output_joined(request.stamp.output_epoch);
                retirement::finalize(decoded, output).into()
            }
        };
        // Only this original ordered boundary can construct the private permit.
        // No ACK/state/count, caller-supplied report or worker join constructs it.
        let permit=report.reusable().then(||TaskRetirementPermit{binding:TaskBinding{
            cancel:self.cancel,stamp:request.stamp,thread:std::thread::current().id()}});
        report.source_retired &= owner_safe(permit);
        let reusable = report.reusable();
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::continuation::task_outcome(&report,owner_joined);
        let _ = self.completion.send(Completion {
            report,
            owner_joined,
        });
        reusable
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/decoder_outcome_ack.rs"]
mod decoder_outcome_controls;
#[cfg(test)]
#[path = "../../../dev/tests/successor_receipt_queue.rs"]
mod receipt_tests;

#[cfg(feature="native-owner-hooks")]
pub(crate) fn attachment_layout()->serde_json::Value{serde_json::json!({
 "CancellationState_payload":std::mem::size_of::<CancellationState>(),"attachment_mutex_inline":std::mem::size_of::<Mutex<AttachmentSet>>(),
 "AttachmentSet_inline":std::mem::size_of::<AttachmentSet>(),"SourceAttachment_inline":std::mem::size_of::<SourceAttachment>(),
 "SourceTaskPermit_inline":std::mem::size_of::<SourceTaskRetirementPermit>(),"TaskBinding_inline":std::mem::size_of::<TaskBinding>(),
 "TaskPermit_inline":std::mem::size_of::<TaskRetirementPermit>(),"attachment_capacity":2,
 "meaning":"Actual layouts; same original cancellation allocation now contains bounded two-source rows. No admitted process/stack/TLS or OOM bound."})}

pub(crate) struct NativeDecoderRetirementPermit{binding:TaskBinding,segment:t::worker::Segment}
impl NativeDecoderRetirementPermit{
 pub(crate) fn authorizes(&self,b:&TaskBinding,s:&t::worker::Segment)->bool{
  self.binding.thread==std::thread::current().id()&&self.binding.thread==b.thread&&self.binding.stamp==b.stamp&&Arc::ptr_eq(&self.binding.cancel.0,&b.cancel.0)&&
   self.segment.identity==s.identity&&stamp_matches(provider::Stamp{source_generation:s.identity.source_generation,session:s.identity.session,output_epoch:s.identity.output_epoch,device_generation:s.identity.device_generation,settings_revision:s.identity.settings_revision,track_segment:s.identity.segment,handoff_ticket:s.identity.handoff_ticket,decode_generation:s.decode_generation,membership_revision:s.membership_revision,query_revision:s.query_revision},&self.segment)&&b.source_bound(s)
 }
 pub(crate) fn identity(&self)->pcm::Identity{self.segment.identity}
}
#[path="native_decoder_owner.rs"]
mod native_decoder_owner;
pub(crate) use native_decoder_owner::NativeDecoderReservation;
#[cfg(feature="native-owner-hooks")]
pub(crate) use native_decoder_owner::{native_decoder_owner_bytes, native_decoder_owner_quote};

pub(crate) struct ExternalTaskWitness{binding:TaskBinding,segment:t::worker::Segment,transport:t::Cancellation}
impl TaskBinding{
 pub(crate) fn external_witness(&self,s:&t::worker::Segment,c:&t::Cancellation)->Result<ExternalTaskWitness>{
  if !self.source_bound(s)||!self.owns_transport(c)||!self.admission_safe(){return Err(t::Error::Stale.into());}
  Ok(ExternalTaskWitness{binding:TaskBinding{cancel:self.cancel.clone(),stamp:self.stamp,thread:self.thread},segment:s.clone(),transport:c.clone()})
 }
}
impl ExternalTaskWitness{pub(crate) fn valid_for(&self,action:u32)->bool{self.binding.source_bound(&self.segment)&&self.binding.owns_transport(&self.transport)&&(matches!(action,4|5)||self.binding.admission_safe())}}

#[cfg(feature = "external-lifecycle-verification")]
impl ExternalTaskWitness{pub(crate) fn observed_memory(&self,s:&t::worker::Segment)->Option<usize>{(self.valid_for(2)&&self.segment.identity==s.identity&&self.binding.source_bound(s)).then_some(self.segment.decision.endpoint.id.capacity())}}

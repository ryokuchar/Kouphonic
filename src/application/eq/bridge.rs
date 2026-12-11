//! Original worker-owned two-phase conversion bridge. Preparation facts are not W.
//! One active original request plus one coalescible latest unsent compiler job.
use super::*;
use crate::playback::typed_transport::{
    self as transport,
    worker::PreparedBridge,
};
#[cfg(test)]
use crate::playback::typed_transport::worker::WorkerIncarnation;
use std::sync::mpsc::{Receiver, TryRecvError};
#[cfg(test)]
#[path = "bridge_controls.rs"]
mod controls;

type Reply<T> = Receiver<transport::Result<T>>;
#[derive(Default)]
pub(super) struct Runtime {
    task: Option<Box<Task>>,
    pending: Option<Job>,
}
struct Task {
    key: c::DspKey,
    intent: c::ProcessingIntent,
    id: c::CompileJobId,
    source: bool,
    live: bool,
    job: Option<Job>,
    previous: Arc<EqCompileContext>,
    future: Option<Arc<EqCompileContext>>,
    prepared: Option<PreparedBridge>,
    prepare: Option<Reply<PreparedBridge>>,
    commit: Option<Reply<bool>>,
    discard: Option<Reply<()>>,
    prepare_watch: Option<u64>,
    published: bool,
    commit_sent: bool,
    commit_done: bool,
    worker_applied: bool,
    discard_sent: bool,
    discard_done: bool,
    write_seen: bool,
    retirement_view: Option<Arc<render::ProcessingPreparationView>>,
    retirement_sent: bool,
    retirement_reply: Option<render::ProcessingRetirementDisposition>,
    descriptor_returned: bool,
    source_packet_returned: bool,
    canceled: bool,
    unknown: bool,
}
impl Runtime {
    pub(super) fn active(&self) -> bool {
        self.task.is_some() || self.pending.is_some()
    }
    pub(super) fn owns(&self, token: c::OperationToken) -> bool {
        self.task.as_ref().is_some_and(|t| t.key.token == token)
            || self.pending.as_ref().is_some_and(|j| j.key.token == token)
    }
    fn prospective(&self, key: &c::DspKey) -> Option<Arc<EqCompileContext>> {
        self.task
            .as_ref()
            .filter(|t| {
                t.key.identity == key.identity && (t.worker_applied || (!t.canceled && !t.unknown))
            })
            .and_then(|t| t.future.clone())
    }
}
pub(super) const CONTROL_BYTES: usize =
    std::mem::size_of::<Task>() + 4 * c::MAX_OBJECT_KEY_BYTES + 8 * 64;
pub(super) const WORK_BYTES: usize = CONTROL_BYTES
    + std::mem::size_of::<Job>()
    + std::mem::size_of::<EqCompileContext>()
    + std::mem::size_of::<PreparedBridge>()
    + crate::processing::ConversionFacts::BYTES
    // Three original bounded reply channels share the already charged Rust
    // channel/thread substrate. These are their moved payload/handle envelopes.
    + std::mem::size_of::<Reply<PreparedBridge>>()
    + std::mem::size_of::<Reply<bool>>() + std::mem::size_of::<Reply<()>>()
    + 3 * std::mem::size_of::<std::sync::mpsc::SyncSender<transport::Result<PreparedBridge>>>();
fn needs_bridge(job: &Job) -> bool {
    job.context.incarnation.is_some()
        && job
            .context
            .conversion
            .as_ref()
            .is_some_and(|f| f.integer_bridge_required())
        && match &job.source {
            Some(SourceBuild::General(build)) => build.requires_float(),
            Some(SourceBuild::Legacy(_)) => false,
            None => {
                !job.processing_intent.bypassed()
                    && !job.profile.is_source_independent_passthrough()
            }
        }
}
fn busy(error: &crate::playback::device::DeviceControlError) -> bool {
    matches!(
        error,
        crate::playback::device::DeviceControlError::SuccessorQueue(
            crate::playback::session::Fault::Transport(transport::Error::Busy)
        )
    )
}
fn prospective_context(
    old: &EqCompileContext,
    bridge: &PreparedBridge,
    expected: c::ProcessingIntent,
) -> Result<Arc<EqCompileContext>, c::DspReason> {
    let previous = old.incarnation.ok_or(c::DspReason::Stale)?;
    let installed = old.conversion.as_ref().ok_or(c::DspReason::Stale)?;
    let facts = &bridge.conversion;
    let config = facts.config();
    if old.retired.load(Ordering::Acquire)
        || bridge.intent != expected
        || !installed.integer_bridge_required()
        || bridge.previous != previous
        || !previous.matches(**installed)
        || bridge.replacement.identity() != old.identity
        || bridge.replacement.source_binding() != previous.source_binding()
        || bridge.replacement.representation() == previous.representation()
        || !bridge.replacement.matches(**facts)
        || facts.integer_bridge_required()
        || config != installed.config()
        || facts.selected_precision() != old.precision
        || config.output_rate != old.rate
        || config.output_layout != old.layout
        || bridge.resources.software_peak_bytes > crate::pcm::POOL_BYTES
        || bridge.resources.software_peak_frames > old.rate as usize / 2
        || bridge.resources.facts_owner_bytes
            < crate::processing::ConversionFacts::BYTES + 2 * std::mem::size_of::<usize>()
        || bridge.resources.cutover_owner_bytes
            < std::mem::size_of::<c::RepresentationCutover>() + 2 * std::mem::size_of::<usize>()
    {
        return Err(c::DspReason::Stale);
    }
    // The old integer descriptor can have a different matrix precision. Join
    // the actual replacement against its selected native floating matrix.
    let expected_matrix = match facts.selected_precision() {
        crate::pcm::Precision::F32 => p::MatrixBasis::from_matrix(
            &crate::pcm::Matrix::<f32>::new(
                config.source.layout,
                config.output_layout,
                config.include_lfe,
            )
            .map_err(|_| c::DspReason::Stale)?,
            config.source.rate,
            config.output_rate,
        ),
        crate::pcm::Precision::F64 => p::MatrixBasis::from_matrix(
            &crate::pcm::Matrix::<f64>::new(
                config.source.layout,
                config.output_layout,
                config.include_lfe,
            )
            .map_err(|_| c::DspReason::Stale)?,
            config.source.rate,
            config.output_rate,
        ),
    }
    .map_err(|_| c::DspReason::Stale)?;
    if facts.matrix() != expected_matrix {
        return Err(c::DspReason::Stale);
    }
    let before = installed.resources();
    let after = facts.resources();
    let overlap = before
        .processing_scratch_bytes
        .checked_add(before.filter_state_bytes)
        .and_then(|n| n.checked_add(after.processing_scratch_bytes))
        .and_then(|n| n.checked_add(after.filter_state_bytes))
        .and_then(|n| n.checked_add(std::mem::size_of::<crate::processing::Pipeline>()))
        .and_then(|n| n.checked_add(crate::processing::FloatBridge::INLINE_BYTES))
        .ok_or(c::DspReason::ResourceLimit)?;
    let controls = crate::playback::session::CONTROL_HEAP_RESERVATION_BYTES;
    let publications = 4 * std::mem::size_of::<usize>();
    let complete = overlap
        .checked_add(bridge.resources.facts_owner_bytes)
        .and_then(|n| n.checked_add(bridge.resources.cutover_owner_bytes))
        .and_then(|n| n.checked_add(controls))
        .and_then(|n| n.checked_add(publications))
        .ok_or(c::DspReason::ResourceLimit)?;
    if bridge.resources.processing_overlap_bytes != overlap
        || bridge.resources.session_control_heap_bytes != controls
        || bridge.resources.publication_control_heap_bytes != publications
        || bridge.resources.conversion_owner_peak_bytes != complete
        || complete
            > crate::playback::typed_transport::worker::BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES
    {
        return Err(c::DspReason::ResourceLimit);
    }
    let resource_admission = resource_admission::BridgeAdmission::new(installed, bridge)?;
    #[cfg(test)]
    if let Some(geometry) = &old.negotiated {
        crate::application::playback_resource_accounting::observe_bridge(
            geometry.output,
            geometry.buffer_frames,
            geometry.period_frames,
            installed,
            bridge,
        );
    }
    Ok(Arc::new(EqCompileContext {
        capture: old.capture.clone(),
        header: old.header.clone(),
        expected_policy: old.expected_policy,
        identity: old.identity,
        rate: config.output_rate,
        layout: config.output_layout,
        precision: facts.selected_precision(),
        matrix: facts.matrix(),
        basis: old.basis,
        horizon: old.horizon,
        revision: old.revision,
        retired: AtomicBool::new(false),
        latest_job: AtomicU64::new(0),
        negotiated: old.negotiated,
        conversion: Some(facts.clone()),
        incarnation: Some(bridge.replacement),
        resource_admission: Some(resource_admission),
    }))
}
impl Owner {
    fn eq_bridge_player(&self, epoch: u64) -> Option<&DevicePlayback> {
        self.playback
            .as_ref()
            .filter(|p| p.owns_output_epoch(epoch))
            .or_else(|| {
                self.retiring
                    .as_ref()
                    .map(|r| &r.playback)
                    .filter(|p| p.owns_output_epoch(epoch))
            })
    }
    pub(super) fn eq_submit_compiler_job(&mut self, mut job: Job) -> Vec<c::DspKey> {
        #[cfg(test)]
        if let Some(worker) = job.context.incarnation {
            controls::note_initial_worker(&self.shared, worker);
        }
        // A pending job can still capture the original I32 context while the
        // original commit receiver completes. Rebind only to the actual current
        // worker incarnation installed from that original successful reply.
        if job
            .context
            .conversion
            .as_ref()
            .is_some_and(|facts| facts.integer_bridge_required())
            && let Some(current) =
                self.eq_runtime
                    .compiler
                    .contexts
                    .iter()
                    .flatten()
                    .find(|context| {
                        context.identity == job.key.identity
                            && !context.retired.load(Ordering::Acquire)
                            && context
                                .conversion
                                .as_ref()
                                .is_some_and(|facts| !facts.integer_bridge_required())
                            && context.captured() == job.context.captured()
                    })
        {
            job.context = current.clone();
            job.key.precision = job.context.precision;
            job.key.rate = job.context.rate;
            job.key.layout = job.context.layout;
        }
        let reusable = job
            .context
            .conversion
            .as_ref()
            .filter(|facts| facts.integer_bridge_required())
            .and_then(|_| {
                self.eq_runtime
                    .compiler
                    .bridge
                    .task
                    .as_ref()
                    .filter(|task| {
                        task.key.identity == job.key.identity
                            && (task.worker_applied
                                || (!task.canceled
                                    && !task.unknown
                                    && task.published
                                    && self.eq_runtime.compiler.processing_intent
                                        == Some(task.intent)))
                    })
                    .and_then(|task| task.future.clone())
            });
        if let Some(future) = reusable {
            job.context = future;
            job.key.precision = job.context.precision;
            job.key.rate = job.context.rate;
            job.key.layout = job.context.layout;
            return self
                .eq_runtime
                .compiler
                .service
                .as_mut()
                .unwrap()
                .submit(job);
        }
        if !needs_bridge(&job) {
            return self
                .eq_runtime
                .compiler
                .service
                .as_mut()
                .unwrap()
                .submit(job);
        }
        job.context
            .latest_job
            .store(job.id.get(), Ordering::Release);
        let mut retired = Vec::new();
        if self.eq_runtime.compiler.bridge.task.is_some() {
            if let Some(old) = self.eq_runtime.compiler.bridge.pending.replace(job) {
                retired.push(old.key.clone());
                self.eq_general_source_job_ended(old.key.token);
            }
        } else {
            self.eq_bridge_start(job);
        }
        self.eq_bridge_tick();
        retired
    }
    fn eq_bridge_start(&mut self, job: Job) {
        let live = self.eq_preflight_matches(&job.key);
        self.eq_runtime.compiler.bridge.task = Some(Box::new(Task {
            key: job.key.clone(),
            intent: job.processing_intent,
            id: job.id,
            source: job.source.is_some(),
            live,
            previous: job.context.clone(),
            job: Some(job),
            future: None,
            prepared: None,
            prepare: None,
            commit: None,
            discard: None,
            prepare_watch: None,
            published: false,
            commit_sent: false,
            commit_done: false,
            worker_applied: false,
            discard_sent: false,
            discard_done: false,
            write_seen: false,
            retirement_view: None,
            retirement_sent: false,
            retirement_reply: None,
            descriptor_returned: false,
            source_packet_returned: false,
            canceled: false,
            unknown: false,
        }));
    }
    pub(super) fn eq_bridge_prospective(&self, key: &c::DspKey) -> Option<Arc<EqCompileContext>> {
        self.eq_runtime.compiler.bridge.prospective(key)
    }
    fn eq_bridge_pending(&mut self, task: &Task) {
        if task.source
            || self
                .view
                .eq
                .processing_operation
                .is_some_and(|op| op.token != task.key.token)
        {
            return;
        }
        let resource_wait = task.prepare.is_none()
            && task.prepared.is_none()
            && !self
                .eq_runtime
                .compiler
                .resources
                .bridge_available(&self.eq_runtime.compiler.contexts);
        let phase = if task.unknown {
            c::ProcessingOperationPhase::Unknown
        } else if task.canceled {
            c::ProcessingOperationPhase::SupersededRetiring
        } else if task.worker_applied {
            c::ProcessingOperationPhase::AwaitingWrite
        } else if task.commit_sent {
            c::ProcessingOperationPhase::AwaitingCutover
        } else if task.prepare.is_some() || task.future.is_some() {
            c::ProcessingOperationPhase::Preparing(task.id)
        } else {
            c::ProcessingOperationPhase::PendingUnsent {
                reason: if resource_wait {
                    c::ProcessingPendingReason::RetiringOwners
                } else {
                    c::ProcessingPendingReason::PublicationCapacity
                },
                watch: c::ProcessingProgressWatch {
                    kind: if resource_wait {
                        c::ProcessingProgressKind::OwnerReturn
                    } else {
                        c::ProcessingProgressKind::RepresentationCutover
                    },
                    sequence: task.prepare_watch.unwrap_or(0),
                },
            }
        };
        self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
            token: task.key.token,
            document: task.intent.stamp().document,
            phase,
        });
    }
    fn eq_bridge_finish(&mut self, task: Box<Task>, failed: bool) {
        let token = task.key.token;
        if !task.worker_applied
            && (task.discard_done || (task.commit_done && task.descriptor_returned))
            && let Some(admission) = task
                .future
                .as_ref()
                .and_then(|future| future.resource_admission.as_ref())
        {
            admission.unapplied_returned();
        }
        if task.job.is_some() {
            self.eq_general_source_job_ended(token);
        }
        if self.eq_preflight_matches(&task.key)
            && !self.eq_preflight_retains_obsolete(&task.key, task.previous.revision, task.id)
            && !task.worker_applied
        {
            self.eq_preflight_original_returned(token);
        }
        if failed && !task.write_seen {
            if let Some(operation) = self.view.eq.processing_operation.as_mut()
                && operation.token == token
                && operation.phase != c::ProcessingOperationPhase::Applied
            {
                operation.phase = c::ProcessingOperationPhase::Interrupted;
            }
            let preserve =
                self.eq_preflight_retains_obsolete(&task.key, task.previous.revision, task.id);
            self.eq_token_dsp_state(
                token,
                if preserve {
                    c::DspState::Pending
                } else {
                    c::DspState::Interrupted
                },
            );
        }
        self.eq_runtime
            .compiler
            .resources
            .returned_future_fact(NonZeroU64::new(task.key.identity.output_epoch).unwrap());
        drop(task);
        self.eq_retire_compiler_token(token);
    }
    pub(super) fn eq_bridge_tick(&mut self) {
        let Some(mut task) = self.eq_runtime.compiler.bridge.task.take() else {
            if let Some(job) = self.eq_runtime.compiler.bridge.pending.take() {
                if !self.eq_runtime.compiler.closed
                    && !job.canceled(&self.eq_runtime.compiler.service.as_ref().unwrap().shared)
                {
                    for old in self.eq_submit_compiler_job(job) {
                        self.eq_token_dsp_state(old.token, c::DspState::Superseded);
                        self.eq_retire_compiler_token(old.token);
                    }
                } else {
                    let token = job.key.token;
                    drop(job);
                    self.eq_general_source_job_ended(token);
                    self.eq_retire_compiler_token(token);
                }
            }
            return;
        };
        let current = self
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .flatten()
            .find(|context| {
                context.identity == task.key.identity && !context.retired.load(Ordering::Acquire)
            });
        let valid = current.is_some_and(|context| {
            context.incarnation
                == if task.worker_applied {
                    task.prepared.as_ref().map(|p| p.replacement)
                } else {
                    task.previous.incarnation
                }
        });
        let admitted = self.eq_runtime.compiler.processing_intent == Some(task.intent);
        if self.eq_runtime.compiler.closed
            || (!admitted && task.previous.latest_job.load(Ordering::Acquire) != task.id.get())
            || !valid
            || (!admitted
                && self.eq_processing_intent_for(task.intent.stamp()) != Some(task.intent))
        {
            task.canceled = true;
        }
        if task.canceled
            && !task.commit_sent
            && let Some(future) = &task.future
        {
            future.retired.store(true, Ordering::Release);
            future.latest_job.store(0, Ordering::Release);
        }
        if let Some(reply) = task.prepare.as_ref() {
            match reply.try_recv() {
                Ok(Ok(prepared)) => {
                    task.prepare = None;
                    match prospective_context(&task.previous, &prepared, task.intent) {
                        Ok(future) => {
                            let admission = future
                                .resource_admission
                                .as_ref()
                                .expect("checked bridge resource token");
                            // One active Task serializes insertion. Capacity was
                            // checked before the sole original prepare request.
                            self.eq_runtime
                                .compiler
                                .resources
                                .insert_bridge(admission)
                                .expect("original reserved resource slot");
                            self.eq_runtime.compiler.resources.returned_future_fact(
                                NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                            );
                            self.eq_resource_observe_general_views(admission);
                            #[cfg(test)]
                            controls::note_resource(&self.shared, admission);
                            #[cfg(test)]
                            controls::note_workers(
                                &self.shared,
                                task.key.token,
                                prepared.previous,
                                prepared.replacement,
                            );
                            task.prepared = Some(prepared);
                            task.future = Some(future.clone());
                            #[cfg(test)]
                            controls::note(&self.shared, controls::Event::Prepared, task.key.token);
                            if !task.canceled {
                                future.latest_job.store(task.id.get(), Ordering::Release);
                                if let Some(mut job) = task.job.take() {
                                    job.context = future;
                                    job.key.precision = job.context.precision;
                                    job.key.layout = job.context.layout;
                                    job.key.rate = job.context.rate;
                                    task.key = job.key.clone();
                                    let retired = self
                                        .eq_runtime
                                        .compiler
                                        .service
                                        .as_mut()
                                        .unwrap()
                                        .submit(job);
                                    for old in retired {
                                        self.eq_token_dsp_state(old.token, c::DspState::Superseded);
                                        self.eq_retire_compiler_token(old.token);
                                    }
                                }
                            }
                        }
                        Err(reason) => {
                            task.prepared = Some(prepared);
                            task.canceled = true;
                            self.view.eq.audio_message = format!("Prepared bridge facts refused ({reason:?}); original worker discard is pending.").into();
                        }
                    }
                }
                Ok(Err(transport::Error::Busy)) => {
                    self.eq_runtime.compiler.resources.returned_future_fact(
                        NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                    );
                    task.prepare = None;
                }
                Ok(Err(error)) => {
                    self.eq_runtime.compiler.resources.returned_future_fact(
                        NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                    );
                    task.prepare = None;
                    self.view.eq.audio_message = bounded_error(&format!("Processing bridge preparation failed: {error:?}. Admitted audio remains unchanged.")).into();
                    self.eq_bridge_finish(task, true);
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    task.unknown = true;
                    task.canceled = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(reply) = task.commit.as_ref() {
            match reply.try_recv() {
                Ok(Ok(true)) => {
                    task.commit = None;
                    task.commit_done = true;
                    task.worker_applied = true;
                    #[cfg(test)]
                    controls::note(
                        &self.shared,
                        controls::Event::CommitCompleted,
                        task.key.token,
                    );
                    if let Some(future) = task.future.as_ref() {
                        for context in &mut self.eq_runtime.compiler.contexts {
                            if context.as_ref().is_some_and(|old| {
                                old.identity == task.key.identity
                                    && old.incarnation == task.previous.incarnation
                                    && !old.retired.load(Ordering::Acquire)
                            }) {
                                *context = Some(future.clone());
                            }
                        }
                    }
                }
                Ok(Ok(false)) => {
                    // Current T retains Busy internally and must not return false.
                    // Preserve the uncertain original request; do not replay it.
                    task.commit = None;
                    task.unknown = true;
                    task.canceled = true;
                    self.view.eq.audio_message = "Bridge commit returned without an original completion; output retirement is required.".into();
                }
                Ok(Err(error)) => {
                    task.commit = None;
                    task.commit_done = true;
                    task.canceled = true;
                    #[cfg(test)]
                    controls::note(&self.shared, controls::Event::CommitFailed, task.key.token);
                    self.view.eq.audio_message = bounded_error(&format!("Processing bridge commit failed: {error:?}. No native Applied receipt is implied.")).into();
                }
                Err(TryRecvError::Disconnected) => {
                    task.unknown = true;
                    task.canceled = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(reply) = task.discard.as_ref() {
            match reply.try_recv() {
                Ok(Ok(())) => {
                    task.discard = None;
                    task.discard_done = true;
                    #[cfg(test)]
                    controls::note(
                        &self.shared,
                        controls::Event::DiscardCompleted,
                        task.key.token,
                    );
                }
                Ok(Err(_)) => {
                    task.discard = None;
                    task.unknown = true;
                }
                Err(TryRecvError::Disconnected) => {
                    task.unknown = true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        // The original never-run descriptor can retire without an impossible
        // old-intent write. The request/reply is separate from its Box return:
        // only both original continuations plus resolved worker commit/discard
        // allow this controller to release its view and operation ownership.
        for _ in 0..1 {
            let Some(reply) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_processing_retirement)
            else {
                break;
            };
            if task
                .retirement_view
                .as_ref()
                .is_some_and(|view| Arc::ptr_eq(view, &reply.request.view))
            {
                task.retirement_reply = Some(reply.disposition);
                #[cfg(test)]
                controls::note(
                    &self.shared,
                    controls::Event::RetirementReply,
                    task.key.token,
                );
            }
        }
        if task.canceled
            && !task.source
            && task.published
            && (task.commit_done || task.discard_done)
            && !task.retirement_sent
            && !task.descriptor_returned
            && let Some(view) = task.retirement_view.as_ref()
            && let Some(lane) = self.eq_runtime.compiler.lane.as_mut()
            && lane
                .retire_unwritten_processing(view.clone(), c::DspReason::Stale)
                .is_ok()
        {
            task.retirement_sent = true;
            #[cfg(test)]
            controls::note(
                &self.shared,
                controls::Event::RetirementQueued,
                task.key.token,
            );
        }
        // This is the actual old-task receipt, keyed by its original epoch.
        // Current facade generation/Stopped and a cancellation request cannot
        // establish this join. Unsafe output reuse remains a separate lifecycle
        // decision; this receipt only returns the original bridge task scope.
        if self
            .eq_bridge_player(task.key.identity.output_epoch)
            .and_then(|player| player.original_task_retirement(task.key.identity.output_epoch))
            .is_some_and(|receipt| receipt.io_completed && receipt.output_owner_joined)
            && (!task.retirement_sent || task.retirement_reply.is_some())
        {
            #[cfg(test)]
            controls::note(
                &self.shared,
                controls::Event::WorkerReturned,
                task.key.token,
            );
            self.eq_bridge_finish(task, true);
            return;
        }
        if task.source
            && task.source_packet_returned
            && task.commit_done
            && task.worker_applied
            && (!task.discard_sent || task.discard.is_none())
        {
            // The actual packet returned; original source records/unused payloads
            // and W keep their separately charged physical return obligations.
            self.eq_bridge_finish(task, false);
            return;
        }
        if task.descriptor_returned
            && (!task.retirement_sent || task.retirement_reply.is_some())
            && ((!task.commit_sent && task.discard_done) || task.commit_done)
            && (!task.discard_sent || task.discard.is_none())
        {
            self.eq_bridge_finish(task, true);
            return;
        }
        if task.worker_applied
            && task.write_seen
            && (!task.discard_sent || task.discard.is_none())
            && (!task.retirement_sent || task.retirement_reply.is_some())
        {
            self.eq_bridge_finish(task, false);
            return;
        }
        if task.canceled {
            if task.prepared.is_none() && task.prepare.is_none() && !task.unknown {
                self.eq_bridge_finish(task, true);
                return;
            }
            if let Some(prepared) = task.prepared.as_ref()
                && !task.discard_sent
                && !task.worker_applied
            {
                let serial = prepared.serial;
                let result = self
                    .eq_bridge_player(task.key.identity.output_epoch)
                    .map(|p| {
                        p.discard_float_bridge(
                            task.key.identity,
                            serial,
                            self.shared.render_progress_wake(),
                        )
                    });
                match result {
                    Some(Ok((receipt, reply))) => {
                        task.discard_sent = true;
                        task.discard = Some(reply);
                        #[cfg(test)]
                        controls::note(
                            &self.shared,
                            controls::Event::DiscardQueued,
                            task.key.token,
                        );
                        if let Some(error) = receipt.notification_error {
                            #[cfg(test)]
                            controls::note(
                                &self.shared,
                                controls::Event::NotificationError,
                                task.key.token,
                            );
                            self.view.eq.audio_message = bounded_error(&format!("Bridge discard is queued; notification failed: {error:?}. Waiting for the original reply.")).into();
                        }
                    }
                    Some(Err(error)) if busy(&error) => {}
                    _ => task.unknown = true,
                }
            }
            if task.discard_done
                && (!task.commit_sent || task.commit_done)
                && !task.worker_applied
                && (!task.published || task.source || task.descriptor_returned)
                && (!task.retirement_sent || task.retirement_reply.is_some())
            {
                self.eq_bridge_finish(task, true);
                return;
            }
        } else if task.prepared.is_none()
            && task.prepare.is_none()
            && !task.unknown
            && self
                .eq_runtime
                .compiler
                .resources
                .bridge_available(&self.eq_runtime.compiler.contexts)
        {
            let sequence = self
                .eq_runtime
                .compiler
                .lane
                .as_ref()
                .map(|p| p.progress().snapshot());
            if task.prepare_watch.is_none() || task.prepare_watch != sequence {
                task.prepare_watch = sequence;
                self.eq_runtime
                    .compiler
                    .resources
                    .reserve_future_fact(
                        NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                        &self.eq_runtime.compiler.contexts,
                    )
                    .expect("checked original future fact slot");
                let result = self
                    .eq_bridge_player(task.key.identity.output_epoch)
                    .map(|p| {
                        p.prepare_float_bridge(
                            task.key.identity,
                            task.intent,
                            self.shared.render_progress_wake(),
                        )
                    });
                match result {
                    Some(Ok((receipt, reply))) => {
                        task.prepare = Some(reply);
                        #[cfg(test)]
                        controls::note(
                            &self.shared,
                            controls::Event::PrepareQueued,
                            task.key.token,
                        );
                        if let Some(error) = receipt.notification_error {
                            #[cfg(test)]
                            controls::note(
                                &self.shared,
                                controls::Event::NotificationError,
                                task.key.token,
                            );
                            self.view.eq.audio_message = bounded_error(&format!("Bridge preparation is queued; notification failed: {error:?}. Waiting for the original reply.")).into();
                        }
                    }
                    Some(Err(error)) if busy(&error) => {
                        self.eq_runtime.compiler.resources.returned_future_fact(
                            NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                        );
                    }
                    _ => {
                        self.eq_runtime.compiler.resources.returned_future_fact(
                            NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                        );
                        self.eq_bridge_finish(task, true);
                        return;
                    }
                }
            }
            if let (Some(progress), Some(sequence)) = (
                self.eq_runtime.compiler.lane.as_ref().map(|p| p.progress()),
                task.prepare_watch,
            ) {
                progress.subscribe(sequence);
            }
        }
        self.eq_bridge_pending(&task);
        let worker_applied = task.worker_applied;
        self.eq_runtime.compiler.bridge.task = Some(task);
        // A superseded original W may return after a newer intent is compiled.
        // Keep the original Task separately; its missing old-intent write must
        // not prevent the latest job from using the actual installed converter.
        if worker_applied && let Some(job) = self.eq_runtime.compiler.bridge.pending.take() {
            for old in self.eq_submit_compiler_job(job) {
                self.eq_token_dsp_state(old.token, c::DspState::Superseded);
                self.eq_retire_compiler_token(old.token);
            }
        }
    }
    pub(super) fn eq_bridge_payload_published(
        &mut self,
        token: c::OperationToken,
        identity: crate::pcm::Identity,
    ) {
        let view = self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .filter(|task| !task.source && task.key.token == token && task.key.identity == identity)
            .and_then(|task| self.eq_general_bridge_view(&task.key));
        if let Some(task) = self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_mut()
            .filter(|t| t.key.token == token && t.key.identity == identity)
        {
            if !task.published {
                #[cfg(test)]
                controls::note(
                    &self.shared,
                    controls::Event::PayloadPublished,
                    task.key.token,
                );
            }
            task.published = true;
            if task.retirement_view.is_none() {
                task.retirement_view = view;
            }
        }
    }
    pub(super) fn eq_bridge_publish_tick(&mut self) {
        self.eq_bridge_tick();
        let Some(task) = self.eq_runtime.compiler.bridge.task.as_ref() else {
            return;
        };
        if task.canceled
            || task.unknown
            || task.commit_sent
            || !task.published
            || self.eq_runtime.compiler.processing_intent != Some(task.intent)
            || self.eq_runtime.compiler.published_processing_intent
                != Some((
                    NonZeroU64::new(task.key.identity.output_epoch).unwrap(),
                    task.intent,
                ))
        {
            return;
        }
        let Some(prepared) = task.prepared.as_ref() else {
            return;
        };
        if !if task.source {
            self.eq_general_source_published(task.key.token, task.key.identity)
        } else {
            self.eq_general_bridge_record(&task.key, prepared.replacement)
        } {
            return;
        }
        if task.live && self.eq_preflight_matches(&task.key) {
            return;
        }
        let serial = prepared.serial;
        let identity = task.key.identity;
        let result = self
            .eq_bridge_player(identity.output_epoch)
            .map(|p| p.commit_float_bridge(identity, serial, self.shared.render_progress_wake()));
        match result {
            Some(Ok((receipt, reply))) => {
                let task = self.eq_runtime.compiler.bridge.task.as_mut().unwrap();
                task.commit_sent = true;
                task.commit = Some(reply);
                #[cfg(test)]
                controls::note(&self.shared, controls::Event::CommitQueued, task.key.token);
                self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                    token: task.key.token,
                    document: task.intent.stamp().document,
                    phase: c::ProcessingOperationPhase::AwaitingCutover,
                });
                if let Some(error) = receipt.notification_error {
                    #[cfg(test)]
                    controls::note(
                        &self.shared,
                        controls::Event::NotificationError,
                        task.key.token,
                    );
                    self.view.eq.audio_message = bounded_error(&format!("Bridge commit is queued; notification failed: {error:?}. Waiting for the original completion.")).into();
                }
            }
            Some(Err(error)) if busy(&error) => {}
            _ => {
                self.eq_runtime
                    .compiler
                    .bridge
                    .task
                    .as_mut()
                    .unwrap()
                    .canceled = true;
            }
        }
    }
    pub(super) fn eq_bridge_observe_write(&mut self, observation: c::ProcessingWriteObservation) {
        #[cfg(test)]
        controls::note_processing_write(&self.shared, observation);
        if let Some(task) = self.eq_runtime.compiler.bridge.task.as_mut()
            && let Some(prepared) = task.prepared.as_ref()
            && observation.content().identity() == task.key.identity
            && observation.intent() == task.intent
            && observation.representation() == prepared.replacement.representation()
            && observation.source_binding() == prepared.replacement.source_binding()
        {
            if !task.write_seen {
                #[cfg(test)]
                controls::note(
                    &self.shared,
                    controls::Event::NativeAccepted,
                    task.key.token,
                );
            }
            task.write_seen = true;
        }
    }
    pub(super) fn eq_bridge_source_returned(
        &mut self,
        token: c::OperationToken,
        identity: crate::pcm::Identity,
    ) {
        if let Some(task) = self.eq_runtime.compiler.bridge.task.as_mut()
            && task.source
            && task.key.token == token
            && task.key.identity == identity
        {
            task.source_packet_returned = true;
        }
    }
    pub(super) fn eq_bridge_descriptor_returned(
        &mut self,
        view: &Arc<render::ProcessingPreparationView>,
    ) {
        if let Some(task) = self.eq_runtime.compiler.bridge.task.as_mut()
            && task
                .retirement_view
                .as_ref()
                .is_some_and(|original| Arc::ptr_eq(original, view))
        {
            task.descriptor_returned = true;
            #[cfg(test)]
            controls::note(
                &self.shared,
                controls::Event::DescriptorReturned,
                task.key.token,
            );
        }
    }
    pub(super) fn eq_bridge_reject_key(&mut self, key: &c::DspKey) {
        if let Some(task) = self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_mut()
            .filter(|task| task.key == *key)
        {
            task.canceled = true;
        }
    }
    pub(super) fn eq_bridge_cancel_token(&mut self, token: c::OperationToken) {
        if let Some(task) = self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_mut()
            .filter(|t| t.key.token == token)
        {
            task.canceled = true;
        }
        if self
            .eq_runtime
            .compiler
            .bridge
            .pending
            .as_ref()
            .is_some_and(|j| j.key.token == token)
        {
            let job = self.eq_runtime.compiler.bridge.pending.take().unwrap();
            self.eq_general_source_job_ended(job.key.token);
            drop(job);
        }
    }
    pub(super) fn eq_bridge_cancel_all(&mut self) {
        if let Some(task) = self.eq_runtime.compiler.bridge.task.as_mut() {
            task.canceled = true;
        }
        if let Some(job) = self.eq_runtime.compiler.bridge.pending.take() {
            self.eq_general_source_job_ended(job.key.token);
            drop(job);
        }
    }
    pub(super) fn eq_bridge_retiring_source(&mut self, identity: crate::pcm::Identity) -> bool {
        let token = self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .filter(|t| t.key.identity == identity)
            .map(|t| t.key.token);
        if let Some(token) = token {
            self.eq_bridge_cancel_token(token);
            self.eq_bridge_tick();
        }
        self.eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .is_some_and(|t| t.key.identity == identity)
            || self
                .eq_runtime
                .compiler
                .bridge
                .pending
                .as_ref()
                .is_some_and(|j| j.key.identity == identity)
    }
    pub(super) fn eq_bridge_retired_epoch(&mut self, epoch: u64) {
        if self
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .is_some_and(|t| t.key.identity.output_epoch == epoch)
        {
            let task = self.eq_runtime.compiler.bridge.task.take().unwrap();
            #[cfg(test)]
            controls::note(&self.shared, controls::Event::OutputRetired, task.key.token);
            self.eq_bridge_finish(task, true);
        }
        if self
            .eq_runtime
            .compiler
            .bridge
            .pending
            .as_ref()
            .is_some_and(|j| j.key.identity.output_epoch == epoch)
        {
            let job = self.eq_runtime.compiler.bridge.pending.take().unwrap();
            let token = job.key.token;
            self.eq_general_source_job_ended(token);
            drop(job);
            self.eq_retire_compiler_token(token);
        }
    }
}

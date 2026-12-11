//! One off-render compiler owner; bounded production admission is private.
//! No coefficient/filter math, SQL, media reads, device access or render queue.
use super::*;
use crate::playback::typed_transport::dsp as render;
use crate::processing::eq as p;
use std::num::NonZeroU64;
#[allow(dead_code)] // Accounting certificate only; no positive gate is created.
#[path = "accounting.rs"]
mod accounting;
#[path = "activation.rs"]
mod activation;
#[allow(dead_code)] // Retained fact helpers also serve focused boundary controls.
#[path = "admission.rs"]
mod admission;
#[path = "bridge.rs"]
mod bridge;
#[path = "candidate_cleanup.rs"]
mod candidate_cleanup;
#[path = "deferral.rs"]
mod deferral;
#[path = "factual.rs"]
mod factual;
#[path = "general.rs"]
mod general;
#[cfg(test)]
#[path = "../../../dev/tests/eq_i_accounting.rs"]
mod i_accounting;
#[path = "lifecycle.rs"]
mod lifecycle;
#[path = "live_reservation.rs"]
mod live_reservation;
#[path = "output.rs"]
mod output;
#[path = "paused.rs"]
mod paused;
#[path = "processing_status.rs"]
mod processing_status;
#[path = "progress.rs"]
mod progress;
#[path = "resource_admission.rs"]
mod resource_admission;
pub(crate) use resource_admission::{
    BridgeAdmission as EqBridgeResourceAdmission, SessionAdmission as EqSessionResourceAdmission,
};
#[path = "source_exchange.rs"]
mod source_exchange;
pub(crate) use lifecycle::EqDispatchStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EqSegmentRole {
    Current,
    #[allow(dead_code)] // Production successor hook is R's next reviewed slice.
    Successor,
}
/// Implemented by R's privately constructed original-owner retirement proof.
/// No cursor, cancellation request or presentation label implements this trait.
pub(crate) trait EqOutputRetirementProof {
    fn output_epoch(&self) -> NonZeroU64;
    fn owner_joined(&self) -> bool;
    fn output_released(&self) -> bool;
    fn sources_retired(&self) -> bool;
    fn cleanup_safe(&self) -> bool;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EqOutputRetirementAck {
    PendingCompiler,
    Retired,
}
impl EqSegmentRole {
    fn index(self) -> usize {
        match self {
            Self::Current => 0,
            Self::Successor => 1,
        }
    }
}

/// Built by the actual setup owner from a proved SQL capture and admitted typed
/// conversion. The immutable capture is shared with its A/B binding, never read
/// again on Play or copied into another raw-tag cache.
#[derive(Clone)]
enum CaptureSource {
    Ready(Arc<crate::playback::session::source::DspFacts>),
    #[cfg(test)]
    Fixture(Arc<c::CapturedLoudness>),
}
impl CaptureSource {
    fn get(&self) -> &c::CapturedLoudness {
        match self {
            Self::Ready(facts) => {
                &facts
                    .loudness
                    .as_ref()
                    .expect("validated setup capture")
                    .captured
            }
            #[cfg(test)]
            Self::Fixture(captured) => captured,
        }
    }
}
#[allow(dead_code)] // Consumed by the pending authenticated all-owner factory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadyGeometry {
    period_frames: usize,
    buffer_frames: usize,
    input_native: crate::pcm::NativeSample,
    output: crate::playback::output_policy::Tuple,
}
pub(crate) struct EqCompileContext {
    capture: CaptureSource,
    header: Option<Arc<c::HeaderGainFacts>>,
    expected_policy: Option<c::RuntimePolicyIdentity>,
    identity: crate::pcm::Identity,
    rate: u32,
    layout: crate::pcm::Layout,
    precision: crate::pcm::Precision,
    matrix: p::MatrixBasis,
    basis: p::InputBasis,
    horizon: usize,
    revision: NonZeroU64,
    retired: AtomicBool,
    latest_job: AtomicU64,
    #[allow(dead_code)] // A fixture matrix is not a negotiated Ready witness.
    negotiated: Option<ReadyGeometry>,
    conversion: Option<Arc<crate::processing::ConversionFacts>>,
    incarnation: Option<crate::playback::typed_transport::worker::WorkerIncarnation>,
    resource_admission: Option<Arc<resource_admission::BridgeAdmission>>,
}
#[allow(dead_code)] // Setup-owner API; production context publication awaits R.
impl EqCompileContext {
    pub(crate) fn from_ready(
        ready: &crate::playback::session::Ready,
        revision: NonZeroU64,
    ) -> Result<Self, c::ContractError> {
        let facts = ready
            .dsp_facts
            .as_ref()
            .ok_or(c::ContractError::Empty)?
            .clone();
        if facts.loudness.is_none() {
            return Err(c::ContractError::Empty);
        }
        let source = &facts.loudness.as_ref().unwrap().captured.source.stream;
        if ready.spec.validate().is_err()
            || ready.spec.rate != source.sample_rate
            || ready.spec.layout.mask() != source.channel_mask
            || ready.spec.revision != ready.identity.spec_revision
            || ready.decision.source.rate != ready.spec.rate
            || ready.decision.source.layout != ready.spec.layout
            || ready.decision.source.native != ready.spec.native
            || ready.decision.endpoint.generation != ready.identity.device_generation
            || ready.decision.processing_precision
                != ready.decision.requested.precision.select(
                    ready.spec.native,
                    ready.decision.requested.explicit_f64_stage,
                )
        {
            return Err(c::ContractError::Identity);
        }
        let header = facts.inspection_header.clone().map(Arc::new);
        let policy = facts.expected_runtime_policy;
        let tuple = ready.decision.wire.tuple();
        let preferences = ready.decision.requested;
        let horizon = ready.buffer_frames.min(p::MAX_HORIZON);
        let capture = CaptureSource::Ready(facts);
        let mut context = match preferences
            .precision
            .select(ready.spec.native, preferences.explicit_f64_stage)
        {
            crate::pcm::Precision::F32 => {
                let matrix = crate::pcm::Matrix::<f32>::new(
                    ready.spec.layout,
                    tuple.layout(),
                    preferences.include_lfe,
                )
                .map_err(|_| c::ContractError::Identity)?;
                Self::from_parts(
                    capture,
                    header,
                    policy,
                    ready.identity,
                    &matrix,
                    tuple.rate(),
                    revision,
                    horizon,
                )
            }
            crate::pcm::Precision::F64 => {
                let matrix = crate::pcm::Matrix::<f64>::new(
                    ready.spec.layout,
                    tuple.layout(),
                    preferences.include_lfe,
                )
                .map_err(|_| c::ContractError::Identity)?;
                Self::from_parts(
                    capture,
                    header,
                    policy,
                    ready.identity,
                    &matrix,
                    tuple.rate(),
                    revision,
                    horizon,
                )
            }
        }?;
        context.negotiated = Some(ReadyGeometry {
            period_frames: ready.period_frames,
            buffer_frames: ready.buffer_frames,
            input_native: ready.spec.native,
            output: tuple,
        });
        if let Some(conversion) = ready.conversion {
            let c = conversion.config();
            if c.identity != ready.identity
                || c.source != ready.spec
                || c.output_rate != tuple.rate()
                || c.output_layout != tuple.layout()
                || c.encoding != tuple.encoding()
                || c.precision != preferences.precision
                || c.explicit_f64_stage != preferences.explicit_f64_stage
                || c.include_lfe != preferences.include_lfe
                || c.native_period_frames != ready.buffer_frames
                || conversion.selected_precision() != context.precision
            {
                return Err(c::ContractError::Identity);
            }
            // The constructed integer engine uses a F64 matrix descriptor even
            // when its future floating processing precision is F32. Preserve
            // that actual dry basis; do not substitute a projected float matrix.
            let actual_matrix = if conversion.integer_bridge_required() {
                let matrix = crate::pcm::Matrix::<f64>::new(
                    ready.spec.layout,
                    tuple.layout(),
                    preferences.include_lfe,
                )
                .map_err(|_| c::ContractError::Identity)?;
                p::MatrixBasis::from_matrix(&matrix, ready.spec.rate, tuple.rate())
                    .map_err(|_| c::ContractError::Identity)?
            } else {
                context.matrix
            };
            if conversion.matrix() != actual_matrix {
                return Err(c::ContractError::Identity);
            }
            context.matrix = conversion.matrix();
            context.conversion = Some(Arc::new(conversion));
        }
        if let Some(incarnation) = ready.incarnation {
            if !context
                .conversion
                .as_deref()
                .is_some_and(|facts| incarnation.matches(*facts))
            {
                return Err(c::ContractError::Identity);
            }
            context.incarnation = Some(incarnation);
        }
        #[cfg(not(test))]
        if context.incarnation.is_none() || context.conversion.is_none() {
            // Production cannot fall back to the historical qualification lane
            // when the actual worker/conversion witness is missing.
            return Err(c::ContractError::Empty);
        }
        Ok(context)
    }
    fn captured(&self) -> &c::CapturedLoudness {
        self.capture.get()
    }
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn from_matrix<T: crate::pcm::Sample>(
        captured: Arc<c::CapturedLoudness>,
        header: Option<Arc<c::HeaderGainFacts>>,
        expected_policy: Option<c::RuntimePolicyIdentity>,
        identity: crate::pcm::Identity,
        matrix: &crate::pcm::Matrix<T>,
        output_rate: u32,
        revision: NonZeroU64,
        horizon: usize,
    ) -> Result<Self, c::ContractError> {
        Self::from_parts(
            CaptureSource::Fixture(captured),
            header,
            expected_policy,
            identity,
            matrix,
            output_rate,
            revision,
            horizon,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn from_parts<T: crate::pcm::Sample>(
        capture: CaptureSource,
        header: Option<Arc<c::HeaderGainFacts>>,
        expected_policy: Option<c::RuntimePolicyIdentity>,
        identity: crate::pcm::Identity,
        matrix: &crate::pcm::Matrix<T>,
        output_rate: u32,
        revision: NonZeroU64,
        horizon: usize,
    ) -> Result<Self, c::ContractError> {
        let source = &capture.get().source;
        let facts = crate::metadata::technical::Facts {
            format_revision: crate::metadata::technical::FORMAT_REVISION,
            object_key: source.object_key.as_slice().to_vec(),
            file_bytes: source.file_bytes,
            modified_ns: source.modified_ns,
            stream: source.stream.clone(),
        };
        if facts.validate().is_err()
            || identity.source == 0
            || identity.source_generation == 0
            || identity.session == 0
            || identity.output_epoch == 0
            || identity.device_generation == 0
            || identity.settings_revision == 0
            || identity.segment == 0
            || identity.stream != source.stream.stream_id
            || identity.spec_revision != source.stream.spec_revision
            || matrix.source().mask() != source.stream.channel_mask
            || !crate::pcm::sample_rate_supported(output_rate)
            || horizon == 0
            || horizon > p::MAX_HORIZON
            || header
                .as_ref()
                .is_some_and(|h| h.source != *source || expected_policy != Some(h.policy))
        {
            return Err(c::ContractError::Identity);
        }
        let basis = p::MatrixBasis::from_matrix(matrix, source.stream.sample_rate, output_rate)
            .map_err(|_| c::ContractError::Identity)?;
        Ok(Self {
            capture,
            header,
            expected_policy,
            identity,
            rate: output_rate,
            layout: matrix.target(),
            precision: T::PRECISION,
            matrix: basis,
            // These are checked context names, not truncated source/runtime hashes.
            // Full source/policy identities stay in the immutable outer DspKey.
            basis: p::InputBasis {
                source: revision.get(),
                header_policy: revision.get(),
                matrix: revision.get(),
                src: revision.get(),
            },
            horizon,
            revision,
            retired: AtomicBool::new(false),
            latest_job: AtomicU64::new(0),
            negotiated: None,
            conversion: None,
            incarnation: None,
            resource_admission: None,
        })
    }
    fn key(
        &self,
        token: c::OperationToken,
        document: &c::EqDocument,
        profile: &c::EqProfile,
        revision: c::DspRevision,
    ) -> c::DspKey {
        c::DspKey {
            token,
            document_revision: document.revision,
            profile_id: profile.id,
            profile_revision: profile.revision,
            dsp_revision: revision,
            identity: self.identity,
            source: self.captured().source.clone(),
            metadata_revision: self.captured().metadata_revision,
            header_policy: self.expected_policy,
            rate: self.rate,
            layout: self.layout,
            precision: self.precision,
        }
    }
}

struct Job {
    id: c::CompileJobId,
    role: EqSegmentRole,
    intent: c::IntentStamp,
    processing_intent: c::ProcessingIntent,
    key: c::DspKey,
    profile: Arc<c::EqProfile>,
    context: Arc<EqCompileContext>,
    source: Option<SourceBuild>,
}
enum SourceBuild {
    Legacy(source_exchange::Build),
    General(general::SourceBuild),
}
impl Job {
    fn canceled(&self, shared: &SharedCompiler) -> bool {
        shared.closing.load(Ordering::Acquire)
            || (shared.latest.load(Ordering::Acquire) != self.intent.revision.get()
                && shared.provisional.load(Ordering::Acquire) != self.intent.revision.get())
            || self.context.retired.load(Ordering::Acquire)
            || self.context.latest_job.load(Ordering::Acquire) != self.id.get()
    }
}
#[cfg(test)]
struct CompileTiming {
    gate_enter: std::time::Instant,
    gate_pass: std::time::Instant,
    work_end: std::time::Instant,
    published: std::time::Instant,
}
struct Completion {
    #[cfg(test)]
    timing: CompileTiming,
    job: Job,
    result: Result<CompileOutput, p::DspError>,
    stats: p::CacheStats,
}
enum CompileOutput {
    General(Box<general::Numerical>),
    Profile(Box<(p::CompiledDsp, c::GainSelection)>),
    Source(Box<render::SourceExchangePacket>),
    GeneralSource(Box<general::SourcePrepared>),
}
#[derive(Default)]
struct Queue {
    pending: Option<Job>,
    result: Option<Completion>,
    active: Option<c::DspKey>,
    active_job: Option<c::CompileJobId>,
    leased: Option<c::DspKey>,
}
struct SharedCompiler {
    progress: progress::Progress,
    queue: Mutex<Queue>,
    wake: Condvar,
    latest: AtomicU64,
    provisional: AtomicU64,
    closing: AtomicBool,
    capacity: AtomicBool,
    #[cfg(test)]
    gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    test_fault: AtomicU64,
    #[cfg(test)]
    test_exit_gate: Arc<crate::playback::device::DeviceTestGate>,
}
impl SharedCompiler {
    #[cfg(test)]
    fn test_panic(&self, cut: u64) {
        if self
            .test_fault
            .compare_exchange(cut, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            panic!("Generated EQ compiler owner failure at cut {cut}");
        }
    }
    /// Atomic cancellation readers do not replace the waiter's mutex protocol.
    /// Keep each predicate update and notification inside one guard lifetime.
    fn update_wait_predicate(&self, update: impl FnOnce()) {
        let _queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        update();
        self.wake.notify_one();
    }
}
// The original worker signals terminal return on both success and unwind.
// Cancellation still does not prove completion; Service::close owns the join.
struct CompilerExitWake {
    application: std::sync::Weak<Shared>,
    worker: Arc<SharedCompiler>,
}
impl Drop for CompilerExitWake {
    fn drop(&mut self) {
        self.worker.progress.advance();
        if let Some(application) = self.application.upgrade() {
            application.signal_work();
        }
    }
}
struct Service {
    shared: Arc<SharedCompiler>,
    owner: Option<JoinHandle<()>>,
    outcome: Option<CompilerOwnerOutcome>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompilerOwnerOutcome {
    NotStarted,
    RequestedStop,
    Failed(c::CompilerOwnerFailure),
}
impl CompilerOwnerOutcome {
    fn failure(self) -> Option<c::CompilerOwnerFailure> {
        match self {
            Self::Failed(failure) => Some(failure),
            _ => None,
        }
    }
}
struct CompilerCloseReport {
    retired: Vec<c::DspKey>,
    outcome: CompilerOwnerOutcome,
}
#[allow(dead_code)] // Exported budget contract awaits R's setup integration.
pub(crate) const EQ_COMPILER_WORK_BYTES: usize = Service::WORK_BYTES;
// P's exact current x64 full setup charge includes inline state and all
// certificate/design Vec/Arc owners. Runtime construction rechecks the helper.
const GENERAL_COMPILER_RETAINED_BANKS: usize = 6;
const GENERAL_COMPILER_SETUP_BYTES: usize = 49_240;
// Charged inside accounting::FIXED_ROOTS; includes actual Weak/worker/compiler
// captures, not another copy of their shared heap payloads or stack reservation.
const COMPILER_CAPTURE_OVERHEAD_ALLOWANCE: usize = 4096;
const COMPILER_CAPTURE_ALLOWANCE: usize =
    std::mem::size_of::<p::DspCompiler>() + COMPILER_CAPTURE_OVERHEAD_ALLOWANCE;
fn bounded_compiler_capture<F>(capture: F) -> F {
    const { assert!(std::mem::size_of::<F>() <= COMPILER_CAPTURE_ALLOWANCE) };
    capture
}

impl crate::application::Application {
    /// Read-only layout terms. Does not start owners, load a runtime or admit EQ.
    pub fn eq_requested_resource_accounting() -> serde_json::Value {
        accounting::report()
    }
}
impl Service {
    /// Logical compiler/cache/descriptor/work records only. Supplied shared
    /// capture/profile heap and OS thread stacks require caller aggregate charge.
    const WORK_BYTES: usize = GENERAL_COMPILER_SETUP_BYTES
        + std::mem::size_of::<render::Prepared>()
        + std::mem::size_of::<SharedCompiler>()
        + 2 * std::mem::size_of::<Job>()
        + std::mem::size_of::<Completion>()
        // One result-or-leased numerical payload, moved rather than cloned.
        + std::mem::size_of::<(p::CompiledDsp, c::GainSelection)>()
        + std::mem::size_of::<general::Numerical>()
        // Fixed coordinator/intent/output/reference layouts. R charges the
        // shared immutable payload; raw capture/profile heaps remain external.
        + std::mem::size_of::<CompilerRuntime>()
        + 3 * std::mem::size_of::<EqCompileContext>()
        + 3 * (std::mem::size_of::<crate::processing::ConversionFacts>() + 64)
        + std::mem::size_of::<CompilerExitWake>()
        + source_exchange::WORK_BYTES
        + general::SOURCE_WORK_BYTES
        + bridge::WORK_BYTES
        // Three prepared/render display snapshots, old/new Applied and one
        // source-rebind transient; shared caller/UI references are external.
        + 6 * (std::mem::size_of::<EqGainSnapshot>() + 2 * std::mem::size_of::<usize>()
            + c::MAX_OBJECT_KEY_BYTES + 4 * std::mem::size_of::<c::LoudnessReason>())
        + 4 * std::mem::size_of::<c::LoudnessReason>()
        + std::mem::size_of::<[p::BandSpec; 32]>();
    fn new(budget: usize, application: std::sync::Weak<Shared>) -> io::Result<Self> {
        if budget < Self::WORK_BYTES {
            return Err(io::Error::other(
                "Compiler resource reservation is insufficient",
            ));
        }
        let required =
            p::DspCompiler::cache_bytes_for_retained_banks(GENERAL_COMPILER_RETAINED_BANKS)
                .map_err(|e| {
                    io::Error::other(format!("Compiler layout admission failed: {e:?}"))
                })?;
        if required != GENERAL_COMPILER_SETUP_BYTES {
            return Err(io::Error::other(
                "Configured compiler layout differs from the charged six-bank setup",
            ));
        }
        let mut compiler =
            p::DspCompiler::with_retained_banks(required, GENERAL_COMPILER_RETAINED_BANKS)
                .map_err(|e| io::Error::other(format!("Compiler reservation failed: {e:?}")))?;
        let shared = Arc::new(SharedCompiler {
            progress: progress::Progress::default(),
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            latest: AtomicU64::new(0),
            provisional: AtomicU64::new(0),
            closing: AtomicBool::new(false),
            capacity: AtomicBool::new(true),
            #[cfg(test)]
            gate: Arc::default(),
            #[cfg(test)]
            test_fault: AtomicU64::new(0),
            #[cfg(test)]
            test_exit_gate: Arc::default(),
        });
        let worker = shared.clone();
        let owner = thread::Builder::new()
            .name("kouphonic-eq-compiler".into())
            .stack_size(I_THREAD_STACK_RESERVATION)
            .spawn(bounded_compiler_capture(move || {
                let _exit = CompilerExitWake {
                    application: application.clone(),
                    worker: worker.clone(),
                };
                loop {
                    let job = {
                        let mut queue = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                        while !worker.closing.load(Ordering::Acquire)
                            && ((!worker.capacity.load(Ordering::Acquire)
                                && queue.pending.as_ref().is_none_or(|j| j.source.is_none()))
                                || queue.pending.is_none()
                                || queue.result.is_some()
                                || queue.leased.is_some())
                        {
                            #[cfg(test)]
                            worker.test_panic(1); // Original idle/wait path.
                            queue = worker.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
                        }
                        if worker.closing.load(Ordering::Acquire) {
                            #[cfg(test)]
                            {
                                drop(queue);
                                worker.test_exit_gate.pass();
                                worker.test_panic(3); // Close has sealed; original join is pending.
                            }
                            break;
                        }
                        let job = queue.pending.take().unwrap();
                        queue.active = Some(job.key.clone());
                        queue.active_job = Some(job.id);
                        job
                    };
                    #[cfg(test)]
                    let gate_enter = std::time::Instant::now();
                    #[cfg(test)]
                    worker.gate.pass();
                    #[cfg(test)]
                    worker.test_panic(2); // Original admitted job, before work.
                    #[cfg(test)]
                    let began = std::time::Instant::now();
                    let mut job = job;
                    #[cfg(test)]
                    let source_job = job.source.is_some();
                    #[cfg(not(test))]
                    let result = if let Some(build) = job.source.take() {
                        compile_source_build(&mut compiler, &job, build, &worker)
                    } else {
                        if job.context.incarnation.is_some() {
                            general::compile(&mut compiler, &job, &worker)
                                .map(|p| CompileOutput::General(Box::new(p)))
                        } else {
                            compile_job(&mut compiler, &job, || job.canceled(&worker))
                                .map(|profile| CompileOutput::Profile(Box::new(profile)))
                        }
                    };
                    #[cfg(test)]
                    let (result, allocation_calls, allocation_request_bytes) =
                        i_accounting::work(|| {
                            if let Some(build) = job.source.take() {
                                compile_source_build(&mut compiler, &job, build, &worker)
                            } else {
                                if job.context.incarnation.is_some() {
                                    general::compile(&mut compiler, &job, &worker)
                                        .map(|p| CompileOutput::General(Box::new(p)))
                                } else {
                                    compile_job(&mut compiler, &job, || job.canceled(&worker))
                                        .map(|profile| CompileOutput::Profile(Box::new(profile)))
                                }
                            }
                        });
                    #[cfg(test)]
                    i_accounting::observe(
                        &job,
                        source_job,
                        allocation_calls,
                        allocation_request_bytes,
                        compiler.stats(),
                    );
                    #[allow(unused_mut)] // cfg(test) timestamp at the actual result store.
                    let mut completion = Completion {
                        #[cfg(test)]
                        timing: CompileTiming {
                            gate_enter,
                            gate_pass: began,
                            work_end: std::time::Instant::now(),
                            published: std::time::Instant::now(),
                        },
                        job,
                        result,
                        stats: compiler.stats(),
                    };
                    let mut queue = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                    queue.active = None;
                    queue.active_job = None;
                    // Exactly one result, including ownership retirement on cancel.
                    debug_assert!(queue.result.is_none());
                    #[cfg(test)]
                    {
                        completion.timing.published = std::time::Instant::now();
                    }
                    queue.result = Some(completion);
                    worker.progress.advance();
                    drop(queue);
                    if let Some(application) = application.upgrade() {
                        application.signal_work();
                    }
                }
            }))?;
        Ok(Self {
            shared,
            owner: Some(owner),
            outcome: None,
        })
    }
    fn submit(&mut self, job: Job) -> Vec<c::DspKey> {
        let mut retired = Vec::with_capacity(2);
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Source B is work for an accepted intent, not a new desired fence.
        job.context
            .latest_job
            .store(job.id.get(), Ordering::Release);
        if let Some(old) = queue.pending.take() {
            retired.push(old.key.clone());
            drop(old);
        }
        if let Some(old) = queue.result.take() {
            retired.push(old.job.key.clone());
            drop(old);
        }
        queue.pending = Some(job);
        self.shared.progress.advance();
        drop(queue);
        self.shared.wake.notify_one();
        retired
    }
    fn take(
        &mut self,
        descriptor_capacity: bool,
        current: Option<crate::pcm::Identity>,
        has_render_owners: bool,
    ) -> Option<Completion> {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Cancellation/failure must still retire even while all view permits
        // are occupied. A successful result waits rather than adding owner #4.
        let result = queue.result.as_ref()?;
        if result.result.is_ok() && !result.job.canceled(&self.shared) {
            if !descriptor_capacity
                && !matches!(
                    result.result,
                    Ok(CompileOutput::Source(_) | CompileOutput::GeneralSource(_))
                )
            {
                return None;
            }
            // Never create a second B Prepared/state to bypass the source
            // exchange. Keep the single numerical completion bounded until
            // current promotion (without live banks) or the real packet API.
            if result.job.role == EqSegmentRole::Successor
                && !matches!(
                    result.result,
                    Ok(CompileOutput::Source(_)
                        | CompileOutput::General(_)
                        | CompileOutput::GeneralSource(_))
                )
                && (current != Some(result.job.key.identity) || has_render_owners)
            {
                return None;
            }
        }
        let completion = queue.result.take()?;
        if completion.result.is_ok() {
            queue.leased = Some(completion.job.key.clone());
        }
        // Consuming a failed/canceled result can make the original compiler
        // idle; this is a real progress edge too, not only result publication.
        self.shared.progress.advance();
        drop(queue);
        self.shared.wake.notify_one();
        Some(completion)
    }
    fn release(&mut self, key: &c::DspKey) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.leased.as_ref() == Some(key) {
            queue.leased = None;
            self.shared.progress.advance();
        }
        drop(queue);
        self.shared.wake.notify_one();
    }
    fn idle(&self) -> bool {
        let queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.active.is_none()
            && queue.pending.is_none()
            && queue.result.is_none()
            && queue.leased.is_none()
    }
    fn capacity(&self, available: bool) {
        // Keep the wait predicate under its mutex, but leave an idle worker
        // asleep when an ordinary owner tick republishes unchanged capacity.
        let _queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if self.shared.capacity.load(Ordering::Acquire) != available {
            self.shared.capacity.store(available, Ordering::Release);
            self.shared.wake.notify_one();
        }
    }
    fn close(&mut self) -> CompilerCloseReport {
        let unexpected = !self.shared.closing.load(Ordering::Acquire)
            && self.owner.as_ref().is_some_and(JoinHandle::is_finished);
        self.shared.update_wait_predicate(|| {
            self.shared.closing.store(true, Ordering::Release);
        }); // Release queue before joining its original worker.
        if let Some(owner) = self.owner.take() {
            #[cfg(test)]
            let worker_id = owner.thread().id();
            let joined = owner.join().is_ok();
            #[cfg(test)]
            i_accounting::joined(worker_id, joined);
            self.outcome = Some(if !joined {
                CompilerOwnerOutcome::Failed(c::CompilerOwnerFailure::Panicked)
            } else if unexpected {
                CompilerOwnerOutcome::Failed(c::CompilerOwnerFailure::UnexpectedExit)
            } else {
                CompilerOwnerOutcome::RequestedStop
            });
        }
        let outcome = *self.outcome.get_or_insert(CompilerOwnerOutcome::NotStarted);
        let mut retired = Vec::with_capacity(3);
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = queue.pending.take() {
            retired.push(old.key.clone());
            drop(old);
        }
        if let Some(old) = queue.result.take() {
            retired.push(old.job.key.clone());
            drop(old);
        }
        if outcome.failure().is_some()
            && let Some(key) = queue.active.take()
        {
            retired.push(key);
        }
        queue.active_job = None;
        CompilerCloseReport { retired, outcome }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.close();
    }
}

fn compile_source_build(
    compiler: &mut p::DspCompiler,
    job: &Job,
    build: SourceBuild,
    shared: &SharedCompiler,
) -> Result<CompileOutput, p::DspError> {
    match build {
        SourceBuild::Legacy(build) => {
            source_exchange::compile(compiler, job, build, shared).map(CompileOutput::Source)
        }
        SourceBuild::General(build) => general::compile_source(compiler, job, build, shared)
            .map(|result| CompileOutput::GeneralSource(Box::new(result))),
    }
}
fn compile_job(
    compiler: &mut p::DspCompiler,
    job: &Job,
    canceled: impl FnMut() -> bool,
) -> Result<(p::CompiledDsp, c::GainSelection), p::DspError> {
    compile_profile_processing(
        compiler,
        &job.profile,
        &job.context,
        job.processing_intent.bypassed(),
        canceled,
    )
}
#[cfg(test)]
fn compile_profile(
    compiler: &mut p::DspCompiler,
    profile: &c::EqProfile,
    context: &EqCompileContext,
    canceled: impl FnMut() -> bool,
) -> Result<(p::CompiledDsp, c::GainSelection), p::DspError> {
    compile_profile_processing(compiler, profile, context, false, canceled)
}
fn compile_profile_processing(
    compiler: &mut p::DspCompiler,
    profile: &c::EqProfile,
    context: &EqCompileContext,
    bypassed: bool,
    canceled: impl FnMut() -> bool,
) -> Result<(p::CompiledDsp, c::GainSelection), p::DspError> {
    // Only optional host processing changes. Mandatory backend header gain is
    // already in PCM and its credential is preserved for status/provenance.
    let effective;
    let profile = if bypassed {
        effective = {
            let mut profile = profile.clone();
            profile.enabled = false;
            profile.rg_mode = c::ReplayGainMode::Disabled;
            profile.preamp_applied_db = c::PreampDb::new(0.0).unwrap();
            profile.preamp_without_db = c::PreampDb::new(0.0).unwrap();
            profile.suppress_boosts = false;
            profile.points = c::BoundedVec::default();
            profile
        };
        &effective
    } else {
        profile
    };
    let selection = crate::metadata::loudness::resolve_gain(
        profile,
        context.captured(),
        context.header.as_deref(),
        context.expected_policy,
    );
    let mut bands = [p::BandSpec {
        id: 0,
        frequency_hz: 1000.0,
        gain_db: 0.0,
        q: 1.0,
    }; c::MAX_POINTS];
    for (out, point) in bands.iter_mut().zip(profile.points.as_slice()) {
        *out = p::BandSpec {
            id: point.id.get(),
            frequency_hz: point.frequency_hz.get(),
            gain_db: point.gain_db.get(),
            q: point.q.get(),
        };
    }
    let compiled = compiler.compile(
        p::CompileRequest {
            profile: p::ProfileDspSpec {
                enabled: profile.enabled,
                bands: &bands[..profile.points.as_slice().len()],
                suppress_boosts: profile.suppress_boosts,
            },
            gain: p::GainInput {
                requested_db: selection.requested_db,
                peak: selection
                    .selected
                    .and_then(|g| g.matching_peak)
                    .map_or(p::PeakInput::Unknown, |v| p::PeakInput::Matching(v.get())),
            },
            rate: context.rate,
            precision: context.precision,
            matrix: context.matrix,
            basis: context.basis,
            horizon: context.horizon,
        },
        canceled,
    )?;
    Ok((compiled, selection))
}

#[allow(dead_code)] // Retained compiler result awaits the gated R handoff.
struct RetainedCandidate {
    processing_intent: c::ProcessingIntent,
    key: c::DspKey,
    profile: Arc<c::EqProfile>,
    prepared: Box<render::Prepared>,
    response: p::ResponseIdentity,
    selection: c::GainSelection,
    stats: p::CacheStats,
    coefficients: Arc<EqCoefficientSnapshot>,
    gains: Arc<EqGainSnapshot>,
}
struct RenderRecord {
    processing_intent: c::ProcessingIntent,
    key: c::DspKey,
    binding: Option<SourceBinding>,
    profile: Arc<c::EqProfile>,
    coefficients: Arc<EqCoefficientSnapshot>,
    gains: Option<Arc<EqGainSnapshot>>,
    // The same immutable R descriptor, never an IIR-state/certificate clone.
    // No history outside these existing three owner records is retained.
    preparation: Arc<render::PreparationView>,
}
struct SourceBinding {
    key: c::DspKey,
    serial: c::SourceBindingSerial,
}
/// Deliberately has no production constructor in this HOLD milestone. Numerical,
/// transition, input/state and aggregate resource admission must precede one.
#[allow(dead_code)]
#[derive(Clone, Copy)]
struct QualifiedLiveAdmission(());
/// Initial preparation is qualified independently of live overlap.
#[derive(Clone, Copy)]
struct QualifiedStartupAdmission(());
#[derive(Clone, Copy)]
#[allow(dead_code)] // Separate R classifier/adoption remains pending.
enum SavedLiveDecision {
    PreparationOnly,
    Assess,
    Qualified,
    Deferred(c::LiveDeferralReason),
}
#[derive(Default)]
pub(super) struct CompilerRuntime {
    contexts: [Option<Arc<EqCompileContext>>; 2],
    general: general::Runtime,
    bridge: bridge::Runtime,
    resources: resource_admission::Runtime,
    service: Option<Service>,
    ready: Option<RetainedCandidate>,
    next_job: u64,
    next_intent: u64,
    intent: Option<c::IntentStamp>,
    processing_intent: Option<c::ProcessingIntent>,
    readmission_token: Option<c::OperationToken>,
    published_intent: Option<(NonZeroU64, c::IntentStamp)>,
    published_processing_intent: Option<(NonZeroU64, c::ProcessingIntent)>,
    intent_profile: Option<Arc<c::EqProfile>>,
    latest: Option<c::DspKey>,
    closed: bool,
    owner_failure: Option<c::CompilerOwnerFailure>,
    shutdown_failure_reported: bool,
    lane: Option<render::Port>,
    lane_epoch: Option<NonZeroU64>,
    render_records: [Option<RenderRecord>; 3],
    geometry: Option<Arc<EqCoefficientGeometry>>,
    lifecycle: lifecycle::LifecycleRuntime,
    output: output::OutputRuntime,
    source: source_exchange::Runtime,
    paused: paused::Runtime,
    initial_refusal: Option<activation::InitialRefusal>,
    preflight: Option<deferral::LivePreflight>,
    live_pending: Option<live_reservation::Pending>,
    // Internal continuity protection survives independent UI failure projection.
    saved_requires_new_start: bool,
    next_startup: u64,
    startup_attempt: Option<activation::StartupAttempt>,
    #[cfg(test)]
    startup_scenario: Option<Arc<crate::application::startup_probe::Scenario>>,
    #[cfg(test)]
    timing_qualification: Option<Arc<admission::TestQualification>>,
    #[cfg(test)]
    commit_gate: Option<Arc<live_reservation::CommitGate>>,
    #[cfg(test)]
    next_live_decision: Option<SavedLiveDecision>,
}

impl Owner {
    #[cfg(feature = "application-integration-controls")]
    pub(crate) fn eq_admitted_processing_intent(&self) -> Option<c::ProcessingIntent> {
        self.eq_runtime.compiler.processing_intent
    }
    #[cfg(test)]
    pub(crate) fn eq_install_startup_scenario(
        &mut self,
        scenario: Option<Arc<crate::application::startup_probe::Scenario>>,
    ) {
        self.eq_runtime.compiler.startup_scenario = scenario;
    }
    #[cfg(all(test, feature = "original-startup-eq-diagnostics"))]
    pub(crate) fn eq_composition_accounting_begin() {
        i_accounting::begin();
    }
    #[cfg(all(test, feature = "original-startup-eq-diagnostics"))]
    pub(crate) fn eq_composition_accounting_maximum() -> serde_json::Value {
        tests::accounting_maximum()
    }
    #[cfg(all(test, feature = "original-startup-eq-diagnostics"))]
    pub(crate) fn eq_composition_accounting_report() -> serde_json::Value {
        i_accounting::report()
    }
    fn eq_advance_intent(&mut self) -> Result<c::IntentStamp, c::DspReason> {
        if let Some(token) = self.eq_runtime.compiler.readmission_token.take() {
            self.eq_retire_compiler_token(token);
        }
        let next = self
            .eq_runtime
            .compiler
            .next_intent
            .checked_add(1)
            .ok_or(c::DspReason::Busy)?;
        let profile = Arc::new(
            self.view
                .eq
                .saved
                .active_profile()
                .map_err(|_| c::DspReason::Stale)?
                .clone(),
        );
        let processing_intent =
            c::ProcessingIntent::capture(&self.view.eq.saved, c::DspRevision::new(next).unwrap())
                .map_err(|_| c::DspReason::Stale)?;
        let stamp = processing_intent.stamp();
        self.eq_runtime.compiler.next_intent = next;
        self.eq_runtime.compiler.intent = Some(stamp);
        self.eq_runtime.compiler.processing_intent = Some(processing_intent);
        self.eq_runtime.compiler.initial_refusal = None;
        self.eq_runtime.compiler.intent_profile = Some(profile);
        if let Some(service) = &self.eq_runtime.compiler.service {
            service.shared.latest.store(next, Ordering::Release);
            service.shared.wake.notify_one();
        }
        self.eq_retire_candidate(c::DspState::Superseded);
        self.eq_general_retire_candidate(c::DspState::Superseded);
        self.eq_retire_source_candidate(c::DspState::Superseded);
        self.view.eq.coefficients.candidate = None;
        self.eq_clear_gain_candidate();
        self.view.eq.coefficients.unavailable = None;
        self.eq_publish_intent(); // Busy retains the accepted stamp for retry.
        Ok(stamp)
    }
    fn eq_publish_intent(&mut self) -> bool {
        let runtime = &mut self.eq_runtime.compiler;
        let (Some(stamp), Some(epoch), Some(lane)) =
            (runtime.intent, runtime.lane_epoch, runtime.lane.as_mut())
        else {
            return false;
        };
        if let Some(processing) = runtime.processing_intent.filter(|p| p.stamp() == stamp) {
            if runtime.published_processing_intent == Some((epoch, processing)) {
                return true;
            }
            if lane.desire_processing(processing).is_err() {
                // A winning admitted intent remains retained until the original
                // consumer observes this exact full stamp. Busy cannot undo it.
                if let Some(key) = runtime
                    .latest
                    .as_ref()
                    .filter(|k| k.dsp_revision == stamp.revision)
                {
                    self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                        token: key.token,
                        document: stamp.document,
                        phase: c::ProcessingOperationPhase::CommittedAwaitingPublication,
                    });
                }
                return false;
            }
            runtime.published_processing_intent = Some((epoch, processing));
        } else {
            // Historical synthetic fixtures still exercise the legacy stamp
            // path. A production capture must carry complete durable intent.
            #[cfg(not(test))]
            return false;
            #[cfg(test)]
            {
                if runtime.published_intent == Some((epoch, stamp)) {
                    return true;
                }
                if lane.desire_intent(stamp).is_err() {
                    return false;
                }
            }
        }
        runtime.published_intent = Some((epoch, stamp));
        #[cfg(test)]
        if let Some(s) = &runtime.startup_scenario {
            let key = runtime
                .latest
                .as_ref()
                .filter(|k| k.dsp_revision == stamp.revision);
            s.record(
                "full_intent_published",
                key.map_or(0, |k| k.token.get()),
                Some(stamp.document.get()),
                key,
                std::time::Instant::now(),
            );
        }
        true
    }
    fn eq_descriptor_capacity(&self) -> bool {
        self.eq_runtime.compiler.general.owners()
            + self
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .flatten()
                .count()
            < 3
            && self
                .eq_runtime
                .compiler
                .lane
                .as_ref()
                .is_none_or(|lane| lane.preparation_owners() < 3)
    }
    fn eq_refresh_compiler_capacity(&self) {
        if let Some(service) = &self.eq_runtime.compiler.service {
            service.capacity(self.eq_descriptor_capacity());
        }
    }
    /// Only actual original-owner join/release permits dropping the old lane.
    /// Compiler cancellation ownership and its source ACK remain independent.
    #[allow(dead_code)] // R's private proof/event surface is the next owner slice.
    pub(crate) fn eq_output_owner_retired(
        &mut self,
        proof: &(impl EqOutputRetirementProof + ?Sized),
    ) -> io::Result<EqOutputRetirementAck> {
        let epoch = proof.output_epoch().get();
        // Preserve already accepted R2 FIFO events even when cleanup is unsafe.
        // Never drain a newer epoch's lane in response to an old proof.
        if self.eq_runtime.compiler.lane_epoch.map(NonZeroU64::get) == Some(epoch) {
            self.eq_render_replies();
            self.eq_output_tick();
        }
        if !proof.owner_joined() {
            return Err(io::Error::other("Original output owner has not joined"));
        }
        if !proof.output_released() || !proof.sources_retired() || !proof.cleanup_safe() {
            return Err(io::Error::other(
                "Output/source cleanup does not prove reusable retirement",
            ));
        }
        self.eq_startup_output_retired(epoch);
        self.eq_runtime
            .compiler
            .resources
            .output_returned(proof.output_epoch());
        if self.eq_runtime.compiler.lane_epoch.map(NonZeroU64::get) == Some(epoch) {
            // The joined renderer has dropped its consumer/active descriptors.
            // Drop our producer/reply owner before releasing remaining tokens:
            // queued descriptors may still be owned by that producer's ring.
            let lane = self.eq_runtime.compiler.lane.take();
            self.eq_runtime.compiler.lane_epoch = None;
            drop(lane);
            self.eq_bridge_retired_epoch(epoch);
            self.eq_general_retired_epoch(epoch);
            if let Some(key) = self
                .eq_runtime
                .compiler
                .live_pending
                .as_ref()
                .map(|p| p.key.clone())
            {
                self.eq_live_original_return(&key);
            }
            self.eq_retire_source_epoch(proof.output_epoch());
            self.eq_retire_output_epoch(proof.output_epoch());
        }
        let mut retired: [Option<c::DspKey>; 3] = Default::default();
        for (index, record) in self
            .eq_runtime
            .compiler
            .render_records
            .iter_mut()
            .enumerate()
        {
            if record
                .as_ref()
                .is_some_and(|r| r.key.identity.output_epoch == epoch)
            {
                retired[index] = record.take().map(|r| r.key);
            }
        }
        for key in retired.into_iter().flatten() {
            self.view.eq.coefficients.clear_candidate(&key);
            self.eq_token_dsp_state(key.token, c::DspState::Interrupted);
            let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(index) = mailbox
                .slots
                .iter()
                .position(|s| s.as_ref().is_some_and(|s| s.status.token == key.token))
            {
                let slot = mailbox.slots[index].as_mut().unwrap();
                if slot.pipeline_owner == PipelineOwner::Render {
                    let desire = self.eq_preflight_owns_token(key.token);
                    slot.pipeline_owner = if desire {
                        PipelineOwner::Compiler
                    } else {
                        PipelineOwner::None
                    };
                    slot.status.owners_pending = desire;
                    if !desire && slot.ui_observed && slot.status.phase.terminal() {
                        mailbox.slots[index].take();
                    }
                }
            }
        }
        self.eq_refresh_compiler_capacity();
        let identities: [Option<crate::pcm::Identity>; 2] = std::array::from_fn(|index| {
            self.eq_runtime.compiler.contexts[index]
                .as_ref()
                .filter(|c| c.identity.output_epoch == epoch)
                .map(|c| c.identity)
        });
        let mut completed = true;
        for identity in identities.into_iter().flatten() {
            completed &= self.eq_retire_compile_segment(identity);
        }
        Ok(if completed {
            EqOutputRetirementAck::Retired
        } else {
            EqOutputRetirementAck::PendingCompiler
        })
    }
    /// Only an actual source/output retirement observation may call this. False
    /// retains its raw fact until the original active compiler cancellation is
    /// observed; caller must not materialize a third raw source in the meantime.
    #[allow(dead_code)]
    pub(crate) fn eq_retire_compile_segment(&mut self, identity: crate::pcm::Identity) -> bool {
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.identity == identity)
        {
            self.eq_suspend_preflight(c::ProcessingPendingReason::PendingForSuccessor);
        }
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.identity == identity)
        {
            self.shared.eq_live_fence.invalidate();
        }
        self.eq_retire_source_identity(identity);
        for context in self.eq_runtime.compiler.contexts.iter().flatten() {
            if context.identity == identity {
                context.retired.store(true, Ordering::Release);
            }
        }
        if self
            .view
            .eq
            .coefficients
            .candidate
            .as_ref()
            .is_some_and(|v| v.key().identity == identity)
        {
            self.view.eq.coefficients.candidate = None;
        }
        if self
            .view
            .eq
            .gains
            .candidate()
            .is_some_and(|snapshot| snapshot.key().identity == identity)
        {
            self.eq_clear_gain_candidate();
        }
        if self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.identity == identity)
        {
            self.eq_retire_candidate(c::DspState::Interrupted);
        }
        let mut retired = Vec::with_capacity(2);
        let mut active = false;
        if let Some(service) = &mut self.eq_runtime.compiler.service {
            let mut queue = service
                .shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if queue
                .pending
                .as_ref()
                .is_some_and(|j| j.key.identity == identity)
            {
                let job = queue.pending.take().unwrap();
                retired.push(job.key.clone());
                drop(job);
            }
            if queue
                .result
                .as_ref()
                .is_some_and(|c| c.job.key.identity == identity)
            {
                let result = queue.result.take().unwrap();
                retired.push(result.job.key.clone());
                drop(result);
            }
            active = queue
                .active
                .as_ref()
                .is_some_and(|k| k.identity == identity);
        }
        for key in retired {
            self.eq_general_source_job_ended(key.token);
            self.eq_token_dsp_state(key.token, c::DspState::Interrupted);
            self.eq_retire_compiler_token(key.token);
        }
        if active || self.eq_bridge_retiring_source(identity) {
            return false;
        }
        for context in &mut self.eq_runtime.compiler.contexts {
            if context.as_ref().is_some_and(|c| c.identity == identity) {
                context.take();
            }
        }
        self.eq_runtime.compiler.resources.source_returned(identity);
        true
    }
    #[allow(dead_code)]
    pub(crate) fn eq_promote_compile_successor(
        &mut self,
        identity: crate::pcm::Identity,
    ) -> io::Result<()> {
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.identity == identity)
        {
            return Ok(());
        }
        if self.eq_runtime.compiler.contexts[0].is_some()
            || !self.eq_runtime.compiler.contexts[1]
                .as_ref()
                .is_some_and(|c| c.identity == identity)
        {
            return Err(io::Error::other(
                "Retire A's actual compiler/source ownership before promoting B",
            ));
        }
        self.shared.eq_live_fence.invalidate();
        self.eq_runtime.compiler.contexts[0] = self.eq_runtime.compiler.contexts[1].take();
        if self.eq_runtime.compiler.paused.context.is_some() {
            self.eq_hold_paused_context();
        }
        if let Some(service) = &self.eq_runtime.compiler.service {
            let queue = service
                .shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.eq_runtime.compiler.latest = queue
                .pending
                .as_ref()
                .map(|j| &j.key)
                .or_else(|| queue.result.as_ref().map(|r| &r.job.key))
                .or(queue.active.as_ref())
                .filter(|key| key.identity == identity)
                .cloned()
                .or_else(|| {
                    self.eq_runtime
                        .compiler
                        .render_records
                        .iter()
                        .flatten()
                        .map(|r| r.binding.as_ref().map_or(&r.key, |b| &b.key))
                        .find(|key| {
                            key.identity == identity
                                && self
                                    .eq_runtime
                                    .compiler
                                    .intent
                                    .is_some_and(|intent| intent.revision == key.dsp_revision)
                        })
                        .cloned()
                });
        }
        Ok(())
    }
    /// Setup/B preparation of the already durable profile uses the same four
    /// slots, with no frontend caller and no settings replacement. Missing space
    /// is Busy/Full; source handoff must not wait on render or use stale tags.
    #[allow(dead_code)]
    pub(crate) fn eq_prepare_saved_segment(
        &mut self,
        role: EqSegmentRole,
    ) -> Result<c::OperationToken, CommandAdmission> {
        if self.eq_runtime.compiler.closed {
            return Err(CommandAdmission::Closed);
        }
        if self.eq_runtime.compiler.contexts[role.index()]
            .as_ref()
            .is_none_or(|context| context.retired.load(Ordering::Acquire))
        {
            return Err(CommandAdmission::Invalid);
        }
        if self.eq_runtime.compiler.contexts[role.index()]
            .as_ref()
            .is_some_and(|context| self.eq_candidate_cleanup_matches(context.identity))
        {
            return Err(CommandAdmission::Invalid);
        }
        if self.settings_outcome_uncertain() {
            return Err(CommandAdmission::Busy);
        }
        if role == EqSegmentRole::Successor
            && self
                .eq_runtime
                .compiler
                .service
                .as_ref()
                .is_some_and(|service| {
                    let queue = service
                        .shared
                        .queue
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    queue.pending.is_some() || queue.result.is_some()
                })
        {
            // Retain the actual Ready event; B must not replace queued A work.
            return Err(CommandAdmission::Busy);
        }
        let token = if role == EqSegmentRole::Current {
            if let Some(token) = self.eq_runtime.compiler.readmission_token.take() {
                self.eq_hold_compiler_token(token);
                token
            } else {
                self.eq_reserve_preparation()?
            }
        } else {
            self.eq_reserve_preparation()?
        };
        if role == EqSegmentRole::Successor
            && self.eq_runtime.compiler.contexts[1]
                .as_ref()
                .is_some_and(|c| c.incarnation.is_some())
            && (self.eq_runtime.compiler.general.owners() != 0
                || self.eq_runtime.compiler.general.has_running_other_than(
                    self.eq_runtime.compiler.contexts[1]
                        .as_ref()
                        .unwrap()
                        .identity,
                ))
        {
            if let Err(error) = self.eq_general_prepare_source(token) {
                self.eq_retire_compiler_token(token);
                return Err(error);
            }
            return Ok(token);
        }
        if role == EqSegmentRole::Successor
            && self
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .any(Option::is_some)
        {
            if let Err(error) = self.eq_prepare_source(token) {
                self.eq_retire_compiler_token(token);
                return Err(error);
            }
            return Ok(token);
        }
        self.eq_prepare_segment(token, role);
        Ok(token)
    }
    fn eq_reserve_preparation(&self) -> Result<c::OperationToken, CommandAdmission> {
        let mut mailbox = self
            .shared
            .eq
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let index = mailbox
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(CommandAdmission::Full)?;
        let next = mailbox
            .latest_token
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        let token = c::OperationToken::new(next).map_err(|_| CommandAdmission::Closed)?;
        mailbox.latest_token = next;
        mailbox.slots[index] = Some(Slot {
            operation: None,
            retry_readback: false,
            pipeline_owner: PipelineOwner::Compiler,
            ui_observed: true,
            status: EqOperationStatus {
                token,
                base_revision: self.view.eq.saved.revision,
                document_revision: Some(self.view.eq.saved.revision),
                phase: EqOperationPhase::Saved,
                failure: None,
                message: "Preparing the already saved profile for an admitted segment.".into(),
                dsp_state: Some(c::DspState::Pending),
                owners_pending: true,
            },
        });
        Ok(token)
    }
    /// Call only for the actual Ready/output owner. Taking a lane is setup work
    /// and does not submit/activate any descriptor or poll a second clock snapshot.
    #[allow(dead_code)]
    pub(crate) fn eq_attach_dsp_lane(&mut self, epoch: NonZeroU64) -> io::Result<()> {
        if !self.eq_runtime.compiler.resources.session_available(epoch) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Original session allocation owners are still retained",
            ));
        }
        if self.eq_runtime.compiler.lane.is_some() {
            return Err(io::Error::other("DSP lane is already owned"));
        }
        let lane = self
            .playback
            .as_ref()
            .and_then(DevicePlayback::take_dsp_lane)
            .ok_or_else(|| io::Error::other("DSP lane is not ready"))?
            .map_err(|e| io::Error::other(format!("DSP lane setup failed: {e:?}")))?;
        self.eq_runtime
            .compiler
            .resources
            .insert_session(epoch, lane.resource_progress_owners())
            .map_err(|reason| {
                io::Error::other(format!(
                    "Original session resource admission refused: {reason:?}"
                ))
            })?;
        lane.progress()
            .install_wake(self.shared.render_progress_wake())
            .map_err(|e| io::Error::other(format!("Processing progress wake refused: {e:?}")))?;
        lane.progress().subscribe(lane.progress().snapshot());
        self.eq_runtime.compiler.lane = Some(lane);
        self.eq_runtime.compiler.lane_epoch = Some(epoch);
        Ok(())
    }
    pub(super) fn eq_hold_compiler_token(&self, token: c::OperationToken) {
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = mailbox
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.status.token == token)
        {
            slot.pipeline_owner = PipelineOwner::Compiler;
            slot.status.owners_pending = true;
        }
    }
    fn eq_compiler_token_in_use(&self, token: c::OperationToken) -> bool {
        let runtime = &self.eq_runtime.compiler;
        if self.eq_preflight_owns_token(token)
            || runtime.ready.as_ref().is_some_and(|r| r.key.token == token)
            || runtime.general.control_owns(token)
            || runtime.bridge.owns(token)
            || runtime.paused.owns(token)
            || runtime.source.owns(token)
        {
            return true;
        }
        runtime
            .service
            .as_ref()
            .is_some_and(|service| match service.shared.queue.try_lock() {
                Ok(queue) => {
                    queue.pending.as_ref().is_some_and(|j| j.key.token == token)
                        || queue
                            .result
                            .as_ref()
                            .is_some_and(|r| r.job.key.token == token)
                        || queue.active.as_ref().is_some_and(|k| k.token == token)
                        || queue.leased.as_ref().is_some_and(|k| k.token == token)
                }
                Err(_) => true,
            })
    }
    fn eq_reap_compiler_tokens(&self, closing: bool) {
        let tokens: [Option<c::OperationToken>; c::MAX_OUTSTANDING_OPERATIONS] = {
            let mailbox = if closing {
                Some(self.shared.eq.lock().unwrap_or_else(|e| e.into_inner()))
            } else {
                self.shared.eq.try_lock().ok()
            };
            let Some(mailbox) = mailbox else {
                return;
            };
            std::array::from_fn(|i| {
                mailbox.slots[i]
                    .as_ref()
                    .filter(|s| s.pipeline_owner == PipelineOwner::Compiler)
                    .map(|s| s.status.token)
            })
        };
        for token in tokens.into_iter().flatten() {
            self.eq_retire_compiler_token(token);
        }
    }
    fn eq_retire_compiler_token(&self, token: c::OperationToken) {
        if self.eq_compiler_token_in_use(token) {
            return;
        }
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = mailbox
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.status.token == token))
        {
            let slot = mailbox.slots[index].as_mut().unwrap();
            if slot.pipeline_owner == PipelineOwner::Compiler {
                slot.pipeline_owner = PipelineOwner::None;
                slot.status.owners_pending = false;
            }
            if slot.ui_observed
                && slot.pipeline_owner == PipelineOwner::None
                && slot.status.phase.terminal()
            {
                mailbox.slots[index].take();
            }
        }
    }
    fn eq_token_dsp_state(&self, token: c::OperationToken, state: c::DspState) {
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = mailbox
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.status.token == token)
        {
            slot.status.dsp_state = Some(state);
        }
    }
    fn eq_publish_compile(
        &mut self,
        key: c::DspKey,
        state: c::DspState,
        reason: Option<c::DspReason>,
        text: &str,
    ) {
        if state == c::DspState::Rejected {
            self.eq_bridge_reject_key(&key);
        }
        #[cfg(test)]
        if state == c::DspState::Prepared {
            self.eq_timing_prepared(&key);
        }
        if (state == c::DspState::Rejected
            || (state == c::DspState::Interrupted
                && reason == Some(c::DspReason::CompilerOwnerStopped)))
            && !self.eq_preflight_matches(&key)
            && self.eq_runtime.compiler.intent.is_some_and(|intent| {
                intent.revision == key.dsp_revision
                    && intent.document == key.document_revision
                    && intent.profile == key.profile_id
                    && intent.profile_revision == key.profile_revision
            })
            && let Some(epoch) = NonZeroU64::new(key.identity.output_epoch)
        {
            self.eq_refuse_initial_dsp(epoch, reason.unwrap_or(c::DspReason::NumericalFault));
        }
        self.eq_token_dsp_state(key.token, state);
        if self.eq_status_is_current(&key) {
            self.view.eq.dsp = Some(Arc::new(c::DspReply {
                key,
                state,
                accepted_span: None,
                reason,
            }));
            self.view.eq.audio_message = bounded_error(text).into();
        }
    }
    fn eq_status_is_current(&self, key: &c::DspKey) -> bool {
        let keep_saved_failure = self.view.eq.dsp.as_ref().is_some_and(|previous| {
            previous.state == c::DspState::Rejected
                && previous.key.document_revision == self.view.eq.saved.revision
                && previous.key.dsp_revision > key.dsp_revision
        });
        !keep_saved_failure
            && (self.eq_runtime.compiler.latest.as_ref() == Some(key)
                || self.eq_preflight_matches(key))
    }
    fn eq_retire_candidate(&mut self, state: c::DspState) {
        if let Some(candidate) = self.eq_runtime.compiler.ready.take() {
            let key = candidate.key.clone();
            self.view.eq.coefficients.clear_candidate(&key);
            self.view.eq.gains.clear_candidate(&key);
            drop(candidate); // Actual coefficient/metadata owner retires off render.
            if let Some(service) = &mut self.eq_runtime.compiler.service {
                service.release(&key);
            }
            self.eq_token_dsp_state(key.token, state);
            self.eq_retire_compiler_token(key.token);
        }
    }
    fn eq_clear_gain_candidate(&mut self) {
        if let Some(key) = self
            .view
            .eq
            .gains
            .candidate()
            .map(|snapshot| snapshot.key().clone())
        {
            self.view.eq.gains.clear_candidate(&key);
        }
    }
    /// R/setup integration seam. Changed-source replacement waits for actual
    /// compiler retirement, preventing an extra old raw capture from accumulating.
    #[allow(dead_code)]
    pub(crate) fn eq_set_compile_context(
        &mut self,
        role: EqSegmentRole,
        context: Arc<EqCompileContext>,
        compiler_budget: usize,
    ) -> io::Result<()> {
        if self.eq_runtime.compiler.closed {
            return Err(io::Error::other("Compiler is closed"));
        }
        if self.eq_candidate_cleanup_matches(context.identity) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Original candidate cleanup still owns this context",
            ));
        }
        if role == EqSegmentRole::Current {
            if let Some(epoch) = NonZeroU64::new(context.identity.output_epoch) {
                self.eq_bind_startup_source(epoch, context.identity)
                    .map_err(|reason| {
                        io::Error::other(format!(
                            "Startup source authorization refused: {reason:?}"
                        ))
                    })?;
            }
            self.eq_discard_paused_context();
            if self.eq_runtime.compiler.paused.context.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Wait for paused compiler retirement before a new Ready",
                ));
            }
        }
        if let Some(old) = &self.eq_runtime.compiler.contexts[role.index()] {
            if old.identity == context.identity && old.captured() != context.captured() {
                return Err(io::Error::other(
                    "A segment's captured tags cannot change during playback",
                ));
            }
            if old.revision == context.revision {
                return Err(io::Error::other(
                    "A replacement context requires a fresh exact basis revision",
                ));
            }
        }
        if self.eq_runtime.compiler.contexts[role.index()].is_some()
            && self
                .eq_runtime
                .compiler
                .service
                .as_ref()
                .is_some_and(|s| !s.idle())
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Wait for actual compiler/result retirement before replacing context",
            ));
        }
        if self.eq_runtime.compiler.service.is_none() {
            self.eq_runtime.compiler.service =
                Some(Service::new(compiler_budget, Arc::downgrade(&self.shared))?);
            if let Some(intent) = self.eq_runtime.compiler.intent {
                self.eq_runtime
                    .compiler
                    .service
                    .as_ref()
                    .unwrap()
                    .shared
                    .latest
                    .store(intent.revision.get(), Ordering::Release);
            }
        }
        if context.retired.load(Ordering::Acquire) {
            return Err(io::Error::other(
                "A retired source context cannot be reused",
            ));
        }
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        if role == EqSegmentRole::Current {
            self.shared.eq_live_fence.invalidate();
        }
        self.eq_runtime.compiler.contexts[role.index()] = Some(context);
        Ok(())
    }
    fn eq_current_preparation_pending(&self, context: &EqCompileContext) -> bool {
        let runtime = &self.eq_runtime.compiler;
        let Some(intent) = runtime.intent else {
            return false;
        };
        if runtime.paused.has_pending_for(context) {
            return true;
        }
        let current = |key: &c::DspKey| {
            key.identity == context.identity && key.dsp_revision == intent.revision
        };
        if runtime
            .ready
            .as_ref()
            .is_some_and(|ready| current(&ready.key))
            || runtime.render_records.iter().flatten().any(|record| {
                let key = record
                    .binding
                    .as_ref()
                    .map_or(&record.key, |binding| &binding.key);
                current(key)
                    && self
                        .view
                        .eq
                        .applied
                        .as_ref()
                        .is_none_or(|applied| applied.key != *key)
            })
        {
            return true;
        }
        let Some(service) = &runtime.service else {
            return false;
        };
        let queue = service
            .shared
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let needed = |job: &Job| {
            job.role == EqSegmentRole::Current
                && current(&job.key)
                && !job.canceled(&service.shared)
        };
        queue.pending.as_ref().is_some_and(needed)
            || queue
                .result
                .as_ref()
                .is_some_and(|result| result.result.is_ok() && needed(&result.job))
            || (queue.active.as_ref().is_some_and(current)
                && queue
                    .active_job
                    .is_some_and(|job| job.get() == context.latest_job.load(Ordering::Acquire)))
    }
    pub(super) fn eq_compile_saved(&mut self, token: c::OperationToken, previous: &c::EqDocument) {
        // R's advisory checks the numerical candidate, not nominal Saved bands.
        #[cfg(test)]
        let decision = self
            .eq_runtime
            .compiler
            .next_live_decision
            .take()
            .or_else(|| {
                self.eq_runtime.compiler.startup_scenario.as_ref()
                    .filter(|scenario| scenario.refuse_next_live_save.swap(false, Ordering::AcqRel))
                    .map(|_| SavedLiveDecision::Deferred(c::LiveDeferralReason::ResourceLimit))
            })
            .unwrap_or(SavedLiveDecision::Assess);
        #[cfg(not(test))]
        let decision = SavedLiveDecision::Assess;
        self.eq_compile_saved_with_deferral(token, previous, decision);
    }
    #[cfg(test)]
    pub(crate) fn eq_test_refuse_next_live_update(&mut self, reason: c::LiveDeferralReason) {
        self.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(reason));
    }
    fn eq_compile_saved_with_deferral(
        &mut self,
        token: c::OperationToken,
        previous: &c::EqDocument,
        decision: SavedLiveDecision,
    ) {
        if self.eq_runtime.compiler.closed {
            self.eq_retire_compiler_token(token);
            return;
        }
        let old = previous.active_profile().ok();
        let saved = self.view.eq.saved.clone();
        if previous.processing_bypassed
            && saved.processing_bypassed
            && self.eq_runtime.compiler.preflight.is_none()
        {
            // Profile values remain durable intent for the next re-enable.
            // Nothing audible changes, so do not allocate a bank/cache job or
            // label a dry native span as this newly Saved filter profile.
            self.eq_retire_compiler_token(token);
            self.view.eq.audio_message =
                "Saved for re-enable; optional processing remains bypassed.".into();
            return;
        }
        let new = saved.active_profile().ok();
        let same_audio_except_target = |a: &c::EqProfile, b: &c::EqProfile| {
            a.id == b.id
                && a.enabled == b.enabled
                && a.rg_mode == b.rg_mode
                && a.preamp_applied_db == b.preamp_applied_db
                && a.preamp_without_db == b.preamp_without_db
                && a.suppress_boosts == b.suppress_boosts
                && a.points == b.points
        };
        let intent_changed = self.eq_runtime.compiler.preflight.is_some()
            || previous.processing_bypassed != saved.processing_bypassed
            || match (old, new) {
                (Some(a), Some(b)) => {
                    !same_audio_except_target(a, b) || a.target_loudness != b.target_loudness
                }
                _ => true,
            };
        let mut relevant = intent_changed;
        // Classify against immutable admitted audio and the outstanding owner
        // BEFORE canceling prospective work. Previous Saved is not an audio
        // baseline, and cancellation must not erase the need to replace work.
        if let (Some(a), Some(b), Some(context)) = (old, new, self.eq_current_or_paused_context()) {
            let target_only =
                same_audio_except_target(a, b) && a.target_loudness != b.target_loudness;
            let admitted = self
                .eq_runtime
                .compiler
                .intent_profile
                .as_deref()
                .unwrap_or(a);
            if target_only && same_audio_except_target(admitted, b) {
                let before = crate::metadata::loudness::resolve_gain(
                    admitted,
                    context.captured(),
                    context.header.as_deref(),
                    context.expected_policy,
                );
                let after = crate::metadata::loudness::resolve_gain(
                    b,
                    context.captured(),
                    context.header.as_deref(),
                    context.expected_policy,
                );
                if before.requested_db == after.requested_db
                    && before.selected.is_none()
                    && after.selected.is_none()
                {
                    let needs_initial = self
                        .eq_runtime
                        .compiler
                        .lane_epoch
                        .is_some_and(|epoch| epoch.get() == context.identity.output_epoch)
                        && !self
                            .eq_runtime
                            .compiler
                            .render_records
                            .iter()
                            .flatten()
                            .any(|record| {
                                record
                                    .binding
                                    .as_ref()
                                    .map_or(&record.key, |binding| &binding.key)
                                    .identity
                                    == context.identity
                            });
                    relevant = self.eq_runtime.compiler.preflight.is_some()
                        || self.eq_current_preparation_pending(context)
                        || needs_initial;
                }
            }
        }
        if intent_changed {
            self.eq_restore_unpublished_preflight();
        }
        if intent_changed
            && self.eq_runtime.compiler.startup_attempt.as_ref()
                .is_some_and(|attempt| matches!(attempt.phase, activation::StartupPhase::Submitted(_)))
        {
            // The original startup has transferred its descriptor to output.
            // A live transition needs an accepted predecessor, which this
            // startup cannot supply until its first successful content write.
            self.eq_defer_saved(token, Some(c::LiveDeferralReason::Unqualified));
            return;
        }
        if intent_changed && matches!(decision, SavedLiveDecision::Qualified) {
            self.eq_runtime.compiler.saved_requires_new_start = false;
            self.view.eq.deferred = None;
        }
        let refusal = match decision {
            SavedLiveDecision::Deferred(reason) if intent_changed => Some(reason),
            _ if intent_changed
                && self.view.playback.as_ref().is_some_and(|snapshot| {
                    snapshot.failure.is_some()
                        && self.view.eq.processing_applied.is_some_and(|applied| {
                            let written = applied.content().identity();
                            written.output_epoch == snapshot.generation
                                && written.session == snapshot.source_session
                        })
                }) =>
            {
                // A terminal output can have accepted content before Start failed.
                // Keep that admitted intent for a same-source recovery after join.
                Some(c::LiveDeferralReason::Unqualified)
            }
            _ => None,
        };
        if intent_changed
            && matches!(decision, SavedLiveDecision::Assess)
            && self
                .eq_runtime
                .compiler
                .paused
                .context
                .as_ref()
                .is_some_and(|c| !c.retired.load(Ordering::Acquire))
        {
            match self.eq_begin_live_preflight(token) {
                Ok(()) => self.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume),
                Err(reason) => {
                    self.eq_retire_compiler_token(token);
                    self.view.eq.audio_message = c::EqNotice::apply_rejected(saved.revision,
                        format!("EQ settings saved, but could not prepare the change for Resume ({reason:?})."));
                }
            }
            return;
        }
        let assess_live = intent_changed
            && matches!(decision, SavedLiveDecision::Assess)
            && self.eq_can_preflight_live();
        if intent_changed
            && matches!(decision, SavedLiveDecision::Assess)
            && self.eq_runtime.compiler.lane.is_some()
            && (self
                .eq_runtime
                .compiler
                .startup_attempt
                .as_ref()
                .is_none_or(|attempt| attempt.phase != activation::StartupPhase::Preparing)
                || self
                    .eq_runtime
                    .compiler
                    .render_records
                    .iter()
                    .any(Option::is_some))
            && !assess_live
        {
            self.eq_defer_saved(token, Some(c::LiveDeferralReason::Unqualified));
            return;
        }
        if refusal.is_some()
            || ((self.view.eq.deferred.is_some()
                || self.eq_runtime.compiler.saved_requires_new_start)
                && !assess_live)
        {
            self.eq_defer_saved(token, refusal);
            return;
        }
        if assess_live && relevant {
            if let Err(reason) = self.eq_begin_live_preflight(token) {
                self.eq_retire_compiler_token(token);
                self.view.eq.audio_message = c::EqNotice::apply_rejected(saved.revision,
                    format!("EQ settings saved, but could not prepare the live switch ({reason:?}). Playback continues with the previous processing settings."));
            }
            return;
        }
        if !relevant && self.eq_runtime.compiler.saved_requires_new_start {
            // Neutral relative to the previous Saved profile is not neutral
            // relative to admitted audio. A refused/failed prospective edit
            // still owns this boundary; do not publish it or invalidate B.
            self.eq_defer_saved(token, None);
            return;
        }
        if intent_changed {
            let previous_intent = self.eq_runtime.compiler.intent;
            match self.eq_advance_intent() {
                Ok(intent) => self.eq_rebind_preparing_startup(previous_intent, intent),
                Err(_) => {
                    self.eq_restore_unpublished_preflight();
                    self.view.eq.audio_message = c::EqNotice::apply_rejected(saved.revision,
                        "EQ settings saved, but the processing change was refused. The previous processing settings remain selected.");
                    self.eq_retire_compiler_token(token);
                    return;
                }
            }
        }
        if !relevant {
            self.eq_retire_compiler_token(token);
            return;
        }
        if self.eq_queue_paused_save(token) {
            return;
        }
        if self.eq_runtime.compiler.contexts[0].is_none() {
            // Explicit control-owner retirement: there is no compiler/render
            // task or actual output tuple to acknowledge. A later setup must
            // prepare the then-current saved profile with its actual capture.
            self.view.eq.audio_message = c::EqNotice::waiting_for_playback(saved.revision);
            self.eq_retire_compiler_token(token);
            return;
        }
        self.eq_prepare_segment(token, EqSegmentRole::Current);
    }
    fn eq_prepare_segment(&mut self, token: c::OperationToken, role: EqSegmentRole) {
        let Some(context) = self.eq_runtime.compiler.contexts[role.index()].clone() else {
            self.eq_retire_compiler_token(token);
            return;
        };
        self.eq_prepare_segment_with(token, role, context);
    }
    fn eq_prepare_segment_with(
        &mut self,
        token: c::OperationToken,
        role: EqSegmentRole,
        context: Arc<EqCompileContext>,
    ) {
        let intent = match self.eq_runtime.compiler.intent {
            Some(intent) => intent,
            None => match self.eq_advance_intent() {
                Ok(intent) => intent,
                Err(_) => {
                    self.eq_retire_compiler_token(token);
                    return;
                }
            },
        };
        let profile = self
            .eq_runtime
            .compiler
            .intent_profile
            .as_ref()
            .unwrap()
            .clone();
        self.eq_prepare_segment_intent(token, role, context, intent, profile);
    }
    fn eq_prepare_segment_intent(
        &mut self,
        token: c::OperationToken,
        role: EqSegmentRole,
        context: Arc<EqCompileContext>,
        intent: c::IntentStamp,
        profile: Arc<c::EqProfile>,
    ) {
        if self.eq_candidate_cleanup_matches(context.identity) {
            self.eq_retire_compiler_token(token);
            return;
        }
        let Some(next) = self.eq_runtime.compiler.next_job.checked_add(1) else {
            self.eq_restore_unpublished_preflight();
            self.view.eq.audio_message = c::EqNotice::apply_rejected(intent.document,
                "EQ settings saved, but no compiler job was available. The previous processing settings remain selected.");
            self.eq_retire_compiler_token(token);
            return;
        };
        let mut key = context.key(token, &self.view.eq.saved, &profile, intent.revision);
        key.document_revision = intent.document;
        self.eq_runtime.compiler.next_job = next;
        if role == EqSegmentRole::Current && !self.eq_preflight_matches(&key) {
            self.eq_runtime.compiler.latest = Some(key.clone());
            self.view.eq.coefficients.candidate = None;
            self.eq_clear_gain_candidate();
            self.view.eq.coefficients.unavailable = None;
            self.eq_retire_candidate(c::DspState::Superseded);
        }
        self.eq_hold_compiler_token(token);
        if self.eq_runtime.compiler.lane.is_some()
            && self.eq_runtime.compiler.lane_epoch.map(NonZeroU64::get)
                != Some(key.identity.output_epoch)
        {
            self.eq_publish_compile(key.clone(), c::DspState::Rejected, Some(c::DspReason::Stale),
                    "Saved; the DSP lane/output epoch no longer matches. Active audio remains unchanged.");
            self.eq_retire_compiler_token(token);
            return;
        }
        self.eq_publish_intent();
        self.eq_mark_preflight_job(&key, context.revision, c::CompileJobId::new(next).unwrap());
        let Some(processing_intent) = self.eq_processing_intent_for(intent) else {
            self.eq_retire_compiler_token(token);
            self.view.eq.audio_message = c::EqNotice::apply_rejected(intent.document,
                "EQ settings saved, but the complete processing request is unavailable for this source or output.");
            return;
        };
        self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
            token,
            document: intent.document,
            phase: c::ProcessingOperationPhase::Preparing(c::CompileJobId::new(next).unwrap()),
        });
        let job = Job {
            processing_intent,
            id: c::CompileJobId::new(next).unwrap(),
            role,
            intent,
            key: key.clone(),
            profile,
            context,
            source: None,
        };
        self.eq_refresh_compiler_capacity();
        #[cfg(test)]
        if let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            trace.note(
                "compile_queued",
                token,
                Some(key.document_revision),
                Some(&key),
            );
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(
                "compile_queued",
                token.get(),
                Some(key.document_revision.get()),
                Some(&key),
                std::time::Instant::now(),
            );
        }
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        let retired = self.eq_submit_compiler_job(job);
        for old in retired {
            self.eq_token_dsp_state(old.token, c::DspState::Superseded);
            self.eq_retire_compiler_token(old.token);
        }
        self.eq_publish_compile(
            key,
            c::DspState::Pending,
            None,
            "Saved; preparing coefficients off render. Active audio remains unchanged.",
        );
    }
    pub(super) fn eq_compiler_tick(&mut self) {
        self.eq_runtime.compiler.resources.reap();
        self.eq_candidate_cleanup_begin();
        self.eq_bridge_tick();
        self.eq_compiler_completion_tick();
        self.eq_publication_tick();
        // Result consumption or publication may have returned the last lease
        // after the earlier preflight check. Recheck once in this owner turn;
        // do not depend on a later timer to observe our own completed return.
        self.eq_live_preflight_tick();
        self.eq_reap_compiler_tokens(false);
    }
    fn eq_compiler_completion_tick(&mut self) {
        self.view.eq.compiler_failure = self.eq_runtime.compiler.owner_failure;
        self.eq_source_replies();
        self.eq_render_replies();
        self.eq_live_reservation_tick();
        self.eq_output_tick();
        self.eq_paused_tick();
        self.eq_publish_intent();
        self.eq_retry_initial_refusal();
        self.eq_refresh_compiler_capacity();
        self.eq_source_refresh_tick();
        self.eq_live_preflight_tick();
        if self
            .eq_runtime
            .compiler
            .service
            .as_ref()
            .is_some_and(|s| s.owner.as_ref().is_some_and(JoinHandle::is_finished))
        {
            let mut service = self.eq_runtime.compiler.service.take().unwrap();
            let report = service.close();
            if let Some(failure) = report.outcome.failure() {
                self.eq_runtime
                    .compiler
                    .owner_failure
                    .get_or_insert(failure);
            }
            self.view.eq.compiler_failure = self.eq_runtime.compiler.owner_failure;
            self.eq_runtime.compiler.closed = true;
            for key in report.retired {
                self.eq_general_source_job_ended(key.token);
                self.eq_publish_compile(key.clone(), c::DspState::Interrupted, Some(c::DspReason::CompilerOwnerStopped),
                    "Saved; compiler owner stopped unexpectedly. Active audio remains unchanged; close and restart.");
                self.eq_retire_compiler_token(key.token);
            }
            return;
        }
        let descriptor_capacity = self.eq_descriptor_capacity();
        let current = self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .map(|c| c.identity);
        let has_render_owners = self
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .any(Option::is_some);
        #[cfg(test)]
        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario {
            scenario.pulse();
            if scenario.hold_completion.load(Ordering::Acquire)
                && self.eq_runtime.compiler.startup_attempt.is_some()
                && !self.shared.closing.load(Ordering::Acquire)
                && self.eq_runtime.compiler.contexts[0]
                    .as_ref()
                    .is_some_and(|ctx| !ctx.retired.load(Ordering::Acquire))
                && self
                    .eq_runtime
                    .compiler
                    .service
                    .as_ref()
                    .is_some_and(|service| {
                        let q = service.shared.queue.lock().unwrap();
                        q.pending.is_some() || q.active.is_some() || q.result.is_some()
                    })
            {
                scenario.note(crate::application::startup_probe::COMPLETION_HELD);
                return;
            }
        }
        let Some(completion) = self
            .eq_runtime
            .compiler
            .service
            .as_mut()
            .and_then(|service| service.take(descriptor_capacity, current, has_render_owners))
        else {
            return;
        };
        let key = completion.job.key.clone();
        #[cfg(test)]
        if self.eq_runtime.compiler.timing_qualification.is_none()
            && let Some(s) = &self.eq_runtime.compiler.startup_scenario
        {
            for (kind, at) in [
                ("compile_begin", completion.timing.gate_pass),
                ("compile_end", completion.timing.work_end),
                ("result_published", completion.timing.published),
                ("completion_taken", std::time::Instant::now()),
            ] {
                s.record(
                    kind,
                    key.token.get(),
                    Some(key.document_revision.get()),
                    Some(&key),
                    at,
                );
            }
        }
        #[cfg(test)]
        if let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            trace.note_at(
                "worker_gate_call_enter",
                key.token,
                Some(key.document_revision),
                Some(&key),
                completion.timing.gate_enter,
            );
            trace.note_at(
                "worker_gate_pass",
                key.token,
                Some(key.document_revision),
                Some(&key),
                completion.timing.gate_pass,
            );
            trace.note_at(
                "result_published",
                key.token,
                Some(key.document_revision),
                Some(&key),
                completion.timing.published,
            );
            trace.note_at(
                "compile_begin",
                key.token,
                Some(key.document_revision),
                Some(&key),
                completion.timing.gate_pass,
            );
            trace.note_at(
                "compile_end",
                key.token,
                Some(key.document_revision),
                Some(&key),
                completion.timing.work_end,
            );
            trace.note(
                "completion_taken",
                key.token,
                Some(key.document_revision),
                Some(&key),
            );
        }
        if completion.job.canceled(&self.eq_runtime.compiler.service.as_ref().unwrap().shared)
            // A flat/fast numerical compile may finish successfully without
            // invoking its cancellation callback. Source retirement's actual
            // owner fence still makes that completion obsolete.
            || !self
                .eq_runtime
                .compiler
                .contexts
                .iter()
                .flatten()
                .any(|ctx| {
                    ctx.identity == key.identity && ctx.revision == completion.job.context.revision
                })
                && !self.eq_is_paused_context(&completion.job.context)
        {
            let had_descriptor = completion.result.is_ok();
            let preserve = self.eq_preflight_retains_obsolete(
                &key,
                completion.job.context.revision,
                completion.job.id,
            );
            let preflight = self.eq_preflight_matches(&key) && !preserve;
            drop(completion);
            self.eq_general_source_job_canceled(key.token);
            if had_descriptor {
                self.eq_runtime
                    .compiler
                    .service
                    .as_mut()
                    .unwrap()
                    .release(&key);
            }
            if preflight {
                self.eq_restore_unpublished_preflight();
                self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
            }
            self.eq_token_dsp_state(
                key.token,
                if preserve {
                    c::DspState::Pending
                } else {
                    c::DspState::Superseded
                },
            );
            self.eq_retire_compiler_token(key.token);
            return;
        }
        match completion.result {
            Ok(CompileOutput::General(numerical)) => {
                self.eq_general_complete(completion.job, *numerical)
            }
            Ok(CompileOutput::GeneralSource(prepared)) => {
                self.eq_general_source_complete(completion.job, *prepared)
            }
            Ok(CompileOutput::Source(packet)) => {
                self.eq_source_completed(key, packet, &completion.job.context);
            }
            Ok(CompileOutput::Profile(profile)) => {
                let (compiled, selection) = *profile;
                let facts = match EqGainFacts::from_prepared(
                    selection.clone(),
                    compiled.gain(),
                    &key.source,
                    completion.job.context.header.as_deref(),
                    completion.job.context.expected_policy,
                ) {
                    Ok(facts) => facts,
                    Err(error) => {
                        drop(completion.job);
                        self.eq_runtime
                            .compiler
                            .service
                            .as_mut()
                            .unwrap()
                            .release(&key);
                        self.eq_publish_compile(key.clone(), c::DspState::Rejected, Some(c::DspReason::Stale),
                            &format!("Saved; resolved gain facts refused: {error:?}. Active audio remains unchanged."));
                        if self.eq_preflight_matches(&key) {
                            self.eq_restore_unpublished_preflight();
                        }
                        self.eq_retire_compiler_token(key.token);
                        return;
                    }
                };
                if self.eq_preflight_matches(&key)
                    && self.eq_compiled_class_refusal(&key, &compiled).is_some()
                {
                    drop(compiled);
                    drop(completion.job);
                    self.eq_runtime
                        .compiler
                        .service
                        .as_mut()
                        .unwrap()
                        .release(&key);
                    self.eq_restore_unpublished_preflight();
                    self.view.eq.dsp = None;
                    self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                    return;
                }
                let response = compiled.response_identity();
                let geometry = EqCoefficientGeometry::from_compiled(
                    &compiled,
                    self.eq_runtime.compiler.geometry.as_ref(),
                );
                let coefficients = EqCoefficientSnapshot::candidate(
                    key.clone(),
                    completion.job.profile.clone(),
                    geometry.clone(),
                );
                // Only exact, still-owned submitted descriptors can be possible
                // predecessors at the physical seam. Never use saved/latest UI
                // labels, a retired Applied snapshot or a different A/B source.
                // At most two exist before reserving the third candidate.
                let mut predecessors: [Option<Arc<render::PreparationView>>; 2] =
                    Default::default();
                for (slot, record) in predecessors.iter_mut().zip(
                    self.eq_runtime
                        .compiler
                        .render_records
                        .iter()
                        .flatten()
                        .filter(|r| {
                            r.binding
                                .as_ref()
                                .map_or(&r.key, |binding| &binding.key)
                                .identity
                                == key.identity
                        }),
                ) {
                    *slot = Some(record.preparation.clone());
                }
                let running = predecessors
                    .iter()
                    .flatten()
                    .map(|view| view.key().clone())
                    .collect::<Vec<_>>();
                let readiness = c::SuccessorDspReadiness {
                    source: key.source.clone(),
                    identity: key.identity,
                    metadata_revision: key.metadata_revision,
                    header_policy: key.header_policy,
                    // The initial bank has no predecessor. Candidate/latest
                    // readiness for B remains R's separate closed-gate stage.
                    running: c::BoundedVec::new(if running.is_empty() {
                        vec![key.clone()]
                    } else {
                        running
                    })
                    .unwrap(),
                    latest_desired_revision: key.dsp_revision,
                    target: completion.job.profile.target_loudness,
                    eq_channels: compiled.eq_channels(),
                    compatibility_revision: NonZeroU64::new(key.dsp_revision.get()).unwrap(),
                };
                let mut prepared = match render::Prepared::new(key.clone(), compiled, readiness)
                    .and_then(|mut prepared| {
                        for previous in predecessors.iter().flatten() {
                            prepared.prepare_transition_from_view(previous)?;
                        }
                        Ok(prepared)
                    }) {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        drop(completion.job);
                        self.eq_runtime
                            .compiler
                            .service
                            .as_mut()
                            .unwrap()
                            .release(&key);
                        self.eq_publish_compile(
                            key.clone(),
                            c::DspState::Rejected,
                            Some(c::DspReason::Stale),
                            &format!("Saved; render descriptor preparation refused: {error:?}"),
                        );
                        if self.eq_preflight_matches(&key) {
                            self.eq_restore_unpublished_preflight();
                        }
                        self.eq_retire_compiler_token(key.token);
                        return;
                    }
                };
                if self.eq_preflight_matches(&key) {
                    let refusal = predecessors
                        .iter()
                        .flatten()
                        .find_map(|previous| prepared.live_transition_refusal_from_view(previous))
                        .or_else(|| {
                            self.eq_candidate_class_refusal(
                                &key,
                                &completion.job.profile,
                                &mut prepared,
                            )
                        });
                    if refusal.is_some_and(|reason| reason != c::DspReason::Busy) {
                        drop(prepared);
                        drop(completion.job);
                        self.eq_runtime
                            .compiler
                            .service
                            .as_mut()
                            .unwrap()
                            .release(&key);
                        self.eq_restore_unpublished_preflight();
                        self.view.eq.dsp = None;
                        self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                        return;
                    }
                    // Intent remains provisional until R grants and I commits.
                }
                #[cfg(test)]
                if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
                    let shape =
                        predecessors
                            .iter()
                            .flatten()
                            .next()
                            .map_or("Initial", |v| {
                                match prepared.ordinary_scalar_inputs_from_view(v) {
                                    Ok(render::OrdinaryScalarPlanInputs::Gain { .. }) => "Gain",
                                    Ok(render::OrdinaryScalarPlanInputs::TwoBank { .. }) => {
                                        "TwoBank"
                                    }
                                    Err(_) => "Unqualified",
                                }
                            });
                    s.compiled(&key, completion.stats, &prepared.preparation_view(), shape);
                }
                let gains = self.view.eq.gains.set_candidate(key.clone(), facts);
                self.eq_runtime.compiler.ready = Some(RetainedCandidate {
                    processing_intent: completion.job.processing_intent,
                    key: key.clone(),
                    profile: completion.job.profile,
                    prepared,
                    response,
                    selection,
                    stats: completion.stats,
                    coefficients: coefficients.clone(),
                    gains,
                });
                self.eq_runtime.compiler.geometry = Some(geometry);
                self.view.eq.coefficients.candidate = Some(coefficients);
                self.view.eq.coefficients.unavailable = None;
                if self.eq_is_paused_context(&completion.job.context) {
                    self.eq_publish_compile(key, c::DspState::Ready, None,
                        "Saved; coefficients are ready for the retained paused tuple. Resume requires fresh actual Ready facts; no priming or audio was submitted.");
                } else {
                    self.eq_publish_compile(key, c::DspState::Prepared, Some(c::DspReason::PrimingUnqualified),
                        "Static coefficient candidate prepared; transition, readiness and resource admission remain HOLD. Not applied.");
                }
                // Token and certificate result ownership remain held here,
                // including after the UI consumes its durable Saved receipt.
            }
            Err(error) => {
                drop(completion.job);
                if error == p::DspError::Canceled {
                    self.eq_general_source_job_canceled(key.token);
                } else {
                    self.eq_general_source_job_ended(key.token);
                }
                self.view.eq.coefficients.candidate = None;
                self.eq_clear_gain_candidate();
                self.view.eq.coefficients.unavailable = Some(Arc::new(EqCoefficientFailure {
                    key: key.clone(),
                    error,
                }));
                self.eq_publish_compile(
                    key.clone(),
                    if error == p::DspError::Canceled {
                        c::DspState::Superseded
                    } else {
                        c::DspState::Rejected
                    },
                    Some(if error == p::DspError::Canceled {
                        c::DspReason::Stale
                    } else {
                        c::DspReason::UnsafeCombination
                    }),
                    &format!(
                        "Saved; DSP preparation refused: {error:?}. Active audio remains unchanged."
                    ),
                );
                if self.eq_preflight_matches(&key) {
                    self.eq_restore_unpublished_preflight();
                    if error == p::DspError::Canceled {
                        self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                    } else if self.view.eq.processing_operation.is_some_and(|o| o.token == key.token) {
                        // The keyed rejection already reports the preparation
                        // fault. Remove its pending projection without
                        // replacing the fault with a live admission refusal.
                        self.view.eq.processing_operation = None;
                    }
                }
                self.eq_retire_compiler_token(key.token);
            }
        }
    }
    /// Exact R publication path, dormant until an admitted producer can construct
    /// QualifiedLiveAdmission. There is no test/setting/environment bypass.
    #[allow(dead_code)]
    fn eq_submit_prepared(
        &mut self,
        _admission: QualifiedLiveAdmission,
    ) -> Result<(), c::DspReason> {
        self.eq_submit_prepared_inner()
    }
    fn eq_submit_startup_prepared(
        &mut self,
        _admission: QualifiedStartupAdmission,
    ) -> Result<(), c::DspReason> {
        if self.eq_runtime.compiler.preflight.is_some()
            || self.eq_runtime.compiler.live_pending.is_some()
            || self
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .any(Option::is_some)
            || self
                .eq_runtime
                .compiler
                .ready
                .as_ref()
                .is_none_or(|c| !self.eq_startup_receipt_matches(&c.key))
        {
            return Err(c::DspReason::Stale);
        }
        let token = self.eq_runtime.compiler.ready.as_ref().unwrap().key.token;
        self.eq_submit_prepared_inner()?;
        if let Some(attempt) = self.eq_runtime.compiler.startup_attempt.as_mut() {
            attempt.phase = activation::StartupPhase::Submitted(token);
        }
        #[cfg(test)]
        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario {
            scenario.note(crate::application::startup_probe::SUBMITTED);
        }
        Ok(())
    }
    fn eq_submit_prepared_inner(&mut self) -> Result<(), c::DspReason> {
        if !self.eq_publish_intent() {
            return Err(c::DspReason::Busy);
        }
        let index = self
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .position(Option::is_none)
            .ok_or(c::DspReason::Busy)?;
        if self.eq_runtime.compiler.lane.is_none() {
            return Err(c::DspReason::Busy);
        }
        if !self.eq_descriptor_capacity() {
            return Err(c::DspReason::Busy);
        }
        let prospective = self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|c| self.eq_preflight_matches(&c.key));
        let live_ticket = if prospective {
            match self.eq_request_live_reservation() {
                Ok(ticket) => Some(ticket),
                Err(c::DspReason::Busy) => return Err(c::DspReason::Busy),
                Err(reason) => {
                    let key = self.eq_runtime.compiler.ready.as_ref().unwrap().key.clone();
                    self.eq_restore_unpublished_preflight();
                    self.eq_retire_candidate(c::DspState::Saved);
                    self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                    return Err(reason);
                }
            }
        } else {
            None
        };
        let Some(candidate) = self.eq_runtime.compiler.ready.take() else {
            return Err(c::DspReason::Busy);
        };
        #[allow(unused_mut)]
        let RetainedCandidate {
            processing_intent,
            key,
            profile,
            mut prepared,
            response,
            selection,
            stats,
            coefficients,
            gains,
        } = candidate;
        #[cfg(test)]
        {
            let queue = self.shared.commands.try_lock().ok();
            let mailbox = queue.as_ref().and_then(|_| self.shared.eq.try_lock().ok());
            let version = self.shared.eq_probe_epoch.load(Ordering::Acquire);
            let no_pending_ui = queue.as_ref().is_some_and(|q| q.is_empty())
                && mailbox.as_ref().is_some_and(|m| {
                    !m.uncertain
                        && m.latest_token == key.token.get()
                        && m.slots
                            .iter()
                            .flatten()
                            .all(|s| s.operation.is_none() && !s.retry_readback)
                })
                && !self.shared.closing.load(Ordering::Acquire);
            let runtime = &self.eq_runtime.compiler;
            let own_lease_only = runtime.service.as_ref().is_some_and(|service| {
                let q = service.shared.queue.lock().unwrap();
                q.leased.as_ref() == Some(&key)
                    && q.active.is_none()
                    && q.pending.is_none()
                    && q.result.is_none()
            });
            let no_other_work = no_pending_ui
                && own_lease_only
                && runtime.contexts[1].is_none()
                && runtime.source.probe_idle()
                && !runtime.output.has_pending()
                && (runtime.latest.as_ref() == Some(&key) || self.eq_preflight_matches(&key))
                && runtime.render_records.iter().flatten().count() == 1;
            prepared.proposed_normal_control(render::select_probe::ControlProof::capture(
                self.shared.eq_probe_epoch.clone(),
                version,
                &key,
                no_other_work,
            ));
        }
        let preparation = prepared.preparation_view();
        let live_binding = live_ticket
            .as_ref()
            .and_then(|_| prepared.live_source_binding());
        #[cfg(test)]
        self.eq_timing_publication_begin(&key);
        match self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .unwrap()
            .submit(prepared)
        {
            Ok(()) => {
                #[cfg(test)]
                self.eq_timing_submitted(&key);
                self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                    token: key.token,
                    document: key.document_revision,
                    phase: c::ProcessingOperationPhase::AwaitingWrite,
                });
                self.eq_runtime.compiler.render_records[index] = Some(RenderRecord {
                    processing_intent,
                    key: key.clone(),
                    binding: live_binding.map(|serial| SourceBinding {
                        key: key.clone(),
                        serial,
                    }),
                    profile,
                    coefficients,
                    gains: Some(gains),
                    preparation,
                });
                let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(slot) = mailbox
                    .slots
                    .iter_mut()
                    .flatten()
                    .find(|s| s.status.token == key.token)
                {
                    slot.pipeline_owner = PipelineOwner::Render;
                }
                drop(mailbox);
                self.eq_refresh_compiler_capacity();
                self.eq_runtime
                    .compiler
                    .service
                    .as_mut()
                    .unwrap()
                    .release(&key);
                Ok(())
            }
            Err(prepared) => {
                self.eq_runtime.compiler.ready = Some(RetainedCandidate {
                    processing_intent,
                    key,
                    profile,
                    prepared,
                    response,
                    selection,
                    stats,
                    coefficients,
                    gains,
                });
                if let Some(ticket) = live_ticket {
                    let key = self.eq_runtime.compiler.ready.as_ref().unwrap().key.clone();
                    ticket.invalidate();
                    self.eq_restore_unpublished_preflight();
                    self.eq_retire_candidate(c::DspState::Saved);
                    self.eq_live_original_return(&key);
                    self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                }
                Err(c::DspReason::Busy)
            }
        }
    }
    fn eq_render_replies(&mut self) {
        self.eq_source_replies(); // effective B aliases precede compact DSP receipts
        self.eq_pop_render_replies();
    }
    #[cfg(test)]
    fn eq_render_replies_after_poll(&mut self, publish: impl FnOnce()) {
        self.eq_source_replies();
        publish(); // deterministic scheduling seam; source/lease owners stay local
        self.eq_pop_render_replies();
    }
    fn eq_pop_render_replies(&mut self) {
        self.eq_processing_replies();
        for _ in 0..4 {
            let Some(reply) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_reply)
            else {
                break;
            };
            self.eq_render_reply(reply);
        }
    }
    fn eq_render_reply(&mut self, reply: render::Reply) {
        // R publishes the binding before dependent DSP events. Popping DSP is
        // the acquire point: the initial source poll may predate both pushes.
        self.eq_source_replies();
        self.eq_processing_replies();
        let receipt = reply.receipt;
        // Returned ownership is authenticated by the immutable full anchor and
        // the very same preparation view. A compact status may still name A
        // after this owner has been rebound to B; that cannot strand its Box.
        let returned_index = reply.retired.as_ref().and_then(|returned| {
            let view = returned.preparation_view();
            self.eq_runtime
                .compiler
                .render_records
                .iter()
                .position(|record| {
                    record.as_ref().is_some_and(|record| {
                        record.key == returned.key && Arc::ptr_eq(&record.preparation, &view)
                    })
                })
        });
        let status_allowed = reply.retired.as_ref().is_none_or(|returned| {
            returned_index.is_some()
                && c::DescriptorOwner::from_key(&returned.key) == receipt.owner()
        });
        let index = self
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .position(|r| {
                r.as_ref().is_some_and(|r| {
                    status_allowed
                        && c::DescriptorOwner::from_key(&r.key) == receipt.owner()
                        && r.binding.as_ref().map_or(&r.key, |b| &b.key).identity
                            == receipt.identity
                })
            });
        let Some(index) = index else {
            self.eq_finish_render_return(reply.retired, returned_index);
            return;
        };
        let record = self.eq_runtime.compiler.render_records[index]
            .as_ref()
            .unwrap();
        let key = record
            .binding
            .as_ref()
            .map_or(&record.key, |b| &b.key)
            .clone();
        let constructed = self
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .flatten()
            .any(|context| context.identity == key.identity && context.conversion.is_some());
        if receipt.state == c::DspState::Applied && constructed {
            // R's transaction mode lane above owns this route's Applied truth.
            // Legacy descriptor acceptance may be an early mixed transition.
            self.eq_finish_render_return(reply.retired, returned_index);
            return;
        }
        if receipt.state == c::DspState::Applied {
            if let Some(span) = receipt.span.filter(|span| span.matches(&key)) {
                let newer = self.view.eq.applied.as_ref().is_none_or(|old| {
                    span.output_epoch > old.accepted_span.output_epoch
                        || (span.output_epoch == old.accepted_span.output_epoch
                            && span.span.end().unwrap()
                                > old.accepted_span.span.end().unwrap_or(u64::MAX))
                });
                if newer {
                    #[cfg(test)]
                    if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
                        s.applied(&key, span);
                    }
                    if let Some(gains) = record
                        .gains
                        .as_ref()
                        .filter(|snapshot| snapshot.key() == &key)
                    {
                        let accepted = if self
                            .view
                            .eq
                            .gains
                            .candidate()
                            .is_some_and(|candidate| candidate.key() == &key)
                        {
                            self.view.eq.gains.accept_candidate(&key, span)
                        } else {
                            self.view.eq.gains.rebind_applied(
                                key.clone(),
                                gains.facts().clone(),
                                span,
                            )
                        };
                        if accepted.is_err()
                            && let Some(old) = self
                                .view
                                .eq
                                .gains
                                .applied()
                                .map(|snapshot| snapshot.key().clone())
                        {
                            self.view.eq.gains.clear_applied(&old);
                        }
                    } else if let Some(old) = self
                        .view
                        .eq
                        .gains
                        .applied()
                        .map(|snapshot| snapshot.key().clone())
                    {
                        // New audio is proved, but its source-specific gain facts
                        // are unavailable. Do not display A facts as B's gain.
                        self.view.eq.gains.clear_applied(&old);
                    }
                    self.view.eq.applied = Some(Arc::new(c::AppliedProfileSnapshot {
                        profile: record.profile.as_ref().clone(),
                        key: key.clone(),
                        accepted_span: span,
                    }));
                    self.view.eq.coefficients.applied = Some(record.coefficients.accepted(span));
                    self.eq_deferred_applied(&key);
                    self.eq_startup_applied(&key);
                }
                self.eq_publish_compile(
                    key.clone(),
                    receipt.state,
                    receipt.reason,
                    "DSP frames accepted by native writer; queued audio may not yet be consumed.",
                );
                if self.eq_status_is_current(&key) {
                    self.view.eq.dsp = Some(Arc::new(c::DspReply {
                        key: key.clone(),
                        state: receipt.state,
                        accepted_span: Some(span),
                        reason: receipt.reason,
                    }));
                }
            }
        } else if !self.eq_preflight_matches(&key)
            && !self
                .eq_runtime
                .compiler
                .live_pending
                .as_ref()
                .is_some_and(|p| p.key == key && p.deferred)
        {
            if matches!(
                receipt.state,
                c::DspState::Rejected | c::DspState::Superseded | c::DspState::Interrupted
            ) {
                self.view.eq.coefficients.clear_candidate(&key);
                self.view.eq.gains.clear_candidate(&key);
            }
            self.eq_publish_compile(key.clone(), receipt.state, receipt.reason,
                "DSP owner status received; Saved and accepted Applied remain separately identified.");
        }
        self.eq_finish_render_return(reply.retired, returned_index);
    }
    fn eq_finish_render_return(
        &mut self,
        returned: Option<Box<render::Prepared>>,
        index: Option<usize>,
    ) {
        drop(returned); // Actual returned Box is destroyed before slot release.
        if let Some(index) = index {
            let record = self.eq_runtime.compiler.render_records[index]
                .take()
                .unwrap();
            let effective = record
                .binding
                .as_ref()
                .map_or(&record.key, |binding| &binding.key);
            self.view.eq.coefficients.clear_candidate(effective);
            self.view.eq.gains.clear_candidate(effective);
            self.view.eq.coefficients.clear_candidate(&record.key);
            self.view.eq.gains.clear_candidate(&record.key);
            #[cfg(test)]
            if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
                s.record(
                    "original_return",
                    effective.token.get(),
                    Some(effective.document_revision.get()),
                    Some(effective),
                    std::time::Instant::now(),
                );
            }
            let token = record.key.token;
            self.eq_live_original_return(&record.key);
            drop(record); // Retained numerical/preparation references retire too.
            let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = mailbox
                .slots
                .iter()
                .position(|s| s.as_ref().is_some_and(|s| s.status.token == token))
            {
                let slot = mailbox.slots[i].as_mut().unwrap();
                if slot.pipeline_owner == PipelineOwner::Render {
                    let desire = self.eq_preflight_owns_token(token);
                    slot.pipeline_owner = if desire {
                        PipelineOwner::Compiler
                    } else {
                        PipelineOwner::None
                    };
                    slot.status.owners_pending = desire;
                    if !desire && slot.ui_observed && slot.status.phase.terminal() {
                        mailbox.slots[i].take();
                    }
                }
            }
            drop(mailbox);
            self.eq_refresh_compiler_capacity();
        }
    }
    pub(super) fn eq_close_compiler(&mut self) {
        self.eq_bridge_cancel_all();
        self.eq_restore_unpublished_preflight();
        self.eq_runtime.compiler.closed = true;
        self.eq_runtime.compiler.initial_refusal = None;
        self.eq_discard_paused();
        for context in self.eq_runtime.compiler.contexts.iter().flatten() {
            context.retired.store(true, Ordering::Release);
        }
        self.eq_retire_candidate(c::DspState::Interrupted);
        self.eq_general_retire_candidate(c::DspState::Interrupted);
        self.eq_retire_source_candidate(c::DspState::Interrupted);
        if let Some(mut service) = self.eq_runtime.compiler.service.take() {
            let report = service.close(); // Original worker joined before release.
            if let Some(failure) = report.outcome.failure() {
                self.eq_runtime
                    .compiler
                    .owner_failure
                    .get_or_insert(failure);
            }
            for key in report.retired {
                self.eq_general_source_job_ended(key.token);
                self.eq_token_dsp_state(key.token, c::DspState::Interrupted);
                self.eq_retire_compiler_token(key.token);
            }
        }
        self.eq_runtime.compiler.contexts = Default::default();
        self.eq_runtime.compiler.paused.context = None;
        self.eq_runtime.compiler.geometry = None;
        self.eq_runtime.compiler.intent_profile = None;
        // Candidate retirement may have observed a busy compiler mailbox.
        // After the original worker joins, resolve any deferred token release.
        self.eq_reap_compiler_tokens(true);
        self.view.eq.compiler_failure = self.eq_runtime.compiler.owner_failure;
        #[cfg(test)]
        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario {
            let runtime = &self.eq_runtime.compiler;
            scenario.compiler_clean.store(
                runtime.contexts.iter().all(Option::is_none)
                    && runtime.render_records.iter().all(Option::is_none)
                    && runtime.lane.is_none()
                    && runtime.service.is_none(),
                Ordering::Release,
            );
            scenario.note(crate::application::startup_probe::COMPILER_CLOSED);
        }
    }
    pub(super) fn eq_report_compiler_shutdown_failure(&mut self) {
        let runtime = &mut self.eq_runtime.compiler;
        if !runtime.shutdown_failure_reported
            && let Some(failure) = runtime.owner_failure
        {
            runtime.shutdown_failure_reported = true;
            self.fail_shutdown("EQ compiler owner", failure.message());
        }
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/eq_compiler_coordinator.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "rate_controls.rs"]
mod rate_controls;

#[cfg(test)]
#[path = "../../../dev/tests/application_eq_compiler_wake.rs"]
mod wake_tests;

#[cfg(test)]
impl Owner {
    #[cfg(feature = "original-startup-eq-diagnostics")]
    pub(crate) fn eq_composition_capture(&mut self) {
        self.eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
            .unwrap()
            .unwrap()
            .capture(self.playback.as_ref().unwrap())
            .unwrap();
    }
    pub(crate) fn eq_composition_compiler_gate(
        &self,
    ) -> Arc<crate::playback::device::DeviceTestGate> {
        self.eq_runtime
            .compiler
            .service
            .as_ref()
            .unwrap()
            .shared
            .gate
            .clone()
    }
    #[cfg(feature = "original-startup-eq-diagnostics")]
    pub(crate) fn eq_composition_tick(&mut self) {
        self.metadata_save_tick();
        self.eq_tick();
        self.eq_publish_available(Some(QualifiedLiveAdmission(())));
    }
}

#[cfg(all(test, windows))]
#[path = "../../../dev/tests/eq_application_startup_20261023.rs"]
mod startup_composition_20261023;

#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
#[path = "../../../dev/diagnostics/eq_gate_a_20261024.rs"]
pub(crate) mod gate_a;

#[cfg(test)]
mod compiler_setup_controls {
    use super::*;
    #[test]
    fn six_bank_charged_setup_constructs_and_joins_its_original_worker() {
        assert_eq!(
            p::DspCompiler::cache_bytes_for_retained_banks(6).unwrap(),
            GENERAL_COMPILER_SETUP_BYTES
        );
        let mut service = Service::new(EQ_COMPILER_WORK_BYTES, std::sync::Weak::new()).unwrap();
        assert!(service.owner.is_some());
        let report = service.close();
        assert!(report.outcome.failure().is_none());
        assert!(report.retired.is_empty());
        assert!(service.owner.is_none());
    }
}

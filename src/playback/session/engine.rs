//! One app-lifetime serial provider, serving idle imports and active playback.
//! No native object crosses its owner thread; shutdown joins that actual thread.
use super::*;
use crate::{import_source::IdentifiedSource, metadata::technical::Facts};
use std::{cell::RefCell, rc::Rc};

pub struct Input {
    pub track: u64,
    pub observation: IdentifiedSource,
    pub facts: Facts,
    pub request: Request,
}
/// Queue acceptance owns a retirement port even when notification fails.
/// An accepted task must never be resubmitted to repair its wake notification.
pub struct StartReceipt {
    pub port: serial::Port,
    pub notification_error: Option<t::Error>,
}
struct Job<O: OutputFactory> {
    input: Input,
    task: serial::Task<O>,
}
pub enum Admission<'a> {
    Register(Box<crate::worker::playback_authority::BoundaryRegistrationWork>),
    Source(&'a Input),
    Consumed(pcm::Identity),
    Discarded(pcm::Identity),
    Finished(provider::Stamp),
    SourceFailed(provider::Stamp),
}
/// Roll back only preactivation SQL admission. After binding, the original Task
/// finalizer clears its captured source stamp following actual output join.
struct AdmissionRollback<H:for<'a> FnMut(Admission<'a>)->Result<()>>{
    admit:Rc<RefCell<H>>,stamp:provider::Stamp,cancel:Cancellation,armed:bool,
}
impl<H:for<'a> FnMut(Admission<'a>)->Result<()>> AdmissionRollback<H>{
    fn new(admit:Rc<RefCell<H>>,binding:&serial::TaskBinding,stamp:provider::Stamp)->Self{Self{admit,stamp,cancel:binding.admission_cancel(),armed:true}}
    fn bound(&mut self){self.armed=false;}
}
impl<H:for<'a> FnMut(Admission<'a>)->Result<()>> Drop for AdmissionRollback<H>{fn drop(&mut self){if self.armed{
    let result=catch_unwind(AssertUnwindSafe(||(self.admit.borrow_mut())(Admission::SourceFailed(self.stamp))));
    if !matches!(result,Ok(Ok(()))){self.cancel.0.attachments.lock().unwrap_or_else(|e|e.into_inner()).cleanup_failed=true;}
}}}
struct Active<A: provider::Authority, H:for<'a> FnMut(Admission<'a>)->Result<()>, O> {
    sources: [Option<source::SourceOwner<A>>; 2],
    current: usize,
    binding:serial::TaskBinding,
    attachments:[Option<serial::SourceAttachment>;2],
    admissions:[Option<AdmissionRollback<H>>;2],
    failed_cleanup:Option<Fault>,
    provider: source::Owner<A>,
    admit: Rc<RefCell<H>>,
    server: Rc<RefCell<probe::Server>>,
    source_retired: serial::SourceRetiredSink,
    output: std::marker::PhantomData<O>,
}
impl<A:provider::Authority,H:for<'a> FnMut(Admission<'a>)->Result<()>,O> Active<A,H,O>{
    fn disposition_failed(&mut self,error:Fault)->t::SourceFault{
        self.binding.admission_failed();
        if self.failed_cleanup.is_none(){self.failed_cleanup=Some(error);}
        t::SourceFault::Internal
    }
    fn retire_admitted_attachment(&mut self,identity:pcm::Identity)->std::result::Result<(),t::SourceFault>{
        if let Some(index) = self
            .attachments
            .iter()
            .position(|a| a.as_ref().is_some_and(|a| a.matches_identity(identity)))
            && let Err(error) = self.attachments[index].take().unwrap().retire()
        {
            return Err(self.disposition_failed(error));
        }
        Ok(())
    }
}
impl<
    A: provider::Authority + 'static,
    H: for<'a> FnMut(Admission<'a>) -> Result<()> + 'static,
    O: OutputFactory,
> t::worker::Provider for Active<A, H, O>
{
    fn discarded(&mut self, identity: pcm::Identity) -> std::result::Result<(), t::SourceFault> {
        let slot = self
            .sources
            .iter_mut()
            .find(|s| s.as_ref().is_some_and(|s| s.identity() == Some(identity)))
            .ok_or(t::SourceFault::Internal)?;
        slot.as_mut()
            .unwrap()
            .release_binding()
            .map_err(|_| t::SourceFault::Internal)?;
        *slot = None;
        // The source Entry is gone, but its full admission stamp remains
        // owned until the fallible handler confirms private/SQL removal.
        let admitted=(self.admit.borrow_mut())(Admission::Discarded(identity));
        if let Err(error)=admitted{return Err(self.disposition_failed(error));}
        self.retire_admitted_attachment(identity)?;
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::continuation::disposed(identity,false);
        if let Some(index) = self.sources.iter().position(Option::is_some) {
            self.current = index;
        }
        // No Consumed or promotion lifecycle event is manufactured for B.
        Ok(())
    }
    fn consumed(&mut self, identity: pcm::Identity) -> std::result::Result<(), t::SourceFault> {
        let slot = self
            .sources
            .iter_mut()
            .find(|s| s.as_ref().is_some_and(|s| s.identity() == Some(identity)))
            .ok_or(t::SourceFault::Internal)?;
        slot.as_mut()
            .unwrap()
            .release_binding()
            .map_err(|_| t::SourceFault::Internal)?;
        *slot = None;
        // The source Entry is gone, but its full admission stamp remains
        // owned until the fallible handler confirms private/SQL removal.
        let admitted=(self.admit.borrow_mut())(Admission::Consumed(identity));
        if let Err(error)=admitted{return Err(self.disposition_failed(error));}
        self.retire_admitted_attachment(identity)?;
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::continuation::disposed(identity,true);
        self.source_retired.publish(identity)
    }
    fn validate(
        &mut self,
        segment: &t::worker::Segment,
    ) -> std::result::Result<(), t::SourceFault> {
        self.sources[self.current]
            .as_mut()
            .unwrap()
            .validate(segment)
    }
    fn pin(
        &mut self,
        segment: &t::worker::Segment,
    ) -> std::result::Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.sources[self.current].as_mut().unwrap().pin(segment)
    }
    fn open(
        &mut self,
        segment: &t::worker::Segment,
        cancel: t::Cancellation,
    ) -> std::result::Result<Box<dyn t::worker::Source>, t::SourceFault> {
        self.sources[self.current]
            .as_mut()
            .unwrap()
            .open(segment, cancel)
    }
}
impl<
    A: provider::Authority + 'static,
    H: for<'a> FnMut(Admission<'a>) -> Result<()> + 'static,
    O: OutputFactory,
> DecodeOwner for Active<A, H, O>
{
    fn register_boundary(
        &mut self,
        work: Box<crate::worker::playback_authority::BoundaryRegistrationWork>,
    ) {
        // The hook owns the original sender even if registration is refused.
        let _ = (self.admit.borrow_mut())(Admission::Register(work));
    }
    fn dsp_facts(&self) -> Option<Arc<source::DspFacts>> {
        self.sources[self.current]
            .as_ref()
            .and_then(DecodeOwner::dsp_facts)
    }
    fn successor(
        &mut self,
        input: Input,
        previous: &policy::Decision,
        cancel: decoder_core::Cancellation,
    ) -> Result<t::worker::Segment> {
        if cancel.is_requested() {
            return Err(t::Error::Canceled.into());
        }
        let index = self
            .sources
            .iter()
            .position(Option::is_none)
            .ok_or(t::Error::HandoffCapacity)?;
        let reservation=self.binding.reserve_source(input.request.stamp)?;
        let mut admission=AdmissionRollback::new(self.admit.clone(),&self.binding,input.request.stamp);
        (self.admit.borrow_mut())(Admission::Source(&input))?;
        // SQL admission is an external owner turn. Its error wins above; an
        // observed cancellation after success must not open an obsolete path.
        if cancel.is_requested() {
            return Err(t::Error::Canceled.into());
        }
        let attachment=reservation.admitted()?;
        let mut source=self.provider.source(input.observation,input.facts);
        let prepared=(||{
            #[cfg(feature="native-owner-hooks")]
            crate::decoder_provider::ffmpeg::native_final::publication::before_successor_inspection();
            let spec=source.inspect(cancel.clone())?;
            if cancel.is_requested() {
                return Err(t::Error::Canceled.into());
            }
            let decision=O::successor_plan(previous,policy::Source{rate:spec.rate,layout:spec.layout,native:spec.native},&cancel)?;
            // Planning may enter a native query. Retire its successful result
            // before registration when cancellation arrived during that call.
            if cancel.is_requested() {
                return Err(t::Error::Canceled.into());
            }
            let segment=source.activate(decision,input.request.stamp)?;attachment.bind(&segment)?;admission.bound();
            #[cfg(feature="native-owner-hooks")]
            crate::decoder_provider::ffmpeg::native_final::publication::registered(&self.provider,&segment)?;
            #[cfg(feature="native-owner-hooks")]
            crate::decoder_provider::ffmpeg::native_final::continuation::registered(&segment)?;
            Ok::<_,Fault>(segment)
        })();
        match prepared{
            Ok(segment)=>{self.sources[index]=Some(source);self.attachments[index]=Some(attachment);self.admissions[index]=Some(admission);self.current=index;Ok(segment)},
            Err(primary)=>{
                if let Err(cleanup)=source.release(){self.failed_cleanup=Some(cleanup);}
                if source.identity().is_none(){
                    admission.armed=true; // Actual Entry is gone; roll back this saved SQL admission.
                    if let Err(cleanup)=attachment.retire(){self.failed_cleanup=Some(cleanup);}
                }else{self.sources[index]=Some(source);self.attachments[index]=Some(attachment);self.admissions[index]=Some(admission);}
                Err(primary)
            }
        }
    }
    fn inspect(&mut self, cancel: decoder_core::Cancellation) -> Result<pcm::StreamSpec> {
        self.sources[self.current].as_mut().unwrap().inspect(cancel)
    }
    fn activate(
        &mut self,
        decision: policy::Decision,
        stamp: provider::Stamp,
    ) -> Result<t::worker::Segment> {
        let segment=self.sources[self.current].as_mut().unwrap().activate(decision,stamp)?;
        self.attachments[self.current].as_ref().ok_or(Fault::InvalidRequest)?.bind(&segment)?;
        self.admissions[self.current].as_mut().ok_or(Fault::InvalidRequest)?.bound();
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::publication::registered(&self.provider,&segment)?;
            #[cfg(feature="native-owner-hooks")]
            crate::decoder_provider::ffmpeg::native_final::continuation::registered(&segment)?;
        #[cfg(feature="native-owner-hooks")]
        if crate::decoder_provider::ffmpeg::native_final::publication::pair_requested(){
            let input=crate::decoder_provider::ffmpeg::native_final::publication::successor_input(&segment)?;
            let old=self.current;
            let other=self.successor(input,&segment.decision,self.binding.native_cancel())?;
            self.current=old;
            crate::decoder_provider::ffmpeg::native_final::publication::paired(&other);
            if let Some(consumed)=crate::decoder_provider::ffmpeg::native_final::publication::rollback_disposition(){
                let result=if consumed{t::worker::Provider::consumed(self,other.identity)}else{t::worker::Provider::discarded(self,other.identity)};
                crate::decoder_provider::ffmpeg::native_final::publication::disposition_returned(&other,result.is_err(),self.binding.admission_safe());
                result.map_err(|e|Fault::Transport(t::Error::Source(e)))?;
            }
            if crate::decoder_provider::ffmpeg::native_final::publication::third_requested(){
                let mut third=crate::decoder_provider::ffmpeg::native_final::publication::successor_input(&other)?;
                third.request.stamp.source_generation+=1000;third.request.stamp.track_segment+=1000;third.request.stamp.decode_generation+=1000;
                assert!(matches!(self.successor(third,&segment.decision,self.binding.native_cancel()),Err(Fault::Transport(t::Error::HandoffCapacity))));
                crate::decoder_provider::ffmpeg::native_final::publication::third_refused();
            }
        }
        Ok(segment)
    }
    fn release(&mut self) -> Result<()> {
        let mut failure=self.failed_cleanup.take();
        for index in 0..self.sources.len(){if let Some(source)=self.sources[index].as_mut(){
            #[cfg(feature="native-owner-hooks")]let old_identity=source.identity();
            #[cfg(feature="native-owner-hooks")]
            if let Some(id)=old_identity{crate::decoder_provider::ffmpeg::native_final::publication::cleanup_attempted(id);}
            if let Err(error)=source.release(){if failure.is_none(){failure=Some(error);}}
            if source.identity().is_none(){
                // End-of-task release keeps bound stamp tombstones until the
                // original finalizer clears SQL AFTER output join. Unbound
                // Drop still rolls back its row/admission immediately.
                drop(self.attachments[index].take());
                drop(self.admissions[index].take());
                #[cfg(feature="native-owner-hooks")]
                if let Some(id)=old_identity{crate::decoder_provider::ffmpeg::native_final::publication::naturally_released(id);}
            }
        }}
        if let Some(error)=failure{Err(error)}else{Ok(())}
    }
    fn verified_end(&self) -> Option<Box<dyn Fn() -> Option<u64>>> {
        self.sources[self.current].as_ref().unwrap().verified_end()
    }
    fn background(&self) -> Option<Box<dyn FnMut()>> {
        let server = self.server.clone();
        Some(Box::new(move || {
            server.borrow_mut().service_busy();
        }))
    }
}
struct State {
    closing: AtomicBool,
    fatal: AtomicBool,
    active: Mutex<Option<Cancellation>>,
    construction_gate: Mutex<construction::Registration>,
    wake: Arc<dyn Signal>,
}
pub struct Handle<O: OutputFactory> {
    jobs: mpsc::SyncSender<Job<O>>,
    state: Arc<State>,
    probe: Arc<probe::Client>,
}
impl<O: OutputFactory> Clone for Handle<O> {
    fn clone(&self) -> Self {
        Self {
            jobs: self.jobs.clone(),
            state: self.state.clone(),
            probe: self.probe.clone(),
        }
    }
}
pub struct Engine<O: OutputFactory> {
    handle: Handle<O>,
    owner: Option<JoinHandle<bool>>,
}
impl<O: OutputFactory> Engine<O> {
    pub fn spawn<A, F, H>(make: F, wake: Arc<dyn Signal>) -> std::io::Result<Self>
    where
        A: provider::Authority + 'static,
        F: FnOnce() -> (source::Owner<A>, H) + Send + 'static,
        H: FnMut(&Input) -> Result<()> + 'static,
    {
        Self::spawn_with_hooks(
            move || {
                let (owner, mut admit) = make();
                (owner, move |event: Admission<'_>| match event {
                    Admission::Register(work) => {
                        work.refuse();
                        Ok(())
                    }
                    Admission::Source(input) => admit(input),
                    Admission::Consumed(_) | Admission::Discarded(_) | Admission::Finished(_) | Admission::SourceFailed(_) => Ok(()),
                })
            },
            wake,
        )
    }
    pub fn spawn_with_hooks<A, F, H>(make: F, wake: Arc<dyn Signal>) -> std::io::Result<Self>
    where
        A: provider::Authority + 'static,
        F: FnOnce() -> (source::Owner<A>, H) + Send + 'static,
        H: for<'a> FnMut(Admission<'a>) -> Result<()> + 'static,
    {
        let (jobs, rx) = mpsc::sync_channel::<Job<O>>(1);
        let (probe, server) = probe::channel(wake.clone());
        let state = Arc::new(State {
            closing: AtomicBool::new(false),
            fatal: AtomicBool::new(false),
            active: Mutex::new(None),
            construction_gate: Mutex::new(construction::Registration::default()),
            wake,
        });
        let control = state.clone();
        let probe_control = probe.clone();
        let owner = thread::Builder::new()
            .name("kouphonic-provider".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    #[cfg(feature="ordinary-owner-verification")]
                    let mut original_witness=crate::ordinary_owner_verification::OriginalProviderWitness::new();
                    let (provider, admit) = make();
                    let admit = Rc::new(RefCell::new(admit));
                    let server = Rc::new(RefCell::new(server));
                    #[cfg(feature="ordinary-owner-verification")]
                    original_witness.bind(&provider);
                    while !control.closing.load(Ordering::Acquire) {
                        // Final enqueue and this choice share one short gate:
                        // an already accepted playback job always wins. No I/O
                        // or original owner join occurs while the gate is held.
                        let (job, work) = {
                            let mut gate = probe_control.arbitration();
                            if gate.closed() {
                                break;
                            }
                            if let Ok(job) = rx.try_recv() {
                                gate.playback_taken();
                                (Some(job), None)
                            } else {
                                (None, server.borrow_mut().take_idle(&mut gate))
                            }
                        };
                        if let Some(job) = job {
                            if !Self::run_job(job, &provider, &admit, &server, &control, &probe_control) {
                                break;
                            }
                            continue;
                        }
                        if let Some(work) = work {
                            server.borrow_mut().run(work, &provider);
                        } else if control.wake.wait(u32::MAX).is_err() {
                            control.fatal.store(true, Ordering::Release);
                            break;
                        }
                        if !provider.runtime_safe() {
                            control.fatal.store(true, Ordering::Release);
                            break;
                        }
                    }
                    if control.fatal.load(Ordering::Acquire) {
                        server.borrow_mut().fail();
                    } else {
                        server.borrow_mut().close();
                    }
                    let safe = provider.retire_bindings();
                    while let Ok(job) = rx.try_recv() {
                        job.task.reject(
                            if safe && !control.fatal.load(Ordering::Acquire) {
                                Fault::Transport(t::Error::Canceled)
                            } else {
                                Fault::Disconnected
                            },
                            safe && !control.fatal.load(Ordering::Acquire),
                        );
                    }
                    #[cfg(feature="native-owner-hooks")]
                    let safe=crate::decoder_provider::ffmpeg::native_final::consume_original_roots(provider,admit,server,safe);
                    #[cfg(all(feature="external-startup-verification",not(feature="native-owner-hooks")))]
                    let safe=crate::decoder_provider::ffmpeg::preparation::diagnostic::consume_roots(provider,admit,server,safe);
                    safe
                }));
                if !matches!(result, Ok(true)) {
                    control.fatal.store(true, Ordering::Release);
                }
                control.closing.store(true, Ordering::Release);
                !control.fatal.load(Ordering::Acquire)
            })?;
        Ok(Self {
            handle: Handle { jobs, state, probe },
            owner: Some(owner),
        })
    }
    // Keep per-job decode/transport storage off the app-lifetime idle/probe frame.
    // This boundary does not cap the active call chain or change owner lifetimes.
    #[inline(never)]
    fn run_job<A, H>(
        job: Job<O>,
        provider: &source::Owner<A>,
        admit: &Rc<RefCell<H>>,
        server: &Rc<RefCell<probe::Server>>,
        control: &State,
        probe_control: &probe::Client,
    ) -> bool
    where
        A: provider::Authority + 'static,
        H: for<'a> FnMut(Admission<'a>) -> Result<()> + 'static,
    {
        #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(10);
        let mut active =
            control.active.lock().unwrap_or_else(|v| v.into_inner());
        // Admission and Close share this slot so Close cannot miss
        // a new task between observing Idle and starting native work.
        if control.closing.load(Ordering::Acquire) {
            job.task.reject(
                Fault::Transport(t::Error::Canceled),
                provider.runtime_safe(),
            );
            return false;
        }
        let cancel = job.task.cancellation();
        if cancel.requested() {
            drop(active);
            // A queued cancellation has acquired no source/admission/output.
            // Retire its original receipt without constructing those owners.
            let safe = provider.runtime_safe();
            job.task.reject(Fault::Transport(t::Error::Canceled), safe);
            probe_control.arbitration().playback_retired();
            if !safe {
                control.fatal.store(true, Ordering::Release);
            }
            return safe;
        }
        *active = Some(cancel);
        drop(active);
        let input = job.input;
        let mut source = Active {
            output: std::marker::PhantomData::<O>,
            sources: [None, None],
            current: 0,
            binding:job.task.original_binding(),attachments:[None,None],admissions:[None,None],failed_cleanup:None,
            provider: provider.clone(),
            admit: admit.clone(),
            server: server.clone(),
            source_retired: job.task.source_retired_sink(),
        };
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::publication::task_layout(std::mem::size_of::<Active<A,H,O>>(),std::mem::size_of::<AdmissionRollback<H>>());
        let task_stamp=input.request.stamp;
        let final_binding=job.task.original_binding();
        #[cfg(feature="native-owner-hooks")]
        {crate::decoder_provider::ffmpeg::native_final::task::enter(job.task.original_binding());
         crate::decoder_provider::ffmpeg::native_final::publication::enter(job.task.original_binding());
         crate::decoder_provider::ffmpeg::native_final::continuation::enter(job.task.original_binding());}
        #[cfg(not(feature="native-owner-hooks"))]
        crate::decoder_provider::ffmpeg::lifecycle::enter(job.task.original_binding());
        let safe = job.task.run_checked_task(
            || {
                let reservation=source.binding.reserve_source(input.request.stamp)?;
                source.admissions[0]=Some(AdmissionRollback::new(admit.clone(),&source.binding,input.request.stamp));
                (admit.borrow_mut())(Admission::Source(&input))?;
                source.attachments[0]=Some(reservation.admitted()?);
                // SQL admission has finished borrowing the original input.
                // Move its path/identity/facts into the source instead of
                // allocating duplicate payloads before every track opening.
                source.sources[0]=Some(provider.source(input.observation,input.facts));
                Ok(source)
            },
            |permit| {
                let stamps=final_binding.retiring_stamps();
                #[cfg(feature="native-owner-hooks")]
                crate::decoder_provider::ffmpeg::native_final::publication::finalization_stamps(stamps);
                #[cfg(feature="native-owner-hooks")]
                let native_safe=if crate::decoder_provider::ffmpeg::native_final::continuation::active(){
                    crate::decoder_provider::ffmpeg::native_final::continuation::finish(permit)
                }else if crate::decoder_provider::ffmpeg::native_final::publication::active(){
                    crate::decoder_provider::ffmpeg::native_final::publication::finish(provider,permit)
                }else{crate::decoder_provider::ffmpeg::native_final::task::finish(provider,permit)};
                #[cfg(not(feature="native-owner-hooks"))]
                let native_safe=crate::decoder_provider::ffmpeg::lifecycle::finish(permit);
                let bindings_safe=native_safe&&provider.retire_bindings();
                let mut authority_safe=final_binding.admission_safe();
                for stamp in stamps.into_iter().flatten().filter(|stamp|*stamp!=task_stamp){
                    authority_safe&=(admit.borrow_mut())(Admission::SourceFailed(stamp)).is_ok();
                }
                authority_safe&=(admit.borrow_mut())(Admission::Finished(task_stamp)).is_ok();
                bindings_safe&&authority_safe
            },
        );
        control
            .active
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .take();
        probe_control.arbitration().playback_retired();
        #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(11);
        if !safe {
            control.fatal.store(true, Ordering::Release);
            return false;
        }
        true
    }
    pub fn handle(&self) -> Handle<O> {
        self.handle.clone()
    }
    pub fn request_close(&self) {
        self.handle.request_close();
    }
    pub fn finished(&self) -> bool {
        self.owner.as_ref().is_none_or(JoinHandle::is_finished)
    }
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn join_original_source(&mut self)->Option<kouphonic_ffmpeg_host::source_final::OriginalJoin>{
        self.request_close();self.owner.take().map(kouphonic_ffmpeg_host::source_final::OriginalJoin::join)
    }
    pub fn join(&mut self) -> bool {
        self.request_close();
        self.owner
            .take()
            .is_none_or(|owner| owner.join().unwrap_or(false))
    }
}
impl<O: OutputFactory> Drop for Engine<O> {
    fn drop(&mut self) {
        self.join();
    }
}
impl<O: OutputFactory> Handle<O> {
    /// Install the same Application-owned gate before first start, including on
    /// replacement facades sharing this handle. Equal original Arc is idempotent;
    /// a different ledger cannot replace the authority of queued/live graphs.
    pub(crate) fn install_construction_gate(
        &self,
        gate: Arc<dyn construction::Gate>,
    ) -> Result<()> {
        self.state
            .construction_gate
            .lock()
            .map_err(|_| Fault::Disconnected)?
            .install(gate)
            .map_err(Fault::Transport)
    }
    pub fn probe(&self) -> Arc<probe::Client> {
        self.probe.clone()
    }
    pub fn failed(&self) -> bool {
        self.state.fatal.load(Ordering::Acquire)
    }
    pub fn start(&self, input: Input, output: O, signals: Signals) -> Result<StartReceipt> {
        self.start_mode(
            input,
            output,
            signals,
            false,
            None,
            None,
            DesiredState::Playing,
            false,
            false,
        )
    }
    pub fn start_continuous(
        &self,
        input: Input,
        output: O,
        signals: Signals,
    ) -> Result<StartReceipt> {
        self.start_mode(
            input,
            output,
            signals,
            true,
            None,
            None,
            DesiredState::Playing,
            false,
            false,
        )
    }
    pub(crate) fn start_with_setup_intents(
        &self,
        input: Input,
        output: O,
        signals: Signals,
        continuous: bool,
        output_setup: Option<crate::eq_contract::OutputSetupIntent>,
        initial_dsp: Option<InitialProcessingSetup>,
    ) -> Result<StartReceipt> {
        self.start_mode(
            input,
            output,
            signals,
            continuous,
            output_setup,
            initial_dsp,
            DesiredState::Playing,
            false,
            false,
        )
    }
    /// Atomic source/position admission. Nonplaying targets validate the same
    /// provider/seek/output/DSP path while holding before the first write/Start.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_target(
        &self,
        input: Input,
        output: O,
        signals: Signals,
        continuous: bool,
        output_setup: Option<crate::eq_contract::OutputSetupIntent>,
        initial_dsp: Option<InitialProcessingSetup>,
        desired: DesiredState,
    ) -> Result<StartReceipt> {
        self.start_mode(
            input,
            output,
            signals,
            continuous,
            output_setup,
            initial_dsp,
            desired,
            true,
            false,
        )
    }
    /// Opt-in Queue startup only, before enqueue. Existing public paths retain
    /// their preparation/Start behavior until original runtime composition.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_registered_target(
        &self,
        input: Input,
        output: O,
        signals: Signals,
        continuous: bool,
        output_setup: Option<crate::eq_contract::OutputSetupIntent>,
        initial_dsp: Option<InitialProcessingSetup>,
        desired: DesiredState,
    ) -> Result<StartReceipt> {
        if !continuous {
            return Err(Fault::InvalidRequest);
        }
        self.start_mode(
            input,
            output,
            signals,
            continuous,
            output_setup,
            initial_dsp,
            desired,
            true,
            true,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn start_mode(
        &self,
        input: Input,
        output: O,
        signals: Signals,
        continuous: bool,
        output_setup: Option<crate::eq_contract::OutputSetupIntent>,
        initial_dsp_setup: Option<InitialProcessingSetup>,
        desired: DesiredState,
        atomic_admission: bool,
        require_registration: bool,
    ) -> Result<StartReceipt> {
        if self.state.closing.load(Ordering::Acquire) || self.failed() {
            return Err(Fault::Disconnected);
        }
        let construction_gate = self
            .state
            .construction_gate
            .lock()
            .map_err(|_| Fault::Disconnected)?
            .capture();
        let (port, mut task) =
            serial::prepare(input.request, output, signals).map_err(|_| Fault::InvalidRequest)?;
        task.desired_state(desired);
        if require_registration {
            task.require_boundary_registration()?;
        }
        if atomic_admission {
            task.atomic_admission();
        }
        if continuous {
            task.continuous();
        }
        if let Some(intent) = output_setup {
            task.capture_output_intent(intent)?;
        }
        task.initial_dsp_setup = initial_dsp_setup;
        task.construction_gate = construction_gate;
        {
            let mut gate = self.probe.arbitration();
            if gate.closed() || self.state.closing.load(Ordering::Acquire) || self.failed() {
                return Err(Fault::Disconnected);
            }
            self.jobs
                .try_send(Job { input, task })
                .map_err(|_| Fault::Transport(t::Error::Busy))?;
            gate.playback_enqueued();
        }
        Ok(StartReceipt {
            port,
            notification_error: self.state.wake.wake().err(),
        })
    }
    pub fn request_close(&self) {
        let probe_cancel = self.probe.seal(false);
        self.state.closing.store(true, Ordering::Release);
        let active = self
            .state
            .active
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .clone();
        if let Some(cancel) = probe_cancel {
            cancel.request();
        }
        if let Some(cancel) = active {
            let _ = cancel.request();
        }
        let _ = self.state.wake.wake();
    }
}

//! Current library authority for the one application provider owner.
use super::session as s;
#[cfg(feature = "native-output-controls")]
pub use crate::platform::output_events::{NativeFactory, NotificationControl, NotificationEvent};
use crate::{
    decoder_provider as p, metadata::technical::Facts, pcm, query::TrackId,
    worker::playback_authority::Client,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
pub type Engine = s::engine::Engine<crate::platform::output_events::Factory>;
pub type Handle = s::engine::Handle<crate::platform::output_events::Factory>;
struct Binding {
    track: TrackId,
    facts: Facts,
    request: s::Request,
    identity: Option<pcm::Identity>,
    revision: Option<u64>,
    _loudness: Arc<s::source::SegmentLoudness>,
}
struct Authority {
    library: Client,
    binding: Rc<RefCell<[Option<Binding>; 2]>>,
}
/// One persistent serial provider family per Application Engine. Aliased
/// source/probe/output facades do not construct another family. This is a
/// requested-allocation scalar for the actual private authority, not RSS.
pub(crate) const SOURCE_PROVIDER_BACKING_BYTES: usize =
    match s::source::backing::persistent_backing_requested_bytes::<Authority>() {
        Some(bytes) => bytes,
        None => panic!("source-provider requested layout overflow"),
    };
// The shared provider's one retained probe-error String is outside its five
// containing Rc/Arc requests and the registered-entry diagnostic allocations.
pub(crate) const SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES: usize =
    s::source::backing::PERSISTENT_PROBE_DIAGNOSTIC_BYTES;
// One final incoming probe error can overlap that original retained String.
pub(crate) const SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES: usize =
    s::source::backing::PROBE_REPLACEMENT_ERROR_WORK_BYTES;
// The authority's two-binding Rc is distinct from the five provider backings.
// RefCell/array and request/Arc handles are included; referenced payloads are
// separately owned source/compiler/library data rather than this allocation.
pub(crate) const SOURCE_AUTHORITY_BINDING_BYTES: usize = {
    type Payload = RefCell<[Option<Binding>; 2]>;
    let align = std::mem::align_of::<Payload>();
    let header = 2 * std::mem::size_of::<usize>();
    let all_align = if align > std::mem::align_of::<usize>() {
        align
    } else {
        std::mem::align_of::<usize>()
    };
    (header.div_ceil(align) * align + std::mem::size_of::<Payload>()).div_ceil(all_align)
        * all_align
};
/// Actual normal graph layout facts only. Does not construct an Engine/source,
/// retain a Weak view, validate authority or grant an admission/retirement.
pub fn source_provider_persistent_resource_accounting() -> serde_json::Value {
    let layout = s::source::backing::persistent_backing_layout::<Authority>()
        .expect("compile-checked source-provider layout");
    assert_eq!(layout.total_requested_bytes, SOURCE_PROVIDER_BACKING_BYTES);
    serde_json::json!({
        "provider_five_backing_requested_bytes":SOURCE_PROVIDER_BACKING_BYTES,
        "authority_binding_rc_requested_bytes":SOURCE_AUTHORITY_BINDING_BYTES,
        "probe_diagnostic_string_reserved_bytes":SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES,
        "probe_diagnostic_string_meaning":"One original last-probe-error String in Shared::diagnostic, separate from the five containing backing allocations and three registered-entry errors. Precharged for the persistent application provider family. Owner aliases share it; diagnostic projections copy into caller-owned Strings. Probe return/native close does not release this root; not allocator or process RAM",
        "probe_replacement_error_work_reserved_bytes":SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES,
        "probe_replacement_error_work_meaning":"One incoming final Error String at the serial inspection-to-storage boundary, while the old probe diagnostic remains separately charged. Conservative precharged work envelope; incoming String moves into the retained slot or drops. Does not reduce native internal diagnostic headroom or bound public getter clones held by callers",
        "allocations":layout.allocations.map(|row|serde_json::json!({
            "header_bytes":row.header_bytes,"payload_offset":row.payload_offset,
            "payload_bytes":row.payload_bytes,"requested_bytes":row.requested_bytes,"align":row.allocation_align
        })),
        "contained_provider_bytes_not_additive":layout.contained_provider_inline_bytes,
        "contained_inspection_bytes_not_additive":layout.contained_inspection_inline_bytes,
        "original_families_per_engine":1,
        "meaning":"Five original Rc/Arc backings once plus separate authority binding Rc; all inside one persistent Engine lifetime. No Weak observer stored in production. Payloads of referenced Client/runtime/captures/source paths and per-source verified-end remain separate. Not whole-process/native memory or deallocation proof."
    })
}
fn stale() -> p::Error {
    p::Error {
        fault: super::typed_transport::SourceFault::SourceChanged,
        diagnostic: p::Diagnostic {
            cause: p::Cause::Stale,
            os_code: None,
            detail: "Current library source/membership authority rejected playback".into(),
        },
    }
}
impl p::Authority for Authority {
    fn final_lifetime_exclusive(&mut self)->bool{Rc::get_mut(&mut self.binding).is_some_and(|v|v.get_mut().iter().all(Option::is_none))}
    fn validate(&mut self, segment: &super::typed_transport::worker::Segment) -> p::Result<()> {
        let mut slot = self.binding.borrow_mut();
        let b = slot
            .iter_mut()
            .flatten()
            .find(|b| b.request.stamp.track_segment == segment.identity.segment)
            .ok_or_else(stale)?;
        let stamp = b.request.stamp;
        let i = segment.identity;
        let (mode, preferences) = b
            .request
            .settings
            .config
            .negotiation()
            .map_err(|_| stale())?;
        if i.source_generation != stamp.source_generation
            || i.session != stamp.session
            || i.output_epoch != stamp.output_epoch
            || i.device_generation != stamp.device_generation
            || i.settings_revision != stamp.settings_revision
            || i.segment != stamp.track_segment
            || i.handoff_ticket != stamp.handoff_ticket
            || segment.decode_generation != stamp.decode_generation
            || segment.membership_revision != stamp.membership_revision
            || segment.query_revision != stamp.query_revision
            || i.stream != b.facts.stream.stream_id
            || i.spec_revision != b.facts.stream.spec_revision
            || segment.spec.rate != b.facts.stream.sample_rate
            || segment.spec.layout.mask() != b.facts.stream.channel_mask
            || segment.decision.mode != mode
            || segment.decision.requested != preferences
            || b.identity.is_some_and(|expected| expected != i)
            || !self.library.available()
        {
            return Err(stale());
        }
        if b.revision != Some(self.library.generation()) {
            let mut proved = None;
            for _ in 0..3 {
                let revision = self.library.check(b.track, &b.facts).map_err(|_| stale())?;
                if self.library.generation() == revision {
                    proved = Some(revision);
                    break;
                }
            }
            b.revision = Some(proved.ok_or_else(stale)?);
        }
        // The first token is generated by the provider only after the request's
        // independent SQL/source/captured settings checks above. Later leases
        // require the exact same complete token; callers cannot self-authenticate.
        b.identity.get_or_insert(i);
        Ok(())
    }
}
pub fn start(library: Client, runtime: Arc<p::OptionalRuntime>) -> std::io::Result<Engine> {
    start_with_output(library, runtime)
}
pub fn start_with_output<O: s::OutputFactory>(
    library: Client,
    runtime: Arc<p::OptionalRuntime>,
) -> std::io::Result<s::engine::Engine<O>> {
    #[cfg(test)]
    let oom_probe = crate::owner_oom_support::take_engine_probe();
    let wake = Arc::new(
        crate::platform::typed_audio::ControlEvent::new()
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?,
    );
    s::engine::Engine::spawn_with_hooks(
        move || {
            let binding = Rc::new(RefCell::new([None, None]));
            #[cfg(feature="ordinary-owner-verification")]
            crate::ordinary_owner_verification::observe_binding(&binding);
            let authority = Authority {
                library: library.clone(),
                binding: binding.clone(),
            };
            let owner = s::source::Owner::new(authority, runtime);
            let captures = owner.clone();
            #[cfg(feature="external-startup-verification")]
            p::ffmpeg::preparation::diagnostic::original_worker();
            #[cfg(feature="native-owner-hooks")]
            if p::ffmpeg::native_final::task::active()||p::ffmpeg::native_final::publication::active()||p::ffmpeg::native_final::continuation::active(){}
            else if p::ffmpeg::native_final::preactivation::active(){native_preactivation(&owner,&library,&binding);}
            else{p::ffmpeg::native_final::original_worker_hook(&owner);}
            #[cfg(feature="worker-stack-verification")]stack_verification::run_startup();
            (owner, move |event: s::engine::Admission<'_>| {
                let input = match event {
                    event @ (s::engine::Admission::Finished(_)|s::engine::Admission::SourceFailed(_))=>{
                        let (stamp,_final_task)=match event{s::engine::Admission::Finished(s)=>(s,true),s::engine::Admission::SourceFailed(s)=>(s,false),_=>unreachable!()};
                        #[cfg(feature="native-owner-hooks")]
                        if p::ffmpeg::native_final::publication::rollback_attempt(stamp,_final_task,captures.task_family_observation(),binding.borrow().iter().flatten().count()){
                            return Err(s::Fault::Transport(super::typed_transport::Error::Device(-94)));
                        }
                        for slot in binding.borrow_mut().iter_mut(){
                            if slot.as_ref().is_some_and(|b|b.request.stamp==stamp){*slot=None;}
                        }
                        #[cfg(feature="native-owner-hooks")]
                        if _final_task{p::ffmpeg::native_final::task::admission_finished(stamp,captures.task_family_observation(),binding.borrow().iter().flatten().count());}
                        #[cfg(feature="native-owner-hooks")]
                        p::ffmpeg::native_final::publication::admission_finished(stamp,_final_task,captures.task_family_observation(),binding.borrow().iter().flatten().count());
                        #[cfg(feature="native-owner-hooks")]
                        p::ffmpeg::native_final::continuation::admission_finished(stamp,_final_task,captures.task_family_observation(),binding.borrow().iter().flatten().count());
                        return Ok(());
                    }
                    s::engine::Admission::Register(work) => {
                        work.execute(&library);
                        return Ok(());
                    }
                    s::engine::Admission::Source(input) => {
                        #[cfg(feature="native-owner-hooks")]
                        p::ffmpeg::native_final::publication::admission_requested(input.request.stamp);
                        #[cfg(feature="worker-stack-verification")]stack_verification::observe(2);
                        #[cfg(test)]
                        if let Some(probe) = &oom_probe {
                            probe.admit(input.request.stamp.output_epoch, input.request.stamp.source_generation);
                        }
                        input
                    },
                    event @ (s::engine::Admission::Consumed(_)|s::engine::Admission::Discarded(_)) => {
                        let (identity,_consumed)=match event{s::engine::Admission::Consumed(i)=>(i,true),s::engine::Admission::Discarded(i)=>(i,false),_=>unreachable!()};
                        #[cfg(feature="native-owner-hooks")]
                        if p::ffmpeg::native_final::continuation::disposition_refusal(identity,_consumed){return Err(s::Fault::Transport(super::typed_transport::Error::Device(-96)));}
                        #[cfg(feature="native-owner-hooks")]
                        if p::ffmpeg::native_final::publication::disposition_admission(identity,_consumed,binding.borrow().iter().flatten().find(|b|b.identity==Some(identity)).map(|b|b.request.stamp),captures.task_family_observation(),binding.borrow().iter().flatten().count()){
                            return Err(s::Fault::Transport(super::typed_transport::Error::Device(-93)));
                        }
                        for slot in binding.borrow_mut().iter_mut() {
                            if slot.as_ref().is_some_and(|b| b.identity == Some(identity)) {
                                *slot = None;
                            }
                        }
                        return Ok(());
                    }
                };
                // A fresh output epoch follows actual retirement of all old
                // leases; admission cannot overwrite either live pair member.
                for slot in binding.borrow_mut().iter_mut() {
                    if slot.as_ref().is_some_and(|b| {
                        b.request.stamp.output_epoch != input.request.stamp.output_epoch
                    }) {
                        *slot = None;
                    }
                }
                let track =
                    TrackId::new(i64::try_from(input.track).map_err(|_| s::Fault::InvalidRequest)?)
                        .map_err(|_| s::Fault::InvalidRequest)?;
                // Reserve the actual two-source/capture capacity BEFORE SQL.
                if !captures.capture_available() || !binding.borrow().iter().any(Option::is_none) {
                    return Err(super::typed_transport::Error::HandoffCapacity.into());
                }
                let capture = library
                    .capture(track, &input.facts)
                    .map_err(|_| s::Fault::Source(stale()))?;
                if capture.loudness.track != track
                    || !capture.loudness.source.matches_facts(&input.facts)
                {
                    return Err(s::Fault::Source(stale()));
                }
                let loudness =
                    captures.bind_loudness(input.request.stamp.track_segment, capture.loudness)?;
                let mut bindings = binding.borrow_mut();
                let slot = bindings
                    .iter_mut()
                    .find(|b| b.is_none())
                    .ok_or(s::Fault::InvalidRequest)?;
                *slot = Some(Binding {
                    track,
                    facts: input.facts.clone(),
                    request: input.request,
                    identity: None,
                    revision: Some(capture.database_revision),
                    _loudness: loudness,
                });
                Ok(())
            })
        },
        wake,
    )
}

#[cfg(feature="worker-stack-verification")]
#[path="app_engine_stack_verification.rs"]
pub mod stack_verification;

#[cfg(feature="native-owner-hooks")]
fn native_preactivation(owner:&s::source::Owner<Authority>,library:&Client,binding:&Rc<RefCell<[Option<Binding>;2]>>) {
    use p::ffmpeg::native_final::preactivation::{self,BindingEvent};
    preactivation::original_worker(owner,|event|match event {
        BindingEvent::Bind(facts,stamp)=>{
            let track=TrackId::new(1).unwrap();let capture=library.capture(track,&facts).unwrap();
            assert_eq!(capture.loudness.track,track);assert!(capture.loudness.source.matches_facts(&facts));
            let mut settings=crate::settings::audio::AudioSettings::default();settings.config.force_f64=true;
            settings.revision=stamp.settings_revision;
            let request=s::Request{stamp,settings,target:None,gain:0.01,muted:false};assert_eq!(request.stamp.settings_revision,request.settings.revision);request.settings.validate().unwrap();
            let loudness=owner.bind_loudness(stamp.track_segment,capture.loudness).unwrap();
            assert!(binding.borrow().iter().all(Option::is_none));
            binding.borrow_mut()[0]=Some(Binding{track,facts,request,identity:None,revision:None,_loudness:loudness});
        },
        BindingEvent::Revoke=>{binding.borrow_mut()[0]=None;},
    });
}

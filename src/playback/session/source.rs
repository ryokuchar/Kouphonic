//! Worker-local shared provider. Probe and playback use this exact instance.
use super::*;
use crate::eq_contract::{CapturedLoudness, HeaderGainFacts, RuntimePolicyIdentity};
use crate::{import_source::IdentifiedSource, metadata::technical};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Weak, atomic::AtomicUsize},
};

/// Exactly one decoded raw capture per segment. All compiler/readiness users
/// share this record; a retained old Ready prevents admission of a third payload.
#[derive(Debug)]
pub struct SegmentLoudness {
    pub captured: CapturedLoudness,
    live: Arc<AtomicUsize>,
}
impl Drop for SegmentLoudness {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::AcqRel);
    }
}
#[derive(Clone, Debug)]
pub struct DspFacts {
    /// Actual provider inspection capability, independent of duration/metadata.
    pub seek_supported:bool,
    pub loudness: Option<Arc<SegmentLoudness>>,
    /// Inspection credential. D independently compares initialized playback and
    /// reconstructed seek facts before publishing PCM; no lazy getter on render.
    pub inspection_header: Option<HeaderGainFacts>,
    pub expected_runtime_policy: Option<RuntimePolicyIdentity>,
}
impl DspFacts {
    /// Setup/compiler only. M performs the complete source/header/policy join;
    /// missing actual proof remains unknown and grants no peak/header credit.
    pub fn resolve_gain(
        &self,
        profile: &crate::eq_contract::EqProfile,
    ) -> Option<crate::eq_contract::GainSelection> {
        let captured = &self.loudness.as_ref()?.captured;
        Some(crate::metadata::loudness::resolve_gain(
            profile,
            captured,
            self.inspection_header.as_ref(),
            self.expected_runtime_policy,
        ))
    }
}
use t::worker::{
    ChunkConsumer, Lease, Provider, ReadFailure, ReadStatus, Segment, Source, SourceFence,
};

#[path = "source/backing.rs"]
pub(crate) mod backing;

type CaptureSlots = [Option<(u64, Weak<SegmentLoudness>)>; 2];
struct Shared<A: provider::Authority> {
    provider: RefCell<provider::DecoderProvider<A>>,
    active: Rc<Cell<usize>>,
    runtime: Arc<provider::OptionalRuntime>,
    diagnostic: RefCell<Option<provider::Diagnostic>>,
    bindings: RefCell<[Option<pcm::Identity>; provider::MAX_REGISTERED]>,
    captures: RefCell<CaptureSlots>,
    capture_live: Arc<AtomicUsize>,
}
pub struct Owner<A: provider::Authority> {
    shared: Rc<Shared<A>>,
}
impl<A: provider::Authority> Clone for Owner<A> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}
impl<A: provider::Authority + 'static> Owner<A> {
    /// Construct only on the application's one serial decoder/setup owner.
    pub fn new(authority: A, runtime: Arc<provider::OptionalRuntime>) -> Self {
        Self {
            shared: Rc::new(Shared {
                provider: RefCell::new(provider::DecoderProvider::with_runtime(
                    authority,
                    runtime.clone(),
                )),
                active: Rc::new(Cell::new(0)),
                runtime,
                diagnostic: RefCell::new(None),
                bindings: RefCell::new([None; provider::MAX_REGISTERED]),
                captures: RefCell::new([None, None]),
                capture_live: Arc::new(AtomicUsize::new(0)),
            }),
        }
    }
    pub fn inspect(
        &self,
        observation: IdentifiedSource,
        cancel: decoder_core::Cancellation,
    ) -> provider::Result<provider::Inspection> {
        self.shared
            .provider
            .borrow_mut()
            .inspect(observation, cancel)
    }
    pub fn capture_available(&self) -> bool {
        self.shared.capture_live.load(Ordering::Acquire) < 2
    }
    /// Setup only, after SQL proof/capture in the same admitted source request.
    pub fn bind_loudness(
        &self,
        segment: u64,
        captured: CapturedLoudness,
    ) -> Result<Arc<SegmentLoudness>> {
        if segment == 0 || !self.capture_available() {
            return Err(t::Error::HandoffCapacity.into());
        }
        let mut slots = self.shared.captures.borrow_mut();
        let slot = slots
            .iter_mut()
            .find(|v| v.as_ref().is_none_or(|(_, w)| w.strong_count() == 0))
            .ok_or(t::Error::HandoffCapacity)?;
        self.shared.capture_live.fetch_add(1, Ordering::AcqRel);
        let capture = Arc::new(SegmentLoudness {
            captured,
            live: self.shared.capture_live.clone(),
        });
        *slot = Some((segment, Arc::downgrade(&capture)));
        Ok(capture)
    }
    pub fn probe(
        &self,
        observation: &IdentifiedSource,
        cancel: decoder_core::Cancellation,
    ) -> std::result::Result<technical::Facts, technical::ProbeError> {
        self.probe_qualified(observation,cancel).map(|q|q.into_facts())
    }
    pub(super) fn probe_qualified(
        &self, observation:&IdentifiedSource, cancel:decoder_core::Cancellation,
    )->std::result::Result<probe::Qualification,technical::ProbeError>{
        if self.shared.active.get() != 0 {
            return Err(technical::ProbeError::Busy);
        }
        if !self.runtime_safe() {
            return Err(technical::ProbeError::Backend);
        }
        let inspection = provider::clone_observation(observation).and_then(|copy| self.inspect(copy, cancel)).map_err(|e| {
            #[cfg(all(test, windows))]
            backing::controls::observe_probe_error_replacement(&self.shared, &e);
            let error = match e.fault {
                t::SourceFault::Unsupported => technical::ProbeError::Unsupported,
                t::SourceFault::RuntimeUnavailable => technical::ProbeError::RuntimeUnavailable,
                t::SourceFault::Canceled => technical::ProbeError::Canceled,
                t::SourceFault::SourceChanged => technical::ProbeError::SourceChanged,
                t::SourceFault::ResourceLimit => technical::ProbeError::Limit,
                t::SourceFault::ReadIo(_) => technical::ProbeError::Io,
                _ => technical::ProbeError::Backend,
            };
            *self.shared.diagnostic.borrow_mut() = Some(e.diagnostic);
            error
        })?;
        if !self.runtime_safe() {
            return Err(technical::ProbeError::Backend);
        }
        let facts=facts(observation, &inspection)?;
        Ok(probe::Qualification::observed(facts,inspection.seek_supported(),&self.shared.runtime))
    }
    pub fn runtime_safe(&self) -> bool {
        self.shared.runtime.available() || self.shared.runtime.set_id().is_empty()
    }
    pub fn diagnostic(&self) -> Option<provider::Diagnostic> {
        self.shared.diagnostic.borrow().clone()
    }
    /// After the decoder task and output join returned, retire registrations
    /// left by rejected setup as well as ordinary completed playback. Retained
    /// leases/native ownership or poisoned close deny persistent-owner reuse.
    pub fn retire_bindings(&self) -> bool {
        if self.shared.active.get() != 0 || !self.runtime_safe() {
            return false;
        }
        for slot in self.shared.bindings.borrow_mut().iter_mut() {
            if let Some(identity) = *slot {
                if self
                    .shared
                    .provider
                    .borrow_mut()
                    .unregister(identity)
                    .is_err()
                {
                    return false;
                }
                *slot = None;
            }
        }
        true
    }
    pub fn source(
        &self,
        observation: IdentifiedSource,
        expected: technical::Facts,
    ) -> SourceOwner<A> {
        SourceOwner {
            owner: self.clone(),
            observation,
            expected,
            inspection: None,
            identity: None,
            server: None,
            verified_end: Rc::new(Cell::new(None)),
            dsp_facts: None,
        }
    }
}
/// Source facts are compared before any native playback owner is acquired.
impl<A:provider::Authority+'static> Owner<A>{
    /// Actual final ownership consumption; no Weak witness/layout assumption or
    /// scalar ACK substitutes for unique original Rc/Arc roots. Failure pins.
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn runtime_for_finalization(&self)->Arc<provider::OptionalRuntime>{self.shared.runtime.clone()}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn with_final_provider<T>(&self,f:impl FnOnce(&mut provider::DecoderProvider<A>)->T)->T{f(&mut self.shared.provider.borrow_mut())}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn task_family_observation(&self)->[usize;4]{[
        self.shared.provider.borrow().registered_entry_count(),self.shared.bindings.borrow().iter().flatten().count(),
        self.shared.active.get(),self.shared.capture_live.load(Ordering::Acquire)]}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn complete_task_binding(&self,id:pcm::Identity)->bool{
        if self.shared.active.get()!=0{return false;}
        if self.shared.provider.borrow().contains_original_entry(id){return false;}
        let mut slots=self.shared.bindings.borrow_mut();let Some(slot)=slots.iter_mut().find(|v|**v==Some(id))else{return false;};
        *slot=None;true
    }

    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn retire_original_family(mut self)->bool{
        let clean=(||{
            let shared=Rc::get_mut(&mut self.shared)?;
            if shared.bindings.get_mut().iter().any(Option::is_some){return None;}
            if !shared.provider.get_mut().original_final_exclusive(){return None;}
            if Rc::get_mut(&mut shared.active)?.get()!=0{return None;}
            if *Arc::get_mut(&mut shared.capture_live)?.get_mut()!=0{return None;}
            Some(())
        })().is_some();
        if clean{drop(self);}else{std::mem::forget(self);}clean
    }
}

pub struct SourceOwner<A: provider::Authority> {
    owner: Owner<A>,
    observation: IdentifiedSource,
    expected: technical::Facts,
    inspection: Option<provider::Inspection>,
    identity: Option<pcm::Identity>,
    server: Option<Rc<RefCell<probe::Server>>>,
    verified_end: Rc<Cell<Option<u64>>>,
    dsp_facts: Option<Arc<DspFacts>>,
}
impl<A: provider::Authority + 'static> SourceOwner<A> {
    /// Actual initialized provider fact. Setup/worker only; it is unknown before
    /// lazy initialization, never a render accessor or an extra decoder open.
    pub fn initialized_header_facts(
        &self,
        segment: &Segment,
    ) -> provider::Result<Option<HeaderGainFacts>> {
        self.owner
            .shared
            .provider
            .borrow()
            .header_gain_facts(segment)
    }
    pub(super) fn identity(&self) -> Option<pcm::Identity> {
        self.identity
    }
    pub(super) fn release_binding(&mut self) -> Result<()> {
        if let Some(id) = self.identity {
            self.owner.shared.provider.borrow_mut().unregister(id)?;
            self.identity = None;
            for slot in self.owner.shared.bindings.borrow_mut().iter_mut() {
                if *slot == Some(id) {
                    *slot = None;
                }
            }
        }
        Ok(())
    }
    pub fn with_probes(mut self, server: probe::Server) -> Self {
        self.server = Some(Rc::new(RefCell::new(server)));
        self
    }
    pub fn with_shared_probes(mut self, server: Rc<RefCell<probe::Server>>) -> Self {
        self.server = Some(server);
        self
    }
}
impl<A: provider::Authority + 'static> DecodeOwner for SourceOwner<A> {
    fn dsp_facts(&self) -> Option<Arc<DspFacts>> {
        self.dsp_facts.clone()
    }
    fn inspect(&mut self, cancel: decoder_core::Cancellation) -> Result<pcm::StreamSpec> {
        if !self.expected.matches(&self.observation) {
            return Err(Fault::InvalidRequest);
        }
        let inspection = self.owner.inspect(provider::clone_observation(&self.observation)?, cancel)?;
        let observed = facts(&self.observation, &inspection).map_err(|_| Fault::InvalidRequest)?;
        if observed != self.expected {
            return Err(Fault::Transport(t::Error::Source(
                t::SourceFault::SourceChanged,
            )));
        }
        let spec = inspection.spec().ok_or(Fault::InvalidRequest)?;
        self.dsp_facts = Some(Arc::new(DspFacts {
            seek_supported:inspection.seek_supported(),
            loudness: None,
            inspection_header: inspection.header_gain_facts().cloned(),
            expected_runtime_policy: self.owner.shared.runtime.header_gain_policy(),
        }));
        self.inspection = Some(inspection);
        Ok(spec)
    }
    fn activate(&mut self, decision: policy::Decision, stamp: provider::Stamp) -> Result<Segment> {
        let inspection = self.inspection.take().ok_or(Fault::InvalidRequest)?;
        let loudness = self
            .owner
            .shared
            .captures
            .borrow()
            .iter()
            .flatten()
            .find(|(segment, _)| *segment == stamp.track_segment)
            .and_then(|(_, weak)| weak.upgrade());
        if let Some(capture) = &loudness
            && !capture.captured.source.matches_facts(&self.expected)
        {
            return Err(t::Error::Stale.into());
        }
        if let Some(facts) = &mut self.dsp_facts {
            Arc::get_mut(facts).ok_or(Fault::InvalidRequest)?.loudness = loudness;
        }
        // Reserve registry bookkeeping before activation can acquire an entry.
        let mut bindings = self.owner.shared.bindings.borrow_mut();
        let slot = bindings
            .iter_mut()
            .find(|v| v.is_none())
            .ok_or(Fault::InvalidRequest)?;
        let segment = self
            .owner
            .shared
            .provider
            .borrow_mut()
            .register(inspection, stamp, decision)?;
        self.identity = Some(segment.identity);
        *slot = Some(segment.identity);
        Ok(segment)
    }
    fn release(&mut self) -> Result<()> {
        #[cfg(feature="native-owner-hooks")]
        if self.identity.is_some_and(|id|provider::ffmpeg::native_final::task::pending(id)||provider::ffmpeg::native_final::publication::pending(id)){
            if self.owner.shared.active.get()!=0{return Err(t::Error::Busy.into());}
            return Ok(()); // source I/O retired; original registration remains escrowed through output join.
        }
        if let Some(id) = self.identity {
            self.owner.shared.provider.borrow_mut().unregister(id)?;
            self.identity = None;
            for slot in self.owner.shared.bindings.borrow_mut().iter_mut() {
                if *slot == Some(id) {
                    *slot = None;
                }
            }
        }
        if self.owner.shared.active.get() != 0 || !self.owner.runtime_safe() {
            return Err(Fault::Transport(t::Error::Source(t::SourceFault::Internal)));
        }
        Ok(())
    }
    fn verified_end(&self) -> Option<Box<dyn Fn() -> Option<u64>>> {
        let end = self.verified_end.clone();
        Some(Box::new(move || end.get()))
    }
    fn background(&self) -> Option<Box<dyn FnMut()>> {
        let server = self.server.clone()?;
        let owner = self.owner.clone();
        Some(Box::new(move || {
            server.borrow_mut().service(&owner);
        }))
    }
}
struct RetainedSource {
    inner: Option<Box<dyn Source>>,
    active: Rc<Cell<usize>>,
    verified_end: Rc<Cell<Option<u64>>>,
}
impl Drop for RetainedSource {
    fn drop(&mut self) {
        drop(self.inner.take());
        self.active.set(self.active.get() - 1);
    }
}
impl Source for RetainedSource {
    fn decode_generation(&self) -> u64 {
        self.inner.as_ref().unwrap().decode_generation()
    }
    fn consume(
        &mut self,
        f: SourceFence,
        s: &mut dyn ChunkConsumer,
    ) -> std::result::Result<ReadStatus, ReadFailure> {
        let status = self.inner.as_mut().unwrap().consume(f, s)?;
        if let ReadStatus::VerifiedEnd { source_end } = status {
            self.verified_end.set(Some(source_end));
        }
        Ok(status)
    }
    fn seek(&mut self, f: SourceFence, a: u64) -> std::result::Result<(), t::SourceFault> {
        self.verified_end.set(None);
        self.inner.as_mut().unwrap().seek(f, a)
    }
    fn retire(&mut self) -> std::result::Result<(), t::SourceFault> {
        self.inner.as_mut().unwrap().retire()
    }
}
impl<A: provider::Authority + 'static> Provider for SourceOwner<A> {
    fn validate(&mut self, s: &Segment) -> std::result::Result<(), t::SourceFault> {
        self.owner.shared.provider.borrow_mut().validate(s)
    }
    fn pin(&mut self, s: &Segment) -> std::result::Result<Box<dyn Lease>, t::SourceFault> {
        self.owner.shared.provider.borrow_mut().pin(s)
    }
    fn open(
        &mut self,
        s: &Segment,
        c: t::Cancellation,
    ) -> std::result::Result<Box<dyn Source>, t::SourceFault> {
        let source = self.owner.shared.provider.borrow_mut().open(s, c)?;
        self.owner
            .shared
            .active
            .set(self.owner.shared.active.get() + 1);
        Ok(Box::new(RetainedSource {
            inner: Some(source),
            active: self.owner.shared.active.clone(),
            verified_end: self.verified_end.clone(),
        }))
    }
}

pub fn facts(
    observation: &IdentifiedSource,
    inspection: &provider::Inspection,
) -> std::result::Result<technical::Facts, technical::ProbeError> {
    use technical::{
        Backend, Codec, Container, Facts, Native, ProbeError, Stream, TotalKind, Trim,
    };
    if let Some(probe) = inspection.technical() {
        return Facts::from_symphonia(observation, probe);
    }
    if !matches!(
        inspection.availability(),
        provider::Availability::OptionalFfmpeg(_)
    ) {
        return Err(ProbeError::RuntimeUnavailable);
    }
    let f = inspection
        .optional_technical()
        .ok_or(ProbeError::InvalidFacts)?;
    use kouphonic_ffmpeg_abi as abi;
    let container = match f.container {
        abi::FLAC => Container::Flac,
        abi::MP4 => Container::Mp4,
        abi::ADTS => Container::Adts,
        abi::OGG => Container::Opus,
        abi::WAVPACK => Container::WavPack,
        _ => return Err(ProbeError::Unqualified),
    };
    let codec = match f.codec {
        abi::CODEC_FLAC => Codec::Flac,
        abi::CODEC_ALAC => Codec::Alac,
        abi::CODEC_AAC_LC => Codec::AacLc,
        abi::CODEC_OPUS => Codec::Opus,
        abi::CODEC_WAVPACK => Codec::WavPack,
        _ => return Err(ProbeError::Unqualified),
    };
    let native = match f.native {
        pcm::NativeSample::Integer(i) => Native::Integer {
            signed: i.signed(),
            container_bits: i.container_bits(),
            valid_bits: i.valid_bits(),
        },
        pcm::NativeSample::F32 => Native::F32,
        pcm::NativeSample::F64 => Native::F64,
    };
    Facts::new(
        observation,
        Stream {
            backend: Backend::OptionalFfmpeg,
            container,
            codec,
            profile: f.profile,
            stream_id: f.stream_index,
            stream_index: f.stream_index,
            stream_count: f.stream_count,
            default_audio_count: f.default_audio_count,
            sample_rate: f.rate,
            channel_mask: f.mask,
            native,
            total_kind: if f.exact_total.is_some() {
                TotalKind::Exact
            } else {
                TotalKind::Unknown
            },
            total_frames: f.exact_total,
            trim: if f.trim_known {
                Trim::BackendOwned
            } else {
                Trim::Unavailable
            },
            timebase_num: f.timebase.numerator(),
            timebase_den: f.timebase.denominator(),
            capability_revision: 1,
            spec_revision: 1,
        },
    )
}

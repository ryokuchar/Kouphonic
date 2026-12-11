//! GPL-3.0-only. Opt-in native silence witness; child of playback::session.
//! Uses the existing private output_run, not a duplicate owner loop. No gates.
//! Register only under cfg(all(test, windows)); execute only after R geometry seal.
use super::*;
use crate::eq_contract as contract;
use crate::processing;
use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::*,
    },
    core::Interface,
};

const ENDPOINT: &str = "{0.0.0.00000000}.{358b1b1e-4bd2-417c-b141-a41814a7e357}";
const WIRE: &str =
    "feff020080bb000000dc05000800200016002000030000000300000000001000800000aa00389b71";
const OPT_IN: &str = "48k-shared-480-2400-silence-v1";
const MAX_EVENTS: usize = 8192;
const RUN_TIME: Duration = Duration::from_secs(3);

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Cold-path read only. Auxiliary uninitialized client observes current shared
/// engine; it is not the private initialized native::Device interface.
fn endpoint_snapshot(require_idle: bool) -> std::result::Result<Value, String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| format!("COM {e:?}"))?;
        let _apartment = Apartment;
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("enumerator {e:?}"))?;
        let device = en
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|e| format!("endpoint {e:?}"))?;
        let p = device.GetId().map_err(|e| format!("id {e:?}"))?;
        let id = p.to_string().map_err(|e| format!("id text {e:?}"))?;
        CoTaskMemFree(Some(p.0.cast()));
        let volume: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("volume {e:?}"))?;
        let scalar = volume
            .GetMasterVolumeLevelScalar()
            .map_err(|e| format!("volume getter {e:?}"))?;
        let manager: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("sessions {e:?}"))?;
        let sessions = manager
            .GetSessionEnumerator()
            .map_err(|e| format!("session list {e:?}"))?;
        let count = sessions
            .GetCount()
            .map_err(|e| format!("session count {e:?}"))?;
        if !(0..=256).contains(&count) {
            return Err("session enumeration bound".into());
        }
        let mut active = 0;
        for i in 0..count {
            if sessions
                .GetSession(i)
                .and_then(|s| s.GetState())
                .map_err(|e| format!("session state {e:?}"))?
                == AudioSessionStateActive
            {
                active += 1;
            }
        }
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("query client {e:?}"))?;
        let c3: IAudioClient3 = client.cast().map_err(|e| format!("client3 {e:?}"))?;
        let (mut ptr, mut period) = (std::ptr::null_mut(), 0);
        c3.GetCurrentSharedModeEnginePeriod(&mut ptr, &mut period)
            .map_err(|e| format!("engine period {e:?}"))?;
        if ptr.is_null() {
            return Err("null current format".into());
        }
        let extra = (*ptr).cbSize;
        let hex = if extra == 22 {
            std::slice::from_raw_parts(ptr.cast::<u8>(), 40)
                .iter()
                .map(|v| format!("{v:02x}"))
                .collect::<String>()
        } else {
            String::new()
        };
        CoTaskMemFree(Some(ptr.cast()));
        if id != ENDPOINT
            || (scalar - 0.02).abs() > 0.000001
            || period != 480
            || hex != WIRE
            || (require_idle && active != 0)
        {
            return Err(format!(
                "preflight mismatch id_match={} volume={scalar} period={period} wire_match={} active={active}",
                id == ENDPOINT,
                hex == WIRE
            ));
        }
        Ok(
            json!({"endpoint_id":id,"volume":scalar,"active_sessions":active,"current_engine_period_frames":period,"wire_hex":hex,"query":"auxiliary uninitialized client; original owner thread"}),
        )
    }
}

#[derive(Clone, Copy)]
struct Event {
    kind: &'static str,
    begin: u64,
    end: u64,
    a: u64,
    b: u64,
    error: Option<t::Error>,
}
struct Trace {
    origin: Instant,
    events: Vec<Event>,
    overflow: bool,
    before: Value,
    after: Value,
    ready: Value,
    open_error: Option<String>,
    close_error: Option<t::Error>,
    accepted_frames: u64,
    accepted_writes: u64,
    start_ok: bool,
}
impl Trace {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            events: Vec::with_capacity(MAX_EVENTS),
            overflow: false,
            before: Value::Null,
            after: Value::Null,
            ready: Value::Null,
            open_error: None,
            close_error: None,
            accepted_frames: 0,
            accepted_writes: 0,
            start_ok: false,
        }
    }
    fn now(&self) -> u64 {
        self.origin.elapsed().as_nanos() as u64
    }
    fn push(&mut self, kind: &'static str, begin: u64, a: u64, b: u64, error: Option<t::Error>) {
        let end = self.now();
        if self.events.len() < MAX_EVENTS {
            self.events.push(Event {
                kind,
                begin,
                end,
                a,
                b,
                error,
            });
        } else {
            self.overflow = true;
        }
    }
}
struct TraceFactory {
    inner: native::Factory,
    export: mpsc::SyncSender<Box<Trace>>,
}
struct TraceOutput {
    inner: Option<native::Device>,
    trace: Box<Trace>,
    export: mpsc::SyncSender<Box<Trace>>,
    cancel: Cancellation,
    started_at: Option<Instant>,
    stop_requested: bool,
}
fn open_failure(error: t::Error) -> OpenFailure {
    OpenFailure {
        primary: Fault::Transport(error),
        cleanup: None,
        close: None,
    }
}
impl OutputFactory for TraceFactory {
    type Device = TraceOutput;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &Cancellation,
    ) -> std::result::Result<Opened<TraceOutput>, OpenFailure> {
        let mut trace = Box::new(Trace::new());
        match endpoint_snapshot(true) {
            Ok(v) => trace.before = v,
            Err(e) => {
                trace.open_error = Some(e);
                let _ = self.export.try_send(trace);
                return Err(open_failure(t::Error::DeviceChanged));
            }
        }
        let opened = match self.inner.open(spec, settings, cancel) {
            Ok(v) => v,
            Err(e) => {
                trace.open_error = Some(format!("native factory {e:?}"));
                let _ = self.export.try_send(trace);
                return Err(e);
            }
        };
        let hex = opened
            .decision
            .wire
            .as_bytes()
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        trace.ready = json!({"decision":format!("{:?}",opened.decision),"buffer_frames":opened.buffer_frames,"period_frames":opened.period_frames,"wire_hex":hex,"duration_request":"normal Factory durationNone -> default.max(500000) hns; Shared periodicity0"});
        let post = endpoint_snapshot(true);
        if opened.buffer_frames != 2400
            || opened.period_frames != 480
            || opened.decision.mode != policy::Mode::Shared
            || opened.decision.endpoint.id != ENDPOINT
            || hex != WIRE
            || post.is_err()
        {
            trace.open_error = Some(format!("normal Ready outside exact scope; post={post:?}"));
            let close = opened.device.close();
            trace.close_error = close.err();
            let _ = self.export.try_send(trace);
            return Err(OpenFailure {
                primary: Fault::Transport(t::Error::DeviceChanged),
                cleanup: None,
                close: close.err(),
            });
        }
        let Opened {
            device,
            decision,
            buffer_frames,
            period_frames,
        } = opened;
        Ok(Opened {
            device: TraceOutput {
                inner: Some(device),
                trace,
                export: self.export,
                cancel: cancel.clone(),
                started_at: None,
                stop_requested: false,
            },
            decision,
            buffer_frames,
            period_frames,
        })
    }
}
impl t::Device for TraceOutput {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        let begin = self.trace.now();
        let r = t::Device::clock(self.inner.as_mut().unwrap());
        let (a, b) = r.as_ref().ok().copied().unwrap_or_default();
        self.trace
            .push("clock", begin, a, b, r.as_ref().err().copied());
        r
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        let begin = self.trace.now();
        let r = t::Device::write(self.inner.as_mut().unwrap(), frames, bytes);
        if r.is_ok() {
            self.trace.accepted_frames += frames as u64;
            self.trace.accepted_writes += 1;
        }
        self.trace.push(
            "write_return",
            begin,
            frames as u64,
            bytes.len() as u64,
            r.as_ref().err().copied(),
        );
        r
    }
    fn halt(&mut self) -> t::Result<()> {
        let begin = self.trace.now();
        let r = t::Device::halt(self.inner.as_mut().unwrap());
        self.trace
            .push("halt", begin, 0, 0, r.as_ref().err().copied());
        r
    }
}
impl Output for TraceOutput {
    fn start(&mut self) -> t::Result<()> {
        // One EXPLICIT diagnostic query before Start, not silently attributed
        // to the production API call. No extra queries in running service.
        let begin = self.trace.now();
        let padding = self
            .inner
            .as_mut()
            .unwrap()
            .available()
            .map(|v| 2400usize.saturating_sub(v));
        self.trace.push(
            "diagnostic_prefill_padding",
            begin,
            padding.as_ref().ok().copied().unwrap_or_default() as u64,
            0,
            padding.as_ref().err().copied(),
        );
        padding?;
        let begin = self.trace.now();
        let r = self.inner.as_mut().unwrap().start();
        if r.is_ok() {
            self.started_at = Some(Instant::now());
            self.trace.start_ok = true;
        }
        self.trace
            .push("start", begin, 0, 0, r.as_ref().err().copied());
        r
    }
    fn available(&mut self) -> t::Result<usize> {
        let begin = self.trace.now();
        let r = self.inner.as_mut().unwrap().available();
        let a = r.as_ref().ok().copied().unwrap_or_default();
        self.trace.push(
            "available",
            begin,
            a as u64,
            2400usize.saturating_sub(a) as u64,
            r.as_ref().err().copied(),
        );
        r
    }
    fn wait(&mut self, timeout_ms: u32) -> t::Result<bool> {
        if self.trace.overflow {
            return Err(t::Error::Capacity);
        }
        if !self.stop_requested && self.started_at.is_some_and(|v| v.elapsed() >= RUN_TIME) {
            self.stop_requested = true;
            let begin = self.trace.now();
            let r = self.cancel.request();
            self.trace.push(
                "bounded_stop_request",
                begin,
                0,
                0,
                r.as_ref().err().copied(),
            );
            r?;
        }
        let begin = self.trace.now();
        let r = self.inner.as_mut().unwrap().wait(timeout_ms);
        self.trace.push(
            "wait",
            begin,
            u64::from(r.as_ref().ok().copied().unwrap_or(false)),
            timeout_ms as u64,
            r.as_ref().err().copied(),
        );
        r
    }
    fn close(mut self) -> t::Result<()> {
        let begin = self.trace.now();
        let r = self.inner.take().unwrap().close();
        self.trace.close_error = r.err();
        self.trace
            .push("close", begin, 0, 0, r.as_ref().err().copied());
        self.trace.after = match endpoint_snapshot(false) {
            Ok(v) => v,
            Err(e) => json!({"observation_error":e}),
        };
        // Transfer after native close; receiver serializes only after owner join.
        let _ = self.export.try_send(self.trace);
        r
    }
}

struct ZeroLease;
impl t::worker::Lease for ZeroLease {
    fn validate(&mut self) -> std::result::Result<(), t::SourceFault> {
        Ok(())
    }
}
struct ZeroProvider;
struct ZeroSource {
    segment: t::worker::Segment,
    position: u64,
    zeros: [f64; 1024],
}
impl t::worker::Provider for ZeroProvider {
    fn validate(&mut self, _: &t::worker::Segment) -> std::result::Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(
        &mut self,
        _: &t::worker::Segment,
    ) -> std::result::Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        Ok(Box::new(ZeroLease))
    }
    fn open(
        &mut self,
        s: &t::worker::Segment,
        _: t::Cancellation,
    ) -> std::result::Result<Box<dyn t::worker::Source>, t::SourceFault> {
        Ok(Box::new(ZeroSource {
            segment: s.clone(),
            position: 0,
            zeros: [0.0; 1024],
        }))
    }
}
impl t::worker::Source for ZeroSource {
    fn decode_generation(&self) -> u64 {
        1
    }
    fn read(
        &mut self,
        identity: pcm::Identity,
    ) -> std::result::Result<t::worker::Read<'_>, t::SourceFault> {
        if identity != self.segment.identity {
            return Err(t::SourceFault::SourceChanged);
        }
        let total = self.segment.spec.exact_presentation_total.unwrap();
        if self.position >= total {
            return Ok(t::worker::Read::VerifiedEnd {
                source_end: self.position,
            });
        }
        let start = self.position;
        let frames = (total - self.position).min(512) as usize;
        self.position += frames as u64;
        Ok(t::worker::Read::Chunk(processing::Input {
            samples: processing::NativeSamples::F64(pcm::Samples::Interleaved(
                &self.zeros[..frames * 2],
            )),
            frames,
            source_start: start,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(
        &mut self,
        _: t::worker::SourceFence,
        _: u64,
    ) -> std::result::Result<(), t::SourceFault> {
        Err(t::SourceFault::SeekLimit)
    }
    fn retire(&mut self) -> std::result::Result<(), t::SourceFault> {
        Ok(())
    }
}

#[test]
#[ignore = "explicit native-only silence; requires parent-relayed final R480/2400 result"]
fn native_session_owner_480_2400_silence() {
    run_native_owner(false, false);
}

#[test]
#[ignore = "one enabled native-only zero composition; explicit parent authorization"]
fn native_session_owner_480_2400_enabled_eq_silence() {
    assert_eq!(
        std::env::var("KOUPHONIC_NATIVE_SESSION_OWNER_ENABLED_EQ").as_deref(),
        Ok("one-initial-live-b-v1")
    );
    run_native_owner(true, false);
}

#[test]
#[ignore = "explicit Application coordinator generation2 / native silence witness"]
fn native_application_generation2_promoted_b_and_stale_a_silence() {
    assert_eq!(
        std::env::var("KOUPHONIC_NATIVE_APPLICATION_EQ").as_deref(),
        Ok("generation2-b-stale-a-v1")
    );
    run_native_owner(true, true);
}

// Control-only fixture. No foreign Application/test constructors or R-private fields.
struct EnabledCase {
    port: t::dsp::Port,
    initial: contract::DspKey,
    live: contract::DspKey,
    b_key: contract::DspKey,
    old_view: Option<Arc<t::dsp::PreparationView>>,
    live_view: Option<Arc<t::dsp::PreparationView>>,
    pending: Option<Box<t::dsp::Prepared>>,
    b_numerical: Option<processing::eq::CompiledDsp>,
    facts: std::sync::Weak<source::DspFacts>,
    receipts: Vec<t::dsp::Receipt>,
    control: Vec<Value>,
    basis: Option<t::dsp::SourceBasis>,
    initial_applied: bool,
    live_applied: bool,
    sent: bool,
    b_sent: bool,
    b_commit: Option<contract::AcceptedOutputSpan>,
    b_retired: bool,
    owners_after_join: usize,
    finish_error: Option<String>,
}
fn eq_key(identity: pcm::Identity, revision: u64, total: u64) -> contract::DspKey {
    use crate::metadata::technical as tech;
    contract::DspKey {
        token: contract::OperationToken::new(revision).unwrap(),
        document_revision: contract::DocumentRevision::new(revision).unwrap(),
        profile_id: contract::ProfileId::new(1).unwrap(),
        profile_revision: contract::ProfileRevision::new(revision).unwrap(),
        dsp_revision: contract::DspRevision::new(revision).unwrap(),
        identity,
        source: contract::SourceVersion {
            object_key: contract::BoundedVec::new(vec![identity.segment as u8]).unwrap(),
            file_bytes: 256,
            modified_ns: 0,
            stream: tech::Stream {
                backend: tech::Backend::Symphonia,
                container: tech::Container::Wave,
                codec: tech::Codec::Pcm,
                profile: 1,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: 48000,
                channel_mask: 3,
                native: tech::Native::F64,
                total_kind: tech::TotalKind::Exact,
                total_frames: Some(total),
                trim: tech::Trim::None,
                timebase_num: 1,
                timebase_den: 48000,
                capability_revision: 1,
                spec_revision: 1,
            },
        },
        metadata_revision: std::num::NonZeroU64::new(identity.segment),
        header_policy: None,
        rate: 48000,
        layout: pcm::Layout::from_mask(3).unwrap(),
        precision: pcm::Precision::F64,
    }
}
fn intent(key: &contract::DspKey) -> contract::IntentStamp {
    contract::IntentStamp {
        revision: key.dsp_revision,
        document: key.document_revision,
        profile: key.profile_id,
        profile_revision: key.profile_revision,
        target: contract::TargetLoudness::default(),
    }
}
// Full immutable capture of this control's actual initial enabled profile.
// Numerical/native/source admission still comes from the existing real owners.
fn initial_processing_intent(key: &contract::DspKey) -> contract::ProcessingIntent {
    let mut document = contract::EqDocument::default();
    document.revision = key.document_revision;
    document.next_point_id = contract::PointId::new(2).unwrap();
    let mut profile = document.profiles.as_slice()[0].clone();
    assert_eq!(profile.id, key.profile_id);
    profile.revision = key.profile_revision;
    profile.enabled = true;
    profile.rg_mode = contract::ReplayGainMode::Disabled;
    profile.points = contract::BoundedVec::new(vec![contract::EqPoint {
        id: contract::PointId::new(1).unwrap(),
        frequency_hz: contract::FrequencyHz::new(1000.0).unwrap(),
        gain_db: contract::PointGainDb::new(6.0).unwrap(),
        q: contract::QualityFactor::new(1.0).unwrap(),
    }])
    .unwrap();
    document.profiles = contract::BoundedVec::new(vec![profile]).unwrap();
    let captured = contract::ProcessingIntent::capture(&document, key.dsp_revision).unwrap();
    assert_eq!(captured.stamp(), intent(key));
    captured
}
fn readiness(
    key: &contract::DspKey,
    compiled: &processing::eq::CompiledDsp,
    anchor: &contract::DspKey,
) -> contract::SuccessorDspReadiness {
    contract::SuccessorDspReadiness {
        source: key.source.clone(),
        identity: key.identity,
        metadata_revision: key.metadata_revision,
        header_policy: key.header_policy,
        running: contract::BoundedVec::new(vec![anchor.clone()]).unwrap(),
        latest_desired_revision: key.dsp_revision,
        target: contract::TargetLoudness::default(),
        eq_channels: compiled.eq_channels(),
        compatibility_revision: std::num::NonZeroU64::MIN,
    }
}
fn eq_compile(
    compiler: &mut processing::eq::DspCompiler,
    key: &contract::DspKey,
    db: f64,
) -> std::result::Result<processing::eq::CompiledDsp, String> {
    use processing::eq::*;
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 1000.0,
        gain_db: db,
        q: 1.0,
    }];
    let matrix = MatrixBasis::from_matrix(
        &pcm::Matrix::<f64>::new(key.layout, key.layout, pcm::IncludeLfe::Off)
            .map_err(|e| format!("matrix {e:?}"))?,
        48000,
        48000,
    )
    .map_err(|e| format!("basis {e:?}"))?;
    compiler
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands: &bands,
                    suppress_boosts: false,
                },
                gain: GainInput {
                    requested_db: 0.0,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: pcm::Precision::F64,
                matrix,
                basis: InputBasis {
                    source: key.identity.segment,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: 2400,
            },
            || false,
        )
        .map_err(|e| format!("compile {e:?}"))
}
impl EnabledCase {
    fn prepare(
        renderer: &mut t::Renderer,
        identity: pcm::Identity,
        spec: pcm::StreamSpec,
    ) -> std::result::Result<(Self, t::dsp::InitialDspSetup), String> {
        let initial = eq_key(identity, 1, spec.exact_presentation_total.unwrap());
        let live = eq_key(identity, 2, spec.exact_presentation_total.unwrap());
        let b_key = eq_key(
            pcm::Identity {
                source: 2,
                segment: 2,
                handoff_ticket: 2,
                ..identity
            },
            2,
            48000 * 8,
        );
        let mut compiler =
            processing::eq::DspCompiler::new(processing::eq::DspCompiler::CACHE_BYTES)
                .map_err(|e| format!("compiler {e:?}"))?;
        let old = eq_compile(&mut compiler, &initial, 6.0)?;
        let new = eq_compile(&mut compiler, &live, -3.0)?;
        let b = eq_compile(&mut compiler, &b_key, -3.0)?;
        let old_coefficients = old.coefficient_view().collect::<Vec<_>>();
        let new_coefficients = new.coefficient_view().collect::<Vec<_>>();
        if old_coefficients.len() != 1
            || new_coefficients.len() != 1
            || format!("{old_coefficients:?}") == format!("{new_coefficients:?}")
        {
            return Err("non-flat changed enabled coefficient fixture required".into());
        }
        let compiled_snapshot = json!({"event":"preStart_compile","initial_coefficients":format!("{old_coefficients:?}"),"live_coefficients":format!("{new_coefficients:?}"),"horizon":2400,"precision":"F64","enabled":true,"basis":"one selected ordinary predecessor, same profile, changed band gain"});
        let old_ready = readiness(&initial, &old, &initial);
        let new_ready = readiness(&live, &new, &initial);
        let mut a = t::dsp::Prepared::new(initial.clone(), old, old_ready)
            .map_err(|e| format!("initial descriptor {e:?}"))?;
        let av = a.preparation_view();
        a.require_ordinary_scalar_cost()
            .map_err(|e| format!("initial class {e:?}"))?;
        let mut c = t::dsp::Prepared::new(live.clone(), new, new_ready)
            .map_err(|e| format!("live descriptor {e:?}"))?;
        c.prepare_transition_from_view(&av)
            .map_err(|e| format!("transition {e:?}"))?;
        let witness = c
            .ordinary_scalar_cost_from_view(&av)
            .map_err(|e| format!("selected class {e:?}"))?;
        if witness.predecessor() != contract::DescriptorOwner::from_key(&initial)
            || witness.successor() != contract::DescriptorOwner::from_key(&live)
            || !witness.two_bank()
        {
            return Err("wrong selected ordinary transition witness".into());
        }
        c.require_ordinary_scalar_cost()
            .map_err(|e| format!("live class {e:?}"))?;
        let cv = c.preparation_view();
        let mut port = renderer
            .reserve_dsp(pcm::Precision::F64)
            .map_err(|e| format!("DSP reserve {e:?}"))?;
        port.install_initial_output(
            contract::OutputSetupIntent {
                revision: std::num::NonZeroU64::MIN,
                volume_sequence: 0,
                target: 1.0,
            },
            std::num::NonZeroU64::MIN,
            48000,
        )
        .map_err(|e| format!("initial output {e:?}"))?;
        port.install_initial_dsp_intent(intent(&initial))
            .map_err(|e| format!("initial intent {e:?}"))?;
        port.submit(a).map_err(|_| "initial submit".to_string())?;
        struct Allow;
        impl crate::decoder_provider::Authority for Allow {
            fn validate(&mut self, _: &t::worker::Segment) -> crate::decoder_provider::Result<()> {
                Ok(())
            }
        }
        let owner = source::Owner::new(
            Allow,
            crate::decoder_provider::OptionalRuntime::unavailable(
                "native enabled synthetic source; no runtime load",
            ),
        );
        let capture = owner
            .bind_loudness(
                1,
                contract::CapturedLoudness {
                    track: crate::query::TrackId::new(1).unwrap(),
                    source: initial.source.clone(),
                    metadata_revision: initial.metadata_revision,
                    availability: contract::LoudnessAvailability::Missing,
                    snapshot: None,
                },
            )
            .map_err(|e| format!("capture {e:?}"))?;
        let facts = Arc::new(source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: None,
            expected_runtime_policy: None,
        });
        let weak = Arc::downgrade(&facts);
        let setup = t::dsp::InitialDspSetup {
            intent: initial_processing_intent(&initial),
            facts,
            active_channels: 3,
        };
        Ok((
            Self {
                port,
                initial,
                live,
                b_key,
                old_view: Some(av),
                live_view: Some(cv),
                pending: Some(c),
                b_numerical: Some(b),
                facts: weak,
                receipts: Vec::with_capacity(32),
                control: {
                    let mut v = Vec::with_capacity(32);
                    v.push(compiled_snapshot);
                    v
                },
                basis: None,
                initial_applied: false,
                live_applied: false,
                sent: false,
                b_sent: false,
                b_commit: None,
                b_retired: false,
                owners_after_join: usize::MAX,
                finish_error: None,
            },
            setup,
        ))
    }
    fn drain(&mut self) -> std::result::Result<(), String> {
        while let Some(reply) = self.port.take_reply() {
            let r = reply.receipt;
            if self.receipts.len() == 32 {
                return Err("receipt diagnostic bound".into());
            }
            if r.state == contract::DspState::Applied {
                if r.revision == self.initial.dsp_revision {
                    self.initial_applied = true;
                }
                if r.revision == self.live.dsp_revision {
                    self.live_applied = true;
                }
            }
            if reply
                .retired
                .as_ref()
                .is_some_and(|p| p.key.dsp_revision == self.initial.dsp_revision)
            {
                self.old_view.take();
            }
            self.receipts.push(r);
            drop(reply);
        }
        while let Some(basis) = self.port.take_source_basis() {
            self.basis = Some(basis);
        }
        while self.port.take_output_reply().is_some() {}
        if let Some(r) = self.port.take_output_cost_refusal() {
            return Err(format!("unexpected output cost refusal {r}"));
        }
        while let Some(reply) = self.port.take_source_exchange_reply() {
            if self.control.len() == 32 {
                return Err("source control diagnostic bound".into());
            }
            self.control.push(json!({"event":"source_reply","request":format!("{:?}",reply.request()),"kind":format!("{:?}",reply.kind()),"returned":reply.returned_count()}));
            match reply.kind() {
                t::dsp::SourceReplyKind::Committed {
                    serial,
                    span,
                    owners,
                } => {
                    if serial.get() != 1
                        || !owners.contains(&Some(contract::DescriptorOwner::from_key(&self.live)))
                    {
                        return Err("wrong source committed serial/owner".into());
                    }
                    self.b_commit = Some(span);
                }
                t::dsp::SourceReplyKind::Retired {
                    output_epoch,
                    cleanup_safe,
                } => {
                    self.b_retired =
                        output_epoch.get() == 1 && cleanup_safe && reply.returned_count() > 0;
                }
                other => return Err(format!("unexpected source reply {other:?}")),
            }
            drop(reply);
        }
        Ok(())
    }
    fn poll(
        &mut self,
        started: bool,
        origin: &Instant,
        worker: &mut t::worker::Worker<ZeroProvider>,
        b_segment: &mut Option<t::worker::Segment>,
    ) -> std::result::Result<(), String> {
        self.drain()?;
        if started && self.initial_applied && !self.sent {
            if !self.port.ordinary_scalar_guard_active() {
                return Err("initial ordinary guard absent".into());
            }
            self.port
                .desire_intent(intent(&self.live))
                .map_err(|e| format!("live desire {e:?}"))?;
            self.port
                .submit(
                    self.pending
                        .take()
                        .ok_or("pending live descriptor absent")?,
                )
                .map_err(|_| "live submit refused".to_string())?;
            self.sent = true;
            self.control.push(json!({"event":"live_publish","elapsed_ns":origin.elapsed().as_nanos() as u64,"actual_started":started,"initial_Applied_seen":self.initial_applied,"initial_key":format!("{:?}",self.initial),"live_key":format!("{:?}",self.live),"test_only_ordinary_admission":true}));
        }
        if self.live_applied && !self.b_sent {
            if let Some(basis) = self.basis.filter(|b| {
                b.running[0] == Some(contract::DescriptorOwner::from_key(&self.live))
                    && b.running[1].is_none()
                    && b.pending.is_none()
            }) {
                let numerical = self.b_numerical.as_ref().ok_or("B numerical absent")?;
                let ready = readiness(&self.b_key, numerical, &self.live);
                let selection = contract::GainSelection {
                    requested_mode: contract::ReplayGainMode::Disabled,
                    availability: contract::GainAvailability::Disabled,
                    target: contract::TargetLoudness::default(),
                    selected: None,
                    preamp_branch: contract::PreampBranch::WithoutGain,
                    preamp_db: contract::PreampDb::new(0.0).unwrap(),
                    requested_db: 0.0,
                    diagnostics: contract::BoundedVec::new(vec![]).unwrap(),
                };
                let entry = t::dsp::SourceProfileEntry::prepare(
                    self.live_view.as_ref().ok_or("live view absent")?,
                    self.b_key.clone(),
                    selection,
                    ready,
                    numerical,
                )
                .map_err(|e| format!("B entry {e:?}"))?;
                let packet = t::dsp::SourceExchangePacket::prepare(
                    self.port
                        .reserve_source_exchange()
                        .map_err(|e| format!("B permit {e:?}"))?,
                    t::dsp::SourceExchangeRequest {
                        token: contract::OperationToken::new(101).unwrap(),
                        job: contract::CompileJobId::new(1).unwrap(),
                        serial: contract::SourceBindingSerial::new(1).unwrap(),
                    },
                    basis,
                    [Some(entry), None, None],
                    [None, None, None],
                )
                .map_err(|e| format!("B packet {e:?}"))?;
                packet
                    .ordinary_scalar_cost_class()
                    .map_err(|e| format!("B class {e:?}"))?;
                self.port
                    .submit_source_exchange(packet)
                    .map_err(|_| "B publication refused".to_string())?;
                worker
                    .next(b_segment.take().ok_or("B segment absent")?)
                    .map_err(|e| format!("B queue {e:?}"))?;
                self.b_sent = true;
                self.b_numerical.take();
                self.control.push(json!({"event":"B_publish_and_queue","elapsed_ns":origin.elapsed().as_nanos() as u64,"basis":format!("{basis:?}"),"B_key":format!("{:?}",self.b_key)}));
            }
        }
        Ok(())
    }
    fn finish(&mut self) -> Value {
        self.finish_error = self.drain().err();
        self.old_view.take();
        self.live_view.take();
        self.pending.take();
        self.b_numerical.take();
        self.owners_after_join = self.port.preparation_owners();
        json!({"drain_error":self.finish_error,"preparation_owners":self.owners_after_join,"initial_capture_released":self.facts.upgrade().is_none(),"B_packet_retired_cleanup_safe":self.b_retired})
    }
    fn summary(&self) -> Value {
        json!({"initial_key":format!("{:?}",self.initial),"live_key":format!("{:?}",self.live),"B_key":format!("{:?}",self.b_key),"initial_applied":self.initial_applied,"live_applied":self.live_applied,"live_sent":self.sent,"B_sent":self.b_sent,"B_committed":self.b_commit.map(|s|json!({"epoch":s.output_epoch.get(),"start":s.span.start,"frames":s.span.frames})),"B_retired":self.b_retired,"preparation_owners_after_join":self.owners_after_join,"receipts":self.receipts.iter().map(|r|json!({"token":r.token.get(),"revision":r.revision.get(),"identity":format!("{:?}",r.identity),"state":format!("{:?}",r.state),"span":r.span.map(|s|json!({"epoch":s.output_epoch.get(),"start":s.span.start,"frames":s.span.frames})),"reason":r.reason.map(|v|format!("{v:?}"))})).collect::<Vec<_>>(),"control":self.control,"compilation":"initial/live/B numerical compiled off render before Start; live publication after actual started+initialApplied; no Application compiler latency measured"})
    }
    fn assert_receipts(&self, trace: &Trace, final_boundary: Option<t::Boundary>, saw_b: bool) {
        assert!(self.finish_error.is_none());
        assert!(
            self.initial_applied
                && self.live_applied
                && self.sent
                && self.b_sent
                && self.b_retired
                && saw_b,
            "enabled composition/source lifecycle incomplete"
        );
        assert_eq!(self.owners_after_join, 0);
        assert!(self.facts.upgrade().is_none());
        let start = trace.events.iter().find(|e| e.kind == "start").unwrap();
        for (revision, before_start) in [(1, true), (2, false)] {
            let r = self
                .receipts
                .iter()
                .find(|r| r.state == contract::DspState::Applied && r.revision.get() == revision)
                .unwrap();
            assert_eq!(r.token.get(), revision);
            assert_eq!(r.identity, self.initial.identity);
            let span = r.span.unwrap();
            assert_eq!(span.output_epoch.get(), 1);
            assert!(span.span.frames > 0);
            assert!(
                native_contains(trace, span, |e| if before_start {
                    e.end <= start.begin
                } else {
                    e.begin >= start.end
                }),
                "Applied span lacks successful matching native write"
            );
        }
        let b = self.b_commit.unwrap();
        assert_eq!(b.span.start, 48001);
        assert!(native_contains(trace, b, |e| e.begin >= start.end));
        let boundary = final_boundary.unwrap();
        assert_eq!(boundary.from, self.initial.identity);
        assert_eq!(boundary.to, self.b_key.identity);
        assert!(boundary.interruption.is_none());
        assert!(!self.receipts.iter().any(|r| matches!(
            r.state,
            contract::DspState::Rejected | contract::DspState::Interrupted
        )));
    }
}
fn native_contains(
    trace: &Trace,
    span: contract::AcceptedOutputSpan,
    predicate: impl Fn(&Event) -> bool,
) -> bool {
    let mut accepted = 0;
    for e in &trace.events {
        if e.kind == "write_return" && e.error.is_none() {
            let begin = accepted;
            accepted += e.a;
            if predicate(e)
                && span.span.start >= begin
                && span.span.end().is_ok_and(|end| end <= accepted)
            {
                return true;
            }
        }
    }
    false
}

fn run_native_owner(enabled: bool, application: bool) {
    assert_eq!(
        std::env::var("KOUPHONIC_NATIVE_SESSION_OWNER_WITNESS").as_deref(),
        Ok(OPT_IN),
        "explicit test-only opt-in required; this does not enable a production gate"
    );
    let exe = std::env::current_exe().unwrap();
    let root = exe
        .parent()
        .unwrap()
        .join("data")
        .join(format!("native-session-owner-{}", std::process::id()));
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::create_dir(&root).expect("fresh executable-root witness directory required");
    let settings = AudioSettings::default();
    let layout = pcm::Layout::from_mask(3).unwrap();
    let spec = pcm::StreamSpec {
        rate: 48000,
        layout,
        native: pcm::NativeSample::F64,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(if enabled { 48001 } else { 48000 * 8 }),
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: pcm::Rational::new(1, 48000).unwrap(),
        revision: 1,
    };
    let identity = pcm::Identity {
        source: 1,
        stream: 0,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: settings.revision,
        segment: 1,
        handoff_ticket: 0,
    };
    let (factory, signals) = native::Factory::new(None, 1).unwrap();
    let cancel = Cancellation::new(1, signals);
    let (spec_send, spec_recv) = mpsc::sync_channel(1);
    spec_send.send(Ok(spec)).unwrap();
    drop(spec_send);
    let (plan_send, plan_recv) = mpsc::sync_channel(1);
    let (render_send, render_recv) = mpsc::sync_channel(1);
    let (cursors, mut observations) = RingBuffer::new(32);
    let (export_send, export_recv) = mpsc::sync_channel(1);
    let owner_cancel = cancel.clone();
    let native_started = Arc::new(AtomicBool::new(false));
    let owner_started = native_started.clone();
    let owner = thread::Builder::new()
        .name("eq-native-session-owner-witness".into())
        .spawn(move || {
            let state = AtomicU8::new(0);
            let gain = Level {
                gain: AtomicU64::new(1.0f64.to_bits()),
                muted: AtomicBool::new(false),
            };
            output_run(
                TraceFactory {
                    inner: factory,
                    export: export_send,
                },
                settings,
                &owner_cancel,
                spec_recv,
                plan_send,
                render_recv,
                cursors,
                &state,
                &owner_started,
                &gain,
            )
        })
        .unwrap();
    let mut sender = Some(render_send);
    let mut worker = None;
    let mut observation_count = 0u64;
    let mut worker_error = None;
    let mut worker_retire_error = None;
    let mut enabled_case = None;
    let mut application_case = None;
    let control_origin = Instant::now();
    let mut saw_b_cursor = false;
    let body = catch_unwind(AssertUnwindSafe(|| -> std::result::Result<(), String> {
        let plan = plan_recv
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| format!("plan receive {e:?}"))?
            .map_err(|e| format!("plan {e:?}"))?;
        let (writer, mut renderer, control) = t::transport(
            &plan.decision,
            t::Fence {
                epoch: 1,
                device: 1,
                session: 1,
                settings: settings.revision,
            },
            1200,
            plan.buffer_frames,
        )
        .map_err(|e| format!("transport {e:?}"))?;
        cancel
            .install(control)
            .map_err(|e| format!("install {e:?}"))?;
        let initial_dsp = if application {
            let mut b_spec = spec;
            b_spec.exact_presentation_total = Some(48000 * 8);
            let b_identity = pcm::Identity {
                source: 2,
                source_generation: 2,
                segment: 2,
                handoff_ticket: 2,
                ..identity
            };
            let a_ready = Ready {
                identity,
                spec,
                decision: plan.decision.clone(),
                period_frames: plan.period_frames,
                buffer_frames: plan.buffer_frames,
                boundary_trim_unknown: false,
                conversion: None,
                incarnation: None,
                dsp_facts: None,
            };
            let mut b_ready = a_ready.clone();
            b_ready.identity = b_identity;
            b_ready.spec = b_spec;
            let (case, setup) = crate::application::NativeApplicationCase::new(
                &mut renderer,
                a_ready,
                b_ready,
                ENDPOINT,
            );
            application_case = Some(case);
            Some(setup)
        } else if enabled {
            let (case, setup) = EnabledCase::prepare(&mut renderer, identity, spec)?;
            enabled_case = Some(case);
            Some(setup)
        } else {
            None
        };
        let mut b_spec = spec;
        b_spec.exact_presentation_total = Some(48000 * 8);
        let b_identity = pcm::Identity {
            source: 2,
            source_generation: if application {
                2
            } else {
                identity.source_generation
            },
            segment: 2,
            handoff_ticket: 2,
            ..identity
        };
        let mut b_segment = Some(t::worker::Segment {
            spec: b_spec,
            identity: b_identity,
            decision: plan.decision.clone(),
            membership_revision: 2,
            query_revision: 2,
            lossless_integer: false,
            decode_generation: 1,
        });
        let segment = t::worker::Segment {
            spec,
            identity,
            decision: plan.decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        };
        let mut w = t::worker::Worker::new(ZeroProvider, writer);
        w.set_period_guard(plan.period_frames)
            .map_err(|e| format!("period {e:?}"))?;
        w.expect_next();
        w.start(segment, None)
            .map_err(|e| format!("worker start {e:?}"))?;
        let clock = t::worker::Monotonic::default();
        let readiness = Instant::now();
        while w.writer().queued_slots() < 5 {
            w.pump(&clock).map_err(|e| format!("initial pump {e:?}"))?;
            if readiness.elapsed() > Duration::from_secs(2) {
                return Err("five-slot readiness deadline".into());
            }
        }
        worker = Some(w);
        sender
            .take()
            .unwrap()
            .send(RenderPacket {
                renderer: RendererOwner::new(renderer).map_err(|e| format!("Renderer owner {e:?}"))?,
                identity,
                ready: Arc::new(AtomicU8::new(1)),
                terminal_frame: Arc::new(AtomicU64::new(0)),
                initial_dsp,
                preparation_worker: Arc::new(std::sync::OnceLock::from(
                    worker
                        .as_ref()
                        .unwrap()
                        .incarnation()
                        .map_err(|e| format!("Original worker incarnation {e:?}"))?,
                )),
            })
            .map_err(|_| "render packet send".to_string())?;
        let deadline = Instant::now();
        while !owner.is_finished() && !cancel.requested() {
            if deadline.elapsed() > Duration::from_secs(8) {
                return Err(
                    "owner stop watchdog; cancellation requested, original join still required"
                        .into(),
                );
            }
            match worker.as_mut().unwrap().pump(&clock) {
                Ok(_) => {}
                Err(t::Error::Canceled) => break,
                Err(e) => {
                    worker_error = Some(e);
                    return Err(format!("pump {e:?}"));
                }
            }
            while let Ok(observation) = observations.pop() {
                observation_count += 1;
                saw_b_cursor |= observation.cursor.identity == Some(b_identity);
            }
            if let Some(case) = &mut enabled_case {
                case.poll(
                    native_started.load(Ordering::Acquire),
                    &control_origin,
                    worker.as_mut().unwrap(),
                    &mut b_segment,
                )?;
            }
            if let Some(case) = &mut application_case
                && case.poll(native_started.load(Ordering::Acquire), saw_b_cursor)
            {
                worker
                    .as_mut()
                    .unwrap()
                    .next(b_segment.take().ok_or("Application B segment absent")?)
                    .map_err(|e| format!("Application B queue {e:?}"))?;
            }
            thread::sleep(Duration::from_millis(1)); // feeder only, never render.
        }
        Ok(())
    }));
    let _ = cancel.request();
    drop(sender);
    drop(plan_recv);
    if let Some(w) = &mut worker {
        worker_retire_error = w.retire_canceled_source().err();
    }
    // Original handle is always joined after setup/body failures; no kill/retry.
    let joined = owner.join();
    while observations.pop().is_ok() {
        observation_count += 1;
    }
    let mut output = joined.ok();
    let source_return_error = output.as_mut().and_then(|o| {
        let safe = o.ack && o.fault.is_none();
        o.renderer
            .as_mut()
            .and_then(|r| r.finish_source_retirement(safe).err())
    });
    if let Some(w) = &mut worker {
        worker_retire_error = worker_retire_error.or_else(|| w.retire().err());
    }
    drop(worker);
    let final_boundary = output
        .as_ref()
        .and_then(|o| o.renderer.as_ref())
        .and_then(|r| r.boundary());
    // Normal output_run returns Renderer after native close. Retire its active
    // descriptor on this joined control owner, never on render or before join.
    if enabled {
        drop(output.as_mut().and_then(|o| o.renderer.take()));
    }
    let enabled_finish = enabled_case.as_mut().map(EnabledCase::finish);
    let trace = export_recv.try_recv().ok();
    let released = trace.as_ref().is_some_and(|t| t.close_error.is_none());
    let safe = output.as_ref().is_some_and(|o| o.ack && o.fault.is_none())
        && released
        && worker_retire_error.is_none()
        && source_return_error.is_none();
    let application_finish = application_case.as_mut().map(|case| {
        case.finish(
            output.is_some(),
            released,
            worker_retire_error.is_none() && source_return_error.is_none(),
            safe,
        )
    });
    let events=trace.as_ref().map(|v|v.events.iter().map(|e|json!({"kind":e.kind,"begin_ns":e.begin,"end_ns":e.end,"a":e.a,"b":e.b,"error":e.error.map(|x|format!("{x:?}"))})).collect::<Vec<_>>()).unwrap_or_default();
    let body_error = match body {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(_) => Some("main witness body panicked; original cleanup/join attempted".into()),
    };
    let output_fault = output
        .as_ref()
        .and_then(|o| o.fault.as_ref())
        .map(|e| format!("{e:?}"));
    let submissions = output.as_ref().map(|o| o.submissions);
    let result = json!({"application_control":application_case.as_ref().map(|c|c.summary()),"application_finish":application_finish,"scope":if enabled {"actual Session enabled one-band initial/live/settled B zero composition; test-only ordinary admission; no global gate"}else{"actual Session output_run unity/no profile DSP; no production admission"},"enabled_eq":enabled,"enabled_control":enabled_case.as_ref().map(EnabledCase::summary),"enabled_finish":enabled_finish,"saw_b_cursor":saw_b_cursor,"final_boundary":final_boundary.map(|v|format!("{v:?}")), "pid":std::process::id(),"native_runs":1,"body_error":body_error,"worker_error":worker_error.map(|e|format!("{e:?}")),"worker_retire_error":worker_retire_error.map(|e|format!("{e:?}")),"source_return_error":source_return_error.map(|e|format!("{e:?}")),"output_fault":output_fault,"original_output_joined":true,"output_panicked":output.is_none(),"ack":output.as_ref().is_some_and(|o|o.ack),"observation_count":observation_count,"submissions":submissions.map(|s|json!({"content":s.content,"silence":s.silence,"starvation":s.starvation,"padding":s.padding})),"trace":trace.as_ref().map(|v|json!({"before":v.before,"after":v.after,"ready":v.ready,"open_error":v.open_error,"close_error":v.close_error.map(|e|format!("{e:?}")),"overflow":v.overflow,"accepted_frames":v.accepted_frames,"accepted_writes":v.accepted_writes,"start_ok":v.start_ok})),"events":events,"limitations":["write-return brackets internal padding/copy/ReleaseBuffer; exact inner query and release timestamp unavailable","per-call content/starvation attribution unavailable; original OutputExit submissions bind totals","false wait conflates control/timeout","current-engine query is auxiliary client, same owner thread","one labelled diagnostic padding query before Start","no clock-ledger value is refill slack; no hard-real-time or glitch-absence claim","direct Session test fixture, not authenticated Application or compiler command latency"]});
    fs::write(
        root.join("RESULT.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    println!(
        "NATIVE_SESSION_OWNER_RESULT {}",
        root.join("RESULT.json").display()
    );
    assert!(body_error.is_none(), "body failure; retained RESULT.json");
    assert!(
        output.is_some() && output_fault.is_none(),
        "output failure; retained RESULT.json"
    );
    assert!(
        worker_error.is_none() && worker_retire_error.is_none() && source_return_error.is_none(),
        "worker cleanup failure"
    );
    let trace = trace.expect("closed native owner trace missing");
    assert!(
        !trace.overflow
            && trace.open_error.is_none()
            && trace.close_error.is_none()
            && trace.start_ok,
        "native trace refusal/error"
    );
    assert!(
        trace.events.iter().all(|e| e.error.is_none()),
        "native method error retained"
    );
    let output = output.unwrap();
    if let Some(case) = &enabled_case {
        case.assert_receipts(&trace, final_boundary, saw_b_cursor);
    }
    if let Some(case) = &application_case {
        case.assert_complete();
        for span in case.spans() {
            assert!(
                native_contains(&trace, span, |_| true),
                "Application Applied lacks native write"
            );
        }
        assert!(saw_b_cursor);
        assert_eq!(final_boundary.unwrap().to.source_generation, 2);
        assert_eq!(final_boundary.unwrap().to.session, 1);
    }
    assert!(output.ack);
    assert_eq!(output.submissions.silence, 0);
    assert_eq!(output.submissions.starvation, 0);
    assert_eq!(trace.accepted_frames, output.submissions.content);
    let write = trace
        .events
        .iter()
        .find(|e| e.kind == "write_return")
        .unwrap();
    let start = trace.events.iter().find(|e| e.kind == "start").unwrap();
    assert_eq!(write.a, 2400);
    assert!(write.end <= start.begin);
    assert!(
        trace
            .events
            .iter()
            .any(|e| e.kind == "diagnostic_prefill_padding" && e.a == 2400)
    );
    assert!(
        trace
            .after
            .get("volume")
            .and_then(Value::as_f64)
            .is_some_and(|v| (v - 0.02).abs() < 0.000001),
        "post-close volume/endpoint observation unavailable"
    );
}

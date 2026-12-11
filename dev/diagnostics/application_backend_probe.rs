//! GPL-3.0-only. Isolated process consumes actual application provider code.
//! No UI/device/settings/DB. This is not a replacement for main-executable gates.
use kouphonic::{
    decoder_core, decoder_provider as bridge, import_source, pcm,
    playback::{output_policy as policy, typed_transport as t},
    processing,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use t::worker::{ChunkConsumer, Provider, ReadStatus, SourceFence};
struct GateState {
    allowed: Cell<bool>,
    revoke_next: Cell<bool>,
    cancel_final_check: Cell<bool>,
    calls: Cell<usize>,
    control: RefCell<Option<Arc<t::Control>>>,
}
impl GateState {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            allowed: Cell::new(true),
            revoke_next: Cell::new(false),
            cancel_final_check: Cell::new(false),
            calls: Cell::new(0),
            control: RefCell::new(None),
        })
    }
}
struct Gate(Rc<GateState>);
impl bridge::Authority for Gate {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        if !self.0.allowed.get() {
            return Err(bridge::Error {
                fault: t::SourceFault::SourceChanged,
                diagnostic: bridge::Diagnostic {
                    cause: bridge::Cause::Stale,
                    os_code: None,
                    detail: "Diagnostic authority revoked".into(),
                },
            });
        }
        if self.0.revoke_next.replace(false) {
            self.0.allowed.set(false);
        }
        if self.0.cancel_final_check.get() {
            let calls = self.0.calls.get() + 1;
            self.0.calls.set(calls);
            if calls == 2 {
                self.0
                    .control
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .request(3)
                    .unwrap();
            }
        }
        Ok(())
    }
}
struct Sink {
    pipeline: processing::Pipeline,
    pool: pcm::BlockPool,
    scratch: Vec<f64>,
    hash: u64,
    frames: u64,
    captured: Vec<f64>,
}
impl Sink {
    fn drain(&mut self) -> Result<(), String> {
        loop {
            let token = self
                .pool
                .checkout(pcm::Representation::F64)
                .map_err(|e| format!("{e:?}"))?;
            let published = self
                .pipeline
                .publish(&mut self.pool, &token)
                .map_err(|e| format!("{e:?}"))?;
            let Some(meta) = published else {
                self.pool.recycle(&token).map_err(|e| format!("{e:?}"))?;
                break;
            };
            let n = meta.frames * meta.layout.channels();
            if let pcm::PreparedView::F64(view) = self
                .pool
                .prepared(&token, meta.identity)
                .map_err(|e| format!("{e:?}"))?
                .samples()
                .map_err(|e| format!("{e:?}"))?
            {
                view.copy_interleaved(&mut self.scratch[..n])
                    .map_err(|e| format!("{e:?}"))?;
            } else {
                return Err("Wrong prepared precision".into());
            }
            if self.captured.len() + n > 5_000_000 {
                return Err("Candidate PCM capture bound".into());
            }
            self.captured.extend_from_slice(&self.scratch[..n]);
            for value in &self.scratch[..n] {
                for byte in value.to_le_bytes() {
                    self.hash = (self.hash ^ u64::from(byte)).wrapping_mul(1099511628211);
                }
            }
            self.frames += meta.frames as u64;
            self.pool.recycle(&token).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }
}
impl ChunkConsumer for Sink {
    fn push(&mut self, i: processing::Input<'_>) -> t::Result<()> {
        self.pipeline.push(i).map_err(t::Error::Processing)?;
        self.drain().map_err(|_| t::Error::Invariant)
    }
}
fn run(runtime: Arc<bridge::OptionalRuntime>) -> Result<serde_json::Value, String> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1).map(String::as_str) == Some("--imports") {
        let bytes = std::fs::read(std::env::current_exe().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let image = kouphonic_ffmpeg_host::pe::inspect(&bytes)?;
        return Ok(
            serde_json::json!({"runtime_available":runtime.available(),"imports":image.imports}),
        );
    }
    let Some(path) = args.get(1) else {
        return Ok(
            serde_json::json!({"runtime_available":runtime.available(),"mask":runtime.production_mask(),"set":runtime.set_id(),"reason":runtime.unavailable_reason()}),
        );
    };
    let contract = args.get(2).and_then(|s| s.strip_prefix("--contract="));
    let anchor = args
        .get(2)
        .filter(|_| contract.is_none())
        .map(|x| x.parse::<u64>().map_err(|e| e.to_string()))
        .transpose()?;
    let gate = GateState::new();
    let mut provider = bridge::DecoderProvider::with_runtime(Gate(gate.clone()), runtime.clone());
    let inspection = provider
        .inspect(
            import_source::identify(std::path::Path::new(path)).map_err(|e| e.to_string())?,
            decoder_core::Cancellation::default(),
        )
        .map_err(|e| format!("{:?}: {}", e.fault, e.diagnostic.detail))?;
    let spec = inspection.spec().ok_or("No admitted technical spec")?;
    let backend = format!("{:?}", inspection.availability());
    let facts = inspection.optional_technical();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "synthetic-no-device".into(),
            generation: 1,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences {
            precision: pcm::PrecisionPolicy::ForceF64,
            ..Default::default()
        },
        policy::Tuple::new(
            spec.rate,
            spec.layout.mask(),
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .map_err(|e| format!("{e:?}"))?
        .wire(),
    )
    .map_err(|e| format!("{e:?}"))?;
    let segment = provider
        .register(
            inspection,
            bridge::Stamp {
                source_generation: 1,
                session: 1,
                output_epoch: 2,
                device_generation: 1,
                settings_revision: 1,
                track_segment: 1,
                handoff_ticket: 0,
                decode_generation: 47,
                membership_revision: 1,
                query_revision: 1,
            },
            decision,
        )
        .map_err(|e| e.diagnostic.detail)?;
    let (_, renderer, control) = t::transport(
        &segment.decision,
        t::Fence {
            epoch: 2,
            device: 1,
            session: 1,
            settings: 1,
        },
        128,
        128,
    )
    .map_err(|e| format!("{e:?}"))?;
    let mut config = processing::ConversionConfig {
        source: spec,
        identity: segment.identity,
        output_rate: spec.rate,
        output_layout: spec.layout,
        encoding: pcm::Encoding::Float64,
        precision: pcm::PrecisionPolicy::ForceF64,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: segment.lossless_integer,
        ordinary_eq: false,
        phase: Default::default(),
        slot_frames: 128,
        native_period_frames: 128,
    };
    if anchor.is_some() {
        config.identity.output_epoch = 1;
    }
    let plan = processing::Plan::new(config).map_err(|e| format!("{e:?}"))?;
    let pool = pcm::BlockPool::new(plan.pool_plan()).map_err(|e| format!("{e:?}"))?;
    let mut pipeline = processing::Pipeline::new(plan).map_err(|e| format!("{e:?}"))?;
    let mut source = provider
        .open(&segment, control.cancellation(2))
        .map_err(|e| format!("{e:?}"))?;
    let fence = SourceFence {
        identity: segment.identity,
        decode_generation: 47,
    };
    *gate.control.borrow_mut() = Some(control.clone());
    if let Some(mode) = contract {
        struct CountSink {
            gate: Rc<GateState>,
            mode: String,
            calls: usize,
        }
        impl ChunkConsumer for CountSink {
            fn push(&mut self, _: processing::Input<'_>) -> t::Result<()> {
                self.calls += 1;
                if self.mode == "revoke-after-callback" {
                    self.gate.allowed.set(false);
                }
                if self.mode == "reject-consumer" {
                    Err(t::Error::Invariant)
                } else {
                    Ok(())
                }
            }
        }
        let mut count = CountSink {
            gate: gate.clone(),
            mode: mode.into(),
            calls: 0,
        };
        let expected = match mode {
            "cancel-first-read" => {
                control.request(3).map_err(|e| format!("{e:?}"))?;
                t::SourceFault::Canceled
            }
            "revoke-first-read" => {
                gate.allowed.set(false);
                t::SourceFault::SourceChanged
            }
            "revoke-initial-seek" => {
                gate.revoke_next.set(true);
                t::SourceFault::SourceChanged
            }
            "cancel-final-seek-check" => {
                gate.cancel_final_check.set(true);
                t::SourceFault::Canceled
            }
            "reject-consumer" | "revoke-after-callback" => t::SourceFault::Internal,
            "retire-permit" => t::SourceFault::ResourceLimit,
            _ => return Err("Unknown diagnostic contract".into()),
        };
        if mode == "retire-permit" {
            if !matches!(
                provider.open(&segment, control.cancellation(2)),
                Err(t::SourceFault::ResourceLimit)
            ) {
                return Err("Concurrent source admitted".into());
            }
            source.retire().map_err(|e| format!("{e:?}"))?;
            if !matches!(
                provider.open(&segment, control.cancellation(2)),
                Err(t::SourceFault::ResourceLimit)
            ) {
                return Err("Permit released before actual Source destruction".into());
            }
        } else {
            if mode.ends_with("seek") || mode == "cancel-final-seek-check" {
                if source.seek(fence, 1) != Err(expected) {
                    return Err("Seek success escaped final fence".into());
                }
            } else {
                let first = source.consume(fence, &mut count);
                let matches = match first {
                    Err(t::worker::ReadFailure::Consumer(t::Error::Invariant)) => {
                        mode == "reject-consumer"
                    }
                    Err(t::worker::ReadFailure::Source(e)) => {
                        e == expected
                            || (mode == "revoke-after-callback"
                                && e == t::SourceFault::SourceChanged)
                    }
                    _ => false,
                };
                if !matches {
                    return Err("First failure lost its original class".into());
                }
            }
            gate.allowed.set(true);
            gate.cancel_final_check.set(false);
            if source.consume(fence, &mut count).is_ok() {
                return Err("Failed source resumed".into());
            }
            let expected_calls =
                usize::from(matches!(mode, "reject-consumer" | "revoke-after-callback"));
            if count.calls != expected_calls
                || provider.completion(segment.identity).is_some()
                || provider.optional_completion(segment.identity).is_some()
            {
                return Err("PCM replay or false terminal publication".into());
            }
        }
        source.retire().map_err(|e| format!("{e:?}"))?;
        drop(source);
        if mode == "retire-permit" {
            let mut replacement = provider
                .open(&segment, control.cancellation(2))
                .map_err(|e| format!("{e:?}"))?;
            replacement.retire().map_err(|e| format!("{e:?}"))?;
            drop(replacement);
        }
        provider
            .unregister(segment.identity)
            .map_err(|e| e.diagnostic.detail)?;
        return Ok(
            serde_json::json!({"contract":mode,"status":"PASS","sink_calls":count.calls,"runtime_available":runtime.available()}),
        );
    }
    if let Some(target) = anchor {
        if spec
            .exact_presentation_total
            .is_some_and(|end| target > end)
        {
            source.seek(fence, target).map_err(|e| format!("{e:?}"))?;
            return Err("Out-of-range provider seek unexpectedly succeeded".into());
        }
        let seek = pipeline
            .reset_seek(segment.identity, target)
            .map_err(|e| format!("{e:?}"))?;
        source
            .seek(fence, seek.source_anchor)
            .map_err(|e| format!("{e:?}"))?;
    }
    let mut sink = Sink {
        pipeline,
        pool,
        scratch: vec![0.0; 512 * spec.layout.channels()],
        hash: 14695981039346656037,
        frames: 0,
        captured: Vec::new(),
    };
    let end = loop {
        match source
            .consume(fence, &mut sink)
            .map_err(|e| format!("{e:?}; {:?}", provider.diagnostic(segment.identity)))?
        {
            ReadStatus::Chunk => (),
            ReadStatus::VerifiedEnd { source_end } => break source_end,
        }
    };
    let mut drained = false;
    for _ in 0..33 {
        let done = sink
            .pipeline
            .finish_after_verified_eof(segment.identity, end)
            .map_err(|e| format!("{e:?}"))?;
        sink.drain()?;
        if done {
            drained = true;
            break;
        }
    }
    if !drained {
        return Err("Processing tail exceeded the bounded drain control".into());
    }
    let terminal = provider
        .completion(segment.identity)
        .ok_or("No terminal verification")?;
    let native_terminal = provider.optional_completion(segment.identity);
    source.retire().map_err(|e| format!("{e:?}"))?;
    drop(source);
    provider
        .unregister(segment.identity)
        .map_err(|e| e.diagnostic.detail)?;
    drop(renderer);
    let expected_path = args
        .get(3)
        .filter(|_| contract.is_none())
        .ok_or("Candidate requires complete F64 oracle")?;
    let expected = std::fs::read(expected_path).map_err(|e| e.to_string())?;
    let actual: Vec<u8> = sink.captured.iter().flat_map(|v| v.to_le_bytes()).collect();
    if actual != expected {
        return Err("Full provider F64 PCM differs from exact native-F32 widening".into());
    }
    Ok(
        serde_json::json!({"runtime_available":runtime.available(),"mask":runtime.production_mask(),"backend":backend,"native":format!("{:?}",spec.native),"processing":"F64","channels":spec.layout.channels(),"sample_rate":spec.rate,"frames":sink.frames,"absolute_end":end,"full_f64_oracle_match":true,"fnv1a_f64":format!("{:016X}",sink.hash),"verification":format!("{:?}",terminal.verification),"stream_index":facts.map(|f|f.stream_index),"initial_trim_known":facts.map(|f|f.trim_known),"terminal_trim_known":native_terminal.map(|f|f.trim_known),"initial_exact_total":spec.exact_presentation_total,"native_terminal":format!("{native_terminal:?}")}),
    )
}
fn accounting_only() -> Result<serde_json::Value, String> {
    if std::env::args_os().count() != 2 {
        return Err("Accounting-only mode accepts no media path or extra arguments".into());
    }
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .map_err(|e| format!("{e:?}"))?;
    let rows = [pcm::Precision::F32, pcm::Precision::F64]
        .into_iter()
        .map(|precision| {
            // Actual reserve_dsp input is buffer_frames, not service period frames.
            t::dsp::Facade::requested_resource_accounting(tuple, 2400, precision, 19200)
                .map_err(|e| format!("{e:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(serde_json::json!({"schema":"eq-requested-accounting-v1",
        "layout_graph":if cfg!(test) {"test"} else {"normal"},
        "i":kouphonic::application::Application::eq_requested_resource_accounting(),"r":rows,
        "period_frames_context":480,"buffer_frames":2400,
        "scope":"Accounting-only. No optional-runtime initialization, workers, COM/audio, settings, DB, source open or production admission. Requested bytes, stacks and process residency are distinct."}))
}

fn main() {
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--eq-resource-accounting"))
    {
        match accounting_only() {
            Ok(value) => println!("{value}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(2);
            }
        }
        return;
    }
    // This target is executed only after its exact PE imports have been audited.
    // No worker, COM or third-party loader precedes this original startup owner.
    let runtime = unsafe { bridge::OptionalRuntime::initialize_startup() };
    match run(runtime) {
        Ok(value) => println!("{value}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}

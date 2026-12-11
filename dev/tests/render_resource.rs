// GPL-3.0-only. Manually selected optimized R/P resource probe; synthetic PCM.
// Existing numerical correctness/oracles remain separate and are not rerun here.
use super::*;
use serde_json::{Value, json};
use std::time::Instant;
#[path = "render_live_admission.rs"]
mod live_admission;
#[path = "render_resource_memory.rs"]
mod memory;
#[path = "render_positive.rs"]
mod positive;
#[path = "render_replay_pacing.rs"]
mod replay_pacing;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    fn VirtualQuery(
        address: *const std::ffi::c_void,
        information: *mut MemoryInfo,
        length: usize,
    ) -> usize;
}
// x64 MEMORY_BASIC_INFORMATION layout from the pinned windows-sys0.61.2
// source. The root dependency does not enable its Memory namespace; no feature
// or dependency change is needed for this read-only test FFI.
#[repr(C)]
struct MemoryInfo {
    base: *mut std::ffi::c_void,
    allocation_base: *mut std::ffi::c_void,
    allocation_protect: u32,
    partition: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}
fn query(address: usize) -> MemoryInfo {
    let mut information = std::mem::MaybeUninit::<MemoryInfo>::zeroed();
    // SAFETY: Query does not dereference the specified address; its output is a
    // correctly sized x64 Windows record containing only integer/pointer fields.
    let bytes = unsafe {
        VirtualQuery(
            address as *const _,
            information.as_mut_ptr(),
            std::mem::size_of::<MemoryInfo>(),
        )
    };
    assert_eq!(bytes, std::mem::size_of::<MemoryInfo>());
    unsafe { information.assume_init() }
}
#[derive(Clone, Copy)]
struct StackSample {
    reserved: usize,
    committed: usize,
    guard: usize,
    regions: usize,
    reported: usize,
}
fn stack_raw() -> StackSample {
    let (mut low, mut high) = (0, 0);
    // SAFETY: Windows writes the calling thread's stack bounds into two locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let marker = 0usize;
    let region = query(&marker as *const _ as usize);
    let base = region.allocation_base as usize;
    let mut at = base;
    let (mut committed, mut guard, mut regions) = (0, 0, 0);
    while at < high {
        let region = query(at);
        assert_eq!(region.allocation_base as usize, base);
        let end = (region.base as usize + region.region_size).min(high);
        assert!(end > at);
        if region.state == 0x1000 {
            committed += end - at;
            if region.protect & 0x100 != 0 {
                guard += end - at;
            }
        }
        regions += 1;
        at = end;
    }
    StackSample {
        reserved: high - base,
        committed,
        guard,
        regions,
        reported: high - low,
    }
}
impl StackSample {
    fn value(self) -> Value {
        json!({"reserved_bytes":self.reserved,"committed_bytes":self.committed,"guard_bytes":self.guard,"regions":self.regions,"api_reported_extent_bytes":self.reported,
        "meaning":"Read-only VirtualQuery of this original thread's own stack allocation after work; committed pages are a conservative page-granular high-water observation including probe/closure frames, not exact deepest written byte"})
    }
}
fn stack() -> Value {
    stack_raw().value()
}

#[derive(Clone, Copy, Debug)]
struct Config {
    rate: u32,
    mask: u32,
    precision: pcm::Precision,
    frames: usize,
    slow: bool,
    integer: bool,
    encoding: pcm::Encoding,
}
fn matrix(config: Config) -> MatrixBasis {
    let layout = pcm::Layout::from_mask(config.mask).unwrap();
    match config.precision {
        pcm::Precision::F32 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f32>::new(layout, layout, pcm::IncludeLfe::On).unwrap(),
            config.rate,
            config.rate,
        )
        .unwrap(),
        pcm::Precision::F64 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::On).unwrap(),
            config.rate,
            config.rate,
        )
        .unwrap(),
    }
}
fn bands(config: Config, profile: u64) -> [BandSpec; 32] {
    std::array::from_fn(|i| BandSpec {
        id: (i + 1) as u64,
        frequency_hz: if config.slow {
            20.0 + i as f64 + (profile - 1) as f64 * 0.125
        } else {
            (config.rate as f64 * 0.35).min(18000.0)
                * (0.25 + 0.75 * i as f64 / 31.0)
                * (1.0 + (profile - 1) as f64 * 0.001)
        },
        gain_db: if config.slow {
            24.0
        } else {
            -0.25 - profile as f64 * 0.01
        },
        q: if config.slow { 20.0 } else { 2.0 },
    })
}
fn resource_key(config: Config, segment: u64, revision: u64) -> DspKey {
    let mut k = key(segment, revision, config.precision);
    k.rate = config.rate;
    k.layout = pcm::Layout::from_mask(config.mask).unwrap();
    k.source.object_key = BoundedVec::new(vec![segment as u8; MAX_OBJECT_KEY_BYTES]).unwrap();
    k.source.stream.sample_rate = config.rate;
    k.source.stream.channel_mask = config.mask;
    k.source.stream.total_kind = tech::TotalKind::Unknown;
    k.source.stream.total_frames = None;
    k.source.stream.timebase_den = u64::from(config.rate);
    k.source.stream.native = if config.integer {
        tech::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: if config.precision == pcm::Precision::F32 {
                24
            } else {
                32
            },
        }
    } else if config.precision == pcm::Precision::F32 {
        tech::Native::F32
    } else {
        tech::Native::F64
    };
    k
}
fn compiled(
    compiler: &mut DspCompiler,
    config: Config,
    key: &DspKey,
    profile: u64,
    gain: f64,
) -> Result<CompiledDsp> {
    compiler
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands: &bands(config, profile),
                    suppress_boosts: config.slow,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: config.rate,
                precision: config.precision,
                matrix: matrix(config),
                basis: InputBasis {
                    source: key.identity.segment,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: 256,
            },
            || false,
        )
        .map_err(Error::Dsp)
}
fn ready(key: &DspKey, dsp: &CompiledDsp, running: Vec<DspKey>) -> SuccessorDspReadiness {
    SuccessorDspReadiness {
        source: key.source.clone(),
        identity: key.identity,
        metadata_revision: key.metadata_revision,
        header_policy: key.header_policy,
        running: BoundedVec::new(running).unwrap(),
        latest_desired_revision: key.dsp_revision,
        target: TargetLoudness::default(),
        eq_channels: dsp.eq_channels(),
        compatibility_revision: std::num::NonZeroU64::MIN,
    }
}
fn prepared_resource(
    compiler: &mut DspCompiler,
    config: Config,
    revision: u64,
) -> Result<Box<Prepared>> {
    let key = resource_key(config, 1, revision);
    let dsp = compiled(compiler, config, &key, revision, 0.0)?;
    let ready = ready(&key, &dsp, vec![key.clone()]);
    Prepared::new(key, dsp, ready)
}
struct Endpoint {
    frames: u64,
    writes: u64,
    checksum: u64,
    rate: u32,
}
impl Device for Endpoint {
    fn clock(&mut self) -> Result<(u64, u64)> {
        Ok((self.frames, u64::from(self.rate)))
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> Result<()> {
        positive::native_rounding::observe_write(bytes);
        self.frames += n as u64;
        self.writes += 1;
        std::hint::black_box(bytes);
        self.checksum ^= bytes.first().copied().unwrap_or(0) as u64;
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
struct Graph {
    unqualified_probe: bool,
    config: Config,
    writer: Writer,
    renderer: Renderer,
    port: Port,
    output: Endpoint,
    compiler: DspCompiler,
    views: [Option<Arc<PreparationView>>; 3],
    at: u64,
    prepared_ready_at: Option<Instant>,
}
impl Graph {
    fn new(config: Config) -> Result<Self> {
        Self::new_inner(config, true)
    }
    fn new_enforcing_live_policy(config: Config) -> Result<Self> {
        Self::new_inner(config, false)
    }
    fn new_inner(config: Config, probe: bool) -> Result<Self> {
        // Historical resource/pacing diagnostics deliberately execute work
        // that product policy now refuses. No production bypass exists.
        let tuple = Tuple::new(
            config.rate,
            config.mask,
            config.encoding,
            crate::playback::output_policy::HeaderForm::Extensible,
        )
        .map_err(|_| Error::IncompatibleTuple)?;
        let mut preferences = Preferences::default();
        preferences.include_lfe = pcm::IncludeLfe::On;
        let decision = crate::playback::output_policy::shared_decision(
            EndpointKey {
                id: "R resource fake; no endpoint".into(),
                generation: 1,
            },
            crate::playback::output_policy::Source {
                rate: config.rate,
                layout: tuple.layout(),
                native: if config.integer {
                    pcm::NativeSample::Integer(
                        pcm::IntegerSpec::new(
                            32,
                            if config.precision == pcm::Precision::F32 {
                                24
                            } else {
                                32
                            },
                            true,
                            pcm::Alignment::Left,
                        )
                        .unwrap(),
                    )
                } else if config.precision == pcm::Precision::F32 {
                    pcm::NativeSample::F32
                } else {
                    pcm::NativeSample::F64
                },
            },
            preferences,
            tuple.wire(),
        )
        .map_err(|_| Error::IncompatibleTuple)?;
        if decision.processing_precision != config.precision {
            return Err(Error::IncompatibleTuple);
        }
        let (writer, mut renderer, _) = transport(
            &decision,
            Fence {
                epoch: 1,
                device: 1,
                session: 1,
                settings: 1,
            },
            positive::native_rounding::slot_frames(config.frames.min(256)),
            config.frames.max(256),
        )?;
        let mut port = renderer.reserve_dsp(config.precision)?;
        port.install_initial_output(
            OutputSetupIntent {
                revision: std::num::NonZeroU64::MIN,
                volume_sequence: 0,
                target: 0.5,
            },
            std::num::NonZeroU64::MIN,
            config.rate,
        )?;
        let mut graph = Self {
            unqualified_probe: probe,
            config,
            writer,
            renderer,
            port,
            output: Endpoint {
                frames: 0,
                writes: 0,
                checksum: 0,
                rate: config.rate,
            },
            compiler: DspCompiler::new(DspCompiler::CACHE_BYTES).map_err(Error::Dsp)?,
            views: [const { None }; 3],
            at: 0,
            prepared_ready_at: None,
        };
        // Prepare all eight real slot specializations off render before the
        // allocation observer for service starts. No widening on f32 render.
        let rep = match (config.integer, config.precision) {
            (true, pcm::Precision::F32) => pcm::Representation::I32 { valid_bits: 24 },
            (true, pcm::Precision::F64) => pcm::Representation::I32 { valid_bits: 32 },
            (false, pcm::Precision::F32) => pcm::Representation::F32,
            (false, pcm::Precision::F64) => pcm::Representation::F64,
        };
        let samples = graph.writer.limits.slot_frames * tuple.layout().channels();
        let mut slots = Vec::with_capacity(8);
        for _ in 0..8 {
            let mut slot = graph.writer.returned.pop().unwrap();
            slot.prepare_data(rep, samples)?;
            slots.push(slot);
        }
        for slot in slots {
            graph
                .renderer
                .returned
                .push(slot)
                .unwrap_or_else(|_| panic!("slot return"));
        }
        Ok(graph)
    }
    fn publish(&mut self, segment: u64, n: usize) {
        let channels = self.config.mask.count_ones() as usize;
        let mut done = 0;
        while done < n {
            let part = (n - done).min(self.writer.limits.slot_frames);
            let mut slot = self.writer.returned.pop().unwrap();
            let value = if self.config.slow { 1e-100 } else { 0.001 };
            match &mut slot.data {
                Data::F32(v) => v[..part * channels].fill(value as f32),
                Data::F64(v) => v[..part * channels].fill(value),
                Data::I32(v) => v[..part * channels].fill(0x20000000),
                _ => panic!(),
            }
            let start = self.at + done as u64;
            slot.meta = Some(pcm::BlockMeta {
                identity: identity(segment),
                layout: self.writer.tuple.layout(),
                rate: self.config.rate,
                frames: part,
                presentation: pcm::FrameSpan {
                    start,
                    frames: part as u64,
                },
                output_span: pcm::FrameSpan {
                    start,
                    frames: part as u64,
                },
                source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
                output_phase: pcm::Fraction::ZERO,
                active_channels: self.config.mask,
            });
            // Channel masks in PCM metadata are bit positions within a layout,
            // unlike the speaker-position mask in Config.
            slot.meta.as_mut().unwrap().active_channels = (1u32 << channels) - 1;
            positive::native_rounding::fill_at_publication(&mut slot.data, part * channels);
            assert!(self.writer.ready.push(slot).is_ok());
            done += part;
        }
    }
    #[inline(never)]
    fn service(&mut self, segment: u64, n: usize) -> Result<u64> {
        self.publish(segment, n);
        let _scope = self.unqualified_probe.then(live_probe::Scope::enter);
        let started = Instant::now();
        let result = crate::playback::pcm::assert_no_heap(|| {
            self.renderer.service(&mut self.output, n, unity())
        });
        let nanos = started.elapsed().as_nanos() as u64;
        result?;
        self.at += n as u64;
        Ok(nanos)
    }
    fn submit(&mut self, mut prepared: Box<Prepared>, index: usize) -> Result<()> {
        if index > 0 {
            prepared.readiness.running = BoundedVec::new(
                self.views
                    .iter()
                    .flatten()
                    .map(|v| v.key().clone())
                    .collect(),
            )
            .unwrap();
            for previous in self.views.iter().flatten().take(2) {
                prepared.prepare_transition_from_view(previous)?;
            }
        }
        if positive::native_rounding::guard_requested() {
            for previous in self.views.iter().flatten().take(2) {
                prepared
                    .ordinary_scalar_cost_from_view(previous)
                    .map_err(|_| Error::HandoffNotReady)?;
            }
            prepared
                .require_ordinary_scalar_cost()
                .map_err(|_| Error::HandoffNotReady)?;
        }
        self.port
            .desire_intent(source_runtime_stamp(&prepared.key))?;
        self.views[index] = Some(prepared.preparation_view());
        self.prepared_ready_at = Some(Instant::now());
        self.port.submit(prepared).map_err(|_| Error::Busy)
    }
    fn drain(&mut self) {
        while let Some(reply) = self.port.take_reply() {
            drop(reply);
        }
        while self.port.take_output_reply().is_some() {}
    }
    fn output_command(&mut self, revision: u64, target: f64) -> Result<()> {
        let plan = prepare_output_gain_ramp(
            self.config.precision,
            0.5,
            target,
            transition::nominal_frames(self.config.rate)?,
        )
        .map_err(Error::Dsp)?;
        self.port
            .submit_output(OutputCommand {
                revision: std::num::NonZeroU64::new(revision).unwrap(),
                output_epoch: std::num::NonZeroU64::MIN,
                plan,
            })
            .map_err(|_| Error::Busy)
    }
}
fn summary(values: &mut [u64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    let ordered = values.to_vec();
    values.sort_unstable();
    let n = values.len();
    json!({"count":n,"min_ns":values[0],"median_ns":values[n/2],"p95_ns":values[(n-1)*95/100],"p99_ns":values[(n-1)*99/100],"max_ns":values[n-1],
        "sum_ns":values.iter().map(|v|u128::from(*v)).sum::<u128>(),"ordered_ns":ordered})
}
#[inline(never)]
fn service_case(config: Config, repeats: usize) -> Value {
    let entry_stack = stack();
    let before = crate::performance_support::observation().0;
    let start = Instant::now();
    let mut graph = match Graph::new(config) {
        Ok(g) => g,
        Err(e) => return json!({"config":format!("{config:?}"),"refused":format!("setup {e:?}")}),
    };
    let old = match prepared_resource(&mut graph.compiler, config, 1) {
        Ok(p) => p,
        Err(e) => {
            return json!({"config":format!("{config:?}"),"refused":format!("old compile {e:?}")});
        }
    };
    let cold_old_ns = start.elapsed().as_nanos() as u64;
    graph.submit(old, 0).unwrap();
    let mut static_times = Vec::with_capacity(repeats * 32);
    // A complete32ms/4096 history exists before the topology command.
    let history = (config.rate as usize * 32 / 1000).min(4096);
    let warm = history.div_ceil(config.frames) + 8;
    for _ in 0..warm {
        if let Err(e) = graph.service(1, config.frames) {
            return json!({"config":format!("{config:?}"),"refused":format!("warm {e:?}")});
        }
        graph.drain();
    }
    for _ in 0..repeats * 32 {
        match graph.service(1, config.frames) {
            Ok(t) => static_times.push(t),
            Err(e) => {
                return json!({"config":format!("{config:?}"),"refused":format!("static {e:?}")});
            }
        };
        graph.drain();
    }
    let steady_stack = stack();
    // This origin precedes coefficient preparation and R publication. It is an
    // R desired-command fixture boundary, not an I coordinator/Saved callback.
    let command = Instant::now();
    graph
        .port
        .desire_intent(source_runtime_stamp(&resource_key(config, 1, 2)))
        .unwrap();
    let next = match prepared_resource(&mut graph.compiler, config, 2) {
        Ok(p) => p,
        Err(e) => {
            return json!({"config":format!("{config:?}"),"refused":format!("next compile {e:?}")});
        }
    };
    let compile_ns = command.elapsed().as_nanos() as u64;
    graph.output_command(2, 0.25).unwrap();
    graph.submit(next, 1).unwrap();
    let prepared_at = graph.prepared_ready_at.unwrap();
    let prepare_publish_ns = command.elapsed().as_nanos() as u64;
    let guard_changes_old = {
        let candidate = graph.renderer.dsp().unwrap().receive.peek().unwrap();
        let transition::Shape::TwoBank { guard_down, .. } =
            &candidate.selected_transition().unwrap().shape
        else {
            panic!("topology resource fixture")
        };
        guard_down.target_at(0).unwrap()
            != guard_down
                .target_at(guard_down.total_frames().get())
                .unwrap()
    };
    let mut phases: [Vec<u64>; 6] = std::array::from_fn(|_| Vec::with_capacity(256));
    let mut first_guard = None;
    let mut first_fade = None;
    let mut audio_frames = 0usize;
    let total = (config.rate as usize * 100 / 1000) + history + config.frames * 8;
    let mut error = None;
    while audio_frames < total {
        let before_phase = graph.renderer.dsp().unwrap().topology_progress().0.phase;
        let elapsed = match graph.service(1, config.frames) {
            Ok(t) => t,
            Err(e) => {
                error = Some(format!("{e:?}"));
                break;
            }
        };
        audio_frames += config.frames;
        graph.drain();
        let progress = graph.renderer.dsp().unwrap().topology_progress().0;
        let index = match before_phase {
            TopologyPhase::Idle | TopologyPhase::Priming => 0,
            TopologyPhase::Guard => 1,
            TopologyPhase::Fade => 2,
            TopologyPhase::Restore => 3,
            TopologyPhase::Done => 4,
            TopologyPhase::FadeOut | TopologyPhase::FadeIn => unreachable!(
                "This legacy two-bank pacing diagnostic does not construct a fade/swap plan; general source/fade controls are separate"
            ),
        };
        phases[index].push(elapsed);
        if first_guard.is_none() && progress.guard_frames > 0 {
            first_guard = Some(
                json!({"command_fixture_wall_ns":command.elapsed().as_nanos() as u64,"prepared_to_start_wall_ns":prepared_at.elapsed().as_nanos() as u64,
                "paced_component_ms":prepare_publish_ns as f64/1e6+audio_frames as f64*1000.0/config.rate as f64,"real_frames_after_publication":audio_frames}),
            );
        }
        if first_fade.is_none() && progress.fade_frames > 0 {
            first_fade = Some(
                json!({"command_fixture_wall_ns":command.elapsed().as_nanos() as u64,"prepared_to_start_wall_ns":prepared_at.elapsed().as_nanos() as u64,
                "paced_component_ms":prepare_publish_ns as f64/1e6+audio_frames as f64*1000.0/config.rate as f64,"real_frames_after_publication":audio_frames}),
            );
            graph.output_command(3, 0.75).unwrap();
        }
        if progress.phase == TopologyPhase::Done {
            break;
        }
    }
    let end_stack = stack();
    let held = crate::performance_support::observation().0;
    let charged = graph.renderer.dsp().unwrap().charged_bytes();
    let prepared_bytes = graph.renderer.limits.prepared_bytes;
    let cache = graph.compiler.stats();
    let accepted = graph.renderer.submissions();
    let result = json!({"config":format!("{config:?}"),"rate":config.rate,"channels":config.mask.count_ones(),"precision":format!("{:?}",config.precision),"service_frames":config.frames,
        "period_budget_ns":config.frames as f64*1e9/config.rate as f64,"cold_initial_setup_ns":cold_old_ns,"new32_compile_ns":compile_ns,"static":summary(&mut static_times),
        "priming":summary(&mut phases[0]),"guard":summary(&mut phases[1]),"fade":summary(&mut phases[2]),"restore":summary(&mut phases[3]),
        "first_audible_profile_placement":if guard_changes_old {first_guard.clone()}else{first_fade.clone()},"guard_changes_old":guard_changes_old,
        "first_guard":first_guard,"first_fade":first_fade,"prepare_and_publish_ns":prepare_publish_ns,"transition_error":error,"integer_input":config.integer,"slow_fixture":config.slow,"encoding":format!("{:?}",config.encoding),
        "master":"Initial zero->0.5, changing0.25 during priming and0.75 during fade; held output remains authoritative after each20ms ramp",
        "facade_charged_bytes":charged,"transport_prepared_charge_bytes":prepared_bytes,"cache_entries":cache.entries,"cache_bytes":cache.bytes,"cache_builds":cache.builds,
        "accepted_content":accepted.content,"silence":accepted.silence,"heap_service":"Existing per-thread alloc/realloc/dealloc guard passed around every successful measured service",
        "stack_entry":entry_stack,"stack_after_static":steady_stack,"stack_after_transition":end_stack,"process_before":before,"process_held":held});
    drop(graph);
    result
}

#[test]
#[ignore = "Manual optimized resource qualification; deliberately excluded from correctness baselines"]
fn resource_qualification_render_and_compiler() {
    assert!(!cfg!(debug_assertions), "Use the Release profile");
    let mode = std::env::var("KOUPHONIC_R_RESOURCE_MODE").unwrap_or_else(|_| "full".into());
    let smoke = mode == "smoke";
    let affected = mode == "affected";
    let mut configs = Vec::new();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        for (rate, mask, frames) in [
            (8000, 4, 32),
            (48000, 3, 64),
            (48000, 0x63f, 128),
            (48000, 0x3f, 128),
            (192000, 0x63f, 256),
            (384000, 0x63f, 256),
            (384000, 0x63f, 1024),
        ] {
            configs.push(Config {
                rate,
                mask,
                precision,
                frames,
                slow: false,
                integer: false,
                encoding: pcm::Encoding::Float64,
            });
        }
    }
    configs.push(Config {
        rate: 384000,
        mask: 0x63f,
        precision: pcm::Precision::F64,
        frames: 1024,
        slow: true,
        integer: false,
        encoding: pcm::Encoding::Float64,
    });
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        configs.push(Config {
            rate: 384000,
            mask: 0x63f,
            precision,
            frames: 256,
            slow: false,
            integer: true,
            encoding: pcm::Encoding::Float64,
        });
    }
    for (precision, encoding) in [
        (pcm::Precision::F32, pcm::Encoding::Pcm16),
        (pcm::Precision::F64, pcm::Encoding::Pcm24In32),
    ] {
        configs.push(Config {
            rate: 48000,
            mask: 0x63f,
            precision,
            frames: 128,
            slow: false,
            integer: true,
            encoding,
        });
    }
    if smoke {
        configs.retain(|c| c.rate == 48000 && c.mask == 3);
    }
    if affected {
        configs.retain(|c| {
            (c.rate >= 192000 && c.mask == 0x63f && c.encoding == pcm::Encoding::Float64)
                || (c.rate == 48000 && c.mask == 3 && c.precision == pcm::Precision::F64)
        });
        assert_eq!(
            configs.len(),
            10,
            "Nine failed configurations plus one control"
        );
    }
    let mut results = Vec::new();
    for config in configs {
        for trial in 0..if smoke {
            1
        } else if affected {
            3
        } else {
            7
        } {
            // Original2MiB thread stack, created/joined for each component cohort.
            let result = std::thread::Builder::new()
                .name("R-resource-owned".into())
                .stack_size(2 * 1024 * 1024)
                .spawn(move || service_case(config, 1))
                .unwrap()
                .join()
                .unwrap();
            let mut result = result;
            result["trial"] = json!(trial + 1);
            let refused = result.get("refused").is_some();
            if refused {
                assert_eq!(result["refused"], "setup Capacity", "{result}");
                assert!(config.rate >= 192000 && config.mask == 0x63f, "{result}");
            } else {
                assert!(result["transition_error"].is_null(), "{result}");
                assert!(result["accepted_content"].as_u64().unwrap() > 0, "{result}");
            }
            results.push(result);
            if refused {
                break;
            }
        }
    }
    let memory = memory::measure(smoke);
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":2,"optimized":true,"smoke":smoke,"mode":mode,"logical_processors":std::thread::available_parallelism().unwrap().get(),
        "source_scope":"Fixed R/P production paths; fake clock/writer only. Host load and power policy uncontrolled/unchanged. No CPU percentages or hardware deadline claim.",
        "latency_scope":"R command fixture before compile; paced_component adds real-frame duration. Not measured I coordinator/queue/gesture-to-Saved/device queue latency.","cases":results,"memory":memory})
    );
}

#[test]
#[ignore = "Manual narrow Release attribution; not resource admission"]
fn resource_topology_attribution() {
    use crate::playback::typed_transport::dsp::topology_pack::attribution as trace;
    assert!(!cfg!(debug_assertions), "Use Release");
    trace::begin();
    let calibration = Instant::now();
    for _ in 0..4096 {
        drop(trace::span(trace::ACTIVE, 0));
    }
    let outer = calibration.elapsed().as_nanos() as u64;
    let empty = trace::end();
    let mut results = Vec::new();
    for (precision, frames, slow) in [
        (pcm::Precision::F32, 256, false),
        (pcm::Precision::F64, 256, false),
        (pcm::Precision::F64, 1024, true),
    ] {
        let config = Config {
            rate: 48000,
            mask: 3,
            precision,
            frames,
            slow,
            integer: false,
            encoding: pcm::Encoding::Float64,
        };
        for trial in 1..=2 {
            let mut graph = Graph::new(config).unwrap();
            let old = prepared_resource(&mut graph.compiler, config, 1).unwrap();
            graph.submit(old, 0).unwrap();
            for _ in 0..4096usize.div_ceil(frames) + 8 {
                graph.service(1, frames).unwrap();
                graph.drain();
            }
            let next = prepared_resource(&mut graph.compiler, config, 2).unwrap();
            graph.output_command(2, 0.25).unwrap();
            graph.submit(next, 1).unwrap();
            let mut rows = Vec::with_capacity(256);
            for _ in 0..256 {
                let phase = graph.renderer.dsp().unwrap().topology_progress().0.phase;
                trace::begin();
                let total = graph.service(1, frames).unwrap();
                let samples = trace::end();
                assert!(samples[trace::REPLAY_P].frames <= 2 * frames as u64);
                graph.drain();
                let end = graph.renderer.dsp().unwrap().topology_progress().0;
                let spans = trace::NAMES
                    .iter()
                    .zip(samples)
                    .map(|(name, s)| {
                        (
                            name.to_string(),
                            json!({"ns":s.ns,"calls":s.calls,"frames":s.frames}),
                        )
                    })
                    .collect::<serde_json::Map<String, Value>>();
                rows.push(json!({"phase_at_entry":format!("{phase:?}"),"phase_at_exit":format!("{:?}",end.phase),
                    "service_ns":total,"spans":spans}));
                if end.phase == TopologyPhase::Done {
                    break;
                }
            }
            assert_eq!(
                graph.renderer.dsp().unwrap().topology_progress().0.phase,
                TopologyPhase::Done
            );
            assert_eq!(graph.renderer.submissions().silence, 0);
            results.push(json!({"config":format!("{config:?}"),"trial":trial,"rows":rows}));
        }
    }
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":3,"scope":"Narrow internal wall spans; replay_inclusive contains replay_P. Instrumentation overhead included; no CPU percentage or aggregate deadline qualification.",
        "empty_probe_count":4096,"empty_inner_ns":empty[trace::ACTIVE].ns,"empty_outer_ns":outer,
        "cases":results,"history_candidate":history_copy_candidate()})
    );
}

#[test]
#[ignore = "Manual matched Release replay pacing candidate; production policy unchanged"]
fn resource_replay_pacing_candidate() {
    use crate::playback::typed_transport::dsp::topology_pack::attribution as trace;
    assert!(!cfg!(debug_assertions));
    let mut results = Vec::new();
    for (precision, frames, integer, slow) in [
        (pcm::Precision::F32, 256, false, false),
        (pcm::Precision::F32, 1024, false, false),
        (pcm::Precision::F32, 256, true, false),
        (pcm::Precision::F64, 1024, false, true),
    ] {
        let config = Config {
            rate: 48000,
            mask: 3,
            precision,
            frames,
            slow,
            integer,
            encoding: pcm::Encoding::Float64,
        };
        for trial in 1..=3 {
            for (numerator, denominator) in [(2, 1), (4, 3)] {
                if precision == pcm::Precision::F64 && numerator != 2 {
                    continue;
                }
                let mut value = std::thread::Builder::new()
                    .name("R-paced-replay-owned".into())
                    .stack_size(2 * 1024 * 1024)
                    .spawn(move || {
                        trace::set_replay_ratio(Some((numerator, denominator)));
                        service_case(config, 1)
                    })
                    .unwrap()
                    .join()
                    .unwrap();
                assert!(value.get("refused").is_none(), "{value}");
                assert!(value["transition_error"].is_null(), "{value}");
                assert!(value["accepted_content"].as_u64().unwrap() > 0, "{value}");
                assert!(value["first_fade"].is_object(), "{value}");
                value["trial"] = json!(trial);
                value["replay_numerator"] = json!(numerator);
                value["replay_denominator"] = json!(denominator);
                results.push(value);
            }
        }
    }
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":4,"optimized":true,"scope":"Matched same-image exploratory replay scheduling, unchanged production policy; not full resource or100ms admission","cases":results})
    );
}

// Candidate measured off render before any production behavior change. Same
// typed input, wrap/cap/count/output; no DSP/arithmetic substitution.
fn history_copy_candidate() -> Value {
    use std::hint::black_box;
    let (capacity, channels, frames) = (4096usize, 8usize, 256usize);
    let raw: Vec<f64> = (0..frames * channels).map(|i| i as f64 * 0.001).collect();
    let mut rows = Vec::new();
    for trial in 1..=7 {
        let mut old = vec![0.; capacity * channels];
        let mut new = old.clone();
        let (mut old_cursor, mut new_cursor) = (capacity - 17, capacity - 17);
        let (mut old_frames, mut new_frames) = (0usize, 0usize);
        let count = 2048;
        let start = Instant::now();
        for _ in 0..count {
            for row in black_box(&raw).chunks_exact(channels) {
                let at = old_cursor * channels;
                old[at..at + channels].copy_from_slice(row);
                old_cursor = (old_cursor + 1) % capacity;
                old_frames = (old_frames + 1).min(capacity);
            }
            black_box(&old);
        }
        let old_ns = start.elapsed().as_nanos() as u64;
        let start = Instant::now();
        for _ in 0..count {
            let input = black_box(&raw);
            let first = frames.min(capacity - new_cursor);
            new[new_cursor * channels..(new_cursor + first) * channels]
                .copy_from_slice(&input[..first * channels]);
            new[..(frames - first) * channels].copy_from_slice(&input[first * channels..]);
            new_cursor = (new_cursor + frames) % capacity;
            new_frames = (new_frames + frames).min(capacity);
            black_box(&new);
        }
        let new_ns = start.elapsed().as_nanos() as u64;
        assert_eq!(
            (&old, old_cursor, old_frames),
            (&new, new_cursor, new_frames)
        );
        rows.push(json!({"trial":trial,"windows":count,"frames_per_window":frames,"per_frame_reference_ns":old_ns,"contiguous_candidate_ns":new_ns}));
    }
    json!({"scope":"Synthetic history-copy candidate only, old then candidate order, not aggregate render speedup","rows":rows})
}

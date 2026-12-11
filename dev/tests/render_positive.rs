// GPL-3.0-only. Finite current-source ordinary service observations, not a gate.
use super::*;
use crate::eq_contract::DspState as ReceiptState;
#[path = "render_integer_boundaries.rs"]
mod integer_boundaries;
#[path = "render_native_rounding.rs"]
pub(super) mod native_rounding;

#[derive(Clone, Copy, Debug)]
struct Row {
    base: Config,
    bits: Option<u8>,
}
fn key_for(row: Row, segment: u64, revision: u64) -> DspKey {
    let mut k = resource_key(row.base, segment, revision);
    if let Some(bits) = row.bits {
        k.source.stream.native = tech::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: bits,
        };
    }
    k
}
fn shape(kind: u8, precision: pcm::Precision) -> Vec<BandSpec> {
    if kind == 3 {
        return vec![];
    }
    (0..32)
        .map(|i| BandSpec {
            id: i + 1,
            frequency_hz: if kind == 1 && precision == pcm::Precision::F32 {
                1000.0 + i as f64 * 300.0
            } else if kind == 1 {
                20.0 + i as f64
            } else {
                80.0 + i as f64 * 500.0
            },
            gain_db: match kind {
                1 | 2 if precision == pcm::Precision::F32 && i % 2 == 0 => 3.0,
                1 | 2 if precision == pcm::Precision::F32 => -3.0,
                1 => 24.0,
                2 if i % 2 == 0 => 24.0,
                2 => -24.0,
                _ => -0.25,
            },
            q: match kind {
                1 => 20.0,
                2 => 0.1,
                _ => 2.0,
            },
        })
        .collect()
}
fn dsp(row: Row, key: &DspKey, kind: u8, gain: f64) -> Result<CompiledDsp> {
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .map_err(Error::Dsp)?
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: kind != 3,
                    bands: &shape(kind, row.base.precision),
                    suppress_boosts: kind != 0,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: row.base.rate,
                precision: row.base.precision,
                matrix: matrix(row.base),
                basis: InputBasis {
                    source: key.identity.segment,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: native_rounding::compiled_horizon(),
            },
            || false,
        )
        .map_err(Error::Dsp)
}
fn bank(row: Row, revision: u64, kind: u8, gain: f64) -> Result<Box<Prepared>> {
    let key = key_for(row, 1, revision);
    let compiled = dsp(row, &key, kind, gain)?;
    let readiness = ready(&key, &compiled, vec![key.clone()]);
    Prepared::new(key, compiled, readiness)
}
fn normalize_slots(g: &mut Graph, bits: Option<u8>) {
    let Some(bits) = bits else {
        return;
    };
    let mut slots = Vec::with_capacity(8);
    for _ in 0..8 {
        let mut slot = g.writer.returned.pop().unwrap();
        slot.rep = pcm::Representation::I32 { valid_bits: bits };
        if g.config.precision == pcm::Precision::F64 {
            slot.policy = pcm::PrecisionPolicy::ForceF64;
        }
        slots.push(slot);
    }
    for slot in slots {
        assert!(g.renderer.returned.push(slot).is_ok());
    }
}
fn initial_setup(bank: &Prepared, row: Row) -> InitialDspSetup {
    let key = &bank.key;
    use crate::playback::session;
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let owner = session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("ordinary R synthetic setup"),
    );
    let captured = CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: key.source.clone(),
        metadata_revision: key.metadata_revision,
        availability: LoudnessAvailability::Missing,
        snapshot: None,
    };
    InitialDspSetup {
        intent: source_runtime_full_intent(
            key,
            true,
            false,
            &shape(0, row.base.precision),
            bank.compiled.gain().requested_db,
        ),
        active_channels: 3,
        facts: Arc::new(session::source::DspFacts {
        seek_supported:true,
            loudness: Some(owner.bind_loudness(1, captured).unwrap()),
            inspection_header: None,
            expected_runtime_policy: key.header_policy,
        }),
    }
}
fn keep_active_view(g: &mut Graph) {
    let revision = g
        .renderer
        .dsp()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .key
        .dsp_revision;
    let mut active = None;
    for slot in &mut g.views {
        if let Some(view) = slot.take()
            && view.key().dsp_revision == revision
        {
            active = Some(view);
        }
    }
    g.views[0] = active;
    assert_eq!(g.port.preparation_owners(), 1);
}
struct Samples {
    rows: Vec<Value>,
    over: usize,
    content: u64,
}
thread_local! { static NORMAL_FLOAT_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
struct NormalFloatInput(bool, std::marker::PhantomData<std::rc::Rc<()>>);
impl NormalFloatInput {
    fn enter() -> Self {
        Self(NORMAL_FLOAT_INPUT.replace(true), std::marker::PhantomData)
    }
}
impl Drop for NormalFloatInput {
    fn drop(&mut self) {
        NORMAL_FLOAT_INPUT.set(self.0);
    }
}
impl Samples {
    fn service(&mut self, g: &mut Graph, segment: u64, stage: &str) -> Result<Vec<Receipt>> {
        let frames = g.config.frames;
        g.publish(segment, frames);
        self.service_prepared(g, stage, frames.div_ceil(g.config.frames.min(256)))
    }
    fn service_prepared(
        &mut self,
        g: &mut Graph,
        stage: &str,
        slots: usize,
    ) -> Result<Vec<Receipt>> {
        let before = g.renderer.dsp().unwrap().topology_progress().0;
        let frames = g.config.frames;
        native_rounding::begin(stage, g.at, g.config.rate);
        // Existing PCM slots are filled before the measured service. These
        // fixtures exercise zero, full-scale and tiny finite values.
        for _ in 0..slots {
            let mut slot = g.renderer.ready.pop().unwrap();
            let meta = slot.meta.unwrap();
            if native_rounding::fill(&mut slot.data, meta.frames * meta.layout.channels()) {
                assert!(g.writer.ready.push(slot).is_ok());
                continue;
            }
            for sample in 0..meta.frames * meta.layout.channels() {
                let index = (meta.presentation.start as usize * 2 + sample) % 7;
                match &mut slot.data {
                    Data::F32(v) => {
                        if NORMAL_FLOAT_INPUT.get() {
                            v[sample] = [
                                0.0,
                                1.0,
                                -1.0,
                                0.000000059604644775390625,
                                -0.000000059604644775390625,
                                0.125,
                                -0.125,
                            ][index];
                            continue;
                        }
                        v[sample] = [
                            0.0,
                            1.0,
                            -1.0,
                            f32::MIN_POSITIVE,
                            f32::from_bits(1),
                            0.125,
                            -0.125,
                        ][index]
                    }
                    Data::F64(v) => {
                        if NORMAL_FLOAT_INPUT.get() {
                            v[sample] = [
                                0.0,
                                1.0,
                                -1.0,
                                0.000000059604644775390625,
                                -0.000000059604644775390625,
                                0.125,
                                -0.125,
                            ][index];
                            continue;
                        }
                        v[sample] = [
                            0.0,
                            1.0,
                            -1.0,
                            f64::MIN_POSITIVE,
                            f64::from_bits(1),
                            0.125,
                            -0.125,
                        ][index]
                    }
                    Data::I32(v) => {
                        v[sample] = [
                            0,
                            i32::MIN,
                            0x7f000000,
                            0x20000000,
                            -0x20000000,
                            0x10000000,
                            -0x10000000,
                        ][index]
                    }
                    _ => unreachable!(),
                }
            }
            assert!(g.writer.ready.push(slot).is_ok());
        }
        let started = Instant::now();
        crate::playback::pcm::assert_no_heap(|| {
            g.renderer.service(&mut g.output, frames, unity())
        })?;
        let ns = started.elapsed().as_nanos() as u64;
        g.at += frames as u64;
        self.content += frames as u64;
        let over = u128::from(ns) * u128::from(g.config.rate) > frames as u128 * 1_000_000_000;
        self.over += usize::from(over);
        assert_eq!(g.renderer.submissions().content, self.content);
        assert_eq!(g.renderer.submissions().silence, 0);
        assert_eq!(g.output.frames, self.content);
        let mut receipts = Vec::new();
        while let Some(reply) = g.port.take_reply() {
            receipts.push(reply.receipt);
            drop(reply);
        }
        while g.port.take_output_reply().is_some() {}
        self.rows.push(
            json!({"stage":stage,"phase_entry":format!("{:?}",before.phase),
            "revision":before.revision.map(|r|r.get()),"ns":ns,"frames":frames,"over":over,
            "receipts":receipts.iter().map(|r|format!("{r:?}")).collect::<Vec<_>>()}),
        );
        Ok(receipts)
    }
}
fn install_source_b(row: Row, g: &mut Graph) -> Result<()> {
    let basis = source_runtime_basis(&mut g.renderer, &mut g.port);
    let anchor = g.views[0].as_ref().unwrap();
    let mut key = anchor.key().clone();
    let b = key_for(row, 2, key.dsp_revision.get());
    key.identity = b.identity;
    key.source = b.source;
    key.metadata_revision = b.metadata_revision;
    let compiled = dsp(row, &key, 0, -3.0)?;
    let readiness = ready(&key, &compiled, vec![anchor.key().clone()]);
    let selection = GainSelection {
        requested_mode: ReplayGainMode::Disabled,
        availability: GainAvailability::Disabled,
        target: TargetLoudness::default(),
        selected: None,
        preamp_branch: PreampBranch::WithoutGain,
        preamp_db: PreampDb::new(-3.0).unwrap(),
        requested_db: -3.0,
        diagnostics: BoundedVec::new(vec![]).unwrap(),
    };
    let entry = SourceProfileEntry::prepare(anchor, key, selection, readiness, &compiled)?;
    let packet = SourceExchangePacket::prepare(
        g.port.reserve_source_exchange()?,
        SourceExchangeRequest {
            token: OperationToken::new(101).unwrap(),
            job: CompileJobId::new(1).unwrap(),
            serial: SourceBindingSerial::new(1).unwrap(),
        },
        basis,
        [Some(entry), None, None],
        [None, None, None],
    )?;
    g.port
        .submit_source_exchange(packet)
        .map_err(|_| Error::Busy)
}
fn cohort(row: Row, trial: usize) -> Value {
    let c = row.base;
    let started = Instant::now();
    let entry_stack = stack();
    let mut samples = Samples {
        rows: Vec::with_capacity(2048),
        over: 0,
        content: 0,
    };
    let mut markers = Vec::new();
    let mut g = match Graph::new_enforcing_live_policy(c) {
        Ok(g) => g,
        Err(e) => {
            return json!({"row":format!("{row:?}"),"trial":trial,"error":format!("setup:{e:?}")});
        }
    };
    normalize_slots(&mut g, row.bits);
    let result = (|| -> Result<()> {
        let old = bank(row, 1, 0, 0.0)?;
        let setup = initial_setup(&old, row);
        assert!(!g.renderer.prepare_initial_dsp(&setup, old.key.identity)?);
        let identity = old.key.identity;
        g.submit(old, 0)?;
        assert!(g.renderer.prepare_initial_dsp(&setup, identity)?);
        markers.push(json!({"cold_R_setup_and_compile_ns":started.elapsed().as_nanos() as u64}));
        drop(setup);
        let receipts = samples.service(&mut g, 1, "cold_first_write")?;
        assert!(
            receipts
                .iter()
                .any(|r| r.revision.get() == 1 && r.state == ReceiptState::Applied)
        );
        let warm = (c.rate as usize * 32 / 1000).div_ceil(c.frames) + 8;
        for _ in 0..warm {
            samples.service(&mut g, 1, "history_fill")?;
        }
        for _ in 0..32 {
            samples.service(&mut g, 1, "steady")?;
        }
        //32 ordinary ->32 Q20 ->32 Q0.1, with real three-owner audible latest overlap.
        let command = Instant::now();
        let at_command = g.at;
        g.submit(bank(row, 2, 1, 0.0)?, 1)?;
        let compile_ns = command.elapsed().as_nanos() as u64;
        let mut latest = false;
        let mut applied_latest = false;
        let mut guard_seen = false;
        let mut fade_seen = false;
        let mut output3_pending = false;
        for _ in 0..2048 {
            let receipts = samples.service(&mut g, 1, "mixed_latest")?;
            if output3_pending {
                g.output_command(3, 0.75)?;
                output3_pending = false;
            }
            if receipts.iter().any(|r| r.state == ReceiptState::Rejected) {
                return Err(Error::HandoffNotReady);
            }
            applied_latest |= receipts
                .iter()
                .any(|r| r.revision.get() == 3 && r.state == ReceiptState::Applied);
            let f = g.renderer.dsp().unwrap();
            let p = f.topology_progress().0;
            let offset = f.topology.offset;
            if !guard_seen && p.guard_frames > 0 {
                markers.push(json!({"r2_compile_publish_ns":compile_ns,"r2_first_guard_frames":g.at-at_command,
                    "r2_paced_component_ns":compile_ns+(g.at-at_command)*1_000_000_000/u64::from(c.rate)}));
                guard_seen = true;
                g.output_command(2, 0.25)?;
            }
            if !latest && p.phase == TopologyPhase::Fade && offset > 0 {
                g.submit(bank(row, 3, 2, 0.0)?, 2)?;
                assert_eq!(g.port.preparation_owners(), 3);
                output3_pending = true;
                latest = true;
            }
            fade_seen |= p.fade_frames > 0;
            if applied_latest && p.phase == TopologyPhase::Done {
                break;
            }
        }
        if !latest || !applied_latest || !guard_seen || !fade_seen {
            return Err(Error::HandoffNotReady);
        }
        keep_active_view(&mut g);
        for (revision, kind, stage) in [
            (4, 0, "mixed_reverse"),
            (5, 3, "disable"),
            (6, 0, "enable"),
            (7, 0, "gain_only"),
        ] {
            let gain = if revision == 7 { -6.0 } else { 0.0 };
            g.submit(bank(row, revision, kind, gain)?, 1)?;
            let mut applied = false;
            for _ in 0..2048 {
                let receipts = samples.service(&mut g, 1, stage)?;
                if receipts.iter().any(|r| r.state == ReceiptState::Rejected) {
                    return Err(Error::HandoffNotReady);
                }
                applied |= receipts
                    .iter()
                    .any(|r| r.revision.get() == revision && r.state == ReceiptState::Applied);
                if applied {
                    break;
                }
            }
            if !applied {
                return Err(Error::HandoffNotReady);
            }
            keep_active_view(&mut g);
        }
        install_source_b(row, &mut g)?;
        let mut source_committed = false;
        for _ in 0..(c.rate as usize * 40 / 1000).div_ceil(c.frames) + 8 {
            samples.service(&mut g, 2, "source_B")?;
            while let Some(reply) = g.port.take_source_exchange_reply() {
                if matches!(reply.kind(), SourceReplyKind::Committed { .. }) {
                    source_committed = true;
                }
                if matches!(reply.kind(), SourceReplyKind::Rejected(_)) {
                    return Err(Error::HandoffNotReady);
                }
                drop(reply);
            }
        }
        if !source_committed {
            return Err(Error::HandoffNotReady);
        }
        for _ in 0..32 {
            samples.service(&mut g, 2, "B_steady")?;
        }
        if native_rounding::enabled() {
            samples.service(&mut g, 2, "native_tail_excitation")?;
            for _ in 0..8 {
                samples.service(&mut g, 2, "native_retained_zero_tail")?;
            }
        }
        Ok(())
    })();
    json!({"row":format!("{row:?}"),"trial":trial,"rate":c.rate,"mask":c.mask,
        "precision":format!("{:?}",c.precision),"integer_valid_bits":row.bits,"output_encoding":format!("{:?}",c.encoding),
        "service_frames":c.frames,"reserved_buffer_frames":g.renderer.limits.buffer_frames,
        "budget_ns":c.frames as f64*1e9/c.rate as f64,"samples":samples.rows,"overshoots":samples.over,
        "markers":markers,"error":result.err().map(|e|format!("{e:?}")),"content_frames":samples.content,
        "native_accepted_frames":g.output.frames,"silence_frames":g.renderer.submissions().silence,
        "heap":"Actual service alloc/realloc/dealloc guard","mixed_setup_render_thread_stack_entry":entry_stack,
        "mixed_setup_render_thread_stack_end":stack(),"facade_charge_bytes":g.renderer.dsp().unwrap().charged_bytes()})
}

#[test]
#[ignore = "Finite ordinary Release qualification; not a baseline or hardware gate"]
fn resource_positive_ordinary() {
    assert!(!cfg!(debug_assertions));
    let mut rows = Vec::new();
    for rate in [44100, 48000] {
        for (precision, bits) in [
            (pcm::Precision::F32, None),
            (pcm::Precision::F64, None),
            (pcm::Precision::F32, Some(16)),
            (pcm::Precision::F32, Some(24)),
            (pcm::Precision::F64, Some(24)),
            (pcm::Precision::F64, Some(32)),
        ] {
            rows.push(Row {
                base: Config {
                    rate,
                    mask: 3,
                    precision,
                    frames: 64,
                    slow: false,
                    integer: bits.is_some(),
                    encoding: pcm::Encoding::Float32,
                },
                bits,
            });
        }
    }
    for frames in [32, 256, 1024] {
        rows.push(Row {
            base: Config {
                rate: 48000,
                mask: 3,
                precision: pcm::Precision::F64,
                frames,
                slow: false,
                integer: false,
                encoding: pcm::Encoding::Float32,
            },
            bits: None,
        });
    }
    let mut results = Vec::new();
    for row in rows {
        for trial in 0..3 {
            results.push(cohort(row, trial));
        }
    }
    assert_eq!(results.len(), 45);
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":5,"scope":"Finite actual R ordinary service cases; production gate remains closed",
        "profile":"Release opt3/thinLTO; no SRC/remix/device","rows":results})
    );
}

#[test]
fn ordinary_subnormal_replay_direct_p_diagnostic() {
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let row = Row {
            base: Config {
                rate: 48000,
                mask: 3,
                precision,
                frames: 64,
                slow: false,
                integer: false,
                encoding: pcm::Encoding::Float32,
            },
            bits: None,
        };
        let old = bank(row, 1, 0, 0.0).unwrap();
        let mut next = bank(row, 2, 1, 0.0).unwrap();
        next.prepare_transition_from(&old).unwrap();
        let transition::Shape::TwoBank { new_guard, .. } = &next.transition.as_ref().unwrap().shape
        else {
            panic!()
        };
        macro_rules! check {
            ($ty:ty,$process:ident) => {{
                let pattern=[0.0 as $ty,1.0,-1.0,<$ty>::MIN_POSITIVE,<$ty>::from_bits(1),0.125,-0.125];
                // First128 replay frames after the exact64-frame fixture's history fill.
                let input:Vec<$ty>=(0..256).map(|i|pattern[(2624*2+i)%7]).collect();
                let mut output=vec![0.0 as $ty;256];
                let direct=processing::eq::DspState::new(&next.compiled).$process(&next.compiled,new_guard,&input,&mut output);
                let clean:Vec<$ty>=input.iter().map(|&v|if v.abs() < <$ty>::MIN_POSITIVE{0.0}else{v}).collect();
                let cleaned=processing::eq::DspState::new(&next.compiled).$process(&next.compiled,new_guard,&clean,&mut output);
                let normal:Vec<$ty>=input.iter().map(|&v|if v.abs() < 1e-20 as $ty{0.0}else{v}).collect();
                let normal_control=processing::eq::DspState::new(&next.compiled).$process(&next.compiled,new_guard,&normal,&mut output);
                let direct_error=direct.err();
                let subnormal_zero_error=cleaned.err();
                println!("R_TINY_ORACLE:{precision:?}:direct={direct_error:?}:subnormal_to_zero_control={subnormal_zero_error:?}:normal_control_error={:?}",normal_control.as_ref().err());
                assert!(direct_error.is_none(), "Policy3 admits correctly rounded native zero");
                assert!(subnormal_zero_error.is_none());
                assert!(normal_control.is_ok());
                assert!(output.iter().all(|value| value.is_finite()));
            }};
        }
        match precision {
            pcm::Precision::F32 => check!(f32, process_gain_target_f32),
            pcm::Precision::F64 => check!(f64, process_gain_target_f64),
        }
    }
}

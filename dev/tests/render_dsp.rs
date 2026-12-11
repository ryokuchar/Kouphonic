// GPL-3.0-only. Physical slice/fake-output tests, no endpoint or private audio.
#[path = "render_topology.rs"]
mod topology;
#[path = "render_transitions.rs"]
mod transitions;
use super::*;
use crate::metadata::technical as tech;
use contract::*;
use processing::eq::*;

fn identity(segment: u64) -> pcm::Identity {
    pcm::Identity {
        source: u128::from(segment),
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment,
        ..Default::default()
    }
}
fn key(segment: u64, revision: u64, precision: pcm::Precision) -> DspKey {
    DspKey {
        token: OperationToken::new(revision).unwrap(),
        document_revision: DocumentRevision::new(revision).unwrap(),
        profile_id: ProfileId::new(1).unwrap(),
        profile_revision: ProfileRevision::new(revision).unwrap(),
        dsp_revision: DspRevision::new(revision).unwrap(),
        identity: identity(segment),
        source: SourceVersion {
            object_key: BoundedVec::new(vec![segment as u8]).unwrap(),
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
                total_frames: Some(256),
                trim: tech::Trim::None,
                timebase_num: 1,
                timebase_den: 48000,
                capability_revision: 1,
                spec_revision: 1,
            },
        },
        metadata_revision: std::num::NonZeroU64::new(segment),
        header_policy: None,
        rate: 48000,
        layout: pcm::Layout::from_mask(3).unwrap(),
        precision,
    }
}
fn compile(key: &DspKey, gain: f64, bands: &[BandSpec]) -> CompiledDsp {
    let layout = key.layout;
    let matrix = match key.precision {
        pcm::Precision::F32 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f32>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
        pcm::Precision::F64 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
    };
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands,
                    suppress_boosts: false,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: key.precision,
                matrix,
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
        .unwrap()
}
fn prepared(
    segment: u64,
    revision: u64,
    precision: pcm::Precision,
    gain: f64,
    bands: &[BandSpec],
) -> Box<Prepared> {
    let key = key(segment, revision, precision);
    let compiled = compile(&key, gain, bands);
    let ready = SuccessorDspReadiness {
        source: key.source.clone(),
        identity: key.identity,
        metadata_revision: key.metadata_revision,
        header_policy: key.header_policy,
        running: BoundedVec::new(vec![key.clone()]).unwrap(),
        latest_desired_revision: key.dsp_revision,
        target: TargetLoudness::default(),
        eq_channels: compiled.eq_channels(),
        compatibility_revision: std::num::NonZeroU64::new(1).unwrap(),
    };
    Prepared::new(key, compiled, ready).unwrap()
}
fn rig() -> (Writer, Renderer, Arc<Control>, Port) {
    rig_precision(pcm::Precision::F64)
}
fn rig_precision(precision: pcm::Precision) -> (Writer, Renderer, Arc<Control>, Port) {
    let tuple = Tuple::new(
        48000,
        3,
        pcm::Encoding::Float64,
        super::super::super::output_policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = super::super::super::output_policy::shared_decision(
        EndpointKey {
            id: "render-dsp-fake".into(),
            generation: 1,
        },
        super::super::super::output_policy::Source {
            rate: 48000,
            layout: tuple.layout(),
            native: pcm::NativeSample::F64,
        },
        Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let (w, mut r, c) = transport(
        &decision,
        Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        256,
        512,
    )
    .unwrap();
    let port = r.reserve_dsp(precision).unwrap();
    (w, r, c, port)
}
fn publish(w: &mut Writer, segment: u64, start: u64, values: &[f64]) {
    let mut slot = w.returned.pop().unwrap();
    slot.prepare_data(
        pcm::Representation::F64,
        w.limits.slot_frames * w.tuple.layout().channels(),
    )
    .unwrap();
    let Data::F64(data) = &mut slot.data else {
        panic!("reserved F64");
    };
    data[..values.len()].copy_from_slice(values);
    slot.meta = Some(pcm::BlockMeta {
        identity: identity(segment),
        layout: w.tuple.layout(),
        rate: 48000,
        frames: values.len() / 2,
        presentation: pcm::FrameSpan {
            start,
            frames: (values.len() / 2) as u64,
        },
        output_span: pcm::FrameSpan {
            start,
            frames: (values.len() / 2) as u64,
        },
        source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    });
    w.ready
        .push(slot)
        .unwrap_or_else(|_| panic!("fixture queue"));
}
struct Output {
    bytes: [u8; 16384],
    len: usize,
    writes: usize,
    fail: bool,
    clock_fail: bool,
    cancel: Option<Arc<Control>>,
}
impl Default for Output {
    fn default() -> Self {
        Self {
            bytes: [0; 16384],
            len: 0,
            writes: 0,
            fail: false,
            clock_fail: false,
            cancel: None,
        }
    }
}
impl Device for Output {
    fn clock(&mut self) -> Result<(u64, u64)> {
        if self.clock_fail {
            Err(Error::Clock)
        } else {
            Ok((0, 48000))
        }
    }
    fn write(&mut self, _: usize, bytes: &[u8]) -> Result<()> {
        self.writes += 1;
        if self.fail {
            return Err(Error::WriteFailed);
        }
        self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        if let Some(c) = self.cancel.take() {
            c.request(2)?;
        }
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        Ok(())
    }
}
fn unity() -> pcm::Gain<f64> {
    pcm::Gain::new(1.0, false).unwrap()
}
fn send(p: &mut Port, value: Box<Prepared>) {
    p.desire(value.key.dsp_revision).unwrap();
    assert!(p.submit(value).is_ok());
}
fn replies(p: &mut Port) -> Vec<Receipt> {
    let mut out = Vec::new();
    while let Some(reply) = p.take_reply() {
        out.push(reply.receipt);
    }
    out
}

fn output_command(revision: u64, precision: pcm::Precision, from: f64, to: f64) -> OutputCommand {
    OutputCommand {
        revision: std::num::NonZeroU64::new(revision).unwrap(),
        output_epoch: std::num::NonZeroU64::new(1).unwrap(),
        plan: prepare_output_gain_ramp(
            precision,
            from,
            to,
            transition::nominal_frames(48000).unwrap(),
        )
        .unwrap(),
    }
}

#[test]
fn output_initial_ramp_and_held_output_match_p_without_a_profile_or_extra_frames() {
    let (mut w, mut r, _, mut port) = rig();
    let command = output_command(1, pcm::Precision::F64, 0.0, 0.5);
    port.submit_output(command).unwrap();
    let mut expected = [0.125; 1920];
    for at in (0..960).step_by(256) {
        let n = 256.min(960 - at);
        apply_output_gain_ramp_f64(
            &command.plan,
            at as u32,
            2,
            &mut expected[at * 2..(at + n) * 2],
        )
        .unwrap();
    }
    let mut out = Output::default();
    for at in (0..960).step_by(64) {
        publish(&mut w, 1, at as u64, &[0.125; 128]);
        assert_eq!(
            crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
            Ok(64)
        );
        assert!(port.take_output_reply().is_none());
    }
    let actual: Vec<_> = out.bytes[..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
    publish(&mut w, 1, 960, &[0.125; 34]);
    assert_eq!(r.service(&mut out, 17, unity()), Ok(17));
    let receipt = port.take_output_reply().unwrap();
    assert_eq!(
        receipt.span.span,
        pcm::FrameSpan {
            start: 960,
            frames: 17
        }
    );
    assert_eq!(receipt.revision.get(), 1);
    assert_eq!(out.len, 977 * 16);
    assert!(
        out.bytes[960 * 16..out.len]
            .chunks_exact(8)
            .all(|b| f64::from_le_bytes(b.try_into().unwrap()) == 0.0625)
    );
    assert_eq!(r.submissions().silence, 0);
}

#[test]
fn output_supersession_reanchors_actual_amplitude_and_applies_after_profile() {
    let (mut w, mut r, _, mut port) = rig();
    send(&mut port, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let first = output_command(1, pcm::Precision::F64, 0.0, 1.0);
    port.submit_output(first).unwrap();
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 34]);
    assert_eq!(r.service(&mut out, 17, unity()), Ok(17));
    replies(&mut port);
    let second = output_command(2, pcm::Precision::F64, 1.0, 0.0);
    port.submit_output(second).unwrap();
    let oracle = second
        .plan
        .reanchor_from(first.plan.target_at(17).unwrap())
        .unwrap();
    let mut expected = [0.125; 34];
    apply_output_gain_ramp_f64(&oracle, 0, 2, &mut expected).unwrap();
    publish(&mut w, 1, 17, &[0.125; 34]);
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 17, unity())),
        Ok(17)
    );
    let actual: Vec<_> = out.bytes[17 * 16..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
    let progress = r.dsp().unwrap().output_progress();
    assert_eq!((progress.staged_frames, progress.accepted_frames), (17, 17));
    assert_eq!(
        (
            progress.staged_revision.unwrap().get(),
            progress.accepted_revision.unwrap().get()
        ),
        (2, 2)
    );
    assert!(port.take_output_reply().is_none());
}

#[test]
fn output_failed_native_write_keeps_accepted_progress_and_suppresses_completion() {
    let (mut w, mut r, _, mut port) = rig();
    port.submit_output(output_command(1, pcm::Precision::F64, 0.0, 1.0))
        .unwrap();
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 34]);
    assert_eq!(r.service(&mut out, 17, unity()), Ok(17));
    publish(&mut w, 1, 17, &[0.125; 34]);
    out.fail = true;
    assert_eq!(r.service(&mut out, 17, unity()), Err(Error::WriteFailed));
    let progress = r.dsp().unwrap().output_progress();
    assert_eq!((progress.staged_frames, progress.accepted_frames), (34, 17));
    assert!(port.take_output_reply().is_none());
    assert_eq!(r.submissions().content, 17);
    assert_eq!(r.service(&mut out, 17, unity()), Err(Error::WriteFailed));
    assert_eq!(out.writes, 2);
}

#[test]
fn output_muted_input_still_checks_nonfinite_before_native_write() {
    let (mut w, mut r, _, mut port) = rig();
    port.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.0))
        .unwrap();
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[f64::NAN; 34]);
    assert_eq!(
        r.service(&mut out, 17, unity()),
        Err(Error::Dsp(DspError::NonFiniteInput))
    );
    assert_eq!(out.writes, 0);
    assert!(port.take_output_reply().is_none());
}

#[test]
fn output_f32_integer_path_keeps_native_width_and_original_source_lease() {
    let (mut w, mut r, _, mut port) = rig_precision(pcm::Precision::F32);
    let command = output_command(1, pcm::Precision::F32, 0.0, 0.75);
    port.submit_output(command).unwrap();
    send(&mut port, prepared(1, 1, pcm::Precision::F32, 0.0, &[]));
    publish(&mut w, 1, 0, &[0.125; 128]);
    let mut slot = r.ready.pop().unwrap();
    slot.data = Data::I32(vec![0x10000000; 512].into_boxed_slice());
    slot.rep = pcm::Representation::I32 { valid_bits: 24 };
    slot.policy = pcm::PrecisionPolicy::Adaptive;
    let original = match &slot.data {
        Data::I32(v) => v.as_ptr(),
        _ => unreachable!(),
    };
    w.ready.push(slot).unwrap_or_else(|_| panic!());
    let mut out = Output::default();
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 64, unity())),
        Ok(64)
    );
    let mut expected = [0.125_f32; 128];
    apply_output_gain_ramp_f32(&command.plan, 0, 2, &mut expected).unwrap();
    let actual: Vec<_> = out.bytes[..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected.map(f64::from));
    assert!(matches!(r.dsp().unwrap().scratch, Scratch::F32 { .. }));
    let slot = std::iter::from_fn(|| w.returned.pop().ok())
        .find(|slot| matches!(slot.data, Data::I32(_)))
        .unwrap();
    let Data::I32(values) = &slot.data else {
        panic!()
    };
    assert_eq!(values.as_ptr(), original);
    assert!(values.iter().all(|v| *v == 0x10000000));
}

#[test]
fn output_padding_does_not_advance_and_completed_receipt_survives_later_clock_fault() {
    let (mut w, mut r, _, mut port) = rig();
    port.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.5))
        .unwrap();
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 34]);
    assert_eq!(r.service(&mut out, 17, unity()), Ok(17));
    let progress = r.dsp().unwrap().output_progress();
    assert_eq!(r.service(&mut out, 17, unity()), Ok(0));
    assert_eq!(r.dsp().unwrap().output_progress(), progress);
    assert!(port.take_output_reply().is_none());
    for at in (17..960).step_by(64) {
        let n = 64.min(960 - at);
        publish(&mut w, 1, at as u64, &[0.125; 128][..n * 2]);
        assert_eq!(r.service(&mut out, n, unity()), Ok(n));
    }
    assert!(port.take_output_reply().is_none());
    publish(&mut w, 1, 960, &[0.125; 2]);
    assert_eq!(r.service(&mut out, 1, unity()), Ok(1));
    out.clock_fail = true;
    assert_eq!(r.poll(&mut out), Err(Error::Clock));
    let receipt = port.take_output_reply().unwrap();
    assert_eq!(
        receipt.span.span,
        pcm::FrameSpan {
            start: 977,
            frames: 1
        }
    );
    assert_eq!(r.dsp().unwrap().output_progress().accepted_frames, 960);
    assert_eq!(r.submissions().content, 961);
    assert_eq!(r.submissions().silence, 17);
}

#[test]
fn output_late_activation_reanchors_preceding_unplanned_scalar_and_busy_retains_command() {
    let (mut w, mut r, _, mut port) = rig();
    let mut out = Output::default();
    publish(&mut w, 1, 0, &[0.125; 34]);
    assert_eq!(
        r.service(&mut out, 17, pcm::Gain::new(0.25, false).unwrap()),
        Ok(17)
    );
    let command = output_command(1, pcm::Precision::F64, 0.0, 1.0);
    port.submit_output(command).unwrap();
    let pending = output_command(2, pcm::Precision::F64, 1.0, 0.0);
    assert_eq!(
        port.submit_output(pending).unwrap_err().revision,
        pending.revision
    );
    publish(&mut w, 1, 17, &[0.125; 34]);
    assert_eq!(r.service(&mut out, 17, unity()), Ok(17));
    let plan = command.plan.reanchor_from(0.25).unwrap();
    let mut expected = [0.125; 34];
    apply_output_gain_ramp_f64(&plan, 0, 2, &mut expected).unwrap();
    let actual: Vec<_> = out.bytes[17 * 16..out.len]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(actual, expected);
    assert!(port.submit_output(pending).is_ok());
    assert!(port.submit_output(command).is_err());
}

#[test]
fn output_mixed_a_b_reanchors_after_actual_a_slice_and_native_failure_never_commits() {
    for fail in [false, true] {
        let old = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
        let mut next = prepared(2, 2, pcm::Precision::F64, 0.0, &[]);
        next.readiness.running = BoundedVec::new(vec![old.key.clone()]).unwrap();
        next.prepare_transition_from(&old).unwrap();
        let (mut w, mut r, _, mut port) = rig();
        let first = output_command(1, pcm::Precision::F64, 0.0, 1.0);
        let next_output = output_command(2, pcm::Precision::F64, 1.0, 0.0);
        send(&mut port, old);
        port.submit_output(first).unwrap();
        publish(&mut w, 1, 0, &[0.125; 32]);
        publish(&mut w, 2, 0, &[0.125; 64]);
        let gate = Arc::new(crate::playback::test_hooks::Gate::default());
        let hold = gate.arm();
        r.dsp_slice_gate = Some(gate.clone());
        let producer = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !gate.reached.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < deadline, "A slice not reached");
                std::thread::yield_now();
            }
            send(&mut port, next);
            port.submit_output(next_output).unwrap();
            drop(hold);
            port
        });
        let mut out = Output {
            fail,
            ..Default::default()
        };
        let result = crate::playback::pcm::assert_no_heap(|| r.service(&mut out, 48, unity()));
        let mut port = producer.join().unwrap();
        assert_eq!(
            result,
            if fail {
                Err(Error::WriteFailed)
            } else {
                Ok(48)
            }
        );
        let progress = r.dsp().unwrap().output_progress();
        assert_eq!(progress.staged_revision.unwrap().get(), 2);
        assert_eq!(progress.staged_frames, 32);
        assert_eq!(progress.accepted_frames, if fail { 0 } else { 32 });
        assert!(port.take_output_reply().is_none());
        let report = replies(&mut port);
        assert_eq!(
            report
                .iter()
                .filter(|r| r.state == contract::DspState::Applied)
                .count(),
            if fail { 0 } else { 2 }
        );
        if fail {
            assert_eq!(r.service(&mut out, 48, unity()), Err(Error::WriteFailed));
        } else {
            let mut expected = [0.125; 96];
            apply_output_gain_ramp_f64(&first.plan, 0, 2, &mut expected[..32]).unwrap();
            let actual = first.plan.target_at(16).unwrap();
            let ramp = next_output.plan.reanchor_from(actual).unwrap();
            apply_output_gain_ramp_f64(&ramp, 0, 2, &mut expected[32..]).unwrap();
            let actual: Vec<_> = out.bytes[..out.len]
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect();
            assert_eq!(actual, expected);
        }
        assert_eq!(out.writes, 1);
        assert_eq!(r.submissions().content, if fail { 0 } else { 48 });
    }
}

#[test]
fn output_held_unity_returns_to_original_integer_pack_without_reusing_float_output() {
    let (mut w, mut r, _, mut port) = rig();
    send(&mut port, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    port.submit_output(output_command(1, pcm::Precision::F64, 1.0, 1.0))
        .unwrap();
    let mut out = Output::default();
    for at in (0..960).step_by(64) {
        publish(&mut w, 1, at as u64, &[0.125; 128]);
        assert_eq!(r.service(&mut out, 64, unity()), Ok(64));
        replies(&mut port);
    }
    let Scratch::F64 { output, .. } = &mut r.dsp.as_mut().unwrap().scratch else {
        panic!()
    };
    output.fill(f64::NAN); // The old original-I32 path must not read this scratch.
    publish(&mut w, 1, 960, &[0.125; 34]);
    let mut slot = r.ready.pop().unwrap();
    slot.data = Data::I32(vec![0x10000000; 512].into_boxed_slice());
    slot.rep = pcm::Representation::I32 { valid_bits: 32 };
    slot.policy = pcm::PrecisionPolicy::Adaptive;
    slot.bypass = true;
    let mut expected = [0_u8; 17 * 16];
    slot.pack(0, 17, unity(), pcm::Encoding::Float64, &mut expected)
        .unwrap();
    w.ready.push(slot).unwrap_or_else(|_| panic!());
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| r.service(
            &mut out,
            17,
            pcm::Gain::new(0.5, false).unwrap()
        )),
        Ok(17)
    );
    assert_eq!(&out.bytes[960 * 16..out.len], &expected);
    let Scratch::F64 { output, .. } = &r.dsp().unwrap().scratch else {
        panic!()
    };
    assert!(output.iter().all(|x| x.is_nan()));
    assert_eq!(
        port.take_output_reply().unwrap().span.span,
        pcm::FrameSpan {
            start: 960,
            frames: 17
        }
    );
}
#[test]
fn partial_slices_apply_only_after_native_acceptance_and_preserve_slot_bytes() {
    let (mut w, mut r, _, mut p) = rig();
    let mut output = Output::default();
    publish(&mut w, 1, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, -6.0, &[]));
    assert_eq!(r.service(&mut output, 17, unity()), Ok(17));
    let reply = replies(&mut p);
    assert_eq!(reply.len(), 1);
    assert_eq!(reply[0].state, contract::DspState::Applied);
    assert_eq!(
        reply[0].span.unwrap().span,
        pcm::FrameSpan {
            start: 0,
            frames: 17
        }
    );
    assert_eq!(r.dsp().unwrap().accepted_frames(), 17);
    let Data::F64(original) = &r.current.as_ref().unwrap().data else {
        panic!()
    };
    assert_eq!(&original[..128], &[0.25; 128]);
    assert_eq!(r.service(&mut output, 47, unity()), Ok(47));
    assert!(replies(&mut p).is_empty());
    assert_eq!(r.dsp().unwrap().accepted_frames(), 64);
}
#[test]
fn failed_or_uncertain_native_write_is_terminal_without_applied_or_replay() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, -6.0, &[]));
    let mut output = Output {
        fail: true,
        ..Default::default()
    };
    assert_eq!(r.service(&mut output, 64, unity()), Err(Error::WriteFailed));
    assert!(
        replies(&mut p)
            .iter()
            .all(|r| r.state != contract::DspState::Applied)
    );
    assert_eq!(r.dsp().unwrap().accepted_frames(), 0);
    output.fail = false;
    assert_eq!(r.service(&mut output, 64, unity()), Err(Error::WriteFailed));
    assert_eq!(output.writes, 1);
}
#[test]
fn accepted_write_then_clock_fault_retains_exact_receipt() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    r.service(&mut output, 64, unity()).unwrap();
    output.clock_fail = true;
    assert_eq!(r.poll(&mut output), Err(Error::Clock));
    assert_eq!(replies(&mut p)[0].span.unwrap().span.frames, 64);
    assert_eq!(r.submissions().content, 64);
}
#[test]
fn cancellation_before_and_after_write_preserves_submission_linearization() {
    let (mut w, mut r, c, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    c.request(2).unwrap();
    let mut output = Output::default();
    assert_eq!(r.service(&mut output, 64, unity()), Err(Error::Canceled));
    assert_eq!(output.writes, 0);
    assert!(replies(&mut p).is_empty());
    let (mut w, mut r, c, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output {
        cancel: Some(c),
        ..Default::default()
    };
    assert_eq!(r.service(&mut output, 64, unity()), Ok(64));
    assert_eq!(replies(&mut p)[0].state, contract::DspState::Applied);
}
#[test]
fn superseded_and_unqualified_live_gain_keep_last_good_and_retire_off_render() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 384]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    r.service(&mut output, 32, unity()).unwrap();
    replies(&mut p);
    send(&mut p, prepared(1, 2, pcm::Precision::F64, -6.0, &[]));
    p.desire(DspRevision::new(3).unwrap()).unwrap();
    r.service(&mut output, 32, unity()).unwrap();
    assert_eq!(replies(&mut p)[0].state, contract::DspState::Superseded);
    send(&mut p, prepared(1, 3, pcm::Precision::F64, -6.0, &[]));
    r.service(&mut output, 32, unity()).unwrap();
    let result = replies(&mut p);
    assert_eq!(result[0].state, contract::DspState::Rejected);
    assert_eq!(result[0].reason, Some(DspReason::PrimingUnqualified));
    assert_eq!(
        r.dsp
            .as_ref()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        1
    );
}
#[test]
fn compatible_gapless_boundary_is_sample_identical_to_unsplit_with_retained_iir() {
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 80.0,
        gain_db: -3.0,
        q: 2.0,
    }];
    let samples: Vec<_> = (0..512)
        .map(|i| {
            if i == 0 {
                0.5
            } else {
                ((i as f64) * 0.03).sin() * 0.05
            }
        })
        .collect();
    let run = |split: bool| {
        let (mut w, mut r, _, mut p) = rig();
        let mut output = Output::default();
        publish(&mut w, 1, 0, &samples[..256]);
        publish(
            &mut w,
            if split { 2 } else { 1 },
            if split { 0 } else { 128 },
            &samples[256..],
        );
        send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &bands));
        r.service(&mut output, 128, unity()).unwrap();
        replies(&mut p);
        if split {
            send(&mut p, prepared(2, 1, pcm::Precision::F64, 0.0, &bands));
        }
        r.service(&mut output, 128, unity()).unwrap();
        assert_eq!(r.submissions().content, 256);
        assert_eq!(r.dsp().unwrap().accepted_frames(), 256);
        output.bytes[..output.len].to_vec()
    };
    assert_eq!(run(false), run(true));
}
#[test]
fn stale_b_readiness_is_refused_before_any_b_bytes_are_submitted() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    publish(&mut w, 2, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    r.service(&mut output, 64, unity()).unwrap();
    replies(&mut p);
    send(&mut p, prepared(2, 2, pcm::Precision::F64, 0.0, &[]));
    p.desire(DspRevision::new(3).unwrap()).unwrap();
    assert_eq!(
        r.service(&mut output, 64, unity()),
        Err(Error::HandoffNotReady)
    );
    assert_eq!(output.writes, 1);
    assert_eq!(r.submissions().content, 64);
}
#[test]
fn active_nonfinite_input_halts_before_unsubmitted_invalid_samples_escape() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[f64::NAN; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    assert_eq!(
        r.service(&mut output, 64, unity()),
        Err(Error::Dsp(DspError::NonFiniteInput))
    );
    assert_eq!(output.writes, 0);
    assert_eq!(replies(&mut p)[0].reason, Some(DspReason::NumericalFault));
}
#[test]
fn normalized_integer_routes_keep_policy_width_and_original_lease() {
    for (bits, policy, precision) in [
        (24, pcm::PrecisionPolicy::Adaptive, pcm::Precision::F32),
        (24, pcm::PrecisionPolicy::ForceF64, pcm::Precision::F64),
        (32, pcm::PrecisionPolicy::Adaptive, pcm::Precision::F64),
    ] {
        let (mut w, mut r, _, mut p) = rig_precision(precision);
        let mut slot = w.returned.pop().unwrap();
        slot.data = Data::I32(vec![0x20000000; 512].into_boxed_slice());
        slot.rep = pcm::Representation::I32 { valid_bits: bits };
        slot.policy = policy;
        slot.meta = Some(pcm::BlockMeta {
            identity: identity(1),
            layout: w.tuple.layout(),
            rate: 48000,
            frames: 64,
            presentation: pcm::FrameSpan {
                start: 0,
                frames: 64,
            },
            output_span: pcm::FrameSpan {
                start: 0,
                frames: 64,
            },
            source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
            output_phase: pcm::Fraction::ZERO,
            active_channels: 3,
        });
        w.ready.push(slot).unwrap_or_else(|_| panic!());
        send(&mut p, prepared(1, 1, precision, -6.0, &[]));
        let mut output = Output::default();
        r.service(&mut output, 17, unity()).unwrap();
        let value = f64::from_le_bytes(output.bytes[..8].try_into().unwrap());
        assert!((0.12..0.13).contains(&value));
        let Data::I32(original) = &r.current.as_ref().unwrap().data else {
            panic!()
        };
        assert!(original.iter().all(|x| *x == 0x20000000));
        assert_eq!(replies(&mut p)[0].state, contract::DspState::Applied);
    }
}
#[cfg(windows)]
#[test]
fn actual_pack_service_and_descriptor_retirement_allocate_zero_rust_bytes() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 384]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    let (result, calls, bytes) = crate::performance_support::allocations(|| {
        crate::playback::pcm::assert_no_heap(|| r.service(&mut output, 32, unity()))
    });
    result.unwrap();
    assert_eq!((calls, bytes), (0, 0));
    replies(&mut p);
    send(&mut p, prepared(1, 2, pcm::Precision::F64, -6.0, &[]));
    let (result, calls, bytes) = crate::performance_support::allocations(|| {
        crate::playback::pcm::assert_no_heap(|| r.service(&mut output, 32, unity()))
    });
    result.unwrap();
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(replies(&mut p)[0].state, contract::DspState::Rejected);
}
#[test]
fn retained_capture_reference_prevents_third_raw_payload_after_binding_release() {
    use crate::playback::session::source::Owner;
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let owner = Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("synthetic"),
    );
    let captured = |id: u64| CapturedLoudness {
        track: crate::query::TrackId::new(id as i64).unwrap(),
        source: key(id, 1, pcm::Precision::F64).source,
        metadata_revision: None,
        availability: LoudnessAvailability::Missing,
        snapshot: None,
    };
    let a = owner.bind_loudness(1, captured(1)).unwrap();
    let b = owner.bind_loudness(2, captured(2)).unwrap();
    let retained = a.clone();
    drop(a);
    assert!(!owner.capture_available());
    assert!(owner.bind_loudness(3, captured(3)).is_err());
    drop(retained);
    assert!(owner.capture_available());
    let c = owner.bind_loudness(3, captured(3)).unwrap();
    assert_ne!(b.captured.source, c.captured.source);
    drop(b);
    drop(c);
    assert!(owner.capture_available());
}

#[test]
fn mixed_native_buffer_reports_b_in_physical_epoch_coordinates() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    publish(&mut w, 2, 0, &[0.25; 128]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    r.service(&mut output, 32, unity()).unwrap();
    replies(&mut p);
    send(&mut p, prepared(2, 1, pcm::Precision::F64, 0.0, &[]));
    r.service(&mut output, 64, unity()).unwrap();
    let events = replies(&mut p);
    let applied = events
        .iter()
        .find(|e| e.state == contract::DspState::Applied)
        .unwrap();
    assert_eq!(applied.identity, identity(2));
    assert_eq!(
        applied.span.unwrap().span,
        pcm::FrameSpan {
            start: 64,
            frames: 32
        }
    );
    assert_eq!(r.submissions().content, 96);
    assert_eq!(r.dsp().unwrap().accepted_frames(), 96);
}
#[test]
fn reply_pressure_keeps_active_audio_and_retains_unsent_owner() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 384]);
    send(&mut p, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let mut output = Output::default();
    r.service(&mut output, 32, unity()).unwrap(); // one unconsumed Applied
    send(&mut p, prepared(1, 2, pcm::Precision::F64, -6.0, &[]));
    r.service(&mut output, 32, unity()).unwrap();
    send(&mut p, prepared(1, 3, pcm::Precision::F64, -6.0, &[]));
    let unsent = prepared(1, 4, pcm::Precision::F64, -6.0, &[]);
    assert!(p.submit(unsent).is_err());
    // The transaction lane is now sized for its declared worst schedule.
    // Explicitly retain all but two cells to preserve this pressure oracle.
    let filler = Receipt {
        token: OperationToken::new(999).unwrap(),
        revision: DspRevision::new(999).unwrap(),
        identity: identity(1),
        state: contract::DspState::Rejected,
        span: None,
        reason: Some(DspReason::Stale),
    };
    let lane = &mut r.dsp.as_mut().unwrap().replies;
    while lane.slots() > 2 {
        assert!(
            lane.push(Reply {
                receipt: filler,
                retired: None
            })
            .is_ok()
        );
    }
    r.service(&mut output, 32, unity()).unwrap();
    assert_eq!(
        r.dsp
            .as_ref()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        1
    );
    let observed = replies(&mut p);
    assert_eq!(observed.iter().filter(|r| r.token.get() != 999).count(), 2);
    assert!(
        observed
            .iter()
            .filter(|r| r.token.get() == 999)
            .all(|r| r.span.is_none())
    );
    r.service(&mut output, 32, unity()).unwrap();
    assert_eq!(replies(&mut p)[0].state, contract::DspState::Rejected);
}
#[test]
fn stale_metadata_seal_is_rejected_and_resource_overflow_allocates_nothing() {
    let (mut w, mut r, _, mut p) = rig();
    publish(&mut w, 1, 0, &[0.25; 128]);
    let mut candidate = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
    candidate.readiness.metadata_revision = std::num::NonZeroU64::new(999);
    send(&mut p, candidate);
    let mut output = Output::default();
    r.service(&mut output, 64, unity()).unwrap();
    let events = replies(&mut p);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].reason, Some(DspReason::Stale));
    assert!(r.dsp().unwrap().transition_progress().is_none());
    assert_eq!(r.submissions().content, 64);
    assert!(output.bytes[..output.len].chunks_exact(8).all(|bytes| {
        f64::from_le_bytes(bytes.try_into().unwrap()) == 0.25
    }));
    let tuple = Tuple::new(
        384000,
        pcm::Conventional::SevenOne.layout().mask(),
        pcm::Encoding::Float64,
        super::super::super::output_policy::HeaderForm::Extensible,
    )
    .unwrap();
    let rejected = crate::playback::pcm::assert_no_heap(|| {
        Facade::reserve(tuple, 8192, pcm::Precision::F64, 512 * 1024)
    });
    assert!(matches!(rejected, Err(Error::Capacity)));
    assert!(r.dsp().unwrap().charged_bytes() <= 1024 * 1024);
}

/// The control producer publishes B only AFTER A was packed in the same actual
/// native service. This test-only gate is absent from production render code.
fn mixed_first_adoptions(fail: bool) -> (Writer, Renderer, Port, Output, Result<usize>) {
    let (mut writer, mut renderer, _, mut port) = rig();
    publish(&mut writer, 1, 0, &[0.25; 128]);
    publish(&mut writer, 2, 0, &[0.25; 256]);
    send(&mut port, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let next = prepared(2, 1, pcm::Precision::F64, 0.0, &[]);
    let gate = Arc::new(crate::playback::test_hooks::Gate::default());
    let hold = gate.arm();
    renderer.dsp_slice_gate = Some(gate.clone());
    let producer = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !gate.reached.load(Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "First slice not reached"
            );
            std::thread::yield_now();
        }
        send(&mut port, next);
        drop(hold);
        port
    });
    let mut output = Output {
        fail,
        ..Default::default()
    };
    let result =
        crate::playback::pcm::assert_no_heap(|| renderer.service(&mut output, 128, unity()));
    let port = producer.join().unwrap();
    (writer, renderer, port, output, result)
}

#[test]
fn interleaved_first_a_b_adoptions_in_one_write_report_both_exactly_once() {
    let (_writer, mut renderer, mut port, mut output, result) = mixed_first_adoptions(false);
    assert_eq!(result, Ok(128));
    let mut owned_events = Vec::new();
    while let Some(event) = port.take_reply() {
        owned_events.push(event);
    }
    assert_eq!(owned_events.len(), 3);
    assert_eq!(
        owned_events[1].retired.as_ref().unwrap().key.identity,
        identity(1)
    );
    let events: Vec<_> = owned_events.iter().map(|e| e.receipt).collect();
    drop(owned_events); // Certificate/descriptor retirement runs off render.
    assert_eq!(
        port.permits.load(Ordering::Acquire),
        1,
        "Only B remains owned"
    );
    let applied: Vec<_> = events
        .iter()
        .filter(|r| r.state == contract::DspState::Applied)
        .collect();
    assert_eq!(
        applied.len(),
        2,
        "Each accepted first-new-only key needs its own receipt"
    );
    assert_eq!(applied[0].identity, identity(1));
    assert_eq!(
        applied[0].span.unwrap().span,
        pcm::FrameSpan {
            start: 0,
            frames: 64
        }
    );
    assert_eq!(applied[1].identity, identity(2));
    assert_eq!(
        applied[1].span.unwrap().span,
        pcm::FrameSpan {
            start: 64,
            frames: 64
        }
    );
    assert_eq!(
        events.iter().map(|e| e.state).collect::<Vec<_>>(),
        [
            contract::DspState::Applied,
            contract::DspState::Superseded,
            contract::DspState::Applied
        ]
    );
    assert_eq!(renderer.dsp().unwrap().accepted_frames(), 128);
    assert_eq!(renderer.service(&mut output, 64, unity()), Ok(64));
    assert!(
        replies(&mut port).is_empty(),
        "B must neither lose nor repeat Applied"
    );
}

#[test]
fn interleaved_first_a_b_failed_write_has_no_applied_and_never_retries() {
    let (_writer, mut renderer, mut port, mut output, result) = mixed_first_adoptions(true);
    assert_eq!(result, Err(Error::WriteFailed));
    assert!(
        replies(&mut port)
            .iter()
            .all(|r| r.state != contract::DspState::Applied)
    );
    assert_eq!(renderer.dsp().unwrap().accepted_frames(), 0);
    assert_eq!(renderer.submissions().content, 0);
    output.fail = false;
    assert_eq!(
        renderer.service(&mut output, 64, unity()),
        Err(Error::WriteFailed)
    );
    assert_eq!(output.writes, 1);
    assert!(replies(&mut port).is_empty());
}

#[test]
fn interleaved_first_a_b_accepted_then_clock_fault_keeps_both_receipts() {
    let (_writer, mut renderer, mut port, mut output, result) = mixed_first_adoptions(false);
    assert_eq!(result, Ok(128));
    output.clock_fail = true;
    assert_eq!(renderer.poll(&mut output), Err(Error::Clock));
    let events = replies(&mut port);
    let applied: Vec<_> = events
        .iter()
        .filter(|r| r.state == contract::DspState::Applied)
        .collect();
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[0].identity, identity(1));
    assert_eq!(applied[1].identity, identity(2));
    assert_eq!(
        applied[1].span.unwrap().span,
        pcm::FrameSpan {
            start: 64,
            frames: 64
        }
    );
    assert_eq!(renderer.dsp().unwrap().accepted_frames(), 128);
    assert_eq!(renderer.submissions().content, 128);
}

#[test]
fn interleaved_third_adoption_preserves_each_receipt_until_native_commit() {
    let (mut writer, mut renderer, _, mut port) = rig();
    publish(&mut writer, 1, 0, &[0.25; 64]);
    for start in [0, 32, 64] {
        publish(&mut writer, 2, start, &[0.25; 64]);
    }
    send(&mut port, prepared(1, 1, pcm::Precision::F64, 0.0, &[]));
    let b = prepared(2, 1, pcm::Precision::F64, 0.0, &[]);
    let c = prepared(2, 2, pcm::Precision::F64, 0.0, &[]);
    let first = Arc::new(crate::playback::test_hooks::Gate::default());
    let second = Arc::new(crate::playback::test_hooks::Gate::default());
    let hold_first = first.arm();
    let hold_second = second.arm();
    renderer.dsp_slice_gate = Some(first.clone());
    renderer.dsp_second_slice_gate = Some(second.clone());
    let producer = std::thread::spawn(move || {
        let wait = |gate: &crate::playback::test_hooks::Gate| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !gate.reached.load(Ordering::Acquire) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Expected physical slice"
                );
                std::thread::yield_now();
            }
        };
        wait(&first);
        send(&mut port, b);
        drop(hold_first);
        wait(&second);
        assert!(
            port.take_reply().is_none(),
            "A Applied/retirement must wait for native resolution"
        );
        send(&mut port, c);
        drop(hold_second);
        port
    });
    let mut output = Output::default();
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| renderer.service(&mut output, 96, unity())),
        Ok(96)
    );
    let mut port = producer.join().unwrap();
    let events = replies(&mut port);
    let applied: Vec<_> = events
        .iter()
        .filter(|e| e.state == contract::DspState::Applied)
        .collect();
    assert_eq!(applied.len(), 3);
    assert_eq!(applied[0].identity, identity(1));
    assert_eq!(applied[1].identity, identity(2));
    assert_eq!(applied[1].revision.get(), 1);
    assert_eq!(applied[2].identity, identity(2));
    assert_eq!(applied[2].revision.get(), 2);
    assert_eq!(
        applied[2].span.unwrap().span,
        pcm::FrameSpan { start: 64, frames: 32 }
    );
    assert_eq!(
        renderer
            .dsp
            .as_ref()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        2
    );
    assert_eq!(
        crate::playback::pcm::assert_no_heap(|| renderer.service(&mut output, 32, unity())),
        Ok(32)
    );
    assert!(replies(&mut port).is_empty(), "committed receipts must not repeat");
}

#[path = "eq_reply_capacity_controls.rs"]
mod capacity_controls;

// Campaign controls bind actual R constructors and native transaction methods.
// No endpoint, timing sleep, private audio or synthetic acceptance permit.
#[cfg(test)]
mod generalized_native {
    use super::*;
    use std::{cell::Cell, cell::RefCell, rc::Rc, thread};
    struct GeneratedPin(Rc<Cell<usize>>);
    impl worker::Lease for GeneratedPin {
        fn validate(&mut self) -> core::result::Result<(), SourceFault> {
            Ok(())
        }
    }
    impl Drop for GeneratedPin {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }
    struct GeneratedFactory {
        retired: Rc<Cell<usize>>,
        pins: Rc<Cell<usize>>,
    }
    struct GeneratedSource {
        segment: worker::Segment,
        cursor: usize,
        f32_samples: Vec<f32>,
        f64_samples: Vec<f64>,
        retired: Rc<Cell<usize>>,
    }
    impl worker::Source for GeneratedSource {
        fn decode_generation(&self) -> u64 {
            1
        }
        fn read(
            &mut self,
            identity: pcm::Identity,
        ) -> core::result::Result<worker::Read<'_>, SourceFault> {
            if identity != self.segment.identity {
                return Err(SourceFault::SourceChanged);
            }
            if self.cursor == 4096 {
                return Ok(worker::Read::VerifiedEnd { source_end: 4096 });
            }
            let start = self.cursor;
            let n = (4096 - start).min(512);
            self.cursor += n;
            let c = self.segment.spec.layout.channels();
            let samples = match self.segment.spec.native {
                pcm::NativeSample::F32 => processing::SuppliedSamples::F32(
                    pcm::Samples::Interleaved(&self.f32_samples[start * c..(start + n) * c]),
                ),
                _ => processing::SuppliedSamples::F64(pcm::Samples::Interleaved(
                    &self.f64_samples[start * c..(start + n) * c],
                )),
            };
            Ok(worker::Read::Chunk(processing::Input {
                samples,
                frames: n,
                source_start: start as u64,
                spec: self.segment.spec,
                identity,
            }))
        }
        fn seek(
            &mut self,
            _: worker::SourceFence,
            _: u64,
        ) -> core::result::Result<(), SourceFault> {
            Err(SourceFault::Unsupported)
        }
        fn retire(&mut self) -> core::result::Result<(), SourceFault> {
            self.retired.set(self.retired.get() + 1);
            Ok(())
        }
    }
    impl worker::Provider for GeneratedFactory {
        fn validate(&mut self, _: &worker::Segment) -> core::result::Result<(), SourceFault> {
            Ok(())
        }
        fn pin(
            &mut self,
            _: &worker::Segment,
        ) -> core::result::Result<Box<dyn worker::Lease>, SourceFault> {
            Ok(Box::new(GeneratedPin(self.pins.clone())))
        }
        fn open(
            &mut self,
            segment: &worker::Segment,
            _: Cancellation,
        ) -> core::result::Result<Box<dyn worker::Source>, SourceFault> {
            let samples = 4096 * segment.spec.layout.channels();
            Ok(Box::new(GeneratedSource {
                segment: segment.clone(),
                cursor: 0,
                f32_samples: vec![0.125; samples],
                f64_samples: vec![0.125; samples],
                retired: self.retired.clone(),
            }))
        }
    }
    struct NoTime;
    impl worker::Clock for NoTime {
        fn now(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }
    struct GeneratedFixture {
        segment: u64,
        precision: pcm::Precision,
        source_mask: u32,
        incarnation: worker::WorkerIncarnation,
        facts: Arc<processing::ConversionFacts>,
        samples: Vec<f64>,
        worker: worker::Worker<GeneratedFactory>,
        renderer: Renderer,
        retired: Rc<Cell<usize>>,
        pins: Rc<Cell<usize>>,
    }
    impl GeneratedFixture {
        fn new(segment: u64, precision: pcm::Precision, source_mask: u32) -> Self {
            let source_layout = pcm::Layout::from_mask(source_mask).unwrap();
            let output_layout = pcm::Layout::from_mask(3).unwrap();
            let native = if precision == pcm::Precision::F32 {
                pcm::NativeSample::F32
            } else {
                pcm::NativeSample::F64
            };
            let decision = super::super::super::super::output_policy::shared_decision(
                EndpointKey {
                    id: "render-generalized-original-worker".into(),
                    generation: 1,
                },
                super::super::super::super::output_policy::Source {
                    rate: 48000,
                    layout: source_layout,
                    native,
                },
                Preferences::default(),
                Tuple::new(
                    48000,
                    3,
                    pcm::Encoding::Float64,
                    super::super::super::super::output_policy::HeaderForm::Extensible,
                )
                .unwrap()
                .wire(),
            )
            .unwrap();
            let spec = pcm::StreamSpec {
                rate: 48000,
                layout: source_layout,
                native,
                organization: pcm::Organization::Interleaved,
                exact_presentation_total: Some(4096),
                trim_owner: pcm::TrimOwner::Symphonia,
                trim: pcm::TrimStatus::Verified {
                    leading: 0,
                    trailing: 0,
                },
                timebase: pcm::Rational::new(1, 48000).unwrap(),
                revision: 1,
            };
            let source = worker::Segment {
                spec,
                identity: identity(segment),
                decision: decision.clone(),
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: false,
                decode_generation: 1,
            };
            let (writer, mut renderer, _) = transport(&decision, fence(), 512, 512).unwrap();
            let retired = Rc::new(Cell::new(0));
            let pins = Rc::new(Cell::new(0));
            let mut worker = worker::Worker::new(
                GeneratedFactory {
                    retired: retired.clone(),
                    pins: pins.clone(),
                },
                writer,
            );
            worker.start(source, None).unwrap();
            let incarnation = worker.incarnation().unwrap();
            let facts = Arc::new(worker.conversion_facts().unwrap());
            assert!(incarnation.matches(*facts));
            let mut samples = Vec::new();
            for _ in 0..128 {
                let progress = worker.pump(&NoTime).unwrap();
                while let Ok(slot) = renderer.ready.pop() {
                    let meta = slot.meta.unwrap();
                    assert_eq!(slot.worker_incarnation(), Some(incarnation));
                    assert_eq!(
                        meta.output_span.start,
                        (samples.len() / output_layout.channels()) as u64
                    );
                    let n = meta.frames * output_layout.channels();
                    match &slot.data {
                        Data::F32(v) => samples.extend(v[..n].iter().map(|v| f64::from(*v))),
                        Data::F64(v) => samples.extend_from_slice(&v[..n]),
                        _ => panic!("floating generated worker"),
                    }
                    assert!(renderer.returned.push(slot).is_ok());
                }
                if matches!(progress, worker::Progress::ProducedEnd(_)) {
                    break;
                }
            }
            assert_eq!(samples.len(), 4096 * output_layout.channels());
            Self {
                segment,
                precision,
                source_mask,
                incarnation,
                facts,
                samples,
                worker,
                renderer,
                retired,
                pins,
            }
        }
        fn finish(&mut self) {
            let _ = self.worker.writer().control.request(2);
            let _ = self.renderer.service(&mut Output::default(), 1, unity());
            let _ = self.worker.retire();
        }
    }
    impl Drop for GeneratedFixture {
        fn drop(&mut self) {
            self.finish();
        }
    }
    thread_local! {static GENERATED:RefCell<Vec<GeneratedFixture>>=const{RefCell::new(Vec::new())};}
    fn generated<R>(
        segment: u64,
        precision: pcm::Precision,
        mask: u32,
        read: impl FnOnce(&GeneratedFixture) -> R,
    ) -> R {
        GENERATED.with(|fixtures| {
            let mut fixtures = fixtures.borrow_mut();
            let index = fixtures
                .iter()
                .position(|f| {
                    f.segment == segment && f.precision == precision && f.source_mask == mask
                })
                .unwrap_or_else(|| {
                    fixtures.push(GeneratedFixture::new(segment, precision, mask));
                    fixtures.len() - 1
                });
            read(&fixtures[index])
        })
    }
    fn worker_record(
        segment: u64,
        precision: pcm::Precision,
        mask: u32,
    ) -> worker::WorkerIncarnation {
        generated(segment, precision, mask, |f| f.incarnation)
    }
    fn slot_for(
        segment: u64,
        precision: pcm::Precision,
        mask: u32,
        start: u64,
        frames: usize,
    ) -> Slot {
        generated(segment, precision, mask, |f| {
            let range = start as usize * 2..(start as usize + frames) * 2;
            let samples = &f.samples[range];
            let data = if precision == pcm::Precision::F32 {
                Data::F32(
                    samples
                        .iter()
                        .map(|v| *v as f32)
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                )
            } else {
                Data::F64(samples.to_vec().into_boxed_slice())
            };
            Slot {
                data,
                rep: f.incarnation.supplied(),
                incarnation: Some(f.incarnation),
                policy: pcm::PrecisionPolicy::Adaptive,
                bypass: false,
                meta: Some(pcm::BlockMeta {
                    identity: identity(segment),
                    layout: pcm::Layout::from_mask(3).unwrap(),
                    rate: 48000,
                    frames,
                    presentation: pcm::FrameSpan {
                        start,
                        frames: frames as u64,
                    },
                    output_span: pcm::FrameSpan {
                        start,
                        frames: frames as u64,
                    },
                    source_frames_per_output_frame: pcm::Rational::new(1, 1).unwrap(),
                    output_phase: pcm::Fraction::ZERO,
                    active_channels: f.facts.active_channels(),
                }),
            }
        })
    }

    fn extent(sequence: u64, start: u64, frames: usize) -> NativeTransactionExtent {
        NativeTransactionExtent::new(
            NativeTransactionId::new(
                std::num::NonZeroU64::MIN,
                std::num::NonZeroU64::MIN,
                std::num::NonZeroU64::new(sequence).unwrap(),
            ),
            pcm::FrameSpan {
                start,
                frames: frames as u64,
            },
        )
        .unwrap()
    }
    fn intent(revision: u64, bypassed: bool) -> ProcessingIntent {
        let mut document = EqDocument::default();
        document.revision = DocumentRevision::new(revision).unwrap();
        document.processing_bypassed = bypassed;
        let mut profile = document.profiles.as_slice()[0].clone();
        profile.revision = ProfileRevision::new(revision).unwrap();
        document.profiles = BoundedVec::new(vec![profile]).unwrap();
        ProcessingIntent::capture(&document, DspRevision::new(revision).unwrap()).unwrap()
    }
    fn bound(revision: u64, bands: &[BandSpec]) -> Box<Prepared> {
        let mut bank = prepared(1, revision, pcm::Precision::F64, 0.0, bands);
        bank.bind_processing(
            intent(revision, false),
            worker_record(1, pcm::Precision::F64, 3).representation(),
            worker_record(1, pcm::Precision::F64, 3).source_binding(),
        )
        .unwrap();
        bank.require_general_render().unwrap();
        bank
    }
    fn setup() -> (Facade, Port) {
        let (_, mut renderer, _, port) = rig();
        (renderer.dsp.take().unwrap(), port)
    }
    fn slot(start: u64, frames: usize) -> Slot {
        slot_for(1, pcm::Precision::F64, 3, start, frames)
    }
    fn fence() -> Fence {
        Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        }
    }
    fn publish(port: &mut Port, bank: Box<Prepared>) {
        port.desire_processing(bank.processing.unwrap().intent)
            .unwrap();
        assert!(port.submit(bank).is_ok());
    }
    fn append(facade: &mut Facade, slot: &Slot, offset: usize, n: usize, start: u64) -> Vec<u8> {
        let mut bytes = vec![0; n * 16];
        facade
            .pack(
                slot,
                offset,
                n,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                start,
            )
            .unwrap();
        bytes
    }
    fn drain(port: &mut Port) {
        while port.take_reply().is_some() {}
        while port.take_processing_reply().is_some() {}
        while port.take_output_reply().is_some() {}
        while port.take_processing_basis().is_some() {}
        while port.take_preparation_basis().is_some() {}
        while port.take_processing_retirement().is_some() {}
    }
    fn accept(facade: &mut Facade, txn: NativeTransactionExtent) {
        facade.before_transaction_write(txn).unwrap();
        facade.commit_transaction(txn);
    }

    #[test]
    fn native_transaction_twelve_pieces_have_one_exact_content_receipt_after_success() {
        let (mut f, mut p) = setup();
        publish(&mut p, bound(1, &[]));
        let txn = extent(1, 0, 384);
        let input = slot(0, 384);
        f.begin_transaction(txn).unwrap();
        for i in 0..12 {
            append(&mut f, &input, i * 32, 32, (i * 32) as u64);
            assert!(p.take_processing_reply().is_none());
        }
        assert_eq!(f.native_regions().len(), 1);
        assert_eq!(f.accepted_frames(), 0);
        accept(&mut f, txn);
        let actual = p.take_processing_reply().unwrap();
        assert_eq!(actual.content().transaction(), txn.id());
        assert_eq!(actual.content().physical(), txn.physical());
        assert_eq!(actual.content().content_output(), txn.physical());
        assert_eq!(
            actual.phase(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::ScalarOnly)
        );
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 384);
    }
    #[test]
    fn edit_between_arithmetic_slices_waits_for_next_native_transaction() {
        let (mut f, mut p) = setup();
        publish(&mut p, bound(1, &[]));
        let txn = extent(1, 0, 64);
        let input = slot(0, 64);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &input, 0, 32, 0);
        publish(&mut p, bound(2, &[]));
        append(&mut f, &input, 32, 32, 32);
        assert_eq!(f.active.as_ref().unwrap().key.dsp_revision.get(), 1);
        accept(&mut f, txn);
        assert_eq!(
            p.take_processing_reply().unwrap().intent(),
            intent(1, false)
        );
        drain(&mut p);
        let next = extent(2, 64, 32);
        f.begin_transaction(next).unwrap();
        append(&mut f, &slot(64, 32), 0, 32, 64);
        accept(&mut f, next);
        assert_eq!(
            p.take_processing_reply().unwrap().intent(),
            intent(2, false)
        );
    }
    #[test]
    fn native_abort_suppresses_all_unsubmitted_observations_and_poison_prevents_reuse() {
        let (mut f, mut p) = setup();
        publish(&mut p, bound(1, &[]));
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 64), 0, 64, 0);
        f.abort(Error::WriteFailed);
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 0);
        assert!(
            replies(&mut p)
                .iter()
                .all(|r| r.state != contract::DspState::Applied)
        );
        assert_eq!(
            f.begin_transaction(extent(2, 64, 64)),
            Err(Error::Invariant)
        );
        assert!(f.active.is_some());
    }
    #[test]
    fn foreign_or_noncontiguous_slice_refuses_before_numerical_evolution() {
        let (mut f, _) = setup();
        f.begin_transaction(extent(1, 0, 64)).unwrap();
        let input = slot(0, 64);
        let mut bytes = [0; 16];
        assert_eq!(
            f.pack(
                &input,
                0,
                1,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                1
            ),
            Err(Error::Stale)
        );
        assert_eq!(f.staged_frames, 0);
        assert_eq!(f.accepted_frames(), 0);
    }
    #[test]
    fn padding_only_native_acceptance_has_no_processing_applied() {
        let (mut f, mut p) = setup();
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        accept(&mut f, txn);
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 0);
    }
    #[test]
    fn receipt_capacity_is_reserved_before_new_transaction_or_state_advance() {
        let (mut f, mut p) = setup();
        publish(&mut p, bound(1, &[]));
        for sequence in 1..=2 {
            let start = (sequence - 1) * 32;
            let txn = extent(sequence, start, 32);
            f.begin_transaction(txn).unwrap();
            append(&mut f, &slot(start, 32), 0, 32, start);
            accept(&mut f, txn);
            while p.take_reply().is_some() {}
        }
        let before = f.accepted_frames();
        assert_eq!(f.begin_transaction(extent(3, 64, 32)), Err(Error::Capacity));
        assert_eq!(f.accepted_frames(), before);
        p.take_processing_reply().unwrap();
        assert!(f.begin_transaction(extent(3, 64, 32)).is_ok());
    }
    #[test]
    fn dedicated_scalar_matches_p_and_neutral_carrier_gain_does_not_execute() {
        let (mut f, mut p) = setup();
        let mut bank = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
        let matrix = MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(bank.key.layout, bank.key.layout, pcm::IncludeLfe::Off)
                .unwrap(),
            48000,
            48000,
        )
        .unwrap();
        let scalar =
            processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
                gain: GainInput {
                    requested_db: -7.0,
                    peak: PeakInput::Unknown,
                },
                suppress_boosts: false,
                rate: 48000,
                precision: pcm::Precision::F64,
                matrix,
                basis: bank.compiled.input_basis(),
            })
            .unwrap();
        bank.bind_scalar(
            scalar,
            intent(1, false),
            worker_record(1, pcm::Precision::F64, 3).representation(),
            worker_record(1, pcm::Precision::F64, 3).source_binding(),
        )
        .unwrap();
        bank.require_general_render().unwrap();
        publish(&mut p, bank);
        let txn = extent(1, 0, 64);
        let input = slot(0, 64);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &input, 0, 64, 0);
        let mut expected = [0.0; 128];
        scalar.process_f64(&[0.125; 128], &mut expected).unwrap();
        let actual: Vec<u64> = bytes
            .chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(actual, expected.map(f64::to_bits));
        accept(&mut f, txn);
        assert_eq!(
            p.take_processing_reply().unwrap().phase(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::ScalarOnly)
        );
    }
    #[test]
    fn fade_swap_true_zero_state_exchange_and_receipts_wait_for_native_success() {
        let (mut f, mut p) = setup();
        let old = bound(1, &[]);
        let old_view = old.preparation_view();
        publish(&mut p, old);
        let first = extent(1, 0, 32);
        f.begin_transaction(first).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, first);
        drain(&mut p);
        let mut next = bound(
            2,
            &[BandSpec {
                id: 1,
                frequency_hz: 1000.0,
                gain_db: 3.0,
                q: 1.0,
            }],
        );
        next.readiness.running = BoundedVec::new(vec![old_view.key().clone()]).unwrap();
        next.prepare_fade_swap_from_view(&old_view).unwrap();
        publish(&mut p, next);
        let mut all = Vec::new();
        for sequence in 2..=5 {
            let start = 32 + (sequence - 2) * 512;
            let txn = extent(sequence, start, 512);
            f.begin_transaction(txn).unwrap();
            all.extend(append(&mut f, &slot(start, 512), 0, 512, start));
            assert!(p.take_processing_reply().is_none());
            accept(&mut f, txn);
            drain(&mut p);
        }
        let zero = (960 - 1) * 16;
        assert_eq!(&all[zero..zero + 16], &[0; 16]);
        assert_eq!(f.active.as_ref().unwrap().key.dsp_revision.get(), 2);
        assert_eq!(f.topology.accepted.fade_out_frames, 960);
        assert_eq!(f.topology.accepted.fade_in_frames, 960);
        assert_eq!(f.topology.accepted.phase, TopologyPhase::Done);
        assert!(f.second.is_none());
    }
    #[test]
    fn supersession_before_zero_fades_healthy_old_bank_back_without_silence_hold() {
        let (mut f, mut p) = setup();
        let old = bound(1, &[]);
        let view = old.preparation_view();
        publish(&mut p, old);
        let initial = extent(1, 0, 32);
        f.begin_transaction(initial).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, initial);
        drain(&mut p);
        let mut next = bound(2, &[]);
        next.readiness.running = BoundedVec::new(vec![view.key().clone()]).unwrap();
        next.prepare_fade_swap_from_view(&view).unwrap();
        publish(&mut p, next);
        let txn = extent(2, 32, 128);
        f.begin_transaction(txn).unwrap();
        let down = append(&mut f, &slot(32, 128), 0, 128, 32);
        accept(&mut f, txn);
        drain(&mut p);
        p.desire_processing(intent(3, false)).unwrap();
        let next = extent(3, 160, 128);
        f.begin_transaction(next).unwrap();
        let up = append(&mut f, &slot(160, 128), 0, 128, 160);
        assert_eq!(f.active.as_ref().unwrap().key.dsp_revision.get(), 1);
        assert!(f.second.is_none());
        let tail = f64::from_le_bytes(down[down.len() - 8..].try_into().unwrap());
        let head = f64::from_le_bytes(up[..8].try_into().unwrap());
        assert!(head > tail && tail > 0.0);
        accept(&mut f, next);
    }
    #[test]
    fn master_precision_rebind_keeps_revision_actual_anchor_and_remaining_duration() {
        let (mut f, mut p) = setup();
        p.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.7))
            .unwrap();
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain(&mut p);
        let total = f.output.command.unwrap().plan.total_frames().get();
        let actual = f
            .output
            .command
            .unwrap()
            .plan
            .target_at(f.output.offset)
            .unwrap();
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        let result = f
            .rebind_master(
                identity(2),
                RepresentationIncarnation::new(std::num::NonZeroU64::new(2).unwrap()),
                SourceBindingSerial::new(2).unwrap(),
                pcm::Precision::F32,
                32,
                MasterIncarnationId::new(std::num::NonZeroU64::MIN),
            )
            .unwrap()
            .unwrap();
        assert_eq!(result.command_revision().get(), 1);
        assert_eq!(result.remaining_output_frames(), total - 32);
        assert_eq!(result.actual_anchor(), f64::from(actual as f32));
        assert_eq!(f.output.offset, 0);
    }
    #[test]
    fn progress_before_registration_and_acknowledge_race_remain_level_visible() {
        let progress = Arc::new(RenderProgress::default());
        let count = Arc::new(AtomicUsize::new(0));
        let signal = count.clone();
        progress
            .install_wake(Arc::new(move || {
                signal.fetch_add(1, Ordering::Relaxed);
            }))
            .unwrap();
        let before = progress.snapshot();
        progress.advance();
        assert!(progress.subscribe(before));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let seen = progress.snapshot();
        progress.advance();
        assert!(progress.acknowledge(seen));
        assert_eq!(count.load(Ordering::Relaxed), 2);
        let now = progress.snapshot();
        assert!(!progress.acknowledge(now));
        progress.advance();
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }
    #[test]
    fn dropping_one_view_does_not_release_a_still_owned_preparation() {
        let (_, mut p) = setup();
        let bank = bound(1, &[]);
        let view = bank.preparation_view();
        publish(&mut p, bank);
        let before = p.progress().snapshot();
        assert_eq!(p.preparation_owners(), 1);
        drop(view);
        assert_eq!(p.preparation_owners(), 1);
        assert_eq!(p.progress().snapshot(), before);
    }
    fn simple_key(
        segment: u64,
        revision: u64,
        bypassed: bool,
        precision: pcm::Precision,
    ) -> ProcessingDescriptorKey {
        let incarnation = worker_record(segment, precision, 3);
        let mut source_key = key(segment, revision, precision);
        source_key.source.stream.native = if precision == pcm::Precision::F32 {
            tech::Native::F32
        } else {
            tech::Native::F64
        };
        ProcessingDescriptorKey::new(
            source_key,
            intent(revision, bypassed),
            incarnation.representation(),
            incarnation.source_binding(),
        )
        .unwrap()
    }
    fn publish_simple(p: &mut Port, bank: Box<ProcessingPrepared>) {
        p.desire_processing(bank.view.key.intent()).unwrap();
        assert!(p.submit_processing(bank).is_ok());
    }
    fn drain_simple(p: &mut Port) {
        drain(p);
        while p.take_processing_return().is_some() {}
        while p.take_master_reply().is_some() {}
    }
    #[test]
    fn independent_dry_payload_writes_without_any_filter_state_or_carrier() {
        let (mut f, mut p) = setup();
        let dry =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        publish_simple(&mut p, dry);
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &slot(0, 64), 0, 64, 0);
        assert!(p.take_processing_reply().is_none());
        assert!(
            bytes
                .chunks_exact(8)
                .all(|b| f64::from_le_bytes(b.try_into().unwrap()) == 0.125)
        );
        accept(&mut f, txn);
        assert_eq!(
            p.take_processing_reply().unwrap().phase(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Bypassed)
        );
        assert!(f.active.is_none());
    }
    #[test]
    fn independent_scalar_payload_needs_no_compiled_descriptor_and_applies_once() {
        let (mut f, mut p) = setup();
        let k = simple_key(1, 1, false, pcm::Precision::F64);
        let layout = k.dsp().layout;
        let matrix = MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap();
        let plan = processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
            gain: GainInput {
                requested_db: -6.0,
                peak: PeakInput::Unknown,
            },
            suppress_boosts: false,
            rate: 48000,
            precision: pcm::Precision::F64,
            matrix,
            basis: InputBasis {
                source: 1,
                header_policy: 0,
                matrix: 1,
                src: 1,
            },
        })
        .unwrap();
        let bank = ProcessingPrepared::scalar(k, plan).unwrap();
        publish_simple(&mut p, bank);
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &slot(0, 64), 0, 64, 0);
        let mut expected = [0.0; 128];
        plan.process_f64(&[0.125; 128], &mut expected).unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
        accept(&mut f, txn);
        assert_eq!(
            p.take_processing_reply().unwrap().phase(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::ScalarOnly)
        );
        assert!(f.active.is_none());
    }
    #[test]
    fn mixed_f64_f32_f64_successors_keep_one_wire_and_actual_master_remaining_duration() {
        let (mut f, mut p) = setup();
        p.submit_output_desire(output_command(1, pcm::Precision::F64, 0.0, 0.7), 0.7)
            .unwrap();
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap(),
        );
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        for (sequence, precision) in [(2, pcm::Precision::F32), (3, pcm::Precision::F64)] {
            let at = (sequence - 1) * 32;
            let k = simple_key(sequence, 1, true, precision);
            publish_simple(&mut p, ProcessingPrepared::bypassed(k).unwrap());
            let input = slot_for(sequence, precision, 3, 0, 32);
            let txn = extent(sequence, at, 32);
            f.begin_transaction(txn).unwrap();
            append(&mut f, &input, 0, 32, at);
            assert!(p.take_master_reply().is_none());
            accept(&mut f, txn);
            let mode = p.take_processing_reply().unwrap();
            assert_eq!(mode.content().identity(), identity(sequence));
            assert_eq!(
                mode.representation(),
                worker_record(sequence, precision, 3).representation()
            );
            let receipt = p.take_master_reply().unwrap();
            assert_eq!(receipt.incarnation.command_revision().get(), 1);
            assert_eq!(receipt.incarnation.precision(), precision);
            assert_eq!(
                receipt.incarnation.remaining_output_frames(),
                960 - at as u32
            );
            if precision == pcm::Precision::F64 {
                assert_eq!(receipt.incarnation.target(), 0.7);
            }
            assert_eq!(receipt.content.transaction(), txn.id());
            drain_simple(&mut p);
        }
        assert_eq!(f.live_tuple.encoding(), pcm::Encoding::Float64);
        assert_eq!(f.master_serial, 3);
    }
    #[test]
    fn independent_return_keeps_permit_until_exact_original_view_final_release() {
        let (mut f, mut p) = setup();
        let old =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let a = extent(1, 0, 32);
        f.begin_transaction(a).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, a);
        drain(&mut p);
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(2, 1, true, pcm::Precision::F64)).unwrap(),
        );
        let input = slot_for(2, pcm::Precision::F64, 3, 0, 32);
        let b = extent(2, 32, 32);
        f.begin_transaction(b).unwrap();
        append(&mut f, &input, 0, 32, 32);
        assert!(p.take_processing_return().is_none());
        accept(&mut f, b);
        let returned = p.take_processing_return().unwrap();
        assert_eq!(returned.prepared.view.key.dsp().identity, identity(1));
        drop(returned);
        assert_eq!(p.preparation_owners(), 2);
        let before = p.progress().snapshot();
        drop(view);
        assert_eq!(p.preparation_owners(), 1);
        assert!(p.progress().snapshot() > before);
    }
    #[test]
    fn compatible_independent_b_preserves_exact_iir_history_across_source_identity() {
        let (mut f, mut p) = setup();
        let bands = [BandSpec {
            id: 1,
            frequency_hz: 1000.0,
            gain_db: 3.0,
            q: 1.0,
        }];
        let ka = simple_key(1, 1, false, pcm::Precision::F64);
        let ca = compile(ka.dsp(), 0.0, &bands);
        let reference = compile(ka.dsp(), 0.0, &bands);
        let mut state = processing::eq::DspState::new(&reference);
        let mut expected = [0.0; 256];
        state
            .process_f64(&reference, &[0.125; 256], &mut expected)
            .unwrap();
        publish_simple(&mut p, ProcessingPrepared::filtered(ka, ca).unwrap());
        let a = extent(1, 0, 64);
        f.begin_transaction(a).unwrap();
        let mut bytes = append(&mut f, &slot(0, 64), 0, 64, 0);
        accept(&mut f, a);
        drain_simple(&mut p);
        let kb = simple_key(2, 1, false, pcm::Precision::F64);
        let cb = compile(kb.dsp(), 0.0, &bands);
        publish_simple(&mut p, ProcessingPrepared::filtered(kb, cb).unwrap());
        let b = extent(2, 64, 64);
        let input = slot_for(2, pcm::Precision::F64, 3, 0, 64);
        f.begin_transaction(b).unwrap();
        bytes.extend(append(&mut f, &input, 0, 64, 64));
        accept(&mut f, b);
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
    }
    fn factual_key(
        segment: u64,
        revision: u64,
        precision: pcm::Precision,
        mask: u32,
    ) -> ProcessingDescriptorKey {
        let mut k = simple_key(segment, revision, false, precision)
            .dsp()
            .clone();
        k.source.stream.channel_mask = mask;
        let worker = worker_record(segment, precision, mask);
        ProcessingDescriptorKey::new(
            k,
            intent(revision, false),
            worker.representation(),
            worker.source_binding(),
        )
        .unwrap()
    }
    fn factual_filter(k: &ProcessingDescriptorKey, mask: u32, bands: &[BandSpec]) -> CompiledDsp {
        factual_filter_gain(k, mask, bands, 0.0)
    }
    fn factual_filter_gain(
        k: &ProcessingDescriptorKey,
        mask: u32,
        bands: &[BandSpec],
        gain: f64,
    ) -> CompiledDsp {
        let facts = generated(k.dsp().identity.segment, k.dsp().precision, mask, |f| {
            *f.facts
        });
        DspCompiler::new(DspCompiler::CACHE_BYTES)
            .unwrap()
            .compile(
                CompileRequest {
                    profile: ProfileDspSpec {
                        enabled: true,
                        bands,
                        suppress_boosts: false,
                    },
                    gain: GainInput {
                        requested_db: gain,
                        peak: PeakInput::Unknown,
                    },
                    rate: k.dsp().rate,
                    precision: k.dsp().precision,
                    matrix: facts.matrix(),
                    basis: InputBasis {
                        source: k.dsp().identity.segment,
                        header_policy: 0,
                        matrix: 1,
                        src: 1,
                    },
                    horizon: 256,
                },
                || false,
            )
            .unwrap()
    }
    #[test]
    fn prospective_general_request_waits_for_grant_commit_and_complete_intent() {
        let (mut f, mut p) = setup();
        let old =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let k = simple_key(1, 2, false, pcm::Precision::F64);
        let compiled = compile(
            k.dsp(),
            0.0,
            &[BandSpec {
                id: 1,
                frequency_hz: 1000.0,
                gain_db: 3.0,
                q: 1.0,
            }],
        );
        let mut next = ProcessingPrepared::filtered(k, compiled).unwrap();
        let ticket = next
            .reserve_live(&Arc::new(LiveFence::default()), view)
            .unwrap();
        assert!(
            p.submit_processing(next).is_ok(),
            "prospective request must enqueue before new desire"
        );
        assert!(ticket.grant().is_none());
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(32, 32), 0, 32, 32);
        assert!(f.processing_next.is_none());
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.mode(),
            ProcessingMode::Bypassed
        );
        accept(&mut f, txn);
        drain_simple(&mut p);
        let committed = ticket.grant().unwrap().commit().unwrap();
        assert!(committed.matches(&ticket));
        let txn = extent(3, 64, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(64, 32), 0, 32, 64);
        assert!(
            f.processing_next.is_none(),
            "CAS alone is not admitted intent"
        );
        accept(&mut f, txn);
        drain_simple(&mut p);
        p.desire_processing(intent(2, false)).unwrap();
        let txn = extent(4, 96, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(96, 32), 0, 32, 96);
        assert!(f.processing_next.is_some());
        assert_eq!(f.processing_fade.unwrap().phase, TopologyPhase::FadeOut);
        assert!(p.take_processing_basis().is_none());
        accept(&mut f, txn);
        let basis = p.take_processing_basis().unwrap();
        assert_eq!(basis.transaction, txn.id());
        assert_eq!(basis.phase, TopologyPhase::FadeOut);
        assert_eq!(basis.owners.iter().flatten().count(), 2);
        assert_eq!(basis.owners[0].as_ref().unwrap().intent, intent(1, true));
        assert_eq!(basis.owners[1].as_ref().unwrap().intent, intent(2, false));
    }
    #[test]
    fn prepack_capacity_refuses_before_any_native_sample_or_master_advance() {
        let (mut f, mut p) = setup();
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap(),
        );
        p.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.7))
            .unwrap();
        let txn = extent(1, 0, 32);
        let input = slot(0, 32);
        f.begin_transaction(txn).unwrap();
        let mut reservations = 0;
        let result = f.pack_with_reservation(
            &input,
            0,
            32,
            unity(),
            pcm::Encoding::Float64,
            fence(),
            0,
            &mut |r, _execute| {
                reservations += 1;
                assert_eq!(r.content.physical(), txn.physical());
                assert_eq!(r.stamp.processing().unwrap().intent, intent(1, true));
                assert_eq!(
                    r.stamp.processing().unwrap().representation,
                    worker_record(1, pcm::Precision::F64, 3).representation()
                );
                Err(Error::Capacity)
            },
        );
        assert_eq!(result, Err(Error::Capacity));
        assert_eq!(reservations, 1);
        assert_eq!(f.output.offset, 0);
        assert_eq!(f.staged_frames, 0);
        assert_eq!(f.accepted_frames(), 0);
        assert!(f.native_regions().is_empty());
        assert!(p.take_processing_reply().is_none());
        let bytes = append(&mut f, &input, 0, 32, 0);
        let mut expected = [0.125; 64];
        apply_output_gain_ramp_f64(&f.output.command.unwrap().plan, 0, 2, &mut expected).unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
        accept(&mut f, txn);
    }
    #[test]
    fn sole_worker_cutover_barrier_excludes_native_assembly_and_closes_on_abort() {
        let (mut f, mut p) = setup();
        let mut worker = p.take_worker_cutover_lane().unwrap();
        assert!(p.take_worker_cutover_lane().is_err());
        let permit = worker.try_begin().unwrap();
        assert_eq!(f.begin_transaction(extent(1, 0, 32)), Err(Error::Busy));
        drop(permit);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        assert!(matches!(worker.try_begin(), Err(Error::Busy)));
        f.abort(Error::WriteFailed);
        assert!(matches!(worker.try_begin(), Err(Error::Canceled)));
        assert!(worker.take_return().is_none());
    }
    #[test]
    fn concurrent_filter_fade_replaces_both_banks_at_incompatible_b_without_heap_or_early_return() {
        let (mut f, mut p) = setup();
        let a_bands = [BandSpec {
            id: 1,
            frequency_hz: 1000.0,
            gain_db: 3.0,
            q: 1.0,
        }];
        let next_bands = [BandSpec {
            id: 1,
            frequency_hz: 2000.0,
            gain_db: -4.0,
            q: 0.7,
        }];
        let ka = factual_key(1, 1, pcm::Precision::F64, 3);
        let old =
            ProcessingPrepared::filtered(ka.clone(), factual_filter(&ka, 3, &a_bands)).unwrap();
        let old_view = old.preparation_view();
        publish_simple(&mut p, old);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let kn = factual_key(1, 2, pcm::Precision::F64, 3);
        let mut next =
            ProcessingPrepared::filtered(kn.clone(), factual_filter(&kn, 3, &next_bands)).unwrap();
        let ticket = next
            .reserve_live(&Arc::new(LiveFence::default()), old_view.clone())
            .unwrap();
        assert!(p.submit_processing(next).is_ok());
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(32, 32), 0, 32, 32);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let _commit = ticket.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(2, false)).unwrap();
        let txn = extent(3, 64, 128);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(64, 128), 0, 128, 64);
        accept(&mut f, txn);
        let basis = p.take_processing_basis().unwrap();
        assert_eq!(basis.phase, TopologyPhase::FadeOut);
        drain_simple(&mut p);
        let old_fade = f.processing_fade.unwrap();
        assert_eq!(old_fade.offset, 128);
        // The two B descriptor cells are reserved BEFORE constructing either bank.
        let reservation = p.reserve_processing_source().unwrap();
        assert_eq!(p.preparation_owners(), 4);
        assert!(matches!(p.reserve_processing_source(), Err(Error::Busy)));
        let kb = factual_key(2, 1, pcm::Precision::F32, 1);
        let knb = factual_key(2, 2, pcm::Precision::F32, 1);
        let reference = factual_filter(&kb, 1, &a_bands);
        let mut reference_state = processing::eq::DspState::new(&reference);
        let b_old =
            ProcessingPrepared::filtered(kb.clone(), factual_filter(&kb, 1, &a_bands)).unwrap();
        assert!(
            !old_view
                .numerical()
                .unwrap()
                .state_compatible(b_old.view.numerical().unwrap())
        );
        let b_next =
            ProcessingPrepared::filtered(knb.clone(), factual_filter(&knb, 1, &next_bands))
                .unwrap();
        let facts = generated(2, pcm::Precision::F32, 1, |g| g.facts.clone());
        let incarnation = worker_record(2, pcm::Precision::F32, 1);
        let packet = ProcessingSourceReplacement::prepare(
            reservation,
            facts,
            incarnation,
            [
                Some((basis.owners[0].as_ref().unwrap().view.clone(), b_old)),
                Some((basis.owners[1].as_ref().unwrap().view.clone(), b_next)),
            ],
        )
        .unwrap();
        let input = slot_for(2, pcm::Precision::F32, 1, 0, 64);
        let mut bytes = [0u8; 64 * 16];
        let txn = extent(4, 192, 64);
        f.begin_transaction(txn).unwrap();
        assert!(!f.content_ready(&input, fence()).unwrap());
        assert_eq!(f.transaction.as_ref().unwrap().next_physical, 192);
        assert!(p.submit_processing_source(packet).is_ok());
        assert!(
            f.content_ready(&input, fence()).unwrap(),
            "B continuity may arrive during the reserved transaction"
        );
        crate::playback::pcm::assert_no_heap(|| {
            f.pack(
                &input,
                0,
                64,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                192,
            )
            .unwrap();
        });
        assert!(p.take_processing_return().is_none());
        assert!(p.take_processing_source_return().is_none());
        let projected = prepare_output_gain_ramp(
            pcm::Precision::F32,
            old_fade.curve.target_at(128).unwrap(),
            0.0,
            std::num::NonZeroU32::new(832).unwrap(),
        )
        .unwrap();
        let mut native = [0.0_f32; 128];
        for frame in native.chunks_exact_mut(2) {
            frame[0] = 0.125;
        }
        let mut expected = [0.0_f32; 128];
        reference_state
            .process_f32(&reference, &native, &mut expected)
            .unwrap();
        apply_output_gain_ramp_f32(&projected, 0, 2, &mut expected).unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(|v| f64::from(v).to_bits())
        );
        crate::playback::pcm::assert_no_heap(|| accept(&mut f, txn));
        let returned_a = p.take_processing_return().unwrap();
        let returned_next_a = p.take_processing_return().unwrap();
        assert_eq!(returned_a.prepared.view.key.dsp().identity, identity(1));
        assert_eq!(
            returned_next_a.prepared.view.key.dsp().identity,
            identity(1)
        );
        let mut packet = p.take_processing_source_return().unwrap();
        assert_eq!(
            packet.disposition(),
            ProcessingSourceDisposition::NativeAccepted(
                ContentWriteSpan::new(
                    txn,
                    identity(2),
                    pcm::FrameSpan {
                        start: 192,
                        frames: 64
                    },
                    pcm::FrameSpan {
                        start: 0,
                        frames: 64
                    }
                )
                .unwrap()
            )
        );
        assert!(packet.take_unused().iter().all(Option::is_none));
        assert!(matches!(p.reserve_processing_source(), Err(Error::Busy)));
        drop(packet);
        drop(returned_a);
        drop(returned_next_a);
        assert_eq!(
            p.preparation_owners(),
            4,
            "accepted A basis and original view still retain original owners"
        );
        let old_a = Arc::downgrade(&old_view);
        let old_next_a = Arc::downgrade(&basis.owners[1].as_ref().unwrap().view);
        drop(basis);
        drop(old_view);
        assert_eq!(
            old_a.strong_count(),
            0,
            "the original A view must release after its actual return and final basis drop"
        );
        assert_eq!(
            old_next_a.strong_count(),
            0,
            "the original next-A view must release after its actual return and final basis drop"
        );
        assert_eq!(p.preparation_owners(), 2);
        drain_simple(&mut p);
        let mut all = bytes.to_vec();
        let mut physical = 256;
        let mut source = 64;
        let mut sequence = 5;
        while source < 1792 {
            let n = (1792 - source).min(512);
            let txn = extent(sequence, physical, n);
            let input = slot_for(2, pcm::Precision::F32, 1, source as u64, n);
            f.begin_transaction(txn).unwrap();
            all.extend(append(&mut f, &input, 0, n, physical));
            if source < 832 && source + n > 832 {
                let rise = f.processing_fade.unwrap();
                assert_eq!(rise.phase, TopologyPhase::FadeIn);
                assert_eq!(
                    rise.total, 960,
                    "cross-precision remaining down duration must not truncate the full rise"
                );
            }
            accept(&mut f, txn);
            drain_simple(&mut p);
            source += n;
            physical += n as u64;
            sequence += 1;
        }
        assert_eq!(
            &all[831 * 16..832 * 16],
            &[0u8; 16],
            "actual zero before reset/swap"
        );
        assert!(
            all.chunks_exact(16).all(|frame| frame[8..] == [0u8; 8]),
            "inserted channel stays zero"
        );
        assert!(f.processing_fade.is_none());
        assert!(f.processing_next.is_none());
        assert_eq!(
            f.processing_active
                .as_ref()
                .unwrap()
                .view
                .key
                .dsp()
                .identity,
            identity(2)
        );
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.key.intent(),
            intent(2, false)
        );
        assert_eq!(
            p.preparation_owners(),
            1,
            "old B bank released only after true-zero actual acceptance and control drain"
        );
    }
    fn factual_scalar(
        k: &ProcessingDescriptorKey,
        mask: u32,
        gain: f64,
    ) -> processing::eq::scalar::ScalarPlan {
        let facts = generated(k.dsp().identity.segment, k.dsp().precision, mask, |g| {
            *g.facts
        });
        processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
            gain: GainInput {
                requested_db: gain,
                peak: PeakInput::Unknown,
            },
            suppress_boosts: false,
            rate: k.dsp().rate,
            precision: k.dsp().precision,
            matrix: facts.matrix(),
            basis: InputBasis {
                source: k.dsp().identity.segment,
                header_policy: 0,
                matrix: 1,
                src: 1,
            },
        })
        .unwrap()
    }
    #[test]
    fn mixed_source_scalar_ramp_reanchors_actual_native_target_instead_of_static_capture() {
        use processing::eq::scalar::ScalarRampPlan;
        let (mut f, mut p) = setup();
        let ka = factual_key(1, 1, pcm::Precision::F64, 3);
        let pa = factual_scalar(&ka, 3, 0.0);
        let a = ProcessingPrepared::scalar(ka, pa).unwrap();
        let av = a.preparation_view();
        publish_simple(&mut p, a);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let kb = factual_key(2, 1, pcm::Precision::F32, 1);
        let pb = factual_scalar(&kb, 1, -6.0);
        let mut b = ProcessingPrepared::scalar(kb, pb).unwrap();
        b.prepare_source_from_view(&av).unwrap();
        let bv = b.preparation_view();
        drop(av);
        let b_curve = ScalarRampPlan::new(
            pb,
            pa.target().project_precision(pcm::Precision::F32),
            std::num::NonZeroU32::new(960).unwrap(),
        )
        .unwrap();
        publish_simple(&mut p, b);
        let input = slot_for(2, pcm::Precision::F32, 1, 0, 64);
        let txn = extent(2, 32, 64);
        f.begin_transaction(txn).unwrap();
        let b_bytes = append(&mut f, &input, 0, 64, 32);
        assert!(p.take_processing_reply().is_none());
        accept(&mut f, txn);
        let b_observation = p.take_processing_reply().unwrap();
        assert_eq!(
            b_observation.phase(),
            ProcessingSpanPhase::Transitioning {
                from: ProcessingMode::ScalarOnly,
                to: ProcessingMode::ScalarOnly
            }
        );
        drain_simple(&mut p);
        let mut input32 = [0.0_f32; 128];
        for pair in input32.chunks_exact_mut(2) {
            pair[0] = 0.125;
        }
        let mut expected32 = [0.0_f32; 128];
        b_curve.process_f32(0, &input32, &mut expected32).unwrap();
        assert_eq!(
            b_bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected32.map(|v| f64::from(v).to_bits())
        );
        let kc = factual_key(3, 1, pcm::Precision::F64, 3);
        let pc = factual_scalar(&kc, 3, -12.0);
        let mut c = ProcessingPrepared::scalar(kc, pc).unwrap();
        c.prepare_source_from_view(&bv).unwrap();
        drop(bv);
        let actual = b_curve
            .target_at(64)
            .unwrap()
            .project_precision(pcm::Precision::F64);
        let c_curve =
            ScalarRampPlan::new(pc, actual, std::num::NonZeroU32::new(960).unwrap()).unwrap();
        publish_simple(&mut p, c);
        let input = slot_for(3, pcm::Precision::F64, 3, 0, 64);
        let txn = extent(3, 96, 64);
        f.begin_transaction(txn).unwrap();
        let c_bytes = append(&mut f, &input, 0, 64, 96);
        accept(&mut f, txn);
        let mut expected = [0.0_f64; 128];
        c_curve
            .process_f64(0, &[0.125; 128], &mut expected)
            .unwrap();
        assert_eq!(
            c_bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
        let stale_curve = ScalarRampPlan::new(
            pc,
            pb.target().project_precision(pcm::Precision::F64),
            std::num::NonZeroU32::new(960).unwrap(),
        )
        .unwrap();
        let mut stale = [0.0_f64; 128];
        stale_curve
            .process_f64(0, &[0.125; 128], &mut stale)
            .unwrap();
        assert_ne!(expected.map(f64::to_bits), stale.map(f64::to_bits));
        assert_eq!(
            f.processing_active
                .as_ref()
                .unwrap()
                .source_ramp
                .remaining(),
            896
        );
        drain_simple(&mut p);
        assert_eq!(p.preparation_owners(), 1);
    }
    #[test]
    fn full_mode_lane_keeps_old_audio_and_prospective_owner_until_real_drain() {
        let (mut f, mut p) = setup();
        let old =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        let actual = p.take_processing_reply().unwrap();
        drain_simple(&mut p);
        while f.processing_send.slots() > 0 {
            assert!(f.processing_send.push(actual).is_ok());
        }
        let k = simple_key(1, 2, false, pcm::Precision::F64);
        let mut next = ProcessingPrepared::filtered(
            k.clone(),
            compile(
                k.dsp(),
                0.0,
                &[BandSpec {
                    id: 1,
                    frequency_hz: 1000.0,
                    gain_db: 3.0,
                    q: 1.0,
                }],
            ),
        )
        .unwrap();
        let ticket = next
            .reserve_live(&Arc::new(LiveFence::default()), view)
            .unwrap();
        assert!(p.submit_processing(next).is_ok());
        for sequence in 2..=4 {
            let start = (sequence - 1) * 32;
            let txn = extent(sequence, start, 32);
            let input = slot(start, 32);
            let mut bytes = [0u8; 32 * 16];
            crate::playback::pcm::assert_no_heap(|| {
                f.begin_transaction(txn).unwrap();
                assert!(!f.transaction.as_ref().unwrap().adoption);
                f.pack(
                    &input,
                    0,
                    32,
                    unity(),
                    pcm::Encoding::Float64,
                    &mut bytes,
                    fence(),
                    start,
                )
                .unwrap();
                accept(&mut f, txn);
            });
            assert!(
                bytes
                    .chunks_exact(8)
                    .all(|v| f64::from_le_bytes(v.try_into().unwrap()) == 0.125)
            );
            assert!(f.processing_next.is_none());
            assert!(ticket.grant().is_none());
            assert_eq!(f.processing_send.slots(), 0);
        }
        assert_eq!(f.accepted_frames(), 128);
        let observed = p.service_progress().snapshot();
        let count = Arc::new(AtomicUsize::new(0));
        let signal = count.clone();
        p.service_progress()
            .install_wake(Arc::new(move || {
                signal.fetch_add(1, Ordering::Relaxed);
            }))
            .unwrap();
        assert!(!p.service_progress().subscribe(observed));
        let mut copied = 0;
        while let Some(receipt) = p.take_processing_reply() {
            assert_eq!(receipt, actual);
            copied += 1;
        }
        assert_eq!(copied, MAX_PROCESSING_REGIONS + 1);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let txn = extent(5, 128, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(128, 32), 0, 32, 128);
        accept(&mut f, txn);
        assert!(ticket.grant().is_some());
        assert!(f.processing_next.is_none());
        assert!(
            p.take_processing_reply().is_none(),
            "unchanged status is not a new admission"
        );
        let _commit = ticket.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(2, false)).unwrap();
        let txn = extent(6, 160, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(160, 32), 0, 32, 160);
        assert!(p.take_processing_reply().is_none());
        accept(&mut f, txn);
        let accepted = p.take_processing_reply().unwrap();
        assert_eq!(accepted.content().transaction(), txn.id());
        assert_eq!(accepted.intent(), intent(2, false));
        assert!(matches!(
            accepted.phase(),
            ProcessingSpanPhase::Transitioning { .. }
        ));
    }
    #[test]
    fn full_original_return_lane_retains_six_cells_without_stopping_admitted_audio() {
        let (mut f, mut p) = setup();
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap(),
        );
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        // Each Box goes through the real producer/shared permit before the
        // original render consumer returns that never-used stale owner.
        for revision in 2..=5 {
            publish_simple(
                &mut p,
                ProcessingPrepared::bypassed(simple_key(1, revision, true, pcm::Precision::F64))
                    .unwrap(),
            );
            // The real original render consumer also drains each complete
            // intent publication before the next fixture publication can queue.
            f.poll_source_basis().unwrap();
            let original = f.processing_receive.pop().unwrap();
            assert!(
                f.processing_return_send
                    .push(ProcessingReturn {
                        prepared: original,
                        reason: DspReason::Stale
                    })
                    .is_ok()
            );
        }
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 6, true, pcm::Precision::F64)).unwrap(),
        );
        assert_eq!(p.preparation_owners(), 6);
        assert!(matches!(p.reserve_processing_source(), Err(Error::Busy)));
        let txn = extent(2, 32, 32);
        let input = slot(32, 32);
        let mut bytes = [0u8; 32 * 16];
        crate::playback::pcm::assert_no_heap(|| {
            f.begin_transaction(txn).unwrap();
            f.pack(
                &input,
                0,
                32,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                32,
            )
            .unwrap();
            accept(&mut f, txn);
        });
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.key.intent(),
            intent(1, true)
        );
        assert!(f.processing_waiting.is_none());
        assert!(
            bytes
                .chunks_exact(8)
                .all(|v| f64::from_le_bytes(v.try_into().unwrap()) == 0.125)
        );
        assert_eq!(p.preparation_owners(), 6);
        for revision in 2..=5 {
            let returned = p.take_processing_return().unwrap();
            assert_eq!(returned.prepared.view.key.intent(), intent(revision, true));
            drop(returned);
        }
        assert_eq!(p.preparation_owners(), 2);
        assert_eq!(f.processing_return_send.slots(), 4);
    }
    #[test]
    fn enabled_neutral_baseline_is_a_real_dry_owner_without_false_bypass_or_carrier() {
        let (mut f, mut p) = setup();
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let mut document = EqDocument::default();
        let mut neutral_profile = document.active_profile().unwrap().clone();
        neutral_profile.rg_mode = ReplayGainMode::Disabled;
        neutral_profile.preamp_without_db = PreampDb::new(0.0).unwrap();
        document.profiles = BoundedVec::new(vec![neutral_profile]).unwrap();
        let profile = document.active_profile().unwrap();
        let mut k = simple_key(1, 1, false, pcm::Precision::F64);
        let full = ProcessingIntent::capture(&document, DspRevision::new(1).unwrap()).unwrap();
        let mut raw = k.dsp().clone();
        raw.document_revision = full.stamp().document;
        raw.profile_id = full.stamp().profile;
        raw.profile_revision = full.stamp().profile_revision;
        k = ProcessingDescriptorKey::new(raw, full, k.representation(), k.source_binding())
            .unwrap();
        let proof = PassthroughIntent::new(full.stamp(), profile).unwrap();
        let bank = ProcessingPrepared::neutral(k, proof).unwrap();
        assert!(!bank.view.key.intent().bypassed());
        assert_eq!(bank.view.mode(), ProcessingMode::ScalarOnly);
        assert!(bank.view.scalar().is_none());
        assert!(bank.view.numerical().is_none());
        publish_simple(&mut p, bank);
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &slot(32, 32), 0, 32, 32);
        assert!(p.take_processing_basis().is_none());
        accept(&mut f, txn);
        assert!(
            bytes
                .chunks_exact(8)
                .all(|v| f64::from_le_bytes(v.try_into().unwrap()) == 0.125)
        );
        let basis = p.take_processing_basis().unwrap();
        assert_eq!(basis.owners[0].as_ref().unwrap().intent, full);
        assert_eq!(
            basis.owners[0].as_ref().unwrap().mode,
            ProcessingMode::ScalarOnly
        );
    }
    #[test]
    fn incompatible_filtered_source_ramp_projects_actual_unfinished_gain_across_b_and_c() {
        let (mut f, mut p) = setup();
        let bands = [BandSpec {
            id: 1,
            frequency_hz: 1200.0,
            gain_db: 4.0,
            q: 0.7,
        }];
        let ka = factual_key(1, 1, pcm::Precision::F64, 3);
        let ca = factual_filter_gain(&ka, 3, &bands, -3.0);
        let a = ProcessingPrepared::filtered(ka, ca).unwrap();
        let av = a.preparation_view();
        publish_simple(&mut p, a);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let kb = factual_key(2, 1, pcm::Precision::F32, 1);
        let cb = factual_filter_gain(&kb, 1, &bands, -6.0);
        let rb = factual_filter_gain(&kb, 1, &bands, -6.0);
        let mut state_b = processing::eq::DspState::new(&rb);
        assert!(!av.numerical().unwrap().state_compatible(&cb));
        let actual_a = av.numerical().unwrap().gain_target();
        let projected_b = rb.project_source_gain(&actual_a).unwrap();
        let total = std::num::NonZeroU32::new(960).unwrap();
        let template_b =
            prepare_gain_ramp(&rb, &rb.gain_target(), &rb.gain_target(), total).unwrap();
        let ramp_b = template_b
            .reanchor_from_with_frames(&projected_b, total)
            .unwrap();
        let mut b = ProcessingPrepared::filtered(kb, cb).unwrap();
        b.prepare_source_from_view(&av).unwrap();
        let bv = b.preparation_view();
        drop(av);
        publish_simple(&mut p, b);
        let input = slot_for(2, pcm::Precision::F32, 1, 0, 64);
        let mut bytes_b = [0u8; 64 * 16];
        let txn = extent(2, 32, 64);
        crate::playback::pcm::assert_no_heap(|| {
            f.begin_transaction(txn).unwrap();
            f.pack(
                &input,
                0,
                64,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes_b,
                fence(),
                32,
            )
            .unwrap();
            accept(&mut f, txn);
        });
        let mut native = [0.0_f32; 128];
        for pair in native.chunks_exact_mut(2) {
            pair[0] = 0.125;
        }
        let mut expected_b = [0.0_f32; 128];
        state_b
            .process_gain_ramp_f32(&rb, &ramp_b, 0, &native, &mut expected_b)
            .unwrap();
        assert_eq!(
            bytes_b
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected_b.map(|v| f64::from(v).to_bits())
        );
        assert_eq!(
            p.take_processing_reply().unwrap().phase(),
            ProcessingSpanPhase::Transitioning {
                from: ProcessingMode::Filtered,
                to: ProcessingMode::Filtered
            }
        );
        drain_simple(&mut p);
        let kc = factual_key(3, 1, pcm::Precision::F64, 3);
        let cc = factual_filter_gain(&kc, 3, &bands, -9.0);
        let rc = factual_filter_gain(&kc, 3, &bands, -9.0);
        let actual_b = ramp_b.target_at(64).unwrap();
        let projected_c = rc.project_source_gain(&actual_b).unwrap();
        let template_c =
            prepare_gain_ramp(&rc, &rc.gain_target(), &rc.gain_target(), total).unwrap();
        let ramp_c = template_c
            .reanchor_from_with_frames(&projected_c, total)
            .unwrap();
        let mut c = ProcessingPrepared::filtered(kc, cc).unwrap();
        c.prepare_source_from_view(&bv).unwrap();
        drop(bv);
        publish_simple(&mut p, c);
        let input = slot_for(3, pcm::Precision::F64, 3, 0, 64);
        let mut bytes_c = [0u8; 64 * 16];
        let txn = extent(3, 96, 64);
        crate::playback::pcm::assert_no_heap(|| {
            f.begin_transaction(txn).unwrap();
            f.pack(
                &input,
                0,
                64,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes_c,
                fence(),
                96,
            )
            .unwrap();
            accept(&mut f, txn);
        });
        let mut state_c = processing::eq::DspState::new(&rc);
        let mut expected_c = [0.0_f64; 128];
        state_c
            .process_gain_ramp_f64(&rc, &ramp_c, 0, &[0.125; 128], &mut expected_c)
            .unwrap();
        assert_eq!(
            bytes_c
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected_c.map(f64::to_bits)
        );
        let stale = rc.project_source_gain(&rb.gain_target()).unwrap();
        let stale_ramp = template_c.reanchor_from_with_frames(&stale, total).unwrap();
        let mut stale_state = processing::eq::DspState::new(&rc);
        let mut wrong = [0.0_f64; 128];
        stale_state
            .process_gain_ramp_f64(&rc, &stale_ramp, 0, &[0.125; 128], &mut wrong)
            .unwrap();
        assert_ne!(
            expected_c.map(f64::to_bits),
            wrong.map(f64::to_bits),
            "static B capture cannot substitute for its actual unfinished ramp"
        );
        assert_eq!(
            f.processing_active
                .as_ref()
                .unwrap()
                .source_ramp
                .remaining(),
            896
        );
        drain_simple(&mut p);
        assert_eq!(p.preparation_owners(), 1);
    }
    #[test]
    fn armed_worker_wins_the_next_native_boundary_after_partial_transaction_finishes() {
        let (mut f, mut p) = setup();
        let mut worker = p.take_worker_cutover_lane().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let signal = count.clone();
        worker
            .progress()
            .install_wake(Arc::new(move || {
                signal.fetch_add(1, Ordering::Relaxed);
            }))
            .unwrap();
        let seen = worker.progress().snapshot();
        assert!(!worker.progress().subscribe(seen));
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        assert!(matches!(worker.try_begin(), Err(Error::Busy)));
        assert!(!worker.ready());
        accept(&mut f, txn);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(worker.ready());
        assert_eq!(
            f.begin_transaction(extent(2, 32, 32)),
            Err(Error::Busy),
            "a real armed bridge cannot lose to repeated next-native reservations"
        );
        let permit = worker.try_begin().unwrap();
        drop(permit);
        f.begin_transaction(extent(2, 32, 32)).unwrap();
        f.abort(Error::Canceled);
        assert!(!worker.ready());
    }
    #[test]
    fn output_only_prepack_reserves_truthful_dry_stamp_before_master_advance() {
        let (mut f, mut p) = setup();
        p.submit_output(output_command(1, pcm::Precision::F64, 0.0, 0.7))
            .unwrap();
        let txn = extent(1, 0, 32);
        let input = slot(0, 32);
        f.begin_transaction(txn).unwrap();
        let mut bytes = [0u8; 32 * 16];
        let mut calls = 0;
        let stats = f
            .pack_with_reservation(
                &input,
                0,
                32,
                unity(),
                pcm::Encoding::Float64,
                fence(),
                0,
                &mut |slice, execute| {
                    calls += 1;
                    assert_eq!(slice.content.physical(), txn.physical());
                    match slice.stamp {
                        NativeCanonicalStamp::Dry {
                            incarnation,
                            master_revision,
                            master_origin,
                            ..
                        } => {
                            assert_eq!(incarnation, Some(worker_record(1, pcm::Precision::F64, 3)));
                            assert_eq!(master_revision, std::num::NonZeroU64::new(1));
                            assert_eq!(master_origin, Some((0, 960)));
                        }
                        NativeCanonicalStamp::Processing(_) => {
                            panic!("no complete processing owner exists on this output-only route")
                        }
                    }
                    execute(&mut bytes)
                },
            )
            .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(stats.samples, 64);
        assert_eq!(f.output.offset, 32);
        assert_eq!(f.staged_frames, 32);
        assert!(p.take_processing_reply().is_none());
        assert!(p.take_master_reply().is_none());
        accept(&mut f, txn);
        assert!(
            p.take_processing_reply().is_none(),
            "output-only content does not invent a mode owner"
        );
        let mut expected = [0.125; 64];
        apply_output_gain_ramp_f64(&f.output.command.unwrap().plan, 0, 2, &mut expected).unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
    }
    fn general_initial_setup(intent: ProcessingIntent) -> InitialDspSetup {
        let key = simple_key(1, 1, intent.bypassed(), pcm::Precision::F64);
        general_initial_setup_for_key(intent, key.dsp())
    }
    fn general_initial_setup_for_key(intent: ProcessingIntent, key: &DspKey) -> InitialDspSetup {
        struct Allow;
        impl crate::decoder_provider::Authority for Allow {
            fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
                Ok(())
            }
        }
        let source = crate::playback::session::source::Owner::new(
            Allow,
            crate::decoder_provider::OptionalRuntime::unavailable(
                "general initial refusal fixture",
            ),
        );
        let captured = CapturedLoudness {
            track: crate::query::TrackId::new(1).unwrap(),
            source: key.source.clone(),
            metadata_revision: key.metadata_revision,
            availability: LoudnessAvailability::Missing,
            snapshot: None,
        };
        InitialDspSetup {
            intent,
            active_channels: 3,
            facts: Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
                loudness: Some(source.bind_loudness(1, captured).unwrap()),
                inspection_header: None,
                expected_runtime_policy: None,
            }),
        }
    }
    #[test]
    fn general_initial_refusal_before_or_after_subscription_wakes_and_terminates_exact_attempt() {
        for refusal_before_register in [true, false] {
            let (mut f, mut p) = setup();
            let current = intent(1, false);
            let setup = general_initial_setup(current);
            let count = Arc::new(AtomicUsize::new(0));
            let signal = count.clone();
            p.service_progress()
                .install_wake(Arc::new(move || {
                    signal.fetch_add(1, Ordering::Relaxed);
                }))
                .unwrap();
            p.install_initial_processing_intent(current).unwrap();
            assert_eq!(
                f.prepare_initial_processing(&setup, identity(1), f.live_tuple, fence()),
                Ok(false)
            );
            let observed = p.service_progress().snapshot();
            if refusal_before_register {
                p.reject_initial_dsp(current.stamp().revision, DspReason::ResourceLimit)
                    .unwrap();
                assert!(p.service_progress().subscribe(observed));
            } else {
                assert!(!p.service_progress().subscribe(observed));
                p.reject_initial_dsp(current.stamp().revision, DspReason::ResourceLimit)
                    .unwrap();
            }
            assert_eq!(count.load(Ordering::Relaxed), 1);
            assert_eq!(
                f.prepare_initial_processing(&setup, identity(1), f.live_tuple, fence()),
                Err(Error::InitialDspRejected(DspReason::ResourceLimit))
            );
            assert!(!p.source_quota.initial_waiting.load(Ordering::Acquire));
            assert!(f.processing_active.is_none());
            assert!(p.take_processing_reply().is_none());
            assert_eq!(f.accepted_frames(), 0);
        }
    }
    #[test]
    fn preparation_basis_breaks_first_native_short_a_b_prefill_cycle_without_accepted_evidence() {
        let (mut f, mut p) = setup();
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap(),
        );
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        assert!(p.take_processing_basis().is_none());
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 0);
        let basis = p.take_preparation_basis().unwrap();
        assert_eq!(
            basis.evidence,
            ProcessingPreparationEvidence::Frozen {
                transaction: txn.id(),
                worker: worker_record(1, pcm::Precision::F64, 3)
            }
        );
        let view = basis.owners[0].as_ref().unwrap().view.clone();
        let permit = p.reserve_processing_source().unwrap();
        let replacement =
            ProcessingPrepared::bypassed(simple_key(2, 1, true, pcm::Precision::F64)).unwrap();
        let facts = generated(2, pcm::Precision::F64, 3, |g| g.facts.clone());
        let packet = ProcessingSourceReplacement::prepare(
            permit,
            facts,
            worker_record(2, pcm::Precision::F64, 3),
            [Some((view, replacement)), None],
        )
        .unwrap();
        let cancel = packet.cancellation_ticket();
        assert!(p.submit_processing_source(packet).is_ok());
        let input = slot_for(2, pcm::Precision::F64, 3, 0, 32);
        assert!(f.content_ready(&input, fence()).unwrap());
        append(&mut f, &input, 0, 32, 32);
        assert_eq!(cancel.cancel(), ProcessingSourceCancelResult::Adopted);
        assert!(p.take_processing_source_return().is_none());
        assert!(p.take_processing_reply().is_none());
        accept(&mut f, txn);
        let mut original = p.take_processing_source_return().unwrap();
        let span = ContentWriteSpan::new(
            txn,
            identity(2),
            pcm::FrameSpan {
                start: 32,
                frames: 32,
            },
            pcm::FrameSpan {
                start: 0,
                frames: 32,
            },
        )
        .unwrap();
        assert_eq!(
            original.disposition(),
            ProcessingSourceDisposition::NativeAccepted(span)
        );
        assert!(original.take_unused().iter().all(Option::is_none));
        assert_eq!(cancel.cancel(), ProcessingSourceCancelResult::Returned);
        drop(original);
        drop(basis);
        drain_simple(&mut p);
        assert_eq!(p.preparation_owners(), 1);
    }
    #[test]
    fn speculative_source_cancel_returns_same_unused_packet_without_b_slot_or_native_write() {
        let (mut f, mut p) = setup();
        let old =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        let old_view = old.preparation_view();
        publish_simple(&mut p, old);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let permit = p.reserve_processing_source().unwrap();
        let replacement =
            ProcessingPrepared::bypassed(simple_key(2, 1, true, pcm::Precision::F64)).unwrap();
        let held_view = replacement.preparation_view();
        let packet = ProcessingSourceReplacement::prepare(
            permit,
            generated(2, pcm::Precision::F64, 3, |g| g.facts.clone()),
            worker_record(2, pcm::Precision::F64, 3),
            [Some((old_view, replacement)), None],
        )
        .unwrap();
        let pointer = &*packet as *const ProcessingSourceReplacement;
        let cancel = packet.cancellation_ticket();
        assert!(p.submit_processing_source(packet).is_ok());
        assert_eq!(cancel.cancel(), ProcessingSourceCancelResult::Requested);
        assert_eq!(
            cancel.cancel(),
            ProcessingSourceCancelResult::AlreadyRequested
        );
        assert!(p.take_processing_source_return().is_none());
        crate::playback::pcm::assert_no_heap(|| f.poll_pre_adoption_control().unwrap());
        let mut original = p.take_processing_source_return().unwrap();
        assert_eq!(&*original as *const ProcessingSourceReplacement, pointer);
        assert_eq!(
            original.disposition(),
            ProcessingSourceDisposition::Rejected(DspReason::Stale)
        );
        assert_eq!(cancel.cancel(), ProcessingSourceCancelResult::Returned);
        let [Some(unused), None] = original.take_unused() else {
            panic!("exact original unused B box must return");
        };
        assert!(Arc::ptr_eq(&unused.preparation_view(), &held_view));
        assert_eq!(
            f.processing_active
                .as_ref()
                .unwrap()
                .view
                .key
                .dsp()
                .identity,
            identity(1)
        );
        assert!(matches!(p.reserve_processing_source(), Err(Error::Busy)));
        drop(unused);
        drop(original);
        assert_eq!(p.preparation_owners(), 2);
        drop(held_view);
        assert_eq!(p.preparation_owners(), 1);
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &slot(32, 32), 0, 32, 32);
        accept(&mut f, txn);
        assert!(
            bytes
                .chunks_exact(8)
                .all(|v| f64::from_le_bytes(v.try_into().unwrap()) == 0.125)
        );
    }
    #[test]
    fn progress_sc_registration_and_acknowledgment_model_excludes_both_missed_wake_orders() {
        #[derive(Clone, Copy)]
        struct Model {
            seq: u8,
            state: u8,
            changed: bool,
            wakes: u8,
        }
        fn notify(m: &mut Model) {
            if m.state & 3 == 1 {
                m.state |= 2;
                m.wakes += 1;
            }
        }
        fn explore(m: Model, p: u8, c: u8, ack: bool, count: &mut usize) {
            if p == 2 && c == 3 {
                assert!(
                    m.changed || m.wakes > 0,
                    "unobserved completion without a notification"
                );
                *count += 1;
                return;
            }
            if p < 2 {
                let mut n = m;
                if p == 0 {
                    n.seq += 1;
                } else {
                    notify(&mut n);
                }
                explore(n, p + 1, c, ack, count);
            }
            if c < 3 {
                let mut n = m;
                match c {
                    0 => {
                        if ack {
                            n.state &= !2;
                        } else {
                            n.state = (n.state + 4) & !3 | 1;
                        }
                    }
                    1 => n.changed = n.seq != 0,
                    _ => {
                        if n.changed {
                            notify(&mut n);
                        }
                    }
                }
                explore(n, p, c + 1, ack, count);
            }
        }
        for ack in [false, true] {
            let mut count = 0;
            explore(
                Model {
                    seq: 0,
                    state: if ack { 3 } else { 0 },
                    changed: false,
                    wakes: 0,
                },
                0,
                0,
                ack,
                &mut count,
            );
            assert_eq!(count, 10);
        }
        // notify is the linearizable successful packed-state CAS; competing
        // notifiers either perform it or observe the same existing pending wake.
    }
    #[test]
    fn progress_delayed_old_signal_cannot_poison_a_new_subscription_generation() {
        let progress = RenderProgress::default();
        let count = Arc::new(AtomicUsize::new(0));
        let signal = count.clone();
        progress
            .install_wake(Arc::new(move || {
                signal.fetch_add(1, Ordering::Relaxed);
            }))
            .unwrap();
        assert!(!progress.subscribe(0));
        let stale = progress.notification.load(Ordering::SeqCst);
        progress.unsubscribe();
        assert!(!progress.subscribe(0));
        assert!(
            progress
                .notification
                .compare_exchange(stale, stale | 2, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        );
        progress.advance();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(progress.acknowledge(0));
        let observed = progress.snapshot();
        assert!(!progress.acknowledge(observed));
        progress.advance();
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }
    #[test]
    fn progress_concurrent_registration_and_acknowledgment_leave_completion_observable() {
        use std::sync::Barrier;
        let progress = Arc::new(RenderProgress::default());
        let count = Arc::new(AtomicUsize::new(0));
        let signal = count.clone();
        progress
            .install_wake(Arc::new(move || {
                signal.fetch_add(1, Ordering::SeqCst);
            }))
            .unwrap();
        let start = Arc::new(Barrier::new(2));
        let done = Arc::new(Barrier::new(2));
        let producer_progress = progress.clone();
        let producer_start = start.clone();
        let producer_done = done.clone();
        let producer = thread::spawn(move || {
            for _ in 0..64 {
                for _ in 0..2 {
                    producer_start.wait();
                    producer_progress.advance();
                    producer_done.wait();
                }
            }
        });
        let mut missing = 0;
        for _ in 0..64 {
            let observed = progress.snapshot();
            let before = count.load(Ordering::SeqCst);
            start.wait();
            let changed = progress.subscribe(observed);
            done.wait();
            if !changed && count.load(Ordering::SeqCst) == before {
                missing += 1;
            }
            let observed = progress.snapshot();
            let before = count.load(Ordering::SeqCst);
            start.wait();
            let changed = progress.acknowledge(observed);
            done.wait();
            if !changed && count.load(Ordering::SeqCst) == before {
                missing += 1;
            }
        }
        producer.join().unwrap();
        assert_eq!(missing, 0);
        assert_eq!(progress.snapshot(), 128);
    }
    #[test]
    fn filtered_scalar_filtered_sources_keep_actual_unfinished_native_host_gain_once() {
        let (mut f, mut p) = setup();
        let bands = [BandSpec {
            id: 1,
            frequency_hz: 1200.0,
            gain_db: 4.0,
            q: 0.7,
        }];
        let ka = factual_key(1, 1, pcm::Precision::F64, 3);
        let ca = factual_filter_gain(&ka, 3, &bands, -3.0);
        let a = ProcessingPrepared::filtered(ka, ca).unwrap();
        let av = a.preparation_view();
        let actual_a = av.numerical().unwrap().gain_target();
        publish_simple(&mut p, a);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let total = std::num::NonZeroU32::new(960).unwrap();
        let kb = factual_key(2, 1, pcm::Precision::F32, 1);
        let pb = factual_scalar(&kb, 1, -6.0);
        let projected_b = pb.project_filter_gain(&actual_a).unwrap();
        let ramp_b = processing::eq::scalar::ScalarRampPlan::new(pb, projected_b, total).unwrap();
        let mut b = ProcessingPrepared::scalar(kb, pb).unwrap();
        b.prepare_source_from_view(&av).unwrap();
        let bv = b.preparation_view();
        drop(av);
        publish_simple(&mut p, b);
        let input = slot_for(2, pcm::Precision::F32, 1, 0, 64);
        let mut bytes = [0u8; 64 * 16];
        let txn = extent(2, 32, 64);
        crate::playback::pcm::assert_no_heap(|| {
            f.begin_transaction(txn).unwrap();
            f.pack(
                &input,
                0,
                64,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                32,
            )
            .unwrap();
            accept(&mut f, txn);
        });
        let mut raw = [0.0_f32; 128];
        for row in raw.chunks_exact_mut(2) {
            row[0] = 0.125;
        }
        let mut expected = [0.0_f32; 128];
        ramp_b.process_f32(0, &raw, &mut expected).unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(|v| f64::from(v).to_bits())
        );
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.mode(),
            ProcessingMode::ScalarOnly
        );
        drain_simple(&mut p);
        let kc = factual_key(3, 1, pcm::Precision::F64, 3);
        let cc = factual_filter_gain(&kc, 3, &bands, -9.0);
        let rc = factual_filter_gain(&kc, 3, &bands, -9.0);
        let actual_b = ramp_b.target_at(64).unwrap();
        let projected_c = rc.project_scalar_gain(&actual_b).unwrap();
        let template = prepare_gain_ramp(&rc, &rc.gain_target(), &rc.gain_target(), total).unwrap();
        let ramp_c = template
            .reanchor_from_with_frames(&projected_c, total)
            .unwrap();
        let mut c = ProcessingPrepared::filtered(kc, cc).unwrap();
        c.prepare_source_from_view(&bv).unwrap();
        drop(bv);
        publish_simple(&mut p, c);
        let input = slot_for(3, pcm::Precision::F64, 3, 0, 64);
        let mut bytes = [0u8; 64 * 16];
        let txn = extent(3, 96, 64);
        crate::playback::pcm::assert_no_heap(|| {
            f.begin_transaction(txn).unwrap();
            f.pack(
                &input,
                0,
                64,
                unity(),
                pcm::Encoding::Float64,
                &mut bytes,
                fence(),
                96,
            )
            .unwrap();
            accept(&mut f, txn);
        });
        let mut state = processing::eq::DspState::new(&rc);
        let mut expected = [0.0_f64; 128];
        state
            .process_gain_ramp_f64(&rc, &ramp_c, 0, &[0.125; 128], &mut expected)
            .unwrap();
        assert_eq!(
            bytes
                .chunks_exact(8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            expected.map(f64::to_bits)
        );
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.mode(),
            ProcessingMode::Filtered
        );
        drain_simple(&mut p);
        assert_eq!(p.preparation_owners(), 1);
        // This is R numerical-mode continuity, not an A FilterInfeasible proof.
    }
    struct IntPin;
    impl worker::Lease for IntPin {
        fn validate(&mut self) -> core::result::Result<(), SourceFault> {
            Ok(())
        }
    }
    struct IntFactory;
    impl worker::Provider for IntFactory {
        fn validate(&mut self, _: &worker::Segment) -> core::result::Result<(), SourceFault> {
            Ok(())
        }
        fn pin(
            &mut self,
            _: &worker::Segment,
        ) -> core::result::Result<Box<dyn worker::Lease>, SourceFault> {
            Ok(Box::new(IntPin))
        }
        fn open(
            &mut self,
            segment: &worker::Segment,
            _: Cancellation,
        ) -> core::result::Result<Box<dyn worker::Source>, SourceFault> {
            Ok(Box::new(IntInput {
                segment: segment.clone(),
                at: 0,
                values: (0..256)
                    .map(|n| 123456789_i32.wrapping_add(n * 29))
                    .collect(),
            }))
        }
    }
    struct IntInput {
        segment: worker::Segment,
        at: u64,
        values: Vec<i32>,
    }
    impl worker::Source for IntInput {
        fn decode_generation(&self) -> u64 {
            1
        }
        fn read(
            &mut self,
            identity: pcm::Identity,
        ) -> core::result::Result<worker::Read<'_>, SourceFault> {
            assert_eq!(identity, self.segment.identity);
            let start = self.at;
            let frames = if let Some(total) = self.segment.spec.exact_presentation_total {
                if start == total {
                    return Ok(worker::Read::VerifiedEnd { source_end: total });
                }
                (total - start).min(128) as usize
            } else {
                128
            };
            self.at += frames as u64;
            Ok(worker::Read::Chunk(processing::Input {
                samples: processing::SuppliedSamples::I32(pcm::Samples::Interleaved(
                    &self.values[..frames * 2],
                )),
                frames,
                source_start: start,
                spec: self.segment.spec,
                identity,
            }))
        }
        fn seek(
            &mut self,
            _: worker::SourceFence,
            _: u64,
        ) -> core::result::Result<(), SourceFault> {
            Err(SourceFault::Unsupported)
        }
        fn retire(&mut self) -> core::result::Result<(), SourceFault> {
            Ok(())
        }
    }
    fn integer_rig(
        total: Option<u64>,
    ) -> (
        worker::Worker<IntFactory>,
        Renderer,
        Facade,
        Port,
        Arc<Control>,
    ) {
        let tuple = Tuple::new(
            48000,
            3,
            pcm::Encoding::Pcm32,
            super::super::super::super::output_policy::HeaderForm::Extensible,
        )
        .unwrap();
        let native = pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
        );
        let decision = super::super::super::super::output_policy::shared_decision(
            EndpointKey {
                id: "R integer actual original bridge".into(),
                generation: 1,
            },
            super::super::super::super::output_policy::Source {
                rate: 48000,
                layout: tuple.layout(),
                native,
            },
            Preferences::default(),
            tuple.wire(),
        )
        .unwrap();
        let (writer, mut renderer, control) = transport(&decision, fence(), 64, 512).unwrap();
        let mut port = renderer.reserve_dsp(pcm::Precision::F64).unwrap();
        let lane = port.take_worker_cutover_lane().unwrap();
        let facade = renderer.dsp.take().unwrap();
        let mut worker = worker::Worker::new(IntFactory, writer);
        worker.install_cutovers(lane).unwrap();
        worker
            .start(
                worker::Segment {
                    identity: identity(1),
                    decision,
                    spec: pcm::StreamSpec {
                        rate: 48000,
                        layout: tuple.layout(),
                        native,
                        organization: pcm::Organization::Interleaved,
                        exact_presentation_total: total,
                        trim_owner: pcm::TrimOwner::Symphonia,
                        trim: pcm::TrimStatus::Verified {
                            leading: 0,
                            trailing: 0,
                        },
                        timebase: pcm::Rational::new(1, 48000).unwrap(),
                        revision: 1,
                    },
                    membership_revision: 1,
                    query_revision: 1,
                    lossless_integer: true,
                    decode_generation: 1,
                },
                None,
            )
            .unwrap();
        assert_eq!(
            worker.incarnation().unwrap().supplied(),
            pcm::Representation::I32 { valid_bits: 32 }
        );
        (worker, renderer, facade, port, control)
    }
    fn int_key(
        revision: u64,
        bypassed: bool,
        worker: worker::WorkerIncarnation,
    ) -> ProcessingDescriptorKey {
        let mut k = key(1, revision, pcm::Precision::F64);
        k.source.stream.native = tech::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: 32,
        };
        k.source.stream.total_kind = tech::TotalKind::Unknown;
        k.source.stream.total_frames = None;
        ProcessingDescriptorKey::new(
            k,
            intent(revision, bypassed),
            worker.representation(),
            worker.source_binding(),
        )
        .unwrap()
    }
    fn int_slot(worker: &mut worker::Worker<IntFactory>, renderer: &mut Renderer) -> Slot {
        for _ in 0..16 {
            if let Ok(slot) = renderer.ready.pop() {
                return slot;
            }
            worker.pump(&NoTime).unwrap();
        }
        panic!("bounded real publication did not produce the next slot")
    }
    fn int_pack(f: &mut Facade, slot: &Slot, physical: u64) -> Vec<u8> {
        let n = slot.meta.unwrap().frames;
        let mut bytes = vec![0; n * 8];
        f.pack(
            slot,
            0,
            n,
            unity(),
            pcm::Encoding::Pcm32,
            &mut bytes,
            fence(),
            physical,
        )
        .unwrap();
        bytes
    }
    fn int_candidate(
        worker: worker::WorkerIncarnation,
        facts: &processing::ConversionFacts,
        revision: u64,
    ) -> Box<ProcessingPrepared> {
        let key = int_key(revision, false, worker);
        let plan = processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
            gain: GainInput {
                requested_db: -6.0,
                peak: PeakInput::Unknown,
            },
            suppress_boosts: false,
            rate: 48000,
            precision: pcm::Precision::F64,
            matrix: facts.matrix(),
            basis: InputBasis {
                source: 1,
                header_policy: 0,
                matrix: 1,
                src: 1,
            },
        })
        .unwrap();
        ProcessingPrepared::scalar(key, plan).unwrap()
    }
    fn int_close(
        mut worker: worker::Worker<IntFactory>,
        mut renderer: Renderer,
        mut facade: Facade,
        mut port: Port,
        control: Arc<Control>,
    ) {
        control.assembly_missing.store(0, Ordering::Release);
        control.request(2).unwrap();
        renderer.quiesce(&mut Output::default()).unwrap();
        for _ in 0..8 {
            let result = facade.retire_source_packets(true);
            drain_simple(&mut port);
            if result == Ok(()) {
                break;
            }
            assert_eq!(result, Err(Error::Busy));
        }
        worker.retire().unwrap();
        drain_simple(&mut port);
        assert_eq!(port.preparation_owners(), 0);
    }
    #[test]
    fn initial_future_scalar_candidate_cannot_adopt_over_actual_queued_integer_worker() {
        let (mut w, mut r, mut f, mut p, c) = integer_rig(None);
        w.pump(&NoTime).unwrap();
        w.pump(&NoTime).unwrap();
        let original = w.incarnation().unwrap();
        let old = int_slot(&mut w, &mut r);
        let old_meta = old.meta.unwrap();
        assert_eq!(old.worker_incarnation(), Some(original));
        let current = intent(1, false);
        let future = w.prepare_bridge(identity(1), current).unwrap();
        assert_ne!(
            future.replacement.representation(),
            original.representation()
        );
        assert_eq!(
            future.replacement.source_binding(),
            original.source_binding()
        );
        let candidate = int_candidate(future.replacement, &future.conversion, 1);
        let setup = general_initial_setup_for_key(current, candidate.view.key.dsp());
        let view = candidate.preparation_view();
        p.install_initial_processing_intent(current).unwrap();
        assert!(!f.publish_preparation_basis(original).unwrap());
        assert_eq!(f.processing_preparation_worker, Some(original));
        assert!(p.take_preparation_basis().is_none());
        assert!(p.submit_processing(candidate).is_ok());
        for _ in 0..3 {
            assert_eq!(
                f.prepare_initial_processing(&setup, identity(1), f.live_tuple, fence()),
                Ok(false)
            );
            assert!(f.processing_active.is_none());
            assert!(Arc::ptr_eq(
                &f.processing_waiting.as_ref().unwrap().view,
                &view
            ));
            assert!(p.source_quota.initial_waiting.load(Ordering::Acquire));
            assert_eq!(f.accepted_frames(), 0);
            assert_eq!(f.staged_frames, 0);
            assert!(f.transaction.is_none());
            assert!(p.take_processing_reply().is_none());
            assert!(p.take_processing_return().is_none());
            assert_eq!(old.meta, Some(old_meta));
            assert_eq!(old.worker_incarnation(), Some(original));
            assert_eq!(w.incarnation().unwrap(), original);
        }
        // Cancellation returns the original candidate/bridge owners; waiting
        // never became W, successful content acceptance or permission to retype.
        w.discard_bridge(future.serial).unwrap();
        r.returned
            .push(old)
            .unwrap_or_else(|_| panic!("original startup slot return"));
        drop(view);
        int_close(w, r, f, p, c);
    }

    #[test]
    fn initial_actual_float_scalar_adopts_ready_incarnation_and_receipts_only_native_success() {
        let (mut f, mut p) = setup();
        let current = intent(1, false);
        let key = simple_key(1, 1, false, pcm::Precision::F32);
        let setup = general_initial_setup_for_key(current, key.dsp());
        let original = worker_record(1, pcm::Precision::F32, 3);
        let facts = generated(1, pcm::Precision::F32, 3, |g| g.facts.clone());
        let plan = processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
            gain: GainInput {
                requested_db: 0.0,
                peak: PeakInput::Unknown,
            },
            suppress_boosts: false,
            rate: 48000,
            precision: pcm::Precision::F32,
            matrix: facts.matrix(),
            basis: InputBasis {
                source: 1,
                header_policy: 0,
                matrix: 1,
                src: 1,
            },
        })
        .unwrap();
        p.install_initial_processing_intent(current).unwrap();
        let candidate = ProcessingPrepared::scalar(key, plan).unwrap();
        assert!(p.submit_processing(candidate).is_ok());
        // Candidate possession alone is not authority for an initial pipeline.
        assert_eq!(
            f.prepare_initial_processing(&setup, identity(1), f.live_tuple, fence()),
            Ok(false)
        );
        assert!(f.processing_active.is_none());
        assert!(!f.publish_preparation_basis(original).unwrap());
        assert!(p.take_preparation_basis().is_none());
        assert_eq!(
            f.prepare_initial_processing(&setup, identity(1), f.live_tuple, fence()),
            Ok(true)
        );
        assert!(!p.source_quota.initial_waiting.load(Ordering::Acquire));
        assert_eq!(
            f.processing_active.as_ref().unwrap().binding.representation,
            original.representation()
        );
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.live_buffer_frames, 512);
        let txn = extent(1, 0, 512);
        f.begin_transaction(txn).unwrap();
        let input = slot_for(1, pcm::Precision::F32, 3, 0, 512);
        assert!(f.content_ready(&input, fence()).unwrap());
        let bytes = append(&mut f, &input, 0, 512, 0);
        assert_eq!(bytes.len(), 512 * 16);
        for value in bytes.chunks_exact(8) {
            assert_eq!(f64::from_le_bytes(value.try_into().unwrap()), 0.125);
        }
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 0);
        accept(&mut f, txn);
        let receipt = p.take_processing_reply().unwrap();
        assert_eq!(receipt.intent(), current);
        assert_eq!(receipt.representation(), original.representation());
        assert_eq!(receipt.source_binding(), original.source_binding());
        assert_eq!(receipt.content().transaction(), txn.id());
        assert_eq!(receipt.content().physical(), txn.physical());
        assert_eq!(
            receipt.phase(),
            ProcessingSpanPhase::SettledNewOnly(ProcessingMode::ScalarOnly)
        );
        assert_eq!(f.accepted_frames(), 512);
        assert!(p.take_processing_reply().is_none());
    }

    #[test]
    fn held_receipts_at_real_integer_w_wait_without_advance_then_continue_dry_and_fail_without_applied()
     {
        let (mut w, mut r, mut f, mut p, c) = integer_rig(None);
        w.pump(&NoTime).unwrap();
        w.pump(&NoTime).unwrap();
        let old = ProcessingPrepared::bypassed(int_key(1, true, w.incarnation().unwrap())).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let first = int_slot(&mut w, &mut r);
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        int_pack(&mut f, &first, 0);
        accept(&mut f, txn);
        let actual = p.take_processing_reply().unwrap();
        r.returned
            .push(first)
            .unwrap_or_else(|_| panic!("original slot return"));
        drain_simple(&mut p);
        let future = w.prepare_bridge(identity(1), intent(2, false)).unwrap();
        let mut wet = int_candidate(future.replacement, &future.conversion, 2);
        let wet_view = wet.preparation_view();
        let ticket = wet
            .reserve_live(&Arc::new(LiveFence::default()), view.clone())
            .unwrap();
        assert!(p.submit_processing(wet).is_ok());
        let old = int_slot(&mut w, &mut r);
        let txn = extent(2, 64, 64);
        f.begin_transaction(txn).unwrap();
        int_pack(&mut f, &old, 64);
        accept(&mut f, txn);
        r.returned
            .push(old)
            .unwrap_or_else(|_| panic!("original slot return"));
        drain_simple(&mut p);
        let _commit = ticket.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(2, false)).unwrap();
        assert!(w.commit_bridge(future.serial).unwrap());
        let input = int_slot(&mut w, &mut r);
        assert_eq!(input.worker_incarnation(), Some(future.replacement));
        assert_eq!(input.meta.unwrap().output_span.start, 128);
        while f.processing_send.slots() > 0 {
            assert!(f.processing_send.push(actual).is_ok());
        }
        let txn = extent(3, 128, 64);
        f.begin_transaction(txn).unwrap();
        assert!(!f.transaction.as_ref().unwrap().adoption);
        assert!(!f.content_ready(&input, fence()).unwrap());
        assert_eq!(f.transaction.as_ref().unwrap().next_physical, 128);
        assert_eq!(f.accepted_frames(), 128);
        while p.take_processing_reply().is_some() {}
        assert!(f.content_ready(&input, fence()).unwrap());
        let bytes = int_pack(&mut f, &input, 128);
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.key.intent(),
            intent(1, true)
        );
        assert!(f.processing_fade.is_none());
        let mut expected = vec![0; 64 * 8];
        input
            .pack(0, 64, unity(), pcm::Encoding::Pcm32, &mut expected)
            .unwrap();
        assert_eq!(bytes, expected);
        assert!(p.take_processing_reply().is_none());
        assert!(p.take_processing_return().is_none());
        accept(&mut f, txn);
        let receipt = p.take_processing_reply().unwrap();
        assert_eq!(receipt.intent(), intent(1, true));
        assert_eq!(
            receipt.representation(),
            future.replacement.representation()
        );
        assert_eq!(receipt.content().transaction(), txn.id());
        r.returned
            .push(input)
            .unwrap_or_else(|_| panic!("original slot return"));
        drain_simple(&mut p);
        // Same original candidate remains held until an explicit owner-terminal
        // request; no exact intent2 write is required to return it.
        assert!(
            p.retire_unwritten_processing(wet_view.clone(), DspReason::OutputRetired)
                .is_ok()
        );
        f.poll_pre_adoption_control().unwrap();
        let returned = p.take_processing_return().unwrap();
        assert!(Arc::ptr_eq(&returned.prepared.view, &wet_view));
        let reply = p.take_processing_retirement().unwrap();
        assert_eq!(
            reply.disposition,
            ProcessingRetirementDisposition::ReturnedUnwritten
        );
        drop(returned);
        drop(reply);
        drop(wet_view);
        drop(view);
        let input = int_slot(&mut w, &mut r);
        let txn = extent(4, 192, 64);
        f.begin_transaction(txn).unwrap();
        int_pack(&mut f, &input, 192);
        f.abort(Error::WriteFailed);
        assert!(p.take_processing_reply().is_none());
        assert_eq!(f.accepted_frames(), 192);
        r.returned
            .push(input)
            .unwrap_or_else(|_| panic!("original slot return"));
        int_close(w, r, f, p, c);
    }
    #[test]
    fn verified_eof_returns_committed_unwritten_bridge_candidate_without_old_intent_success() {
        let (mut w, mut r, mut f, mut p, c) = integer_rig(Some(173));
        w.pump(&NoTime).unwrap();
        w.pump(&NoTime).unwrap();
        let old = ProcessingPrepared::bypassed(int_key(1, true, w.incarnation().unwrap())).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let input = int_slot(&mut w, &mut r);
        let txn = extent(1, 0, 64);
        f.begin_transaction(txn).unwrap();
        int_pack(&mut f, &input, 0);
        accept(&mut f, txn);
        r.returned.push(input).unwrap_or_else(|_| panic!("return"));
        drain_simple(&mut p);
        let future = w.prepare_bridge(identity(1), intent(2, false)).unwrap();
        let mut wet = int_candidate(future.replacement, &future.conversion, 2);
        let wet_view = wet.preparation_view();
        let ticket = wet
            .reserve_live(&Arc::new(LiveFence::default()), view.clone())
            .unwrap();
        assert!(p.submit_processing(wet).is_ok());
        let input = int_slot(&mut w, &mut r);
        let txn = extent(2, 64, 64);
        f.begin_transaction(txn).unwrap();
        int_pack(&mut f, &input, 64);
        accept(&mut f, txn);
        r.returned.push(input).unwrap_or_else(|_| panic!("return"));
        drain_simple(&mut p);
        let _commit = ticket.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(2, false)).unwrap();
        let txn = extent(3, 128, 64);
        f.begin_transaction(txn).unwrap();
        c.assembly_missing.store(64, Ordering::Release);
        w.request_bridge_commit(future.serial).unwrap();
        let mut completion = None;
        let mut tail = None;
        for _ in 0..32 {
            w.pump(&NoTime).unwrap();
            if tail.is_none() {
                if let Ok(slot) = r.ready.pop() {
                    tail = Some(slot);
                }
            }
            if let Some(value) = w.take_bridge_completion() {
                completion = Some(value);
                break;
            }
        }
        assert_eq!(
            completion,
            Some((future.serial, Err(Error::HandoffNotReady)))
        );
        assert!(w.fault().is_none());
        let tail = tail.unwrap();
        assert_eq!(tail.meta.unwrap().frames, 45);
        assert_eq!(tail.rep, pcm::Representation::I32 { valid_bits: 32 });
        int_pack(&mut f, &tail, 128);
        c.assembly_missing.store(19, Ordering::Release);
        assert!(
            p.retire_unwritten_processing(wet_view.clone(), DspReason::OutputRetired)
                .is_ok()
        );
        f.poll_pre_adoption_control().unwrap();
        let original = p.take_processing_return().unwrap();
        assert!(Arc::ptr_eq(&original.prepared.view, &wet_view));
        let reply = p.take_processing_retirement().unwrap();
        assert_eq!(
            reply.disposition,
            ProcessingRetirementDisposition::ReturnedUnwritten
        );
        assert!(p.take_processing_reply().is_none());
        drop(original);
        drop(reply);
        drop(wet_view);
        drop(view);
        accept(&mut f, txn);
        assert_eq!(f.accepted_frames(), 173);
        assert!(p.take_processing_reply().is_none());
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.key.intent(),
            intent(1, true)
        );
        r.returned.push(tail).unwrap_or_else(|_| panic!("return"));
        int_close(w, r, f, p, c);
    }
    #[test]
    fn newer_prospective_request_uses_actual_healthy_owner_while_another_intent_is_published() {
        let (mut f, mut p) = setup();
        let old =
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap();
        let view = old.preparation_view();
        publish_simple(&mut p, old);
        let txn = extent(1, 0, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(0, 32), 0, 32, 0);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let key2 = simple_key(1, 2, false, pcm::Precision::F64);
        let mut next = ProcessingPrepared::filtered(
            key2.clone(),
            compile(
                key2.dsp(),
                0.0,
                &[BandSpec {
                    id: 1,
                    frequency_hz: 1000.0,
                    gain_db: 3.0,
                    q: 1.0,
                }],
            ),
        )
        .unwrap();
        let next_view = next.preparation_view();
        let ticket2 = next
            .reserve_live(&Arc::new(LiveFence::default()), view.clone())
            .unwrap();
        assert!(p.submit_processing(next).is_ok());
        let txn = extent(2, 32, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(32, 32), 0, 32, 32);
        accept(&mut f, txn);
        drain_simple(&mut p);
        let _commit2 = ticket2.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(2, false)).unwrap();
        let mut latest =
            ProcessingPrepared::bypassed(simple_key(1, 3, true, pcm::Precision::F64)).unwrap();
        let ticket3 = latest
            .reserve_live(&Arc::new(LiveFence::default()), view.clone())
            .unwrap();
        assert!(
            p.submit_processing(latest).is_ok(),
            "actual predecessor1 can back a prospective3 while published2 is still inaudible"
        );
        for (sequence, physical) in [(3, 64), (4, 96)] {
            let txn = extent(sequence, physical, 32);
            f.begin_transaction(txn).unwrap();
            append(&mut f, &slot(physical, 32), 0, 32, physical);
            accept(&mut f, txn);
            let receipt = p.take_processing_reply();
            if let Some(receipt) = receipt {
                assert!(matches!(
                    receipt.phase(),
                    ProcessingSpanPhase::Transitioning { .. }
                ));
            }
            drain_simple(&mut p);
        }
        assert!(ticket3.grant().is_some());
        let _commit3 = ticket3.grant().unwrap().commit().unwrap();
        p.desire_processing(intent(3, true)).unwrap();
        let txn = extent(5, 128, 32);
        f.begin_transaction(txn).unwrap();
        append(&mut f, &slot(128, 32), 0, 32, 128);
        assert!(p.take_processing_return().is_none());
        accept(&mut f, txn);
        let original = p.take_processing_return().unwrap();
        assert!(Arc::ptr_eq(&original.prepared.view, &next_view));
        assert_eq!(
            f.processing_active.as_ref().unwrap().view.key.intent(),
            intent(1, true)
        );
        assert_eq!(f.processing_fade.unwrap().phase, TopologyPhase::FadeIn);
        drop(original);
        drop(next_view);
        drop(view);
        drain_simple(&mut p);
    }
    #[test]
    fn master_original_completion_is_once_only_while_successor_gets_exact_binding_receipt() {
        let (mut f, mut p) = setup();
        p.submit_output_desire(output_command(1, pcm::Precision::F64, 0.0, 0.7), 0.7)
            .unwrap();
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(1, 1, true, pcm::Precision::F64)).unwrap(),
        );
        for (sequence, start) in [(1, 0), (2, 512)] {
            let txn = extent(sequence, start, 512);
            f.begin_transaction(txn).unwrap();
            append(&mut f, &slot(start, 512), 0, 512, start);
            accept(&mut f, txn);
            while p.take_processing_reply().is_some() {}
            while p.take_master_reply().is_some() {}
            while p.take_processing_basis().is_some() {}
            while p.take_preparation_basis().is_some() {}
        }
        assert!(f.output.applied);
        assert_eq!(
            f.output.replies.slots(),
            0,
            "original completion deliberately held"
        );
        publish_simple(
            &mut p,
            ProcessingPrepared::bypassed(simple_key(2, 1, true, pcm::Precision::F32)).unwrap(),
        );
        let input = slot_for(2, pcm::Precision::F32, 3, 0, 64);
        let txn = extent(3, 1024, 64);
        f.begin_transaction(txn).unwrap();
        let bytes = append(&mut f, &input, 0, 64, 1024);
        accept(&mut f, txn);
        let binding = p.take_master_reply().unwrap();
        assert_eq!(binding.content.transaction(), txn.id());
        assert_eq!(binding.incarnation.precision(), pcm::Precision::F32);
        assert_eq!(binding.incarnation.remaining_output_frames(), 0);
        assert_eq!(binding.incarnation.command_revision().get(), 1);
        let original = p.take_output_reply().unwrap();
        assert_eq!(original.revision.get(), 1);
        assert_eq!(original.span.span.start, 960);
        assert!(p.take_output_reply().is_none());
        assert!(f.output.applied);
        assert_eq!(f.output.limit(), usize::MAX);
        let expected = f64::from((0.125_f32) * (0.7_f32));
        assert!(
            bytes
                .chunks_exact(8)
                .all(|b| f64::from_le_bytes(b.try_into().unwrap()).to_bits() == expected.to_bits())
        );
        drain_simple(&mut p);
        let txn = extent(4, 1088, 64);
        f.begin_transaction(txn).unwrap();
        append(
            &mut f,
            &slot_for(2, pcm::Precision::F32, 3, 64, 64),
            0,
            64,
            1088,
        );
        accept(&mut f, txn);
        assert!(p.take_output_reply().is_none());
    }
    #[test]
    fn configured_general_route_refuses_legacy_numeric_ingress_and_keeps_compatibility_separate() {
        let tuple = Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            super::super::super::super::output_policy::HeaderForm::Extensible,
        )
        .unwrap();
        let (mut f, mut p) =
            Facade::reserve_general(tuple, 512, pcm::Precision::F64, 8192).unwrap();
        let legacy = prepared(1, 1, pcm::Precision::F64, 0.0, &[]);
        let pointer = &*legacy as *const Prepared;
        let returned = match p.submit(legacy) {
            Err(original) => original,
            Ok(()) => panic!("configured general route accepted legacy numerical owner"),
        };
        assert_eq!(&*returned as *const Prepared, pointer);
        drop(returned);
        assert_eq!(p.preparation_owners(), 0);
        assert!(matches!(
            p.reserve_source_exchange(),
            Err(Error::HandoffNotReady)
        ));
        let initial = general_initial_setup(intent(1, false));
        assert_eq!(
            f.prepare_initial_dsp(&initial, identity(1), tuple, fence()),
            Err(Error::Invariant)
        );
        assert!(f.active.is_none() && f.second.is_none() && f.waiting.is_none());
        let (mut compatibility, mut port) = setup();
        publish(&mut port, bound(1, &[]));
        let txn = extent(1, 0, 32);
        compatibility.begin_transaction(txn).unwrap();
        append(&mut compatibility, &slot(0, 32), 0, 32, 0);
        accept(&mut compatibility, txn);
        drain(&mut port);
        let txn = extent(2, 32, 32);
        compatibility.begin_transaction(txn).unwrap();
        let mut calls = 0;
        let input = slot(32, 32);
        assert_eq!(
            compatibility.pack_with_reservation(
                &input,
                0,
                32,
                unity(),
                pcm::Encoding::Float64,
                fence(),
                32,
                &mut |_, _| {
                    calls += 1;
                    Err(Error::Invariant)
                }
            ),
            Err(Error::Invariant)
        );
        assert_eq!(
            calls, 0,
            "legacy processing/replay cannot enter the configured prepack contract"
        );
        compatibility.abort(Error::Canceled);
    }
}

#[test]
fn all_twenty_one_render_rings_charge_actual_payload_and_shared_backend_allocations() {
    fn check<T>(lane: &'static str, capacity: usize) -> (usize, usize) {
        let term = ring_allocation::<T>(lane, capacity).unwrap();
        assert_ne!(std::mem::size_of::<T>(), 0, "{lane}");
        let ((producer, consumer), calls, bytes) =
            crate::performance_support::allocations(|| RingBuffer::<T>::new(capacity));
        assert_eq!(
            calls, 2,
            "{lane}: original Vec and original Arc allocations"
        );
        assert_eq!(
            bytes as usize,
            term.payload_bytes + term.backend_bytes,
            "{lane}"
        );
        assert_eq!(producer.buffer().capacity(), capacity, "{lane}");
        assert!(std::ptr::eq(producer.buffer(), consumer.buffer()), "{lane}");
        // One handle's release must retain that same original backend for its
        // peer. No payload or control allocation occurs while retaining it.
        let backend = consumer.buffer() as *const _;
        let ((), calls, bytes) = crate::performance_support::allocations(|| drop(producer));
        assert_eq!((calls, bytes), (0, 0), "{lane}");
        assert_eq!(consumer.buffer() as *const _, backend, "{lane}");
        assert_eq!(consumer.buffer().capacity(), capacity, "{lane}");
        drop(consumer);
        (term.payload_bytes, term.backend_bytes)
    }
    macro_rules! check_rows {
        ($(($name:literal, $ty:ty, $capacity:expr)),* $(,)?) => {{
            let rows = [$(check::<$ty>($name, $capacity)),*];
            assert_eq!(rows.len(), 21);
            let measured = rows.iter().fold((0usize, 0usize), |(p, b), (np, nb)| (p + np, b + nb));
            assert_eq!(measured, render_ring_bytes().unwrap());
        }};
    }
    render_ring_catalog!(check_rows);
    println!(
        "R_RENDER_CHANNEL_ALLOCATIONS={}",
        Facade::requested_channel_resource_accounting().unwrap()
    );
}

// GPL-3.0-only. Policy3 affected R paths at the proposed actual wake geometry.
use super::*;
use std::cell::Cell;
#[path = "render_normal_geometry.rs"]
mod normal_geometry;

#[derive(Clone, Copy, Default)]
struct Observation {
    active: bool,
    geometry: bool,
    horizon: usize,
    slot_frames: usize,
    kind: u8,
    normal_slots: usize,
    tiny_slots: usize,
    zero_slots: usize,
    writes: usize,
    zero_tail_nonzero_samples: usize,
}
thread_local! { static OBSERVATION: Cell<Observation> = const { Cell::new(Observation {
    active:false, geometry:false, horizon:0, slot_frames:0, kind:0, normal_slots:0, tiny_slots:0, zero_slots:0, writes:0,
    zero_tail_nonzero_samples:0,
}) }; }
struct Scope(Observation, std::marker::PhantomData<std::rc::Rc<()>>);
impl Scope {
    fn enter() -> Self {
        Self(
            OBSERVATION.replace(Observation {
                active: true,
                ..Observation::default()
            }),
            std::marker::PhantomData,
        )
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        OBSERVATION.set(self.0);
    }
}
pub(crate) fn enabled() -> bool {
    OBSERVATION.get().active
}
pub(crate) fn guard_requested() -> bool {
    OBSERVATION.get().geometry
}
pub(crate) fn compiled_horizon() -> usize {
    let o = OBSERVATION.get();
    if o.horizon != 0 {
        o.horizon
    } else if o.geometry {
        1056
    } else {
        256
    }
}
pub(crate) fn slot_frames(default: usize) -> usize {
    let configured = OBSERVATION.get().slot_frames;
    if configured == 0 { default } else { configured }
}
pub(crate) fn fill_at_publication(data: &mut Data, samples: usize) {
    if OBSERVATION.get().slot_frames != 0 {
        assert!(fill(data, samples));
    }
}
pub(crate) fn begin(stage: &str, at: u64, rate: u32) {
    let mut o = OBSERVATION.get();
    if !o.active {
        return;
    }
    o.kind = if stage == "native_retained_zero_tail" {
        2
    } else if stage == "native_tail_excitation" || at < u64::from(rate) * 32 / 1000 {
        0
    } else {
        1
    };
    OBSERVATION.set(o);
}
pub(crate) fn fill(data: &mut Data, samples: usize) -> bool {
    let mut o = OBSERVATION.get();
    if !o.active {
        return false;
    }
    macro_rules! write {
        ($values:ident, $ty:ty) => {{
            for (i, v) in $values[..samples].iter_mut().enumerate() {
                *v = match o.kind {
                    0 => [0.0 as $ty, 1.0, -1.0, 0.125, -0.125][i % 5],
                    1 => [
                        0.0 as $ty,
                        -0.0,
                        <$ty>::MIN_POSITIVE,
                        -<$ty>::MIN_POSITIVE,
                        <$ty>::from_bits(1),
                        -<$ty>::from_bits(1),
                        <$ty>::from_bits(3),
                        -<$ty>::from_bits(3),
                    ][i % 8],
                    _ => 0.0,
                };
            }
        }};
    }
    match data {
        Data::F32(values) => write!(values, f32),
        Data::F64(values) => write!(values, f64),
        _ => return false,
    }
    match o.kind {
        0 => o.normal_slots += 1,
        1 => o.tiny_slots += 1,
        _ => o.zero_slots += 1,
    }
    OBSERVATION.set(o);
    true
}
pub(crate) fn observe_write(bytes: &[u8]) {
    let mut o = OBSERVATION.get();
    if !o.active {
        return;
    }
    assert_eq!(bytes.len() % 4, 0);
    for sample in bytes.chunks_exact(4) {
        let value = f32::from_le_bytes(sample.try_into().unwrap());
        assert!(
            value.is_finite(),
            "Actual Float32 native packet must be finite"
        );
        if o.kind == 2 && value != 0.0 {
            o.zero_tail_nonzero_samples += 1;
        }
    }
    o.writes += 1;
    OBSERVATION.set(o);
}
fn annotate(mut value: Value, source: bool) -> Value {
    let o = OBSERVATION.get();
    assert!(value["error"].is_null(), "{value}");
    assert!(o.normal_slots > 0 && o.tiny_slots > 0);
    if !source {
        assert!(
            o.zero_slots > 0 && o.zero_tail_nonzero_samples > 0,
            "Normal excitation must leave an actually rendered finite retained tail"
        );
    }
    assert_eq!(value["native_accepted_frames"], value["content_frames"]);
    assert_eq!(value["silence_frames"], 0);
    value["cohort_kind"] = json!(if source {
        "policy3_source_overlap"
    } else {
        "policy3_active_replay_gain_output_tail"
    });
    value["wake_period_frames"] = json!(128);
    value["wake_budget_ns"] = json!(128.0 * 1e9 / 48000.0);
    value["input_counts"] = json!({"normal_slots":o.normal_slots,"tiny_slots":o.tiny_slots,
        "zero_slots":o.zero_slots,"native_writes":o.writes,"zero_tail_nonzero_output_samples":o.zero_tail_nonzero_samples});
    value
}
fn row(precision: pcm::Precision, frames: usize) -> Row {
    Row {
        base: Config {
            rate: 48000,
            mask: 3,
            precision,
            frames,
            slow: false,
            integer: false,
            encoding: pcm::Encoding::Float32,
        },
        bits: None,
    }
}
#[test]
#[ignore = "Only policy3 affected paths; complete calls at actual proposed P128/B256,1024"]
fn resource_native_rounding_qualified_geometry() {
    assert!(!cfg!(debug_assertions));
    assert_eq!(processing::eq::NUMERICAL_POLICY, 3);
    let mut rows = Vec::new();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        for frames in [256, 1024] {
            for trial in 0..3 {
                let _scope = Scope::enter();
                rows.push(annotate(cohort(row(precision, frames), trial), false));
            }
        }
        let _scope = Scope::enter();
        rows.push(annotate(
            integer_boundaries::source_overlap(row(precision, 1024), 0),
            true,
        ));
    }
    let mut integer = row(pcm::Precision::F64, 1024);
    integer.base.integer = true;
    integer.bits = Some(32);
    let mut value = cohort(integer, 0);
    assert!(value["error"].is_null(), "{value}");
    value["cohort_kind"] = json!("policy3_ordinary_integer_control");
    value["wake_period_frames"] = json!(128);
    rows.push(value);
    assert_eq!(rows.len(), 15);
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":7,"numerical_policy":3,"ramp_policy":2,
        "scope":"Affected native scalar paths; full-buffer service against P128; fake device only, no native/headroom witness",
        "rows":rows})
    );
}

#[test]
#[ignore = "Only actual480/1056 geometry, both preserved numerical widths"]
fn resource_native_geometry_480_1056() {
    assert!(!cfg!(debug_assertions));
    let mut rows = Vec::new();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let _scope = Scope::enter();
        let mut o = OBSERVATION.get();
        o.geometry = true;
        OBSERVATION.set(o);
        let mut value = integer_boundaries::source_overlap(row(precision, 1056), 0);
        assert!(value["error"].is_null(), "{value}");
        assert_eq!(value["native_accepted_frames"], value["content_frames"]);
        assert_eq!(value["reserved_buffer_frames"], 1056);
        let o = OBSERVATION.get();
        assert!(o.normal_slots > 0 && o.tiny_slots > 0 && o.zero_tail_nonzero_samples > 0);
        value["wake_period_frames"] = json!(480);
        value["compiled_horizon"] = json!(1056);
        value["cohort_kind"] = json!("guarded_actual480_1056_three_owner_output_overlap");
        value["input_counts"] = json!({"normal_slots":o.normal_slots,"tiny_slots":o.tiny_slots,
            "zero_slots":o.zero_slots,"native_writes":o.writes,"zero_tail_nonzero_output_samples":o.zero_tail_nonzero_samples});
        rows.push(value);
    }
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":8,"scope":"One actual480/1056 geometry; both widths; no hardware wake/native witness", "rows":rows})
    );
}

#[test]
fn native_rounding_terminal_and_write_confirmation_controls() {
    struct Refuse {
        frames: u64,
        writes: usize,
    }
    impl Device for Refuse {
        fn clock(&mut self) -> Result<(u64, u64)> {
            Ok((self.frames, 48000))
        }
        fn write(&mut self, _: usize, _: &[u8]) -> Result<()> {
            self.writes += 1;
            Err(Error::WriteFailed)
        }
        fn halt(&mut self) -> Result<()> {
            Ok(())
        }
    }
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        for kind in 0..3 {
            let row = row(precision, 256);
            let mut g = Graph::new_enforcing_live_policy(row.base).unwrap();
            // The disabled shape enables suppression; +24dB would become
            // unity there. Use the ordinary unsuppressed shape and assert
            // the actual P gain before calling this an overflow control.
            let requested = if kind == 1 { 24.0 } else { -12.0 };
            let prepared = bank(row, 1, 0, requested).unwrap();
            assert_eq!(prepared.compiled.gain().effective_db, requested);
            g.submit(prepared, 0).unwrap();
            g.service(1, 256).unwrap();
            g.drain();
            let accepted = g.renderer.dsp().unwrap().accepted_frames();
            let content = g.renderer.submissions().content;
            g.publish(1, 256);
            let mut slot = g.renderer.ready.pop().unwrap();
            match &mut slot.data {
                Data::F32(values) => values.fill(match kind {
                    0 => f32::NAN,
                    1 => f32::MAX,
                    _ => f32::from_bits(1),
                }),
                Data::F64(values) => values.fill(match kind {
                    0 => f64::NAN,
                    1 => f64::MAX,
                    _ => f64::from_bits(1),
                }),
                _ => unreachable!(),
            }
            assert!(g.writer.ready.push(slot).is_ok());
            let mut refused = Refuse {
                frames: g.output.frames,
                writes: 0,
            };
            let result = crate::playback::pcm::assert_no_heap(|| {
                g.renderer.service(&mut refused, 256, unity())
            });
            match kind {
                0 => assert_eq!(result, Err(Error::Dsp(DspError::NonFiniteInput))),
                1 => assert!(
                    matches!(
                        result,
                        Err(Error::Dsp(
                            DspError::ScalarOverflow | DspError::BoundOverflow
                        ))
                    ),
                    "{result:?}"
                ),
                _ => assert_eq!(result, Err(Error::WriteFailed)),
            }
            assert_eq!(g.renderer.submissions().content, content);
            assert_eq!(g.renderer.dsp().unwrap().accepted_frames(), accepted);
            assert_eq!(refused.writes, usize::from(kind == 2));
            while let Some(reply) = g.port.take_reply() {
                assert_ne!(reply.receipt.state, ReceiptState::Applied);
                drop(reply);
            }
            let previous_writes = refused.writes;
            assert!(g.renderer.service(&mut refused, 256, unity()).is_err());
            assert_eq!(
                refused.writes, previous_writes,
                "Terminal service never retries invalid/native-rejected frames"
            );
            println!(
                "R_NATIVE_TERMINAL:{precision:?}:kind={kind}:result={result:?}:accepted={accepted}:writes={previous_writes}"
            );
        }
    }
}

use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe, Layout};

fn request<'a, T: Native>(
    bands: &'a [BandSpec],
    db: f64,
    suppress: bool,
    source: Layout,
    target: Layout,
    source_rate: u32,
) -> CompileRequest<'a> {
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: suppress,
        },
        gain: GainInput {
            requested_db: db,
            peak: PeakInput::Unknown,
        },
        rate: 48000,
        precision: T::PRECISION,
        matrix: MatrixBasis::from_matrix(
            &Matrix::<T>::new(source, target, IncludeLfe::Off).unwrap(),
            source_rate,
            48000,
        )
        .unwrap(),
        basis: InputBasis {
            source: 1,
            header_policy: 2,
            matrix: 3,
            src: 4,
        },
        horizon: 256,
    }
}
fn bank<T: Native>(
    bands: &[BandSpec],
    db: f64,
    suppress: bool,
    source: Layout,
    target: Layout,
    source_rate: u32,
) -> CompiledDsp {
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            request::<T>(bands, db, suppress, source, target, source_rate),
            || false,
        )
        .unwrap()
}
fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn scale32(x: f32, s: PlacedScale) -> f32 {
    (f64::from(x) * s.mantissa * 2.0f64.powi(s.exponent)) as f32
}

// Independent bounded exact dyadic/native-nearest-even scale interpolation.
// None of the production interpolation/projection/scaling helpers is called.
fn term_ref(value: f64, extra: i32) -> (u128, i32) {
    let bits = value.to_bits();
    let field = ((bits >> 52) & 2047) as i32;
    assert!(field > 0 && field < 2047);
    (
        u128::from((bits & ((1u64 << 52) - 1)) | (1u64 << 52)),
        field - 1023 - 52 + extra,
    )
}
fn mix_ref(
    from: PlacedScale,
    to: PlacedScale,
    k: u32,
    n: u32,
    precision: Precision,
) -> PlacedScale {
    if k == 0 {
        return from;
    }
    if k == n {
        return to;
    }
    let (a, b) = match precision {
        Precision::F32 => {
            let b = k as f32 / n as f32;
            (f64::from(1.0f32 - b), f64::from(b))
        }
        Precision::F64 => {
            let b = k as f64 / n as f64;
            (1.0 - b, b)
        }
    };
    let (x, xe) = term_ref(from.mantissa, from.exponent);
    let (y, ye) = term_ref(to.mantissa, to.exponent);
    let (a, ae) = term_ref(a, 0);
    let (b, be) = term_ref(b, 0);
    let e = (xe + ae).min(ye + be);
    let xs = (xe + ae - e) as u32;
    let ys = (ye + be - e) as u32;
    assert!(xs < (x * a).leading_zeros() && ys < (y * b).leading_zeros());
    let sum = ((x * a) << xs).checked_add((y * b) << ys).unwrap();
    let p = if precision == Precision::F32 { 24 } else { 53 };
    let mut shift = 128 - sum.leading_zeros() - p;
    assert!(shift > 0);
    let mut q = sum >> shift;
    let rem = sum & ((1u128 << shift) - 1);
    let half = 1u128 << (shift - 1);
    q += u128::from(rem > half || (rem == half && q & 1 != 0));
    if q == 1u128 << p {
        q >>= 1;
        shift += 1;
    }
    let exponent = e + shift as i32 + p as i32 - 1;
    let mantissa = if precision == Precision::F32 {
        f64::from(f32::from_bits((127 << 23) | ((q as u32) & ((1 << 23) - 1))))
    } else {
        f64::from_bits((1023u64 << 52) | ((q as u64) & ((1 << 52) - 1)))
    };
    PlacedScale { mantissa, exponent }
}
fn reference_f32(bank: &CompiledDsp, global: &[PlacedScale], input: &[f32]) -> Vec<f32> {
    let channels = bank.channels();
    let mut histories = vec![[[0.0f32; 4]; MAX_BANDS]; channels];
    let mut out = vec![0.0; input.len()];
    let interior: i32 = bank.scales()[1..bank.section_count().max(1)]
        .iter()
        .map(|s| s.exponent)
        .sum();
    let post = if bank.section_count() == 0 {
        PlacedScale {
            mantissa: 1.0,
            exponent: 0,
        }
    } else {
        bank.scales()[bank.section_count()]
    };
    for (frame, row) in input.chunks_exact(channels).enumerate() {
        for (ch, &raw) in row.iter().enumerate() {
            if bank.active_channels() & (1 << ch) == 0 {
                continue;
            }
            let x = if bank.eq_channels() & (1 << ch) == 0 {
                scale32(raw, global[frame])
            } else {
                let mut x = scale32(
                    raw,
                    PlacedScale {
                        mantissa: global[frame].mantissa,
                        exponent: global[frame].exponent - interior - post.exponent,
                    },
                );
                for i in 0..bank.section_count() {
                    if i > 0 {
                        x = scale32(x, bank.scales()[i]);
                    }
                    let c = bank.section_certificate(i).unwrap().coefficients();
                    let c = [
                        c.b0 as f32,
                        c.b1 as f32,
                        c.b2 as f32,
                        c.a1 as f32,
                        c.a2 as f32,
                    ];
                    let h = &mut histories[ch][i];
                    let p0 = c[0] * x;
                    let p1 = c[1] * h[0];
                    let p2 = c[2] * h[1];
                    let p3 = c[3] * h[2];
                    let p4 = c[4] * h[3];
                    let s0 = p0 + p1;
                    let s1 = s0 + p2;
                    let s2 = s1 - p3;
                    let y = s2 - p4;
                    h[1] = h[0];
                    h[0] = x;
                    h[3] = h[2];
                    h[2] = y;
                    x = y;
                }
                scale32(x, post)
            };
            // Keep the reference visibly single-gain: no second host multiplication.
            out[frame * channels + ch] = x;
        }
    }
    out
}

fn reference_f64(bank: &CompiledDsp, global: &[PlacedScale], input: &[f64]) -> Vec<f64> {
    fn scale(x: f64, s: PlacedScale) -> f64 {
        let factor = s.mantissa * 2.0f64.powi(s.exponent);
        assert!(factor.is_normal());
        x * factor
    }
    let channels = bank.channels();
    let mut histories = vec![[[0.0f64; 4]; MAX_BANDS]; channels];
    let mut out = vec![0.0; input.len()];
    let interior: i32 = bank.scales()[1..bank.section_count().max(1)]
        .iter()
        .map(|s| s.exponent)
        .sum();
    let post = if bank.section_count() == 0 {
        PlacedScale {
            mantissa: 1.0,
            exponent: 0,
        }
    } else {
        bank.scales()[bank.section_count()]
    };
    for (frame, row) in input.chunks_exact(channels).enumerate() {
        for (ch, &raw) in row.iter().enumerate() {
            if bank.active_channels() & (1 << ch) == 0 {
                continue;
            }
            let x = if bank.eq_channels() & (1 << ch) == 0 {
                scale(raw, global[frame])
            } else {
                let mut x = scale(
                    raw,
                    PlacedScale {
                        mantissa: global[frame].mantissa,
                        exponent: global[frame].exponent - interior - post.exponent,
                    },
                );
                for i in 0..bank.section_count() {
                    if i > 0 {
                        x = scale(x, bank.scales()[i]);
                    }
                    let c = bank.section_certificate(i).unwrap().coefficients();
                    let c = [c.b0, c.b1, c.b2, c.a1, c.a2];
                    let h = &mut histories[ch][i];
                    let p0 = c[0] * x;
                    let p1 = c[1] * h[0];
                    let p2 = c[2] * h[1];
                    let p3 = c[3] * h[2];
                    let p4 = c[4] * h[3];
                    let s0 = p0 + p1;
                    let s1 = s0 + p2;
                    let s2 = s1 - p3;
                    let y = s2 - p4;
                    h[1] = h[0];
                    h[0] = x;
                    h[3] = h[2];
                    h[2] = y;
                    x = y;
                }
                scale(x, post)
            };
            out[frame * channels + ch] = x;
        }
    }
    out
}

#[test]
fn p_filtered_projection_cross_precision_actual_ramp_new_state_and_remaining_frames() {
    let stereo = Conventional::Stereo.layout();
    let target = Layout::from_mask(kouphonic_pcm_core::KNOWN_SPEAKER_MASK).unwrap();
    let old_bands = [BandSpec {
        id: 1,
        frequency_hz: 700.0,
        gain_db: 3.0,
        q: 1.0,
    }];
    let new_bands = [BandSpec {
        id: 1,
        frequency_hz: 2100.0,
        gain_db: -3.0,
        q: 0.7,
    }];
    let old = bank::<f64>(&old_bands, -3.0, false, stereo, target, 48000);
    let goal = bank::<f64>(&old_bands, -12.0, false, stereo, target, 48000);
    let old_ramp =
        prepare_gain_ramp(&old, &old.gain_target(), &goal.gain_target(), nz(97)).unwrap();
    let actual = old_ramp.target_at(37).unwrap();
    let new = bank::<f32>(
        &new_bands,
        6.0,
        false,
        Conventional::Mono.layout(),
        target,
        44100,
    );
    let saved_gain = new.gain();
    let anchor = new.project_source_gain(&actual).unwrap();
    assert!(anchor.state_compatible(&new));
    assert!(!actual.state_compatible(&new));
    assert_eq!(new.gain(), saved_gain);
    assert_eq!(
        anchor.global_scale().mantissa.to_bits(),
        f64::from(actual.global_scale().mantissa as f32).to_bits()
    );
    assert_eq!(
        anchor.global_scale().exponent,
        actual.global_scale().exponent
    );
    assert_ne!(anchor.global_scale(), new.gain_target().global_scale());
    let template =
        prepare_gain_ramp(&new, &new.gain_target(), &new.gain_target(), nz(960)).unwrap();
    let ramp = template.reanchor_from_with_frames(&anchor, nz(60)).unwrap();
    assert_eq!(ramp.total_frames().get(), 60);
    let input: Vec<f32> = (0..60 * 18)
        .map(|i| ((i * 37 % 997) as f32 - 498.0) * 1e-7)
        .collect();
    let mut output = vec![0.0; input.len()];
    let mut state = DspState::new(&new);
    state
        .process_gain_ramp_f32(&new, &ramp, 0, &input[..17 * 18], &mut output[..17 * 18])
        .unwrap();
    state
        .process_gain_ramp_f32(&new, &ramp, 17, &input[17 * 18..], &mut output[17 * 18..])
        .unwrap();
    let globals: Vec<_> = (1..=60)
        .map(|k| {
            mix_ref(
                anchor.global_scale(),
                new.gain_target().global_scale(),
                k,
                60,
                Precision::F32,
            )
        })
        .collect();
    let expected = reference_f32(&new, &globals, &input);
    assert_eq!(
        output.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    let held = ramp.target_at(23).unwrap();
    let next = bank::<f64>(&old_bands, -6.0, false, stereo, target, 48000);
    let projected = next.project_source_gain(&held).unwrap();
    assert_eq!(projected.global_scale(), held.global_scale());
    let next_template =
        prepare_gain_ramp(&next, &next.gain_target(), &next.gain_target(), nz(960)).unwrap();
    let next_ramp = next_template
        .reanchor_from_with_frames(&projected, nz(37))
        .unwrap();
    assert_eq!(next_ramp.total_frames().get(), 37);
    let input64: Vec<f64> = (0..37 * 18)
        .map(|i| ((i * 17 % 113) as f64 - 56.0) * 1e-7)
        .collect();
    let mut output64 = vec![0.0; input64.len()];
    let mut state64 = DspState::new(&next);
    state64
        .process_gain_ramp_f64(
            &next,
            &next_ramp,
            0,
            &input64[..7 * 18],
            &mut output64[..7 * 18],
        )
        .unwrap();
    state64
        .process_gain_ramp_f64(
            &next,
            &next_ramp,
            7,
            &input64[7 * 18..],
            &mut output64[7 * 18..],
        )
        .unwrap();
    let globals64: Vec<_> = (1..=37)
        .map(|k| {
            mix_ref(
                projected.global_scale(),
                next.gain_target().global_scale(),
                k,
                37,
                Precision::F64,
            )
        })
        .collect();
    let expected64 = reference_f64(&next, &globals64, &input64);
    assert_eq!(
        output64.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        expected64.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );

    assert_eq!(next_ramp.target_at(37).unwrap(), next.gain_target());
    assert!(next_ramp.target_at(38).is_err());
    let mut scratch = [0.0f32; 18];
    assert!(matches!(
        DspState::new(&old).process_gain_target_f32(&new, &anchor, &input[..18], &mut scratch),
        Err(DspError::IncompatibleState)
    ));
}

#[test]
fn p_filtered_projection_distributed_b_placement_lfe_subnormals_and_once_gain() {
    let full = Layout::from_mask(kouphonic_pcm_core::KNOWN_SPEAKER_MASK).unwrap();
    let bands: Vec<_> = (0..32)
        .map(|i| BandSpec {
            id: i + 1,
            frequency_hz: 1000.0,
            gain_db: 24.0,
            q: 1.0,
        })
        .collect();
    let old = bank::<f64>(&bands, 0.0, true, full, full, 48000);
    let guarded = bank::<f64>(&bands, 0.0, true, full, full, 44100);
    let guards = transition_guard_targets(&old, &guarded).unwrap();
    let old_ramp = prepare_gain_ramp(&old, &guards.old, &old.gain_target(), nz(960)).unwrap();
    let actual = old_ramp.target_at(137).unwrap();
    let new = bank::<f32>(&bands, 0.0, true, full, full, 44100);
    let gain = new.gain();
    let anchor = new.project_source_gain(&actual).unwrap();
    assert_eq!(new.gain(), gain);
    assert!(
        new.scales()[1..new.section_count()]
            .iter()
            .any(|s| s.exponent != 0)
    );
    assert!(anchor.state_compatible(&new));
    let input: Vec<f32> = (0..257 * 18)
        .map(|i| {
            if i % 18 == 3 {
                0.125
            } else {
                ((i * 31 % 127) as f32 - 63.0) * 1e-11
            }
        })
        .collect();
    let mut out = vec![0.0; input.len()];
    let mut state = DspState::new(&new);
    state
        .process_gain_target_f32(&new, &anchor, &input[..113 * 18], &mut out[..113 * 18])
        .unwrap();
    state
        .process_gain_target_f32(&new, &anchor, &input[113 * 18..], &mut out[113 * 18..])
        .unwrap();
    let expected = reference_f32(&new, &vec![anchor.global_scale(); 257], &input);
    assert_eq!(
        out.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    assert!(
        out.chunks_exact(18)
            .all(|row| row[3] != 0.0 && row[3].is_subnormal())
    );
    let double = scale32(out[3], anchor.global_scale());
    assert_ne!(out[3].to_bits(), double.to_bits());
}

#[test]
fn p_filtered_projection_native_ties_invalid_state_and_runtime_failures_remain_failures() {
    let layout = Conventional::Stereo.layout();
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 1000.0,
        gain_db: 3.0,
        q: 1.0,
    }];
    let old = bank::<f64>(&bands, 0.0, false, layout, layout, 48000);
    let new = bank::<f32>(&bands, -3.0, false, layout, layout, 48000);
    for mantissa in [
        1.0 + 2.0f64.powi(-24),
        1.0 + 3.0 * 2.0f64.powi(-24),
        2.0f64.next_down(),
    ] {
        let mut actual = old.gain_target();
        actual.placement.global = PlacedScale {
            mantissa,
            exponent: -1,
        };
        let projected = new.project_source_gain(&actual).unwrap();
        assert_eq!(
            projected.global_scale().mantissa.to_bits(),
            f64::from(mantissa as f32).to_bits()
        );
        assert_eq!(projected.global_scale().exponent, -1);
    }
    let mut invalid = old.gain_target();
    invalid.placement.global.mantissa = f64::NAN;
    assert_eq!(
        new.project_source_gain(&invalid).unwrap_err(),
        DspError::Parameter
    );
    let mut invalid = old.gain_target();
    invalid.placement.global.exponent = i32::MAX;
    assert_eq!(
        new.project_source_gain(&invalid).unwrap_err(),
        DspError::ScalarOverflow
    );
    let mut invalid = old.gain_target();
    invalid.interior += 1;
    assert_eq!(
        new.project_source_gain(&invalid).unwrap_err(),
        DspError::IncompatibleState
    );
    let mut invalid = new.gain_target();
    invalid.placement.input.mantissa = 1.0 + 2.0f64.powi(-40);
    assert_eq!(
        new.project_source_gain(&invalid).unwrap_err(),
        DspError::Precision
    );
    let mut malformed = new.clone();
    malformed.sections[0] = None;
    assert_eq!(
        malformed
            .project_source_gain(&old.gain_target())
            .unwrap_err(),
        DspError::IncompatibleState
    );
    let anchor = new.project_source_gain(&old.gain_target()).unwrap();
    let mut out = [1.0f32; 2];
    assert!(matches!(
        DspState::new(&new).process_gain_target_f32(&new, &anchor, &[f32::NAN, 0.0], &mut out),
        Err(DspError::NonFiniteInput)
    ));
    assert_eq!(out, [0.0; 2]);
}

#[test]
fn p_filtered_projection_six_retained_banks_have_bounded_pinned_capacity() {
    let needed = DspCompiler::cache_bytes_for_retained_banks(6).unwrap();
    assert!(matches!(
        DspCompiler::with_retained_banks(needed - 1, 6),
        Err(DspError::CacheBudget)
    ));
    assert!(DspCompiler::cache_bytes_for_retained_banks(7).is_err());
    let mut compiler = DspCompiler::with_retained_banks(needed, 6).unwrap();
    assert_eq!(compiler.certificate_capacity(), 192);
    let layout = Conventional::Stereo.layout();
    let mut held = Vec::new();
    for group in 0..6 {
        let bands: Vec<_> = (0..32)
            .map(|i| BandSpec {
                id: i + 1,
                frequency_hz: 500.0 + group as f64 * 2000.0 + i as f64 * 10.0,
                gain_db: 3.0,
                q: 1.0,
            })
            .collect();
        held.push(
            compiler
                .compile(
                    request::<f64>(&bands, 0.0, false, layout, layout, 48000),
                    || false,
                )
                .unwrap(),
        );
        assert_eq!(compiler.stats().entries, (group + 1) * 32);
    }
    let fresh = [BandSpec {
        id: 1,
        frequency_hz: 17001.0,
        gain_db: 3.0,
        q: 1.0,
    }];
    let r = request::<f64>(&fresh, 0.0, false, layout, layout, 48000);
    assert!(matches!(
        compiler.prepare_filter(r, || false),
        FilterPreparationOutcome::TransientBlocked(_)
    ));
    let owner = Arc::new(held.pop().unwrap());
    let view = Arc::clone(&owner);
    drop(owner);
    assert!(
        matches!(
            compiler.prepare_filter(r, || false),
            FilterPreparationOutcome::TransientBlocked(_)
        ),
        "a retained numerical view still pins certificates"
    );
    drop(view);
    assert!(matches!(
        compiler.prepare_filter(r, || false),
        FilterPreparationOutcome::Ready(_)
    ));
    assert!(compiler.stats().bytes <= compiler.configured_cache_bytes());
    assert!(compiler.configured_cache_bytes() <= needed);
    let legacy = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    assert_eq!(legacy.certificate_capacity(), 96);
    println!(
        "P_FILTER_CACHE|default96_bytes={}|four_bank_bytes={}|six_bank_bytes={needed}|compiler_inline={}|configured={}",
        DspCompiler::CACHE_BYTES,
        DspCompiler::cache_bytes_for_retained_banks(4).unwrap(),
        DspCompiler::INLINE_BYTES,
        compiler.configured_cache_bytes()
    );
}

#[path = "cross_mode_projection_tests.rs"]
mod cross_mode_tests;

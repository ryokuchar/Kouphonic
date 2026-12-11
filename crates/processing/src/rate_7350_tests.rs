//! Independent analytic signal controls for the lower finite rate boundary.
use super::*;

#[test]
fn p_rate7350_scalar_filter_nyquist_gain_roles_and_frame_duration() {
    use eq::scalar::{ScalarPlan, ScalarRequest};
    for rate in [7350, 7351, 7999] {
        let full = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
        for precision in [Precision::F32, Precision::F64] {
            let bands = [
                BandSpec {
                    id: 1,
                    frequency_hz: 1000.0,
                    gain_db: 6.0,
                    q: 1.0,
                },
                BandSpec {
                    id: 2,
                    frequency_hz: f64::from(rate) / 2.0,
                    gain_db: 24.0,
                    q: 20.0,
                },
                BandSpec {
                    id: 3,
                    frequency_hz: 20000.0,
                    gain_db: 24.0,
                    q: 20.0,
                },
            ];
            let mut req = request(&bands, precision, rate, full);
            req.gain.requested_db = -6.020599913279624;
            let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
                .unwrap()
                .compile(req, || false)
                .unwrap();
            assert_eq!(bank.section_count(), 1);
            assert_eq!(bank.gain().eq_db, 6.0);
            let scalar = ScalarPlan::new(ScalarRequest {
                gain: req.gain,
                suppress_boosts: false,
                rate,
                precision,
                matrix: req.matrix,
                basis: req.basis,
            })
            .unwrap();
            let mut state = DspState::new(&bank);
            let mut filtered = Vec::new();
            for frame in (0..rate as usize / 2).step_by(127) {
                let n = 127.min(rate as usize / 2 - frame);
                let input: Vec<f64> = (0..n)
                    .flat_map(|j| {
                        let x = 0.01
                            * (std::f64::consts::TAU * 1000.0 * (frame + j) as f64
                                / f64::from(rate)
                                + 0.371)
                                .sin();
                        (0..18).map(move |ch| if ch == 3 { 0.125 } else { x })
                    })
                    .collect();
                if precision == Precision::F32 {
                    let input: Vec<f32> = input.iter().map(|&x| x as f32).collect();
                    let mut out = vec![0.0; input.len()];
                    let mut simple = out.clone();
                    state.process_f32(&bank, &input, &mut out).unwrap();
                    scalar.process_f32(&input, &mut simple).unwrap();
                    for ((xs, ys), ss) in input
                        .chunks_exact(18)
                        .zip(out.chunks_exact(18))
                        .zip(simple.chunks_exact(18))
                    {
                        assert_eq!(ys[3].to_bits(), 0.0625f32.to_bits());
                        for (&x, &y) in xs.iter().zip(ss) {
                            assert_eq!(y.to_bits(), (x * 0.5).to_bits());
                        }
                        filtered.push(f64::from(ys[0]));
                    }
                } else {
                    let mut out = vec![0.0; input.len()];
                    let mut simple = out.clone();
                    state.process_f64(&bank, &input, &mut out).unwrap();
                    scalar.process_f64(&input, &mut simple).unwrap();
                    for ((xs, ys), ss) in input
                        .chunks_exact(18)
                        .zip(out.chunks_exact(18))
                        .zip(simple.chunks_exact(18))
                    {
                        assert_eq!(ys[3].to_bits(), 0.0625f64.to_bits());
                        for (&x, &y) in xs.iter().zip(ss) {
                            assert_eq!(y.to_bits(), (x * 0.5).to_bits());
                        }
                        filtered.push(ys[0]);
                    }
                }
            }
            let measured = fit(&filtered, rate, &[1000.0])[0].0;
            let expected = 0.01 * 0.5 * 10.0f64.powf(6.0 / 20.0);
            assert!((20.0 * (measured / expected).log10()).abs() < 0.001);
            let fade = FadeSwapPlan::new(&bank, &bank).unwrap();
            assert_eq!(fade.leg_frames().get(), (rate * 20).div_ceil(1000));
            assert!(bank.unity_gain_target().unwrap().state_compatible(&bank));
        }
    }
}

#[test]
fn p_rate7350_finite_capacity_phase_and_real_src_allocations() {
    assert_eq!(pcm::MIN_SAMPLE_RATE, 7350);
    assert_eq!(src::MIN_SAMPLE_RATE, 7350);
    for rate in [0, 1, 7349, 384001, u32::MAX] {
        assert!(!pcm::sample_rate_supported(rate));
        assert!(FramePhase::ZERO.advance(1, rate, 48000).is_err());
    }
    let full = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    for rate in [7350, 7351, 7999, 8000, 384000] {
        assert!(pcm::sample_rate_supported(rate));
        pcm::PoolPlan::new(full, rate, [pcm::Representation::F64; 8], 128).unwrap();
        for (source_rate, output_rate) in [(rate, 384000), (384000, rate), (rate, rate)] {
            let phase = FramePhase::new(13, 147).unwrap();
            let config = src::Config {
                source_rate,
                output_rate,
                channels: 18,
            };
            let a = src::admit::<f64>(config, phase).unwrap();
            assert!(a.taps <= 4096);
            assert!(a.scratch_bytes <= src::SCRATCH_LIMIT);
            assert!(a.filter_state_bytes <= src::FILTER_STATE_LIMIT);
            let constructed = src::Core::<f64>::new(config, phase).unwrap();
            assert_eq!(constructed.admission().taps, a.taps);
            let count = phase.advance(12345, source_rate, output_rate).unwrap();
            assert_eq!(
                count.frames,
                ((u128::from(12345u32) * u128::from(output_rate) * 147
                    + 13 * u128::from(source_rate))
                    / (147 * u128::from(source_rate))) as u64
            );
            println!(
                "P_RATE7350_BUDGET {source_rate}->{output_rate} ch18/F64 taps={} scratch={} state={}",
                a.taps, a.scratch_bytes, a.filter_state_bytes
            );
        }
    }
}

#[test]
fn p_rate7350_src_upsampling_passband_phase_and_independent_images() {
    let phase = FramePhase::new(13, 147).unwrap();
    for (source_rate, output_rate) in [(7350, 384000), (7351, 48000)] {
        let source = source_passband(source_rate);
        let frequencies = [
            1000.0,
            3000.0,
            f64::from(source_rate) - 1000.0,
            f64::from(source_rate) + 1000.0,
            f64::from(source_rate) - 3000.0,
            f64::from(source_rate) + 3000.0,
        ];
        for precision in [Precision::F32, Precision::F64] {
            let output = render(precision, source_rate, output_rate, phase, &source);
            let fitted = fit(&output, output_rate, &frequencies);
            let label = format!("{source_rate}->{output_rate}/{precision:?}/phase13:147");
            verify_passband(&fitted, output_rate, phase, &label);
            for (i, value) in fitted.iter().enumerate().skip(2) {
                let attenuation = -20.0 * (value.0 / 0.125).max(1e-300).log10();
                println!(
                    "P_REVIEW_IMAGE|{label}|frequency={}|attenuation_db={attenuation:.9}",
                    frequencies[i]
                );
                assert!(
                    attenuation >= 90.0,
                    "{label}: image attenuation {attenuation}dB"
                );
            }
            let bad = fit(
                &naive(&source, source_rate, output_rate, phase, output.len()),
                output_rate,
                &frequencies,
            );
            let bad_attenuation = bad
                .iter()
                .skip(2)
                .map(|value| -20.0 * (value.0 / 0.125).max(1e-300).log10())
                .fold(f64::INFINITY, f64::min);
            println!("P_REVIEW_NEGATIVE|{label}|unfiltered_hold_image_db={bad_attenuation:.9}");
            assert!(
                bad_attenuation < 40.0,
                "unfiltered hold must fail image oracle"
            );
        }
    }
}
#[test]
fn p_rate7350_src_downsampling_passband_phase_and_independent_aliases() {
    let phase = FramePhase::new(13, 147).unwrap();
    for (source_rate, output_rate) in [(384000, 7350), (48000, 7351)] {
        let source = source_passband(source_rate);
        let stop_frequency = f64::from(output_rate) + 1000.0;
        let stop: Vec<_> = (0..source.len())
            .map(|i| {
                0.25 * (std::f64::consts::TAU * stop_frequency * i as f64 / f64::from(source_rate)
                    + 0.239)
                    .sin()
            })
            .collect();
        for precision in [Precision::F32, Precision::F64] {
            let label = format!("{source_rate}->{output_rate}/{precision:?}/phase13:147");
            let output = render(precision, source_rate, output_rate, phase, &source);
            verify_passband(
                &fit(&output, output_rate, &[1000.0, 3000.0]),
                output_rate,
                phase,
                &label,
            );
            let filtered = render(precision, source_rate, output_rate, phase, &stop);
            let alias = fit(&filtered, output_rate, &[1000.0])[0].0;
            let attenuation = -20.0 * (alias / 0.25).max(1e-300).log10();
            println!(
                "P_REVIEW_ALIAS|{label}|input_frequency={stop_frequency}|alias_frequency=1000|attenuation_db={attenuation:.9}"
            );
            assert!(
                attenuation >= 90.0,
                "{label}: alias attenuation {attenuation}dB"
            );
            let bad = fit(
                &naive(&stop, source_rate, output_rate, phase, filtered.len()),
                output_rate,
                &[1000.0],
            )[0]
            .0;
            let bad_attenuation = -20.0 * (bad / 0.25).max(1e-300).log10();
            println!("P_REVIEW_NEGATIVE|{label}|unfiltered_sample_alias_db={bad_attenuation:.9}");
            assert!(
                bad_attenuation < 20.0,
                "unfiltered sample selection must fail alias oracle"
            );
        }
    }
}

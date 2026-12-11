//! Independent review follow-up: actual Pipeline signal quality, channel-local
//! native reference arithmetic, and completed-compiler cancellation precedence.
use super::*;
use eq::*;
use std::cell::Cell;

fn input_basis() -> InputBasis {
    InputBasis {
        source: 1,
        header_policy: 2,
        matrix: 3,
        src: 4,
    }
}
fn matrix(
    precision: Precision,
    layout: pcm::Layout,
    source_rate: u32,
    output_rate: u32,
) -> MatrixBasis {
    match precision {
        Precision::F32 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f32>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            source_rate,
            output_rate,
        )
        .unwrap(),
        Precision::F64 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
            source_rate,
            output_rate,
        )
        .unwrap(),
    }
}
fn request<'a>(
    bands: &'a [BandSpec],
    precision: Precision,
    rate: u32,
    layout: pcm::Layout,
) -> CompileRequest<'a> {
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: false,
        },
        gain: GainInput {
            requested_db: 0.0,
            peak: PeakInput::Unknown,
        },
        rate,
        precision,
        matrix: matrix(precision, layout, rate, rate),
        basis: input_basis(),
        horizon: 256,
    }
}

#[test]
fn p_review_filter_cancellation_precedes_numerical_and_cache_classification() {
    let layout = pcm::Conventional::Stereo.layout();
    let bad = [BandSpec {
        id: 1,
        frequency_hz: 4000.0f64.next_down(),
        gain_db: 6.0,
        q: 20.0,
    }];
    let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let calls = Cell::new(0);
    let outcome = compiler.prepare_filter(request(&bad, Precision::F32, 8000, layout), || {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 3
    });
    assert_eq!(calls.get(), 3);
    assert!(matches!(
        outcome,
        FilterPreparationOutcome::Failed(DspError::Canceled)
    ));
    assert!(matches!(
        compiler.prepare_filter(request(&bad, Precision::F32, 8000, layout), || false),
        FilterPreparationOutcome::FilterInfeasible(_)
    ));
    let mut held = Vec::new();
    for group in 0..3 {
        let bands: Vec<_> = (0..32)
            .map(|i| BandSpec {
                id: i + 1,
                frequency_hz: 500.0 + group as f64 * 4000.0 + i as f64 * 50.0,
                gain_db: 3.0,
                q: 1.0,
            })
            .collect();
        let FilterPreparationOutcome::Ready(bank) =
            compiler.prepare_filter(request(&bands, Precision::F64, 48000, layout), || false)
        else {
            panic!()
        };
        held.push(bank);
    }
    let fresh = [BandSpec {
        id: 1,
        frequency_hz: 15001.0,
        gain_db: 3.0,
        q: 1.0,
    }];
    let calls = Cell::new(0);
    let outcome = compiler.prepare_filter(request(&fresh, Precision::F64, 48000, layout), || {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 3
    });
    assert_eq!(calls.get(), 3);
    assert!(matches!(
        outcome,
        FilterPreparationOutcome::Failed(DspError::Canceled)
    ));
    assert!(matches!(
        compiler.prepare_filter(request(&fresh, Precision::F64, 48000, layout), || false),
        FilterPreparationOutcome::TransientBlocked(_)
    ));
    let stats = compiler.stats();
    assert!(matches!(
        compiler.prepare_filter(request(&fresh, Precision::F64, 48000, layout), || true),
        FilterPreparationOutcome::Failed(DspError::Canceled)
    ));
    assert_eq!(compiler.stats().builds, stats.builds);
    assert_eq!(compiler.stats().entries, stats.entries);
    let mut flat = request(&[], Precision::F64, 48000, layout);
    flat.profile.enabled = false;
    let calls = Cell::new(0);
    assert!(matches!(
        compiler.prepare_filter(flat, || {
            let n = calls.get() + 1;
            calls.set(n);
            n >= 2
        }),
        FilterPreparationOutcome::Failed(DspError::Canceled)
    ));
    assert_eq!(calls.get(), 2);
    let mut invalid = request(&fresh, Precision::F64, 48000, layout);
    invalid.rate = 0;
    let calls = Cell::new(0);
    assert!(matches!(
        compiler.prepare_filter(invalid, || {
            let n = calls.get() + 1;
            calls.set(n);
            n >= 2
        }),
        FilterPreparationOutcome::Failed(DspError::Tuple)
    ));
    assert_eq!(
        calls.get(),
        1,
        "generic first compiler failure stays Failed with its original cause"
    );
}

#[test]
fn p_review_eighteen_planes_lfe_gain_32_bands_split_native_rate_extremes() {
    let layout = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    for rate in [8000, 384000] {
        for precision in [Precision::F32, Precision::F64] {
            for power in [-1, 1] {
                let bands: Vec<_> = (0..32)
                    .map(|i| BandSpec {
                        id: i + 1,
                        frequency_hz: if rate == 8000 {
                            50.0 + i as f64 * 100.0
                        } else {
                            1000.0 + i as f64 * 400.0
                        },
                        gain_db: if i % 2 == 0 { 0.25 } else { -0.25 },
                        q: 0.7,
                    })
                    .collect();
                let mut r = request(&bands, precision, rate, layout);
                r.gain.requested_db = power as f64 * 20.0 * std::f64::consts::LOG10_2;
                let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
                    .unwrap()
                    .compile(r, || false)
                    .unwrap();
                assert_eq!(bank.section_count(), 32);
                let coefficients: Vec<_> =
                    bank.coefficient_view().map(|v| v.coefficients).collect();
                let mut state = DspState::new(&bank);
                macro_rules! compare {($ty:ty,$process:ident)=>{{
                    let gain=(2.0f64).powi(power)as $ty;
                    let input:Vec<$ty>=(0..769*18).map(|i|(if i/18>=500 {0.0}else {((i*37%997)as f64-498.0)*1e-8})as $ty).collect();
                    let mut actual=vec![0.0;input.len()];let mut offset=0;
                    for frames in [1,255,17,256,240] {let a=offset*18;let b=(offset+frames)*18;state.$process(&bank,&input[a..b],&mut actual[a..b]).unwrap();offset+=frames;}
                    assert_eq!(offset,769);
                    let rounded:Vec<[$ty;5]>=coefficients.iter().map(|c|[c.b0 as $ty,c.b1 as $ty,c.b2 as $ty,c.a1 as $ty,c.a2 as $ty]).collect();
                    let mut histories=vec![[[0.0 as $ty;4];32];18];
                    for frame in 0..769 {for ch in 0..18 {
                        let mut x=input[frame*18+ch]*gain;
                        if ch!=3 {for (section,c) in rounded.iter().enumerate() {
                            let h=&mut histories[ch][section];
                            let p0=c[0]*x;let p1=c[1]*h[0];let p2=c[2]*h[1];let p3=c[3]*h[2];let p4=c[4]*h[3];
                            let s0=p0+p1;let s1=s0+p2;let s2=s1-p3;let y=s2-p4;
                            h[1]=h[0];h[0]=x;h[3]=h[2];h[2]=y;x=y;
                        }}
                        assert_eq!(actual[frame*18+ch].to_bits(),x.to_bits(),"rate={rate} precision={precision:?} power={power} frame={frame} plane={ch}");
                    }}
                    assert!(input.chunks_exact(18).take(500).any(|row|row[3]!=0.0));
                    assert!(actual.chunks_exact(18).zip(input.chunks_exact(18)).take(500).any(|(actual,input)|actual[3]!=input[3]));
                }};}
                // LFE is compared explicitly above against input*gain. The
                // remaining planes use independent ordered DF1 histories.
                match precision {
                    Precision::F32 => compare!(f32, process_f32),
                    Precision::F64 => compare!(f64, process_f64),
                }
                println!(
                    "P_REVIEW_32BANDS|rate={rate}|precision={precision:?}|planes=18|lfe_content=true|gain_power={power}|frames=769|splits=1,255,17,256,240"
                );
            }
        }
    }
}

fn render(
    precision: Precision,
    source_rate: u32,
    output_rate: u32,
    phase: FramePhase,
    input: &[f64],
) -> Vec<f64> {
    let layout = pcm::Conventional::Mono.layout();
    let native = match precision {
        Precision::F32 => pcm::NativeSample::F32,
        Precision::F64 => pcm::NativeSample::F64,
    };
    let c = ConversionConfig {
        source: pcm::StreamSpec {
            rate: source_rate,
            layout,
            native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(input.len() as u64),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, source_rate as u64).unwrap(),
            revision: 1,
        },
        identity: pcm::Identity {
            spec_revision: 1,
            output_epoch: 1,
            segment: 1,
            ..Default::default()
        },
        output_rate,
        output_layout: layout,
        encoding: pcm::Encoding::Float64,
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: false,
        ordinary_eq: false,
        phase,
        slot_frames: 127,
        native_period_frames: 64,
    };
    let mut pipeline = Pipeline::new(Plan::for_processing(c).unwrap()).unwrap();
    let representation = pipeline.plan().representation();
    let mut pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
    let mut output = Vec::new();
    let narrow: Vec<f32> = input.iter().map(|v| *v as f32).collect();
    let drain = |pipeline: &mut Pipeline, pool: &mut BlockPool, output: &mut Vec<f64>| {
        while pipeline.pending_frames() > 0 {
            let token = pool.checkout(representation).unwrap();
            let meta = pipeline.publish(pool, &token).unwrap().unwrap();
            assert_eq!(meta.output_span.start, output.len() as u64);
            match pool
                .prepared(&token, c.identity)
                .unwrap()
                .samples()
                .unwrap()
            {
                pcm::PreparedView::F32(v) => {
                    let mut values = vec![0.0; meta.frames];
                    v.copy_interleaved(&mut values).unwrap();
                    output.extend(values.into_iter().map(f64::from));
                }
                pcm::PreparedView::F64(v) => {
                    let mut values = vec![0.0; meta.frames];
                    v.copy_interleaved(&mut values).unwrap();
                    output.extend(values);
                }
                _ => panic!(),
            }
            pool.recycle(&token).unwrap();
        }
    };
    for start in (0..input.len()).step_by(512) {
        let end = (start + 512).min(input.len());
        let samples = match precision {
            Precision::F32 => SuppliedSamples::F32(pcm::Samples::Interleaved(&narrow[start..end])),
            Precision::F64 => SuppliedSamples::F64(pcm::Samples::Interleaved(&input[start..end])),
        };
        pipeline
            .push(Input {
                samples,
                frames: end - start,
                source_start: start as u64,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
        drain(&mut pipeline, &mut pool, &mut output);
    }
    while pipeline.completion().unwrap().is_none() {
        pipeline
            .finish_after_verified_eof(c.identity, input.len() as u64)
            .unwrap();
        drain(&mut pipeline, &mut pool, &mut output);
    }
    assert_eq!(
        output.len() as u64,
        phase
            .advance(input.len() as u64, source_rate, output_rate)
            .unwrap()
            .frames
    );
    assert!(output.iter().all(|v| v.is_finite()));
    output
}

// Joint analytic-tone least squares uses no product coefficients/interpolator.
// Simultaneous columns prevent finite-window passband leakage masquerading as
// an image. Only middle-half steady samples are fitted, with full-grid ordinals.
fn fit(output: &[f64], rate: u32, frequencies: &[f64]) -> Vec<(f64, f64)> {
    let m = frequencies.len() * 2;
    let mut normal = vec![vec![0.0; m + 1]; m];
    for (j, &value) in output
        .iter()
        .enumerate()
        .take(output.len() * 3 / 4)
        .skip(output.len() / 4)
    {
        let x: Vec<_> = frequencies
            .iter()
            .flat_map(|f| {
                let theta = std::f64::consts::TAU * f * j as f64 / f64::from(rate);
                [theta.sin(), theta.cos()]
            })
            .collect();
        for i in 0..m {
            for k in i..m {
                normal[i][k] += x[i] * x[k];
            }
            normal[i][m] += x[i] * value;
        }
    }
    for i in 0..m {
        for k in 0..i {
            normal[i][k] = normal[k][i];
        }
    }
    for k in 0..m {
        let pivot = (k..m)
            .max_by(|a, b| normal[*a][k].abs().total_cmp(&normal[*b][k].abs()))
            .unwrap();
        normal.swap(k, pivot);
        let d = normal[k][k];
        assert!(d.abs() > 1e-12);
        for j in k..=m {
            normal[k][j] /= d;
        }
        let row = normal[k].clone();
        for (i, line) in normal.iter_mut().enumerate() {
            if i != k {
                let factor = line[k];
                for j in k..=m {
                    line[j] -= factor * row[j];
                }
            }
        }
    }
    (0..frequencies.len())
        .map(|i| {
            let a = normal[2 * i][m];
            let b = normal[2 * i + 1][m];
            (a.hypot(b), b.atan2(a))
        })
        .collect()
}
fn wrapped(value: f64) -> f64 {
    (value + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
}
fn source_passband(rate: u32) -> Vec<f64> {
    (0..rate as usize / 4 + 1)
        .map(|i| {
            let time = i as f64 / f64::from(rate);
            0.125 * (std::f64::consts::TAU * 1000.0 * time + 0.371).sin()
                + 0.125 * (std::f64::consts::TAU * 3000.0 * time - 0.529).sin()
        })
        .collect()
}
fn verify_passband(fitted: &[(f64, f64)], output_rate: u32, phase: FramePhase, label: &str) {
    let (qn, qd) = phase.parts();
    let q = qn as f64 / qd as f64;
    for (i, (f, input_phase)) in [(1000.0, 0.371), (3000.0, -0.529)].into_iter().enumerate() {
        let gain_db = 20.0 * (fitted[i].0 / 0.125).log10();
        let expected = input_phase - std::f64::consts::TAU * f * q / f64::from(output_rate);
        let error = wrapped(fitted[i].1 - expected).abs();
        println!(
            "P_REVIEW_PASSBAND|{label}|frequency={f}|gain_db={gain_db:.12}|phase_error_rad={error:.12e}"
        );
        assert!(gain_db.abs() <= 0.01, "{label}: passband gain {gain_db}dB");
        assert!(error <= 0.00005, "{label}: phase error {error}");
        assert!(
            (std::f64::consts::TAU * f * q / f64::from(output_rate)).abs() > 0.0005,
            "phase oracle must distinguish carried from zero phase"
        );
    }
}
fn naive(
    source: &[f64],
    source_rate: u32,
    output_rate: u32,
    phase: FramePhase,
    len: usize,
) -> Vec<f64> {
    let (n, d) = phase.parts();
    let q = n as f64 / d as f64;
    (0..len)
        .map(|j| {
            let i = (((j as f64 - q) * f64::from(source_rate) / f64::from(output_rate))
                .floor()
                .max(0.0) as usize)
                .min(source.len() - 1);
            source[i]
        })
        .collect()
}

#[test]
fn p_review_src_upsampling_passband_phase_and_independent_images() {
    let phase = FramePhase::new(13, 147).unwrap();
    for (source_rate, output_rate) in [(8000, 384000), (12345, 48000)] {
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
fn p_review_src_downsampling_passband_phase_and_independent_aliases() {
    let phase = FramePhase::new(13, 147).unwrap();
    for (source_rate, output_rate) in [(384000, 8000), (48000, 12345)] {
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

#[path = "rate_7350_tests.rs"]
mod rate_7350_tests;

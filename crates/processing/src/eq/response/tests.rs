use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};

fn band(id: u64, f: f64, g: f64, q: f64) -> BandSpec {
    BandSpec {
        id,
        frequency_hz: f,
        gain_db: g,
        q,
    }
}
fn profile(bands: &[BandSpec], enabled: bool) -> ProfileDspSpec<'_> {
    ProfileDspSpec {
        enabled,
        bands,
        suppress_boosts: false,
    }
}
fn playback(
    profile: ProfileDspSpec<'_>,
    rate: u32,
    precision: Precision,
) -> DspResult<CompiledDsp> {
    let layout = Conventional::Stereo.layout();
    let matrix = match precision {
        Precision::F32 => MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
        Precision::F64 => MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
    };
    DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap().compile(
        CompileRequest {
            profile,
            gain: GainInput {
                requested_db: 0.0,
                peak: PeakInput::Unknown,
            },
            rate,
            precision,
            matrix,
            basis: InputBasis {
                source: 1,
                header_policy: 2,
                matrix: 3,
                src: 4,
            },
            horizon: 256,
        },
        || false,
    )
}

#[test]
fn preview_exactly_matches_playback_views_and_response_identity() {
    let bands = [
        band(1, 1000.0, 6.0, 1.0),
        band(2, 20.0, -3.0, 1.0),
        band(3, 1000.0, -3.0, 1.0),
        band(4, 6000.0, 6.0, 1.0),
        band(5, 20000.0, 24.0, 20.0),
        band(6, 3000.0, 0.0, 20.0),
    ];
    for precision in [Precision::F32, Precision::F64] {
        for rate in [12000, 48000] {
            for enabled in [false, true] {
                let p = profile(&bands, enabled);
                let response = compile_response(p, rate, precision, || false).unwrap();
                let dsp = playback(p, rate, precision).unwrap();
                assert_eq!(response.coefficient_view().len(), bands.len());
                assert_eq!(response.response_identity(), dsp.response_identity());
                for (a, b) in response.coefficient_view().zip(dsp.coefficient_view()) {
                    assert_eq!(a.band, b.band);
                    assert_eq!(a.activity, b.activity);
                    assert_eq!(a.coefficients.bits(), b.coefficients.bits());
                }
                assert_eq!(
                    response
                        .coefficient_view()
                        .map(|v| v.band.id)
                        .collect::<Vec<_>>(),
                    [2, 1, 3, 6, 4, 5]
                );
            }
        }
    }
    println!("RESPONSE_BYTES={}", CompiledResponse::BYTES);
}

#[test]
fn disabled_identity_nyquist_and_saved_markers_remain_truthful() {
    let bands = [
        band(1, 4000.0, 6.0, 20.0),
        band(2, 20000.0, 24.0, 0.1),
        band(3, 20.0, -0.0, 20.0),
    ];
    let disabled =
        compile_response(profile(&bands, false), 8000, Precision::F32, || false).unwrap();
    assert!(
        disabled
            .coefficient_view()
            .all(|v| v.activity == BandActivity::Disabled
                && v.coefficients.bits() == Coefficients::IDENTITY.bits())
    );
    assert!(
        disabled
            .response_identity()
            .rounded_sections
            .iter()
            .all(Option::is_none)
    );
    let enabled = compile_response(profile(&bands, true), 8000, Precision::F32, || false).unwrap();
    let views = enabled.coefficient_view().collect::<Vec<_>>();
    assert_eq!(views[0].activity, BandActivity::Identity);
    assert_eq!(views[0].band.gain_db.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(views[1].activity, BandActivity::AtOrAboveNyquist);
    assert_eq!(views[2].activity, BandActivity::AtOrAboveNyquist);
    assert_eq!(views[2].band, bands[1]);
    let just = [band(1, 4000.0_f64.next_down(), 6.0, 20.0)];
    assert_eq!(
        compile_response(profile(&just, true), 8000, Precision::F32, || false).unwrap_err(),
        DspError::UnstableRoundedPoles
    );
    assert_eq!(
        playback(profile(&just, true), 8000, Precision::F32).unwrap_err(),
        DspError::UnstableRoundedPoles
    );
}

#[test]
fn native_rounding_identity_excludes_markers_suppression_and_other_owners() {
    let bands = [band(1, 1000.0, 6.0, 0.707)];
    let a = compile_response(profile(&bands, true), 48000, Precision::F32, || false).unwrap();
    let renamed = [BandSpec { id: 99, ..bands[0] }];
    let mut p = profile(&renamed, true);
    p.suppress_boosts = true;
    let b = compile_response(p, 48000, Precision::F32, || false).unwrap();
    assert_eq!(a.response_identity(), b.response_identity());
    assert_ne!(
        a.coefficient_view().next().unwrap().band.id,
        b.coefficient_view().next().unwrap().band.id
    );
    let wide = compile_response(profile(&bands, true), 48000, Precision::F64, || false).unwrap();
    assert_ne!(a.response_identity(), wide.response_identity());
    let c32 = a.coefficient_view().next().unwrap().coefficients;
    let c64 = wide.coefficient_view().next().unwrap().coefficients;
    assert_ne!(c32.bits(), c64.bits());
    assert!(c32.values().iter().all(|v| (*v as f32) as f64 == *v));
    assert_ne!(
        a.response_identity(),
        compile_response(profile(&bands, true), 96000, Precision::F32, || false)
            .unwrap()
            .response_identity()
    );
    assert_ne!(
        a.response_identity(),
        compile_response(profile(&bands, false), 48000, Precision::F32, || false)
            .unwrap()
            .response_identity()
    );
}

#[test]
fn validation_and_cancellation_have_fixed_bounded_work_and_no_partial_result() {
    let bands: Vec<_> = (0..32)
        .map(|i| band(i + 1, 20.0 + i as f64 * 500.0, 3.0, 1.0))
        .collect();
    for stop in 1..=35 {
        let mut calls = 0;
        let r = compile_response(profile(&bands, true), 48000, Precision::F32, || {
            calls += 1;
            calls == stop
        });
        assert_eq!(r.unwrap_err(), DspError::Canceled);
        assert_eq!(calls, stop);
    }
    let mut calls = 0;
    compile_response(profile(&bands, true), 48000, Precision::F32, || {
        calls += 1;
        false
    })
    .unwrap();
    assert_eq!(calls, 35);
    for stop in 1..=3 {
        let mut calls = 0;
        assert_eq!(
            compile_response(profile(&[], false), 48000, Precision::F32, || {
                calls += 1;
                calls == stop
            })
            .unwrap_err(),
            DspError::Canceled
        );
    }
    assert_eq!(
        compile_response(profile(&[], true), 0, Precision::F32, || false).unwrap_err(),
        DspError::Tuple
    );
    assert_eq!(
        compile_response(
            profile(&[bands[0]; 33], true),
            48000,
            Precision::F32,
            || false
        )
        .unwrap_err(),
        DspError::BandCount
    );
    assert_eq!(
        compile_response(
            profile(&[bands[0]; 2], false),
            48000,
            Precision::F32,
            || false
        )
        .unwrap_err(),
        DspError::BandId
    );
    for bad in [
        band(0, 1000.0, 1.0, 1.0),
        band(1, f64::NAN, 1.0, 1.0),
        band(1, 1000.0, f64::INFINITY, 1.0),
        band(1, 1000.0, 1.0, 0.09),
        band(1, 20001.0, 1.0, 1.0),
    ] {
        assert!(compile_response(profile(&[bad], false), 48000, Precision::F32, || false).is_err());
    }
}

#[test]
fn shared_rounded_pole_gate_preserves_certificate_radius_and_rejects_invalid() {
    for c in [
        Coefficients::IDENTITY,
        Coefficients {
            b0: 0.5,
            a1: -1.0,
            a2: 0.25,
            ..Coefficients::IDENTITY
        },
        Coefficients::design(band(1, 20.0, 24.0, 20.0), 384000, Precision::F32).unwrap(),
    ] {
        let radius = certificate::rounded_pole_radius(c).unwrap();
        let cert = certificate::build(c, Precision::F32, 256, &mut || false).unwrap();
        assert_eq!(radius.to_bits(), cert.pole_radius_upper().to_bits());
    }
    assert_eq!(
        certificate::rounded_pole_radius(Coefficients {
            b0: f64::NAN,
            ..Coefficients::IDENTITY
        })
        .unwrap_err(),
        DspError::Coefficient
    );
    assert_eq!(
        certificate::rounded_pole_radius(Coefficients {
            a1: -2.0,
            a2: 1.0,
            ..Coefficients::IDENTITY
        })
        .unwrap_err(),
        DspError::UnstableRoundedPoles
    );
}

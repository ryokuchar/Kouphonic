//! Focused parameter/cache and exact state-key regressions.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};

fn request(bands: &[BandSpec]) -> CompileRequest<'_> {
    let layout = Conventional::Stereo.layout();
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
        rate: 48000,
        precision: Precision::F64,
        matrix: MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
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
fn band(id: u64) -> BandSpec {
    BandSpec {
        id,
        frequency_hz: 1000.0 + id as f64,
        gain_db: -3.0,
        q: 1.0,
    }
}

#[test]
fn invalid_peak_never_designs_or_evicts_a_certificate() {
    let mut compiler = DspCompiler::with_retained_banks(
        DspCompiler::cache_bytes_for_retained_banks(1).unwrap(),
        1,
    )
    .unwrap();
    // Fill and pin every slot, so a late peak check would instead report Busy.
    let original: Vec<_> = (1..=32).map(band).collect();
    let admitted = compiler.compile(request(&original), || false).unwrap();
    let before = compiler.stats();
    let candidate = [band(100)];
    for peak in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        0.0,
        -1.0,
        100.0001,
    ] {
        let mut req = request(&candidate);
        req.gain.peak = PeakInput::Matching(peak);
        assert!(matches!(
            compiler.compile(req, || false),
            Err(DspError::Parameter)
        ));
        assert!(matches!(
            compiler.prepare_filter(req, || false),
            FilterPreparationOutcome::Failed(DspError::Parameter)
        ));
    }
    let after = compiler.stats();
    assert_eq!(
        (
            before.entries,
            before.builds,
            before.coefficient_designs,
            before.hits
        ),
        (
            after.entries,
            after.builds,
            after.coefficient_designs,
            after.hits
        )
    );
    for (cached, retained) in compiler
        .cache
        .iter()
        .zip(admitted.sections.iter().flatten())
    {
        assert!(Arc::ptr_eq(cached, retained));
    }
}

#[test]
fn direct_compile_observes_cancellation_for_empty_and_finished_profiles() {
    let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    assert!(matches!(
        compiler.compile(request(&[]), || true),
        Err(DspError::Canceled)
    ));
    let mut calls = 0;
    let result = compiler.compile(request(&[]), || {
        calls += 1;
        calls == 2
    });
    assert!(matches!(result, Err(DspError::Canceled)));
    let bands = [band(1)];
    compiler.compile(request(&bands), || false).unwrap();
    let mut calls = 0;
    let result = compiler.compile(request(&bands), || {
        calls += 1;
        calls == 3 // Entry, cached section, final publication.
    });
    assert!(matches!(result, Err(DspError::Canceled)));
    assert_eq!(compiler.stats().builds, 1);
}

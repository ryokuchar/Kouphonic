//! GPL-3.0-only. Gate B child of crates/processing/src/eq/tests.rs; synthetic scope.
use super::*;

#[test]
fn gate_b_f32_exact_src_gain_headroom_and_32_point_composition() {
    for source_rate in [96000, 44100] {
        let cuts: Vec<_> = (0..32)
            .map(|i| band(i + 1, 1000. + 20. * i as f64, -0.25, 0.707))
            .collect();
        let mixed: Vec<_> = (0..32)
            .map(|i| {
                band(
                    i + 1,
                    1000. + 20. * i as f64,
                    if i < 8 { 0.5 } else { -0.25 },
                    0.707,
                )
            })
            .collect();
        for (bands, eq_db) in [(&cuts, 0.), (&mixed, 4.)] {
            for (requested, peak, pdb) in [
                (6., PeakInput::Matching(1.), 0.),
                (-4., PeakInput::Matching(0.5), 20. * 0.5_f64.log10()),
                (0., PeakInput::Unknown, 0.),
            ] {
                for suppression in [false, true] {
                    let mut r = request(bands, Precision::F32, 48000);
                    let layout = Conventional::Stereo.layout();
                    r.matrix = MatrixBasis::from_matrix(
                        &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
                        source_rate,
                        48000,
                    )
                    .unwrap();
                    r.horizon = 2400;
                    r.profile.suppress_boosts = suppression;
                    r.gain = GainInput {
                        requested_db: requested,
                        peak,
                    };
                    let d = compiler().compile(r, || false).unwrap();
                    let g = d.gain();
                    assert_eq!(g.eq_db, eq_db);
                    assert_eq!(g.matrix_db, 0.);
                    assert_eq!(g.src_db, 6.);
                    assert_eq!(g.headroom_db, eq_db + 6.);
                    assert_eq!(g.peak_db, pdb);
                    let reduction = if suppression {
                        (requested + pdb + eq_db + 6.).max(0.)
                    } else {
                        0.
                    };
                    assert_eq!(g.reduction_db, reduction);
                    assert_eq!(g.effective_db, requested - reduction);
                    // Compiler behavior only. This does not admit a 32-bank's
                    // startup cost, establish post-SRC placement, or measure RAM.
                }
            }
        }
    }
}

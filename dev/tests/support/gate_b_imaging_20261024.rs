//! GPL-3.0-only. Predeclared exact160/147 image screen; synthetic Pipeline only.
use super::*;
// Simultaneous four-column least squares prevents finite-window fundamental
// leakage from being counted as its23152.5Hz image. No product coefficients.
fn pair_fit(y: &[f64], a: usize, b: usize) -> (f64, f64) {
    let mut matrix = [[0.; 5]; 4];
    for j in a..b {
        let f = std::f64::consts::TAU * 20947.5 * j as f64 / 48000.;
        let g = std::f64::consts::TAU * 23152.5 * j as f64 / 48000.;
        let x = [f.sin(), f.cos(), g.sin(), g.cos()];
        for i in 0..4 {
            for k in 0..4 {
                matrix[i][k] += x[i] * x[k];
            }
            matrix[i][4] += x[i] * y[j * 2];
        }
    }
    for k in 0..4 {
        let pivot = (k..4)
            .max_by(|a, b| matrix[*a][k].abs().total_cmp(&matrix[*b][k].abs()))
            .unwrap();
        matrix.swap(k, pivot);
        let d = matrix[k][k];
        assert!(d.abs() > 1e-20);
        for q in k..5 {
            matrix[k][q] /= d;
        }
        let pivot_row = matrix[k];
        for i in 0..4 {
            if i != k {
                let f = matrix[i][k];
                for q in k..5 {
                    matrix[i][q] -= f * pivot_row[q];
                }
            }
        }
    }
    (
        matrix[0][4].hypot(matrix[1][4]),
        matrix[2][4].hypot(matrix[3][4]),
    )
}
#[test]
fn exact44100_f32_and_integer16_image_rejection_predeclared90db() {
    let n = 32769;
    let pure: Vec<f64> = (0..n)
        .flat_map(|i| {
            let x = (std::f64::consts::TAU * 20947.5 * i as f64 / 44100. + 0.371).sin();
            [x, x]
        })
        .collect();
    let raw: Vec<i32> = pure
        .iter()
        .map(|x| ((x * 32767.).round() as i32) << 16)
        .collect();
    let quantized: Vec<f64> = raw.iter().map(|x| f64::from(*x) / 2147483648.).collect();
    let mut c = config(pcm::NativeSample::F32, 44100, 48000);
    c.encoding = pcm::Encoding::Float32;
    let (ideal, _, _) = collect(c, &pure, &[512], None);
    let (reference, _, _) = collect(c, &quantized, &[512], None);
    let (integer, _, _) = run(config(integer(16), 44100, 48000), &raw, &[512], None);
    assert_eq!(
        integer, reference,
        "integer normalization and complete SRC extent must be exact"
    );
    assert_eq!(ideal.len() / 2, n * 160 / 147);
    for (label, y) in [("pure-f32", ideal), ("native-integer16", integer)] {
        let total = y.len() / 2;
        let (fundamental, image) = pair_fit(&y, total / 4, total * 3 / 4);
        assert!(fundamental.is_finite() && fundamental > 0.1 && image.is_finite());
        let attenuation = -20. * (image / fundamental).max(1e-300).log10();
        println!(
            "GATE_B_IMAGE|{label}|fundamental={fundamental:.12e}|image={image:.12e}|attenuation_db={attenuation:.9}"
        );
        assert!(
            attenuation >= 90.,
            "predeclared44.1k image screen failed: {label} {attenuation}dB"
        );
    }
}

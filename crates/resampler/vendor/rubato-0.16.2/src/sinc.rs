use crate::windows::{make_window, WindowFunction};
use crate::Sample;

/// Helper function: sinc(x) = sin(pi*x)/(pi*x).
pub fn sinc<T>(value: T) -> T
where
    T: Sample,
{
    if value == T::zero() {
        T::one()
    } else {
        (value * T::PI).sin() / (value * T::PI)
    }
}

/// Helper function. Make a set of windowed sincs.
pub fn make_sincs<T>(
    npoints: usize,
    factor: usize,
    f_cutoff: f64,
    windowfunc: WindowFunction,
) -> Vec<Vec<T>>
where
    T: Sample,
{
    // Local precision repair: setup f64 coefficients and compensated per-phase
    // normalization, then one conversion to T. No f32 control intermediate.
    let totpoints = npoints * factor;
    let window = make_window::<f64>(totpoints, windowfunc);
    let mut y = Vec::with_capacity(totpoints);
    for (x, w) in window.iter().enumerate() {
        y.push(*w * sinc((x as f64 - (totpoints / 2) as f64) * f_cutoff / factor as f64));
    }
    let mut sincs = vec![vec![T::zero(); npoints]; factor];
    for n in 0..factor {
        let (mut sum, mut correction) = (0.0_f64, 0.0_f64);
        for p in 0..npoints {
            let v = y[factor * p + n] - correction;
            let next = sum + v;
            correction = (next - sum) - v;
            sum = next;
        }
        for p in 0..npoints {
            sincs[factor - n - 1][p] = T::coerce(y[factor * p + n] / sum);
        }
    }
    sincs
}

#[cfg(test)]
mod tests {
    use crate::sinc::make_sincs;
    use crate::WindowFunction;
    use test_log::test;

    #[test]
    fn sincs() {
        let sincs = make_sincs::<f64>(32, 8, 0.9, WindowFunction::Blackman);
        assert!((sincs[7][16] - 1.0).abs() < 0.2);
        let sum: f64 = sincs.iter().map(|v| v.iter().sum::<f64>()).sum();
        assert!((sum - 8.0).abs() < 0.00001);
    }
}

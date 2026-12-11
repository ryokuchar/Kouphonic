//! Two independent native lanes, currently selected only for f64 adjacent EQ
//! channels. No new retained state/scratch, reassociation, FMA or relaxed checks.
use super::*;

#[derive(Clone, Copy)]
struct Pair<T: Sample> {
    x1: [T; 2],
    x2: [T; 2],
    y1: [T; 2],
    y2: [T; 2],
}
impl<T: ScaleSample + Sub<Output = T>> Pair<T> {
    fn from(h: [History<T>; 2]) -> Self {
        Self {
            x1: [h[0].x1, h[1].x1],
            x2: [h[0].x2, h[1].x2],
            y1: [h[0].y1, h[1].y1],
            y2: [h[0].y2, h[1].y2],
        }
    }
    fn histories(self) -> [History<T>; 2] {
        std::array::from_fn(|i| History {
            x1: self.x1[i],
            x2: self.x2[i],
            y1: self.y1[i],
            y2: self.y2[i],
        })
    }
    #[inline(always)]
    fn run(&mut self, c: [T; 5], x: [T; 2]) -> DspResult<[T; 2]> {
        let p0 = x.map(|v| c[0] * v);
        let p1 = self.x1.map(|v| c[1] * v);
        let p2 = self.x2.map(|v| c[2] * v);
        let p3 = self.y1.map(|v| c[3] * v);
        let p4 = self.y2.map(|v| c[4] * v);
        let s0 = [p0[0] + p1[0], p0[1] + p1[1]];
        let s1 = [s0[0] + p2[0], s0[1] + p2[1]];
        let s2 = [s1[0] - p3[0], s1[1] - p3[1]];
        let y = [s2[0] - p4[0], s2[1] - p4[1]];
        // A finite absolute bound plus ordered <= also rejects NaN and Inf.
        // Bitwise boolean conjunction checks both lanes of every intermediate;
        // the compiler may pack independent native lanes without reassociation.
        let safe = [p0, p1, p2, p3, p4, s0, s1, s2, y]
            .into_iter()
            .fold(true, |ok, p| {
                ok & (p[0].to_f64().abs() <= FILTER_LIMIT) & (p[1].to_f64().abs() <= FILTER_LIMIT)
            });
        if !safe {
            let mut h = self.histories();
            let a = h[0].run_native(c, x[0])?;
            let b = h[1].run_native(c, x[1])?;
            *self = Self::from(h);
            return Ok([a, b]);
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        Ok(y)
    }
}

pub(super) fn filter<T: ScaleSample + Sub<Output = T>>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    output: &mut [T],
    section: usize,
    ch: usize,
    c: [T; 5],
    placed: PlacedScale,
) -> DspResult<()> {
    let mut h = Pair::from([
        states[section * MAX_CHANNELS + ch],
        states[section * MAX_CHANNELS + ch + 1],
    ]);
    for row in output.chunks_exact_mut(d.matrix.channels) {
        let mut x = [row[ch], row[ch + 1]];
        if section > 0 && placed != PlacedScale::UNITY {
            x[0] = scale(x[0], placed)?;
            x[1] = scale(x[1], placed)?;
        }
        let y = h.run(c, x)?;
        row[ch] = y[0];
        row[ch + 1] = y[1];
    }
    let h = h.histories();
    states[section * MAX_CHANNELS + ch] = h[0];
    states[section * MAX_CHANNELS + ch + 1] = h[1];
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(c: [f64; 5], x: f64, h: History<f64>, lane: usize) {
        let mut histories = [History::default(); 2];
        histories[lane] = h;
        let mut input = [0.0; 2];
        input[lane] = x;
        let mut expected = histories;
        let result = expected[0]
            .run_native(c, input[0])
            .and_then(|a| expected[1].run_native(c, input[1]).map(|b| [a, b]));
        let mut pair = Pair::from(histories);
        let actual = pair.run(c, input);
        match (result, actual) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a.map(f64::to_bits), b.map(f64::to_bits));
                for (a, b) in expected.into_iter().zip(pair.histories()) {
                    assert_eq!(
                        a.values().unwrap().map(f64::to_bits),
                        b.values().unwrap().map(f64::to_bits)
                    );
                }
            }
            (Err(a), Err(b)) => assert_eq!(a, b),
            other => panic!("paired/scalar result mismatch: {other:?}"),
        }
    }

    #[test]
    fn all_nine_intermediate_gates_and_nonfinite_match_scalar() {
        // Each product, then each left-associated partial sum, exceeds the
        // existing limit in isolation. Later cancellation cannot excuse it.
        for lane in 0..2 {
            for product in 0..5 {
                for bad in [
                    FILTER_LIMIT * 1.25,
                    -FILTER_LIMIT * 1.25,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NAN,
                ] {
                    let mut c = [0.0; 5];
                    c[product] = 1.0;
                    let mut values = [0.0; 5];
                    values[product] = bad;
                    check(
                        c,
                        values[0],
                        History {
                            x1: values[1],
                            x2: values[2],
                            y1: values[3],
                            y2: values[4],
                        },
                        lane,
                    );
                }
            }
            let l = FILTER_LIMIT;
            for values in [
                [0.75 * l, 0.75 * l, -0.75 * l, 0.0, 0.0],
                [0.5 * l, 0.25 * l, 0.5 * l, 0.5 * l, 0.0],
                [0.75 * l, 0.0, 0.0, -0.5 * l, 0.5 * l],
                [0.75 * l, 0.0, 0.0, 0.0, -0.5 * l],
                [l, 0.0, 0.0, 0.0, 0.0],
                [-0.0, f64::from_bits(1), -f64::from_bits(1), -0.0, 0.0],
            ] {
                check(
                    [1.0; 5],
                    values[0],
                    History {
                        x1: values[1],
                        x2: values[2],
                        y1: values[3],
                        y2: values[4],
                    },
                    lane,
                );
            }
        }
    }
}

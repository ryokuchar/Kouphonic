//! Outward positive arithmetic and exponent-separated products. No audio converts here.
use super::{DspError, DspResult};

// The exactly representable normal powers need no exponentiation. Preserve the
// previous implementation for all nonnormal cases, including its edge behavior.
fn power_of_two(exponent: i32) -> f64 {
    if (-1022..=1023).contains(&exponent) {
        f64::from_bits(((exponent + 1023) as u64) << 52)
    } else {
        2_f64.powi(exponent)
    }
}

pub(super) fn add(a: f64, b: f64) -> f64 {
    if a == 0.0 {
        return b;
    }
    if b == 0.0 {
        return a;
    }
    (a + b).next_up()
}

#[cfg(test)]
mod normalization_tests {
    use super::*;
    fn reference(v: f64) -> DspResult<Bound> {
        if !v.is_finite() || v < 0.0 {
            return Err(DspError::NonFiniteInput);
        }
        if v == 0.0 {
            return Ok(Bound::default());
        }
        let mut e = ((v.to_bits() >> 52) & 2047) as i32 - 1023;
        let mut m = v;
        if e == -1023 {
            m *= 2_f64.powi(1022);
            e = ((m.to_bits() >> 52) & 2047) as i32 - 1023 - 1022;
        }
        m = if e < -1022 {
            (v * 2_f64.powi(1022)) * 2_f64.powi(-e - 1022)
        } else {
            v * 2_f64.powi(-e)
        };
        Ok(Bound { m, e })
    }
    #[test]
    fn normal_bit_normalization_is_exactly_legacy_bound_representation() {
        for exponent in -1076..=1025 {
            assert_eq!(
                power_of_two(exponent).to_bits(),
                2_f64.powi(exponent).to_bits()
            );
        }
        let mut seed = 0x7fc31d55ac2d9019_u64;
        for _ in 0..16384 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let v = f64::from_bits(seed);
            match (Bound::new(v), reference(v)) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a.m.to_bits(), b.m.to_bits());
                    assert_eq!(a.e, b.e);
                }
                (Err(a), Err(b)) => assert_eq!(a, b),
                _ => panic!("normalization disposition"),
            }
        }
        for v in [
            0.0,
            -0.0,
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            f64::MAX,
            1e6,
            1e-100,
        ] {
            let a = Bound::new(v).unwrap();
            let b = reference(v).unwrap();
            assert_eq!((a.m.to_bits(), a.e), (b.m.to_bits(), b.e));
        }
    }
}
pub(super) fn mul(a: f64, b: f64) -> f64 {
    if a == 0.0 || b == 0.0 {
        return 0.0;
    }
    (a * b).next_up()
}
pub(super) fn div(a: f64, b: f64) -> f64 {
    if a == 0.0 {
        return 0.0;
    }
    (a / b).next_up()
}

/// Signed outward intervals for coefficient/state arithmetic. Endpoints enclose
/// exact real operations on the stored binary values, including subnormal error.
#[derive(Clone, Copy, Debug)]
pub(super) struct Interval {
    pub lo: f64,
    pub hi: f64,
}
impl Interval {
    pub fn point(v: f64) -> Self {
        Self { lo: v, hi: v }
    }
    pub fn around(v: f64, error: f64) -> Self {
        if error == 0.0 {
            Self::point(v)
        } else {
            Self {
                lo: (v - error).next_down(),
                hi: (v + error).next_up(),
            }
        }
    }
    pub fn neg(self) -> Self {
        Self {
            lo: -self.hi,
            hi: -self.lo,
        }
    }
    pub fn plus(self, rhs: Self) -> Self {
        if self.lo == 0.0 && self.hi == 0.0 {
            return rhs;
        }
        if rhs.lo == 0.0 && rhs.hi == 0.0 {
            return self;
        }
        Self {
            lo: (self.lo + rhs.lo).next_down(),
            hi: (self.hi + rhs.hi).next_up(),
        }
    }
    pub fn minus(self, rhs: Self) -> Self {
        self.plus(rhs.neg())
    }
    pub fn times(self, rhs: Self) -> Self {
        if (self.lo == 0.0 && self.hi == 0.0) || (rhs.lo == 0.0 && rhs.hi == 0.0) {
            return Self::point(0.0);
        }
        let p = [
            self.lo * rhs.lo,
            self.lo * rhs.hi,
            self.hi * rhs.lo,
            self.hi * rhs.hi,
        ];
        Self {
            lo: p.into_iter().fold(f64::INFINITY, f64::min).next_down(),
            hi: p.into_iter().fold(f64::NEG_INFINITY, f64::max).next_up(),
        }
    }
    pub fn times_point(self, v: f64) -> Self {
        self.times(Self::point(v))
    }
    pub fn sqrt(self) -> Self {
        Self {
            lo: self.lo.max(0.0).sqrt().next_down().max(0.0),
            hi: self.hi.max(0.0).sqrt().next_up(),
        }
    }
    pub fn abs_upper(self) -> f64 {
        self.lo.abs().max(self.hi.abs())
    }
}

/// Nonnegative upper bound, with a separate exponent to avoid intermediate overflow.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Bound {
    m: f64,
    e: i32,
}
impl Bound {
    pub fn is_zero(self) -> bool {
        self.m == 0.0
    }
    pub fn new(v: f64) -> DspResult<Self> {
        if !v.is_finite() || v < 0.0 {
            return Err(DspError::NonFiniteInput);
        }
        if v == 0.0 {
            return Ok(Self::default());
        }
        let bits = v.to_bits();
        let field = (bits >> 52) & 2047;
        if field != 0 {
            // Exact normal normalization by exponent-field substitution. This
            // removes repeated powi work, not any outward arithmetic allowance.
            return Ok(Self {
                m: f64::from_bits((1023_u64 << 52) | (bits & ((1_u64 << 52) - 1))),
                e: field as i32 - 1023,
            });
        }
        let mut e = ((v.to_bits() >> 52) & 2047) as i32 - 1023;
        let mut m = v;
        if e == -1023 {
            m *= power_of_two(1022);
            e = ((m.to_bits() >> 52) & 2047) as i32 - 1023 - 1022;
        }
        // Scaling by powers of two is exact here, including subnormal inputs.
        m = if e < -1022 {
            (v * power_of_two(1022)) * power_of_two(-e - 1022)
        } else {
            v * power_of_two(-e)
        };
        Ok(Self { m, e })
    }
    pub fn times(self, v: f64) -> DspResult<Self> {
        self.product(Self::new(v)?)
    }
    pub fn product(self, rhs: Self) -> DspResult<Self> {
        if self.m == 0.0 || rhs.m == 0.0 {
            return Ok(Self::default());
        }
        let m = mul(self.m, rhs.m);
        let e = self.e.checked_add(rhs.e).ok_or(DspError::BoundOverflow)?;
        Ok(if m >= 2.0 {
            Self {
                m: m * 0.5,
                e: e + 1,
            }
        } else {
            Self { m, e }
        })
    }
    pub fn plus(self, rhs: Self) -> DspResult<Self> {
        if self.m == 0.0 {
            return Ok(rhs);
        }
        if rhs.m == 0.0 {
            return Ok(self);
        }
        let (a, b) = if self.e >= rhs.e {
            (self, rhs)
        } else {
            (rhs, self)
        };
        let shifted = if a.e - b.e > 1074 {
            f64::from_bits(1)
        } else {
            mul(b.m, power_of_two(b.e - a.e))
        };
        let m = add(a.m, shifted);
        Ok(if m >= 2.0 {
            Self {
                m: m * 0.5,
                e: a.e + 1,
            }
        } else {
            Self { m, e: a.e }
        })
    }
    pub fn shift(self, e: i32) -> DspResult<Self> {
        Ok(Self {
            m: self.m,
            e: self.e.checked_add(e).ok_or(DspError::BoundOverflow)?,
        })
    }
    pub fn value(self, limit: f64, error: DspError) -> DspResult<f64> {
        if self.m == 0.0 {
            return Ok(0.0);
        }
        let l = Self::new(limit)?;
        if self.e > l.e || (self.e == l.e && self.m > l.m) {
            return Err(error);
        }
        let v = if self.e < -1022 {
            mul(self.m, power_of_two(self.e + 1022)) * power_of_two(-1022)
        } else {
            mul(self.m, power_of_two(self.e))
        };
        let upper = v.next_up();
        if upper.is_finite() {
            Ok(upper)
        } else {
            Err(error)
        }
    }
}

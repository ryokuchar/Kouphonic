//! Correctly rounded multiplication by a binary mantle/exponent, at the original
//! sample width. Integer significands avoid overflow/underflow between factors;
//! no sample is widened, normalized into another PCM buffer, or rounded twice.
use super::{DspError, DspResult, PlacedScale, Sample};
const _: () = assert!(
    super::FILTER_LIMIT.is_finite()
        && super::FILTER_LIMIT > 0.0
        && (super::FILTER_LIMIT as f32) as f64 == super::FILTER_LIMIT
);

pub(super) trait ScaleSample: Sample {
    fn scale_exact(self, scale: PlacedScale) -> DspResult<Self>;
    fn within_filter_limit(self) -> bool;
}

// When the complete positive factor m*2^e is normal, changing its exponent
// field is exact: no factor rounding precedes the single native multiply.
// All nonnormal/invalid factors keep the original integer-significand path.
fn normal_factor(mantle: u64, power: i32, fraction: u32, mask: u64) -> Option<u64> {
    let field = (mantle >> fraction) & mask;
    if field == 0
        || field == mask
        || mantle >> (fraction + if fraction == 23 { 8 } else { 11 }) != 0
    {
        return None;
    }
    let shifted = (field as i32).checked_add(power)?;
    if shifted <= 0 || shifted >= mask as i32 {
        return None;
    }
    Some(((shifted as u64) << fraction) | (mantle & ((1_u64 << fraction) - 1)))
}

// Metadata-only authentication of the exact sample-scaling dispatch. No factor
// materialization/logarithm and no sample evaluation is used by cost admission.
pub(super) fn uses_native_factor(scale: PlacedScale, precision: super::Precision) -> bool {
    if scale == PlacedScale::UNITY {
        return true;
    }
    if !scale.mantissa.is_finite() || scale.mantissa <= 0.0 {
        return false;
    }
    match precision {
        super::Precision::F32 => {
            let m = scale.mantissa as f32;
            (m as f64) == scale.mantissa
                && normal_factor(m.to_bits() as u64, scale.exponent, 23, 255).is_some()
        }
        super::Precision::F64 => {
            normal_factor(scale.mantissa.to_bits(), scale.exponent, 52, 2047).is_some()
        }
    }
}

fn rounded_bits(
    raw: u64,
    mantle: u64,
    power: i32,
    fraction: u32,
    bias: i32,
    exponent_mask: u64,
) -> DspResult<u64> {
    let sign = raw & (1_u64 << (fraction + if fraction == 23 { 8 } else { 11 }));
    let mask = (1_u64 << fraction) - 1;
    let exponent = (raw >> fraction) & exponent_mask;
    if exponent == exponent_mask {
        return Err(DspError::NonFiniteInput);
    }
    let significand = if exponent == 0 {
        raw & mask
    } else {
        (raw & mask) | (1_u64 << fraction)
    };
    if significand == 0 {
        return Ok(raw);
    }
    let me = (mantle >> fraction) & exponent_mask;
    if me == 0
        || me == exponent_mask
        || mantle >> (fraction + if fraction == 23 { 8 } else { 11 }) != 0
    {
        return Err(DspError::ScalarOverflow);
    }
    let ms = (mantle & mask) | (1_u64 << fraction);
    let product = u128::from(significand) * u128::from(ms);
    let input_exponent = if exponent == 0 {
        1 - bias - fraction as i32
    } else {
        exponent as i32 - bias - fraction as i32
    };
    let exact_exponent = input_exponent
        .checked_add(me as i32 - bias - fraction as i32)
        .and_then(|e| e.checked_add(power))
        .ok_or(DspError::ScalarOverflow)?;
    let length = 128 - product.leading_zeros();
    let top = exact_exponent
        .checked_add(length as i32 - 1)
        .ok_or(DspError::ScalarOverflow)?;
    let minimum_quantum = 1 - bias - fraction as i32;
    let mut quantum = (top - fraction as i32).max(minimum_quantum);
    let shift = quantum - exact_exponent;
    let mut rounded = if shift > 0 {
        if shift >= 128 {
            0
        } else {
            let quotient = product >> shift;
            let remainder = product & ((1_u128 << shift) - 1);
            let half = 1_u128 << (shift - 1);
            quotient + u128::from(remainder > half || (remainder == half && quotient & 1 != 0))
        }
    } else {
        product
            .checked_shl((-shift) as u32)
            .ok_or(DspError::ScalarOverflow)?
    };
    if rounded == 0 {
        // Native nearest/even includes signed zero; retain every representable
        // subnormal. This is final product rounding, not factor flushing.
        return Ok(sign);
    }
    if rounded >= 1_u128 << (fraction + 1) {
        rounded >>= 1;
        quantum += 1;
    }
    let hidden = 1_u128 << fraction;
    if rounded < hidden {
        return Ok(sign | rounded as u64);
    }
    let output_exponent = quantum + fraction as i32 + bias;
    if output_exponent >= exponent_mask as i32 {
        return Err(DspError::ScalarOverflow);
    }
    if output_exponent <= 0 {
        return Err(DspError::ScalarOverflow);
    }
    Ok(sign | ((output_exponent as u64) << fraction) | (rounded - hidden) as u64)
}
impl ScaleSample for f32 {
    #[inline]
    fn within_filter_limit(self) -> bool {
        // Positive finite IEEE encodings are ordered. NaN/Inf exceed this finite
        // exactly representable bound too; negative zero remains safe.
        self.to_bits() & 0x7fff_ffff <= (super::FILTER_LIMIT as f32).to_bits()
    }
    fn scale_exact(self, scale: PlacedScale) -> DspResult<Self> {
        if scale == PlacedScale::UNITY {
            return Ok(self);
        }
        if let Some(bits) = normal_factor(
            (scale.mantissa as f32).to_bits() as u64,
            scale.exponent,
            23,
            255,
        ) {
            if !self.is_finite() {
                return Err(DspError::NonFiniteInput);
            }
            let product = self * Self::from_bits(bits as u32);
            if !product.is_finite() {
                return Err(DspError::ScalarOverflow);
            }
            return Ok(product);
        }
        Ok(Self::from_bits(rounded_bits(
            self.to_bits() as u64,
            (scale.mantissa as f32).to_bits() as u64,
            scale.exponent,
            23,
            127,
            255,
        )? as u32))
    }
}
impl ScaleSample for f64 {
    #[inline]
    fn within_filter_limit(self) -> bool {
        self.to_bits() & 0x7fff_ffff_ffff_ffff <= super::FILTER_LIMIT.to_bits()
    }
    fn scale_exact(self, scale: PlacedScale) -> DspResult<Self> {
        if scale == PlacedScale::UNITY {
            return Ok(self);
        }
        if let Some(bits) = normal_factor(scale.mantissa.to_bits(), scale.exponent, 52, 2047) {
            if !self.is_finite() {
                return Err(DspError::NonFiniteInput);
            }
            let product = self * Self::from_bits(bits);
            if !product.is_finite() {
                return Err(DspError::ScalarOverflow);
            }
            return Ok(product);
        }
        Ok(Self::from_bits(rounded_bits(
            self.to_bits(),
            scale.mantissa.to_bits(),
            scale.exponent,
            52,
            1023,
            2047,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{Precision, bounds::Bound};
    #[test]
    fn native_rounding_signed_zero_subnormal_ties_and_extreme_factors() {
        for (raw, mantle, exponent, wanted) in [
            (1, 1.0_f32, -1, 0),
            (1, 1.0_f32.next_up(), -1, 1),
            (1, 2.0_f32.next_down(), -2, 0),
            (3, 1.0, -1, 2),
            (2, 1.1, -2, 1),
            (1, 1.0, 150, 2.0_f32.to_bits()),
            (f32::MAX.to_bits(), 1.5, -276, 3),
            (1, 1.0, -32768, 0),
        ] {
            for sign in [0, 1 << 31] {
                let x = f32::from_bits(raw | sign);
                let scale = PlacedScale {
                    mantissa: mantle as f64,
                    exponent,
                };
                assert_eq!(x.scale_exact(scale).unwrap().to_bits(), wanted | sign);
                assert_eq!(
                    rounded_bits(
                        (raw | sign) as u64,
                        mantle.to_bits() as u64,
                        exponent,
                        23,
                        127,
                        255
                    )
                    .unwrap() as u32,
                    wanted | sign
                );
            }
        }
        for (raw, mantle, exponent, wanted) in [
            (1, 1.0_f64, -1, 0),
            (1, 1.0_f64.next_up(), -1, 1),
            (1, 2.0_f64.next_down(), -2, 0),
            (3, 1.0, -1, 2),
            (2, 1.1, -2, 1),
            (1, 1.0, 1075, 2.0_f64.to_bits()),
            (f64::MAX.to_bits(), 1.5, -2097, 3),
            (1, 1.0, -32768, 0),
        ] {
            for sign in [0, 1 << 63] {
                let x = f64::from_bits(raw | sign);
                let scale = PlacedScale {
                    mantissa: mantle,
                    exponent,
                };
                assert_eq!(x.scale_exact(scale).unwrap().to_bits(), wanted | sign);
                assert_eq!(
                    rounded_bits(raw | sign, mantle.to_bits(), exponent, 52, 1023, 2047).unwrap(),
                    wanted | sign
                );
            }
        }
        let half = PlacedScale {
            mantissa: 1.0,
            exponent: -1,
        };
        for raw in [0, 1 << 31] {
            assert_eq!(
                f32::from_bits(raw).scale_exact(half).unwrap().to_bits(),
                raw
            );
        }
        for raw in [0, 1 << 63] {
            assert_eq!(
                f64::from_bits(raw).scale_exact(half).unwrap().to_bits(),
                raw
            );
        }
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(x.scale_exact(half), Err(DspError::NonFiniteInput));
        }
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(x.scale_exact(half), Err(DspError::NonFiniteInput));
        }
        let double = PlacedScale {
            mantissa: 1.0,
            exponent: 1,
        };
        assert_eq!(f32::MAX.scale_exact(double), Err(DspError::ScalarOverflow));
        assert_eq!(f64::MAX.scale_exact(double), Err(DspError::ScalarOverflow));
    }
    #[test]
    fn native_fast_scaling_matches_integer_reference_and_filter_gate() {
        let mut seed = 0x2fd418b593ae7201_u64;
        for i in 0..16384 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let raw = seed;
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let power = (seed % 4097) as i32 - 2048;
            let m32 = f32::from_bits((127 << 23) | (seed as u32 & 0x7fffff));
            let m64 = f64::from_bits((1023 << 52) | (seed & 0xfffffffffffff));
            let s32 = PlacedScale {
                mantissa: m32 as f64,
                exponent: power,
            };
            let s64 = PlacedScale {
                mantissa: m64,
                exponent: power,
            };
            let x32 = f32::from_bits(raw as u32);
            let x64 = f64::from_bits(raw);
            let r32 = rounded_bits(raw as u32 as u64, m32.to_bits() as u64, power, 23, 127, 255)
                .map(|v| v as u32);
            let r64 = rounded_bits(raw, m64.to_bits(), power, 52, 1023, 2047);
            assert_eq!(x32.scale_exact(s32).map(f32::to_bits), r32, "f32 {i}");
            assert_eq!(x64.scale_exact(s64).map(f64::to_bits), r64, "f64 {i}");
            assert_eq!(
                x32.within_filter_limit(),
                x32.is_finite() && (x32 as f64).abs() <= super::super::FILTER_LIMIT
            );
            assert_eq!(
                x64.within_filter_limit(),
                x64.is_finite() && x64.abs() <= super::super::FILTER_LIMIT
            );
        }
        for x in [
            0.0,
            -0.0,
            1e6_f64.next_down(),
            1e6,
            1e6_f64.next_up(),
            -1e6,
            -1e6_f64.next_up(),
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::from_bits(1),
        ] {
            assert_eq!(
                x.within_filter_limit(),
                x.is_finite() && x.abs() <= super::super::FILTER_LIMIT
            );
        }
        for x in [
            0.0_f32,
            -0.0,
            1e6_f32.next_down(),
            1e6,
            1e6_f32.next_up(),
            -1e6,
            -1e6_f32.next_up(),
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            f32::from_bits(1),
        ] {
            assert_eq!(
                x.within_filter_limit(),
                x.is_finite() && (x as f64).abs() <= super::super::FILTER_LIMIT
            );
        }
    }
    #[test]
    fn scale_counterexamples_and_bound_at_both_widths() {
        for exponent in [20, -1] {
            let scale = PlacedScale {
                mantissa: 1.5,
                exponent,
            };
            let tiny = f32::from_bits(1);
            let actual = tiny.scale_exact(scale).unwrap();
            let upper = scale
                .bound(Bound::new(tiny as f64).unwrap(), Precision::F32)
                .unwrap()
                .value(f32::MAX as f64, DspError::ScalarOverflow)
                .unwrap();
            assert!(actual as f64 <= upper);
            assert_eq!(actual.to_bits(), if exponent == 20 { 1572864 } else { 1 });
            let tiny = f64::from_bits(1);
            let actual = tiny.scale_exact(scale).unwrap();
            let upper = scale
                .bound(Bound::new(tiny).unwrap(), Precision::F64)
                .unwrap()
                .value(f64::MAX, DspError::ScalarOverflow)
                .unwrap();
            assert!(actual <= upper);
            assert_eq!(actual.to_bits(), if exponent == 20 { 1572864 } else { 1 });
        }
        // Both naive orders would round this representable product to zero.
        assert_eq!(
            f32::from_bits(2)
                .scale_exact(PlacedScale {
                    mantissa: 1.1_f32 as f64,
                    exponent: -2
                })
                .unwrap()
                .to_bits(),
            1
        );
        assert_eq!(
            f64::from_bits(2)
                .scale_exact(PlacedScale {
                    mantissa: 1.1,
                    exponent: -2
                })
                .unwrap()
                .to_bits(),
            1
        );
        assert_eq!(
            f32::from_bits(1).scale_exact(PlacedScale {
                mantissa: 1.0,
                exponent: -1
            }),
            Ok(0.0)
        );
        assert_eq!(
            f64::from_bits(1).scale_exact(PlacedScale {
                mantissa: 1.0,
                exponent: -1
            }),
            Ok(0.0)
        );
    }
    #[test]
    fn boundary_scale_vectors_dominate_actual_and_match_independent_f32_reference() {
        let emit = std::env::var_os("KOUPHONIC_EQ_R2_VECTOR_LOG").is_some();
        let f32_inputs = [
            1, 2, 3, 0x007fffff, 0x00800000, 0x00800001, 0x3f800000, 0x3f800001, 0x7f7fffff,
            0x0da24260,
        ];
        let f64_inputs = [
            1,
            2,
            3,
            0x000fffffffffffff,
            0x0010000000000000,
            0x0010000000000001,
            0x3ff0000000000000,
            0x3ff0000000000001,
            0x7fefffffffffffff,
            0x2b2bff2ee48e0530,
        ];
        let mut counts = [0; 2];
        for sign in [0_u32, 1 << 31] {
            for raw in f32_inputs {
                for mantle in [1.0_f32, 1.0_f32.next_up(), 1.5, 2.0_f32.next_down(), 2.0] {
                    for exponent in [-170, -24, -1, 0, 1, 20, 149, 170] {
                        let x = f32::from_bits(raw | sign);
                        let s = PlacedScale {
                            mantissa: mantle as f64,
                            exponent,
                        };
                        let actual = x.scale_exact(s);
                        // A product of two 24-bit significands is exactly representable in
                        // f64 for this bounded exponent set. This independent native cast is
                        // an oracle only; production f32 never uses widened audio.
                        let reference =
                            ((x as f64) * (mantle as f64) * 2.0_f64.powi(exponent)) as f32;
                        if !reference.is_finite() {
                            assert_eq!(actual, Err(DspError::ScalarOverflow));
                        } else {
                            assert_eq!(actual.unwrap().to_bits(), reference.to_bits());
                        }
                        let upper = s
                            .bound(Bound::new((x as f64).abs()).unwrap(), Precision::F32)
                            .unwrap()
                            .value(f32::MAX as f64, DspError::ScalarOverflow);
                        if let (Ok(a), Ok(b)) = (actual, upper) {
                            assert!((a as f64).abs() <= b, "f32 {raw:x} {mantle} {exponent}");
                        }
                        if emit {
                            println!(
                                "SCALE|32|{:08x}|{:08x}|{exponent}|{}|{}",
                                x.to_bits(),
                                mantle.to_bits(),
                                actual.map_or_else(
                                    |e| format!("E{e:?}"),
                                    |v| format!("{:08x}", v.to_bits())
                                ),
                                upper.map_or_else(
                                    |e| format!("E{e:?}"),
                                    |v| format!("{:016x}", v.to_bits())
                                )
                            );
                        }
                        counts[0] += 1;
                    }
                }
            }
        }
        for sign in [0_u64, 1 << 63] {
            for raw in f64_inputs {
                for mantle in [1.0_f64, 1.0_f64.next_up(), 1.5, 2.0_f64.next_down(), 2.0] {
                    for exponent in [-1075, -53, -1, 0, 1, 20, 1023, 1075] {
                        let x = f64::from_bits(raw | sign);
                        let s = PlacedScale {
                            mantissa: mantle,
                            exponent,
                        };
                        let actual = x.scale_exact(s);
                        let upper = s
                            .bound(Bound::new(x.abs()).unwrap(), Precision::F64)
                            .unwrap()
                            .value(f64::MAX, DspError::ScalarOverflow);
                        if let (Ok(a), Ok(b)) = (actual, upper) {
                            assert!(a.abs() <= b, "f64 {raw:x} {mantle} {exponent}");
                        }
                        if emit {
                            println!(
                                "SCALE|64|{:016x}|{:016x}|{exponent}|{}|{}",
                                x.to_bits(),
                                mantle.to_bits(),
                                actual.map_or_else(
                                    |e| format!("E{e:?}"),
                                    |v| format!("{:016x}", v.to_bits())
                                ),
                                upper.map_or_else(
                                    |e| format!("E{e:?}"),
                                    |v| format!("{:016x}", v.to_bits())
                                )
                            );
                        }
                        counts[1] += 1;
                    }
                }
            }
        }
        assert_eq!(counts, [800, 800]);
    }
}

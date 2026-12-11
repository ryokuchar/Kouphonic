//! Exact normalized source recurrence shared by assembly and consumed timeline.
//! Software piece boundaries do not change this mapping or grant source trust.
use crate::pcm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    Invalid(pcm::Error),
    PhaseOverflow,
    OrdinalOverflow,
    PresentationMismatch,
}

/// max(0,floor((j-q)*source/output)), with the existing identity-route rule.
/// Reduced rational fields establish recurrence equality without overflowing
/// cross products or confusing equal adjacent integer samples with equal maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceMap {
    numerator: u64,
    denominator: u64,
    phase_numerator: u128,
    phase_denominator: u128,
}
impl SourceMap {
    pub fn new(slope: pcm::Rational, phase: pcm::Fraction) -> Result<Self, MapError> {
        if slope.numerator() == 0 {
            return Err(MapError::Invalid(pcm::Error::Format));
        }
        let g = gcd(
            u128::from(slope.numerator()),
            u128::from(slope.denominator()),
        ) as u64;
        let p = gcd(phase.numerator(), phase.denominator());
        Ok(Self {
            numerator: slope.numerator() / g,
            denominator: slope.denominator() / g,
            phase_numerator: phase.numerator() / p,
            phase_denominator: phase.denominator() / p,
        })
    }
    pub fn from_meta(meta: pcm::BlockMeta) -> Result<Self, MapError> {
        meta.validate().map_err(MapError::Invalid)?;
        Self::new(meta.source_frames_per_output_frame, meta.output_phase)
    }
    pub fn source_at(self, j: u64) -> Result<u64, MapError> {
        let src = u128::from(self.numerator);
        let dst = u128::from(self.denominator);
        // Preserve the established identity Pipeline/timeline rule.
        if src == dst {
            return Ok(j);
        }
        let qn = self.phase_numerator;
        let qd = self.phase_denominator;
        let g1 = gcd(qn, dst);
        let g2 = gcd(src, qd);
        let num = (qn / g1)
            .checked_mul(src / g2)
            .ok_or(MapError::PhaseOverflow)?;
        let den = (qd / g2)
            .checked_mul(dst / g1)
            .ok_or(MapError::PhaseOverflow)?;
        let common = den
            .checked_mul(dst / gcd(den, dst))
            .ok_or(MapError::PhaseOverflow)?;
        let p = u128::from(j) * src;
        let a = (p % dst)
            .checked_mul(common / dst)
            .ok_or(MapError::PhaseOverflow)?;
        let b = (num % den)
            .checked_mul(common / den)
            .ok_or(MapError::PhaseOverflow)?;
        let subtract = (num / den)
            .checked_add(u128::from(a < b))
            .ok_or(MapError::PhaseOverflow)?;
        u64::try_from((p / dst).saturating_sub(subtract)).map_err(|_| MapError::OrdinalOverflow)
    }
    pub fn validate_presentation(self, meta: pcm::BlockMeta) -> Result<(), MapError> {
        let start = self.source_at(meta.output_span.start)?;
        let end = self.source_at(meta.output_span.end().map_err(MapError::Invalid)?)?;
        if meta.presentation.start != start || meta.presentation.frames != end - start {
            return Err(MapError::PresentationMismatch);
        }
        Ok(())
    }
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recurrence_equality_reduces_both_slope_and_phase() {
        let a = SourceMap::new(
            pcm::Rational::new(44100, 48000).unwrap(),
            pcm::Fraction::new(1, 3).unwrap(),
        )
        .unwrap();
        let b = SourceMap::new(
            pcm::Rational::new(147, 160).unwrap(),
            pcm::Fraction::new(2, 6).unwrap(),
        )
        .unwrap();
        let changed = SourceMap::new(
            pcm::Rational::new(147, 160).unwrap(),
            pcm::Fraction::new(1, 2).unwrap(),
        )
        .unwrap();
        assert_eq!(a, b);
        assert_ne!(a, changed);
        // Equal rounded adjacent samples alone cannot establish recurrence equality.
        assert_eq!(a.source_at(1).unwrap(), changed.source_at(1).unwrap());
        assert_ne!(a.source_at(8).unwrap(), changed.source_at(8).unwrap());
    }
    #[test]
    fn count_mapping_remains_exact_at_large_ordinals_and_zero_prefix() {
        let m = SourceMap::new(
            pcm::Rational::new(2, 1).unwrap(),
            pcm::Fraction::new(1, 2).unwrap(),
        )
        .unwrap();
        assert_eq!(m.source_at(0), Ok(0));
        assert_eq!(m.source_at(1), Ok(1));
        assert_eq!(m.source_at(1u64 << 53), Ok((1u64 << 54) - 1));
        assert_eq!(m.source_at(u64::MAX), Err(MapError::OrdinalOverflow));
        let identity = SourceMap::new(
            pcm::Rational::new(48000, 48000).unwrap(),
            pcm::Fraction::new(1, 2).unwrap(),
        )
        .unwrap();
        assert_eq!(identity.source_at(10), Ok(10));
    }
}

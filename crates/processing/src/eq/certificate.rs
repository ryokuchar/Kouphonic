//! Exact rounded-LTI bounds, plus a separate finite-horizon floating-error proof.
use super::bounds::{Interval, add, div, mul};
use super::{Coefficients, DspError, DspResult, MAX_PREFIX, Precision};

#[derive(Clone, Debug)]
pub struct SectionCertificate {
    pub(super) coefficients: Coefficients,
    pub(super) precision: Precision,
    pub(super) horizon: usize,
    pub(super) impulse_l1: f64,
    pub(super) recurrence_l1: f64,
    pub(super) roundoff: f64,
    pub(super) noise: f64,
    pub(super) denominator: f64,
    pub(super) radius: f64,
    recurrence_sup: f64,
    shape: PoleShape,
    prefix_samples: usize,
    prefix_error: f64,
    tail: f64,
}
#[derive(Clone, Copy, Debug)]
enum PoleShape {
    Complex {
        u: Interval,
        v_lower: f64,
    },
    Real {
        p1: Interval,
        p2: Interval,
        separation_lower: f64,
    },
    General,
}
impl PoleShape {
    fn new(c: Coefficients) -> Self {
        let u = Interval::point(c.a1).times_point(-0.5);
        let delta = u.times(u).minus(Interval::point(c.a2));
        if delta.hi < 0.0 {
            let v = delta.neg().sqrt();
            if v.lo > 0.0 {
                return Self::Complex { u, v_lower: v.lo };
            }
        } else if delta.lo > 0.0 {
            let v = delta.sqrt();
            let separation_lower = (2.0 * v.lo).next_down();
            if separation_lower > 0.0 {
                return Self::Real {
                    p1: u.plus(v),
                    p2: u.minus(v),
                    separation_lower,
                };
            }
        }
        Self::General
    }
    /// y[n] with exact initial intervals y[0],y[1], bounded by C*r^n.
    /// The complex formula is real-valued; all cancellation is interval-safe.
    fn amplitude(self, y0: Interval, y1: Interval) -> Option<f64> {
        match self {
            Self::Complex { u, v_lower } => Some(add(
                y0.abs_upper(),
                div(y1.minus(u.times(y0)).abs_upper(), v_lower),
            )),
            Self::Real {
                p1,
                p2,
                separation_lower,
            } => Some(add(
                div(y1.minus(p2.times(y0)).abs_upper(), separation_lower),
                div(p1.times(y0).minus(y1).abs_upper(), separation_lower),
            )),
            Self::General => None,
        }
    }
}
impl SectionCertificate {
    pub fn key(&self) -> super::CertificateKey {
        super::CertificateKey {
            rounded_bits: self.coefficients.bits(),
            precision: self.precision,
            coefficient_policy: super::COEFFICIENT_POLICY,
            numerical_policy: super::NUMERICAL_POLICY,
            horizon: self.horizon,
        }
    }
    pub fn coefficients(&self) -> Coefficients {
        self.coefficients
    }
    pub fn impulse_l1(&self) -> f64 {
        self.impulse_l1
    }
    pub fn pole_radius_upper(&self) -> f64 {
        self.radius
    }
    pub fn horizon(&self) -> usize {
        self.horizon
    }
    pub fn prefix_samples(&self) -> usize {
        self.prefix_samples
    }
    pub fn coefficient_policy(&self) -> u32 {
        super::COEFFICIENT_POLICY
    }
    pub fn numerical_policy(&self) -> u32 {
        super::NUMERICAL_POLICY
    }
    pub(super) fn homogeneous(&self, f0: Interval, f1: Interval) -> f64 {
        let fallback = mul(
            self.recurrence_sup.min(self.horizon as f64),
            add(f0.abs_upper(), f1.abs_upper()),
        );
        let y1 = f0.times_point(-self.coefficients.a1).plus(f1);
        self.shape
            .amplitude(f0, y1)
            .map_or(fallback, |v| v.min(fallback))
    }
    pub fn prefix_error_bound(&self) -> f64 {
        self.prefix_error
    }
    pub fn tail_bound(&self) -> f64 {
        self.tail
    }
    /// Per-unit forced-input bound including finite-horizon arithmetic errors.
    pub fn forced_gain(&self) -> f64 {
        let b = self.coefficients.numerator_sum();
        div(
            add(
                self.impulse_l1,
                mul(self.recurrence_l1, mul(self.roundoff, b)),
            ),
            self.denominator,
        )
    }
}

/// Prove both roots strictly inside r using outward Jury inequalities. This avoids
/// subtracting nearly equal roots and works for real, complex and repeated poles.
fn inside(c: Coefficients, r: f64) -> bool {
    let rr = (r * r).next_down();
    let lhs = (rr + c.a2).next_down();
    rr > c.a2.abs() && lhs > mul(c.a1.abs(), r)
}

// Shared inexpensive admission of the actual rounded coefficients. This does
// not build a playback certificate, impulse prefix, pole shape or state bound.
pub(super) fn rounded_pole_radius(c: Coefficients) -> DspResult<f64> {
    if !c.values().iter().all(|v| v.is_finite()) {
        return Err(DspError::Coefficient);
    }
    if !inside(c, 1.0) {
        return Err(DspError::UnstableRoundedPoles);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..64 {
        let mid = (lo + hi) * 0.5;
        if inside(c, mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let r = hi;
    if r >= 1.0 {
        return Err(DspError::UnstableRoundedPoles);
    }
    Ok(r)
}

pub(super) fn build(
    c: Coefficients,
    precision: Precision,
    horizon: usize,
    canceled: &mut impl FnMut() -> bool,
) -> DspResult<SectionCertificate> {
    let r = rounded_pole_radius(c)?;
    let gap = (1.0 - r).next_down();
    // q_n=sum_{j=0}^n p1^j p2^(n-j), hence |q_n| <= (n+1)r^n,
    // including coincident poles. No division by pole separation.
    let mut q_inf = div(1.0, mul(gap, gap).next_down().next_down());
    // l1 local rounding residuals convolved into a pointwise error use a
    // supremum kernel, not the much larger kernel absolute sum.
    let mut q_sup = div(1.0, gap);
    // For separated roots |q_n| <= 2*r^(n+1)/|p1-p2|. Prove a lower
    // separation from the discriminant; use the repeated-root bound otherwise.
    let square_lo = (c.a1 * c.a1).next_down();
    let square_hi = (c.a1 * c.a1).next_up();
    let four_lo = (4.0 * c.a2).next_down();
    let four_hi = (4.0 * c.a2).next_up();
    let separation_square = (square_lo - four_hi)
        .next_down()
        .max((four_lo - square_hi).next_down());
    if separation_square > 0.0 {
        let separation = separation_square.sqrt().next_down();
        q_inf = q_inf.min(div(mul(2.0, r), (separation * gap).next_down()));
        q_sup = q_sup.min(div(mul(2.0, r), separation));
    }
    let shape = PoleShape::new(c);
    let q_h = div(mul(horizon as f64, (horizon + 1) as f64), 2.0).min(q_inf);

    // Compute a bounded impulse prefix in f64. Each local rounding residual is
    // bounded explicitly; convolution with q bounds its accumulated error. This
    // does not assume the computed prefix equals the real rounded-coefficient LTI.
    let mut h1 = 0.0_f64;
    let mut h2 = 0.0_f64;
    let mut sum = 0.0;
    let mut local_total = 0.0;
    let gamma = div(12.0 * f64::EPSILON, 1.0 - 12.0 * f64::EPSILON);
    let mut impulse_l1 = f64::INFINITY;
    let mut prefix_samples = 0;
    let mut prefix_error = 0.0;
    let mut tail = f64::INFINITY;
    for n in 0..MAX_PREFIX {
        if n % 256 == 0 && canceled() {
            return Err(DspError::Canceled);
        }
        prefix_samples = n + 1;
        let feed = match n {
            0 => c.b0,
            1 => c.b1,
            2 => c.b2,
            _ => 0.0,
        };
        let acc = add(
            feed.abs(),
            add(mul(c.a1.abs(), h1.abs()), mul(c.a2.abs(), h2.abs())),
        );
        let h = feed - c.a1 * h1 - c.a2 * h2;
        local_total = add(local_total, add(mul(gamma, acc), 32.0 * f64::from_bits(1)));
        sum = add(sum, h.abs());
        let mut complete = false;
        // Evaluate full proof/tail only at bounded chunk boundaries. The prefix
        // still accounts every local error and sample; no tail is discarded.
        if n % 256 == 255 {
            let error = mul(q_sup.min((n + 1) as f64), local_total);
            prefix_error = mul((n + 1) as f64, error);
            // Tail beginning h[n+1] = -a1*h[n]-a2*h[n-1]. Its two initial
            // forcings are bounded by q's analytic infinite sum (also repeated poles).
            let last = Interval::around(h, error);
            let previous = Interval::around(h1, error);
            let next = last.times_point(-c.a1).plus(previous.times_point(-c.a2));
            let fallback = mul(
                q_inf,
                add(next.abs_upper(), mul(c.a2.abs(), last.abs_upper())),
            );
            tail = shape.amplitude(last, next).map_or(fallback, |amplitude| {
                div(mul(amplitude, r), gap).min(fallback)
            });
            impulse_l1 = add(add(sum, prefix_error), tail);
            complete = tail <= mul(1.0e-6, sum.max(1.0));
        }
        h2 = h1;
        h1 = h;
        // Always include b2 before applying the homogeneous tail formula.
        if complete {
            break;
        }
    }
    let eps = match precision {
        Precision::F32 => f32::EPSILON as f64,
        Precision::F64 => f64::EPSILON,
    };
    // Nine primitive DF1 operations; 12 epsilon is deliberately conservative,
    // epsilon rather than unit roundoff. Absolute term covers gradual underflow.
    let roundoff = div(12.0 * eps, 1.0 - 12.0 * eps);
    let feedback = mul(q_h, mul(roundoff, c.denominator_sum()));
    let denominator = (1.0 - feedback).next_down();
    if !impulse_l1.is_finite() || denominator <= 0.0 {
        return Err(DspError::RoundoffBoundUnavailable);
    }
    let tiny = match precision {
        Precision::F32 => f32::from_bits(1) as f64,
        Precision::F64 => f64::from_bits(1),
    };
    Ok(SectionCertificate {
        coefficients: c,
        precision,
        horizon,
        impulse_l1,
        recurrence_l1: q_h,
        roundoff,
        noise: mul(q_h, 32.0 * tiny),
        denominator,
        radius: r,
        recurrence_sup: q_sup,
        shape,
        prefix_samples,
        prefix_error,
        tail,
    })
}

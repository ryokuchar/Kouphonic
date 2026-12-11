//! P1b r2 bounded planar prototype with reviewed-purpose local Rubato patch.
//!
//! The default constructor admits identity rates only. Rubato conversion remains
//! behind an explicit qualification-only constructor until all finite R gates pass.
//! Every returned plane borrow ends before the next mutation. No render/UI use.
use rubato::{Resampler, Sample, SincFixedIn};

pub const MIN_SAMPLE_RATE: u32 = 7350;
pub const MAX_SAMPLE_RATE: u32 = 384000;
pub const CHUNK: usize = 512;
pub const MAX_CHANNELS: usize = 18;
pub const SCRATCH_LIMIT: usize = 8 * 1024 * 1024;
pub const FILTER_STATE_LIMIT: usize = 16 * 1024 * 1024;
pub const REPLAY_PCM_LIMIT: u64 = 128 * 1024 * 1024;
const MAX_DRAIN_CALLS: usize = 32;

mod sealed {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
}

/// Only f32 and f64 can implement this contract. No sample conversion in the core.
pub trait Scalar: Sample + sealed::Sealed {
    fn finite(self) -> bool;
    fn as_f64(self) -> f64;
}
impl Scalar for f32 {
    fn finite(self) -> bool {
        self.is_finite()
    }
    fn as_f64(self) -> f64 {
        f64::from(self)
    }
}
impl Scalar for f64 {
    fn finite(self) -> bool {
        self.is_finite()
    }
    fn as_f64(self) -> f64 {
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    InvalidRate,
    InvalidChannels,
    InvalidPlanes,
    ChunkLimit,
    NonfinitePcm,
    DspFault,
    ArithmeticLimit,
    HandoffPhaseLimit,
    PhaseUnavailable,
    RateConversionHold,
    MemoryLimit,
    SeekLimit,
    SeekBeyondExtent,
    PushAfterEof,
    DrainLimit,
    Engine,
    InternalInvariant,
}

const fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Fractional device-frame phase; no duration/history collection or big integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramePhase {
    num: u128,
    den: u128,
}
impl Default for FramePhase {
    fn default() -> Self {
        Self::ZERO
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameAdvance {
    pub frames: u64,
    pub next: FramePhase,
}

impl FramePhase {
    pub const ZERO: Self = Self { num: 0, den: 1 };
    pub fn new(num: u128, den: u128) -> Result<Self, Fault> {
        if den == 0 || num >= den {
            return Err(Fault::HandoffPhaseLimit);
        }
        let g = gcd(num, den);
        Ok(Self {
            num: num / g,
            den: den / g,
        })
    }
    pub const fn parts(self) -> (u128, u128) {
        (self.num, self.den)
    }
    /// floor(q + N*out/src), with checked reduced rational remainder.
    /// Failure leaves caller-owned phase unchanged.
    pub fn advance(self, n: u64, src: u32, dst: u32) -> Result<FrameAdvance, Fault> {
        validate_rate(src)?;
        validate_rate(dst)?;
        let source = u128::from(src);
        let duration_num = u128::from(n) * u128::from(dst);
        let duration_gcd = gcd(duration_num, source);
        let dn = duration_num / duration_gcd;
        let dd = source / duration_gcd;
        let g = gcd(self.den, dd);
        let left = dd / g;
        let right = self.den / g;
        let den = self.den.checked_mul(left).ok_or(Fault::HandoffPhaseLimit)?;
        let num = self
            .num
            .checked_mul(left)
            .and_then(|a| dn.checked_mul(right).and_then(|b| a.checked_add(b)))
            .ok_or(Fault::HandoffPhaseLimit)?;
        let frames = u64::try_from(num / den).map_err(|_| Fault::HandoffPhaseLimit)?;
        let next = Self::new(num % den, den)?;
        Ok(FrameAdvance { frames, next })
    }
}

fn validate_rate(rate: u32) -> Result<(), Fault> {
    if (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&rate) {
        Ok(())
    } else {
        Err(Fault::InvalidRate)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub source_rate: u32,
    pub output_rate: u32,
    pub channels: usize,
}
impl Config {
    fn validate(self) -> Result<(), Fault> {
        validate_rate(self.source_rate)?;
        validate_rate(self.output_rate)?;
        if !(1..=MAX_CHANNELS).contains(&self.channels) {
            return Err(Fault::InvalidChannels);
        }
        Ok(())
    }
    pub fn budget(self, frames: u64, phase: FramePhase) -> Result<FrameAdvance, Fault> {
        self.validate()?;
        phase.advance(frames, self.source_rate, self.output_rate)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Accounting {
    /// Absolute source endpoint; source_anchor frames precede supplied replay.
    pub source_frames: u64,
    pub source_anchor: u64,
    pub engine_input_frames: u64,
    pub engine_output_frames: u64,
    pub prefix_zero_frames: u64,
    pub eof_zero_frames: u64,
    pub startup_dropped: u64,
    pub seek_dropped: u64,
    pub delivered_frames: u64,
    pub drain_calls: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Admission {
    pub scratch_bytes: usize,
    /// Conservative source-derived live bound, not allocator/working-set evidence.
    pub filter_state_bytes: usize,
    pub output_capacity_frames: usize,
    pub taps: usize,
    pub reported_delay_frames: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct SeekPlan {
    pub source_anchor: u64,
    pub output_start: u64,
    pub output_target: u64,
    pub preroll_frames: u64,
    /// Conservative exact integer bound: H + source-grid period - 1.
    pub max_preroll_frames: u64,
}

/// Borrowed planar content. Only the first config.channels planes are active.
pub struct Block<'a, T> {
    pub planes: [&'a [T]; MAX_CHANNELS],
    pub frames: usize,
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterAttempt {
    Initial,
    Adjusted,
}
impl FilterAttempt {
    pub fn taps(self, src: u32, dst: u32) -> usize {
        match self {
            Self::Initial => 256,
            Self::Adjusted => {
                // Exact integer ceil, bounded to the one predeclared adjustment.
                let denominator = 8 * u64::from(dst.min(src));
                let numerator = 256 * u64::from(src);
                (8 * numerator.div_ceil(denominator)).min(4096) as usize
            }
        }
    }
}

/// Owns fixed input/output storage and optional per-track Rubato state.
/// There is no mutex, file/device access, callback, logging, gain or quantizer.
pub struct PlanarCore<T: Scalar> {
    config: Config,
    phase: FramePhase,
    engine: Option<SincFixedIn<T>>,
    input: Vec<Vec<T>>,
    output: Vec<Vec<T>>,
    pending: usize,
    view_start: usize,
    view_frames: usize,
    retained: u64,
    suppress_before: u64,
    seek_target: u64,
    eof: bool,
    done: bool,
    fault: Option<Fault>,
    accounting: Accounting,
    admission: Admission,
}

impl<T: Scalar> PlanarCore<T> {
    /// Safe delivery path: identity only. A nonzero phase is unchanged by identity.
    pub fn new(config: Config, phase: FramePhase) -> Result<Self, Fault> {
        config.validate()?;
        if config.source_rate != config.output_rate {
            return Err(Fault::RateConversionHold);
        }
        Self::allocate(config, phase, None, 0)
    }

    /// Measurement-only path. Never treat successful construction as R acceptance.
    /// Local patched fixed-grid API handles checked fractional phase, with
    /// no ratio ramp, f32 control bottleneck or floating position accumulation.
    #[cfg(feature = "qualification")]
    pub fn experimental(
        config: Config,
        phase: FramePhase,
        attempt: FilterAttempt,
    ) -> Result<Self, Fault> {
        use rubato::{SincInterpolationParameters, SincInterpolationType, WindowFunction};
        config.validate()?;
        if config.source_rate == config.output_rate {
            return Self::new(config, phase);
        }
        let taps = attempt.taps(config.source_rate, config.output_rate);
        let bound = Self::bounds(config, taps)?;
        let (num, den) = phase.parts();
        rubato::fixed_grid::validate(config.source_rate, config.output_rate, num, den, 0, 0)
            .map_err(|_| Fault::HandoffPhaseLimit)?;
        // Validate integer rates, capacities and fixed ratio before upstream calls.
        let ratio = f64::from(config.output_rate) / f64::from(config.source_rate);
        let engine = SincFixedIn::new(
            ratio,
            1.0,
            SincInterpolationParameters {
                sinc_len: taps,
                f_cutoff: if attempt == FilterAttempt::Initial {
                    0.95
                } else {
                    1.0
                },
                oversampling_factor: 256,
                interpolation: SincInterpolationType::Cubic,
                window: WindowFunction::BlackmanHarris,
            },
            CHUNK,
            config.channels,
        )
        .map_err(|_| Fault::Engine)?;
        if engine.output_frames_max() > bound.output_capacity_frames {
            return Err(Fault::MemoryLimit);
        }
        Self::allocate(config, phase, Some(engine), taps)
    }

    fn bounds(config: Config, taps: usize) -> Result<Admission, Fault> {
        let width = std::mem::size_of::<T>();
        let output_capacity_frames = if taps == 0 {
            CHUNK
        } else {
            (CHUNK * config.output_rate as usize).div_ceil(config.source_rate as usize) + 10
        };
        let scratch_bytes = config.channels * (CHUNK + output_capacity_frames) * width
            + 2 * config.channels * std::mem::size_of::<Vec<T>>();
        // SIMD packers grow inner Vecs by push from empty. Their capacities can
        // reach the next power of two even when the requested tap count is not
        // a power of two. Scalar storage is no larger. Count capacity, not len.
        // Include planar engine history, vector headers/mask and boxed dispatch.
        let filter_state_bytes = if taps == 0 {
            0
        } else {
            taps.next_power_of_two() * 256 * width
                + config.channels * (CHUNK + 2 * taps) * width
                + (256 + config.channels) * std::mem::size_of::<Vec<T>>()
                + 4096
        };
        if scratch_bytes > SCRATCH_LIMIT || filter_state_bytes > FILTER_STATE_LIMIT {
            return Err(Fault::MemoryLimit);
        }
        Ok(Admission {
            scratch_bytes,
            filter_state_bytes,
            output_capacity_frames,
            taps,
            reported_delay_frames: 0,
        })
    }

    fn allocate(
        config: Config,
        phase: FramePhase,
        engine: Option<SincFixedIn<T>>,
        taps: usize,
    ) -> Result<Self, Fault> {
        let mut admission = Self::bounds(config, taps)?;
        admission.reported_delay_frames = engine.as_ref().map_or(0, Resampler::output_delay);
        let mut core = Self {
            config,
            phase,
            engine,
            input: vec![vec![T::zero(); CHUNK]; config.channels],
            output: vec![vec![T::zero(); admission.output_capacity_frames]; config.channels],
            pending: 0,
            view_start: 0,
            view_frames: 0,
            retained: 0,
            suppress_before: 0,
            seek_target: 0,
            eof: false,
            done: false,
            fault: None,
            accounting: Accounting::default(),
            admission,
        };
        core.reset_from_origin_seek(0)?;
        Ok(core)
    }

    pub const fn config(&self) -> Config {
        self.config
    }
    pub const fn phase(&self) -> FramePhase {
        self.phase
    }
    pub const fn admission(&self) -> Admission {
        self.admission
    }
    pub const fn accounting(&self) -> Accounting {
        self.accounting
    }
    pub const fn is_identity(&self) -> bool {
        self.admission.taps == 0
    }
    pub fn budget(&self) -> Result<FrameAdvance, Fault> {
        self.config
            .budget(self.accounting.source_frames, self.phase)
    }

    fn fail<U>(&mut self, fault: Fault) -> Result<U, Fault> {
        self.fault = Some(fault);
        self.view_start = 0;
        self.view_frames = 0;
        Err(fault)
    }

    fn check(&self) -> Result<(), Fault> {
        self.fault.map_or(Ok(()), Err)
    }

    /// Replay from origin; retained for bounded origin-vs-seek controls.
    /// Caller supplies source origin, never target-relative samples.
    pub fn reset_from_origin_seek(&mut self, target: u64) -> Result<(), Fault> {
        self.check_replay_bytes(target)?;
        self.reset_state(0, 0, target)
    }

    fn check_replay_bytes(&self, frames: u64) -> Result<(), Fault> {
        let bytes = frames
            .checked_mul(self.config.channels as u64)
            .and_then(|v| v.checked_mul(std::mem::size_of::<T>() as u64))
            .ok_or(Fault::SeekLimit)?;
        if bytes > REPLAY_PCM_LIMIT {
            return Err(Fault::SeekLimit);
        }
        Ok(())
    }

    /// Plan a bounded exact-grid restart. Decoder must seek/decode to this source
    /// anchor and charge its own encoded work. New explicit seek sessions use q=0.
    pub fn seek_plan(&self, target: u64) -> Result<SeekPlan, Fault> {
        let period = u64::from(self.config.source_rate)
            / gcd(
                u128::from(self.config.source_rate),
                u128::from(self.config.output_rate),
            ) as u64;
        let history = if self.is_identity() {
            0
        } else {
            // J=floor(q+K*out/src); t(J)=K-frac(q+K*out/src)*src/out.
            // Thus floor(t(J)) >= K-ceil(src/out), independently of q.
            // Cubic's earliest stencil start is >=floor(t(J))-L/2-1.
            // Add ceil(src/out) to the existing half-filter+four guard.
            (self.admission.taps as u64 / 2)
                .checked_add(4)
                .and_then(|v| {
                    v.checked_add(
                        u64::from(self.config.source_rate)
                            .div_ceil(u64::from(self.config.output_rate)),
                    )
                })
                .ok_or(Fault::SeekLimit)?
        };
        let max_preroll_frames = history.checked_add(period - 1).ok_or(Fault::SeekLimit)?;
        let anchor = target.saturating_sub(history) / period * period;
        self.check_replay_bytes(target - anchor)?;
        let output_start = u64::try_from(
            u128::from(anchor) * u128::from(self.config.output_rate)
                / u128::from(self.config.source_rate),
        )
        .map_err(|_| Fault::ArithmeticLimit)?;
        let output_target = self.config.budget(target, self.phase)?.frames;
        Ok(SeekPlan {
            source_anchor: anchor,
            output_start,
            output_target,
            preroll_frames: target - anchor,
            max_preroll_frames,
        })
    }
    pub fn reset_anchored_seek(&mut self, target: u64) -> Result<SeekPlan, Fault> {
        let plan = self.seek_plan(target)?;
        self.reset_state(plan.source_anchor, plan.output_start, target)?;
        Ok(plan)
    }
    fn reset_state(&mut self, anchor: u64, output_start: u64, target: u64) -> Result<(), Fault> {
        let before = self.config.budget(target, self.phase)?.frames;
        if let Some(engine) = &mut self.engine {
            let (num, den) = self.phase.parts();
            engine
                .reset_fixed_grid(
                    self.config.source_rate,
                    self.config.output_rate,
                    num,
                    den,
                    output_start,
                    anchor,
                )
                .map_err(|_| Fault::HandoffPhaseLimit)?;
        }
        for p in &mut self.input {
            p.fill(T::zero());
        }
        for p in &mut self.output {
            p.fill(T::zero());
        }
        self.pending = 0;
        self.view_start = 0;
        self.view_frames = 0;
        self.retained = output_start;
        self.suppress_before = before;
        self.seek_target = target;
        self.eof = false;
        self.done = false;
        self.fault = None;
        self.accounting = Accounting {
            source_frames: anchor,
            source_anchor: anchor,
            ..Accounting::default()
        };
        Ok(())
    }

    fn block(&self) -> Block<'_, T> {
        let planes = std::array::from_fn(|c| {
            if c < self.config.channels {
                &self.output[c][self.view_start..self.view_start + self.view_frames]
            } else {
                &[]
            }
        });
        Block {
            planes,
            frames: self.view_frames,
            done: self.done,
        }
    }

    fn process_engine(&mut self) -> Result<usize, Fault> {
        let Some(engine) = &mut self.engine else {
            return self.fail(Fault::InternalInvariant);
        };
        let result = engine.process_into_buffer(&self.input, &mut self.output, None);
        let (consumed, n) = match result {
            Ok(v) => v,
            Err(_) => return self.fail(Fault::Engine),
        };
        if consumed != CHUNK || n > self.admission.output_capacity_frames {
            return self.fail(Fault::InternalInvariant);
        }
        for p in &self.output {
            if p[..n].iter().any(|v| !v.finite()) {
                return self.fail(Fault::DspFault);
            }
        }
        self.accounting.engine_input_frames = self
            .accounting
            .engine_input_frames
            .checked_add(CHUNK as u64)
            .ok_or(Fault::ArithmeticLimit)?;
        self.accounting.engine_output_frames = self
            .accounting
            .engine_output_frames
            .checked_add(n as u64)
            .ok_or(Fault::ArithmeticLimit)?;
        self.pending = 0;
        self.view_start = 0;
        self.view_frames = n;
        Ok(n)
    }

    fn select_content(&mut self) -> Result<(), Fault> {
        let budget = self.budget()?.frames;
        let available = budget
            .checked_sub(self.retained)
            .ok_or(Fault::InternalInvariant)?;
        if self.view_frames as u64 > available {
            if !self.eof {
                return self.fail(Fault::InternalInvariant);
            }
            self.view_frames = available as usize;
        }
        let seek_drop = self
            .suppress_before
            .saturating_sub(self.retained)
            .min(self.view_frames as u64);
        self.retained += self.view_frames as u64;
        self.view_start += seek_drop as usize;
        self.view_frames -= seek_drop as usize;
        self.accounting.seek_dropped += seek_drop;
        self.accounting.delivered_frames += self.view_frames as u64;
        Ok(())
    }

    /// Accept <=512 finite frames per plane. May return zero output while buffering.
    /// Each call returns at most one engine chunk; pending input is never unbounded.
    pub fn push<V: AsRef<[T]>>(&mut self, planes: &[V]) -> Result<Block<'_, T>, Fault> {
        self.check()?;
        if self.eof {
            return self.fail(Fault::PushAfterEof);
        }
        if planes.len() != self.config.channels {
            return self.fail(Fault::InvalidPlanes);
        }
        let n = planes[0].as_ref().len();
        if n > CHUNK {
            return self.fail(Fault::ChunkLimit);
        }
        for p in planes {
            if p.as_ref().len() != n {
                return self.fail(Fault::InvalidPlanes);
            }
            if p.as_ref().iter().any(|v| !v.finite()) {
                return self.fail(Fault::NonfinitePcm);
            }
        }
        let total = match self.accounting.source_frames.checked_add(n as u64) {
            Some(v) => v,
            None => return self.fail(Fault::ArithmeticLimit),
        };
        if self.config.budget(total, self.phase).is_err() {
            return self.fail(Fault::ArithmeticLimit);
        }
        self.accounting.source_frames = total;
        self.view_start = 0;
        self.view_frames = 0;
        if self.engine.is_none() {
            for (out, src) in self.output.iter_mut().zip(planes) {
                out[..n].copy_from_slice(src.as_ref());
            }
            self.view_frames = n;
            self.select_content()?;
        } else {
            let first = (CHUNK - self.pending).min(n);
            for (dst, src) in self.input.iter_mut().zip(planes) {
                dst[self.pending..self.pending + first].copy_from_slice(&src.as_ref()[..first]);
            }
            self.pending += first;
            if self.pending == CHUNK {
                self.process_engine()?;
                self.select_content()?;
                let rest = n - first;
                for (dst, src) in self.input.iter_mut().zip(planes) {
                    dst[..rest].copy_from_slice(&src.as_ref()[first..]);
                }
                self.pending = rest;
            }
        }
        Ok(self.block())
    }

    /// Call to true EOF after decoder trim/finalize, repeatedly until Block.done.
    /// Zero fill is bounded and counted separately from source presentation.
    pub fn finish(&mut self) -> Result<Block<'_, T>, Fault> {
        self.check()?;
        self.eof = true;
        self.view_start = 0;
        self.view_frames = 0;
        if self.seek_target > self.accounting.source_frames {
            return self.fail(Fault::SeekBeyondExtent);
        }
        if self.done {
            return Ok(self.block());
        }
        let budget = self.budget()?.frames;
        if self.retained == budget {
            self.done = true;
            return Ok(self.block());
        }
        if self.engine.is_none() {
            return self.fail(Fault::InternalInvariant);
        }
        if self.accounting.drain_calls >= MAX_DRAIN_CALLS {
            return self.fail(Fault::DrainLimit);
        }
        let pad = CHUNK - self.pending;
        for p in &mut self.input {
            p[self.pending..].fill(T::zero());
        }
        self.accounting.eof_zero_frames += pad as u64;
        self.accounting.drain_calls += 1;
        self.process_engine()?;
        self.select_content()?;
        self.done = self.retained == budget;
        Ok(self.block())
    }
}

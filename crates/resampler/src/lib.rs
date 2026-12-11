//! Worker-only facade retaining the independently accepted r3/r2 SRC arithmetic.
//! Setup/destruction allocate/free. Streaming/reset borrow fixed typed storage.
#![forbid(unsafe_code)]

#[cfg(not(feature = "qualification"))]
compile_error!("The exact accepted internal constructor must be compiled");

// Historical qualification APIs stay private for audit/reuse. The current
// positioned-output channel ceiling is 18; arithmetic and resource caps remain.
#[allow(dead_code)]
mod accepted;
pub use accepted::{
    Accounting, Admission, Block, CHUNK, Config, FILTER_STATE_LIMIT, Fault, FrameAdvance,
    FramePhase, MAX_CHANNELS, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE, REPLAY_PCM_LIMIT, SCRATCH_LIMIT,
    Scalar, SeekPlan,
};

/// Admission before allocation, using the accepted capacity formula unchanged.
pub fn admit<T: Scalar>(config: Config, phase: FramePhase) -> Result<Admission, Fault> {
    config.budget(0, phase)?;
    let taps = if config.source_rate == config.output_rate {
        0
    } else {
        let (num, den) = phase.parts();
        rubato::fixed_grid::validate(config.source_rate, config.output_rate, num, den, 0, 0)
            .map_err(|_| Fault::HandoffPhaseLimit)?;
        accepted::FilterAttempt::Adjusted.taps(config.source_rate, config.output_rate)
    };
    let width = core::mem::size_of::<T>();
    let output_capacity_frames = if taps == 0 {
        CHUNK
    } else {
        (CHUNK * config.output_rate as usize).div_ceil(config.source_rate as usize) + 10
    };
    let scratch_bytes = config.channels * (CHUNK + output_capacity_frames) * width
        + 2 * config.channels * core::mem::size_of::<Vec<T>>();
    let filter_state_bytes = if taps == 0 {
        0
    } else {
        taps.next_power_of_two() * 256 * width
            + config.channels * (CHUNK + 2 * taps) * width
            + (256 + config.channels) * core::mem::size_of::<Vec<T>>()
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

/// Only the accepted adjusted cubic/256-phase fixed grid can be selected here.
pub struct Core<T: Scalar>(accepted::PlanarCore<T>);
impl<T: Scalar> Core<T> {
    pub fn new(config: Config, phase: FramePhase) -> Result<Self, Fault> {
        admit::<T>(config, phase)?;
        accepted::PlanarCore::experimental(config, phase, accepted::FilterAttempt::Adjusted)
            .map(Self)
    }
    pub fn config(&self) -> Config {
        self.0.config()
    }
    pub fn phase(&self) -> FramePhase {
        self.0.phase()
    }
    pub fn admission(&self) -> Admission {
        self.0.admission()
    }
    pub fn accounting(&self) -> Accounting {
        self.0.accounting()
    }
    pub fn budget(&self) -> Result<FrameAdvance, Fault> {
        self.0.budget()
    }
    pub fn is_identity(&self) -> bool {
        self.0.is_identity()
    }
    pub fn seek_plan(&self, target: u64) -> Result<SeekPlan, Fault> {
        self.0.seek_plan(target)
    }
    pub fn reset_anchored_seek(&mut self, target: u64) -> Result<SeekPlan, Fault> {
        self.0.reset_anchored_seek(target)
    }
    pub fn push<V: AsRef<[T]>>(&mut self, planes: &[V]) -> Result<Block<'_, T>, Fault> {
        self.0.push(planes)
    }
    pub fn finish(&mut self) -> Result<Block<'_, T>, Fault> {
        self.0.finish()
    }
}

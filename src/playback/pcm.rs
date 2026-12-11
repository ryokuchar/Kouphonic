//! Fixed-size reusable PCM ownership across the decoder/render boundary.
//!
//! Two SPSC rings move the same blocks in opposite directions. Only construction
//! and endpoint teardown allocate/free payloads; teardown belongs after render
//! quiescence and worker join. Neither endpoint may be cloned. Render calls have
//! a pool-sized dequeue budget, even if a producer continually publishes stale
//! data. This module supplies no waits: producer backpressure needs the owner's
//! separate cancellation/wakeup mechanism.

use rtrb::{Consumer, Producer, PushError, RingBuffer};

/// Prototype transport ceilings, not total process-memory promises.
pub const MAX_LOOKAHEAD_MS: u32 = 500;
pub const MAX_PCM_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_POOL_BLOCKS: usize = 128;

#[derive(Clone, Copy, Debug)]
pub struct PcmConfig {
    pub sample_rate: u32,
    pub channels: usize,
    pub block_frames: usize,
    pub lookahead_ms: u32,
    pub frame_cap: usize,
    pub byte_cap: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcmConfigError {
    InvalidFormat,
    InvalidBounds,
    Overflow,
    NoCompleteBlock,
}

/// Payload accounting covers every queued, producer-held and consumer-held block.
/// Ring dev/storage/control structs and output/native staging are separate costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolLimits {
    pub blocks: usize,
    pub block_frames: usize,
    pub channels: usize,
    pub capacity_frames: usize,
    pub pcm_bytes: usize,
    pub ring_slot_bytes: usize,
}

#[derive(Debug)]
struct Block {
    samples: Box<[f32]>,
    frames: usize,
    generation: u64,
    source_frame: u64,
}

#[derive(Debug)]
pub struct PcmProducer {
    ready: Producer<Block>,
    recycled: Consumer<Block>,
    held: Option<Block>,
    prepared: Option<usize>,
    #[cfg(test)]
    pub(crate) fail_commit: bool,
    limits: PoolLimits,
    #[cfg(test)]
    pub(crate) publication_gate: std::sync::Arc<super::test_hooks::Gate>,
}

#[derive(Debug)]
pub struct PcmConsumer {
    ready: Consumer<Block>,
    recycled: Producer<Block>,
    current: Option<Block>,
    offset_frames: usize,
    limits: PoolLimits,
    generation: Option<u64>,
    consumed_frames: u64,
    source_frame_end: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError<E> {
    Full,
    Fill(E),
    InvalidFrames,
    NonFiniteSample,
    PositionOverflow,
    TransportInvariant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitError {
    NoPreparedBlock,
    TransportInvariant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderReport {
    pub content_frames: usize,
    pub silent_frames: usize,
    pub discarded_frames: usize,
    pub source_frame_end: Option<u64>,
    pub invalid_output: bool,
}

/// Allocate the entire reusable payload before any render service begins.
pub fn transport(config: PcmConfig) -> Result<(PcmProducer, PcmConsumer), PcmConfigError> {
    if config.sample_rate == 0 || config.channels == 0 || config.channels > 8 {
        return Err(PcmConfigError::InvalidFormat);
    }
    if config.block_frames == 0
        || config.lookahead_ms == 0
        || config.lookahead_ms > MAX_LOOKAHEAD_MS
        || config.frame_cap == 0
        || config.byte_cap == 0
        || config.byte_cap > MAX_PCM_BYTES
    {
        return Err(PcmConfigError::InvalidBounds);
    }
    let frame_bytes = config
        .channels
        .checked_mul(size_of::<f32>())
        .ok_or(PcmConfigError::Overflow)?;
    let duration_frames = u64::from(config.sample_rate) * u64::from(config.lookahead_ms) / 1000;
    let duration_frames = usize::try_from(duration_frames).map_err(|_| PcmConfigError::Overflow)?;
    let frames = config
        .frame_cap
        .min(duration_frames)
        .min(config.byte_cap / frame_bytes);
    let blocks = (frames / config.block_frames).min(MAX_POOL_BLOCKS);
    if blocks == 0 {
        return Err(PcmConfigError::NoCompleteBlock);
    }
    let capacity_frames = blocks * config.block_frames;
    let pcm_bytes = capacity_frames * frame_bytes;
    let samples = config
        .block_frames
        .checked_mul(config.channels)
        .ok_or(PcmConfigError::Overflow)?;
    let limits = PoolLimits {
        blocks,
        block_frames: config.block_frames,
        channels: config.channels,
        capacity_frames,
        pcm_bytes,
        ring_slot_bytes: 2 * blocks * size_of::<Block>(),
    };
    let (ready_tx, ready_rx) = RingBuffer::new(blocks);
    let (mut recycled_tx, recycled_rx) = RingBuffer::new(blocks);
    for _ in 0..blocks {
        let block = Block {
            samples: vec![0.0; samples].into_boxed_slice(),
            frames: 0,
            generation: 0,
            source_frame: 0,
        };
        // Exactly `blocks` initial writes to an empty `blocks`-capacity ring.
        recycled_tx.push(block).expect("initial pool capacity");
    }
    Ok((
        PcmProducer {
            ready: ready_tx,
            recycled: recycled_rx,
            held: None,
            prepared: None,
            #[cfg(test)]
            fail_commit: false,
            limits,
            #[cfg(test)]
            publication_gate: std::sync::Arc::new(super::test_hooks::Gate::default()),
        },
        PcmConsumer {
            ready: ready_rx,
            recycled: recycled_tx,
            current: None,
            offset_frames: 0,
            limits,
            generation: None,
            consumed_frames: 0,
            source_frame_end: None,
        },
    ))
}

impl PcmProducer {
    pub fn limits(&self) -> PoolLimits {
        self.limits
    }

    /// Call `fill` only after obtaining a slot. Its result is interleaved frames,
    /// not samples. Errors/zero frames retain the slot for subsequent work.
    pub fn try_write<E>(
        &mut self,
        generation: u64,
        source_frame: u64,
        fill: impl FnOnce(&mut [f32]) -> Result<usize, E>,
    ) -> Result<usize, WriteError<E>> {
        let frames = self.prepare(source_frame, fill)?;
        if frames == 0 {
            return Ok(0);
        }
        self.commit_prepared(generation).map_err(|_| {
            self.abort_prepared();
            WriteError::TransportInvariant
        })
    }

    /// Reserve/fill/validate without publishing. The owning worker subsequently
    /// commits under its command-admission lock or aborts superseded work.
    pub fn prepare<E>(
        &mut self,
        source_frame: u64,
        fill: impl FnOnce(&mut [f32]) -> Result<usize, E>,
    ) -> Result<usize, WriteError<E>> {
        if self.prepared.is_some() {
            return Err(WriteError::TransportInvariant);
        }
        if self.held.is_none() {
            self.held = Some(self.recycled.pop().map_err(|_| WriteError::Full)?);
        }
        let block = self.held.as_mut().expect("reserved block");
        let frames = fill(&mut block.samples).map_err(WriteError::Fill)?;
        if frames > self.limits.block_frames {
            return Err(WriteError::InvalidFrames);
        }
        if frames == 0 {
            return Ok(0);
        }
        if source_frame.checked_add(frames as u64).is_none() {
            return Err(WriteError::PositionOverflow);
        }
        if block.samples[..frames * self.limits.channels]
            .iter()
            .any(|sample| !sample.is_finite())
        {
            return Err(WriteError::NonFiniteSample);
        }
        block.frames = frames;
        block.source_frame = source_frame;
        self.prepared = Some(frames);
        #[cfg(test)]
        self.publication_gate.pass();
        Ok(frames)
    }

    /// Only fixed metadata and the SPSC release belong in admission's critical
    /// section. Validation and fill have already completed on this producer.
    pub fn commit_prepared(&mut self, generation: u64) -> Result<usize, CommitError> {
        let frames = self.prepared.ok_or(CommitError::NoPreparedBlock)?;
        let mut block = self.held.take().ok_or(CommitError::TransportInvariant)?;
        block.generation = generation;
        #[cfg(test)]
        let publication = if std::mem::take(&mut self.fail_commit) {
            Err(PushError::Full(block))
        } else {
            self.ready.push(block)
        };
        #[cfg(not(test))]
        let publication = self.ready.push(block);
        match publication {
            Ok(()) => {
                self.prepared = None;
                Ok(frames)
            }
            Err(PushError::Full(block)) => {
                // Owning one of N blocks implies ready has at most N-1. Retain
                // ownership even if this invariant is ever violated.
                self.held = Some(block);
                Err(CommitError::TransportInvariant)
            }
        }
    }

    /// Reuse the producer-held allocation; unpublished PCM never reaches ready.
    pub fn abort_prepared(&mut self) {
        self.prepared = None;
        if let Some(block) = self.held.as_mut() {
            block.frames = 0;
        }
    }
}

impl PcmConsumer {
    /// Reclaim late old publications during silent Opening service. Matching
    /// PCM stays consumer-owned until activation, including with a one-block
    /// pool. A pool-sized budget prevents an unbounded stale drain.
    pub fn discard_stale(&mut self, generation: u64) -> usize {
        let mut discarded = 0;
        for _ in 0..self.limits.blocks {
            if self.current.is_none() {
                self.current = self.ready.pop().ok();
            }
            let Some(block) = self.current.as_ref() else {
                break;
            };
            if block.generation == generation {
                break;
            }
            discarded += block.frames - self.offset_frames;
            if !self.return_current() {
                break;
            }
        }
        discarded
    }
    pub fn limits(&self) -> PoolLimits {
        self.limits
    }

    /// Includes the currently partially consumed block. Call after observing
    /// producer EOF with Acquire ordering; this alone is not device-padding EOF.
    pub fn is_empty(&self) -> bool {
        self.current.is_none() && self.ready.is_empty()
    }

    pub fn consumed_frames(&self) -> u64 {
        self.consumed_frames
    }

    pub fn source_frame_end(&self) -> Option<u64> {
        self.source_frame_end
    }

    fn return_current(&mut self) -> bool {
        if let Some(block) = self.current.take()
            && let Err(PushError::Full(block)) = self.recycled.push(block)
        {
            // The pool has N blocks and this thread owns one, so the N-capacity
            // recycle ring cannot be full. Never free PCM on a render failure.
            self.current = Some(block);
            return false;
        }
        self.offset_frames = 0;
        true
    }

    /// Recycle at most one full pool, including a partial current block.
    /// The output owner must quiesce the old producer/generation before treating
    /// this as a flush barrier; concurrent publications can follow the call.
    pub fn discard_all(&mut self) -> usize {
        let mut discarded = 0;
        for _ in 0..self.limits.blocks {
            if self.current.is_none() {
                self.current = self.ready.pop().ok();
            }
            let Some(block) = self.current.as_ref() else {
                break;
            };
            discarded += block.frames - self.offset_frames;
            if !self.return_current() {
                break;
            }
        }
        discarded
    }

    /// Fill silence first, then consume only matching-generation PCM. Gain is
    /// app-local, clamped to 0..=1; nonfinite gain becomes mute. A non-frame-aligned
    /// output is silenced and rejected without consuming PCM. No heap operations,
    /// waits, locks, I/O or logging occur here or in stale-block recycling.
    pub fn render_into(&mut self, output: &mut [f32], generation: u64, gain: f32) -> RenderReport {
        output.fill(0.0);
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.consumed_frames = 0;
            self.source_frame_end = None;
        }
        let requested = output.len() / self.limits.channels;
        let mut report = RenderReport {
            silent_frames: requested,
            source_frame_end: self.source_frame_end,
            ..RenderReport::default()
        };
        if !output.len().is_multiple_of(self.limits.channels) {
            report.invalid_output = true;
            return report;
        }
        let gain = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut dequeued = 0;
        while report.content_frames < requested {
            if self.current.is_none() {
                if dequeued == self.limits.blocks {
                    break;
                }
                self.current = self.ready.pop().ok();
                dequeued += 1;
            }
            let Some(block) = self.current.as_ref() else {
                break;
            };
            if self.offset_frames == block.frames || block.generation != generation {
                report.discarded_frames += block.frames - self.offset_frames;
                if !self.return_current() {
                    break;
                }
                continue;
            }
            let copied = (requested - report.content_frames).min(block.frames - self.offset_frames);
            let source = self.offset_frames * self.limits.channels;
            let destination = report.content_frames * self.limits.channels;
            let samples = copied * self.limits.channels;
            for (out, &input) in output[destination..destination + samples]
                .iter_mut()
                .zip(&block.samples[source..source + samples])
            {
                *out = input * gain;
            }
            self.offset_frames += copied;
            report.content_frames += copied;
            self.consumed_frames = self.consumed_frames.saturating_add(copied as u64);
            self.source_frame_end = Some(block.source_frame + self.offset_frames as u64);
            if self.offset_frames == block.frames && !self.return_current() {
                break;
            }
        }
        report.silent_frames = requested - report.content_frames;
        report.source_frame_end = self.source_frame_end;
        report
    }
}

#[cfg(test)]
#[path = "pcm_tests.rs"]
mod tests;

#[cfg(test)]
pub(crate) fn assert_no_heap<T>(operation: impl FnOnce() -> T) -> T {
    tests::no_heap_events(operation)
}

//! Reusable converted-byte transport and a physical-to-content clock ledger.
//!
//! Construction/teardown own every allocation. Active service uses two SPSC
//! rings and atomics without waits, logging or payload allocation/free. Owners
//! must quiesce render and join the converter before dropping either endpoint.

use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

pub const MAX_BLOCKS: usize = 8;
pub const MAX_BLOCK_FRAMES: usize = 8192;
pub const MAX_BLOCK_BYTES: usize = MAX_BLOCK_FRAMES * 8 * 4;
pub const MAX_LOOKAHEAD_MS: usize = 500;
pub const CLOCK_INTERVALS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceTransportConfig {
    pub sample_rate: u32,
    pub block_align: usize,
    pub blocks: usize,
    pub block_frames: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    InvalidFormat,
    InvalidBounds,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolLimits {
    pub blocks: usize,
    pub block_frames: usize,
    pub block_align: usize,
    pub frame_cap: usize,
    pub pcm_bytes: usize,
    pub ring_slot_bytes: usize,
}

#[derive(Debug)]
struct Block {
    bytes: Box<[u8]>,
    frames: usize,
    generation: u64,
    device_generation: u64,
    block_align: usize,
}

#[derive(Debug)]
struct Accounting {
    outstanding: AtomicUsize,
    frame_cap: AtomicUsize,
    block_align: AtomicUsize,
}

#[derive(Debug)]
pub struct DeviceProducer {
    ready: Producer<Block>,
    recycled: Consumer<Block>,
    held: Option<Block>,
    prepared: Option<usize>,
    #[cfg(test)]
    pub(crate) fail_commit: bool,
    limits: PoolLimits,
    accounting: Arc<Accounting>,
    #[cfg(test)]
    pub(crate) publication_gate: Arc<super::test_hooks::Gate>,
}

#[derive(Debug)]
pub struct DeviceConsumer {
    ready: Consumer<Block>,
    recycled: Producer<Block>,
    current: Option<Block>,
    offset_frames: usize,
    limits: PoolLimits,
    accounting: Arc<Accounting>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError<E> {
    Full,
    Fill(E),
    InvalidFrames,
    InvalidBytes,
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
    pub invalid_output: bool,
    pub transport_invariant: bool,
}

/// The default fixed pool retains 2 MiB even for smaller negotiated formats.
pub fn transport(
    sample_rate: u32,
    block_align: usize,
) -> Result<(DeviceProducer, DeviceConsumer), ConfigError> {
    transport_with_config(DeviceTransportConfig {
        sample_rate,
        block_align,
        blocks: MAX_BLOCKS,
        block_frames: MAX_BLOCK_FRAMES,
    })
}

/// The global frame cap includes partial current blocks, and is stronger than
/// independent per-generation caps: stale PCM cannot increase lookahead.
pub fn transport_with_config(
    config: DeviceTransportConfig,
) -> Result<(DeviceProducer, DeviceConsumer), ConfigError> {
    if !(8000..=384_000).contains(&config.sample_rate) || !(1..=32).contains(&config.block_align) {
        return Err(ConfigError::InvalidFormat);
    }
    if !(1..=MAX_BLOCKS).contains(&config.blocks)
        || !(1..=MAX_BLOCK_FRAMES).contains(&config.block_frames)
    {
        return Err(ConfigError::InvalidBounds);
    }
    let limits = PoolLimits {
        blocks: config.blocks,
        block_frames: config.block_frames,
        block_align: config.block_align,
        frame_cap: config.sample_rate as usize * MAX_LOOKAHEAD_MS / 1000,
        pcm_bytes: config.blocks * MAX_BLOCK_BYTES,
        ring_slot_bytes: 2 * config.blocks * size_of::<Block>(),
    };
    let (ready_tx, ready_rx) = RingBuffer::new(config.blocks);
    let (mut recycle_tx, recycle_rx) = RingBuffer::new(config.blocks);
    for _ in 0..config.blocks {
        recycle_tx
            .push(Block {
                bytes: vec![0; MAX_BLOCK_BYTES].into_boxed_slice(),
                frames: 0,
                generation: 0,
                device_generation: 0,
                block_align: config.block_align,
            })
            .expect("initial fixed pool capacity");
    }
    let accounting = Arc::new(Accounting {
        outstanding: AtomicUsize::new(0),
        frame_cap: AtomicUsize::new(limits.frame_cap),
        block_align: AtomicUsize::new(limits.block_align),
    });
    Ok((
        DeviceProducer {
            ready: ready_tx,
            recycled: recycle_rx,
            held: None,
            prepared: None,
            #[cfg(test)]
            fail_commit: false,
            limits,
            accounting: Arc::clone(&accounting),
            #[cfg(test)]
            publication_gate: Arc::new(super::test_hooks::Gate::default()),
        },
        DeviceConsumer {
            ready: ready_rx,
            recycled: recycle_tx,
            current: None,
            offset_frames: 0,
            limits,
            accounting,
        },
    ))
}

impl DeviceProducer {
    pub fn limits(&self) -> PoolLimits {
        self.limits
    }
    pub fn outstanding_frames(&self) -> usize {
        self.accounting.outstanding.load(Ordering::Acquire) + self.prepared.unwrap_or(0)
    }

    /// Only the converter owner reconfigures, after its old work is quiescent.
    /// Busy means render still owns old bytes; recycle them before retrying.
    /// Prepared unpublished frames remain reserved until commit or abort.
    /// Empty producer-held storage is reusable after old frames are retired.
    pub fn configure(&mut self, sample_rate: u32, block_align: usize) -> Result<(), ConfigError> {
        if !(8000..=384_000).contains(&sample_rate) || !(1..=32).contains(&block_align) {
            return Err(ConfigError::InvalidFormat);
        }
        if self.outstanding_frames() != 0 {
            return Err(ConfigError::Busy);
        }
        self.limits.block_align = block_align;
        self.limits.frame_cap = sample_rate as usize * MAX_LOOKAHEAD_MS / 1000;
        self.accounting
            .block_align
            .store(block_align, Ordering::Release);
        self.accounting
            .frame_cap
            .store(self.limits.frame_cap, Ordering::Release);
        Ok(())
    }

    /// Reserve a reusable slot before materializing bytes. `fill` sees only the
    /// remaining frame budget, rounded to complete negotiated frames. Failure
    /// retains ownership; callers never lose already-produced data to Full.
    pub fn try_write<E>(
        &mut self,
        generation: u64,
        device_generation: u64,
        fill: impl FnOnce(&mut [u8]) -> Result<(usize, usize), E>,
    ) -> Result<usize, WriteError<E>> {
        let frames = self.prepare(fill)?;
        if frames == 0 {
            return Ok(0);
        }
        self.commit_prepared(generation, device_generation)
            .map_err(|_| {
                self.abort_prepared();
                WriteError::TransportInvariant
            })
    }

    /// Reserve bounded storage before fill, without publishing to render.
    pub fn prepare<E>(
        &mut self,
        fill: impl FnOnce(&mut [u8]) -> Result<(usize, usize), E>,
    ) -> Result<usize, WriteError<E>> {
        if self.prepared.is_some() {
            return Err(WriteError::TransportInvariant);
        }
        let available = self
            .limits
            .frame_cap
            .saturating_sub(self.outstanding_frames());
        if available == 0 {
            return Err(WriteError::Full);
        }
        if self.held.is_none() {
            self.held = Some(self.recycled.pop().map_err(|_| WriteError::Full)?);
        }
        let max_frames = available.min(self.limits.block_frames);
        let block = self.held.as_mut().expect("reserved byte block");
        let (frames, bytes) = fill(&mut block.bytes[..max_frames * self.limits.block_align])
            .map_err(WriteError::Fill)?;
        if frames > max_frames {
            return Err(WriteError::InvalidFrames);
        }
        if bytes != frames * self.limits.block_align {
            return Err(WriteError::InvalidBytes);
        }
        if frames == 0 {
            return Ok(0);
        }
        block.frames = frames;
        block.block_align = self.limits.block_align;
        self.prepared = Some(frames);
        #[cfg(test)]
        self.publication_gate.pass();
        Ok(frames)
    }

    pub fn commit_prepared(
        &mut self,
        generation: u64,
        device_generation: u64,
    ) -> Result<usize, CommitError> {
        let frames = self.prepared.ok_or(CommitError::NoPreparedBlock)?;
        let mut block = self.held.take().ok_or(CommitError::TransportInvariant)?;
        block.generation = generation;
        block.device_generation = device_generation;
        // Publish accounting before the ring's release; consumption cannot
        // subtract a frame until it observes the corresponding ready block.
        self.accounting
            .outstanding
            .fetch_add(frames, Ordering::AcqRel);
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
                self.accounting
                    .outstanding
                    .fetch_sub(frames, Ordering::AcqRel);
                self.held = Some(block);
                Err(CommitError::TransportInvariant)
            }
        }
    }

    /// Release the unpublished frame reservation while retaining its allocation.
    pub fn abort_prepared(&mut self) {
        self.prepared = None;
        if let Some(block) = self.held.as_mut() {
            block.frames = 0;
        }
    }
}

impl DeviceConsumer {
    pub fn limits(&self) -> PoolLimits {
        PoolLimits {
            block_align: self.accounting.block_align.load(Ordering::Acquire),
            frame_cap: self.accounting.frame_cap.load(Ordering::Acquire),
            ..self.limits
        }
    }
    pub fn outstanding_frames(&self) -> usize {
        self.accounting.outstanding.load(Ordering::Acquire)
    }

    /// Observe after converter EOF with Acquire ordering. Device padding/drain
    /// is separate; an empty transport alone does not complete playback EOF.
    pub fn is_empty(&self) -> bool {
        self.current.is_none() && self.ready.is_empty()
    }

    fn recycle(&mut self) -> bool {
        if let Some(block) = self.current.take()
            && let Err(PushError::Full(block)) = self.recycled.push(block)
        {
            self.current = Some(block);
            return false;
        }
        self.offset_frames = 0;
        true
    }

    fn discard_current(&mut self) -> (usize, bool) {
        let frames = self
            .current
            .as_ref()
            .map_or(0, |b| b.frames - self.offset_frames);
        self.accounting
            .outstanding
            .fetch_sub(frames, Ordering::AcqRel);
        // Mark every frame retired before recycling, including invariant errors.
        if let Some(block) = self.current.as_ref() {
            self.offset_frames = block.frames;
        }
        (frames, self.recycle())
    }

    /// Late old publications are reclaimed with a pool-sized pop budget. A
    /// matching current block stays held, even for the one-block minimum pool.
    pub fn discard_stale(&mut self, generation: u64, device_generation: u64) -> usize {
        self.discard_matching(|block| {
            block.generation != generation || block.device_generation != device_generation
        })
    }

    /// Flush only after quiescing the old producer; concurrent late publication
    /// is possible otherwise. Always bounded by the physical pool size.
    pub fn discard_all(&mut self) -> usize {
        self.discard_matching(|_| true)
    }

    fn discard_matching(&mut self, should_discard: impl Fn(&Block) -> bool) -> usize {
        let mut discarded = 0;
        for _ in 0..self.limits.blocks {
            if self.current.is_none() {
                self.current = self.ready.pop().ok();
            }
            let Some(block) = self.current.as_ref() else {
                break;
            };
            if !should_discard(block) {
                break;
            }
            let (frames, recycled) = self.discard_current();
            discarded += frames;
            if !recycled {
                break;
            }
        }
        discarded
    }

    /// Copy matching bytes contiguously, then zero only the silent suffix. Thus
    /// each report is a content prefix followed by a silence suffix, suitable
    /// for ClockLedger::append. Invalid shape consumes no PCM. Extra output
    /// bytes are rejected rather than silently ignored.
    pub fn copy_into(
        &mut self,
        output: &mut [u8],
        requested_frames: usize,
        block_align: usize,
        generation: u64,
        device_generation: u64,
    ) -> RenderReport {
        let mut report = RenderReport {
            silent_frames: requested_frames,
            ..RenderReport::default()
        };
        if block_align != self.accounting.block_align.load(Ordering::Acquire)
            || requested_frames.checked_mul(block_align) != Some(output.len())
        {
            output.fill(0);
            report.invalid_output = true;
            return report;
        }
        let mut dequeued = 0;
        while report.content_frames < requested_frames {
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
            if block.generation != generation
                || block.device_generation != device_generation
                || self.offset_frames == block.frames
            {
                let (discarded, recycled) = self.discard_current();
                report.discarded_frames += discarded;
                if !recycled {
                    report.transport_invariant = true;
                    break;
                }
                continue;
            }
            if block.block_align != block_align {
                report.transport_invariant = true;
                break;
            }
            let frames =
                (requested_frames - report.content_frames).min(block.frames - self.offset_frames);
            let source = self.offset_frames * block_align;
            let destination = report.content_frames * block_align;
            let bytes = frames * block_align;
            output[destination..destination + bytes]
                .copy_from_slice(&block.bytes[source..source + bytes]);
            self.offset_frames += frames;
            report.content_frames += frames;
            self.accounting
                .outstanding
                .fetch_sub(frames, Ordering::AcqRel);
            if self.offset_frames == block.frames && !self.recycle() {
                report.transport_invariant = true;
                break;
            }
        }
        output[report.content_frames * block_align..].fill(0);
        report.silent_frames = requested_frames - report.content_frames;
        report
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Interval {
    physical_start: u64,
    physical_end: u64,
    content_start: u64,
    content: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerError {
    InvalidFrames,
    Overflow,
    Full,
    ClockRegression,
    ClockAhead,
}

/// Fixed physical submitted-frame intervals; retired content is scalar. The
/// caller supplies a device-clock/padding position with the same frame origin.
/// Each ledger belongs to one source/device generation and resets at a fence.
#[derive(Debug)]
pub struct ClockLedger {
    intervals: [Interval; CLOCK_INTERVALS],
    head: usize,
    len: usize,
    submitted: u64,
    content_submitted: u64,
    physical_consumed: u64,
    content_consumed: u64,
}

impl Default for ClockLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockLedger {
    pub const fn new() -> Self {
        Self {
            intervals: [Interval {
                physical_start: 0,
                physical_end: 0,
                content_start: 0,
                content: false,
            }; CLOCK_INTERVALS],
            head: 0,
            len: 0,
            submitted: 0,
            content_submitted: 0,
            physical_consumed: 0,
            content_consumed: 0,
        }
    }
    pub fn submitted_frames(&self) -> u64 {
        self.submitted
    }
    pub fn content_frames(&self) -> u64 {
        self.content_submitted
    }
    pub fn consumed_content_frames(&self) -> u64 {
        self.content_consumed
    }
    pub fn interval_count(&self) -> usize {
        self.len
    }
    pub fn is_drained(&self) -> bool {
        self.physical_consumed == self.submitted
    }

    /// Append a content prefix and optional starvation suffix. Check capacity
    /// and arithmetic before mutation, so Full never partially commits output.
    pub fn append(
        &mut self,
        content_frames: usize,
        total_frames: usize,
    ) -> Result<(), LedgerError> {
        if content_frames > total_frames {
            return Err(LedgerError::InvalidFrames);
        }
        let end = self
            .submitted
            .checked_add(total_frames as u64)
            .ok_or(LedgerError::Overflow)?;
        let content_end = self
            .content_submitted
            .checked_add(content_frames as u64)
            .ok_or(LedgerError::Overflow)?;
        let silence = total_frames - content_frames;
        let mut added = usize::from(content_frames > 0) + usize::from(silence > 0);
        let first_content = content_frames > 0;
        if added > 0
            && self.len > 0
            && self.intervals[(self.head + self.len - 1) % CLOCK_INTERVALS].content == first_content
        {
            added -= 1;
        }
        if self.len + added > CLOCK_INTERVALS {
            return Err(LedgerError::Full);
        }
        if content_frames > 0 {
            self.push_interval(content_frames as u64, true);
        }
        if silence > 0 {
            self.push_interval(silence as u64, false);
        }
        self.submitted = end;
        self.content_submitted = content_end;
        Ok(())
    }

    fn push_interval(&mut self, frames: u64, content: bool) {
        // During append these scalars advance together so the second interval
        // begins exactly after the first; preflight already checked arithmetic.
        if self.len > 0 {
            let last = &mut self.intervals[(self.head + self.len - 1) % CLOCK_INTERVALS];
            if last.content == content {
                last.physical_end += frames;
                self.submitted += frames;
                if content {
                    self.content_submitted += frames;
                }
                return;
            }
        }
        self.intervals[(self.head + self.len) % CLOCK_INTERVALS] = Interval {
            physical_start: self.submitted,
            physical_end: self.submitted + frames,
            content_start: self.content_submitted,
            content,
        };
        self.len += 1;
        self.submitted += frames;
        if content {
            self.content_submitted += frames;
        }
    }

    /// Physical consumption is monotonic and cannot exceed released/submitted
    /// frames. A silence interval contributes zero regardless of device time.
    pub fn consumed(&mut self, physical_frames: u64) -> Result<u64, LedgerError> {
        if physical_frames < self.physical_consumed {
            return Err(LedgerError::ClockRegression);
        }
        if physical_frames > self.submitted {
            return Err(LedgerError::ClockAhead);
        }
        while self.len > 0 {
            let interval = self.intervals[self.head];
            if physical_frames < interval.physical_end {
                self.content_consumed = interval.content_start
                    + if interval.content {
                        physical_frames.saturating_sub(interval.physical_start)
                    } else {
                        0
                    };
                break;
            }
            self.content_consumed = interval.content_start
                + if interval.content {
                    interval.physical_end - interval.physical_start
                } else {
                    0
                };
            self.head = (self.head + 1) % CLOCK_INTERVALS;
            self.len -= 1;
        }
        self.physical_consumed = physical_frames;
        Ok(self.content_consumed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(blocks: usize, block_frames: usize) -> DeviceTransportConfig {
        DeviceTransportConfig {
            sample_rate: 8000,
            block_align: 4,
            blocks,
            block_frames,
        }
    }
    fn write(
        tx: &mut DeviceProducer,
        generation: u64,
        device_generation: u64,
        frames: usize,
        byte: u8,
    ) {
        assert_eq!(
            tx.try_write::<()>(generation, device_generation, |out| {
                out[..frames * 4].fill(byte);
                Ok((frames, frames * 4))
            }),
            Ok(frames)
        );
    }

    #[test]
    fn fixed_payload_and_frame_bounds_are_independent() {
        let (mut tx, mut rx) = transport(8000, 32).unwrap();
        assert_eq!(tx.limits().pcm_bytes, 2 * 1024 * 1024);
        assert_eq!(tx.limits().frame_cap, 4000);
        assert_eq!(
            tx.try_write::<()>(1, 2, |out| {
                assert_eq!(out.len(), 4000 * 32);
                Ok((4000, out.len()))
            }),
            Ok(4000)
        );
        assert_eq!(
            tx.try_write::<()>(1, 2, |_| panic!("full must not fill")),
            Err(WriteError::Full)
        );
        let mut out = [0; 32];
        assert_eq!(rx.copy_into(&mut out, 1, 32, 1, 2).content_frames, 1);
        assert_eq!(
            tx.try_write::<()>(1, 2, |out| {
                assert_eq!(out.len(), 32);
                Ok((1, 32))
            }),
            Ok(1)
        );
        assert_eq!(rx.outstanding_frames(), 4000);
        assert_eq!(rx.discard_all(), 4000);
        assert_eq!(tx.outstanding_frames(), 0);
    }

    #[test]
    fn minimum_pool_matching_data_survives_silent_service_and_recycles() {
        let (mut tx, mut rx) = transport_with_config(config(1, 4)).unwrap();
        for _ in 0..64 {
            write(&mut tx, 7, 9, 4, 23);
            assert_eq!(rx.discard_stale(7, 9), 0);
            assert!(!rx.is_empty());
            assert_eq!(
                tx.try_write::<()>(7, 9, |_| panic!("minimum pool full")),
                Err(WriteError::Full)
            );
            let mut out = [0xa5; 24];
            let report = super::super::pcm::assert_no_heap(|| rx.copy_into(&mut out, 6, 4, 7, 9));
            assert_eq!((report.content_frames, report.silent_frames), (4, 2));
            assert_eq!(&out[..16], &[23; 16]);
            assert_eq!(&out[16..], &[0; 8]);
            assert!(rx.is_empty());
            assert_eq!(tx.outstanding_frames(), 0);
        }
    }

    #[test]
    fn sentinel_output_is_initialized_for_exact_partial_silent_and_stale_copies() {
        let (mut tx, mut rx) = transport_with_config(config(2, 4)).unwrap();
        write(&mut tx, 7, 9, 4, 23);
        let mut exact = [0xa5; 8];
        let report = super::super::pcm::assert_no_heap(|| rx.copy_into(&mut exact, 2, 4, 7, 9));
        assert_eq!(
            report,
            RenderReport {
                content_frames: 2,
                ..RenderReport::default()
            }
        );
        assert_eq!(exact, [23; 8]);
        assert_eq!(tx.outstanding_frames(), 2);

        write(&mut tx, 7, 9, 1, 41);
        let mut partial = [0xa5; 16];
        let report = super::super::pcm::assert_no_heap(|| rx.copy_into(&mut partial, 4, 4, 7, 9));
        assert_eq!((report.content_frames, report.silent_frames), (3, 1));
        assert!(!report.invalid_output && !report.transport_invariant);
        assert_eq!(&partial[..8], &[23; 8]);
        assert_eq!(&partial[8..12], &[41; 4]);
        assert_eq!(&partial[12..], &[0; 4]);
        assert_eq!(tx.outstanding_frames(), 0);

        partial.fill(0xa5);
        let report = super::super::pcm::assert_no_heap(|| rx.copy_into(&mut partial, 4, 4, 7, 9));
        assert_eq!((report.content_frames, report.silent_frames), (0, 4));
        assert_eq!(partial, [0; 16]);
        write(&mut tx, 6, 9, 1, 99);
        partial.fill(0xa5);
        let report = rx.copy_into(&mut partial, 4, 4, 7, 9);
        assert_eq!(
            (
                report.content_frames,
                report.silent_frames,
                report.discarded_frames
            ),
            (0, 4, 1)
        );
        assert_eq!(partial, [0; 16]);
        assert_eq!(tx.outstanding_frames(), 0);
    }

    #[test]
    fn invalid_copy_shapes_clear_every_byte_without_consuming_pcm() {
        let (mut tx, mut rx) = transport_with_config(config(1, 4)).unwrap();
        write(&mut tx, 1, 1, 4, 11);
        for (frames, align) in [(1, 4), (2, 0), (4, 2), (usize::MAX, 4), (0, 4)] {
            let mut output = [0xa5; 8];
            let report = rx.copy_into(&mut output, frames, align, 1, 1);
            assert!(report.invalid_output);
            assert_eq!((report.content_frames, report.silent_frames), (0, frames));
            assert_eq!(output, [0; 8]);
            assert_eq!(tx.outstanding_frames(), 4);
        }
        let report = rx.copy_into(&mut [], 0, 4, 1, 1);
        assert_eq!(report, RenderReport::default());
        assert_eq!(tx.outstanding_frames(), 4);
    }

    #[test]
    fn invariant_after_content_initializes_suffix_and_preserves_report_and_budget() {
        let (mut tx, mut rx) = transport_with_config(config(2, 4)).unwrap();
        write(&mut tx, 1, 1, 1, 17);
        tx.prepare::<()>(|out| {
            out[..4].fill(99);
            Ok((1, 4))
        })
        .unwrap();
        // Inject a format correspondence violation after ordinary admission.
        tx.held.as_mut().unwrap().block_align = 8;
        tx.commit_prepared(1, 1).unwrap();
        let mut output = [0xa5; 12];
        let report = super::super::pcm::assert_no_heap(|| rx.copy_into(&mut output, 3, 4, 1, 1));
        assert!(report.transport_invariant);
        assert!(!report.invalid_output);
        assert_eq!((report.content_frames, report.silent_frames), (1, 2));
        assert_eq!(&output[..4], &[17; 4]);
        assert_eq!(&output[4..], &[0; 8]);
        assert_eq!(tx.outstanding_frames(), 1);
        assert_eq!(rx.discard_all(), 1);
        assert_eq!(tx.outstanding_frames(), 0);
    }

    #[test]
    fn source_and_device_generations_reject_old_pcm_and_preserve_budget() {
        let (mut tx, mut rx) = transport_with_config(config(4, 4)).unwrap();
        write(&mut tx, 1, 2, 4, 10);
        write(&mut tx, 3, 2, 4, 20);
        write(&mut tx, 3, 4, 4, 30);
        assert_eq!(rx.discard_stale(3, 4), 8);
        let mut out = [0; 8];
        assert_eq!(rx.copy_into(&mut out, 2, 4, 3, 4).content_frames, 2);
        assert_eq!(out, [30; 8]);
        assert_eq!(rx.outstanding_frames(), 2);
        write(&mut tx, 3, 2, 4, 40); // Late device-generation publication.
        assert_eq!(rx.discard_stale(5, 6), 6);
        assert!(rx.is_empty());
        assert_eq!(rx.outstanding_frames(), 0);
        write(&mut tx, 5, 6, 4, 50);
        let report = rx.copy_into(&mut out, 2, 4, 5, 6);
        assert_eq!(report.content_frames, 2);
        assert_eq!(out, [50; 8]);
    }

    #[test]
    fn fill_failure_invalid_shapes_and_zero_retain_only_one_slot() {
        let (mut tx, mut rx) = transport_with_config(config(1, 4)).unwrap();
        assert_eq!(
            tx.try_write::<u8>(1, 1, |_| Err(9)),
            Err(WriteError::Fill(9))
        );
        assert_eq!(
            tx.try_write::<()>(1, 1, |_| Ok((5, 20))),
            Err(WriteError::InvalidFrames)
        );
        assert_eq!(
            tx.try_write::<()>(1, 1, |_| Ok((1, 3))),
            Err(WriteError::InvalidBytes)
        );
        assert_eq!(tx.try_write::<()>(1, 1, |_| Ok((0, 0))), Ok(0));
        assert_eq!(tx.outstanding_frames(), 0);
        write(&mut tx, 1, 1, 4, 11);
        let mut wrong = [8; 5];
        assert!(rx.copy_into(&mut wrong, 1, 4, 1, 1).invalid_output);
        assert_eq!(wrong, [0; 5]);
        assert_eq!(rx.outstanding_frames(), 4);
        let mut wrong_align = [8; 8];
        assert!(rx.copy_into(&mut wrong_align, 4, 2, 1, 1).invalid_output);
        assert_eq!(rx.discard_all(), 4);
        write(&mut tx, 2, 2, 1, 19);
        assert_eq!(rx.discard_all(), 1);
    }

    #[test]
    fn active_publish_copy_stale_discard_and_clock_retirement_have_no_heap_events() {
        let (mut tx, mut rx) = transport_with_config(config(MAX_BLOCKS, 4)).unwrap();
        let mut ledger = ClockLedger::new();
        let mut out = [0; 24];
        super::super::pcm::assert_no_heap(|| {
            for _ in 0..64 {
                write(&mut tx, 1, 1, 4, 7);
                let report = rx.copy_into(&mut out, 6, 4, 1, 1);
                ledger.append(report.content_frames, 6).unwrap();
                ledger.consumed(ledger.submitted_frames()).unwrap();
            }
            for _ in 0..MAX_BLOCKS {
                write(&mut tx, 1, 1, 4, 7);
            }
            assert_eq!(rx.discard_stale(2, 2), MAX_BLOCKS * 4);
            assert_eq!(rx.outstanding_frames(), 0);
            let report = rx.copy_into(&mut out, 6, 4, 2, 2);
            assert_eq!(report.content_frames, 0);
            assert_eq!(report.silent_frames, 6);
        });
    }

    #[test]
    fn concurrent_spsc_partial_copies_preserve_order_and_frame_accounting() {
        let (mut tx, mut rx) = transport_with_config(config(2, 4)).unwrap();
        const TOTAL: usize = 2048;
        let worker = std::thread::spawn(move || {
            for first in (0..TOTAL).step_by(4) {
                loop {
                    let result = tx.try_write::<()>(3, 5, |out| {
                        for frame in 0..4 {
                            out[frame * 4..frame * 4 + 4]
                                .copy_from_slice(&((first + frame) as u32).to_le_bytes());
                        }
                        Ok((4, 16))
                    });
                    match result {
                        Ok(4) => break,
                        Err(WriteError::Full) => std::thread::yield_now(),
                        other => panic!("unexpected producer result: {other:?}"),
                    }
                }
            }
            tx
        });
        let mut consumed = 0;
        let mut output = [0; 68];
        while consumed < TOTAL {
            let report =
                super::super::pcm::assert_no_heap(|| rx.copy_into(&mut output, 17, 4, 3, 5));
            assert!(!report.invalid_output && !report.transport_invariant);
            for frame in 0..report.content_frames {
                let value =
                    u32::from_le_bytes(output[frame * 4..frame * 4 + 4].try_into().unwrap());
                assert_eq!(value as usize, consumed + frame);
            }
            assert!(
                output[report.content_frames * 4..]
                    .iter()
                    .all(|&byte| byte == 0)
            );
            consumed += report.content_frames;
            assert!(rx.outstanding_frames() <= rx.limits().frame_cap);
            if report.content_frames == 0 {
                std::thread::yield_now();
            }
        }
        let tx = worker.join().unwrap();
        assert_eq!(tx.outstanding_frames(), 0);
        assert!(rx.is_empty());
    }

    #[test]
    fn invalid_configuration_fails_before_allocating() {
        let mut cfg = config(1, 1);
        cfg.blocks = 0;
        assert!(matches!(
            transport_with_config(cfg),
            Err(ConfigError::InvalidBounds)
        ));
        cfg.blocks = 9;
        assert!(matches!(
            transport_with_config(cfg),
            Err(ConfigError::InvalidBounds)
        ));
        cfg = config(1, 8193);
        assert!(matches!(
            transport_with_config(cfg),
            Err(ConfigError::InvalidBounds)
        ));
        assert!(matches!(
            transport(48000, 33),
            Err(ConfigError::InvalidFormat)
        ));
        assert!(matches!(
            transport(7999, 4),
            Err(ConfigError::InvalidFormat)
        ));
    }

    #[test]
    fn negotiated_format_changes_wait_for_old_byte_ownership_and_refund_budget() {
        let (mut tx, mut rx) = transport(384_000, 32).unwrap();
        tx.configure(8000, 4).unwrap();
        write(&mut tx, 1, 1, 4, 17);
        assert_eq!(tx.configure(48000, 8), Err(ConfigError::Busy));
        let mut old = [0; 8];
        assert_eq!(rx.copy_into(&mut old, 2, 4, 1, 1).content_frames, 2);
        assert_eq!(tx.configure(48000, 8), Err(ConfigError::Busy));
        assert_eq!(rx.discard_stale(2, 2), 2);
        super::super::pcm::assert_no_heap(|| tx.configure(48000, 8)).unwrap();
        assert_eq!(rx.limits().block_align, 8);
        assert_eq!(rx.limits().frame_cap, 24000);
        tx.try_write::<()>(2, 2, |out| {
            out[..16].fill(29);
            Ok((2, 16))
        })
        .unwrap();
        let mut out = [0; 24];
        assert_eq!(rx.copy_into(&mut out, 3, 8, 2, 2).content_frames, 2);
        assert_eq!(&out[..16], &[29; 16]);
        assert_eq!(&out[16..], &[0; 8]);
    }

    #[test]
    fn ledger_maps_partial_content_and_starvation_without_source_advance() {
        let mut ledger = ClockLedger::new();
        ledger.append(4, 7).unwrap();
        ledger.append(2, 5).unwrap();
        assert_eq!(ledger.submitted_frames(), 12);
        assert_eq!(ledger.content_frames(), 6);
        for (physical, content) in [
            (0, 0),
            (2, 2),
            (4, 4),
            (6, 4),
            (7, 4),
            (8, 5),
            (9, 6),
            (12, 6),
        ] {
            assert_eq!(ledger.consumed(physical), Ok(content));
        }
        assert!(ledger.is_drained());
        assert_eq!(ledger.interval_count(), 0);
        assert_eq!(ledger.consumed(11), Err(LedgerError::ClockRegression));
        assert_eq!(ledger.consumed(13), Err(LedgerError::ClockAhead));
        ledger.append(3, 3).unwrap();
        assert_eq!(ledger.consumed(14), Ok(8));
    }

    #[test]
    fn ledger_coalesces_and_full_is_transactional_then_retirement_reuses_ring() {
        let mut ledger = ClockLedger::new();
        for _ in 0..1000 {
            ledger.append(1, 1).unwrap();
        }
        assert_eq!(ledger.interval_count(), 1);
        assert_eq!(ledger.consumed(1000), Ok(1000));
        for _ in 0..64 {
            ledger.append(1, 2).unwrap();
        }
        assert_eq!(ledger.interval_count(), CLOCK_INTERVALS);
        let submitted = ledger.submitted_frames();
        assert_eq!(ledger.append(1, 2), Err(LedgerError::Full));
        assert_eq!(ledger.submitted_frames(), submitted);
        assert_eq!(ledger.content_frames(), 1064);
        // A matching silence suffix needs no new interval when full.
        ledger.append(0, 2).unwrap();
        assert_eq!(ledger.consumed(submitted + 2), Ok(1064));
        for _ in 0..256 {
            ledger.append(2, 4).unwrap();
            assert_eq!(
                ledger.consumed(ledger.submitted_frames()),
                Ok(ledger.content_frames())
            );
        }
        assert_eq!(ledger.interval_count(), 0);
        assert_eq!(ledger.append(2, 1), Err(LedgerError::InvalidFrames));
    }

    #[test]
    fn ledger_preflights_numeric_overflow_without_partial_submission() {
        let mut ledger = ClockLedger::new();
        ledger.append(usize::MAX, usize::MAX).unwrap();
        assert_eq!(ledger.append(0, 1), Err(LedgerError::Overflow));
        assert_eq!(ledger.submitted_frames(), u64::MAX);
        assert_eq!(ledger.consumed(u64::MAX), Ok(u64::MAX));
    }

    #[test]
    fn fake_interruption_fences_late_device_data_and_eof_waits_for_physical_drain() {
        let (mut tx, mut rx) = transport_with_config(config(2, 4)).unwrap();
        let mut ledger = ClockLedger::new();
        write(&mut tx, 1, 1, 4, 41);
        let mut out = [0; 24];
        let report = rx.copy_into(&mut out, 6, 4, 1, 1);
        ledger.append(report.content_frames, 6).unwrap();
        assert!(rx.is_empty()); // Converter EOF alone is insufficient.
        assert!(!ledger.is_drained());
        assert_eq!(ledger.consumed(2), Ok(2));
        // Fake Pause acknowledgment: fence the old physical device ledger.
        let captured_source_frame = ledger.consumed_content_frames();
        write(&mut tx, 1, 1, 2, 51); // Late old converter output.
        assert_eq!(rx.discard_stale(2, 2), 2);
        ledger = ClockLedger::new();
        write(&mut tx, 2, 2, 4, 61);
        let report = super::super::pcm::assert_no_heap(|| {
            let report = rx.copy_into(&mut out, 6, 4, 2, 2);
            ledger.append(report.content_frames, 6).unwrap();
            report
        });
        assert_eq!(report.discarded_frames, 0);
        assert_eq!(&out[..16], &[61; 16]);
        assert_eq!(&out[16..], &[0; 8]);
        assert_eq!(captured_source_frame + ledger.consumed(5).unwrap(), 6);
        assert!(!ledger.is_drained());
        assert_eq!(ledger.consumed(6), Ok(4));
        assert!(ledger.is_drained());
    }
}

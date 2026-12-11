use super::{Error, Result};
use kouphonic_pcm_core as pcm;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub identity: Option<pcm::Identity>,
    pub source_frame: u64,
    pub output_frame: u64,
    pub physical_frame: u64,
    pub ended: bool,
}
#[derive(Clone, Copy)]
struct Interval<S: Copy + Eq> {
    start: u64,
    frames: u64,
    content: Option<(pcm::BlockMeta, u64)>,
    stamp: Option<S>,
}
const MAX_RESERVED_REGIONS: usize = 9;
#[derive(Clone, Copy)]
struct Reservation {
    sequence: u64,
    extent: pcm::FrameSpan,
    cells: usize,
    prepared: bool,
}
/// Data prepared before native write; not a native-success token. The actual
/// owner consumes it only after one confirmed successful device write.
pub(super) struct PreparedWrite<S: Copy + Eq> {
    sequence: u64,
    before: u64,
    after: u64,
    old_head: usize,
    old_len: usize,
    tail: Option<(usize, Interval<S>)>,
    appended: [Option<Interval<S>>; MAX_RESERVED_REGIONS],
    count: usize,
}
#[derive(Clone, Copy)]
pub(super) struct SubmissionRegion<S: Copy + Eq> {
    pub physical: pcm::FrameSpan,
    pub content: Option<(pcm::BlockMeta, u64)>,
    pub stamp: Option<S>,
}
/// Fixed physical-to-content intervals. Silence is represented, but never moves
/// the content cursor. All calculations use device ticks and checked integers.
pub struct Timeline<S: Copy + Eq = ()> {
    rate: u32,
    origin: Option<(u64, u64)>,
    last_ticks: u64,
    submitted: u64,
    consumed: u64,
    spans: [Option<Interval<S>>; 128],
    reservation: Option<Reservation>,
    head: usize,
    len: usize,
    cursor: Cursor,
    marks: [Option<(pcm::Identity, u64)>; 2],
}
impl<S: Copy + Eq> Timeline<S> {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            origin: None,
            last_ticks: 0,
            submitted: 0,
            consumed: 0,
            spans: [None; 128],
            reservation: None,
            head: 0,
            len: 0,
            cursor: Cursor::default(),
            marks: [None; 2],
        }
    }
    #[cfg(test)]
    pub(crate) fn qualification_clock_origin(&self) -> Option<(u64, u64)> {
        self.origin
    }
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }
    pub fn submitted(&self) -> u64 {
        self.submitted
    }
    pub fn consumed(&self) -> u64 {
        self.consumed
    }
    pub fn intervals(&self) -> usize {
        self.len
    }
    pub(super) fn admit(&self, n: usize) -> Result<()> {
        if self.reservation.is_some() {
            return Err(Error::Busy);
        }
        if self.len.checked_add(n).is_none_or(|n| n > 128) {
            Err(Error::LedgerFull)
        } else {
            Ok(())
        }
    }
    pub(super) fn append(
        &mut self,
        start: u64,
        frames: u64,
        content: Option<(pcm::BlockMeta, u64)>,
    ) -> Result<()> {
        if self.reservation.is_some() {
            return Err(Error::Busy);
        }
        self.admit(1)?;
        let start = self.submitted.checked_add(start).ok_or(Error::Clock)?;
        self.spans[(self.head + self.len) % 128] = Some(Interval {
            start,
            frames,
            content,
            stamp: None,
        });
        self.len += 1;
        Ok(())
    }
    pub(super) fn commit(&mut self, frames: u64) -> Result<()> {
        if self.reservation.is_some() {
            return Err(Error::Busy);
        }
        self.submitted = self.submitted.checked_add(frames).ok_or(Error::Clock)?;
        Ok(())
    }
    /// Reserve worst-case cells before any numerical/input advancement.
    /// Real clock observations may free old cells while assembly is retained.
    pub(super) fn reserve_submission(
        &mut self,
        sequence: u64,
        extent: pcm::FrameSpan,
        cells: usize,
    ) -> Result<()> {
        if self.reservation.is_some() {
            return Err(Error::Busy);
        }
        if sequence == 0
            || extent.start != self.submitted
            || extent.frames == 0
            || cells == 0
            || cells > MAX_RESERVED_REGIONS
        {
            return Err(Error::Invariant);
        }
        extent.end()?;
        self.admit(cells)?;
        self.reservation = Some(Reservation {
            sequence,
            extent,
            cells,
            prepared: false,
        });
        Ok(())
    }
    pub(super) fn cancel_submission(&mut self) {
        self.reservation = None;
    }
    /// Freeze complete, checked timeline data immediately before native write.
    /// No interval mutation occurs until confirmed native success.
    pub(super) fn prepare_write(
        &mut self,
        sequence: u64,
        regions: impl IntoIterator<Item = SubmissionRegion<S>>,
    ) -> Result<PreparedWrite<S>> {
        let reservation = self.reservation.ok_or(Error::Invariant)?;
        if reservation.sequence != sequence
            || reservation.prepared
            || reservation.extent.start != self.submitted
        {
            return Err(Error::Stale);
        }
        let after = reservation.extent.end()?;
        let mut next = reservation.extent.start;
        let mut appended: [Option<Interval<S>>; MAX_RESERVED_REGIONS] =
            [None; MAX_RESERVED_REGIONS];
        let mut count = 0usize;
        let mut raw = 0usize;
        let mut tail: Option<(usize, Interval<S>)> = None;
        let mut sources = [None; 2];
        for prior in self
            .spans
            .iter()
            .flatten()
            .filter_map(|i| i.content.map(|(m, _)| m.identity))
        {
            add_source(&mut sources, prior)?;
        }
        for region in regions {
            raw = raw.checked_add(1).ok_or(Error::Capacity)?;
            if raw > reservation.cells
                || region.physical.start != next
                || region.physical.frames == 0
            {
                return Err(Error::LedgerFull);
            }
            next = region.physical.end()?;
            if next > after {
                return Err(Error::Invariant);
            }
            let content = if let Some((mut meta, offset)) = region.content {
                meta.validate()?;
                use crate::playback::session::content_map::{MapError, SourceMap};
                let map = SourceMap::from_meta(meta).map_err(|e| match e {
                    MapError::Invalid(e) => Error::Pcm(e),
                    MapError::PresentationMismatch => Error::Stale,
                    _ => Error::HandoffPhaseLimit,
                })?;
                map.validate_presentation(meta).map_err(|e| match e {
                    MapError::Invalid(e) => Error::Pcm(e),
                    MapError::PresentationMismatch => Error::Stale,
                    _ => Error::HandoffPhaseLimit,
                })?;
                let start = meta
                    .output_span
                    .start
                    .checked_add(offset)
                    .ok_or(Error::Clock)?;
                let end = start
                    .checked_add(region.physical.frames)
                    .ok_or(Error::Clock)?;
                if offset
                    .checked_add(region.physical.frames)
                    .is_none_or(|n| n > meta.frames as u64)
                {
                    return Err(Error::Invariant);
                }
                add_source(&mut sources, meta.identity)?;
                let source_start = source_floor(meta, start)?;
                let source_end = source_floor(meta, end)?;
                meta.frames =
                    usize::try_from(region.physical.frames).map_err(|_| Error::Capacity)?;
                meta.output_span = pcm::FrameSpan {
                    start,
                    frames: region.physical.frames,
                };
                meta.presentation = pcm::FrameSpan {
                    start: source_start,
                    frames: source_end - source_start,
                };
                Some((meta, 0))
            } else {
                None
            };
            let interval = Interval {
                start: region.physical.start,
                frames: region.physical.frames,
                content,
                stamp: region.stamp,
            };
            if count > 0 {
                let previous = appended[count - 1].ok_or(Error::Invariant)?;
                if let Some(merged) = merge(previous, interval)? {
                    appended[count - 1] = Some(merged);
                    continue;
                }
            } else if self.len > 0 {
                let index = (self.head + self.len - 1) % 128;
                let previous = tail.map_or(self.spans[index].ok_or(Error::Invariant)?, |(_, v)| v);
                if let Some(merged) = merge(previous, interval)? {
                    tail = Some((index, merged));
                    continue;
                }
            }
            if count == reservation.cells {
                return Err(Error::LedgerFull);
            }
            appended[count] = Some(interval);
            count += 1;
        }
        if next != after || raw == 0 {
            return Err(Error::Invariant);
        }
        // No observation/append may interleave between this point and commit
        // or explicit abort; successful native write then has an infallible tail.
        self.reservation.as_mut().unwrap().prepared = true;
        Ok(PreparedWrite {
            sequence,
            before: self.submitted,
            after,
            old_head: self.head,
            old_len: self.len,
            tail,
            appended,
            count,
        })
    }
    pub(super) fn commit_prepared(&mut self, prepared: PreparedWrite<S>) {
        let reservation = self
            .reservation
            .take()
            .expect("native timeline reservation");
        assert!(
            reservation.prepared
                && reservation.sequence == prepared.sequence
                && self.submitted == prepared.before
                && self.head == prepared.old_head
                && self.len == prepared.old_len
        );
        if let Some((index, tail)) = prepared.tail {
            self.spans[index] = Some(tail);
        }
        for interval in prepared.appended.into_iter().take(prepared.count) {
            self.spans[(self.head + self.len) % 128] = interval;
            self.len += 1;
        }
        self.submitted = prepared.after;
    }
    pub fn storage_bytes() -> usize {
        std::mem::size_of::<Self>()
    }
    pub(super) fn observe(&mut self, ticks: u64, freq: u64) -> Result<bool> {
        if self.reservation.is_some_and(|r| r.prepared) {
            return Err(Error::Busy);
        }
        if freq == 0 {
            return Err(Error::Clock);
        }
        let (origin, frequency) = *self.origin.get_or_insert((ticks, freq));
        if freq != frequency || ticks < self.last_ticks || ticks < origin {
            return Err(Error::Clock);
        }
        self.last_ticks = ticks;
        let frames = u128::from(ticks - origin) * u128::from(self.rate) / u128::from(freq);
        let consumed = u64::try_from(frames)
            .map_err(|_| Error::Clock)?
            .min(self.submitted);
        if consumed < self.consumed {
            return Err(Error::Clock);
        }
        // Clock ticks may advance without consuming another complete frame.
        // Already observed intervals need no source remapping in that case.
        // Keep validation/last_ticks above and the beyond-submission result:
        // neither a stalled clock nor padding can hide a clock fault or gap.
        if consumed == self.consumed {
            return Ok(frames > u128::from(self.submitted) && self.submitted != 0);
        }
        self.consumed = consumed;
        while self.len > 0 {
            let span = self.spans[self.head].ok_or(Error::Invariant)?;
            if consumed <= span.start {
                break;
            }
            let n = (consumed - span.start).min(span.frames);
            if let Some((meta, offset)) = span.content {
                let ordinal = meta
                    .output_span
                    .start
                    .checked_add(offset)
                    .and_then(|x| x.checked_add(n))
                    .ok_or(Error::Clock)?;
                self.cursor = Cursor {
                    identity: Some(meta.identity),
                    source_frame: source_floor(meta, ordinal)?,
                    output_frame: ordinal,
                    physical_frame: span.start + n,
                    ended: false,
                };
                if let Some(mark) = self
                    .marks
                    .iter_mut()
                    .find(|m| m.is_some_and(|(id, _)| id == meta.identity))
                {
                    *mark = Some((meta.identity, ordinal));
                } else {
                    let mark = self
                        .marks
                        .iter_mut()
                        .find(|m| m.is_none())
                        .ok_or(Error::LedgerFull)?;
                    *mark = Some((meta.identity, ordinal));
                }
            }
            if n < span.frames {
                break;
            }
            self.spans[self.head] = None;
            self.head = (self.head + 1) % 128;
            self.len -= 1;
        }
        Ok(frames > u128::from(self.submitted) && self.submitted != 0)
    }
    pub(super) fn reached(&self, id: pcm::Identity, output: u64) -> bool {
        (output == 0 && self.submitted == self.consumed)
            || self
                .marks
                .iter()
                .any(|m| m.is_some_and(|(i, n)| i == id && n >= output))
    }
    pub(super) fn end(&mut self, id: pcm::Identity, source_end: u64) {
        if self.cursor.identity.is_none() && self.submitted == self.consumed {
            self.cursor.identity = Some(id);
        }
        if self.cursor.identity == Some(id) {
            self.cursor.source_frame = source_end;
            self.cursor.ended = true;
        }
        for mark in &mut self.marks {
            if mark.is_some_and(|(i, _)| i == id) {
                *mark = None;
            }
        }
    }
}
fn add_source(sources: &mut [Option<pcm::Identity>; 2], identity: pcm::Identity) -> Result<()> {
    if sources.iter().flatten().any(|id| *id == identity) {
        return Ok(());
    }
    let slot = sources
        .iter_mut()
        .find(|s| s.is_none())
        .ok_or(Error::LedgerFull)?;
    *slot = Some(identity);
    Ok(())
}
fn merge<S: Copy + Eq>(a: Interval<S>, b: Interval<S>) -> Result<Option<Interval<S>>> {
    use crate::playback::session::content_map::SourceMap;
    let (Some(stamp_a), Some(stamp_b), Some((mut am, ao)), Some((bm, bo))) =
        (a.stamp, b.stamp, a.content, b.content)
    else {
        return Ok(None);
    };
    if stamp_a != stamp_b
        || am.identity != bm.identity
        || am.layout != bm.layout
        || am.rate != bm.rate
        || am.active_channels != bm.active_channels
        || a.start.checked_add(a.frames) != Some(b.start)
        || am
            .output_span
            .start
            .checked_add(ao)
            .and_then(|s| s.checked_add(a.frames))
            != bm.output_span.start.checked_add(bo)
    {
        return Ok(None);
    }
    let a_map = SourceMap::new(am.source_frames_per_output_frame, am.output_phase)
        .map_err(|_| Error::HandoffPhaseLimit)?;
    let b_map = SourceMap::new(bm.source_frames_per_output_frame, bm.output_phase)
        .map_err(|_| Error::HandoffPhaseLimit)?;
    if a_map != b_map {
        return Ok(None);
    }
    let frames = a.frames.checked_add(b.frames).ok_or(Error::Clock)?;
    let start = am.output_span.start.checked_add(ao).ok_or(Error::Clock)?;
    let end = start.checked_add(frames).ok_or(Error::Clock)?;
    let source_start = source_floor(am, start)?;
    let source_end = source_floor(am, end)?;
    am.frames = usize::try_from(frames).map_err(|_| Error::Capacity)?;
    am.output_span = pcm::FrameSpan { start, frames };
    am.presentation = pcm::FrameSpan {
        start: source_start,
        frames: source_end - source_start,
    };
    Ok(Some(Interval {
        start: a.start,
        frames,
        content: Some((am, 0)),
        stamp: Some(stamp_a),
    }))
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}
// Same qualified mapping as processing: max(0,floor((j-q)*src/dst)).
// Public metadata is checked here, rather than using decode-ahead envelopes.
pub(super) fn source_floor(m: pcm::BlockMeta, j: u64) -> Result<u64> {
    let src = u128::from(m.source_frames_per_output_frame.numerator());
    let dst = u128::from(m.source_frames_per_output_frame.denominator());
    if src == dst {
        return Ok(j);
    }
    let qn = m.output_phase.numerator();
    // Zero phase needs no rational phase subtraction. Keep the exact floor and
    // checked u64 result, without intermediate denominator overflow for 0/q.
    if qn == 0 {
        return u64::try_from(u128::from(j) * src / dst).map_err(|_| Error::Clock);
    }
    let qd = m.output_phase.denominator();
    let g1 = gcd(qn, dst);
    let g2 = gcd(src, qd);
    let num = (qn / g1)
        .checked_mul(src / g2)
        .ok_or(Error::HandoffPhaseLimit)?;
    let den = (qd / g2)
        .checked_mul(dst / g1)
        .ok_or(Error::HandoffPhaseLimit)?;
    let common = den
        .checked_mul(dst / gcd(den, dst))
        .ok_or(Error::HandoffPhaseLimit)?;
    let p = u128::from(j) * src;
    let a = (p % dst)
        .checked_mul(common / dst)
        .ok_or(Error::HandoffPhaseLimit)?;
    let b = (num % den)
        .checked_mul(common / den)
        .ok_or(Error::HandoffPhaseLimit)?;
    u64::try_from((p / dst).saturating_sub(num / den + u128::from(a < b))).map_err(|_| Error::Clock)
}

#[cfg(test)]
#[path = "../../../dev/tests/audio_clock_review.rs"]
mod clock_review_tests;

#[cfg(test)]
mod reservation_tests {
    use super::*;
    fn meta(source: u64, start: u64, frames: u64) -> pcm::BlockMeta {
        pcm::BlockMeta {
            identity: pcm::Identity {
                source: source.into(),
                stream: 0,
                source_generation: source,
                session: 1,
                spec_revision: 1,
                output_epoch: 1,
                device_generation: 1,
                settings_revision: 1,
                segment: source,
                handoff_ticket: source - 1,
            },
            layout: pcm::Conventional::Stereo.layout(),
            rate: 48000,
            frames: frames as usize,
            presentation: pcm::FrameSpan { start, frames },
            output_span: pcm::FrameSpan { start, frames },
            source_frames_per_output_frame: pcm::Rational::new(48000, 48000).unwrap(),
            output_phase: pcm::Fraction::ZERO,
            active_channels: 3,
        }
    }
    fn region(
        source: u64,
        physical: u64,
        start: u64,
        frames: u64,
        stamp: u64,
    ) -> SubmissionRegion<u64> {
        SubmissionRegion {
            physical: pcm::FrameSpan {
                start: physical,
                frames,
            },
            content: Some((meta(source, start, frames), 0)),
            stamp: Some(stamp),
        }
    }
    #[test]
    fn reserved_nine_regions_coalesce_before_one_infallible_native_commit() {
        let mut t = Timeline::<u64>::new(48000);
        t.observe(0, 48000).unwrap();
        t.reserve_submission(
            1,
            pcm::FrameSpan {
                start: 0,
                frames: 2880,
            },
            9,
        )
        .unwrap();
        let data = t
            .prepare_write(1, (0..9).map(|n| region(1, n * 320, n * 320, 320, 4)))
            .unwrap();
        assert_eq!(t.submitted(), 0);
        assert_eq!(t.intervals(), 0);
        assert_eq!(t.observe(1, 48000), Err(Error::Busy));
        t.commit_prepared(data);
        assert_eq!(t.submitted(), 2880);
        assert_eq!(t.intervals(), 1);
        t.observe(2880, 48000).unwrap();
        assert_eq!(t.cursor().source_frame, 2880);
        assert_eq!(t.intervals(), 0);
    }
    #[test]
    fn failed_native_write_cancels_prospective_tail_without_early_submission() {
        let mut t = Timeline::<u64>::new(48000);
        t.observe(0, 48000).unwrap();
        t.reserve_submission(
            1,
            pcm::FrameSpan {
                start: 0,
                frames: 30,
            },
            9,
        )
        .unwrap();
        let first = t.prepare_write(1, [region(1, 0, 0, 30, 4)]).unwrap();
        t.commit_prepared(first);
        t.reserve_submission(
            2,
            pcm::FrameSpan {
                start: 30,
                frames: 30,
            },
            9,
        )
        .unwrap();
        let prospective = t.prepare_write(2, [region(1, 30, 30, 30, 4)]).unwrap();
        drop(prospective); // Native failure/uncertainty, not success.
        t.cancel_submission();
        assert_eq!(t.submitted(), 30);
        assert_eq!(t.intervals(), 1);
        t.observe(60, 48000).unwrap();
        assert_eq!(t.cursor().source_frame, 30);
        assert_eq!(t.consumed(), 30);
    }
    #[test]
    fn steady_partial_consumption_coalesces_exact_recurrence_without_history_growth() {
        let mut t = Timeline::<u64>::new(48000);
        t.observe(0, 48000).unwrap();
        for n in 0u64..256 {
            let start = n * 30;
            t.observe(start.saturating_sub(20), 48000).unwrap();
            t.reserve_submission(n + 1, pcm::FrameSpan { start, frames: 30 }, 9)
                .unwrap();
            let prepared = t
                .prepare_write(n + 1, [region(1, start, start, 30, 4)])
                .unwrap();
            t.commit_prepared(prepared);
            assert_eq!(t.intervals(), 1);
        }
        t.observe(256 * 30, 48000).unwrap();
        assert_eq!(t.cursor().source_frame, 256 * 30);
        assert_eq!(t.intervals(), 0);
    }
    #[test]
    fn real_clock_frees_reserved_capacity_and_padding_never_moves_content() {
        let mut t = Timeline::<u64>::new(48000);
        t.observe(0, 48000).unwrap();
        for n in 0..128 {
            t.append(0, 1, Some((meta(1, n, 1), 0))).unwrap();
            t.commit(1).unwrap();
        }
        assert_eq!(
            t.reserve_submission(
                1,
                pcm::FrameSpan {
                    start: 128,
                    frames: 10
                },
                9
            ),
            Err(Error::LedgerFull)
        );
        t.observe(9, 48000).unwrap();
        t.reserve_submission(
            1,
            pcm::FrameSpan {
                start: 128,
                frames: 10,
            },
            9,
        )
        .unwrap();
        let prepared = t
            .prepare_write(
                1,
                [SubmissionRegion {
                    physical: pcm::FrameSpan {
                        start: 128,
                        frames: 10,
                    },
                    content: None,
                    stamp: None,
                }],
            )
            .unwrap();
        t.commit_prepared(prepared);
        t.observe(138, 48000).unwrap();
        assert_eq!(t.cursor().source_frame, 128);
        assert_eq!(t.cursor().physical_frame, 128);
        assert_eq!(t.consumed(), 138);
    }
    #[test]
    fn phase_and_processing_incarnation_edges_remain_separate() {
        let mut t = Timeline::<u64>::new(48000);
        t.reserve_submission(
            1,
            pcm::FrameSpan {
                start: 0,
                frames: 30,
            },
            9,
        )
        .unwrap();
        let prepared = t
            .prepare_write(
                1,
                [
                    region(1, 0, 0, 10, 1),
                    region(1, 10, 10, 10, 2),
                    region(2, 20, 0, 10, 2),
                ],
            )
            .unwrap();
        t.commit_prepared(prepared);
        assert_eq!(t.intervals(), 3);
        t.observe(0, 48000).unwrap();
        t.observe(30, 48000).unwrap();
        assert_eq!(t.cursor().identity, Some(meta(2, 0, 10).identity));
        assert_eq!(t.cursor().source_frame, 10);
        let mut denied = Timeline::<u64>::new(48000);
        denied
            .reserve_submission(
                1,
                pcm::FrameSpan {
                    start: 0,
                    frames: 30,
                },
                9,
            )
            .unwrap();
        assert!(matches!(
            denied.prepare_write(
                1,
                [
                    region(1, 0, 0, 10, 1),
                    region(2, 10, 0, 10, 1),
                    region(3, 20, 0, 10, 1)
                ]
            ),
            Err(Error::LedgerFull)
        ));
        assert_eq!(denied.submitted(), 0);
        assert_eq!(denied.intervals(), 0);
        denied.cancel_submission();
    }
    #[test]
    fn malformed_declared_presentation_cannot_be_repaired_into_accepted_content() {
        let mut t = Timeline::<u64>::new(48000);
        t.reserve_submission(
            1,
            pcm::FrameSpan {
                start: 0,
                frames: 10,
            },
            9,
        )
        .unwrap();
        let mut input = region(1, 0, 0, 10, 1);
        input.content.as_mut().unwrap().0.presentation.start = 1;
        assert!(matches!(t.prepare_write(1, [input]), Err(Error::Stale)));
        assert_eq!(t.submitted(), 0);
        assert_eq!(t.intervals(), 0);
        t.cancel_submission();
    }
}

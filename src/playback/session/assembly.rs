//! T-owned off-native assembly metadata. No native buffer, render-DSP permit,
//! decoder, allocation or wait lives here. The caller owns the single reserved
//! byte staging allocation and R's actual frozen transaction reservation.
use super::{
    content_map::{MapError, SourceMap},
    transport_plan::{CANONICAL_REGIONS, TransportPlan},
};
use crate::pcm;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Reserved,
    Assembling,
    Ready,
    NativeWriteInProgress,
    Accepted,
    AbortedRetained,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssemblyError {
    State,
    ForeignTransaction,
    InvalidExtent,
    ArithmeticOverflow,
    InvalidInput(pcm::Error),
    Map(MapError),
    NoncontiguousSource,
    MapBasisChanged,
    RetainedSegmentWindow,
    SourceOrder,
    RegionCapacity,
    Quantum,
    Layout,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SilenceKind {
    VerifiedTerminal,
    PolicyBoundary,
}

/// S is R's complete immutable processing/master/representation recurrence
/// stamp. Equality must cover every frozen API1 coalescing field. Piece count
/// and equal instantaneous scalar values cannot stand in for this stamp.
#[derive(Clone, Copy, Debug)]
pub struct Region<S: Copy + Eq> {
    physical: pcm::FrameSpan,
    content: Option<Content<S>>,
    silence: Option<SilenceKind>,
}
#[derive(Clone, Copy, Debug)]
struct Content<S: Copy + Eq> {
    meta: pcm::BlockMeta,
    map: SourceMap,
    representation: pcm::Representation,
    stamp: S,
}
impl<S: Copy + Eq> Region<S> {
    pub fn physical(self) -> pcm::FrameSpan {
        self.physical
    }
    pub fn metadata(self) -> Option<pcm::BlockMeta> {
        self.content.map(|c| c.meta)
    }
    pub fn stamp(self) -> Option<S> {
        self.content.map(|c| c.stamp)
    }
}

/// K is I's transaction identity/extent at the production call site; this
/// generic metadata owner does not define a competing native transaction ID.
pub struct Assembly<K: Copy + Eq, S: Copy + Eq> {
    key: K,
    extent: pcm::FrameSpan,
    plan: TransportPlan,
    layout: pcm::Layout,
    block_align: usize,
    filled: usize,
    content_frames: usize,
    regions: [Option<Region<S>>; CANONICAL_REGIONS],
    len: usize,
    sources: [Option<pcm::Identity>; 2],
    stage: Stage,
}
impl<K: Copy + Eq, S: Copy + Eq> Assembly<K, S> {
    pub fn reserve(
        key: K,
        physical_start: u64,
        frames: usize,
        plan: TransportPlan,
        layout: pcm::Layout,
        encoding: pcm::Encoding,
    ) -> Result<Self, AssemblyError> {
        if frames == 0 || frames > plan.geometry().buffer_frames() {
            return Err(AssemblyError::InvalidExtent);
        }
        plan.validate_pcm_layout(layout, encoding)
            .map_err(|_| AssemblyError::Layout)?;
        let extent = pcm::FrameSpan {
            start: physical_start,
            frames: u64::try_from(frames).map_err(|_| AssemblyError::ArithmeticOverflow)?,
        };
        extent
            .end()
            .map_err(|_| AssemblyError::ArithmeticOverflow)?;
        let block_align = layout
            .channels()
            .checked_mul(encoding.bytes())
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let bytes = frames
            .checked_mul(block_align)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        if bytes > plan.charges().native_staging_bytes {
            return Err(AssemblyError::InvalidExtent);
        }
        Ok(Self {
            key,
            extent,
            plan,
            layout,
            block_align,
            filled: 0,
            content_frames: 0,
            regions: [None; CANONICAL_REGIONS],
            len: 0,
            sources: [None; 2],
            stage: Stage::Reserved,
        })
    }
    pub fn key(&self) -> K {
        self.key
    }
    pub fn stage(&self) -> Stage {
        self.stage
    }
    pub fn filled(&self) -> usize {
        self.filled
    }
    pub fn content_frames(&self) -> usize {
        self.content_frames
    }
    pub fn regions(&self) -> impl Iterator<Item = Region<S>> + '_ {
        self.regions[..self.len].iter().flatten().copied()
    }
    #[cfg(test)]
    pub fn region_count(&self) -> usize {
        self.len
    }
    pub fn remaining(&self) -> usize {
        self.extent.frames as usize - self.filled
    }
    fn assembling(&self, key: K) -> Result<(), AssemblyError> {
        if key != self.key {
            return Err(AssemblyError::ForeignTransaction);
        }
        if !matches!(self.stage, Stage::Reserved | Stage::Assembling) {
            return Err(AssemblyError::State);
        }
        Ok(())
    }
    /// Every potentially fallible extent/region/map calculation occurs before
    /// R/P advance or a software slot returns. Dropping this borrow without
    /// commit poisons unsubmitted reuse; the caller retains all original owners.
    pub fn reserve_content(
        &mut self,
        key: K,
        meta: pcm::BlockMeta,
        offset: usize,
        frames: usize,
        representation: pcm::Representation,
        stamp: S,
    ) -> Result<AppendReservation<'_, K, S>, AssemblyError> {
        self.assembling(key)?;
        if frames == 0 || frames > self.plan.arithmetic_frames() {
            return Err(AssemblyError::Quantum);
        }
        if offset
            .checked_add(frames)
            .is_none_or(|end| end > meta.frames)
        {
            return Err(AssemblyError::InvalidExtent);
        }
        if meta.rate != self.plan.geometry().rate() || meta.layout != self.layout {
            return Err(AssemblyError::Layout);
        }
        if matches!(representation,pcm::Representation::I32{valid_bits} if !(1..=32).contains(&valid_bits))
        {
            return Err(AssemblyError::InvalidInput(pcm::Error::Format));
        }
        let map = SourceMap::from_meta(meta).map_err(AssemblyError::Map)?;
        map.validate_presentation(meta)
            .map_err(AssemblyError::Map)?;
        let next = self
            .filled
            .checked_add(frames)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        if next > self.extent.frames as usize {
            return Err(AssemblyError::InvalidExtent);
        }
        let output_start = meta
            .output_span
            .start
            .checked_add(offset as u64)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let output_end = output_start
            .checked_add(frames as u64)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let source_start = map.source_at(output_start).map_err(AssemblyError::Map)?;
        let source_end = map.source_at(output_end).map_err(AssemblyError::Map)?;
        let mut piece = meta;
        piece.frames = frames;
        piece.output_span = pcm::FrameSpan {
            start: output_start,
            frames: frames as u64,
        };
        piece.presentation = pcm::FrameSpan {
            start: source_start,
            frames: source_end - source_start,
        };
        let physical = pcm::FrameSpan {
            start: self.extent.start + self.filled as u64,
            frames: frames as u64,
        };
        let mut region = Region {
            physical,
            content: Some(Content {
                meta: piece,
                map,
                representation,
                stamp,
            }),
            silence: None,
        };
        let mut source_slot = None;
        if let Some(last) = self.regions[..self.len].last().copied().flatten() {
            let prior = last.content.ok_or(AssemblyError::SourceOrder)?;
            if prior.meta.identity == meta.identity {
                if prior.map != map {
                    return Err(AssemblyError::MapBasisChanged);
                }
                if prior
                    .meta
                    .output_span
                    .end()
                    .map_err(AssemblyError::InvalidInput)?
                    != output_start
                {
                    return Err(AssemblyError::NoncontiguousSource);
                }
            } else {
                if self.sources.iter().flatten().any(|id| *id == meta.identity) {
                    return Err(AssemblyError::SourceOrder);
                }
                source_slot = Some(
                    self.sources
                        .iter()
                        .position(Option::is_none)
                        .ok_or(AssemblyError::RetainedSegmentWindow)?,
                );
            }
        } else {
            source_slot = Some(0);
        }
        let index = if let Some(last) = self.regions[..self.len].last().copied().flatten()
            && can_coalesce(last, region)
        {
            let mut combined = last;
            let c = combined.content.as_mut().expect("coalesced content");
            combined.physical.frames = combined
                .physical
                .frames
                .checked_add(frames as u64)
                .ok_or(AssemblyError::ArithmeticOverflow)?;
            c.meta.frames = c
                .meta
                .frames
                .checked_add(frames)
                .ok_or(AssemblyError::ArithmeticOverflow)?;
            c.meta.output_span.frames = c
                .meta
                .output_span
                .frames
                .checked_add(frames as u64)
                .ok_or(AssemblyError::ArithmeticOverflow)?;
            c.meta.presentation.frames = source_end
                .checked_sub(c.meta.presentation.start)
                .ok_or(AssemblyError::ArithmeticOverflow)?;
            region = combined;
            self.len - 1
        } else {
            if self.len == CANONICAL_REGIONS {
                return Err(AssemblyError::RegionCapacity);
            }
            self.len
        };
        let content_total = self
            .content_frames
            .checked_add(frames)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let start = self
            .filled
            .checked_mul(self.block_align)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let end = next
            .checked_mul(self.block_align)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        Ok(AppendReservation {
            assembly: self,
            region,
            index,
            source_slot,
            source: Some(meta.identity),
            next,
            content_total,
            bytes: start..end,
            committed: false,
        })
    }
    /// The caller must already own the original exact terminal/policy proof.
    /// This structural classification is not a terminal authorization token.
    #[cfg(test)]
    pub fn reserve_terminal_silence(
        &mut self,
        key: K,
        kind: SilenceKind,
    ) -> Result<AppendReservation<'_, K, S>, AssemblyError> {
        self.reserve_silence_slice(key, kind, self.remaining())
    }
    /// Production zero-fill is bounded by the caller's arithmetic quantum.
    /// The exact same terminal proof may extend its existing final silence cell.
    pub fn reserve_silence_slice(
        &mut self,
        key: K,
        kind: SilenceKind,
        frames: usize,
    ) -> Result<AppendReservation<'_, K, S>, AssemblyError> {
        self.assembling(key)?;
        if frames == 0 || frames > self.remaining() {
            return Err(AssemblyError::InvalidExtent);
        }
        let mut region = Region {
            physical: pcm::FrameSpan {
                start: self.extent.start + self.filled as u64,
                frames: frames as u64,
            },
            content: None,
            silence: Some(kind),
        };
        let index = if let Some(last) = self.regions[..self.len].last().copied().flatten()
            && last.content.is_none()
            && last.silence == Some(kind)
            && last.physical.end().ok() == Some(region.physical.start)
        {
            region.physical.start = last.physical.start;
            region.physical.frames = last
                .physical
                .frames
                .checked_add(frames as u64)
                .ok_or(AssemblyError::ArithmeticOverflow)?;
            self.len - 1
        } else {
            if self.len == CANONICAL_REGIONS {
                return Err(AssemblyError::RegionCapacity);
            }
            self.len
        };
        let next = self
            .filled
            .checked_add(frames)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let start = self
            .filled
            .checked_mul(self.block_align)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let end = next
            .checked_mul(self.block_align)
            .ok_or(AssemblyError::ArithmeticOverflow)?;
        let content_total = self.content_frames;
        Ok(AppendReservation {
            assembly: self,
            region,
            index,
            source_slot: None,
            source: None,
            next,
            content_total,
            bytes: start..end,
            committed: false,
        })
    }
    pub fn begin_native_write(&mut self, key: K) -> Result<InFlight<'_, K, S>, AssemblyError> {
        if key != self.key {
            return Err(AssemblyError::ForeignTransaction);
        }
        if self.stage != Stage::Ready {
            return Err(AssemblyError::State);
        }
        self.stage = Stage::NativeWriteInProgress;
        Ok(InFlight {
            assembly: self,
            accepted: false,
        })
    }
    /// Accepted native writes survive later clock/retirement failures.
    pub fn abort_unsubmitted(&mut self) {
        if self.stage != Stage::Accepted {
            self.stage = Stage::AbortedRetained;
        }
    }
}
fn can_coalesce<S: Copy + Eq>(a: Region<S>, b: Region<S>) -> bool {
    let (Some(a_content), Some(b_content)) = (a.content, b.content) else {
        return false;
    };
    a.physical.end().ok() == Some(b.physical.start)
        && a_content.meta.identity == b_content.meta.identity
        && a_content.meta.layout == b_content.meta.layout
        && a_content.meta.rate == b_content.meta.rate
        && a_content.meta.active_channels == b_content.meta.active_channels
        && a_content.meta.output_span.end().ok() == Some(b_content.meta.output_span.start)
        && a_content.map == b_content.map
        && a_content.representation == b_content.representation
        && a_content.stamp == b_content.stamp
}

pub struct AppendReservation<'a, K: Copy + Eq, S: Copy + Eq> {
    assembly: &'a mut Assembly<K, S>,
    region: Region<S>,
    index: usize,
    source_slot: Option<usize>,
    source: Option<pcm::Identity>,
    next: usize,
    content_total: usize,
    bytes: Range<usize>,
    committed: bool,
}
impl<K: Copy + Eq, S: Copy + Eq> AppendReservation<'_, K, S> {
    pub fn bytes(&self) -> Range<usize> {
        self.bytes.clone()
    }
    /// Called only after actual successful pack/copy into this exact byte range.
    /// No capacity lookup, allocation or fallible arithmetic remains here.
    pub fn commit(mut self) {
        self.assembly.regions[self.index] = Some(self.region);
        self.assembly.len = self.assembly.len.max(self.index + 1);
        if let Some(index) = self.source_slot {
            self.assembly.sources[index] = self.source;
        }
        self.assembly.filled = self.next;
        self.assembly.content_frames = self.content_total;
        self.assembly.stage = if self.next == self.assembly.extent.frames as usize {
            Stage::Ready
        } else {
            Stage::Assembling
        };
        self.committed = true;
    }
}
impl<K: Copy + Eq, S: Copy + Eq> Drop for AppendReservation<'_, K, S> {
    fn drop(&mut self) {
        if !self.committed {
            self.assembly.abort_unsubmitted();
        }
    }
}
pub struct InFlight<'a, K: Copy + Eq, S: Copy + Eq> {
    assembly: &'a mut Assembly<K, S>,
    accepted: bool,
}
impl<K: Copy + Eq, S: Copy + Eq> InFlight<'_, K, S> {
    pub fn regions(&self) -> impl Iterator<Item = Region<S>> + '_ {
        self.assembly.regions()
    }
    pub fn accept(mut self) {
        self.assembly.stage = Stage::Accepted;
        self.accepted = true;
    }
}
impl<K: Copy + Eq, S: Copy + Eq> Drop for InFlight<'_, K, S> {
    fn drop(&mut self) {
        if !self.accepted {
            self.assembly.abort_unsubmitted();
        }
    }
}

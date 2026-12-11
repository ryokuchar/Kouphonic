use crate::{
    Encoding, Error, Fraction, FrameSpan, Identity, Layout, PcmView, PrecisionPolicy, Rational,
    Result, Samples, align_up, byte_count, sample_count,
};
use std::sync::Arc;

pub const POOL_SLOTS: usize = 8;
pub const POOL_BYTES: usize = 2 * 1024 * 1024;
pub const LEDGER_INTERVAL_LIMIT: usize = 128;

/// Setup-only full native-period admission, independent of software slot size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagingPlan {
    pub native_bytes: usize,
    pub prepared_bytes: usize,
}
impl StagingPlan {
    pub fn new(
        frames: usize,
        layout: Layout,
        encoding: Encoding,
        representation: Representation,
    ) -> Result<Self> {
        representation.validate()?;
        if frames == 0 {
            return Err(Error::Capacity);
        }
        let native_bytes = align_up(byte_count(frames, layout.channels(), encoding.bytes())?, 64)?;
        let prepared_bytes = align_up(
            byte_count(frames, layout.channels(), representation.bytes())?,
            64,
        )?;
        if native_bytes > 512 * 1024 || prepared_bytes > 1024 * 1024 {
            return Err(Error::Capacity);
        }
        Ok(Self {
            native_bytes,
            prepared_bytes,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    I32 { valid_bits: u8 },
    F32,
    F64,
}
impl Representation {
    pub fn bytes(self) -> usize {
        if self == Self::F64 { 8 } else { 4 }
    }
    pub(crate) fn validate(self) -> Result<()> {
        if matches!(self, Self::I32 {valid_bits} if !(1..=32).contains(&valid_bits)) {
            return Err(Error::Format);
        }
        Ok(())
    }
}

/// All capacities are validated before allocation. Eight fixed slots share the
/// actual-width byte cap and aggregate 500 ms ceiling; no per-track second pool.
#[derive(Clone, Debug)]
pub struct PoolPlan {
    pub(crate) representations: [Representation; 8],
    layout: Layout,
    rate: u32,
    frames: usize,
    bytes: usize,
}
impl PoolPlan {
    pub fn for_policy(
        layout: Layout,
        rate: u32,
        representations: [Representation; 8],
        requested_frames: usize,
        policy: PrecisionPolicy,
    ) -> Result<Self> {
        if policy == PrecisionPolicy::ForceF64
            && representations.iter().any(|r| *r != Representation::F64)
        {
            return Err(Error::Precision);
        }
        Self::new(layout, rate, representations, requested_frames)
    }
    pub fn new(
        layout: Layout,
        rate: u32,
        representations: [Representation; 8],
        requested_frames: usize,
    ) -> Result<Self> {
        if !crate::sample_rate_supported(rate) || requested_frames == 0 {
            return Err(Error::Capacity);
        }
        let mut bytes = 0_usize;
        for rep in representations {
            rep.validate()?;
            bytes = bytes
                .checked_add(align_up(
                    byte_count(requested_frames, layout.channels(), rep.bytes())?,
                    64,
                )?)
                .ok_or(Error::Overflow)?;
        }
        if bytes > POOL_BYTES
            || requested_frames.checked_mul(8).ok_or(Error::Overflow)? > rate as usize / 2
        {
            return Err(Error::Capacity);
        }
        Ok(Self {
            representations,
            layout,
            rate,
            frames: requested_frames,
            bytes,
        })
    }
    pub fn maximum_frames(
        layout: Layout,
        rate: u32,
        representations: [Representation; 8],
    ) -> Result<usize> {
        if !crate::sample_rate_supported(rate) {
            return Err(Error::Capacity);
        }
        for rep in representations {
            rep.validate()?;
        }
        // Bounded binary search at setup only, also accounting 64-byte slot charge.
        let mut low = 0;
        let mut high = rate as usize / 16;
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if Self::new(layout, rate, representations, mid).is_ok() {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        if low == 0 {
            return Err(Error::Capacity);
        }
        Ok(low)
    }
    pub fn representations(&self) -> &[Representation; POOL_SLOTS] {
        &self.representations
    }
    pub fn frames_per_slot(&self) -> usize {
        self.frames
    }
    pub fn charged_bytes(&self) -> usize {
        self.bytes
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockMeta {
    pub identity: Identity,
    pub layout: Layout,
    pub rate: u32,
    pub frames: usize,
    pub presentation: FrameSpan,
    pub output_span: FrameSpan,
    /// Exact content mapping supplied by the qualified SRC/segment ledger later.
    pub source_frames_per_output_frame: Rational,
    pub output_phase: Fraction,
    pub active_channels: crate::ChannelMask,
}
impl BlockMeta {
    pub fn validate(&self) -> Result<()> {
        if !crate::sample_rate_supported(self.rate)
            || self.frames == 0
            || self.output_span.frames != self.frames as u64
        {
            return Err(Error::Format);
        }
        if self.active_channels >= (1_u32 << self.layout.channels())
            || self.source_frames_per_output_frame.numerator() == 0
        {
            return Err(Error::Format);
        }
        self.presentation.end()?;
        self.output_span.end()?;
        Ok(())
    }
}

#[derive(Debug)]
enum Storage {
    I32(Box<[i32]>),
    F32(Box<[f32]>),
    F64(Box<[f64]>),
}
pub enum StorageMut<'a> {
    I32(&'a mut [i32]),
    F32(&'a mut [f32]),
    F64(&'a mut [f64]),
}
pub enum PreparedView<'a> {
    I32 {
        pcm: PcmView<'a, i32>,
        valid_bits: u8,
    },
    F32(PcmView<'a, f32>),
    F64(PcmView<'a, f64>),
}
impl Storage {
    fn allocate(rep: Representation, len: usize) -> Result<Self> {
        fn zeroed<T: Copy + Default>(len: usize) -> Result<Box<[T]>> {
            let mut v = Vec::new();
            v.try_reserve_exact(len).map_err(|_| Error::Allocation)?;
            v.resize(len, T::default());
            Ok(v.into_boxed_slice())
        }
        Ok(match rep {
            Representation::I32 { .. } => Self::I32(zeroed(len)?),
            Representation::F32 => Self::F32(zeroed(len)?),
            Representation::F64 => Self::F64(zeroed(len)?),
        })
    }
}

#[derive(Debug)]
pub struct PreparedBlock {
    representation: Representation,
    storage: Storage,
    meta: Option<BlockMeta>,
}
impl PreparedBlock {
    pub fn representation(&self) -> Representation {
        self.representation
    }
    /// Published frame extent only; unused capacity never escapes as content.
    pub fn samples(&self) -> Result<PreparedView<'_>> {
        let meta = self.meta.ok_or(Error::Identity)?;
        let len = sample_count(meta.frames, meta.layout.channels())?;
        Ok(match &self.storage {
            Storage::I32(s) => PreparedView::I32 {
                pcm: PcmView::new(Samples::Interleaved(&s[..len]), meta.frames, meta.layout)?,
                valid_bits: match self.representation {
                    Representation::I32 { valid_bits } => valid_bits,
                    _ => return Err(Error::Format),
                },
            },
            Storage::F32(s) => PreparedView::F32(PcmView::new(
                Samples::Interleaved(&s[..len]),
                meta.frames,
                meta.layout,
            )?),
            Storage::F64(s) => PreparedView::F64(PcmView::new(
                Samples::Interleaved(&s[..len]),
                meta.frames,
                meta.layout,
            )?),
        })
    }
    pub fn metadata(&self) -> Option<&BlockMeta> {
        self.meta.as_ref()
    }
}

/// Opaque pool-instance and slot-lease identity. Keeping a token alive pins only
/// the small instance brand, so its allocation cannot be reused by a replacement
/// pool while any stale token exists. Clone does not allocate; this is not Copy.
/// Destroy pools and final retained tokens outside render, like other setup data.
#[derive(Clone, Debug)]
pub struct SlotToken {
    instance: Arc<()>,
    index: u8,
    lease: u64,
}
impl PartialEq for SlotToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.instance, &other.instance)
            && self.index == other.index
            && self.lease == other.lease
    }
}
impl Eq for SlotToken {}
struct Slot {
    block: PreparedBlock,
    in_use: bool,
    lease: u64,
}

/// Sole-owner reusable storage, deliberately no global state/locks/queue. Keep
/// the pool itself off the render destructor path; checkout/recycle never free.
pub struct BlockPool {
    instance: Arc<()>,
    slots: [Slot; 8],
    plan: PoolPlan,
}
impl BlockPool {
    pub fn new(plan: PoolPlan) -> Result<Self> {
        let count = sample_count(plan.frames, plan.layout.channels())?;
        let mut staged: [Option<Slot>; 8] = core::array::from_fn(|_| None);
        for (i, slot) in staged.iter_mut().enumerate() {
            let rep = plan.representations[i];
            *slot = Some(Slot {
                block: PreparedBlock {
                    representation: rep,
                    storage: Storage::allocate(rep, count)?,
                    meta: None,
                },
                in_use: false,
                lease: 0,
            });
        }
        Ok(Self {
            instance: Arc::new(()),
            slots: staged.map(|s| s.expect("all eight slots initialized")),
            plan,
        })
    }
    /// Actual boxed PCM payload lengths, excluding allocator metadata, the
    /// inline pool, token/Arc owners and conservative alignment reservations.
    pub fn allocated_payload_bytes(&self) -> usize {
        self.slots
            .iter()
            .map(|slot| match &slot.block.storage {
                Storage::I32(v) => std::mem::size_of_val(&**v),
                Storage::F32(v) => std::mem::size_of_val(&**v),
                Storage::F64(v) => std::mem::size_of_val(&**v),
            })
            .sum()
    }
    pub const INLINE_BYTES: usize = std::mem::size_of::<Self>();
    pub fn plan(&self) -> &PoolPlan {
        &self.plan
    }
    pub fn checkout(&mut self, rep: Representation) -> Result<SlotToken> {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if !slot.in_use && slot.block.representation == rep {
                let lease = slot.lease.checked_add(1).ok_or(Error::Overflow)?;
                slot.lease = lease;
                slot.in_use = true;
                slot.block.meta = None;
                return Ok(SlotToken {
                    instance: Arc::clone(&self.instance),
                    index: i as u8,
                    lease,
                });
            }
        }
        Err(Error::PoolFull)
    }
    fn slot(&self, token: &SlotToken) -> Result<&Slot> {
        if !Arc::ptr_eq(&self.instance, &token.instance) {
            return Err(Error::StaleSlot);
        }
        let slot = self
            .slots
            .get(token.index as usize)
            .ok_or(Error::StaleSlot)?;
        if !slot.in_use || slot.lease != token.lease {
            return Err(Error::StaleSlot);
        }
        Ok(slot)
    }
    fn slot_mut(&mut self, token: &SlotToken) -> Result<&mut Slot> {
        self.slot(token)?;
        Ok(&mut self.slots[token.index as usize])
    }
    /// Storage can be written only before publication. Stale logical lengths are
    /// never render-eligible; publish requires an explicit complete-frame extent.
    pub fn storage_mut(&mut self, token: &SlotToken) -> Result<StorageMut<'_>> {
        let slot = self.slot_mut(token)?;
        if slot.block.meta.is_some() {
            return Err(Error::Identity);
        }
        Ok(match &mut slot.block.storage {
            Storage::I32(p) => StorageMut::I32(p),
            Storage::F32(p) => StorageMut::F32(p),
            Storage::F64(p) => StorageMut::F64(p),
        })
    }
    pub fn publish(&mut self, token: &SlotToken, meta: BlockMeta) -> Result<()> {
        self.slot(token)?;
        meta.validate()?;
        if meta.layout != self.plan.layout
            || meta.rate != self.plan.rate
            || meta.frames > self.plan.frames
        {
            return Err(Error::Capacity);
        }
        let slot = self.slot_mut(token)?;
        if slot.block.meta.is_some() {
            return Err(Error::Identity);
        }
        let len = sample_count(meta.frames, meta.layout.channels())?;
        match &mut slot.block.storage {
            Storage::I32(samples) => {
                let valid = match slot.block.representation {
                    Representation::I32 { valid_bits } => valid_bits,
                    _ => return Err(Error::Format),
                };
                let padding = if valid == 32 { 0 } else { u32::MAX >> valid };
                if samples[..len].iter().any(|x| *x as u32 & padding != 0) {
                    return Err(Error::Format);
                }
                for (i, x) in samples[..len].iter_mut().enumerate() {
                    if meta.active_channels & (1 << (i % meta.layout.channels())) == 0 {
                        *x = 0;
                    }
                }
            }
            Storage::F32(samples) => sanitize(&mut samples[..len], meta)?,
            Storage::F64(samples) => sanitize(&mut samples[..len], meta)?,
        }
        slot.block.meta = Some(meta);
        Ok(())
    }
    pub fn prepared(&self, token: &SlotToken, expected: Identity) -> Result<&PreparedBlock> {
        let block = &self.slot(token)?.block;
        if block.meta.as_ref().is_none_or(|m| m.identity != expected) {
            return Err(Error::Identity);
        }
        Ok(block)
    }
    pub fn recycle(&mut self, token: &SlotToken) -> Result<()> {
        let slot = self.slot_mut(token)?;
        slot.block.meta = None;
        slot.in_use = false;
        Ok(())
    }
    /// P5h admission only: require six-or-fewer A slots and two free slots of B's
    /// exact representation sufficient for one native period (or proven short B).
    /// Ticket/segment ordering, elapsed readiness and actual consumption are P5h.
    pub fn admit_handoff(
        &self,
        successor: Representation,
        required_frames: usize,
        native_bytes: usize,
    ) -> Result<()> {
        if required_frames == 0 || native_bytes == 0 || native_bytes > 512 * 1024 {
            return Err(Error::Capacity);
        }
        let used = self.slots.iter().filter(|s| s.in_use).count();
        let free = self
            .slots
            .iter()
            .filter(|s| !s.in_use && s.block.representation == successor)
            .count();
        if used > 6
            || free < 2
            || required_frames > self.plan.frames.checked_mul(2).ok_or(Error::Overflow)?
            || byte_count(
                required_frames,
                self.plan.layout.channels(),
                successor.bytes(),
            )? > 1024 * 1024
        {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    /// Reserve two of the existing eight slots before A's tail phase. Tokens
    /// remain owned until explicitly recycled; no hidden second pool is created.
    pub fn reserve_handoff(
        &mut self,
        successor: Representation,
        required_frames: usize,
        native_bytes: usize,
    ) -> Result<[SlotToken; 2]> {
        self.admit_handoff(successor, required_frames, native_bytes)?;
        let first = self.checkout(successor)?;
        match self.checkout(successor) {
            Ok(second) => Ok([first, second]),
            Err(error) => {
                self.recycle(&first)?;
                Err(error)
            }
        }
    }
}

fn sanitize<T: crate::Sample>(samples: &mut [T], meta: BlockMeta) -> Result<()> {
    if samples.iter().any(|x| !x.finite()) {
        return Err(Error::NonFinite);
    }
    for (i, x) in samples.iter_mut().enumerate() {
        if meta.active_channels & (1 << (i % meta.layout.channels())) == 0 {
            *x = T::default();
        }
    }
    Ok(())
}

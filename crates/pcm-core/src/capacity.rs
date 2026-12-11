//! Checked PCM payload reservations shared with the setup/transport owner.
//! These equations grant no native support, allocation success or timing permit.
use crate::{Layout, POOL_BYTES, POOL_SLOTS, Representation, align_up, byte_count};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityCategory {
    SoftwarePcmBytes,
    SoftwareFrames,
    NativeStaging,
    PreparedStaging,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityError {
    Invalid,
    ArithmeticOverflow,
    Limit {
        category: CapacityCategory,
        required: usize,
        allowed: usize,
    },
}
fn checked(value: Option<usize>) -> Result<usize, CapacityError> {
    value.ok_or(CapacityError::ArithmeticOverflow)
}
fn bytes(frames: usize, layout: Layout, width: usize) -> Result<usize, CapacityError> {
    let raw = byte_count(frames, layout.channels(), width).map_err(|e| match e {
        crate::Error::Overflow => CapacityError::ArithmeticOverflow,
        _ => CapacityError::Invalid,
    })?;
    align_up(raw, 64).map_err(|_| CapacityError::ArithmeticOverflow)
}
fn limit(category: CapacityCategory, required: usize, allowed: usize) -> Result<(), CapacityError> {
    if required > allowed {
        Err(CapacityError::Limit {
            category,
            required,
            allowed,
        })
    } else {
        Ok(())
    }
}

/// Eight movable slots, one aggregation buffer and eight publication slots.
/// Widths name actual simultaneous owners; filter/SRC/native/descriptor memory
/// remains separately charged. Fields are observations, not mutable permits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoftwarePcmLayout {
    movable_bytes: usize,
    aggregate_bytes: usize,
    publication_bytes: usize,
    frame_charge: usize,
    quantum: usize,
    publication_frames: usize,
}
impl SoftwarePcmLayout {
    pub fn new(
        rate: u32,
        layout: Layout,
        quantum: usize,
        publication_frames: usize,
        movable: [Representation; POOL_SLOTS],
        aggregate: Representation,
        publication: [Representation; POOL_SLOTS],
    ) -> Result<Self, CapacityError> {
        if !crate::sample_rate_supported(rate)
            || quantum == 0
            || quantum > 512
            || publication_frames == 0
            || publication_frames > quantum.min(512)
        {
            return Err(CapacityError::Invalid);
        }
        let mut movable_bytes = 0usize;
        let mut publication_bytes = 0usize;
        for rep in movable {
            rep.validate().map_err(|_| CapacityError::Invalid)?;
            movable_bytes =
                checked(movable_bytes.checked_add(bytes(quantum, layout, rep.bytes())?))?;
        }
        for rep in publication {
            rep.validate().map_err(|_| CapacityError::Invalid)?;
            publication_bytes = checked(publication_bytes.checked_add(bytes(
                publication_frames,
                layout,
                rep.bytes(),
            )?))?;
        }
        aggregate.validate().map_err(|_| CapacityError::Invalid)?;
        let aggregate_bytes = bytes(quantum, layout, aggregate.bytes())?;
        let total = checked(
            checked(movable_bytes.checked_add(aggregate_bytes))?.checked_add(publication_bytes),
        )?;
        let frame_charge = checked(
            checked(quantum.checked_mul(POOL_SLOTS + 1))?
                .checked_add(checked(publication_frames.checked_mul(POOL_SLOTS))?),
        )?;
        limit(CapacityCategory::SoftwarePcmBytes, total, POOL_BYTES)?;
        limit(
            CapacityCategory::SoftwareFrames,
            frame_charge,
            rate as usize / 2,
        )?;
        Ok(Self {
            movable_bytes,
            aggregate_bytes,
            publication_bytes,
            frame_charge,
            quantum,
            publication_frames,
        })
    }
    pub fn quantum(self) -> usize {
        self.quantum
    }
    pub fn publication_frames(self) -> usize {
        self.publication_frames
    }
    pub fn movable_bytes(self) -> usize {
        self.movable_bytes
    }
    pub fn aggregate_bytes(self) -> usize {
        self.aggregate_bytes
    }
    pub fn publication_bytes(self) -> usize {
        self.publication_bytes
    }
    pub fn total_bytes(self) -> usize {
        self.movable_bytes + self.aggregate_bytes + self.publication_bytes
    }
    pub fn frame_charge(self) -> usize {
        self.frame_charge
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeStagingLayout {
    native_bytes: usize,
    prepared_bytes: usize,
}
impl NativeStagingLayout {
    pub fn new(
        frames: usize,
        layout: Layout,
        encoding: crate::Encoding,
        prepared: Representation,
    ) -> Result<Self, CapacityError> {
        if frames == 0 {
            return Err(CapacityError::Invalid);
        }
        prepared.validate().map_err(|_| CapacityError::Invalid)?;
        let native_bytes = bytes(frames, layout, encoding.bytes())?;
        let prepared_bytes = bytes(frames, layout, prepared.bytes())?;
        limit(CapacityCategory::NativeStaging, native_bytes, 512 * 1024)?;
        limit(
            CapacityCategory::PreparedStaging,
            prepared_bytes,
            1024 * 1024,
        )?;
        Ok(Self {
            native_bytes,
            prepared_bytes,
        })
    }
    pub fn native_bytes(self) -> usize {
        self.native_bytes
    }
    pub fn prepared_bytes(self) -> usize {
        self.prepared_bytes
    }
}

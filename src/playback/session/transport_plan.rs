//! Checked transport geometry, independent of source/backend and endpoint names.
//!
//! This reserves software PCM and native/prepared staging. It grants no decoder,
//! numerical DSP, initialized-device or live-transition permission. Consumers
//! must bind the calculated charges to their actual constructed allocations.
//! Conversion/filter/descriptor/receipt owners retain their separate limits.

use crate::pcm;

pub const MOVABLE_SLOTS: usize = pcm::POOL_SLOTS;
pub const PUBLICATION_SLOTS: usize = pcm::POOL_SLOTS;
pub const SOFTWARE_PCM_LIMIT: usize = pcm::POOL_BYTES;
pub const NATIVE_STAGING_LIMIT: usize = 512 * 1024;
pub const PREPARED_STAGING_LIMIT: usize = 1024 * 1024;
pub const CANONICAL_REGIONS: usize = 9;
pub const TIMELINE_CELLS: usize = 128;
pub const MAX_QUANTUM: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Geometry,
    SoftwarePcm,
    SoftwareFrames,
    SoftwareQuantum,
    NativeStaging,
    PreparedStaging,
    MovableAllocation,
    PublicationAllocation,
    Coverage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    rate: u32,
    channels: usize,
    native_width: usize,
    buffer_frames: usize,
    period_frames: usize,
}
impl Geometry {
    /// Caller supplies facts from its actual wire/native owner; successful
    /// arithmetic validation does not establish native acquisition or support.
    pub fn new(
        rate: u32,
        channels: usize,
        native_width: usize,
        buffer_frames: usize,
        period_frames: usize,
    ) -> Result<Self, PlanError> {
        let geometry = Self {
            rate,
            channels,
            native_width,
            buffer_frames,
            period_frames,
        };
        if !pcm::sample_rate_supported(rate)
            || !(1..=pcm::MAX_CHANNELS).contains(&channels)
            || !matches!(native_width, 2 | 3 | 4 | 8)
            || buffer_frames == 0
            || period_frames == 0
        {
            return Err(PlanError::InvalidGeometry(geometry));
        }
        Ok(geometry)
    }
    pub fn rate(self) -> u32 {
        self.rate
    }
    pub fn channels(self) -> usize {
        self.channels
    }
    pub fn native_width(self) -> usize {
        self.native_width
    }
    pub fn buffer_frames(self) -> usize {
        self.buffer_frames
    }
    pub fn period_frames(self) -> usize {
        self.period_frames
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    InvalidGeometry(Geometry),
    Overflow {
        category: Category,
        geometry: Geometry,
    },
    Limit {
        category: Category,
        required: usize,
        allowed: usize,
        geometry: Geometry,
    },
    AllocationMismatch {
        category: Category,
        allocated: usize,
        reserved: usize,
    },
    CoverageUnderflow,
    CoverageOverflow,
    PcmCapacity(pcm::CapacityError),
    PcmLayoutMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charges {
    pub movable_bytes: usize,
    pub aggregation_bytes: usize,
    pub publication_bytes: usize,
    pub software_pcm_bytes: usize,
    pub software_frames: usize,
    pub native_staging_bytes: usize,
    pub prepared_staging_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportPlan {
    geometry: Geometry,
    slot_frames: usize,
    publication_frames: usize,
    arithmetic_frames: usize,
    charges: Charges,
    high_software_frames: usize,
    continuing_start_frames: usize,
    raw_piece_bound: usize,
}
impl TransportPlan {
    /// Reserve F64 width for current/future typed software owners. Actual F32
    /// allocations may be narrower, but cannot expand past this reservation.
    /// Publication uses q frames; the worker must allocate that actual extent.
    pub fn from_layout(
        rate: u32,
        layout: pcm::Layout,
        encoding: pcm::Encoding,
        buffer_frames: usize,
        period_frames: usize,
    ) -> Result<Self, PlanError> {
        let geometry = Geometry::new(
            rate,
            layout.channels(),
            encoding.bytes(),
            buffer_frames,
            period_frames,
        )?;
        let plan = Self::new(geometry)?;
        plan.validate_pcm_layout(layout, encoding)?;
        Ok(plan)
    }
    /// Bind P's actual allocation-layout constructors to this reservation. This
    /// is a source-independent payload check, not a constructed DSP capability.
    pub fn validate_pcm_layout(
        self,
        layout: pcm::Layout,
        encoding: pcm::Encoding,
    ) -> Result<(), PlanError> {
        if layout.channels() != self.geometry.channels
            || encoding.bytes() != self.geometry.native_width
        {
            return Err(PlanError::PcmLayoutMismatch);
        }
        let software = pcm::SoftwarePcmLayout::new(
            self.geometry.rate,
            layout,
            self.slot_frames,
            self.publication_frames,
            [pcm::Representation::F64; 8],
            pcm::Representation::F64,
            [pcm::Representation::F64; 8],
        )
        .map_err(PlanError::PcmCapacity)?;
        let staging = pcm::NativeStagingLayout::new(
            self.geometry.buffer_frames,
            layout,
            encoding,
            pcm::Representation::F64,
        )
        .map_err(PlanError::PcmCapacity)?;
        if software.movable_bytes() != self.charges.movable_bytes
            || software.aggregate_bytes() != self.charges.aggregation_bytes
            || software.publication_bytes() != self.charges.publication_bytes
            || software.total_bytes() != self.charges.software_pcm_bytes
            || software.frame_charge() != self.charges.software_frames
            || staging.native_bytes() != self.charges.native_staging_bytes
            || staging.prepared_bytes() != self.charges.prepared_staging_bytes
        {
            return Err(PlanError::PcmLayoutMismatch);
        }
        Ok(())
    }
    pub fn new(geometry: Geometry) -> Result<Self, PlanError> {
        let target = (geometry.rate as usize).div_ceil(200).clamp(1, 512);
        let mut last = None;
        for q in (1..=target).rev() {
            match Self::for_slot_frames(geometry, q) {
                Ok(plan) => return Ok(plan),
                Err(
                    error @ PlanError::Limit {
                        category: Category::SoftwarePcm | Category::SoftwareFrames,
                        ..
                    },
                ) => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.expect("positive finite slot search"))
    }
    /// Explicit geometry retained for component callers with an existing slot
    /// extent. It obeys the same byte/time fences; it is not a DSP permit.
    pub fn for_slot_frames(geometry: Geometry, q: usize) -> Result<Self, PlanError> {
        if q == 0 {
            return Err(PlanError::InvalidGeometry(geometry));
        }
        limit(geometry, Category::SoftwareQuantum, q, 512)?;
        let p = q.min(512);
        let native_staging_bytes = aligned_bytes(
            geometry,
            geometry.buffer_frames,
            geometry.native_width,
            Category::NativeStaging,
        )?;
        let prepared_staging_bytes = aligned_bytes(
            geometry,
            geometry.buffer_frames,
            8,
            Category::PreparedStaging,
        )?;
        limit(
            geometry,
            Category::NativeStaging,
            native_staging_bytes,
            NATIVE_STAGING_LIMIT,
        )?;
        limit(
            geometry,
            Category::PreparedStaging,
            prepared_staging_bytes,
            PREPARED_STAGING_LIMIT,
        )?;
        let aggregate = aligned_bytes(geometry, q, 8, Category::SoftwarePcm)?;
        let movable = mul(geometry, aggregate, MOVABLE_SLOTS, Category::SoftwarePcm)?;
        let publication = mul(
            geometry,
            aligned_bytes(geometry, p, 8, Category::SoftwarePcm)?,
            PUBLICATION_SLOTS,
            Category::SoftwarePcm,
        )?;
        let software = add(
            geometry,
            add(geometry, movable, aggregate, Category::SoftwarePcm)?,
            publication,
            Category::SoftwarePcm,
        )?;
        let software_frames = add(
            geometry,
            mul(geometry, q, MOVABLE_SLOTS + 1, Category::SoftwareFrames)?,
            mul(geometry, p, PUBLICATION_SLOTS, Category::SoftwareFrames)?,
            Category::SoftwareFrames,
        )?;
        limit(
            geometry,
            Category::SoftwarePcm,
            software,
            SOFTWARE_PCM_LIMIT,
        )?;
        limit(
            geometry,
            Category::SoftwareFrames,
            software_frames,
            geometry.rate as usize / 2,
        )?;
        let continuing_start_frames = add(
            geometry,
            mul(geometry, geometry.buffer_frames, 2, Category::Coverage)?,
            q,
            Category::Coverage,
        )?;
        let raw_piece_bound = add(
            geometry,
            geometry.buffer_frames.div_ceil(q),
            4,
            Category::Geometry,
        )?;
        Ok(Self {
            geometry,
            slot_frames: q,
            publication_frames: p,
            arithmetic_frames: q.min(MAX_QUANTUM),
            charges: Charges {
                movable_bytes: movable,
                aggregation_bytes: aggregate,
                publication_bytes: publication,
                software_pcm_bytes: software,
                software_frames,
                native_staging_bytes,
                prepared_staging_bytes,
            },
            high_software_frames: mul(geometry, MOVABLE_SLOTS, q, Category::Coverage)?,
            continuing_start_frames,
            raw_piece_bound,
        })
    }
    pub fn geometry(self) -> Geometry {
        self.geometry
    }
    pub fn slot_frames(self) -> usize {
        self.slot_frames
    }
    pub fn publication_frames(self) -> usize {
        self.publication_frames
    }
    pub fn arithmetic_frames(self) -> usize {
        self.arithmetic_frames
    }
    pub fn charges(self) -> Charges {
        self.charges
    }
    pub fn low_software_frames(self) -> usize {
        self.slot_frames
    }
    pub fn high_software_frames(self) -> usize {
        self.high_software_frames
    }
    pub fn continuing_start_frames(self) -> usize {
        self.continuing_start_frames
    }
    pub fn raw_piece_bound(self) -> usize {
        self.raw_piece_bound
    }
    pub fn slices_per_turn(self) -> usize {
        self.slot_frames.div_ceil(self.arithmetic_frames)
    }

    /// Bind actual constructed pool charges before publication. A narrower
    /// representation stays charged against the F64 future reservation.
    pub fn validate_allocations(self, movable: usize, publication: usize) -> Result<(), PlanError> {
        for (category, allocated, reserved) in [
            (
                Category::MovableAllocation,
                movable,
                self.charges.movable_bytes,
            ),
            (
                Category::PublicationAllocation,
                publication,
                self.charges.publication_bytes,
            ),
        ] {
            if allocated > reserved {
                return Err(PlanError::AllocationMismatch {
                    category,
                    allocated,
                    reserved,
                });
            }
        }
        Ok(())
    }
}

fn mul(g: Geometry, a: usize, b: usize, category: Category) -> Result<usize, PlanError> {
    a.checked_mul(b).ok_or(PlanError::Overflow {
        category,
        geometry: g,
    })
}
fn add(g: Geometry, a: usize, b: usize, category: Category) -> Result<usize, PlanError> {
    a.checked_add(b).ok_or(PlanError::Overflow {
        category,
        geometry: g,
    })
}
fn aligned_bytes(
    g: Geometry,
    frames: usize,
    width: usize,
    c: Category,
) -> Result<usize, PlanError> {
    let bytes = mul(g, mul(g, frames, g.channels, c)?, width, c)?;
    Ok(add(g, bytes, 63, c)? / 64 * 64)
}
fn limit(
    g: Geometry,
    category: Category,
    required: usize,
    allowed: usize,
) -> Result<(), PlanError> {
    if required > allowed {
        Err(PlanError::Limit {
            category,
            required,
            allowed,
            geometry: g,
        })
    } else {
        Ok(())
    }
}

/// Counts follow ownership transfers of already identity-checked disjoint
/// content intervals. This counter does not establish interval identity or
/// authorize source publication; those proofs remain in worker/transaction.
/// Silence never enters these counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    accepted: usize,
    assembling: usize,
    queued: usize,
    produced: usize,
}
impl Coverage {
    pub fn accepted(self) -> usize {
        self.accepted
    }
    pub fn assembling(self) -> usize {
        self.assembling
    }
    pub fn queued(self) -> usize {
        self.queued
    }
    pub fn produced(self) -> usize {
        self.produced
    }
    pub fn total(self) -> Option<usize> {
        self.accepted
            .checked_add(self.assembling)?
            .checked_add(self.queued)?
            .checked_add(self.produced)
    }
    pub fn continuing_start_ready(self, plan: TransportPlan) -> bool {
        self.accepted >= plan.geometry.buffer_frames
            && self.assembling >= plan.geometry.buffer_frames
            && self
                .queued
                .checked_add(self.produced)
                .is_some_and(|n| n >= plan.slot_frames)
    }
    pub fn produce(&mut self, plan: TransportPlan, frames: usize) -> Result<(), PlanError> {
        let next = add(plan.geometry, self.produced, frames, Category::Coverage)?;
        let software = add(plan.geometry, next, self.queued, Category::Coverage)?;
        let cap = plan.charges.software_frames;
        limit(plan.geometry, Category::Coverage, software, cap)?;
        self.produced = next;
        Ok(())
    }
    pub fn publish(&mut self, plan: TransportPlan, frames: usize) -> Result<(), PlanError> {
        let next = add(plan.geometry, self.queued, frames, Category::Coverage)?;
        limit(
            plan.geometry,
            Category::Coverage,
            next,
            plan.high_software_frames,
        )?;
        transfer(&mut self.produced, &mut self.queued, frames)
    }
    pub fn assemble(&mut self, plan: TransportPlan, frames: usize) -> Result<(), PlanError> {
        let next = add(plan.geometry, self.assembling, frames, Category::Coverage)?;
        limit(
            plan.geometry,
            Category::Coverage,
            next,
            plan.geometry.buffer_frames,
        )?;
        transfer(&mut self.queued, &mut self.assembling, frames)
    }
    pub fn accept(&mut self, plan: TransportPlan, frames: usize) -> Result<(), PlanError> {
        let next = add(plan.geometry, self.accepted, frames, Category::Coverage)?;
        limit(
            plan.geometry,
            Category::Coverage,
            next,
            plan.geometry.buffer_frames,
        )?;
        transfer(&mut self.assembling, &mut self.accepted, frames)
    }
    pub fn consume(&mut self, frames: usize) -> Result<(), PlanError> {
        self.accepted = self
            .accepted
            .checked_sub(frames)
            .ok_or(PlanError::CoverageUnderflow)?;
        Ok(())
    }
}
fn transfer(from: &mut usize, to: &mut usize, n: usize) -> Result<(), PlanError> {
    let source = from.checked_sub(n).ok_or(PlanError::CoverageUnderflow)?;
    let destination = to.checked_add(n).ok_or(PlanError::CoverageOverflow)?;
    *from = source;
    *to = destination;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(rate: u32, channels: usize, buffer: usize) -> Result<TransportPlan, PlanError> {
        TransportPlan::new(Geometry::new(rate, channels, 4, buffer, 1)?)
    }
    #[test]
    fn t_rate7350_geometry_binds_actual_pools_and_retains_original_byte_time_fences() {
        let layout = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
        for rate in [7350, 7351, 7999, 8000, pcm::MAX_SAMPLE_RATE] {
            let buffer = (rate as usize).div_ceil(20).min(512);
            let p = TransportPlan::from_layout(rate, layout, pcm::Encoding::Float32, buffer, 1)
                .unwrap();
            assert_eq!(p.geometry().rate(), rate);
            assert!(p.charges().software_pcm_bytes <= SOFTWARE_PCM_LIMIT);
            assert!(p.charges().software_frames <= rate as usize / 2);
            assert!(p.charges().native_staging_bytes <= NATIVE_STAGING_LIMIT);
            assert!(p.charges().prepared_staging_bytes <= PREPARED_STAGING_LIMIT);
            assert!(p.arithmetic_frames() <= MAX_QUANTUM);
            let movable = pcm::BlockPool::new(
                pcm::PoolPlan::new(
                    layout,
                    rate,
                    [pcm::Representation::F64; MOVABLE_SLOTS],
                    p.slot_frames(),
                )
                .unwrap(),
            )
            .unwrap();
            let publication = pcm::BlockPool::new(
                pcm::PoolPlan::new(
                    layout,
                    rate,
                    [pcm::Representation::F64; PUBLICATION_SLOTS],
                    p.publication_frames(),
                )
                .unwrap(),
            )
            .unwrap();
            p.validate_allocations(
                movable.plan().charged_bytes(),
                publication.plan().charged_bytes(),
            )
            .unwrap();
            assert!(movable.allocated_payload_bytes() <= p.charges().movable_bytes);
            assert!(publication.allocated_payload_bytes() <= p.charges().publication_bytes);
            assert!(matches!(
                TransportPlan::new(Geometry::new(rate, 18, 8, 65536, 1).unwrap()),
                Err(PlanError::Limit {
                    category: Category::NativeStaging,
                    allowed: NATIVE_STAGING_LIMIT,
                    ..
                })
            ));
        }
        for rate in [
            0,
            1,
            pcm::MIN_SAMPLE_RATE - 1,
            pcm::MAX_SAMPLE_RATE + 1,
            u32::MAX,
        ] {
            assert!(matches!(
                Geometry::new(rate, 2, 4, 512, 128),
                Err(PlanError::InvalidGeometry(_))
            ));
        }
    }

    #[test]
    fn formerly_refused_geometries_fit_without_larger_limits() {
        for (r, c, b, q, frames, bytes, native, prepared) in [
            (48000, 2, 2880, 240, 4080, 65280, 23040, 46080),
            (192000, 8, 9600, 512, 8704, 557056, 307200, 614400),
            (48000, 18, 2880, 240, 4080, 587520, 207360, 414720),
            (8000, 1, 3, 40, 680, 5440, 64, 64),
        ] {
            let p = plan(r, c, b).unwrap();
            assert_eq!(
                (
                    p.slot_frames(),
                    p.charges.software_frames,
                    p.charges.software_pcm_bytes,
                    p.charges.native_staging_bytes,
                    p.charges.prepared_staging_bytes
                ),
                (q, frames, bytes, native, prepared)
            );
            assert!(p.arithmetic_frames() <= 256);
            assert!(p.slices_per_turn() <= 2);
        }
        assert!(plan(48000, 2, 2880).unwrap().raw_piece_bound() > MOVABLE_SLOTS);
        assert!(matches!(
            plan(192000, 18, 9600),
            Err(PlanError::Limit {
                category: Category::NativeStaging,
                required: 691200,
                allowed: 524288,
                ..
            })
        ));
    }
    #[test]
    fn constructed_pcm_layouts_match_reservations_for_all_known_roles() {
        let layout = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
        let p =
            TransportPlan::from_layout(48000, layout, pcm::Encoding::Float32, 2880, 480).unwrap();
        let movable = pcm::PoolPlan::new(
            layout,
            48000,
            [pcm::Representation::F64; 8],
            p.slot_frames(),
        )
        .unwrap();
        let publication = pcm::PoolPlan::new(
            layout,
            48000,
            [pcm::Representation::F64; 8],
            p.publication_frames(),
        )
        .unwrap();
        assert_eq!(movable.charged_bytes(), p.charges.movable_bytes);
        assert_eq!(publication.charged_bytes(), p.charges.publication_bytes);
        let actual_movable = pcm::BlockPool::new(movable).unwrap();
        let actual_publication = pcm::BlockPool::new(publication).unwrap();
        p.validate_allocations(
            actual_movable.plan().charged_bytes(),
            actual_publication.plan().charged_bytes(),
        )
        .unwrap();
        assert_eq!(p.charges.software_pcm_bytes, 587520);
        assert_eq!(
            p.validate_pcm_layout(pcm::Conventional::Stereo.layout(), pcm::Encoding::Float32),
            Err(PlanError::PcmLayoutMismatch)
        );
    }
    #[test]
    fn staging_exact_edge_and_alignment_successor_are_distinct() {
        let exact = plan(48000, 2, 65536).unwrap();
        assert_eq!(exact.charges.native_staging_bytes, NATIVE_STAGING_LIMIT);
        assert_eq!(exact.charges.prepared_staging_bytes, PREPARED_STAGING_LIMIT);
        assert!(matches!(
            plan(48000, 2, 65537),
            Err(PlanError::Limit {
                category: Category::NativeStaging,
                required: 524352,
                ..
            })
        ));
        assert!(matches!(
            plan(48000, 2, usize::MAX),
            Err(PlanError::Overflow { .. })
        ));
    }
    #[test]
    fn actual_owner_charge_cannot_exceed_the_reserved_pool() {
        let p = plan(48000, 2, 2880).unwrap();
        assert!(
            p.validate_allocations(p.charges.movable_bytes, p.charges.publication_bytes)
                .is_ok()
        );
        assert!(matches!(
            p.validate_allocations(p.charges.movable_bytes + 1, 0),
            Err(PlanError::AllocationMismatch {
                category: Category::MovableAllocation,
                ..
            })
        ));
        assert!(matches!(
            p.validate_allocations(0, p.charges.publication_bytes + 1),
            Err(PlanError::AllocationMismatch {
                category: Category::PublicationAllocation,
                ..
            })
        ));
    }
    #[test]
    fn incremental_recycling_reaches_two_buffer_start_without_a_large_ring() {
        let p = plan(48000, 2, 2880).unwrap();
        let mut c = Coverage::default();
        for transaction in 0..2 {
            for _ in 0..12 {
                c.produce(p, 240).unwrap();
                c.publish(p, 240).unwrap();
                c.assemble(p, 240).unwrap();
            }
            assert_eq!(c.total(), Some((transaction + 1) * 2880));
            if transaction == 0 {
                c.accept(p, 2880).unwrap();
            }
        }
        assert!(!c.continuing_start_ready(p));
        c.produce(p, 240).unwrap();
        assert!(c.continuing_start_ready(p));
        assert_eq!(c.total(), Some(p.continuing_start_frames()));
        c.consume(2880).unwrap();
        c.accept(p, 2880).unwrap();
        assert_eq!(c.total(), Some(3120));
        let before = c;
        assert_eq!(c.assemble(p, 1), Err(PlanError::CoverageUnderflow));
        assert_eq!(c, before);
    }
    #[test]
    fn native_and_software_coverage_bounds_preserve_counts_on_rejection() {
        let p = plan(48000, 2, 3).unwrap();
        let mut c = Coverage::default();
        c.produce(p, 4).unwrap();
        c.publish(p, 4).unwrap();
        let before = c;
        assert!(matches!(
            c.assemble(p, 4),
            Err(PlanError::Limit {
                category: Category::Coverage,
                ..
            })
        ));
        assert_eq!(c, before);
        c.assemble(p, 3).unwrap();
        c.accept(p, 3).unwrap();
        c.assemble(p, 1).unwrap();
        let before = c;
        assert!(matches!(
            c.accept(p, 1),
            Err(PlanError::Limit {
                category: Category::Coverage,
                ..
            })
        ));
        assert_eq!(c, before);
        assert!(c.produce(p, p.charges.software_frames + 1).is_err());
        assert_eq!(c, before);
    }
    #[test]
    fn invalid_geometry_and_software_oversize_fail_before_allocation() {
        assert!(Geometry::new(48000, 19, 4, 2880, 480).is_err());
        assert!(Geometry::new(0, 2, 4, 2880, 480).is_err());
        assert!(Geometry::new(48000, 2, 4, 0, 480).is_err());
        let g = Geometry::new(48000, 2, 4, 2880, 480).unwrap();
        assert!(matches!(
            TransportPlan::for_slot_frames(g, 3000),
            Err(PlanError::Limit { .. })
        ));
    }
}

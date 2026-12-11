//! Bounded worker conversion and borrowed render packing. No backend or endpoint.
//! Every Pipeline operation (including cancel/reset/drop) is worker-only. PackPlan
//! is immutable and its borrowed pack method is render-safe; callers own fences.
#![forbid(unsafe_code)]

pub mod eq;

use kouphonic_pcm_core as pcm;
use kouphonic_resampler as src;
pub use pcm::{BlockPool, SlotToken};
pub use src::{FrameAdvance, FramePhase, SeekPlan};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Pcm(pcm::Error),
    Src(src::Fault),
    Identity,
    Discontinuity,
    Busy,
    Canceled,
    AfterEof,
    Extent,
    EqUnavailable,
    PhaseResetRequiresSetup,
}
impl From<pcm::Error> for Error {
    fn from(e: pcm::Error) -> Self {
        Self::Pcm(e)
    }
}
impl From<src::Fault> for Error {
    fn from(e: src::Fault) -> Self {
        Self::Src(e)
    }
}
pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversionConfig {
    pub source: pcm::StreamSpec,
    pub identity: pcm::Identity,
    pub output_rate: u32,
    pub output_layout: pcm::Layout,
    pub encoding: pcm::Encoding,
    pub precision: pcm::PrecisionPolicy,
    pub explicit_f64_stage: bool,
    pub include_lfe: pcm::IncludeLfe,
    pub lossless_integer_decoder: bool,
    /// Roadmap interface only: true refuses setup until an EQ stage is adopted.
    pub ordinary_eq: bool,
    pub phase: FramePhase,
    pub slot_frames: usize,
    pub native_period_frames: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Resources {
    /// All composition buffers plus the accepted SRC input/output scratch.
    pub processing_scratch_bytes: usize,
    pub filter_state_bytes: usize,
    pub prepared_pool_bytes: usize,
    /// Reserved separately; the later output owner allocates this exact staging.
    pub staging: pcm::StagingPlan,
    pub src: src::Admission,
}

/// Immutable setup facts sampled from a constructed Pipeline, including its
/// actual typed matrix and SRC owner. No public constructor, runtime permit or
/// codec qualification: the application must join source/provenance and output.
#[derive(Clone, Copy, Debug)]
pub struct ConversionFacts {
    config: ConversionConfig,
    representation: pcm::Representation,
    matrix: eq::MatrixBasis,
    resources: Resources,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum F32StereoConversion {
    Identity48,
    Src441To48,
}
/// Proved canonical ingress classes. Original signedness/container/alignment stay
/// in config.source.native; these classes describe signed-left I32 storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerF32Class {
    Valid8,
    Valid16,
    Valid24,
}
/// Startup operation in an actual initialized stereo F64 engine. This is not
/// native provenance, codec qualification, live admission or a timing witness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum F64StereoConversion {
    Identity48,
    Src441To48,
    Src96To48,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum F64NativeClass {
    Integer8,
    Integer16,
    Integer24,
    Integer32,
    F32,
    F64,
}
impl ConversionFacts {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn config(self) -> ConversionConfig {
        self.config
    }
    pub fn representation(self) -> pcm::Representation {
        self.representation
    }
    pub fn matrix(self) -> eq::MatrixBasis {
        self.matrix
    }
    /// General facts from the constructed owner. No endpoint, codec, bit-class,
    /// rate-pair or phase-zero whitelist is imposed by this description.
    pub fn selected_precision(self) -> pcm::Precision {
        self.config
            .precision
            .select(self.config.source.native, self.config.explicit_f64_stage)
    }
    pub fn active_channels(self) -> pcm::ChannelMask {
        self.matrix.active_channels()
    }
    pub fn eq_channels(self) -> pcm::ChannelMask {
        self.matrix.eq_channels()
    }
    pub fn arithmetic_quantum(self) -> usize {
        self.config.slot_frames.min(eq::ARITHMETIC_QUANTUM)
    }
    pub fn integer_bridge_required(self) -> bool {
        matches!(self.representation, pcm::Representation::I32 { .. })
    }
    pub fn resources(self) -> Resources {
        self.resources
    }
    /// Authenticate processing from the constructed typed engine, retaining
    /// original native packing and policy in config. Supplied callback storage
    /// may already be normalized F64; it never changes the original class.
    pub fn f64_stereo_startup(self) -> Option<(F64NativeClass, F64StereoConversion)> {
        let c = self.config;
        let class = match c.source.native {
            pcm::NativeSample::F32 => F64NativeClass::F32,
            pcm::NativeSample::F64 => F64NativeClass::F64,
            pcm::NativeSample::Integer(n) => match n.valid_bits() {
                8 => F64NativeClass::Integer8,
                16 => F64NativeClass::Integer16,
                24 => F64NativeClass::Integer24,
                32 => F64NativeClass::Integer32,
                _ => return None,
            },
        };
        if c.precision != pcm::PrecisionPolicy::ForceF64
            && !(c.precision == pcm::PrecisionPolicy::Adaptive
                && matches!(class, F64NativeClass::Integer32 | F64NativeClass::F64))
        {
            return None;
        }
        let stereo = pcm::Conventional::Stereo.layout();
        let expected = eq::MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(stereo, stereo, c.include_lfe).ok()?,
            c.source.rate,
            c.output_rate,
        )
        .ok()?;
        if c.source.layout != stereo
            || c.output_layout != stereo
            || c.output_rate != 48000
            || c.encoding != pcm::Encoding::Float32
            || c.explicit_f64_stage
            || c.ordinary_eq
            || c.phase != FramePhase::ZERO
            || self.representation != pcm::Representation::F64
            || self.matrix != expected
        {
            return None;
        }
        match c.source.rate {
            48000 if self.resources.src.taps == 0 => Some((class, F64StereoConversion::Identity48)),
            44100 if self.resources.src.taps == 256 => {
                Some((class, F64StereoConversion::Src441To48))
            }
            96000 if self.resources.src.taps == 512 => {
                Some((class, F64StereoConversion::Src96To48))
            }
            _ => None,
        }
    }
    /// Processing shape only, independent of codec/backend names. Numerical,
    /// steady cost, initialized output and source identities remain caller gates.
    pub fn f32_stereo_startup(self) -> Option<F32StereoConversion> {
        (self.config.source.native == pcm::NativeSample::F32)
            .then(|| self.stereo_f32_shape())
            .flatten()
    }
    /// Existing providers lend canonical signed-left I32 regardless of original
    /// file packing. No second raw-container normalization belongs here.
    /// Unproved intermediate bit depths and above24 are intentionally excluded.
    pub fn integer_f32_stereo_startup(self) -> Option<(IntegerF32Class, F32StereoConversion)> {
        let pcm::NativeSample::Integer(native) = self.config.source.native else {
            return None;
        };
        let class = match native.valid_bits() {
            8 => IntegerF32Class::Valid8,
            16 => IntegerF32Class::Valid16,
            24 => IntegerF32Class::Valid24,
            _ => return None,
        };
        Some((class, self.stereo_f32_shape()?))
    }
    fn stereo_f32_shape(self) -> Option<F32StereoConversion> {
        let c = self.config;
        let stereo = pcm::Conventional::Stereo.layout();
        let expected = eq::MatrixBasis::from_matrix(
            &pcm::Matrix::<f32>::new(stereo, stereo, c.include_lfe).ok()?,
            c.source.rate,
            c.output_rate,
        )
        .ok()?;
        if c.source.layout != stereo
            || c.output_layout != stereo
            || c.output_rate != 48000
            || c.encoding != pcm::Encoding::Float32
            || c.precision != pcm::PrecisionPolicy::Adaptive
            || c.explicit_f64_stage
            || c.ordinary_eq
            || c.phase != FramePhase::ZERO
            || self.representation != pcm::Representation::F32
            || self.matrix != expected
        {
            return None;
        }
        match c.source.rate {
            48000 if self.resources.src.taps == 0 => Some(F32StereoConversion::Identity48),
            44100 if self.resources.src.taps == 256 => Some(F32StereoConversion::Src441To48),
            _ => None,
        }
    }
}

/// Validated immutable conversion plan. No support probe/tuple downgrade occurs.
#[derive(Clone, Debug)]
pub struct Plan {
    config: ConversionConfig,
    representation: pcm::Representation,
    pool: pcm::PoolPlan,
    resources: Resources,
    active: pcm::ChannelMask,
    integer_route: bool,
}
impl Plan {
    pub fn new(config: ConversionConfig) -> Result<Self> {
        Self::build(config, false)
    }
    /// Construct float processing storage directly in the selected precision.
    /// The legacy ordinary_eq flag still does not install an EQ stage.
    pub fn for_processing(config: ConversionConfig) -> Result<Self> {
        Self::build(config, true)
    }
    fn build(config: ConversionConfig, float_processing: bool) -> Result<Self> {
        config.source.validate()?;
        if config.identity.spec_revision != config.source.revision {
            return Err(Error::Identity);
        }
        if config.ordinary_eq {
            return Err(Error::EqUnavailable);
        }
        let c = src::Config {
            source_rate: config.source.rate,
            output_rate: config.output_rate,
            channels: config.output_layout.channels(),
        };
        c.budget(0, config.phase)?;
        let matrix = pcm::Matrix::<f64>::new(
            config.source.layout,
            config.output_layout,
            config.include_lfe,
        )?;
        let integer_route = !float_processing
            && !config.explicit_f64_stage
            && pcm::integer_bypass(
                config.source.native,
                &matrix,
                config.encoding,
                pcm::Gain::new(1.0, false)?,
                pcm::BypassConditions {
                    lossless_integer_decoder: config.lossless_integer_decoder,
                    policy: config.precision,
                    source_rate: config.source.rate,
                    output_rate: config.output_rate,
                    mutating_dsp: false,
                    ramp_active: false,
                },
            );
        let precision = config
            .precision
            .select(config.source.native, config.explicit_f64_stage);
        let representation = if integer_route {
            let pcm::NativeSample::Integer(s) = config.source.native else {
                unreachable!()
            };
            pcm::Representation::I32 {
                valid_bits: s.valid_bits(),
            }
        } else if precision == pcm::Precision::F64 {
            pcm::Representation::F64
        } else {
            pcm::Representation::F32
        };
        let pool = pcm::PoolPlan::for_policy(
            config.output_layout,
            config.output_rate,
            [representation; 8],
            config.slot_frames,
            config.precision,
        )?;
        let mut staging = pcm::StagingPlan::new(
            config.native_period_frames,
            config.output_layout,
            config.encoding,
            representation,
        )?;
        // Preserve the admitted staging reservation for existing callers. Range
        // packing needs only the requested prefix, at most one native period.
        staging.prepared_bytes = staging.prepared_bytes.max(pcm::align_up(
            pcm::byte_count(
                config.slot_frames,
                config.output_layout.channels(),
                representation.bytes(),
            )?,
            64,
        )?);
        if staging.prepared_bytes > 1024 * 1024 {
            return Err(pcm::Error::Capacity.into());
        }
        let admission = if representation == pcm::Representation::F64 {
            src::admit::<f64>(c, config.phase)?
        } else {
            src::admit::<f32>(c, config.phase)?
        };
        let width = representation.bytes();
        let planar_samples = if config.source.rate == config.output_rate {
            0
        } else {
            src::CHUNK * c.channels
        };
        let composition_samples = src::CHUNK * (config.source.layout.channels() + c.channels)
            + planar_samples
            + admission.output_capacity_frames * c.channels;
        let scratch = if integer_route {
            src::CHUNK * (config.source.layout.channels() + c.channels) * width
        } else {
            composition_samples * width + admission.scratch_bytes
        };
        if scratch > pcm::SCRATCH_BYTES {
            return Err(pcm::Error::Capacity.into());
        }
        // Confirm rational inverse mapping at setup without imposing an absolute
        // float position or an extra denominator/ordinal limit.
        source_floor(0, config)?;
        Ok(Self {
            config,
            representation,
            pool: pool.clone(),
            active: matrix.active_channels(),
            integer_route,
            resources: Resources {
                processing_scratch_bytes: scratch,
                filter_state_bytes: if integer_route {
                    0
                } else {
                    admission.filter_state_bytes
                },
                prepared_pool_bytes: pool.charged_bytes(),
                staging,
                src: admission,
            },
        })
    }
    pub fn config(&self) -> ConversionConfig {
        self.config
    }
    pub fn representation(&self) -> pcm::Representation {
        self.representation
    }
    pub fn resources(&self) -> Resources {
        self.resources
    }
    pub fn pool_plan(&self) -> pcm::PoolPlan {
        self.pool.clone()
    }
    pub fn pack_plan(&self) -> PackPlan {
        PackPlan { plan: self.clone() }
    }
}

/// Actual borrowed PCM storage, independent of the original StreamSpec.native.
/// I32 is backend-normalized left-aligned native integer PCM. F32 is native f32.
/// F64 is native f64 OR already normalized/materialized f64 for an F64 plan;
/// the latter retains its original native f32/integer provenance in StreamSpec.
/// No ordinary matrix/SRC/master gain may have been applied upstream of ingress.
#[derive(Clone, Copy)]
pub enum SuppliedSamples<'a> {
    I32(pcm::Samples<'a, i32>),
    F32(pcm::Samples<'a, f32>),
    F64(pcm::Samples<'a, f64>),
}
/// Compatibility spelling; the variants describe supplied storage, not provenance.
pub use SuppliedSamples as NativeSamples;

pub struct Input<'a> {
    pub samples: SuppliedSamples<'a>,
    pub frames: usize,
    pub source_start: u64,
    pub spec: pcm::StreamSpec,
    pub identity: pcm::Identity,
}
impl Input<'_> {
    fn validate(&self, plan: &Plan, next: u64) -> Result<()> {
        let c = plan.config;
        if self.identity != c.identity || self.spec != c.source {
            return Err(Error::Identity);
        }
        if self.source_start != next {
            return Err(Error::Discontinuity);
        }
        if self.frames > src::CHUNK {
            return Err(src::Fault::ChunkLimit.into());
        }
        let end = next
            .checked_add(self.frames as u64)
            .ok_or(pcm::Error::Overflow)?;
        if c.source.exact_presentation_total.is_some_and(|n| end > n) {
            return Err(Error::Extent);
        }
        let planar = match &self.samples {
            SuppliedSamples::I32(s) if matches!(c.source.native, pcm::NativeSample::Integer(_)) => {
                matches!(s, pcm::Samples::Planar(_))
            }
            SuppliedSamples::F32(s) if c.source.native == pcm::NativeSample::F32 => {
                matches!(s, pcm::Samples::Planar(_))
            }
            // Already materialized f64 must enter an admitted f64 pipeline. It
            // is copied as normalized PCM, never re-normalized from native bits
            // or narrowed to fit an F32/I32 plan. Native facts remain untouched.
            SuppliedSamples::F64(s) if plan.representation == pcm::Representation::F64 => {
                matches!(s, pcm::Samples::Planar(_))
            }
            _ => return Err(pcm::Error::Precision.into()),
        };
        if planar != (c.source.organization == pcm::Organization::Planar) {
            return Err(Error::Identity);
        }
        Ok(())
    }
}

fn zeroed<T: Copy + Default>(len: usize) -> Result<Box<[T]>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| pcm::Error::Allocation)?;
    v.resize(len, T::default());
    Ok(v.into_boxed_slice())
}

// Derived once from the immutable, precision-selected matrix. A compact source
// index retains exact placement (including signed zero) without scanning the
// same coefficients for every decoded chunk. No extra heap owner or PCM storage.
enum FloatMapping {
    Identity,
    Placement([u8; pcm::MAX_CHANNELS]),
    Weighted,
}
impl FloatMapping {
    const SILENT: u8 = u8::MAX;

    fn new<T: pcm::Sample>(matrix: &pcm::Matrix<T>) -> Self {
        let mut rows = [Self::SILENT; pcm::MAX_CHANNELS];
        for (r, row) in rows[..matrix.target().channels()].iter_mut().enumerate() {
            for s in 0..matrix.source().channels() {
                let coefficient = matrix.coefficient(r, s).expect("known row").to_f64();
                if coefficient == 1.0 && *row == Self::SILENT {
                    *row = s as u8;
                } else if coefficient != 0.0 {
                    return Self::Weighted;
                }
            }
        }
        if matrix.source().channels() == matrix.target().channels()
            && rows[..matrix.target().channels()]
                .iter()
                .enumerate()
                .all(|(r, &s)| usize::from(s) == r)
        {
            Self::Identity
        } else {
            Self::Placement(rows)
        }
    }
}

struct Float<T: pcm::Sample + src::Scalar> {
    core: src::Core<T>,
    matrix: pcm::Matrix<T>,
    mapping: FloatMapping,
    native: Box<[T]>,
    mapped: Box<[T]>,
    planes: Box<[T]>,
    pending: Box<[T]>,
}
impl<T: pcm::Sample + src::Scalar> Float<T> {
    fn new(plan: &Plan) -> Result<Self> {
        let c = plan.config;
        let core = src::Core::new(
            src::Config {
                source_rate: c.source.rate,
                output_rate: c.output_rate,
                channels: c.output_layout.channels(),
            },
            c.phase,
        )?;
        let admission = core.admission();
        // The preallocation formula must stay identical to the adopted core.
        if admission.scratch_bytes != plan.resources.src.scratch_bytes
            || admission.filter_state_bytes != plan.resources.src.filter_state_bytes
            || admission.output_capacity_frames != plan.resources.src.output_capacity_frames
        {
            return Err(src::Fault::InternalInvariant.into());
        }
        let matrix = pcm::Matrix::new(c.source.layout, c.output_layout, c.include_lfe)?;
        let mapping = FloatMapping::new(&matrix);
        // Equal-rate push retains interleaved pending PCM and never transposes
        // through this buffer. Rate-changing owners retain the full fixed bank.
        let planar_samples = if core.is_identity() {
            0
        } else {
            src::CHUNK * c.output_layout.channels()
        };
        Ok(Self {
            core,
            matrix,
            mapping,
            native: zeroed(src::CHUNK * c.source.layout.channels())?,
            mapped: zeroed(src::CHUNK * c.output_layout.channels())?,
            planes: zeroed(planar_samples)?,
            pending: zeroed(admission.output_capacity_frames * c.output_layout.channels())?,
        })
    }
    fn push(&mut self, input: &Input<'_>, plan: &Plan) -> Result<usize> {
        let c = plan.config;
        let policy = if c.explicit_f64_stage {
            pcm::PrecisionPolicy::ForceF64
        } else {
            c.precision
        };
        let out = &mut self.native[..input.frames * c.source.layout.channels()];
        match input.samples {
            SuppliedSamples::I32(samples) => {
                let pcm::NativeSample::Integer(spec) = c.source.native else {
                    return Err(Error::Identity);
                };
                pcm::integer_to_float(
                    pcm::PcmView::new(samples, input.frames, c.source.layout)?,
                    spec.valid_bits(),
                    policy,
                    out,
                )?;
            }
            SuppliedSamples::F32(samples) => pcm::copy_float(
                pcm::NativeFloatView::F32(pcm::PcmView::new(
                    samples,
                    input.frames,
                    c.source.layout,
                )?),
                policy,
                c.explicit_f64_stage,
                out,
            )?,
            SuppliedSamples::F64(samples) => pcm::copy_float(
                pcm::NativeFloatView::F64(pcm::PcmView::new(
                    samples,
                    input.frames,
                    c.source.layout,
                )?),
                policy,
                c.explicit_f64_stage,
                out,
            )?,
        }
        let channels = c.output_layout.channels();
        // Unity semantic placement/permutation copies scalar bits directly.
        // In particular, summing +0 with -0 must not change an identity sample.
        match &self.mapping {
            FloatMapping::Identity => self.mapped[..out.len()].copy_from_slice(out),
            FloatMapping::Placement(rows) => {
                for f in 0..input.frames {
                    for (r, &source) in rows[..channels].iter().enumerate() {
                        self.mapped[f * channels + r] = if source == FloatMapping::SILENT {
                            T::default()
                        } else {
                            out[f * c.source.layout.channels() + usize::from(source)]
                        };
                    }
                }
            }
            FloatMapping::Weighted => self.matrix.apply(
                pcm::PcmView::new(
                    pcm::Samples::Interleaved(out),
                    input.frames,
                    c.source.layout,
                )?,
                &mut self.mapped[..input.frames * channels],
            )?,
        }
        if self.core.is_identity() {
            // Pipeline owns the checked rational counts, EOF and backpressure.
            // Equal-rate seek has anchor == target and no suppressed preroll.
            // Retain owned pending storage: the decoder borrow ends at push.
            let mapped = &self.mapped[..input.frames * channels];
            if mapped.iter().any(|v| !pcm::Sample::finite(*v)) {
                return Err(src::Fault::NonfinitePcm.into());
            }
            self.pending[..mapped.len()].copy_from_slice(mapped);
            return Ok(input.frames);
        }
        for channel in 0..channels {
            for frame in 0..input.frames {
                self.planes[channel * src::CHUNK + frame] = self.mapped[frame * channels + channel];
            }
        }
        let planes: [&[T]; pcm::MAX_CHANNELS] = core::array::from_fn(|i| {
            if i < channels {
                &self.planes[i * src::CHUNK..i * src::CHUNK + input.frames]
            } else {
                &[]
            }
        });
        let block = self.core.push(&planes[..channels])?;
        interleave(block, channels, &mut self.pending)
    }
    fn finish(&mut self, channels: usize) -> Result<(usize, bool)> {
        if self.core.is_identity() {
            // Every identity sample is already pending/published. The caller
            // validates actual extent and forbids EOF while pending is owned.
            return Ok((0, true));
        }
        let block = self.core.finish()?;
        let done = block.done;
        Ok((interleave(block, channels, &mut self.pending)?, done))
    }
}
fn interleave<T: pcm::Sample + src::Scalar>(
    block: src::Block<'_, T>,
    channels: usize,
    out: &mut [T],
) -> Result<usize> {
    if block.frames * channels > out.len() {
        return Err(src::Fault::InternalInvariant.into());
    }
    for f in 0..block.frames {
        for c in 0..channels {
            out[f * channels + c] = block.planes[c][f];
        }
    }
    Ok(block.frames)
}

struct Integer {
    matrix: pcm::Matrix<f64>,
    native: Box<[i32]>,
    pending: Box<[i32]>,
}
impl Integer {
    fn new(plan: &Plan) -> Result<Self> {
        let c = plan.config;
        Ok(Self {
            matrix: pcm::Matrix::new(c.source.layout, c.output_layout, c.include_lfe)?,
            native: zeroed(src::CHUNK * c.source.layout.channels())?,
            pending: zeroed(src::CHUNK * c.output_layout.channels())?,
        })
    }
    fn push(&mut self, input: &Input<'_>, plan: &Plan) -> Result<usize> {
        let SuppliedSamples::I32(s) = input.samples else {
            return Err(Error::Identity);
        };
        let pcm::NativeSample::Integer(spec) = plan.config.source.native else {
            return Err(Error::Identity);
        };
        let view = pcm::PcmView::new(s, input.frames, input.spec.layout)?;
        let raw = &mut self.native[..input.frames * input.spec.layout.channels()];
        view.copy_interleaved(raw)?;
        let padding = if spec.valid_bits() == 32 {
            0
        } else {
            u32::MAX >> spec.valid_bits()
        };
        if raw.iter().any(|n| *n as u32 & padding != 0) {
            return Err(pcm::Error::Format.into());
        }
        self.matrix.apply_integer(
            pcm::PcmView::new(
                pcm::Samples::Interleaved(raw),
                input.frames,
                input.spec.layout,
            )?,
            &mut self.pending[..input.frames * plan.config.output_layout.channels()],
        )?;
        Ok(input.frames)
    }
}

// One fixed inline owner, charged by its current actual size. The
// precision variants intentionally retain typed inline matrices, not another
// heap allocation/indirection merely to equalize enum variant sizes.
#[allow(clippy::large_enum_variant)]
enum Engine {
    F32(Float<f32>),
    F64(Float<f64>),
    I32(Integer),
}

/// Prepared on the worker while its original integer engine remains charged.
/// No published slot is changed. Consuming this owner establishes W below.
pub struct FloatBridge {
    from: ConversionConfig,
    plan: Plan,
    engine: Engine,
}
impl FloatBridge {
    /// Worker-only immutable observation of this constructed replacement owner.
    /// Does not apply the bridge, advance PCM, establish W, or grant currency/
    /// publication authority. Retain/charge this owner through real retirement.
    pub fn conversion_facts(&self) -> Result<ConversionFacts> {
        if self.from != self.plan.config {
            return Err(Error::Identity);
        }
        constructed_conversion_facts(&self.plan, &self.engine)
    }
    pub fn replacement_resources(&self) -> Resources {
        self.plan.resources()
    }
    pub fn representation(&self) -> pcm::Representation {
        self.plan.representation()
    }
    pub const INLINE_BYTES: usize = std::mem::size_of::<Self>();
}
#[derive(Clone, Copy, Debug)]
pub struct WorkerConversionCut {
    pub identity: pcm::Identity,
    pub output_ordinal: u64,
    pub source_next: u64,
    pub old_representation: pcm::Representation,
    pub new_representation: pcm::Representation,
    pub native: pcm::NativeSample,
    pub precision: pcm::Precision,
    pub phase: FramePhase,
}
/// Actual supplied worker-publication allocation, inspected after construction.
#[derive(Clone, Copy, Debug)]
pub struct PublicationFacts {
    frames: usize,
    payload_bytes: usize,
    reservation_bytes: usize,
}
impl PublicationFacts {
    pub fn frames(self) -> usize {
        self.frames
    }
    pub fn payload_bytes(self) -> usize {
        self.payload_bytes
    }
    pub fn reservation_bytes(self) -> usize {
        self.reservation_bytes
    }
}
/// Own one per active producer. No pool/queue ownership or final token drop here.
pub struct Pipeline {
    plan: Plan,
    engine: Engine,
    source_next: u64,
    output_next: u64,
    pending_frames: usize,
    pending_offset: usize,
    eof: bool,
    done: bool,
    fault: Option<Error>,
}
impl Pipeline {
    pub const INLINE_BYTES: usize = std::mem::size_of::<Self>();
    pub fn new(plan: Plan) -> Result<Self> {
        let engine = match plan.representation {
            pcm::Representation::F32 => Engine::F32(Float::new(&plan)?),
            pcm::Representation::F64 => Engine::F64(Float::new(&plan)?),
            pcm::Representation::I32 { .. } => Engine::I32(Integer::new(&plan)?),
        };
        Ok(Self {
            plan,
            engine,
            source_next: 0,
            output_next: 0,
            pending_frames: 0,
            pending_offset: 0,
            eof: false,
            done: false,
            fault: None,
        })
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    /// Setup/worker-only inspection; no allocation, new converter or inference
    /// from requested configuration in place of the actual initialized engine.
    pub fn conversion_facts(&self) -> Result<ConversionFacts> {
        constructed_conversion_facts(&self.plan, &self.engine)
    }
    /// Worker-only. Float storage is allocated before any representation cut.
    /// Caller charges both original and replacement until this owner is consumed.
    pub fn prepare_float_bridge(&self) -> Result<FloatBridge> {
        self.check()?;
        if !matches!(self.engine, Engine::I32(_))
            || self.plan.config.source.rate != self.plan.config.output_rate
        {
            return Err(pcm::Error::Precision.into());
        }
        let plan = Plan::for_processing(self.plan.config)?;
        let engine = match plan.representation {
            pcm::Representation::F32 => Engine::F32(Float::new(&plan)?),
            pcm::Representation::F64 => Engine::F64(Float::new(&plan)?),
            _ => return Err(Error::Identity),
        };
        Ok(FloatBridge {
            from: self.plan.config,
            plan,
            engine,
        })
    }
    /// Establish the exact next-unpublished ordinal. Already published I32 slots
    /// retain their bytes/type. Pending integer samples normalize directly to the
    /// selected precision, without source reopen or a resampling/phase reset.
    /// Original and unused bridge storage retire here on the worker only.
    pub fn apply_float_bridge(&mut self, mut bridge: FloatBridge) -> Result<WorkerConversionCut> {
        self.check()?;
        if self.plan.config != bridge.from {
            return Err(Error::Identity);
        }
        let Engine::I32(old) = &self.engine else {
            return Err(pcm::Error::Precision.into());
        };
        let pcm::NativeSample::Integer(native) = self.plan.config.source.native else {
            return Err(Error::Identity);
        };
        let c = self.plan.config;
        let remaining = self.pending_frames();
        let channels = c.output_layout.channels();
        let start = self.pending_offset * channels;
        let samples = &old.pending[start..start + remaining * channels];
        let view = pcm::PcmView::new(
            pcm::Samples::Interleaved(samples),
            remaining,
            c.output_layout,
        )?;
        match &mut bridge.engine {
            Engine::F32(new) => pcm::integer_to_float(
                view,
                native.valid_bits(),
                c.precision,
                &mut new.pending[..samples.len()],
            )?,
            Engine::F64(new) => pcm::integer_to_float(
                view,
                native.valid_bits(),
                pcm::PrecisionPolicy::ForceF64,
                &mut new.pending[..samples.len()],
            )?,
            _ => return Err(Error::Identity),
        }
        let cut = WorkerConversionCut {
            identity: c.identity,
            output_ordinal: self.output_next,
            source_next: self.source_next,
            old_representation: self.plan.representation,
            new_representation: bridge.plan.representation,
            native: c.source.native,
            precision: c.precision.select(c.source.native, c.explicit_f64_stage),
            phase: c.phase,
        };
        self.engine = bridge.engine;
        self.plan = bridge.plan;
        self.pending_frames = remaining;
        self.pending_offset = 0;
        Ok(cut)
    }
    pub fn publication_pool_plan(&self) -> Result<pcm::PoolPlan> {
        let c = self.plan.config;
        Ok(pcm::PoolPlan::for_policy(
            c.output_layout,
            c.output_rate,
            [self.plan.representation; pcm::POOL_SLOTS],
            c.slot_frames.min(512),
            c.precision,
        )?)
    }
    pub fn publication_facts(&self, pool: &BlockPool) -> Result<PublicationFacts> {
        let c = self.plan.config;
        let p = pool.plan();
        if p.layout() != c.output_layout
            || p.rate() != c.output_rate
            || p.frames_per_slot() > c.slot_frames.min(512)
            || !p.representations().contains(&self.plan.representation)
        {
            return Err(Error::Identity);
        }
        Ok(PublicationFacts {
            frames: p.frames_per_slot(),
            payload_bytes: pool.allocated_payload_bytes(),
            reservation_bytes: p.charged_bytes(),
        })
    }
    pub fn source_next(&self) -> u64 {
        self.source_next
    }
    pub fn output_next(&self) -> u64 {
        self.output_next
    }
    pub fn pending_frames(&self) -> usize {
        self.pending_frames - self.pending_offset
    }
    pub fn fault(&self) -> Option<Error> {
        self.fault
    }
    fn check(&self) -> Result<()> {
        self.fault.map_or(Ok(()), Err)
    }
    fn fail<T>(&mut self, e: Error) -> Result<T> {
        let primary = *self.fault.get_or_insert(e);
        self.pending_frames = 0;
        self.pending_offset = 0;
        Err(primary)
    }
    pub fn cancel(&mut self) {
        let _: Result<()> = self.fail(Error::Canceled);
    }
    pub fn push(&mut self, input: Input<'_>) -> Result<()> {
        self.check()?;
        if self.pending_frames() != 0 {
            return Err(Error::Busy);
        }
        if self.eof {
            return self.fail(Error::AfterEof);
        }
        if let Err(e) = input.validate(&self.plan, self.source_next) {
            return self.fail(e);
        }
        // Count/phase refusal before mutating native/matrix state.
        let end = self
            .source_next
            .checked_add(input.frames as u64)
            .ok_or(pcm::Error::Overflow)?;
        if let Err(e) = self.plan.config.phase.advance(
            end,
            self.plan.config.source.rate,
            self.plan.config.output_rate,
        ) {
            return self.fail(e.into());
        }
        let result = match &mut self.engine {
            Engine::F32(s) => s.push(&input, &self.plan),
            Engine::F64(s) => s.push(&input, &self.plan),
            Engine::I32(s) => s.push(&input, &self.plan),
        };
        match result {
            Ok(n) => {
                self.pending_frames = n;
                self.pending_offset = 0;
                self.source_next = end;
                Ok(())
            }
            Err(e) => self.fail(e),
        }
    }
    /// Caller must have observed actual clean decoder EOF, drain, trim completion
    /// and successful finalize. An I/O/decode error must never call this method.
    pub fn finish_after_verified_eof(
        &mut self,
        identity: pcm::Identity,
        source_end: u64,
    ) -> Result<bool> {
        self.check()?;
        if self.pending_frames() != 0 {
            return Err(Error::Busy);
        }
        if identity != self.plan.config.identity {
            return self.fail(Error::Identity);
        }
        if source_end != self.source_next
            || self
                .plan
                .config
                .source
                .exact_presentation_total
                .is_some_and(|n| n != source_end)
        {
            return self.fail(Error::Extent);
        }
        self.eof = true;
        let channels = self.plan.config.output_layout.channels();
        let result = match &mut self.engine {
            Engine::F32(s) => s.finish(channels),
            Engine::F64(s) => s.finish(channels),
            Engine::I32(_) => Ok((0, true)),
        };
        match result {
            Ok((n, done)) => {
                self.pending_frames = n;
                self.pending_offset = 0;
                self.done = done;
                Ok(done)
            }
            Err(e) => self.fail(e),
        }
    }
    /// Available only after all final content has been published. P5h carries
    /// next phase to a NEW worker owner after retiring this one's scratch.
    pub fn completion(&self) -> Result<Option<FrameAdvance>> {
        self.check()?;
        if !self.done || self.pending_frames() != 0 {
            return Ok(None);
        }
        let budget = self.plan.config.phase.advance(
            self.source_next,
            self.plan.config.source.rate,
            self.plan.config.output_rate,
        )?;
        if self.output_next != budget.frames {
            return Err(src::Fault::InternalInvariant.into());
        }
        Ok(Some(budget))
    }
    pub fn seek_plan(&self, target: u64) -> Result<SeekPlan> {
        if self
            .plan
            .config
            .source
            .exact_presentation_total
            .is_some_and(|n| target > n)
        {
            return Err(Error::Extent);
        }
        Ok(match &self.engine {
            Engine::F32(s) => s.core.seek_plan(target)?,
            Engine::F64(s) => s.core.seek_plan(target)?,
            Engine::I32(_) => SeekPlan {
                source_anchor: target,
                output_start: target,
                output_target: target,
                preroll_frames: 0,
                max_preroll_frames: 0,
            },
        })
    }
    /// After output stop ACK and decoder retirement/seek, worker-only. A new
    /// output epoch invalidates all old PackPlans at the caller's render fence.
    /// Supply the returned source_anchor, including complete compressed history.
    /// Carried-phase chains require new q=0 setup for an explicit seek session.
    pub fn reset_seek(&mut self, identity: pcm::Identity, target: u64) -> Result<SeekPlan> {
        let old = self.plan.config.identity;
        if identity.output_epoch == old.output_epoch
            || identity.source != old.source
            || identity.stream != old.stream
            || identity.source_generation != old.source_generation
            || identity.spec_revision != old.spec_revision
            || identity.device_generation != old.device_generation
            || identity.settings_revision != old.settings_revision
            || identity.handoff_ticket != 0
        {
            return Err(Error::Identity);
        }
        if self.plan.config.phase != FramePhase::ZERO {
            return Err(Error::PhaseResetRequiresSetup);
        }
        let planned = self.seek_plan(target)?;
        let result = match &mut self.engine {
            Engine::F32(s) => s.core.reset_anchored_seek(target).map(|_| ()),
            Engine::F64(s) => s.core.reset_anchored_seek(target).map(|_| ()),
            Engine::I32(_) => Ok(()),
        };
        result?;
        self.plan.config.identity = identity;
        self.source_next = planned.source_anchor;
        self.output_next = planned.output_target;
        self.pending_frames = 0;
        self.pending_offset = 0;
        self.eof = false;
        self.done = false;
        self.fault = None;
        Ok(planned)
    }
    /// Copy one completely written extent into an already checked-out slot.
    /// PoolFull/backpressure is handled BEFORE push; no content is silently lost.
    /// Token errors/budget mismatches preserve pending content and output cursor.
    pub fn publish(
        &mut self,
        pool: &mut BlockPool,
        token: &SlotToken,
    ) -> Result<Option<pcm::BlockMeta>> {
        self.check()?;
        if self.pending_frames() == 0 {
            return Ok(None);
        }
        let c = self.plan.config;
        if pool.plan().layout() != c.output_layout || pool.plan().rate() != c.output_rate {
            return Err(Error::Identity);
        }
        if pool.plan().frames_per_slot() > c.slot_frames {
            return Err(pcm::Error::Capacity.into());
        }
        let frames = self.pending_frames().min(pool.plan().frames_per_slot());
        let end = self
            .output_next
            .checked_add(frames as u64)
            .ok_or(pcm::Error::Overflow)?;
        let start_source = source_floor(self.output_next, c)?;
        let end_source = source_floor(end, c)?;
        let (num, den) = if c.source.rate == c.output_rate {
            FramePhase::ZERO.parts()
        } else {
            c.phase.parts()
        };
        let meta = pcm::BlockMeta {
            identity: c.identity,
            layout: c.output_layout,
            rate: c.output_rate,
            frames,
            presentation: pcm::FrameSpan {
                start: start_source,
                frames: end_source - start_source,
            },
            output_span: pcm::FrameSpan {
                start: self.output_next,
                frames: frames as u64,
            },
            source_frames_per_output_frame: pcm::Rational::new(
                c.source.rate as u64,
                c.output_rate as u64,
            )?,
            output_phase: pcm::Fraction::new(num, den)?,
            active_channels: self.plan.active,
        };
        let channels = c.output_layout.channels();
        let range = self.pending_offset * channels..(self.pending_offset + frames) * channels;
        match (&self.engine, pool.storage_mut(token)?) {
            (Engine::F32(s), pcm::StorageMut::F32(out)) => {
                out[..frames * channels].copy_from_slice(&s.pending[range])
            }
            (Engine::F64(s), pcm::StorageMut::F64(out)) => {
                out[..frames * channels].copy_from_slice(&s.pending[range])
            }
            (Engine::I32(s), pcm::StorageMut::I32(out)) => {
                out[..frames * channels].copy_from_slice(&s.pending[range])
            }
            _ => return Err(pcm::Error::Precision.into()),
        }
        pool.publish(token, meta)?;
        // The existing core intentionally hides unpublished slot representation.
        // Check exact valid-bit metadata before releasing any token to transport.
        // A wrong I32 specialization is recycled, with pending content preserved.
        if pool.prepared(token, c.identity)?.representation() != self.plan.representation {
            pool.recycle(token)?;
            return Err(pcm::Error::Precision.into());
        }
        self.output_next = end;
        self.pending_offset += frames;
        Ok(Some(meta))
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}
/// Exact floor of t(j)=(j-q)*source/output, clamped at source origin. Decompose
/// integers like the accepted grid: no absolute position converted to float.
fn source_floor(j: u64, c: ConversionConfig) -> Result<u64> {
    // Identity bypass preserves sample j bit-for-bit, even with carried q. Its
    // content map is j; the independent count ledger still carries q unchanged.
    if c.source.rate == c.output_rate {
        return Ok(j);
    }
    let (qn, qd) = c.phase.parts();
    let src = u128::from(c.source.rate);
    let dst = u128::from(c.output_rate);
    let g1 = gcd(qn, dst);
    let g2 = gcd(src, qd);
    let num = (qn / g1)
        .checked_mul(src / g2)
        .ok_or(src::Fault::HandoffPhaseLimit)?;
    let den = (qd / g2)
        .checked_mul(dst / g1)
        .ok_or(src::Fault::HandoffPhaseLimit)?;
    let common = den
        .checked_mul(dst / gcd(den, dst))
        .ok_or(src::Fault::HandoffPhaseLimit)?;
    let p = u128::from(j) * src;
    let a = (p % dst) * (common / dst);
    let b = (num % den) * (common / den);
    let floor = p / dst;
    let subtract = num / den + u128::from(a < b);
    u64::try_from(floor.saturating_sub(subtract)).map_err(|_| pcm::Error::Overflow.into())
}

/// Immutable typed packing contract. Clone/drop it off render (no owned PCM).
/// No allocations, frees, locks, backend calls or token consumption in pack.
/// The output owner must supply CURRENT expected identity, never a queued one.
#[derive(Clone, Debug)]
pub struct PackPlan {
    plan: Plan,
}
impl PackPlan {
    fn validate(&self, block: &pcm::PreparedBlock, current: pcm::Identity) -> Result<()> {
        let c = self.plan.config;
        let meta = block.metadata().ok_or(Error::Identity)?;
        if current != c.identity
            || meta.identity != current
            || meta.layout != c.output_layout
            || meta.rate != c.output_rate
            || meta.active_channels != self.plan.active
            || block.representation() != self.plan.representation
            || meta.frames > c.slot_frames
        {
            return Err(Error::Identity);
        }
        let (num, den) = if c.source.rate == c.output_rate {
            FramePhase::ZERO.parts()
        } else {
            c.phase.parts()
        };
        let start = source_floor(meta.output_span.start, c)?;
        let end = source_floor(meta.output_span.end()?, c)?;
        if meta.output_phase != pcm::Fraction::new(num, den)?
            || meta.source_frames_per_output_frame
                != pcm::Rational::new(c.source.rate as u64, c.output_rate as u64)?
            || meta.presentation
                != (pcm::FrameSpan {
                    start,
                    frames: end - start,
                })
        {
            return Err(Error::Identity);
        }
        Ok(())
    }
    pub fn pack(
        &self,
        block: &pcm::PreparedBlock,
        current: pcm::Identity,
        gain: pcm::Gain<f64>,
        ramp_active: bool,
        out: &mut [u8],
    ) -> Result<pcm::PackStats> {
        self.validate(block, current)?;
        if block.metadata().ok_or(Error::Identity)?.frames > self.plan.config.native_period_frames {
            return Err(pcm::Error::Capacity.into());
        }
        self.pack_view(block.samples()?, gain, ramp_active, out)
    }
    /// Pack a native-submission segment of a software block. Caller supplies
    /// preallocated typed scratch (at least frames * channels samples). Each copy
    /// covers only the requested range; final bytes use CURRENT gain/mute. A and B may
    /// pack into adjacent native byte slices with their own plans and identities.
    #[allow(clippy::too_many_arguments)]
    pub fn pack_range(
        &self,
        block: &pcm::PreparedBlock,
        current: pcm::Identity,
        offset: usize,
        frames: usize,
        scratch: pcm::StorageMut<'_>,
        gain: pcm::Gain<f64>,
        ramp_active: bool,
        out: &mut [u8],
    ) -> Result<pcm::PackStats> {
        self.validate(block, current)?;
        if frames > self.plan.config.native_period_frames {
            return Err(pcm::Error::Capacity.into());
        }
        let meta = block.metadata().ok_or(Error::Identity)?;
        let end = offset.checked_add(frames).ok_or(pcm::Error::Overflow)?;
        if end > meta.frames {
            return Err(pcm::Error::Capacity.into());
        }
        let layout = meta.layout;
        let channels = layout.channels();
        let n = frames * channels;
        macro_rules! copied {
            ($pcm:expr, $out:expr) => {{
                if $out.len() < n {
                    return Err(pcm::Error::Capacity.into());
                }
                $pcm.copy_interleaved_range(offset, frames, &mut $out[..n])?;
                pcm::PcmView::new(pcm::Samples::Interleaved(&$out[..n]), frames, layout)?
            }};
        }
        let view = match (block.samples()?, scratch) {
            (pcm::PreparedView::F32(p), pcm::StorageMut::F32(s)) => {
                pcm::PreparedView::F32(copied!(p, s))
            }
            (pcm::PreparedView::F64(p), pcm::StorageMut::F64(s)) => {
                pcm::PreparedView::F64(copied!(p, s))
            }
            (pcm::PreparedView::I32 { pcm: p, valid_bits }, pcm::StorageMut::I32(s)) => {
                pcm::PreparedView::I32 {
                    pcm: copied!(p, s),
                    valid_bits,
                }
            }
            _ => return Err(pcm::Error::Precision.into()),
        };
        self.pack_view(view, gain, ramp_active, out)
    }
    fn pack_view(
        &self,
        view: pcm::PreparedView<'_>,
        gain: pcm::Gain<f64>,
        ramp_active: bool,
        out: &mut [u8],
    ) -> Result<pcm::PackStats> {
        let c = self.plan.config;
        Ok(match view {
            pcm::PreparedView::F32(pcm) => pcm::pack_float(
                pcm,
                c.encoding,
                pcm::Gain::new(gain.scalar() as f32, gain.muted())?,
                self.plan.active,
                out,
            )?,
            pcm::PreparedView::F64(pcm) => {
                pcm::pack_float(pcm, c.encoding, gain, self.plan.active, out)?
            }
            pcm::PreparedView::I32 { pcm, valid_bits } => pcm::pack_integer(
                pcm,
                pcm::IntegerPack {
                    valid_bits,
                    policy: c.precision,
                    encoding: c.encoding,
                    active_channels: self.plan.active,
                    allow_bypass: self.plan.integer_route && !ramp_active,
                },
                gain,
                out,
            )?,
        })
    }
}

#[cfg(test)]
mod generalization_tests;

#[cfg(test)]
mod generalization_review_tests;

#[cfg(test)]
mod conversion_storage_tests;

/// One actual-owner audit for installed Pipeline and prepared FloatBridge facts.
/// No allocation, state advance or prospective config-only constructor.
fn constructed_conversion_facts(plan: &Plan, engine: &Engine) -> Result<ConversionFacts> {
    let c = plan.config;
    let actual_representation = match engine {
        Engine::F32(_) => pcm::Representation::F32,
        Engine::F64(_) => pcm::Representation::F64,
        Engine::I32(_) => match c.source.native {
            pcm::NativeSample::Integer(spec) => pcm::Representation::I32 {
                valid_bits: spec.valid_bits(),
            },
            _ => return Err(Error::Identity),
        },
    };
    let precision = c.precision.select(c.source.native, c.explicit_f64_stage);
    if actual_representation != plan.representation
        || matches!(actual_representation, pcm::Representation::F32)
            && precision != pcm::Precision::F32
        || matches!(actual_representation, pcm::Representation::F64)
            && precision != pcm::Precision::F64
    {
        return Err(Error::Identity);
    }
    let matrix_matches = match engine {
        Engine::F32(e) => {
            e.matrix.source() == c.source.layout && e.matrix.target() == c.output_layout
        }
        Engine::F64(e) => {
            e.matrix.source() == c.source.layout && e.matrix.target() == c.output_layout
        }
        Engine::I32(e) => {
            e.matrix.source() == c.source.layout && e.matrix.target() == c.output_layout
        }
    };
    if !matrix_matches {
        return Err(Error::Identity);
    }
    let actual_src = match engine {
        Engine::F32(engine) => Some((
            engine.core.config(),
            engine.core.admission(),
            engine.core.phase(),
        )),
        Engine::F64(engine) => Some((
            engine.core.config(),
            engine.core.admission(),
            engine.core.phase(),
        )),
        Engine::I32(_) => None,
    };
    let mut resources = plan.resources;
    if let Some((config, admission, actual_phase)) = actual_src {
        if actual_phase != c.phase
            || config.source_rate != c.source.rate
            || config.output_rate != c.output_rate
            || config.channels != c.output_layout.channels()
            || admission.taps != plan.resources.src.taps
            || admission.scratch_bytes != plan.resources.src.scratch_bytes
            || admission.filter_state_bytes != plan.resources.src.filter_state_bytes
            || admission.output_capacity_frames != plan.resources.src.output_capacity_frames
        {
            return Err(Error::Identity);
        }
        // Setup's capacity descriptor deliberately has no engine delay yet.
        // Retain the constructed engine's observation; presentation count/
        // phase/trim remain the existing independent accounting contract.
        resources.src = admission;
    }
    let actual_composition = match engine {
        Engine::F32(engine) => {
            (engine.native.len() + engine.mapped.len() + engine.planes.len() + engine.pending.len())
                * std::mem::size_of::<f32>()
        }
        Engine::F64(engine) => {
            (engine.native.len() + engine.mapped.len() + engine.planes.len() + engine.pending.len())
                * std::mem::size_of::<f64>()
        }
        Engine::I32(engine) => {
            (engine.native.len() + engine.pending.len()) * std::mem::size_of::<i32>()
        }
    };
    let actual_scratch = actual_composition
        + if matches!(engine, Engine::I32(_)) {
            0
        } else {
            resources.src.scratch_bytes
        };
    if actual_scratch != resources.processing_scratch_bytes
        || plan.pool.charged_bytes() != resources.prepared_pool_bytes
    {
        return Err(Error::Identity);
    }
    if let Engine::F64(engine) = engine {
        let composition = (engine.native.len()
            + engine.mapped.len()
            + engine.planes.len()
            + engine.pending.len())
            * core::mem::size_of::<f64>();
        if composition + resources.src.scratch_bytes != resources.processing_scratch_bytes
            || resources.filter_state_bytes != resources.src.filter_state_bytes
            || plan.pool.charged_bytes() != resources.prepared_pool_bytes
        {
            return Err(Error::Identity);
        }
    }
    let matrix = match engine {
        Engine::F32(engine) => {
            eq::MatrixBasis::from_matrix(&engine.matrix, c.source.rate, c.output_rate)
        }
        Engine::F64(engine) => {
            eq::MatrixBasis::from_matrix(&engine.matrix, c.source.rate, c.output_rate)
        }
        Engine::I32(engine) => {
            eq::MatrixBasis::from_matrix(&engine.matrix, c.source.rate, c.output_rate)
        }
    }
    .map_err(|_| Error::Identity)?;
    Ok(ConversionFacts {
        config: c,
        representation: plan.representation,
        matrix,
        resources,
    })
}

#[cfg(test)]
mod prepared_bridge_tests;

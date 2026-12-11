//! Actual compiler outcomes. Display enums/error strings cannot construct a
//! filter-infeasibility proof. Application still authenticates current source,
//! pre-submit purpose, complete Filtered implementation and output ownership.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct RequestKey {
    rate: u32,
    precision: Precision,
    matrix: MatrixBasis,
    basis: InputBasis,
    horizon: usize,
    enabled: bool,
    suppression: bool,
    gain_bits: u64,
    peak_bits: Option<u64>,
    bands: [Option<[u64; 4]>; MAX_BANDS],
}
impl RequestKey {
    fn new(request: &CompileRequest<'_>) -> Option<Self> {
        if request.profile.bands.len() > MAX_BANDS {
            return None;
        }
        let mut bands = [None; MAX_BANDS];
        for (slot, band) in bands.iter_mut().zip(request.profile.bands) {
            *slot = Some([
                band.id,
                band.frequency_hz.to_bits(),
                band.gain_db.to_bits(),
                band.q.to_bits(),
            ]);
        }
        Some(Self {
            rate: request.rate,
            precision: request.precision,
            matrix: request.matrix,
            basis: request.basis,
            horizon: request.horizon,
            enabled: request.profile.enabled,
            suppression: request.profile.suppress_boosts,
            gain_bits: request.gain.requested_db.to_bits(),
            peak_bits: match request.gain.peak {
                PeakInput::Unknown => None,
                PeakInput::Matching(v) => Some(v.to_bits()),
            },
            bands,
        })
    }
}
#[derive(Clone, Debug)]
pub struct FilterInfeasibilityProof {
    request: RequestKey,
    numerical: FilterNumericalLimit,
}
impl FilterInfeasibilityProof {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn numerical_limit(&self) -> FilterNumericalLimit {
        self.numerical
    }
    pub fn input_basis(&self) -> InputBasis {
        self.request.basis
    }
    pub fn rate(&self) -> u32 {
        self.request.rate
    }
    pub fn precision(&self) -> Precision {
        self.request.precision
    }
    pub fn matrix(&self) -> MatrixBasis {
        self.request.matrix
    }
    pub fn matches_request(&self, request: &CompileRequest<'_>) -> bool {
        RequestKey::new(request).is_some_and(|key| key == self.request)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterTransientDependency {
    CertificateOwnerRetirement,
}
#[derive(Debug)]
pub enum FilterPreparationOutcome {
    Ready(CompiledDsp),
    /// Caller registers against the actual certificate/bank owner's retirement
    /// sequence. There is no invented numerical timer or fake sequence here.
    TransientBlocked(FilterTransientDependency),
    FilterInfeasible(FilterInfeasibilityProof),
    Failed(DspError),
}
impl DspCompiler {
    pub fn prepare_filter(
        &mut self,
        request: CompileRequest<'_>,
        mut canceled: impl FnMut() -> bool,
    ) -> FilterPreparationOutcome {
        if canceled() {
            return FilterPreparationOutcome::Failed(DspError::Canceled);
        }
        if matches!(request.gain.peak, PeakInput::Matching(v) if !v.is_finite() || v <= 0.0 || v > 100.0)
        {
            return FilterPreparationOutcome::Failed(DspError::Parameter);
        }
        let compiled = self.compile(request, &mut canceled);
        // Before publishing a usable/categorical result, observe cancellation
        // once more. Generic Failed causes retain the compiler's first error.
        let classifiable = match &compiled {
            Ok(_) | Err(DspError::CacheBudget) => true,
            Err(error) => error.filter_numerical_limit().is_some(),
        };
        if classifiable && canceled() {
            return FilterPreparationOutcome::Failed(DspError::Canceled);
        }
        match compiled {
            Ok(bank) => FilterPreparationOutcome::Ready(bank),
            Err(DspError::CacheBudget) => FilterPreparationOutcome::TransientBlocked(
                FilterTransientDependency::CertificateOwnerRetirement,
            ),
            Err(error) => match (error.filter_numerical_limit(), RequestKey::new(&request)) {
                (Some(numerical), Some(request)) => {
                    FilterPreparationOutcome::FilterInfeasible(FilterInfeasibilityProof {
                        request,
                        numerical,
                    })
                }
                _ => FilterPreparationOutcome::Failed(error),
            },
        }
    }
}

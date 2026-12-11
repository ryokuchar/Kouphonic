//! Display-only rounded coefficients. No state, gain, playback certificate,
//! compiler cache or playback admission is owned or implied by this result.
use super::*;

#[derive(Clone, Debug)]
pub struct CompiledResponse {
    views: [Option<CoefficientView>; MAX_BANDS],
    bands: usize,
    rate: u32,
    precision: Precision,
}
impl CompiledResponse {
    pub const BYTES: usize = std::mem::size_of::<Self>();
    pub fn coefficient_view(&self) -> impl ExactSizeIterator<Item = &CoefficientView> {
        self.views[..self.bands].iter().map(|v| v.as_ref().unwrap())
    }
    pub fn response_identity(&self) -> ResponseIdentity {
        let mut rounded_sections = [None; MAX_BANDS];
        let mut active = 0;
        for view in self.coefficient_view() {
            if view.activity == BandActivity::Active {
                rounded_sections[active] = Some(view.coefficients.bits());
                active += 1;
            }
        }
        ResponseIdentity {
            rounded_sections,
            rate: self.rate,
            precision: self.precision,
            coefficient_policy: COEFFICIENT_POLICY,
        }
    }
}

/// Compile immutable display data on the bounded graph worker. Uses the same
/// validation/order/activity/design/native-rounding/pole checks as playback,
/// without K/J/prefix/state/cascade admission. Suppression and all global gains
/// are intentionally absent. U owns stale intent/result fencing and sampling.
pub fn compile_response(
    profile: ProfileDspSpec<'_>,
    rate: u32,
    precision: Precision,
    mut canceled: impl FnMut() -> bool,
) -> DspResult<CompiledResponse> {
    if canceled() {
        return Err(DspError::Canceled);
    }
    if rate == 0 {
        return Err(DspError::Tuple);
    }
    let ordered = ordered_bands(profile.bands)?;
    if canceled() {
        return Err(DspError::Canceled);
    }
    let mut result = CompiledResponse {
        views: [None; MAX_BANDS],
        bands: profile.bands.len(),
        rate,
        precision,
    };
    for (i, band) in ordered[..result.bands].iter().flatten().enumerate() {
        if canceled() {
            return Err(DspError::Canceled);
        }
        let activity = band.activity(profile.enabled, rate);
        let coefficients = if activity == BandActivity::Active {
            let c = Coefficients::design(*band, rate, precision)?;
            certificate::rounded_pole_radius(c)?;
            c
        } else {
            Coefficients::IDENTITY
        };
        result.views[i] = Some(CoefficientView {
            band: *band,
            activity,
            coefficients,
        });
    }
    if canceled() {
        return Err(DspError::Canceled);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;

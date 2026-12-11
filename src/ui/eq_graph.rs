// GPL-3.0-only. Display-only sampling of P's immutable rounded coefficients.
// Vertices never constitute DSP admission or suppression evidence.
#[cfg(test)]
use kouphonic::processing::eq::CompiledDsp;
use kouphonic::{
    eq_contract::*,
    pcm::Precision,
    processing::eq::{BandActivity, CoefficientView, ResponseIdentity},
};
use std::sync::Arc;

pub const BAND_VERTICES: usize = 2048;
pub const COMPOSITE_VERTICES: usize = 8192;
const LOG_RANGE: f64 = 6.907755278982137; // ln(20000/20)
const ERROR_DB: f64 = 0.025;
const MAX_PASSES: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub profile: ProfileId,
    pub enabled: bool,
    pub points: BoundedVec<EqPoint, MAX_POINTS>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Intent {
    pub shape: Shape,
    pub rate: u32,
    pub precision: Precision,
    pub draft: bool,
    pub fallback: bool,
}
/// Cannot be built from an invented bell/unchecked coefficient list. No Arc to
/// numerical certificates/state is retained by display ownership.
#[derive(Clone, Debug)]
pub struct RoundedResponse {
    views: BoundedVec<CoefficientView, MAX_POINTS>,
    identity: ResponseIdentity,
}
impl RoundedResponse {
    pub fn from_preview(
        compiled: &kouphonic::processing::eq::CompiledResponse,
    ) -> Result<Self, GraphError> {
        Ok(Self {
            views: BoundedVec::new(compiled.coefficient_view().copied().collect())
                .map_err(|_| GraphError::Extent)?,
            identity: compiled.response_identity(),
        })
    }
    #[cfg(test)]
    pub fn from_compiled(compiled: &CompiledDsp) -> Result<Self, GraphError> {
        Ok(Self {
            views: BoundedVec::new(compiled.coefficient_view().copied().collect())
                .map_err(|_| GraphError::Extent)?,
            identity: compiled.response_identity(),
        })
    }
    /// I owns construction of this trusted display copy from actual P output.
    /// No certificate, processing state or owner receipt is retained here.
    pub fn from_application(
        geometry: &kouphonic::application::EqCoefficientGeometry,
    ) -> Result<Self, GraphError> {
        Ok(Self {
            views: BoundedVec::new(geometry.views().to_vec()).map_err(|_| GraphError::Extent)?,
            identity: geometry.response_identity().clone(),
        })
    }
    pub fn rate(&self) -> u32 {
        self.identity.rate
    }
    pub fn precision(&self) -> Precision {
        self.identity.precision
    }
    pub fn views(&self) -> &[CoefficientView] {
        self.views.as_slice()
    }
    pub fn same_response(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
    pub(super) fn validates(&self, intent: &Intent, enabled: bool) -> bool {
        self.rate() == intent.rate
            && self.precision() == intent.precision
            && self.views.as_slice().len() == intent.shape.points.as_slice().len()
            && self
                .views
                .as_slice()
                .iter()
                .zip(intent.shape.points.as_slice())
                .all(|(v, p)| {
                    v.band.id == p.id.get()
                        && v.band.frequency_hz.to_bits() == p.frequency_hz.get().to_bits()
                        && v.band.gain_db.to_bits() == p.gain_db.get().to_bits()
                        && v.band.q.to_bits() == p.q.get().to_bits()
                        && v.activity
                            == if !enabled {
                                BandActivity::Disabled
                            } else if p.frequency_hz.get() >= f64::from(self.rate()) * 0.5 {
                                BandActivity::AtOrAboveNyquist
                            } else if p.gain_db.get() == 0. {
                                BandActivity::Identity
                            } else {
                                BandActivity::Active
                            }
                })
    }
}
#[derive(Clone, Debug)]
pub struct Publication {
    pub intent: Intent,
    /// None is unavailable/pending, never an invented flat saved response.
    pub saved_or_draft: Option<RoundedResponse>,
    /// False retains matching earlier rounded geometry without claiming the
    /// current owner's candidate is available or Prepared/Applied.
    pub preview_current: bool,
    /// Exact rounded display coefficients, never a numerical admission receipt.
    pub display_only: bool,
    pub preview_error: Option<kouphonic::processing::eq::DspError>,
    /// Separately enabled compiler preview of disabled saved bands.
    pub disabled_preview: Option<RoundedResponse>,
    /// Caller must bind this to the actual accepted applied snapshot; Binding
    /// checks the entire DspKey before allowing an "actual applied" curve.
    pub applied: Option<(DspKey, RoundedResponse)>,
}
impl Publication {
    pub fn validate(&self) -> Result<(), GraphError> {
        if self.intent.rate < 41
            || self
                .saved_or_draft
                .as_ref()
                .is_some_and(|p| !p.validates(&self.intent, self.intent.shape.enabled))
        {
            return Err(GraphError::Identity);
        }
        if self
            .disabled_preview
            .as_ref()
            .is_some_and(|p| self.intent.shape.enabled || !p.validates(&self.intent, true))
        {
            return Err(GraphError::Identity);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphError {
    Identity,
    Extent,
    NonFinite,
    Canceled,
    WorkerUnavailable,
    WorkerFailed,
    CoefficientsUnavailable(kouphonic::processing::eq::DspError),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub preview_compiles: u64,
    pub band_builds: u64,
    pub composite_builds: u64,
    pub evaluations: u64,
    pub cache_hits: u64,
    pub limited: u64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub x: f64,
    pub db: f64,
}
#[derive(Clone, Debug)]
pub struct Curve {
    pub vertices: Vec<Vertex>,
    pub limited: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub minimum: f64,
    pub maximum: f64,
    pub tick: f64,
}
impl Range {
    fn covering<'a>(points: &[EqPoint], curves: impl Iterator<Item = &'a Curve>) -> Self {
        let (mut lo, mut hi) = (-24_f64, 24_f64);
        for p in points {
            lo = lo.min(p.gain_db.get());
            hi = hi.max(p.gain_db.get());
        }
        for c in curves {
            for v in &c.vertices {
                lo = lo.min(v.db);
                hi = hi.max(v.db);
            }
        }
        let mut tick = 6.;
        while (hi - lo) / tick > 8. {
            tick *= 2.;
        }
        Self {
            minimum: (lo / tick).floor() * tick,
            maximum: (hi / tick).ceil() * tick,
            tick,
        }
    }
    pub fn y(self, db: f64) -> f64 {
        (self.maximum - db) / (self.maximum - self.minimum)
    }
    pub fn labels(self) -> Vec<(f64, String)> {
        let mut values = Vec::new();
        let mut db = self.minimum;
        while db <= self.maximum && values.len() < 12 {
            values.push((self.y(db), format!("{db:.0} dB")));
            db += self.tick;
        }
        values
    }
}
#[derive(Clone, Debug)]
struct BandKey {
    view: CoefficientView,
    rate: u32,
    precision: Precision,
    policy: u32,
}
impl PartialEq for BandKey {
    fn eq(&self, other: &Self) -> bool {
        self.rate == other.rate
            && self.precision == other.precision
            && self.policy == other.policy
            && self.view.activity == other.view.activity
            && self.view.band.id == other.view.band.id
            && self.view.band.frequency_hz.to_bits() == other.view.band.frequency_hz.to_bits()
            && self.view.band.gain_db.to_bits() == other.view.band.gain_db.to_bits()
            && self.view.band.q.to_bits() == other.view.band.q.to_bits()
            && self.view.coefficients.values().map(f64::to_bits)
                == other.view.coefficients.values().map(f64::to_bits)
    }
}
struct BandCache {
    key: BandKey,
    curve: Arc<Curve>,
}
struct CompositeCache {
    key: ResponseIdentity,
    curve: Arc<Curve>,
}
#[derive(Default)]
pub struct Cache {
    profile: Option<ProfileId>,
    bands: Vec<BandCache>,
    composite: Option<CompositeCache>,
    active: Option<CompositeCache>,
    disabled_flat: Option<CompositeCache>,
    pub counters: Counters,
}
#[derive(Clone, Debug)]
pub struct ResultView {
    pub intent: Intent,
    pub range: Range,
    pub composite: Arc<Curve>,
    /// Compiler-provided disabled response, separate from enabled saved preview.
    pub disabled_flat: Option<Arc<Curve>>,
    pub preview_available: bool,
    pub bands: Vec<(PointId, Arc<Curve>)>,
    pub actual: Option<Arc<Curve>>,
    pub disabled: bool,
    pub disabled_preview_available: bool,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Qualification reads this counter snapshot; retain the normal result layout"
        )
    )]
    pub counters: Counters,
}
impl ResultView {
    pub fn selected(&self, id: PointId) -> Option<&Arc<Curve>> {
        self.bands
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, c)| c)
    }
    pub fn limited(&self) -> bool {
        self.composite.limited
            || self.actual.as_ref().is_some_and(|c| c.limited)
            || self.bands.iter().any(|(_, c)| c.limited)
    }
    pub fn path(&self, curve: &Curve, dashed: bool) -> String {
        let mut path = String::with_capacity(curve.vertices.len() * 26);
        use std::fmt::Write;
        for (i, v) in curve.vertices.iter().enumerate() {
            let command = if i == 0 || (dashed && i % 4 == 0) {
                'M'
            } else {
                'L'
            };
            let _ = write!(
                path,
                "{command}{:.6},{:.6} ",
                v.x * 1000.,
                self.range.y(v.db) * 1000.
            );
        }
        path
    }
}
impl Cache {
    /// Off-UI worker call. The caller drops the preceding UI ResultView before
    /// replacing a shape so old all-band vertex arrays cannot accumulate.
    pub fn render(
        &mut self,
        p: &Publication,
        cancel: impl Fn() -> bool,
    ) -> Result<ResultView, GraphError> {
        if cancel() {
            return Err(GraphError::Canceled);
        }
        p.validate()?;
        if self.profile != Some(p.intent.shape.profile) {
            self.bands.clear();
            self.composite = None;
            self.profile = Some(p.intent.shape.profile);
        }
        let display = p.disabled_preview.as_ref().or(p.saved_or_draft.as_ref());
        // At most MAX_POINTS borrowed views; cache hits need no key Vec backing.
        let keys = || {
            display
                .into_iter()
                .flat_map(|response| response.views().iter())
                .filter(|v| matches!(v.activity, BandActivity::Active | BandActivity::Identity))
                .map(|v| BandKey {
                    view: *v,
                    rate: display.unwrap().rate(),
                    precision: display.unwrap().precision(),
                    policy: display.unwrap().identity.coefficient_policy,
                })
        };
        self.bands
            .retain(|entry| keys().any(|key| key == entry.key));
        for key in keys() {
            if cancel() {
                return Err(GraphError::Canceled);
            }
            if self.bands.iter().any(|b| b.key == key) {
                self.counters.cache_hits = self.counters.cache_hits.saturating_add(1);
                continue;
            }
            let curve = sample(
                std::slice::from_ref(&key.view),
                key.rate,
                BAND_VERTICES,
                &cancel,
                &mut self.counters,
            )?;
            self.counters.band_builds = self.counters.band_builds.saturating_add(1);
            self.bands.push(BandCache {
                key,
                curve: Arc::new(curve),
            });
        }
        let composite = if let Some(display) = display {
            cached_composite(
                &mut self.composite,
                self.active
                    .as_ref()
                    .filter(|c| c.key == display.identity)
                    .or(self.disabled_flat.as_ref()),
                display,
                &cancel,
                &mut self.counters,
            )?
        } else {
            self.composite = None;
            Arc::new(Curve {
                vertices: Vec::new(),
                limited: false,
            })
        };
        let actual = if let Some((_, response)) = &p.applied {
            Some(cached_composite(
                &mut self.active,
                self.composite.as_ref(),
                response,
                &cancel,
                &mut self.counters,
            )?)
        } else {
            self.active = None;
            None
        };
        let disabled_flat = if !p.intent.shape.enabled
            && p.disabled_preview.is_some()
            && p.saved_or_draft.is_some()
        {
            p.saved_or_draft
                .as_ref()
                .map(|response| {
                    cached_composite(
                        &mut self.disabled_flat,
                        None,
                        response,
                        &cancel,
                        &mut self.counters,
                    )
                })
                .transpose()?
        } else {
            self.disabled_flat = None;
            None
        };
        let bands = self
            .bands
            .iter()
            .filter(|_| display.is_some())
            .map(|b| {
                (
                    PointId::new(b.key.view.band.id).expect("matched canonical ID"),
                    b.curve.clone(),
                )
            })
            .collect::<Vec<_>>();
        let range = Range::covering(
            p.intent.shape.points.as_slice(),
            std::iter::once(composite.as_ref())
                .chain(bands.iter().map(|(_, c)| c.as_ref()))
                .chain(actual.iter().map(|c| c.as_ref())),
        );
        Ok(ResultView {
            intent: p.intent.clone(),
            range,
            composite,
            disabled_flat,
            preview_available: display.is_some(),
            bands,
            actual,
            disabled: !p.intent.shape.enabled,
            disabled_preview_available: p.disabled_preview.is_some(),
            counters: self.counters,
        })
    }
}
fn cached_composite(
    slot: &mut Option<CompositeCache>,
    peer: Option<&CompositeCache>,
    source: &RoundedResponse,
    cancel: &impl Fn() -> bool,
    counters: &mut Counters,
) -> Result<Arc<Curve>, GraphError> {
    if let Some(hit) = slot.as_ref().filter(|c| c.key == source.identity) {
        counters.cache_hits = counters.cache_hits.saturating_add(1);
        return Ok(hit.curve.clone());
    }
    *slot = None;
    // Share only sampled geometry. Separate slots retain their own identities;
    // an actual curve still requires the caller's authenticated Applied facts.
    if let Some(hit) = peer.filter(|c| c.key == source.identity) {
        counters.cache_hits = counters.cache_hits.saturating_add(1);
        *slot = Some(CompositeCache {
            key: source.identity.clone(),
            curve: hit.curve.clone(),
        });
        return Ok(hit.curve.clone());
    }
    let curve = Arc::new(sample(
        source.views(),
        source.rate(),
        COMPOSITE_VERTICES,
        cancel,
        counters,
    )?);
    counters.composite_builds = counters.composite_builds.saturating_add(1);
    *slot = Some(CompositeCache {
        key: source.identity.clone(),
        curve: curve.clone(),
    });
    Ok(curve)
}
pub fn hz(x: f64) -> f64 {
    20. * (x * LOG_RANGE).exp()
}
pub fn x(hz: f64) -> f64 {
    (hz / 20.).ln() / LOG_RANGE
}
fn active(v: &CoefficientView) -> bool {
    matches!(v.activity, BandActivity::Active)
}
fn sample(
    views: &[CoefficientView],
    rate: u32,
    cap: usize,
    cancel: &impl Fn() -> bool,
    counters: &mut Counters,
) -> Result<Curve, GraphError> {
    let upper = x(20000_f64.min((f64::from(rate) * 0.5).next_down()))
        .min(x(f64::from(rate) * 0.5).next_down())
        .clamp(0., 1.);
    let work_cap = cap * 24;
    let work = std::cell::Cell::new(0usize);
    let has_active = views.iter().any(active);
    let mut evaluate = |x: f64| -> Result<Vertex, GraphError> {
        if cancel() {
            return Err(GraphError::Canceled);
        }
        work.set(work.get() + 1);
        counters.evaluations = counters.evaluations.saturating_add(1);
        let frequency = if has_active {
            hz(x).min((f64::from(rate) * 0.5).next_down())
        } else {
            0.
        };
        let db = views.iter().filter(|v| active(v)).try_fold(0., |sum, v| {
            v.coefficients
                .magnitude_db(frequency, rate)
                .map(|db| sum + db)
                .map_err(|_| GraphError::NonFinite)
        })?;
        if !db.is_finite() {
            return Err(GraphError::NonFinite);
        }
        Ok(Vertex { x, db })
    };
    let mut seeds = (0..=64)
        .map(|i| upper * f64::from(i) / 64.)
        .collect::<Vec<_>>();
    let shoulders: Vec<_> = views
        .iter()
        .filter(|v| active(v))
        .map(|v| {
            (
                x(v.band.frequency_hz),
                (1. / (2. * v.band.q)).asinh() / LOG_RANGE,
            )
        })
        .collect();
    for &(center, width) in &shoulders {
        for multiplier in [-4., -2., -1., -0.5, 0., 0.5, 1., 2., 4.] {
            let s = center + width * multiplier;
            if (0. ..=upper).contains(&s) {
                seeds.push(s);
            }
        }
    }
    seeds.sort_by(f64::total_cmp);
    seeds.dedup_by(|a, b| *a == *b);
    let mut vertices = seeds
        .into_iter()
        .map(&mut evaluate)
        .collect::<Result<Vec<_>, _>>()?;
    let mut limited = false;
    // Level-order refinement preserves every seed and both domain ends even
    // when a work/vertex cap is exhausted. Curvature checks are estimates only.
    for pass in 0..MAX_PASSES {
        let mut inserts = Vec::new();
        let mut exhausted = false;
        for (i, pair) in vertices.windows(2).enumerate() {
            if work.get() + 3 > work_cap {
                limited = true;
                exhausted = true;
                break;
            }
            let a = pair[0];
            let b = pair[1];
            let mid = (a.x + b.x) * 0.5;
            let q1 = evaluate((a.x + mid) * 0.5)?;
            let m = evaluate(mid)?;
            let q3 = evaluate((mid + b.x) * 0.5)?;
            let error = (q1.db - (a.db * 0.75 + b.db * 0.25))
                .abs()
                .max((m.db - (a.db + b.db) * 0.5).abs())
                .max((q3.db - (a.db * 0.25 + b.db * 0.75)).abs());
            let near = shoulders
                .iter()
                .any(|(center, width)| mid >= center - width * 4. && mid <= center + width * 4.);
            if error > ERROR_DB || (near && b.x - a.x > 1. / 512.) {
                if vertices.len() + inserts.len() == cap || pass + 1 == MAX_PASSES {
                    limited = true;
                    continue;
                }
                inserts.push((i + 1, m));
            }
        }
        if inserts.is_empty() || exhausted {
            break;
        }
        let mut next = Vec::with_capacity(vertices.len() + inserts.len());
        let mut insert = inserts.into_iter().peekable();
        for (i, v) in vertices.into_iter().enumerate() {
            if insert.peek().is_some_and(|(at, _)| *at == i) {
                next.push(insert.next().unwrap().1);
            }
            next.push(v);
        }
        vertices = next;
    }
    drop(evaluate);
    if limited {
        counters.limited = counters.limited.saturating_add(1);
    }
    Ok(Curve { vertices, limited })
}

#[cfg(test)]
#[path = "../../dev/tests/eq_graph.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "../../dev/tests/eq_u_curve_observer_20261023.rs"]
pub(super) mod resource_observer;

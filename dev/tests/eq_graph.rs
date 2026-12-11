// GPL-3.0-only. Actual rounded f32/f64 coefficients; independent complex oracle.
use super::*;
use kouphonic::{
    pcm::{Conventional, IncludeLfe, Matrix},
    processing::eq::*,
};

#[test]
fn resource_ownership_unavailable_graph_releases_cache_but_keeps_result_owners() {
    let mut publication = publication(&[(1000., 12., 20.)], Precision::F64, 48000, true);
    let mut cache = Cache::default();
    let result = cache.render(&publication, || false).unwrap();
    let snapshot = cache.resource_snapshot();
    let bytes = resource_observer::CurveSnapshot::unique_vertex_capacity_bytes([&snapshot]);
    assert!(bytes > 0);
    publication.saved_or_draft = None;
    let unavailable = cache.render(&publication, || false).unwrap();
    assert!(!unavailable.preview_available);
    assert!(unavailable.bands.is_empty() && unavailable.composite.vertices.is_empty());
    assert!(cache.resource_snapshot().curves.is_empty());
    assert!(snapshot.curves.iter().all(|c| c.weak.strong_count() > 0));
    drop(result);
    assert!(snapshot.curves.iter().all(|c| c.weak.upgrade().is_none()));
    println!("unavailable graph released {bytes} vertex-capacity bytes after original result drop");
}

#[test]
fn resource_ownership_disabled_curve_reused_then_released_when_preview_retires() {
    let points = [(1000., 12., 20.)];
    let mut disabled = publication(&points, Precision::F32, 48000, false);
    disabled.disabled_preview = publication(&points, Precision::F32, 48000, true).saved_or_draft;
    let mut cache = Cache::default();
    let result = cache.render(&disabled, || false).unwrap();
    let flat = Arc::downgrade(result.disabled_flat.as_ref().unwrap());
    let builds = cache.counters.composite_builds;
    disabled.disabled_preview = None;
    let saved_only = cache.render(&disabled, || false).unwrap();
    assert!(saved_only.disabled_flat.is_none() && cache.disabled_flat.is_none());
    assert!(Arc::ptr_eq(
        &saved_only.composite,
        result.disabled_flat.as_ref().unwrap()
    ));
    assert_eq!(cache.counters.composite_builds, builds);
    disabled.saved_or_draft = None;
    drop(cache.render(&disabled, || false).unwrap());
    assert!(
        flat.upgrade().is_some(),
        "original result still owns geometry"
    );
    drop(result);
    drop(saved_only);
    assert!(flat.upgrade().is_none());
}

pub(crate) fn publication(
    bands: &[(f64, f64, f64)],
    precision: Precision,
    rate: u32,
    enabled: bool,
) -> Publication {
    publication_with_coefficients(bands, precision, rate, enabled).0
}

pub(crate) fn publication_with_coefficients(
    bands: &[(f64, f64, f64)],
    precision: Precision,
    rate: u32,
    enabled: bool,
) -> (Publication, CompiledDsp) {
    let specs: Vec<_> = bands
        .iter()
        .enumerate()
        .map(|(i, (f, g, q))| BandSpec {
            id: i as u64 + 1,
            frequency_hz: *f,
            gain_db: *g,
            q: *q,
        })
        .collect();
    let layout = Conventional::Stereo.layout();
    let matrix = match precision {
        Precision::F32 => MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
        Precision::F64 => MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
    };
    let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let request = CompileRequest {
        profile: ProfileDspSpec {
            enabled,
            bands: &specs,
            suppress_boosts: true,
        },
        gain: GainInput {
            requested_db: -60.,
            peak: PeakInput::Unknown,
        },
        rate,
        precision,
        matrix,
        basis: InputBasis {
            source: 1,
            header_policy: 1,
            matrix: 1,
            src: 1,
        },
        horizon: 16,
    };
    let compiled = compiler.compile(request, || false).unwrap();
    let points = specs
        .iter()
        .map(|b| EqPoint {
            id: PointId::new(b.id).unwrap(),
            frequency_hz: FrequencyHz::new(b.frequency_hz).unwrap(),
            gain_db: PointGainDb::new(b.gain_db).unwrap(),
            q: QualityFactor::new(b.q).unwrap(),
        })
        .collect();
    let intent = Intent {
        shape: Shape {
            profile: ProfileId::new(1).unwrap(),
            enabled,
            points: BoundedVec::new(points).unwrap(),
        },
        rate,
        precision,
        draft: false,
        fallback: false,
    };
    let publication = Publication {
        intent,
        saved_or_draft: Some(RoundedResponse::from_compiled(&compiled).unwrap()),
        preview_current: true,
        display_only: false,
        preview_error: None,
        disabled_preview: None,
        applied: None,
    };
    (publication, compiled)
}
fn complex_mul((a, b): (f64, f64), (c, d): (f64, f64)) -> (f64, f64) {
    (a * c - b * d, a * d + b * c)
}
fn oracle(views: &[CoefficientView], hz: f64, rate: u32) -> f64 {
    let angle = -std::f64::consts::TAU * hz / f64::from(rate);
    let z = (angle.cos(), angle.sin());
    views
        .iter()
        .filter(|v| v.activity == BandActivity::Active)
        .map(|v| {
            // Complex Horner and squared-norm logarithm: independent evaluation,
            // no production magnitude_db, hypot, saved gain or fitted EQ formula.
            let c = v.coefficients;
            let a = complex_mul((c.b2, 0.), z);
            let b = complex_mul((a.0 + c.b1, a.1), z);
            let n = (b.0 + c.b0, b.1);
            let a = complex_mul((c.a2, 0.), z);
            let b = complex_mul((a.0 + c.a1, a.1), z);
            let d = (b.0 + 1., b.1);
            10. * ((n.0 * n.0 + n.1 * n.1) / (d.0 * d.0 + d.1 * d.1)).log10()
        })
        .sum()
}
fn interpolate(curve: &Curve, x: f64) -> f64 {
    let i = curve
        .vertices
        .partition_point(|v| v.x < x)
        .clamp(1, curve.vertices.len() - 1);
    let a = curve.vertices[i - 1];
    let b = curve.vertices[i];
    a.db + (b.db - a.db) * (x - a.x) / (b.x - a.x)
}

#[test]
fn eq_graph_dense_independent_rounded_f32_f64_oracle_and_q_resolution() {
    for precision in [Precision::F32, Precision::F64] {
        let p = publication(
            &[
                (40., -12., 2.),
                (1000., 12., 20.),
                (1000., -3., 4.),
                (19000., 8., 18.),
            ],
            precision,
            48000,
            true,
        );
        let mut cache = Cache::default();
        let r = cache.render(&p, || false).unwrap();
        let mut maximum = 0_f64;
        for i in 0..=131072 {
            let at = f64::from(i) / 131072.;
            let expected = oracle(p.saved_or_draft.as_ref().unwrap().views(), hz(at), 48000);
            maximum = maximum.max((interpolate(&r.composite, at) - expected).abs());
        }
        println!(
            "dense precision={precision:?} max_error_db={maximum:.9} vertices={} limited={} counters={:?}",
            r.composite.vertices.len(),
            r.limited(),
            r.counters
        );
        assert!(r.composite.vertices.len() <= COMPOSITE_VERTICES);
        assert!(
            r.bands
                .iter()
                .all(|(_, c)| c.vertices.len() <= BAND_VERTICES)
        );
        assert!(
            maximum <= 0.1,
            "qualified complete curve must match independent dense grid: {maximum}"
        );
        for pair in r.composite.vertices.windows(2) {
            if (pair[0].x - x(1000.)).abs() < 0.002 {
                assert!(pair[1].x - pair[0].x <= 1. / 512.);
            }
        }
    }
}
#[test]
fn eq_graph_cache_selection_resize_scalar_reuse_and_real_coefficient_invalidation() {
    let p = publication(
        &[(300., 6., 2.), (1000., 12., 20.)],
        Precision::F32,
        48000,
        true,
    );
    let mut c = Cache::default();
    let r = c.render(&p, || false).unwrap();
    let before = c.counters;
    for _ in 0..50 {
        let reused = c.render(&p, || false).unwrap();
        let _ = reused.selected(PointId::new(2).unwrap());
        let _ = reused.range.y(12.);
    }
    assert_eq!(c.counters.evaluations, before.evaluations);
    assert_eq!(c.counters.composite_builds, 1);
    assert_eq!(c.counters.band_builds, 2);
    let changed = publication(
        &[(300., 6., 2.), (1000., 11., 20.)],
        Precision::F32,
        48000,
        true,
    );
    drop(r);
    c.render(&changed, || false).unwrap();
    assert_eq!(c.counters.band_builds, 3);
    assert_eq!(c.counters.composite_builds, 2);
    println!("cache before={before:?} after={:?}", c.counters);
}

#[test]
fn eq_graph_identical_saved_and_applied_share_one_composite_build() {
    use crate::ui::eq_graph_binding_tests::graph_receipt_fixture;
    for precision in [Precision::F32, Precision::F64] {
        let saved = publication(&[(300., 6., 2.), (1000., 12., 20.)], precision, 48000, true);
        let saved_only = Cache::default().render(&saved, || false).unwrap();
        assert!(saved_only.actual.is_none());
        assert_eq!(saved_only.counters.composite_builds, 1);
        let (_, applied) = graph_receipt_fixture(saved, 1);
        let mut cache = Cache::default();
        let both = cache.render(&applied, || false).unwrap();
        let actual = both.actual.as_ref().unwrap();
        assert!(both.preview_available && !both.composite.vertices.is_empty());
        assert_eq!(both.counters.composite_builds, 1);
        assert_eq!(both.counters.band_builds, saved_only.counters.band_builds);
        assert_eq!(both.counters.evaluations, saved_only.counters.evaluations);
        assert_eq!(both.composite.vertices, saved_only.composite.vertices);
        assert_eq!(actual.vertices, saved_only.composite.vertices);
        assert_eq!(actual.limited, saved_only.composite.limited);
        assert!(Arc::ptr_eq(&both.composite, actual));

        // A changed identical pair also samples its new composite only once.
        let changed = publication(&[(300., 9., 2.)], precision, 48000, true);
        let changed_only = Cache::default().render(&changed, || false).unwrap();
        let (_, changed) = graph_receipt_fixture(changed, 2);
        let before = cache.counters;
        let next = cache.render(&changed, || false).unwrap();
        assert_eq!(next.counters.composite_builds, before.composite_builds + 1);
        assert_eq!(
            next.counters.evaluations - before.evaluations,
            changed_only.counters.evaluations
        );
        assert!(Arc::ptr_eq(&next.composite, next.actual.as_ref().unwrap()));
        assert!(!Arc::ptr_eq(&next.composite, &both.composite));
    }
}

#[test]
fn eq_graph_saved_changes_preserve_applied_and_withholding_never_invents_actual() {
    use crate::ui::eq_graph_binding_tests::graph_receipt_fixture;
    let original = publication(&[(1000., 6., 2.)], Precision::F64, 48000, true);
    let (_, original) = graph_receipt_fixture(original, 1);
    let mut cache = Cache::default();
    let first = cache.render(&original, || false).unwrap();
    let old_actual = first.actual.as_ref().unwrap().clone();
    let old_vertices = old_actual.vertices.clone();
    let mut changed = publication(&[(1000., 9., 2.)], Precision::F64, 48000, true);
    changed.applied = original.applied.clone();
    let next = cache.render(&changed, || false).unwrap();
    assert_eq!(next.counters.composite_builds, 2);
    assert!(Arc::ptr_eq(next.actual.as_ref().unwrap(), &old_actual));
    assert_eq!(next.actual.as_ref().unwrap().vertices, old_vertices);
    assert!(!Arc::ptr_eq(&next.composite, &old_actual));
    assert_ne!(next.composite.vertices, old_vertices);

    // Returning Saved to old Applied reuses the active slot in the other direction.
    let back = cache.render(&original, || false).unwrap();
    assert_eq!(back.counters.composite_builds, 2);
    assert!(Arc::ptr_eq(&back.composite, &old_actual));
    let before_withheld = cache.counters;
    let mut withheld = original.clone();
    withheld.applied = None;
    let hidden_actual = cache.render(&withheld, || false).unwrap();
    assert!(hidden_actual.actual.is_none());
    assert!(cache.active.is_none());
    assert!(Arc::ptr_eq(&hidden_actual.composite, &old_actual));
    assert_eq!(cache.counters.evaluations, before_withheld.evaluations);

    // The explicit receipt-bearing publication can repopulate active geometry.
    let reinjected = cache.render(&original, || false).unwrap();
    assert!(Arc::ptr_eq(
        &reinjected.composite,
        reinjected.actual.as_ref().unwrap()
    ));
    assert_eq!(cache.counters.composite_builds, 2);
    assert_eq!(cache.counters.evaluations, before_withheld.evaluations);
    let before_cancel = cache.counters;
    assert!(matches!(
        cache.render(&original, || true),
        Err(GraphError::Canceled)
    ));
    assert_eq!(cache.counters, before_cancel);
}

#[test]
fn eq_graph_cross_slot_reuse_requires_complete_response_identity() {
    let p = publication(&[(1000., 6., 2.)], Precision::F32, 48000, true);
    let source = p.saved_or_draft.as_ref().unwrap();
    let baseline = Cache::default().render(&p, || false).unwrap();
    // Isolate each stale cache-key field while keeping the valid source fixed.
    // Geometry equality alone cannot authenticate any of these cache entries.
    for field in ["rounded_bits", "rate", "precision", "coefficient_policy"] {
        let mut key = source.identity.clone();
        match field {
            "rounded_bits" => key.rounded_sections[0].as_mut().unwrap()[0] ^= 1,
            "rate" => key.rate = 44100,
            "precision" => key.precision = Precision::F64,
            "coefficient_policy" => key.coefficient_policy += 1,
            _ => unreachable!(),
        }
        let peer = CompositeCache {
            key: key.clone(),
            curve: baseline.composite.clone(),
        };
        let mut slot = Some(CompositeCache {
            key,
            curve: baseline.composite.clone(),
        });
        let mut counters = Counters::default();
        let curve =
            cached_composite(&mut slot, Some(&peer), source, &|| false, &mut counters).unwrap();
        assert_eq!(counters.composite_builds, 1, "{field}");
        assert!(counters.evaluations > 0, "{field}");
        assert_eq!(counters.cache_hits, 0, "{field}");
        assert!(!Arc::ptr_eq(&curve, &peer.curve), "{field}");
        assert_eq!(curve.vertices, baseline.composite.vertices, "{field}");
        assert_eq!(slot.as_ref().unwrap().key, source.identity, "{field}");
    }
}

#[test]
fn eq_graph_nyquist_disabled_preview_range_and_stored_points_survive() {
    let mut p = publication(
        &[(1000., 24., 20.), (12000., 24., 20.), (20000., -24., 20.)],
        Precision::F64,
        24000,
        false,
    );
    let preview = publication(
        &[(1000., 24., 20.), (12000., 24., 20.), (20000., -24., 20.)],
        Precision::F64,
        24000,
        true,
    );
    p.disabled_preview = preview.saved_or_draft;
    let r = Cache::default().render(&p, || false).unwrap();
    assert!(r.disabled && r.disabled_preview_available);
    assert!(
        r.disabled_flat
            .as_ref()
            .unwrap()
            .vertices
            .iter()
            .all(|v| v.db == 0.)
    );
    assert_eq!(r.intent.shape.points.as_slice().len(), 3);
    assert!(r.disabled_flat.as_ref().unwrap().vertices.len() <= 65);
    assert_eq!(r.bands.len(), 1);
    assert!(r.composite.vertices.last().unwrap().x < x(12000.));
    assert!(r.range.minimum <= -24. && r.range.maximum >= 24.);
    let points = vec![(1000., 24., 2.); 4];
    let p = publication(&points, Precision::F64, 48000, true);
    let r = Cache::default().render(&p, || false).unwrap();
    assert!(r.range.maximum >= 95.9);
    assert!(r.range.minimum <= -24.);
    println!(
        "expanded range {:?}, maximum curve {}",
        r.range,
        r.composite.vertices.iter().map(|v| v.db).fold(0., f64::max)
    );
}
#[test]
fn eq_graph_cancel_is_bounded_before_work_and_stale_identity_is_rejected() {
    let mut p = publication(&[(1000., 12., 20.)], Precision::F64, 48000, true);
    let mut cache = Cache::default();
    assert!(matches!(
        cache.render(&p, || true),
        Err(GraphError::Canceled)
    ));
    assert_eq!(cache.counters.evaluations, 0);
    p.intent.rate = 44100;
    assert!(matches!(
        cache.render(&p, || false),
        Err(GraphError::Identity)
    ));
    assert_eq!(cache.counters.evaluations, 0);
}

#[test]
fn eq_graph_budget_exhaustion_warns_without_truncating_domain_and_all_32_points_remain() {
    let p = publication(&[(1000., 24., 20.)], Precision::F64, 48000, true);
    let mut counters = Counters::default();
    let curve = sample(
        p.saved_or_draft.as_ref().unwrap().views(),
        48000,
        128,
        &|| false,
        &mut counters,
    )
    .unwrap();
    assert!(curve.limited);
    assert!(curve.vertices.len() <= 128);
    assert_eq!(curve.vertices.first().unwrap().x, 0.);
    assert_eq!(curve.vertices.last().unwrap().x, 1.);
    let p = publication(&vec![(20000., 24., 20.); 32], Precision::F32, 8000, true);
    let r = Cache::default().render(&p, || false).unwrap();
    assert_eq!(r.intent.shape.points.as_slice().len(), 32);
    assert!(r.bands.is_empty());
    assert!(r.composite.vertices.iter().all(|v| v.db == 0.));
    println!(
        "limited test vertices={} evaluations={} ; inactive saved points={}",
        curve.vertices.len(),
        counters.evaluations,
        r.intent.shape.points.as_slice().len()
    );
}

#[test]
fn eq_graph_preview_worker_compiles_once_and_reuses_rounded_result_after_hidden_fence() {
    use crate::ui::eq_graph_worker::Worker;
    let mut p = publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
    p.saved_or_draft = None;
    p.preview_current = false;
    p.display_only = true;
    let w = Worker::new(|| false).unwrap();
    w.visible(true);
    w.submit_preview(Arc::new(p)).unwrap();
    w.wait_idle();
    let reply = w.take().unwrap().unwrap();
    assert!(reply.publication.saved_or_draft.is_some());
    assert!(reply.publication.display_only);
    assert!(reply.publication.applied.is_none());
    assert_eq!(w.counters().preview_compiles, 1);
    let rounded = reply.publication;
    w.visible(false);
    let hidden = w.counters();
    for _ in 0..100 {
        assert_eq!(w.submit_preview(rounded.clone()), Err(GraphError::Canceled));
    }
    assert_eq!(w.counters(), hidden);
    assert!(w.take().is_none());
    w.visible(true);
    w.submit_preview(rounded).unwrap();
    w.wait_idle();
    assert!(w.take().unwrap().is_ok());
    assert_eq!(w.counters().preview_compiles, 1);
    assert_eq!(w.counters().evaluations, hidden.evaluations);
}

#[test]
fn eq_graph_worker_hide_fence_proves_no_hidden_evaluations_or_stale_reply() {
    use crate::ui::eq_graph_worker::Worker;
    let p = Arc::new(publication(
        &[(1000., 12., 20.)],
        Precision::F64,
        48000,
        true,
    ));
    let w = Worker::new(|| false).unwrap();
    assert_eq!(w.submit(p.clone()), Err(GraphError::Canceled));
    assert_eq!(w.counters().evaluations, 0);
    w.visible(true);
    w.submit(p.clone()).unwrap();
    w.wait_idle();
    assert!(w.take().unwrap().is_ok());
    let before = w.counters();
    w.submit(p.clone()).unwrap();
    w.visible(false);
    let hidden = w.counters();
    for _ in 0..100 {
        assert_eq!(w.submit(p.clone()), Err(GraphError::Canceled));
    }
    assert_eq!(w.counters(), hidden);
    assert!(w.take().is_none());
    w.visible(true);
    w.submit(p).unwrap();
    w.wait_idle();
    assert!(w.take().unwrap().is_ok());
    assert_eq!(w.counters().evaluations, before.evaluations);
    println!(
        "worker first={before:?}, hidden={hidden:?}, reopened={:?}",
        w.counters()
    );
}

//! Synthetic complete-tuple matrices. No endpoint, stream or personal media.
use kouphonic::{
    pcm::{
        Alignment, Conventional, Encoding, IntegerSpec, Layout, MappingTier, NativeSample, PcmView,
        Precision, PrecisionPolicy, Samples, Speaker, encoding_order,
    },
    playback::output_policy::*,
};
use std::{cell::Cell, collections::HashSet, time::Duration};

// Independent golden order for the adopted 7350..=384000 envelope. The
// production generator must not supply its own expected rate set or count.
const SOURCE_FOLLOW_RATES_44100: [u32; 19] = [
    44100, 48000, 32000, 64000, 24000, 88200, 22050, 96000, 16000, 128000, 12000, 176400, 11025,
    192000, 8000, 256000, 7350, 352800, 384000,
];

fn key() -> EndpointKey {
    EndpointKey {
        id: "synthetic".into(),
        generation: 7,
    }
}
fn source(layout: Conventional, rate: u32) -> Source {
    Source {
        rate,
        layout: layout.layout(),
        native: NativeSample::F32,
    }
}
fn fixed(rate: u32) -> Preferences {
    Preferences {
        rate: RatePolicy::Fixed(rate),
        ..Preferences::default()
    }
}
#[derive(Default)]
struct Clock {
    elapsed: Cell<Duration>,
    canceled: Cell<bool>,
}
impl SearchControl for Clock {
    fn elapsed(&self) -> Duration {
        self.elapsed.get()
    }
    fn canceled(&self) -> bool {
        self.canceled.get()
    }
}
type QueryAnswer<'a> = dyn FnMut(&WireFormat) -> Result<Support, Fault> + 'a;
struct Fake<'a> {
    key: EndpointKey,
    seen: Vec<WireFormat>,
    answer: Box<QueryAnswer<'a>>,
}
impl<'a> Fake<'a> {
    fn new(f: impl FnMut(&WireFormat) -> Result<Support, Fault> + 'a) -> Self {
        Self {
            key: key(),
            seen: Vec::new(),
            answer: Box::new(f),
        }
    }
    fn supports(f: impl Fn(Tuple) -> bool + 'a) -> Self {
        Self::new(move |w| {
            Ok(if f(w.tuple()) {
                Support::Supported
            } else {
                Support::Unsupported
            })
        })
    }
}
impl FormatQuery for Fake<'_> {
    fn endpoint(&self) -> &EndpointKey {
        &self.key
    }
    fn exclusive_support(&mut self, w: &WireFormat) -> Result<Support, Fault> {
        self.seen.push(*w);
        (self.answer)(w)
    }
}
fn search(s: Source, p: Preferences) -> Search {
    Search::new(key(), s, p, Budget::default()).unwrap()
}
fn pick(s: Source, p: Preferences, f: impl Fn(Tuple) -> bool) -> (Decision, Vec<WireFormat>) {
    let mut fake = Fake::supports(f);
    let d = search(s, p)
        .next_supported(&mut fake, &Clock::default())
        .unwrap();
    (d, fake.seen)
}

#[test]
fn native_layout_at_alternate_rate_beats_source_rate_stereo() {
    let (d, seen) = pick(
        source(Conventional::FiveOneSide, 44100),
        Preferences::default(),
        |t| {
            (t.rate() == 48000 && t.layout().mask() == 1551)
                || (t.rate() == 44100 && t.layout().mask() == 3)
        },
    );
    assert_eq!(
        (
            d.mapping,
            d.wire.tuple().rate(),
            d.wire.tuple().layout().mask()
        ),
        (MappingTier::Exact, 48000, 1551)
    );
    assert!(d.resample);
    assert!(seen.iter().all(|w| w.tuple().layout().mask() == 1551));
}
#[test]
fn real_stereo_at_alternate_rate_beats_source_rate_expansion() {
    let (d, seen) = pick(
        source(Conventional::Stereo, 44100),
        Preferences::default(),
        |t| {
            (t.rate() == 48000 && t.layout().mask() == 3)
                || (t.rate() == 44100 && t.layout().mask() == 1551)
        },
    );
    assert_eq!(
        (d.mapping, d.wire.tuple().rate()),
        (MappingTier::Exact, 48000)
    );
    assert!(seen.iter().all(|w| w.tuple().layout().mask() == 3));
}
#[test]
fn exact_stereo_all_encodings_and_both_headers_precede_expansion() {
    let (d, seen) = pick(source(Conventional::Stereo, 44100), fixed(44100), |t| {
        (t.layout().mask() == 3 && t.encoding() == Encoding::Pcm16 && t.form() == HeaderForm::Basic)
            || t.layout().mask() == 1551
    });
    assert_eq!(d.mapping, MappingTier::Exact);
    assert_eq!(d.wire.tuple().encoding(), Encoding::Pcm16);
    assert_eq!(d.wire.tuple().form(), HeaderForm::Basic);
    assert_eq!(seen.len(), 11); // six encodings, padded24 has no basic alias.
}
#[test]
fn basic_packed24_quirk_is_queried_before_any_expansion() {
    let p = Preferences {
        encoding: Some(Encoding::Pcm24),
        ..fixed(44100)
    };
    let (d, seen) = pick(source(Conventional::Stereo, 44100), p, |t| {
        t.encoding() == Encoding::Pcm24 && t.form() == HeaderForm::Basic
    });
    assert_eq!(seen.len(), 2);
    assert_eq!(d.wire.as_bytes().len(), 18);
    assert_eq!(d.wire.tuple().block_align(), 6);
    assert_eq!(&d.wire.as_bytes()[0..2], &[1, 0]);
}
#[test]
fn stereo_expansion_exhausts_real_stereo_then_preserves_fl_fr_only() {
    let (d, seen) = pick(
        source(Conventional::Stereo, 44100),
        Preferences::default(),
        |t| t.layout().mask() == 1551 && t.rate() == 44100,
    );
    assert_eq!(d.mapping, MappingTier::ZeroInsertion);
    let stereo: Vec<_> = seen
        .iter()
        .filter(|w| w.tuple().layout().mask() == 3)
        .collect();
    // Six extensible encodings plus five basic aliases at every permitted rate.
    assert_eq!(stereo.len(), SOURCE_FOLLOW_RATES_44100.len() * 11);
    for rate in SOURCE_FOLLOW_RATES_44100 {
        assert_eq!(
            stereo.iter().filter(|w| w.tuple().rate() == rate).count(),
            11
        );
    }
    assert_eq!(d.active_channels, 3);
    let matrix = d.matrix::<f64>().unwrap();
    let view = PcmView::new(
        Samples::Interleaved(&[0.25, -0.75]),
        1,
        Conventional::Stereo.layout(),
    )
    .unwrap();
    let mut out = [9.0; 6];
    matrix.apply(view, &mut out).unwrap();
    assert_eq!(out, [0.25, -0.75, 0.0, 0.0, 0.0, 0.0]);
    assert!(out[2..].iter().all(|x| x.to_bits() == 0));
}
#[test]
fn source_rate_and_nearest_alternate_order_are_exact() {
    let r = permitted_rates(44100, RatePolicy::SourceFollow).unwrap();
    assert_eq!(r, SOURCE_FOLLOW_RATES_44100);
    let r = permitted_rates(12345, RatePolicy::SourceFollow).unwrap();
    assert_eq!(
        r,
        [
            12345, 12000, 11025, 16000, 8000, 7350, 22050, 24000, 32000, 44100, 48000, 64000,
            88200, 96000, 128000, 176400, 192000, 256000, 352800, 384000,
        ]
    );
    let r = permitted_rates(16000, RatePolicy::SourceFollow).unwrap();
    assert!(r.iter().position(|&x| x == 32000) < r.iter().position(|&x| x == 8000));
    let (d, _) = pick(
        source(Conventional::Stereo, 44100),
        Preferences::default(),
        |t| [32000, 48000].contains(&t.rate()),
    );
    assert_eq!(d.wire.tuple().rate(), 48000);
}
#[test]
fn source_follow_7350_exact_stereo_precedes_source_rate_expansion() {
    let (d, seen) = pick(
        source(Conventional::Stereo, 44100),
        Preferences::default(),
        |t| {
            (t.layout().mask() == 3 && t.rate() == 7350)
                || (t.layout().mask() == 1551 && t.rate() == 44100)
        },
    );
    assert_eq!(
        (d.mapping, d.wire.tuple().rate()),
        (MappingTier::Exact, 7350)
    );
    assert!(d.resample);
    assert!(seen.iter().all(|w| w.tuple().layout().mask() == 3));
}
#[test]
fn fixed_rate_never_changes_even_when_native_exists_elsewhere() {
    let p = Preferences {
        encoding: Some(Encoding::Float32),
        ..fixed(44100)
    };
    let (d, seen) = pick(source(Conventional::FiveOneSide, 44100), p, |t| {
        (t.layout().mask() == 1551 && t.rate() == 48000) || t.layout().mask() == 3
    });
    assert_eq!(d.mapping, MappingTier::StereoFold);
    assert!(seen.iter().all(|w| w.tuple().rate() == 44100));
    let mut fake = Fake::supports(|t| t.rate() == 48000);
    assert!(matches!(
        search(source(Conventional::Stereo, 44100), p).next_supported(&mut fake, &Clock::default()),
        Err(Error::NoSupportedCandidate { .. })
    ));
    assert!(fake.seen.iter().all(|w| w.tuple().rate() == 44100));
}
#[test]
fn explicit_encoding_is_strict_even_if_another_would_preserve_layout() {
    let p = Preferences {
        encoding: Some(Encoding::Pcm16),
        ..Preferences::default()
    };
    let (d, seen) = pick(source(Conventional::FiveOneSide, 44100), p, |t| {
        (t.layout().mask() == 1551 && t.encoding() == Encoding::Float32)
            || (t.layout().mask() == 3 && t.encoding() == Encoding::Pcm16)
    });
    assert_eq!(d.mapping, MappingTier::StereoFold);
    assert!(seen.iter().all(|w| w.tuple().encoding() == Encoding::Pcm16));
}
#[test]
fn lossless_superset_across_rates_precedes_any_fold() {
    let (d, _) = pick(
        source(Conventional::FiveOneSide, 44100),
        Preferences::default(),
        |t| {
            (t.layout().mask() == 1599 && t.rate() == 48000)
                || (t.layout().mask() == 3 && t.rate() == 44100)
        },
    );
    assert_eq!(
        (
            d.mapping,
            d.wire.tuple().layout().mask(),
            d.wire.tuple().rate()
        ),
        (MappingTier::ZeroInsertion, 1599, 48000)
    );
}
#[test]
fn side_and_back_are_distinct_and_never_aliased() {
    for (source_layout, wrong) in [
        (Conventional::FiveOneSide, 63),
        (Conventional::FiveOneBack, 1551),
    ] {
        let (d, _) = pick(source(source_layout, 48000), fixed(48000), |t| {
            t.layout().mask() == wrong
        });
        assert_eq!(d.mapping, MappingTier::StereoFoldInserted);
        assert_eq!(d.active_channels, 3);
    }
}
#[test]
fn all_known_masks_are_genuine_extensible_with_canonical_interleave() {
    let expected = [
        4, 3, 11, 7, 15, 51, 1539, 59, 1547, 55, 1543, 63, 1551, 1807, 1599,
    ];
    for (c, mask) in Conventional::ALL.into_iter().zip(expected) {
        let t = Tuple::new(96000, mask, Encoding::Pcm24In32, HeaderForm::Extensible).unwrap();
        let wire = t.wire();
        assert_eq!(WireFormat::parse(wire.as_bytes()).unwrap(), wire);
        assert_eq!(t.layout(), c.layout());
        assert_eq!(t.layout().channels(), mask.count_ones() as usize);
        assert!(
            t.layout()
                .speakers()
                .windows(2)
                .all(|s| (s[0] as u32) < s[1] as u32)
        );
        assert_eq!(t.block_align(), (c.layout().channels() * 4) as u16);
        assert_eq!(t.average_bytes(), 96000 * u32::from(t.block_align()));
        assert_eq!(&wire.as_bytes()[18..20], &[24, 0]);
    }
}
#[test]
fn source_permutation_stays_source_order_and_maps_to_mask_order() {
    let mut s = source(Conventional::FiveOneSide, 48000);
    s.layout = Layout::new(&[
        Speaker::Sr,
        Speaker::Sl,
        Speaker::Fc,
        Speaker::Lfe,
        Speaker::Fr,
        Speaker::Fl,
    ])
    .unwrap();
    let (d, _) = pick(s, fixed(48000), |_| true);
    assert_eq!(d.mapping, MappingTier::Exact);
    assert_eq!(d.source.layout, s.layout);
    assert_eq!(d.wire.tuple().layout(), Conventional::FiveOneSide.layout());
    let mut out = [0.0; 6];
    d.matrix::<f64>()
        .unwrap()
        .apply(
            PcmView::new(Samples::Interleaved(&[6., 5., 3., 4., 2., 1.]), 1, s.layout).unwrap(),
            &mut out,
        )
        .unwrap();
    assert_eq!(out, [1., 2., 3., 4., 5., 6.]);
}
#[test]
fn mono_unity_image_uses_real_stereo_before_larger_layouts() {
    let (d, seen) = pick(source(Conventional::Mono, 48000), fixed(48000), |t| {
        t.layout().mask() != 4
    });
    assert_eq!(d.wire.tuple().layout().mask(), 3);
    assert_eq!(d.mapping, MappingTier::ZeroInsertion);
    assert!(
        seen[..seen.len() - 1]
            .iter()
            .all(|w| w.tuple().layout().mask() == 4)
    );
    let (d, _) = pick(source(Conventional::Mono, 48000), fixed(48000), |t| {
        t.layout().mask() == 1551
    });
    assert_eq!(d.active_channels, 4); // FC only, no duplication into a superset.
}
#[test]
fn shared_uses_actual_mix_and_reports_fold_insertion_and_precision() {
    let p = Preferences {
        encoding: Some(Encoding::Pcm16),
        precision: PrecisionPolicy::ForceF64,
        ..fixed(192000)
    };
    let mix = Tuple::new(48000, 63, Encoding::Float32, HeaderForm::Extensible)
        .unwrap()
        .wire();
    let d = shared_decision(key(), source(Conventional::FiveOneSide, 44100), p, mix).unwrap();
    assert_eq!(d.mode, Mode::Shared);
    assert_eq!(d.mapping, MappingTier::StereoFoldInserted);
    assert_eq!(d.active_channels, 3);
    assert_eq!(d.processing_precision, Precision::F64);
    assert_eq!(d.wire.tuple().encoding(), Encoding::Float32);
    assert_eq!(d.wire.tuple().rate(), 48000);
    assert_eq!(d.requested, p);
    assert_eq!(d.source.native, NativeSample::F32);
    assert!(d.resample);
}
#[test]
fn shared_exact_superset_stereo_and_mono_mappings_use_accepted_core() {
    for (from, mask, tier) in [
        (Conventional::FiveOneSide, 1551, MappingTier::Exact),
        (Conventional::FiveOneSide, 1599, MappingTier::ZeroInsertion),
        (Conventional::FiveOneSide, 3, MappingTier::StereoFold),
        (Conventional::FiveOneSide, 4, MappingTier::MonoFold),
        (Conventional::Stereo, 1551, MappingTier::ZeroInsertion),
        (Conventional::Mono, 3, MappingTier::ZeroInsertion),
    ] {
        let mix = Tuple::new(48000, mask, Encoding::Pcm16, HeaderForm::Extensible)
            .unwrap()
            .wire();
        let d = shared_decision(key(), source(from, 48000), Preferences::default(), mix).unwrap();
        assert_eq!(d.mapping, tier);
        assert_eq!(d.matrix::<f32>().unwrap().tier(), tier);
    }
}
#[test]
fn unknown_layouts_and_malformed_wire_are_rejected_without_guessing() {
    // Positioned roles outside the old conventional catalogue are now known.
    // Wire validity still grants no undefined fold or codec-profile admission.
    for mask in [1, 2, 0x40, 0x3f | 0x8000, 0xffff, 0x600] {
        let wire = Tuple::new(48000, mask, Encoding::Float32, HeaderForm::Extensible)
            .unwrap()
            .wire();
        assert_eq!(WireFormat::parse(wire.as_bytes()).unwrap(), wire);
    }
    for mask in [0, 1 << 18, 1 << 31, 3 | (1 << 18), u32::MAX] {
        assert_eq!(
            Tuple::new(48000, mask, Encoding::Float32, HeaderForm::Extensible),
            Err(Error::UnknownLayout)
        );
    }
    let good = Tuple::new(48000, 1551, Encoding::Pcm24In32, HeaderForm::Extensible)
        .unwrap()
        .wire();
    for offset in [0, 2, 4, 8, 12, 14, 16, 18, 20, 24, 31, 39] {
        let mut bad = good.as_bytes().to_vec();
        bad[offset] ^= 0x80;
        assert!(WireFormat::parse(&bad).is_err(), "offset {offset}");
    }
    for len in 0..40 {
        assert!(WireFormat::parse(&good.as_bytes()[..len]).is_err());
    }
    assert_eq!(
        Tuple::new(48000, 3, Encoding::Pcm24In32, HeaderForm::Basic),
        Err(Error::InvalidFormat)
    );
    assert_eq!(
        Tuple::new(48000, 63, Encoding::Float32, HeaderForm::Basic),
        Err(Error::InvalidFormat)
    );
}
#[test]
fn every_legal_encoding_header_roundtrips_with_exact_packing_descriptor() {
    for encoding in [
        Encoding::Pcm16,
        Encoding::Pcm24,
        Encoding::Pcm24In32,
        Encoding::Pcm32,
        Encoding::Float32,
        Encoding::Float64,
    ] {
        for mask in [3, 4, 1551, 1599] {
            for form in [HeaderForm::Extensible, HeaderForm::Basic] {
                if let Ok(t) = Tuple::new(384000, mask, encoding, form) {
                    assert_eq!(t.container_bits() as usize / 8, encoding.bytes());
                    assert_eq!(t.valid_bits() as u8, encoding.valid_bits());
                    assert_eq!(WireFormat::parse(t.wire().as_bytes()).unwrap().tuple(), t);
                }
            }
        }
    }
}
#[test]
fn integer_auto_order_preserves_precision_and_packed24_precedes_padded24() {
    for bits in [8, 16, 20, 24, 25, 32] {
        let mut s = source(Conventional::Stereo, 48000);
        s.native =
            NativeSample::Integer(IntegerSpec::new(32, bits, true, Alignment::Left).unwrap());
        let (d, _) = pick(s, fixed(48000), |_| true);
        let expected = if bits <= 16 {
            Encoding::Pcm16
        } else if bits <= 24 {
            Encoding::Pcm24
        } else {
            Encoding::Pcm32
        };
        assert_eq!(d.wire.tuple().encoding(), expected);
        assert_eq!(
            d.processing_precision,
            if bits > 24 {
                Precision::F64
            } else {
                Precision::F32
            }
        );
    }
    let mut s = source(Conventional::Stereo, 48000);
    s.native = NativeSample::Integer(IntegerSpec::new(8, 8, false, Alignment::Right).unwrap());
    let (d, _) = pick(s, fixed(48000), |_| true);
    assert_eq!(d.wire.tuple().encoding(), Encoding::Pcm16);
}
#[test]
fn f64_processing_does_not_require_a_float64_device() {
    for native in [
        NativeSample::F32,
        NativeSample::F64,
        NativeSample::Integer(IntegerSpec::new(32, 32, true, Alignment::Left).unwrap()),
    ] {
        let mut s = source(Conventional::Stereo, 48000);
        s.native = native;
        let p = Preferences {
            precision: PrecisionPolicy::ForceF64,
            ..fixed(48000)
        };
        let (d, _) = pick(s, p, |t| t.encoding() == Encoding::Float32);
        assert_eq!(d.processing_precision, Precision::F64);
        assert_eq!(d.source.native, native);
        assert_eq!(d.wire.tuple().encoding(), Encoding::Float32);
    }
}
#[test]
fn finite_enumeration_is_unique_layout_first_and_bounded() {
    for conventional in Conventional::ALL {
        let mut previous = MappingTier::Exact;
        let candidates =
            Candidates::new(source(conventional, 12345), Preferences::default()).unwrap();
        let mut unique = HashSet::new();
        for (i, (cursor, wire)) in candidates.enumerate() {
            assert!(cursor.tier >= previous);
            assert_eq!(cursor.candidate, i);
            previous = cursor.tier;
            assert!(unique.insert(wire.as_bytes().to_vec()));
        }
        assert!(unique.len() < MAX_PROBES);
        assert!(unique.len() > 1000);
    }
}
#[test]
fn probe_budget_exhaustion_does_not_authorize_stereo_expansion() {
    let budget = Budget::new(1, MAX_ELAPSED).unwrap();
    let mut s = Search::new(
        key(),
        source(Conventional::Stereo, 44100),
        Preferences::default(),
        budget,
    )
    .unwrap();
    let mut fake = Fake::supports(|t| t.layout().mask() != 3);
    assert!(matches!(
        s.next_supported(&mut fake, &Clock::default()),
        Err(Error::SearchIncomplete {
            cause: LimitCause::ProbeCount,
            cursor: Some(Cursor {
                tier: MappingTier::Exact,
                ..
            }),
            probes: 1
        })
    ));
    assert_eq!(fake.seen.len(), 1);
    assert_eq!(
        s.next_supported(&mut fake, &Clock::default()),
        Err(Error::Terminal)
    );
}
#[test]
fn elapsed_boundary_and_cancellation_before_and_after_query() {
    for cancel in [false, true] {
        let clock = Clock::default();
        let mut fake = Fake::new(|_| {
            if cancel {
                clock.canceled.set(true)
            } else {
                clock.elapsed.set(MAX_ELAPSED)
            };
            Ok(Support::Supported)
        });
        let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
        let e = s.next_supported(&mut fake, &clock).unwrap_err();
        assert!(if cancel {
            matches!(e, Error::Canceled { probes: 1, .. })
        } else {
            matches!(
                e,
                Error::SearchIncomplete {
                    cause: LimitCause::Elapsed,
                    probes: 1,
                    ..
                }
            )
        });
        assert_eq!(fake.seen.len(), 1);
    }
    for cancel in [false, true] {
        let clock = Clock::default();
        if cancel {
            clock.canceled.set(true)
        } else {
            clock.elapsed.set(MAX_ELAPSED)
        };
        let mut fake = Fake::supports(|_| true);
        assert!(
            search(source(Conventional::Stereo, 48000), fixed(48000))
                .next_supported(&mut fake, &clock)
                .is_err()
        );
        assert!(fake.seen.is_empty());
    }
}
#[test]
fn unsupported_is_finite_candidate_exhaustion_and_limits_cannot_be_disabled() {
    assert!(Budget::new(MAX_PROBES + 1, MAX_ELAPSED).is_err());
    assert!(Budget::new(MAX_PROBES, MAX_ELAPSED + Duration::from_nanos(1)).is_err());
    assert!(Budget::new(0, MAX_ELAPSED).is_err());
    assert!(Budget::new(1, Duration::ZERO).is_err());
    let mut fake = Fake::supports(|_| false);
    let mut s = search(source(Conventional::Stereo, 44100), Preferences::default());
    assert_eq!(
        s.next_supported(&mut fake, &Clock::default()),
        Err(Error::NoSupportedCandidate { probes: 1900 })
    );
    assert_eq!(s.probes(), fake.seen.len());
    // Per rate: mono/stereo each have 6 extensible + 5 basic forms; the other
    // 13 conventional layouts each have 6 extensible forms: 22 + 78 = 100.
    // Pin each component so a duplicate or a missing layout/rate cannot hide
    // behind a matching aggregate count.
    for rate in SOURCE_FOLLOW_RATES_44100 {
        let at_rate: Vec<_> = fake
            .seen
            .iter()
            .filter(|w| w.tuple().rate() == rate)
            .collect();
        assert_eq!(at_rate.len(), 100);
        for (mask, count) in [
            (4, 11),
            (3, 11),
            (11, 6),
            (7, 6),
            (15, 6),
            (51, 6),
            (1539, 6),
            (59, 6),
            (1547, 6),
            (55, 6),
            (1543, 6),
            (63, 6),
            (1551, 6),
            (1807, 6),
            (1599, 6),
        ] {
            assert_eq!(
                at_rate
                    .iter()
                    .filter(|w| w.tuple().layout().mask() == mask)
                    .count(),
                count
            );
        }
    }
    let unique: HashSet<_> = fake.seen.iter().map(|w| w.as_bytes()).collect();
    assert_eq!(unique.len(), 1900);
}
#[test]
fn device_and_com_errors_stop_instead_of_downgrading() {
    for fault in [
        Fault::DeviceInvalidated(-1),
        Fault::AccessDenied(-2),
        Fault::CompetingSession(-3),
        Fault::Resource(-4),
        Fault::Com(-5),
        Fault::UnexpectedSuccess(1),
    ] {
        let mut fake = Fake::new(|_| Err(fault));
        let mut s = search(source(Conventional::Stereo, 48000), Preferences::default());
        assert_eq!(
            s.next_supported(&mut fake, &Clock::default()),
            Err(Error::Native(fault))
        );
        assert_eq!(fake.seen.len(), 1);
        assert_eq!(
            s.next_supported(&mut fake, &Clock::default()),
            Err(Error::Terminal)
        );
    }
}
#[test]
fn endpoint_generation_mismatch_prevents_any_query() {
    let mut fake = Fake::supports(|_| true);
    fake.key.generation += 1;
    let mut s = search(source(Conventional::Stereo, 48000), Preferences::default());
    assert_eq!(
        s.next_supported(&mut fake, &Clock::default()),
        Err(Error::EndpointChanged)
    );
    assert!(fake.seen.is_empty());
}
#[test]
fn provisional_support_requires_real_init_and_unsupported_advances_in_order() {
    let clock = Clock::default();
    let mut fake = Fake::supports(|_| true);
    let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
    let first = s.next_supported(&mut fake, &clock).unwrap();
    assert_eq!(
        s.next_supported(&mut fake, &clock),
        Err(Error::AwaitingInitialization)
    );
    assert_eq!(
        s.initialization_result(
            InitResult::Rejected {
                primary: InitFailure::UnsupportedFormat,
                cleanup: Ok(())
            },
            &clock
        ),
        Ok(InitDisposition::Retry(Retry::NextCandidate))
    );
    let second = s.next_supported(&mut fake, &clock).unwrap();
    assert_eq!(first.wire.tuple().form(), HeaderForm::Extensible);
    assert_eq!(second.wire.tuple().form(), HeaderForm::Basic);
    let ready = s
        .initialization_result(InitResult::Initialized { period_hns: 100000 }, &clock)
        .unwrap();
    assert_eq!(
        ready,
        InitDisposition::Ready(Box::new(InitializedDecision {
            decision: second,
            period_hns: 100000
        }))
    );
    assert_eq!(s.next_supported(&mut fake, &clock), Err(Error::Terminal));
}
#[test]
fn alignment_retry_is_one_fresh_client_same_exact_tuple() {
    let clock = Clock::default();
    let mut fake = Fake::supports(|_| true);
    let mut s = search(source(Conventional::FiveOneSide, 48000), fixed(48000));
    let d = s.next_supported(&mut fake, &clock).unwrap();
    let result = InitResult::Rejected {
        primary: InitFailure::BufferNotAligned,
        cleanup: Ok(()),
    };
    assert_eq!(
        s.initialization_result(result, &clock),
        Ok(InitDisposition::Retry(Retry::FreshClientSameTuple))
    );
    assert_eq!(s.probes(), 1);
    assert_eq!(
        s.next_supported(&mut fake, &clock),
        Err(Error::AwaitingInitialization)
    );
    assert_eq!(d.wire, fake.seen[0]);
    assert_eq!(
        s.initialization_result(result, &clock),
        Err(Error::Initialization {
            primary: InitFailure::BufferNotAligned,
            cleanup: None
        })
    );
}
#[test]
fn initialization_errors_retain_primary_cleanup_and_cannot_retry_unsafely() {
    let clock = Clock::default();
    for primary in [
        InitFailure::UnsupportedFormat,
        InitFailure::BufferNotAligned,
        InitFailure::Native(Fault::DeviceInvalidated(-1)),
    ] {
        let mut fake = Fake::supports(|_| true);
        let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
        s.next_supported(&mut fake, &clock).unwrap();
        assert_eq!(
            s.initialization_result(
                InitResult::Rejected {
                    primary,
                    cleanup: Err(Fault::Com(-8))
                },
                &clock
            ),
            Err(Error::Initialization {
                primary,
                cleanup: Some(Fault::Com(-8))
            })
        );
        assert_eq!(s.next_supported(&mut fake, &clock), Err(Error::Terminal));
    }
    let mut fake = Fake::supports(|_| true);
    let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
    s.next_supported(&mut fake, &clock).unwrap();
    let primary = InitFailure::Native(Fault::AccessDenied(-2));
    assert_eq!(
        s.initialization_result(
            InitResult::Rejected {
                primary,
                cleanup: Ok(())
            },
            &clock
        ),
        Err(Error::Initialization {
            primary,
            cleanup: None
        })
    );
}
#[test]
fn initialization_retries_share_original_budget_and_post_init_cancel_is_not_ready() {
    let clock = Clock::default();
    let mut fake = Fake::supports(|_| true);
    let mut s = Search::new(
        key(),
        source(Conventional::Stereo, 48000),
        fixed(48000),
        Budget::new(1, MAX_ELAPSED).unwrap(),
    )
    .unwrap();
    s.next_supported(&mut fake, &clock).unwrap();
    s.initialization_result(
        InitResult::Rejected {
            primary: InitFailure::UnsupportedFormat,
            cleanup: Ok(()),
        },
        &clock,
    )
    .unwrap();
    assert!(matches!(
        s.next_supported(&mut fake, &clock),
        Err(Error::SearchIncomplete {
            cause: LimitCause::ProbeCount,
            ..
        })
    ));
    let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
    s.next_supported(&mut fake, &clock).unwrap();
    clock.canceled.set(true);
    assert!(matches!(
        s.initialization_result(InitResult::Initialized { period_hns: 100000 }, &clock),
        Err(Error::Canceled { .. })
    ));
}
#[cfg(windows)]
#[test]
fn native_hresult_classification_only_exact_s_ok_is_supported() {
    assert_eq!(interpret_exclusive_support(0), Ok(Support::Supported));
    assert_eq!(
        interpret_exclusive_support(0x88890008_u32 as i32),
        Ok(Support::Unsupported)
    );
    assert_eq!(
        interpret_exclusive_support(1),
        Err(Fault::UnexpectedSuccess(1))
    );
    assert!(matches!(
        interpret_exclusive_support(0x88890004_u32 as i32),
        Err(Fault::DeviceInvalidated(_))
    ));
    assert!(matches!(
        interpret_exclusive_support(0x80070005_u32 as i32),
        Err(Fault::AccessDenied(_))
    ));
    assert!(matches!(
        interpret_exclusive_support(0x80004005_u32 as i32),
        Err(Fault::Com(_))
    ));
}

struct SharedFake<'a> {
    exclusive: Fake<'a>,
    mix: WireFormat,
    calls: usize,
    after: Box<dyn FnMut() -> Result<(), Error> + 'a>,
}
impl FormatQuery for SharedFake<'_> {
    fn endpoint(&self) -> &EndpointKey {
        &self.exclusive.key
    }
    fn exclusive_support(&mut self, wire: &WireFormat) -> Result<Support, Fault> {
        self.exclusive.exclusive_support(wire)
    }
}
impl MixQuery for SharedFake<'_> {
    fn shared_mix(&mut self) -> Result<WireFormat, Error> {
        self.calls += 1;
        (self.after)()?;
        Ok(self.mix)
    }
}
#[test]
fn shared_query_checks_cancel_elapsed_and_native_errors_without_exclusive_query() {
    let mix = Tuple::new(48000, 3, Encoding::Float32, HeaderForm::Basic)
        .unwrap()
        .wire();
    for outcome in 0..4 {
        let clock = Clock::default();
        let mut fake = SharedFake {
            exclusive: Fake::supports(|_| true),
            mix,
            calls: 0,
            after: Box::new(|| {
                match outcome {
                    1 => clock.canceled.set(true),
                    2 => clock.elapsed.set(MAX_ELAPSED),
                    3 => return Err(Error::Native(Fault::DeviceInvalidated(-1))),
                    _ => (),
                }
                Ok(())
            }),
        };
        let result = query_shared(
            &mut fake,
            source(Conventional::Stereo, 44100),
            fixed(192000),
            Budget::default(),
            &clock,
        );
        match outcome {
            0 => {
                let d = result.unwrap();
                assert_eq!(d.mode, Mode::Shared);
                assert_eq!(d.wire, mix);
            }
            1 => assert!(matches!(
                result,
                Err(Error::Canceled {
                    cursor: None,
                    probes: 1
                })
            )),
            2 => assert!(matches!(
                result,
                Err(Error::SearchIncomplete {
                    cause: LimitCause::Elapsed,
                    cursor: None,
                    probes: 1
                })
            )),
            3 => assert_eq!(result, Err(Error::Native(Fault::DeviceInvalidated(-1)))),
            _ => unreachable!(),
        }
        assert_eq!(fake.calls, 1);
        assert!(fake.exclusive.seen.is_empty());
    }
    for cancel in [false, true] {
        let clock = Clock::default();
        if cancel {
            clock.canceled.set(true);
        } else {
            clock.elapsed.set(MAX_ELAPSED);
        }
        let mut fake = SharedFake {
            exclusive: Fake::supports(|_| true),
            mix,
            calls: 0,
            after: Box::new(|| Ok(())),
        };
        assert!(
            query_shared(
                &mut fake,
                source(Conventional::Stereo, 44100),
                Preferences::default(),
                Budget::default(),
                &clock
            )
            .is_err()
        );
        assert_eq!(fake.calls, 0);
    }
}
#[test]
fn pre_initialize_checks_exact_pending_tuple_cancel_time_and_endpoint_generation() {
    for outcome in 0..4 {
        let clock = Clock::default();
        let mut fake = Fake::supports(|_| true);
        let mut s = search(source(Conventional::Stereo, 48000), fixed(48000));
        let d = s.next_supported(&mut fake, &clock).unwrap();
        let mut endpoint = key();
        match outcome {
            1 => clock.canceled.set(true),
            2 => clock.elapsed.set(MAX_ELAPSED),
            3 => endpoint.generation += 1,
            _ => (),
        };
        let result = s.initialization_candidate(&endpoint, &clock);
        match outcome {
            0 => assert_eq!(result, Ok(d)),
            1 => assert!(matches!(result, Err(Error::Canceled { .. }))),
            2 => assert!(matches!(
                result,
                Err(Error::SearchIncomplete {
                    cause: LimitCause::Elapsed,
                    ..
                })
            )),
            3 => assert_eq!(result, Err(Error::EndpointChanged)),
            _ => unreachable!(),
        }
    }
}
#[test]
fn all_provisional_supported_but_init_unsupported_finishes_finite_order() {
    let clock = Clock::default();
    let mut fake = Fake::supports(|_| true);
    let p = Preferences {
        encoding: Some(Encoding::Float32),
        ..fixed(44100)
    };
    let mut s = search(source(Conventional::FiveOneSide, 44100), p);
    loop {
        match s.next_supported(&mut fake, &clock) {
            Ok(d) => {
                assert_eq!(s.initialization_candidate(&key(), &clock).unwrap(), d);
                assert_eq!(d.mode, Mode::Exclusive);
                s.initialization_result(
                    InitResult::Rejected {
                        primary: InitFailure::UnsupportedFormat,
                        cleanup: Ok(()),
                    },
                    &clock,
                )
                .unwrap();
            }
            Err(Error::NoSupportedCandidate { probes }) => {
                assert_eq!(probes, 17);
                break;
            }
            result => panic!("unexpected {result:?}"),
        }
    }
    assert_eq!(fake.seen.len(), 17);
}
#[test]
fn complete_candidate_order_is_lexicographic_tier_rate_layout_encoding_header() {
    for conventional in Conventional::ALL {
        let src = source(conventional, 44100);
        let preferences = Preferences::default();
        let rates = permitted_rates(src.rate, preferences.rate).unwrap();
        let encodings = encoding_order(src.native, Precision::F32, None);
        let mut previous = None;
        for (cursor, wire) in Candidates::new(src, preferences).unwrap() {
            let t = wire.tuple();
            let key = (
                cursor.tier,
                rates.iter().position(|&r| r == t.rate()).unwrap(),
                t.layout().channels().saturating_sub(src.layout.channels()),
                t.layout().mask(),
                encodings
                    .iter()
                    .position(|&e| e == Some(t.encoding()))
                    .unwrap(),
                usize::from(t.form() == HeaderForm::Basic),
            );
            if let Some(previous) = previous {
                assert!(previous < key, "{previous:?} -> {key:?}");
            }
            previous = Some(key);
        }
    }
}
#[cfg(windows)]
#[test]
fn actual_init_hresult_contract_is_distinct_from_support_and_stops_native_errors() {
    use windows::Win32::Media::Audio::{
        AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED, AUDCLNT_E_UNSUPPORTED_FORMAT,
    };
    assert_eq!(interpret_initialization_hresult(0), Ok(()));
    assert_eq!(
        interpret_initialization_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT.0),
        Err(InitFailure::UnsupportedFormat)
    );
    assert_eq!(
        interpret_initialization_hresult(AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED.0),
        Err(InitFailure::BufferNotAligned)
    );
    assert!(matches!(
        interpret_initialization_hresult(AUDCLNT_E_DEVICE_INVALIDATED.0),
        Err(InitFailure::Native(Fault::DeviceInvalidated(_)))
    ));
    assert!(matches!(
        interpret_initialization_hresult(AUDCLNT_E_DEVICE_IN_USE.0),
        Err(InitFailure::Native(Fault::CompetingSession(_)))
    ));
    assert!(matches!(
        interpret_initialization_hresult(AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED.0),
        Err(InitFailure::Native(Fault::AccessDenied(_)))
    ));
    assert_eq!(
        interpret_initialization_hresult(1),
        Err(InitFailure::Native(Fault::UnexpectedSuccess(1)))
    );
}

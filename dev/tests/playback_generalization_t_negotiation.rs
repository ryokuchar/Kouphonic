//! Deterministic actual policy/wire constructors; no endpoint or stream opens.
use kouphonic::{pcm, playback::output_policy::*};
use std::{collections::HashSet, time::Duration};

fn source() -> Source {
    Source {
        rate: 48000,
        layout: pcm::Conventional::Stereo.layout(),
        native: pcm::NativeSample::F32,
    }
}
fn key() -> EndpointKey {
    EndpointKey {
        id: "synthetic-general-output".into(),
        generation: 11,
    }
}
struct Clock;
impl SearchControl for Clock {
    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }
    fn canceled(&self) -> bool {
        false
    }
}
struct Query {
    key: EndpointKey,
    desired: WireFormat,
    seen: usize,
}
impl FormatQuery for Query {
    fn endpoint(&self) -> &EndpointKey {
        &self.key
    }
    fn exclusive_support(&mut self, wire: &WireFormat) -> Result<Support, Fault> {
        self.seen += 1;
        Ok(if *wire == self.desired {
            Support::Supported
        } else {
            Support::Unsupported
        })
    }
}

#[test]
fn observed_nonstandard_rate_and_positioned_output_can_be_discovered() {
    let desired = Tuple::new(
        123456,
        pcm::KNOWN_SPEAKER_MASK,
        pcm::Encoding::Float32,
        HeaderForm::Extensible,
    )
    .unwrap()
    .wire();
    let mut search = Search::with_hints(
        key(),
        source(),
        Preferences::default(),
        Budget::default(),
        &[desired],
    )
    .unwrap();
    let mut query = Query {
        key: key(),
        desired,
        seen: 0,
    };
    let decision = search.next_supported(&mut query, &Clock).unwrap();
    assert_eq!(decision.wire, desired);
    assert_eq!(decision.mapping, pcm::MappingTier::ZeroInsertion);
    assert_eq!(decision.active_channels, 3);
    assert!(query.seen > 1);
    // Support stays provisional and cannot bypass the original init protocol.
    assert_eq!(
        search.next_supported(&mut query, &Clock),
        Err(Error::AwaitingInitialization)
    );
}

#[test]
fn fixed_rate_and_encoding_do_not_follow_hint_preferences() {
    let hint = Tuple::new(
        123456,
        pcm::KNOWN_SPEAKER_MASK,
        pcm::Encoding::Float64,
        HeaderForm::Extensible,
    )
    .unwrap()
    .wire();
    let preferences = Preferences {
        rate: RatePolicy::Fixed(96000),
        encoding: Some(pcm::Encoding::Pcm24),
        ..Preferences::default()
    };
    let candidates: Vec<_> = Candidates::with_hints(source(), preferences, &[hint])
        .unwrap()
        .collect();
    assert!(!candidates.is_empty());
    assert!(candidates.iter().all(|(_,w)| w.tuple().rate()==96000 && w.tuple().encoding()==pcm::Encoding::Pcm24));
    assert!(
        candidates
            .iter()
            .any(|(_, w)| w.tuple().layout().channels() == 18)
    );
}

#[test]
fn new_role_source_keeps_exact_output_without_undefined_fold_or_panic() {
    let layout = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    let s = Source { layout, ..source() };
    let preferences = Preferences {
        rate: RatePolicy::Fixed(48000),
        ..Preferences::default()
    };
    let candidates: Vec<_> = Candidates::new(s, preferences).unwrap().collect();
    assert!(!candidates.is_empty());
    assert!(candidates.iter().all(|(_, w)| {
        pcm::Matrix::<f64>::new(layout, w.tuple().layout(), pcm::IncludeLfe::Off).is_ok()
    }));
    assert_eq!(candidates[0].0.tier, pcm::MappingTier::Exact);
    assert_eq!(candidates[0].1.tuple().layout(), layout);
    assert!(
        !candidates
            .iter()
            .any(|(_, w)| w.tuple().layout() == pcm::Conventional::Stereo.layout())
    );
}

#[test]
fn duplicate_hints_do_not_repeat_wire_candidates_and_hint_count_is_bounded() {
    let hint = Tuple::new(
        123456,
        pcm::KNOWN_SPEAKER_MASK,
        pcm::Encoding::Float32,
        HeaderForm::Extensible,
    )
    .unwrap()
    .wire();
    let mut seen = HashSet::new();
    for (_, wire) in
        Candidates::with_hints(source(), Preferences::default(), &[hint, hint]).unwrap()
    {
        assert!(seen.insert(wire.as_bytes().to_vec()));
    }
    assert!(matches!(
        Candidates::with_hints(
            source(),
            Preferences::default(),
            &[hint; MAX_CANDIDATE_HINTS + 1]
        ),
        Err(Error::InvalidFormat)
    ));
}

#[test]
fn eighteen_channel_wire_preserves_mask_valid_bits_and_byte_geometry() {
    let tuple = Tuple::new(
        192000,
        pcm::KNOWN_SPEAKER_MASK,
        pcm::Encoding::Pcm24In32,
        HeaderForm::Extensible,
    )
    .unwrap();
    assert_eq!(tuple.block_align(), 72);
    assert_eq!(tuple.average_bytes(), 13824000);
    assert_eq!(tuple.valid_bits(), 24);
    let wire = tuple.wire();
    assert_eq!(WireFormat::parse(wire.as_bytes()).unwrap(), wire);
    assert!(
        Tuple::new(
            48000,
            pcm::KNOWN_SPEAKER_MASK,
            pcm::Encoding::Float32,
            HeaderForm::Basic
        )
        .is_err()
    );
    let mut corrupt = wire.as_bytes().to_vec();
    corrupt[2..4].copy_from_slice(&17u16.to_le_bytes());
    assert_eq!(WireFormat::parse(&corrupt), Err(Error::InvalidFormat));
}

#[test]
fn t_rate7350_shared_and_fixed_rate_admission_uses_pcm_envelope_without_source_allowlists() {
    let output = Tuple::new(48000, 3, pcm::Encoding::Float32, HeaderForm::Extensible)
        .unwrap()
        .wire();
    for rate in [pcm::MIN_SAMPLE_RATE, 7351, 7999, 8000, pcm::MAX_SAMPLE_RATE] {
        let mut src = source();
        src.rate = rate;
        let decision = shared_decision(key(), src, Preferences::default(), output).unwrap();
        assert_eq!(decision.source.rate, rate);
        assert_eq!(decision.wire.tuple().rate(), 48000);
        assert_eq!(decision.mode, Mode::Shared);
        let rates = permitted_rates(rate, RatePolicy::SourceFollow).unwrap();
        assert_eq!(rates[0], rate);
        assert!(rates.contains(&7350) && rates.contains(&8000));
        assert!(rates.iter().all(|rate| pcm::sample_rate_supported(*rate)));
        assert_eq!(
            permitted_rates(48000, RatePolicy::Fixed(rate)).unwrap(),
            vec![rate]
        );
        let wire = Tuple::new(rate, 3, pcm::Encoding::Float32, HeaderForm::Extensible)
            .unwrap()
            .wire();
        assert_eq!(WireFormat::parse(wire.as_bytes()).unwrap(), wire);
    }
    for rate in [
        0,
        1,
        pcm::MIN_SAMPLE_RATE - 1,
        pcm::MAX_SAMPLE_RATE + 1,
        u32::MAX,
    ] {
        assert!(matches!(
            Tuple::new(rate, 3, pcm::Encoding::Float32, HeaderForm::Extensible),
            Err(Error::InvalidFormat)
        ));
        assert!(matches!(
            permitted_rates(rate, RatePolicy::SourceFollow),
            Err(Error::InvalidFormat)
        ));
        assert!(matches!(
            permitted_rates(48000, RatePolicy::Fixed(rate)),
            Err(Error::InvalidFormat)
        ));
        let mut src = source();
        src.rate = rate;
        assert!(matches!(
            shared_decision(key(), src, Preferences::default(), output),
            Err(Error::InvalidFormat)
        ));
    }
    // A coherent WAVEFORMATEX byte count cannot make a below-envelope wire valid.
    let mut bytes = Tuple::new(7350, 3, pcm::Encoding::Float32, HeaderForm::Extensible)
        .unwrap()
        .wire()
        .as_bytes()
        .to_vec();
    bytes[4..8].copy_from_slice(&7349u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&(7349u32 * 8).to_le_bytes());
    assert_eq!(WireFormat::parse(&bytes), Err(Error::InvalidFormat));
}

#[test]
fn t_rate7350_exclusive_support_is_provisional_and_fixed_initialization_refusal_cannot_change_rate()
{
    let mut src = source();
    src.rate = 7350;
    let preferences = Preferences {
        rate: RatePolicy::Fixed(7350),
        encoding: Some(pcm::Encoding::Float32),
        ..Preferences::default()
    };
    let desired = Tuple::new(7350, 3, pcm::Encoding::Float32, HeaderForm::Extensible)
        .unwrap()
        .wire();
    assert!(
        Candidates::with_hints(src, preferences, &[])
            .unwrap()
            .all(|(_, wire)| wire.tuple().rate() == 7350)
    );
    let mut search = Search::with_hints(key(), src, preferences, Budget::default(), &[]).unwrap();
    let mut query = Query {
        key: key(),
        desired,
        seen: 0,
    };
    let candidate = search.next_supported(&mut query, &Clock).unwrap();
    assert_eq!(candidate.mode, Mode::Exclusive);
    assert_eq!(candidate.wire, desired);
    assert_eq!(
        search.next_supported(&mut query, &Clock),
        Err(Error::AwaitingInitialization)
    );
    assert_eq!(
        search
            .initialization_candidate(&key(), &Clock)
            .unwrap()
            .wire,
        desired
    );
    assert_eq!(
        search
            .initialization_result(
                InitResult::Rejected {
                    primary: InitFailure::UnsupportedFormat,
                    cleanup: Ok(())
                },
                &Clock
            )
            .unwrap(),
        InitDisposition::Retry(Retry::NextCandidate)
    );
    assert!(matches!(
        search.next_supported(&mut query, &Clock),
        Err(Error::NoSupportedCandidate { .. })
    ));
    // These are software policy observations; no native endpoint was queried or initialized.
}

#[cfg(windows)]
#[test]
fn t_rate7350_aligned_duration_keeps_rounding_and_invalid_rate_fences_without_device_calls() {
    use kouphonic::playback::typed_transport::{Error as TransportError, native::NativeOutput};
    assert_eq!(NativeOutput::aligned_duration(7350, 7350), Ok(10_000_000));
    assert_eq!(NativeOutput::aligned_duration(735, 7350), Ok(1_000_000));
    assert_eq!(NativeOutput::aligned_duration(1, 7350), Ok(1361));
    assert_eq!(NativeOutput::aligned_duration(1, 7999), Ok(1250));
    for rate in [7350, 7351, 7999, 8000, pcm::MAX_SAMPLE_RATE] {
        assert!(NativeOutput::aligned_duration(u32::MAX, rate).unwrap() > 0);
        assert_eq!(
            NativeOutput::aligned_duration(0, rate),
            Err(TransportError::Capacity)
        );
    }
    for rate in [0, 1, 7349, 384001, u32::MAX] {
        assert_eq!(
            NativeOutput::aligned_duration(1, rate),
            Err(TransportError::Capacity)
        );
    }
}

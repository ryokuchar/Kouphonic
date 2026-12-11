//! Synthetic controls for the exact production consumed-clock timeline.
use super::*;

fn meta(source: u64, start: u64, frames: u64, src: u64, dst: u64) -> pcm::BlockMeta {
    let mut m = pcm::BlockMeta {
        identity: pcm::Identity {
            source: source.into(),
            stream: 0,
            source_generation: source,
            session: 1,
            spec_revision: 1,
            output_epoch: 1,
            device_generation: 1,
            settings_revision: 1,
            segment: source,
            handoff_ticket: source - 1,
        },
        layout: pcm::Conventional::Stereo.layout(),
        rate: dst as u32,
        frames: frames as usize,
        presentation: pcm::FrameSpan {
            start: 0,
            frames: 0,
        },
        output_span: pcm::FrameSpan { start, frames },
        source_frames_per_output_frame: pcm::Rational::new(src, dst).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    };
    let begin = source_floor(m, start).unwrap();
    m.presentation = pcm::FrameSpan {
        start: begin,
        frames: source_floor(m, start + frames).unwrap() - begin,
    };
    m
}

#[test]
fn zero_phase_matches_independent_integer_oracle_at_rate_and_ordinal_edges() {
    for src in [7350, 8000, 44100, 48000, 96000, 384000] {
        for dst in [7350, 8000, 44100, 48000, 96000, 384000] {
            let m = meta(1, 0, 1, src, dst);
            for j in [0, 1, 2, 159, 160, 1001, 1 << 32, (1 << 53) + 1, u64::MAX] {
                let expected = u64::try_from(u128::from(j) * u128::from(src) / u128::from(dst))
                    .map_err(|_| Error::Clock);
                assert_eq!(source_floor(m, j), expected, "{src}/{dst} at {j}");
            }
        }
    }
}

#[test]
fn noncanonical_zero_phase_avoids_irrelevant_intermediate_overflow() {
    let canonical = meta(1, 0, 1, 44100, 48000);
    for denominator in [1u128 << 127, u128::MAX] {
        let mut noncanonical = canonical;
        noncanonical.output_phase = pcm::Fraction::new(0, denominator).unwrap();
        let normalized = crate::playback::session::content_map::SourceMap::new(
            noncanonical.source_frames_per_output_frame,
            noncanonical.output_phase,
        )
        .unwrap();
        for j in [0u64, 1, 1001, (1 << 53) + 1, u64::MAX] {
            let expected = u64::try_from(u128::from(j) * 44100 / 48000).unwrap();
            assert_eq!(source_floor(noncanonical, j), Ok(expected));
            assert_eq!(source_floor(canonical, j), Ok(expected));
            assert_eq!(normalized.source_at(j), Ok(expected));
        }
    }
}

#[test]
fn fractional_seek_phase_keeps_exact_source_mapping() {
    for (src, dst) in [(44100, 48000), (48000, 44100), (7350, 384000)] {
        for (qn, qd) in [(1, 2), (2, 3), (1001, 1009)] {
            let mut m = meta(1, 0, 1, src, dst);
            m.output_phase = pcm::Fraction::new(qn, qd).unwrap();
            for j in [0u64, 1, 1001, 48000, (1 << 53) + 1] {
                // Independent unreduced rational oracle, small phase products.
                let scaled = (u128::from(j) * qd).saturating_sub(qn) * u128::from(src);
                let expected =
                    u64::try_from(scaled / (qd * u128::from(dst))).map_err(|_| Error::Clock);
                assert_eq!(source_floor(m, j), expected);
            }
        }
    }
}

#[test]
fn repeated_clock_ticks_keep_partial_consumption_and_clock_faults() {
    let mut t = Timeline::<()>::new(48000);
    t.observe(1000, 192000).unwrap();
    t.append(0, 100, Some((meta(1, 1001, 100, 44100, 48000), 0)))
        .unwrap();
    t.commit(100).unwrap();
    t.observe(1040, 192000).unwrap();
    let consumed = t.cursor();
    assert_eq!(consumed.output_frame, 1011);
    assert_eq!(consumed.source_frame, 928);
    assert_eq!(consumed.physical_frame, 10);
    for tick in [1040, 1041, 1042, 1043] {
        assert!(!t.observe(tick, 192000).unwrap());
        assert_eq!(t.cursor(), consumed);
        assert_eq!(t.intervals(), 1);
    }
    assert_eq!(t.observe(1042, 192000), Err(Error::Clock));
    assert_eq!(t.observe(1044, 48000), Err(Error::Clock));
    assert_eq!(t.observe(1044, 0), Err(Error::Clock));
    assert_eq!(t.cursor(), consumed);
}

#[test]
fn repeated_clock_preserves_eof_and_padding_without_fabricating_consumption() {
    let mut t = Timeline::<()>::new(48000);
    t.observe(0, 48000).unwrap();
    let m = meta(1, 1001, 10, 48000, 48000);
    t.append(0, 10, Some((m, 0))).unwrap();
    t.commit(10).unwrap();
    t.append(0, 5, None).unwrap();
    t.commit(5).unwrap();
    t.observe(10, 48000).unwrap();
    assert!(t.reached(m.identity, 1011));
    t.end(m.identity, 1011);
    let ended = t.cursor();
    assert!(ended.ended);
    for (tick, beyond) in [
        (10, false),
        (11, false),
        (15, false),
        (16, true),
        (16, true),
    ] {
        assert_eq!(t.observe(tick, 48000), Ok(beyond));
        assert_eq!(t.cursor(), ended);
    }
    let mut empty = Timeline::<()>::new(48000);
    empty.observe(100, 48000).unwrap();
    empty.end(m.identity, 1001);
    empty.observe(100, 48000).unwrap();
    assert_eq!(empty.cursor().source_frame, 1001);
    assert_eq!(empty.cursor().physical_frame, 0);
    assert!(empty.cursor().ended);
}

#[test]
fn newly_submitted_successor_waits_for_positive_clock_consumption() {
    let mut t = Timeline::<()>::new(48000);
    t.observe(0, 48000).unwrap();
    let a = meta(1, 1001, 10, 48000, 48000);
    t.append(0, 10, Some((a, 0))).unwrap();
    t.commit(10).unwrap();
    t.observe(10, 48000).unwrap();
    t.end(a.identity, 1011);
    let end_a = t.cursor();
    let b = meta(2, 0, 10, 48000, 48000);
    t.append(0, 10, Some((b, 0))).unwrap();
    t.commit(10).unwrap();
    t.observe(10, 48000).unwrap();
    assert_eq!(t.cursor(), end_a);
    t.observe(11, 48000).unwrap();
    assert_eq!(t.cursor().identity, Some(b.identity));
    assert_eq!(t.cursor().source_frame, 1);
    assert_eq!(t.cursor().physical_frame, 11);
    assert!(!t.cursor().ended);
}

#[test]
fn fresh_output_owner_reanchors_clock_and_nonzero_seek_ordinal() {
    for (rate, frequency, ticks) in [(44100, 10_000_000, 7000), (48000, 48000, 1)] {
        let mut t = Timeline::<()>::new(rate);
        assert_eq!(t.cursor(), Cursor::default());
        t.observe(ticks, frequency).unwrap();
        let m = meta(1, 1001, 100, u64::from(rate), u64::from(rate));
        t.append(0, 100, Some((m, 0))).unwrap();
        t.commit(100).unwrap();
        t.observe(ticks, frequency).unwrap();
        assert_eq!(t.cursor(), Cursor::default());
        t.observe(ticks + frequency, frequency).unwrap();
        assert_eq!(t.cursor().source_frame, 1101);
        assert_eq!(t.cursor().physical_frame, 100);
    }
}

#[test]
#[ignore = "Explicit synthetic Release timing only; no device or process CPU claim"]
fn clock_arithmetic_timing() {
    use std::{hint::black_box, time::Instant};
    let m = meta(1, 0, 1, 44100, 48000);
    for workload in ["zero-phase-map", "unchanged-consumption"] {
        let mut t = Timeline::<()>::new(48000);
        t.observe(0, 10_000_000).unwrap();
        t.append(0, 48000, Some((meta(1, 0, 48000, 44100, 48000), 0)))
            .unwrap();
        t.commit(48000).unwrap();
        t.observe(1_000_000, 10_000_000).unwrap();
        for _ in 0..10_000 {
            black_box(source_floor(black_box(m), black_box(1001)).unwrap());
            black_box(
                t.observe(black_box(1_000_001), black_box(10_000_000))
                    .unwrap(),
            );
        }
        for trial in 0..9 {
            let start = Instant::now();
            let mut digest = 0u64;
            for n in 0..500_000u64 {
                if workload == "zero-phase-map" {
                    digest = digest
                        .wrapping_add(black_box(source_floor(black_box(m), black_box(n)).unwrap()));
                } else {
                    black_box(
                        black_box(&mut t)
                            .observe(black_box(1_000_001), black_box(10_000_000))
                            .unwrap(),
                    );
                    digest = digest.wrapping_add(black_box(t.cursor().source_frame));
                }
            }
            println!(
                "CLOCK_TIMING {workload} {trial} {:.3} {digest}",
                start.elapsed().as_nanos() as f64 / 500_000.0
            );
        }
    }
}

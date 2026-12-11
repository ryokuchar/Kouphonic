//! Actual T assembly/map/resource kernels and real PCM packer. Synthetic
//! producer/native-result controls establish no physical device acceptance.
extern crate kouphonic_pcm_core as pcm;
#[path = "../../src/playback/session/assembly.rs"]
pub mod assembly;
#[path = "../../src/playback/session/content_map.rs"]
pub mod content_map;
#[path = "../../src/playback/session/transport_plan.rs"]
pub mod transport_plan;
use assembly::{Assembly, AssemblyError, SilenceKind, Stage};
use transport_plan::{Coverage, TransportPlan};

fn plan(buffer: usize) -> TransportPlan {
    TransportPlan::from_layout(
        48000,
        pcm::Conventional::Stereo.layout(),
        pcm::Encoding::Float32,
        buffer,
        480.min(buffer),
    )
    .unwrap()
}
fn identity(source: u64) -> pcm::Identity {
    pcm::Identity {
        source: u128::from(source),
        stream: 0,
        source_generation: source,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: source,
        handoff_ticket: source - 1,
    }
}
fn meta(source: u64, start: u64, frames: usize) -> pcm::BlockMeta {
    pcm::BlockMeta {
        identity: identity(source),
        layout: pcm::Conventional::Stereo.layout(),
        rate: 48000,
        frames,
        presentation: pcm::FrameSpan {
            start,
            frames: frames as u64,
        },
        output_span: pcm::FrameSpan {
            start,
            frames: frames as u64,
        },
        source_frames_per_output_frame: pcm::Rational::new(48000, 48000).unwrap(),
        output_phase: pcm::Fraction::ZERO,
        active_channels: 3,
    }
}
fn reserve(buffer: usize, frames: usize) -> Assembly<u64, u64> {
    Assembly::reserve(
        7,
        0,
        frames,
        plan(buffer),
        pcm::Conventional::Stereo.layout(),
        pcm::Encoding::Float32,
    )
    .unwrap()
}
fn value(frame: u64, channel: usize) -> f32 {
    ((frame % 997 + channel as u64 * 5 + 1) as f32) / 4096.0
}
fn append(
    a: &mut Assembly<u64, u64>,
    m: pcm::BlockMeta,
    offset: usize,
    frames: usize,
    stamp: u64,
    staging: &mut [u8],
) {
    let source: Vec<f32> = (0..frames)
        .flat_map(|f| {
            [
                value(m.output_span.start + offset as u64 + f as u64, 0),
                value(m.output_span.start + offset as u64 + f as u64, 1),
            ]
        })
        .collect();
    let key = a.key();
    let reservation = a
        .reserve_content(key, m, offset, frames, pcm::Representation::F32, stamp)
        .unwrap();
    pcm::pack_float(
        pcm::PcmView::new(pcm::Samples::Interleaved(&source), frames, m.layout).unwrap(),
        pcm::Encoding::Float32,
        pcm::Gain::new(1.0f32, false).unwrap(),
        3,
        &mut staging[reservation.bytes()],
    )
    .unwrap();
    reservation.commit();
}

#[test]
fn more_than_eight_real_packed_pieces_coalesce_without_early_acceptance() {
    let mut a = reserve(2880, 2880);
    let mut staging = vec![0xA5; 2880 * 8];
    let mut turns = 0;
    for piece in 0..12 {
        assert!(!matches!(a.stage(), Stage::Ready | Stage::Accepted));
        append(&mut a, meta(1, piece * 240, 240), 0, 240, 1, &mut staging);
        turns += 1;
    }
    assert_eq!(turns, 12);
    assert_eq!(a.stage(), Stage::Ready);
    assert_eq!(a.region_count(), 1);
    assert_eq!(a.regions().next().unwrap().metadata().unwrap().frames, 2880);
    let expected: Vec<u8> = (0..2880)
        .flat_map(|f| [value(f, 0).to_le_bytes(), value(f, 1).to_le_bytes()].concat())
        .collect();
    assert_eq!(staging, expected);
    let in_flight = a.begin_native_write(7).unwrap();
    assert_eq!(in_flight.regions().count(), 1);
    // The external original owner has successfully written exactly these bytes.
    in_flight.accept();
    assert_eq!(a.stage(), Stage::Accepted);
    a.abort_unsubmitted(); // A later clock error must not erase native success.
    assert_eq!(a.stage(), Stage::Accepted);
    assert!(matches!(a.begin_native_write(7), Err(AssemblyError::State)));
}

#[test]
fn partial_first_slot_and_source_representation_stamp_boundaries_remain_exact() {
    let mut a = reserve(480, 407);
    let mut staging = vec![0; 407 * 8];
    append(&mut a, meta(1, 0, 240), 73, 167, 1, &mut staging);
    append(&mut a, meta(1, 240, 240), 0, 240, 1, &mut staging);
    let m = a.regions().next().unwrap().metadata().unwrap();
    assert_eq!(a.region_count(), 1);
    assert_eq!(
        m.output_span,
        pcm::FrameSpan {
            start: 73,
            frames: 407
        }
    );
    assert_eq!(m.presentation, m.output_span);
    let mut b = reserve(480, 300);
    let mut staging = vec![0; 300 * 8];
    append(&mut b, meta(1, 0, 100), 0, 100, 1, &mut staging);
    append(&mut b, meta(2, 0, 100), 0, 100, 1, &mut staging);
    append(&mut b, meta(2, 100, 100), 0, 100, 2, &mut staging);
    assert_eq!(b.region_count(), 3); // Source boundary plus R's symbolic phase edge.
    assert_eq!(
        b.regions().map(|r| r.physical().start).collect::<Vec<_>>(),
        vec![0, 100, 200]
    );
}

#[test]
fn foreign_gap_third_source_and_region_exhaustion_fail_before_any_pack() {
    let mut a = reserve(480, 480);
    assert!(matches!(
        a.reserve_content(8, meta(1, 0, 1), 0, 1, pcm::Representation::F32, 0),
        Err(AssemblyError::ForeignTransaction)
    ));
    let mut staging = vec![0xA5; 480 * 8];
    append(&mut a, meta(1, 0, 100), 0, 100, 1, &mut staging);
    let before = staging.clone();
    let mut changed_map = meta(1, 100, 1);
    changed_map.output_phase = pcm::Fraction::new(1, 2).unwrap();
    assert!(matches!(
        a.reserve_content(7, changed_map, 0, 1, pcm::Representation::F32, 1),
        Err(AssemblyError::MapBasisChanged)
    ));
    assert!(matches!(
        a.reserve_content(7, meta(1, 101, 1), 0, 1, pcm::Representation::F32, 1),
        Err(AssemblyError::NoncontiguousSource)
    ));
    assert_eq!(a.filled(), 100);
    assert_eq!(staging, before);
    append(&mut a, meta(2, 0, 100), 0, 100, 1, &mut staging);
    assert!(matches!(
        a.reserve_content(7, meta(3, 0, 1), 0, 1, pcm::Representation::F32, 1),
        Err(AssemblyError::RetainedSegmentWindow)
    ));
    assert!(matches!(
        a.reserve_content(7, meta(1, 100, 1), 0, 1, pcm::Representation::F32, 1),
        Err(AssemblyError::SourceOrder)
    ));
    assert_eq!(a.filled(), 200);
    let mut b = reserve(480, 480);
    for f in 0..9 {
        append(&mut b, meta(1, f, 1), 0, 1, f, &mut staging);
    }
    let before = staging.clone();
    assert!(matches!(
        b.reserve_content(7, meta(1, 9, 1), 0, 1, pcm::Representation::F32, 9),
        Err(AssemblyError::RegionCapacity)
    ));
    assert_eq!(b.filled(), 9);
    assert_eq!(b.region_count(), 9);
    assert_eq!(staging, before);
}

#[test]
fn failed_last_actual_pack_and_failed_write_retain_unaccepted_transaction() {
    let mut a = reserve(2880, 2880);
    let mut staging = vec![0xA5; 2880 * 8];
    for piece in 0..11 {
        append(&mut a, meta(1, piece * 240, 240), 0, 240, 1, &mut staging);
    }
    let source = vec![f32::NAN; 480];
    let reservation = a
        .reserve_content(7, meta(1, 2640, 240), 0, 240, pcm::Representation::F32, 1)
        .unwrap();
    assert_eq!(
        pcm::pack_float(
            pcm::PcmView::new(
                pcm::Samples::Interleaved(&source),
                240,
                pcm::Conventional::Stereo.layout()
            )
            .unwrap(),
            pcm::Encoding::Float32,
            pcm::Gain::new(1.0f32, false).unwrap(),
            3,
            &mut staging[reservation.bytes()]
        ),
        Err(pcm::Error::NonFinite)
    );
    drop(reservation);
    assert_eq!(a.stage(), Stage::AbortedRetained);
    assert_eq!(a.filled(), 2640);
    assert!(matches!(a.begin_native_write(7), Err(AssemblyError::State)));
    let mut b = reserve(480, 100);
    append(&mut b, meta(1, 0, 100), 0, 100, 1, &mut staging);
    drop(b.begin_native_write(7).unwrap()); // Actual native result was unsuccessful/uncertain.
    assert_eq!(b.stage(), Stage::AbortedRetained);
    assert!(matches!(b.begin_native_write(7), Err(AssemblyError::State)));
}

#[test]
fn cancellation_and_proven_terminal_silence_never_become_content() {
    let mut a = reserve(2880, 2880);
    let mut staging = vec![0xA5; 2880 * 8];
    append(&mut a, meta(1, 0, 100), 0, 100, 1, &mut staging);
    let reservation = a
        .reserve_terminal_silence(7, SilenceKind::VerifiedTerminal)
        .unwrap();
    staging[reservation.bytes()].fill(0);
    reservation.commit();
    assert_eq!(a.stage(), Stage::Ready);
    assert_eq!(a.content_frames(), 100);
    assert_eq!(a.region_count(), 2);
    assert!(a.regions().nth(1).unwrap().metadata().is_none());
    assert!(staging[800..].iter().all(|b| *b == 0));
    let mut b = reserve(2880, 2880);
    append(&mut b, meta(1, 0, 100), 0, 100, 1, &mut staging);
    b.abort_unsubmitted();
    assert_eq!(b.stage(), Stage::AbortedRetained);
    assert!(matches!(b.begin_native_write(7), Err(AssemblyError::State)));
}

#[test]
fn repeated_full_buffer_assembly_preserves_actual_start_and_steady_coverage() {
    let p = plan(2880);
    let mut coverage = Coverage::default();
    let mut next = 0;
    let mut accepted = 0;
    for transaction in 0..32 {
        if transaction >= 2 {
            coverage.consume(p.geometry().buffer_frames()).unwrap();
        }
        let mut a = Assembly::reserve(
            transaction,
            transaction * 2880,
            2880,
            p,
            pcm::Conventional::Stereo.layout(),
            pcm::Encoding::Float32,
        )
        .unwrap();
        let mut staging = vec![0; 2880 * 8];
        for _ in 0..12 {
            if coverage.produced() == 0 {
                coverage.produce(p, 240).unwrap();
            }
            coverage.publish(p, 240).unwrap();
            append(&mut a, meta(1, next, 240), 0, 240, 1, &mut staging);
            coverage.assemble(p, 240).unwrap();
            next += 240;
        }
        if transaction == 0 {
            a.begin_native_write(transaction).unwrap().accept();
            coverage.accept(p, 2880).unwrap();
            accepted += 2880;
        } else if transaction == 1 {
            coverage.produce(p, 240).unwrap();
            assert!(coverage.continuing_start_ready(p));
            assert_eq!(coverage.total(), Some(p.continuing_start_frames()));
            // The second transaction is retained unsubmitted while the device
            // contains exactly one prefill; never require 12 ready ring entries.
            coverage.consume(2880).unwrap();
            a.begin_native_write(transaction).unwrap().accept();
            coverage.accept(p, 2880).unwrap();
            accepted += 2880;
        } else {
            coverage.produce(p, 240).unwrap(); // Actual next unpublished guard for the next transaction.
            a.begin_native_write(transaction).unwrap().accept();
            coverage.accept(p, 2880).unwrap();
            accepted += 2880;
        }
        assert_eq!(a.region_count(), 1);
        assert_eq!(coverage.accepted(), 2880);
    }
    assert_eq!(accepted, 32 * 2880);
    assert_eq!(next, 32 * 2880);
}

//! Wire-byte parity and successful packing API spans; no endpoint or CPU claim.
use super::*;
use crate::playback::{conversion::SampleEncoding, pcm::assert_no_heap};
use std::cell::Cell;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Work {
    calls: usize,
    kernel_input_frames: usize,
    explicit_zero_bytes: usize,
}
thread_local! {
    static WORK: Cell<Work> = const { Cell::new(Work {
        calls: 0, kernel_input_frames: 0, explicit_zero_bytes: 0,
    }) };
}
// Counts the actual successful slice span passed to render_prepared, not its
// internal scalar/SIMD instructions. In particular, gain zero already fills.
pub(crate) fn record(kernel_input_frames: usize, explicit_zero_bytes: usize) {
    WORK.with(|value| {
        let mut work = value.get();
        work.calls += 1;
        work.kernel_input_frames += kernel_input_frames;
        work.explicit_zero_bytes += explicit_zero_bytes;
        value.set(work);
    });
}
fn reset() {
    WORK.with(|value| value.set(Work::default()));
}
fn formats(channels: u16) -> [AudioFormat; 8] {
    let base = AudioFormat::float32(48_000, channels, 0);
    let integer = |container_bits, valid_bits| AudioFormat {
        encoding: SampleEncoding::SignedInteger,
        container_bits,
        valid_bits,
        ..base
    };
    [
        base,
        integer(16, 8),
        integer(16, 16),
        integer(24, 16),
        integer(24, 24),
        integer(32, 16),
        integer(32, 24),
        integer(32, 32),
    ]
}
fn sample(index: usize) -> f32 {
    [
        -0.0,
        0.0,
        -1.5,
        1.5,
        -0.25,
        0.25,
        -f32::MIN_POSITIVE,
        f32::MIN_POSITIVE,
        f32::NAN,
        f32::INFINITY,
    ][index % 10]
}
fn prepared_case(
    channels: u16,
    frames: usize,
    content: usize,
) -> (Vec<u8>, device_transport::RenderReport) {
    let align = usize::from(channels) * 4;
    let (mut tx, mut rx) =
        device_transport::transport_with_config(device_transport::DeviceTransportConfig {
            sample_rate: 48_000,
            block_align: align,
            blocks: 4,
            block_frames: 128,
        })
        .unwrap();
    let mut source_frame = 0;
    while source_frame < content {
        let count = (content - source_frame).min(128);
        tx.try_write::<()>(7, 11, |bytes| {
            for (index, wire) in bytes[..count * align]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                wire.copy_from_slice(
                    &sample(source_frame * usize::from(channels) + index).to_le_bytes(),
                );
            }
            Ok((count, count * align))
        })
        .unwrap();
        source_frame += count;
    }
    let mut prepared = vec![0xa5; frames * align];
    let report = assert_no_heap(|| rx.copy_into(&mut prepared, frames, align, 7, 11));
    assert!(!report.invalid_output && !report.transport_invariant);
    assert_eq!(
        (report.content_frames, report.silent_frames),
        (content, frames - content)
    );
    assert!(prepared[content * align..].iter().all(|byte| *byte == 0));
    assert_eq!(rx.outstanding_frames(), 0);
    (prepared, report)
}

#[test]
fn transport_padding_wire_matches_legacy_across_formats_frames_and_gains() {
    for channels in [1, 2, 8] {
        for format in formats(channels) {
            for frames in [7, 257] {
                for content in [0, 1, frames / 2, frames] {
                    let (prepared, report) = prepared_case(channels, frames, content);
                    let original = prepared.clone();
                    let used = frames * format.frame_bytes().unwrap();
                    for gain in [1.0, 0.5, 0.0, -0.0, f32::from_bits(1)] {
                        let mut reference = vec![0xa5; used + 13];
                        render_prepared(&prepared, format, gain, &mut reference).unwrap();
                        let mut candidate = vec![0xa5; used + 13];
                        reset();
                        assert_no_heap(|| {
                            render_content_prefix(
                                &prepared,
                                format,
                                gain,
                                &mut candidate,
                                report.content_frames,
                            )
                        })
                        .unwrap();
                        assert_eq!(
                            candidate, reference,
                            "{format:?} {frames}/{content} {gain:?}"
                        );
                        assert_eq!(prepared, original);
                        assert!(candidate[used..].iter().all(|byte| *byte == 0xa5));
                        assert!(
                            candidate[content * format.frame_bytes().unwrap()..used]
                                .iter()
                                .all(|byte| *byte == 0)
                        );
                        assert_eq!(
                            WORK.with(Cell::get),
                            Work {
                                calls: 1,
                                kernel_input_frames: content,
                                explicit_zero_bytes: (frames - content)
                                    * format.frame_bytes().unwrap(),
                            }
                        );
                        if channels == 2
                            && format.encoding == SampleEncoding::Float
                            && frames == 257
                            && gain == 1.0
                        {
                            println!(
                                "render suffix spans: requested={frames}, content={content}, observed={:?}",
                                WORK.with(Cell::get)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn real_float_negative_zero_and_underflow_stay_distinct_from_positive_padding() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let (prepared, report) = prepared_case(2, 8, 4);
    for wire in prepared[4 * 8..].as_chunks::<4>().0 {
        assert_eq!(f32::from_le_bytes(*wire).to_bits(), 0); // Positive padding zero.
    }
    for gain in [1.0, 0.5, f32::from_bits(1), 0.0, -0.0] {
        let mut output = [0xa5; 64];
        render_content_prefix(&prepared, format, gain, &mut output, report.content_frames).unwrap();
        let first = u32::from_le_bytes(output[..4].try_into().unwrap());
        assert_eq!(first, if gain == 0.0 { 0 } else { 0x8000_0000 });
        if gain == f32::from_bits(1) {
            // A real negative nonzero sample can also underflow to negative zero.
            assert_eq!(
                u32::from_le_bytes(output[24..28].try_into().unwrap()),
                0x8000_0000
            );
        }
        assert!(output[32..].iter().all(|byte| *byte == 0));
    }
    let mut legacy = [0; 4];
    render_prepared(
        &(-0.0_f32).to_le_bytes(),
        AudioFormat::float32(48_000, 1, 4),
        1.0,
        &mut legacy,
    )
    .unwrap();
    assert_eq!(legacy, [0, 0, 0, 0x80]);
    assert_ne!(legacy, [0; 4]); // Amplitude-zero detection is not a safe replacement.
}

#[test]
fn stale_generation_and_invalid_copy_shape_keep_complete_prepared_clearing() {
    let (mut tx, mut rx) = device_transport::transport(48_000, 8).unwrap();
    tx.try_write::<()>(7, 11, |bytes| {
        bytes[..8].fill(0xff);
        Ok((1, 8))
    })
    .unwrap();
    let mut invalid = [0xa5; 31];
    let report = assert_no_heap(|| rx.copy_into(&mut invalid, 4, 8, 7, 11));
    assert!(report.invalid_output);
    assert_eq!(invalid, [0; 31]);
    assert_eq!(rx.outstanding_frames(), 1); // Invalid shape consumes no content.
    let mut prepared = [0xa5; 32];
    let report = assert_no_heap(|| rx.copy_into(&mut prepared, 4, 8, 8, 12));
    assert_eq!(report.discarded_frames, 1);
    assert_eq!((report.content_frames, report.silent_frames), (0, 4));
    assert!(!report.invalid_output && !report.transport_invariant);
    assert_eq!(prepared, [0; 32]);
    let mut native = [0xa5; 32];
    reset();
    assert_no_heap(|| {
        render_content_prefix(
            &prepared,
            AudioFormat::float32(48_000, 2, 3),
            1.0,
            &mut native,
            0,
        )
    })
    .unwrap();
    assert_eq!(native, [0; 32]);
    assert_eq!(WORK.with(Cell::get).kernel_input_frames, 0);
    assert_eq!(rx.outstanding_frames(), 0);
}

#[test]
fn invalid_full_bounds_and_gain_refuse_without_partial_native_writes() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let prepared = [0; 32];
    for content in [0, 2, 4] {
        for gain in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            let mut native = [0xa5; 32];
            reset();
            assert_eq!(
                render_content_prefix(&prepared, format, gain, &mut native, content),
                Err(DeviceFailure::Conversion)
            );
            assert_eq!(native, [0xa5; 32]);
            assert_eq!(WORK.with(Cell::get), Work::default());
        }
    }
    for (input, output_size, content) in [
        (&prepared[..31], 32, 0),
        (&prepared[..], 31, 0),
        (&prepared[..], 32, 5),
    ] {
        let mut native = vec![0xa5; output_size];
        assert_eq!(
            render_content_prefix(input, format, 1.0, &mut native, content),
            Err(DeviceFailure::Conversion)
        );
        assert!(native.iter().all(|byte| *byte == 0xa5));
    }
    let oversized = vec![0; super::super::super::conversion::MAX_CONVERSION_BYTES + 8];
    let mut sentinel = [0xa5; 32];
    assert_eq!(
        render_content_prefix(&oversized, format, 1.0, &mut sentinel, 0),
        Err(DeviceFailure::Conversion)
    );
    assert_eq!(sentinel, [0xa5; 32]);
    for invalid in [
        AudioFormat {
            channels: 0,
            ..format
        },
        AudioFormat {
            sample_rate: 0,
            ..format
        },
        AudioFormat {
            container_bits: 64,
            valid_bits: 64,
            ..format
        },
    ] {
        assert_eq!(
            render_content_prefix(&prepared, invalid, 1.0, &mut sentinel, 0),
            Err(DeviceFailure::Conversion)
        );
        assert_eq!(sentinel, [0xa5; 32]);
    }
}

#[test]
fn partial_consumption_keeps_content_silence_and_ledger_positions() {
    let (mut tx, mut rx) = device_transport::transport(48_000, 8).unwrap();
    tx.try_write::<()>(7, 11, |bytes| {
        for sample in bytes[..40].as_chunks_mut::<4>().0 {
            sample.copy_from_slice(&(-0.0_f32).to_le_bytes());
        }
        Ok((5, 40))
    })
    .unwrap();
    let format = AudioFormat::float32(48_000, 2, 3);
    let mut ledger = ClockLedger::new();
    for content in [4, 1] {
        let mut prepared = [0xa5; 32];
        let report = rx.copy_into(&mut prepared, 4, 8, 7, 11);
        assert_eq!(
            (report.content_frames, report.silent_frames),
            (content, 4 - content)
        );
        let mut reference = [0xa5; 32];
        render_prepared(&prepared, format, 1.0, &mut reference).unwrap();
        let mut native = [0xa5; 32];
        reset();
        assert_no_heap(|| render_content_prefix(&prepared, format, 1.0, &mut native, content))
            .unwrap();
        assert_eq!(native, reference);
        assert_eq!(WORK.with(Cell::get).kernel_input_frames, content);
        ledger.append(content, 4).unwrap();
    }
    assert_eq!(ledger.submitted_frames(), 8);
    assert_eq!(ledger.content_frames(), 5);
    assert_eq!(ledger.consumed(3).unwrap(), 3);
    assert_eq!(ledger.consumed(8).unwrap(), 5);
    assert!(ledger.is_drained());
    assert_eq!(rx.outstanding_frames(), 0);
}

#[test]
fn actual_shared_and_exclusive_final_period_wire_and_counters_match_legacy() {
    for mode in [OutputMode::Shared, OutputMode::Exclusive] {
        for target in gain_target_formats() {
            for gain in [1.0, 0.5, 0.0] {
                let sandbox = Sandbox::new("render-suffix-period");
                let (path, source) = finite_float_fixture(&sandbox);
                let simulation = Arc::new(Simulation::default());
                simulation.buffer_frames.store(32, Ordering::Release);
                *simulation.target.lock().unwrap() = Some(target);
                let mut selected = request(mode, EndpointPolicy::Default);
                if mode == OutputMode::Exclusive {
                    selected.exclusive_format = Some(NativeFormat::from_audio(target).unwrap());
                }
                let mut playback = player(&simulation, selected);
                playback.set_gain(gain).unwrap();
                playback.play(&path, source).unwrap();
                first_write(&playback, &simulation, 0);
                until(&playback, |state| state.worker_completed);
                let submitted = if mode == OutputMode::Shared { 17 } else { 32 };
                let mut prepared = vec![0; submitted * 8];
                for (index, sample) in prepared[..17 * 8]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    sample.copy_from_slice(&[-2.0_f32, 2.0, -1.5, 1.5][index % 4].to_le_bytes());
                }
                let mut reference = vec![0xa5; submitted * target.frame_bytes().unwrap()];
                render_prepared(&prepared, target, gain, &mut reference).unwrap();
                assert_eq!(
                    simulation.records.lock().unwrap()[0].raw_writes[0],
                    reference
                );
                let deadline = Instant::now() + Duration::from_secs(5);
                let ended = loop {
                    let state = playback.snapshot();
                    if state.state == DeviceState::Ended && state.output_stop_acknowledged {
                        break state;
                    }
                    assert!(Instant::now() < deadline, "{state:?}");
                    simulation.consume(32);
                    thread::yield_now();
                };
                assert_eq!(ended.position_frames, 17);
                assert_eq!(ended.submitted_content_frames, 17);
                assert_eq!(ended.padding_frames, (submitted - 17) as u64);
                assert_eq!(ended.silent_frames, (submitted - 17) as u64);
                assert_eq!(ended.starvation_frames, 0);
                assert_eq!(simulation.records.lock().unwrap()[0].raw_writes.len(), 1);
                playback.join().unwrap();
                assert!(simulation.records.lock().unwrap()[0].released);
            }
        }
    }
}

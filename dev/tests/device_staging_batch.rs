//! Bounded staging setup and adaptive-worker publication regressions; no endpoint.
use super::*;
use crate::playback::{conversion::SampleEncoding, pcm::assert_no_heap};

fn info(format: AudioFormat, buffer_frames: u32) -> OutputInfo {
    OutputInfo {
        requested_mode: OutputMode::Shared,
        actual_mode: OutputMode::Shared,
        endpoint_id: "staging-test".into(),
        endpoint_policy: EndpointPolicy::Default,
        format,
        buffer_frames,
        default_period_hns: 100_000,
        minimum_period_hns: 30_000,
        stream_period_hns: 0,
        alignment_retry: false,
    }
}

fn integer_format(channels: u16, bits: u16, valid: u16) -> AudioFormat {
    AudioFormat {
        encoding: SampleEncoding::SignedInteger,
        container_bits: bits,
        valid_bits: valid,
        ..AudioFormat::float32(48_000, channels, 0)
    }
}

#[test]
fn staging_exact_byte_limits_accept_large_periods_and_reject_one_more_frame() {
    for format in [
        integer_format(1, 16, 16),
        integer_format(2, 16, 16),
        integer_format(8, 16, 16),
        integer_format(2, 24, 24),
        integer_format(2, 32, 24),
        AudioFormat::float32(48_000, 2, 3),
        AudioFormat::float32(48_000, 8, 0),
    ] {
        let align = format.frame_bytes().unwrap();
        let frames = (OUTPUT_BYTES / align) as u32;
        let mut staging = RenderStaging::default();
        staging.configure(&info(format, frames)).unwrap();
        assert_eq!(staging.native.len(), frames as usize * align);
        assert_eq!(
            staging.prepared.len(),
            frames as usize * usize::from(format.channels) * 4
        );
        assert!(staging.prepared.len() <= PREPARED_RENDER_BYTES);
        if format.container_bits == 16 {
            assert_eq!(staging.prepared.len(), PREPARED_RENDER_BYTES);
        }
        if OUTPUT_BYTES.is_multiple_of(align) {
            assert_eq!(staging.native.len(), OUTPUT_BYTES);
        }
        staging.native.fill(0x3d);
        staging.prepared.fill(0x5e);
        let invalid = info(format, frames + 1);
        assert_eq!(
            assert_no_heap(|| staging.configure(&invalid)),
            Err(DeviceFailure::Transport)
        );
        assert!(staging.native.iter().all(|byte| *byte == 0x3d));
        assert!(staging.prepared.iter().all(|byte| *byte == 0x5e));
    }
}

#[test]
fn staging_setup_reuses_equal_sizes_shrinks_and_preserves_storage_on_invalid_format() {
    let mut staging = RenderStaging::default();
    let ordinary = info(AudioFormat::float32(48_000, 2, 3), 2400);
    staging.configure(&ordinary).unwrap();
    assert_eq!(
        (staging.native.len(), staging.prepared.len()),
        (19_200, 19_200)
    );
    let native = staging.native.as_ptr();
    let prepared = staging.prepared.as_ptr();
    assert_no_heap(|| staging.configure(&ordinary)).unwrap();
    assert_eq!(staging.native.as_ptr(), native);
    assert_eq!(staging.prepared.as_ptr(), prepared);

    staging
        .configure(&info(integer_format(1, 16, 16), 128))
        .unwrap();
    assert_eq!((staging.native.len(), staging.prepared.len()), (256, 512));
    staging.native.fill(0x3d);
    staging.prepared.fill(0x5e);
    let mut invalid = ordinary.clone();
    invalid.format.channels = 0;
    assert_eq!(staging.configure(&invalid), Err(DeviceFailure::Conversion));
    assert_eq!(
        staging.configure(&info(ordinary.format, 0)),
        Err(DeviceFailure::Transport)
    );
    assert_eq!(staging.native.as_ref(), &[0x3d; 256]);
    assert_eq!(staging.prepared.as_ref(), &[0x5e; 512]);
}

#[test]
fn exact_staging_partial_content_and_silence_initialize_every_submitted_byte_without_heap() {
    for format in [
        integer_format(2, 16, 16),
        integer_format(2, 24, 24),
        integer_format(2, 32, 24),
        AudioFormat::float32(48_000, 2, 3),
    ] {
        let mut staging = RenderStaging::default();
        staging.configure(&info(format, 4)).unwrap();
        let (mut tx, mut rx) = device_transport::transport(48_000, 8).unwrap();
        tx.try_write::<()>(1, 1, |bytes| {
            for sample in bytes[..16].as_chunks_mut::<4>().0 {
                sample.copy_from_slice(&0.25_f32.to_le_bytes());
            }
            Ok((2, 16))
        })
        .unwrap();
        for content in [2, 0] {
            staging.native.fill(0xa5);
            staging.prepared.fill(0xa5);
            let report = assert_no_heap(|| {
                let report = rx.copy_into(&mut staging.prepared, 4, 8, 1, 1);
                render_prepared(&staging.prepared, format, 1.0, &mut staging.native).unwrap();
                report
            });
            assert_eq!(
                (report.content_frames, report.silent_frames),
                (content, 4 - content)
            );
            assert!(!report.invalid_output && !report.transport_invariant);
            let samples = unpack_native(&staging.native, format);
            assert!(samples[..content * 2].iter().all(|sample| *sample == 0.25));
            assert!(samples[content * 2..].iter().all(|sample| *sample == 0.0));
            assert!(
                staging.native[content * format.frame_bytes().unwrap()..]
                    .iter()
                    .all(|byte| *byte == 0)
            );
        }
    }
}

#[test]
fn reopened_formats_keep_complete_buffers_and_gain_silence() {
    let sandbox = Sandbox::new("staging-reopen");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    for (index, (target, frames)) in [
        (AudioFormat::float32(48_000, 2, 3), 2400),
        (integer_format(1, 16, 16), 800),
        (integer_format(2, 24, 24), 1001),
        (integer_format(2, 32, 24), 128),
        (AudioFormat::float32(48_000, 8, 0), 256),
        (AudioFormat::float32(48_000, 2, 3), 128),
    ]
    .into_iter()
    .enumerate()
    {
        *simulation.target.lock().unwrap() = Some(target);
        simulation.buffer_frames.store(frames, Ordering::Release);
        playback
            .set_gain(if index % 2 == 0 { 1.0 } else { 0.0 })
            .unwrap();
        playback.play(&path, format).unwrap();
        first_write(&playback, &simulation, index);
        playback.stop().unwrap();
        until(&playback, |s| {
            s.output_stop_acknowledged && s.worker_completed
        });
        assert!(playback.snapshot().failure.is_none());
        let records = simulation.records.lock().unwrap();
        let record = &records[index];
        assert!(record.released);
        assert_eq!(
            record.raw_writes[0].len(),
            frames as usize * target.frame_bytes().unwrap()
        );
        if index % 2 != 0 {
            assert!(record.raw_writes.iter().flatten().all(|byte| *byte == 0));
        }
    }
    playback.join().unwrap();
}

#[test]
fn adaptive_batch_cancellation_before_commit_preserves_stop_and_close_fences() {
    assert!(conversion_limits(44_100, 48_000).unwrap().max_input_frames > 128);
    for close in [false, true] {
        let sandbox = Sandbox::new("adaptive-cancel");
        let (path, format) = fixture(&sandbox, 20_000, 0);
        let simulation = Arc::new(Simulation::default());
        *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48_000, 2, 3));
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        let gate = playback.shared.publication_gate.clone();
        let hold = gate.arm();
        playback.play(&path, format).unwrap();
        until(&playback, |_| gate.reached.load(Ordering::Acquire));
        if close {
            playback.request_close();
        } else {
            playback.stop().unwrap();
        }
        until(&playback, |s| s.output_stop_acknowledged);
        assert!(!playback.snapshot().worker_completed);
        drop(hold);
        until(&playback, |s| s.worker_completed);
        assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
        assert_eq!(playback.snapshot().submitted_content_frames, 0);
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|record| record.raw_writes.is_empty())
        );
        playback.join().unwrap();
    }
}

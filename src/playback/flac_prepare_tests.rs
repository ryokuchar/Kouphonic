//! Independent accounting, cooperative prefix and stale-completion gates.
use super::*;
use crate::playback::test_hooks::Gate;
use std::{path::PathBuf, thread};

const TOTAL: u64 = 160 * 65535;
fn token() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn path() -> PathBuf {
    crate::test_support::fixture_path(
        "dev/artifacts/production-flac-checkpoints-20261012/fixtures/checkpoint-unknown.flac",
    )
}
fn owner() -> Decoder {
    Decoder::open(&path(), token()).unwrap()
}
fn oracle(frame: u64) -> f32 {
    (((frame * 104729 + (frame / 65521) * 15485863) % 65536) as i32 - 32768) as f32 / 32768.0
}
fn accounting(work: DecoderWork) {
    let total = work.io.total();
    assert_eq!(work.file_bytes_read, total.completed_bytes);
    assert_eq!(work.read_calls, total.completed_calls);
    assert_eq!(
        total.issued_calls,
        total.completed_calls + total.failed_calls + total.canceled_calls
    );
    assert!(total.completed_bytes <= total.issued_bytes);
}
fn exact(owner: &mut Decoder, target: u64) {
    let mut output = [f32::NAN; 137];
    let count = owner.read(&mut output).unwrap();
    assert_eq!(count as u64, (TOTAL - target).min(137));
    for (index, value) in output[..count].iter().enumerate() {
        assert_eq!(value.to_bits(), oracle(target + index as u64).to_bits());
    }
    assert_eq!(owner.position(), target + count as u64);
}
fn prepare(owner: &mut Decoder, target: u64) -> SeekPreparation {
    let mut steps = 0;
    loop {
        let before = owner.work();
        let progress = owner.prepare_seek_step(target).unwrap();
        let work = owner.work().since(before);
        accounting(work);
        assert!(work.io.total().issued_bytes <= 5 * 1024 * 1024 + IO_BYTES as u64);
        assert!(work.io.total().issued_calls <= 168);
        assert_eq!(work.frames_decoded, 0);
        assert_eq!(work.validation_attempts, 0);
        assert_eq!(progress.target_frame, target);
        assert!(progress.scanned_audio_bytes <= progress.audio_bytes);
        assert!(progress.verified_prefix_bytes <= progress.audio_bytes);
        assert!(progress.newly_verified_bytes <= progress.verified_prefix_bytes);
        steps += 1;
        assert!(steps <= 256);
        if progress.ready {
            return progress;
        }
    }
}

#[test]
fn prefix_preparation_and_sparse_backward_retraversal_have_disjoint_work() {
    let mut owner = owner();
    let before = owner.work();
    let position = owner.position();
    let format = owner.format();
    let progress = prepare(&mut owner, TOTAL - 137);
    assert_eq!(owner.position(), position);
    assert_eq!(owner.format(), format);
    assert!(!owner.total_frames_known());
    assert_eq!(progress.verified_prefix_bytes, progress.audio_bytes);
    assert!(progress.newly_verified_bytes > MAX_SEEK_SEARCH_BYTES);
    let prefix = owner.work().since(before);
    assert!(prefix.io.preparation.completed_bytes > MAX_SEEK_SEARCH_BYTES);
    assert!(prefix.io.retraversal.completed_bytes > 0);
    assert_eq!(prefix.io.local_seek.issued_calls, 0);
    assert!(
        prefix.io.preparation.issued_bytes + prefix.io.retraversal.issued_bytes
            <= progress.audio_bytes
    );
    owner.seek_frame(TOTAL - 137).unwrap();
    exact(&mut owner, TOTAL - 137);
    assert_eq!(owner.read(&mut [0.0; 137]).unwrap(), 0);
    assert!(!owner.total_frames_known());

    // Deliberately retain only two proven roots to reproduce the sparse-gap
    // condition without creating a multi-GiB fixture. This tests actual >16MiB
    // rereads of already-proven bytes; it is not a >4GiB-file observation.
    owner
        .flac_checkpoints
        .as_mut()
        .unwrap()
        .retain_origin_and_frontier_for_test();
    let target = TOTAL - 2 * 65535 + 19;
    let before = owner.work();
    let progress = prepare(&mut owner, target);
    let revisit = owner.work().since(before);
    assert_eq!(progress.newly_verified_bytes, 0);
    assert_eq!(revisit.io.preparation.issued_bytes, 0);
    assert!(revisit.io.retraversal.completed_bytes > MAX_SEEK_SEARCH_BYTES);
    assert!(revisit.io.retraversal.issued_bytes <= progress.audio_bytes);
    owner.seek_frame(target).unwrap();
    exact(&mut owner, target);
    let all = owner.work().since(before);
    accounting(all);
    assert!(all.io.local_seek.issued_bytes < 1024 * 1024);
    assert!(!owner.total_frames_known());
    println!(
        "FLAC_PREFIX_ACCOUNTING {}",
        serde_json::json!({
            "audio_bytes":progress.audio_bytes,"first_prepare":format!("{:?}",prefix.io),
            "sparse_retraversal":format!("{:?}",all.io),"newly_verified_retraversal_bytes":progress.newly_verified_bytes,
            "checkpoint_and_preparation_type_bytes":std::mem::size_of::<flac_search::Checkpoints>() + std::mem::size_of::<flac_search::Preparation>()
        })
    );
}

#[test]
fn preparation_retarget_cannot_reuse_an_old_selected_frame() {
    let mut owner = owner();
    assert!(!owner.prepare_seek_step(TOTAL - 137).unwrap().ready);
    let progress = owner.prepare_seek_step(1).unwrap();
    assert!(progress.ready);
    assert_eq!(progress.target_frame, 1);
    assert_eq!(progress.newly_verified_bytes, 0);
    owner.seek_frame(1).unwrap();
    exact(&mut owner, 1);
    owner.seek_frame(TOTAL - 137).unwrap();
    exact(&mut owner, TOTAL - 137);
    assert!(!owner.total_frames_known());
}

#[test]
fn pending_preparation_cannot_expose_previous_pcm() {
    let mut owner = owner();
    assert!(!owner.prepare_seek_step(TOTAL - 137).unwrap().ready);
    let mut output = [f32::from_bits(0x7fc00001); 137];
    let bits = output.map(f32::to_bits);
    assert!(matches!(
        owner.read(&mut output),
        Err(DecoderError::Invalid("seek preparation in progress"))
    ));
    assert_eq!(output.map(f32::to_bits), bits);
    assert!(owner.seek_frame(0).is_err());
}

fn wait_gate(
    gate: &Gate,
    worker: &thread::JoinHandle<(Result<(), DecoderError>, u64, DecoderWork, bool)>,
) {
    let start = Instant::now();
    while !gate.reached.load(Ordering::Acquire) && !worker.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    assert!(gate.reached.load(Ordering::Acquire));
}
#[test]
fn cancellation_after_frontier_advancement_and_before_result_exposes_no_success_or_pcm() {
    for phase in [0, 1, 2] {
        let cancel = token();
        let mut owner = Decoder::open(&path(), cancel.clone()).unwrap();
        let initial_verified = owner.native.source.verified_end;
        assert!(!owner.prepare_seek_step(TOTAL - 137).unwrap().ready);
        let gate = Arc::new(Gate::default());
        let hold = gate.arm();
        match phase {
            0 => {
                owner.native.source.preparation_read_gate = Some((
                    owner.work().io.total().issued_bytes + IO_BYTES as u64,
                    gate.clone(),
                ))
            }
            1 => owner.native.source.preparation_result_gate = Some(gate.clone()),
            _ => owner.native.source.seek_result_gate = Some(gate.clone()),
        }
        let worker = thread::spawn(move || {
            let result = if phase == 1 {
                owner.prepare_seek_step(TOTAL - 137).map(|_| ())
            } else {
                owner.seek_frame(TOTAL - 137)
            };
            let mut output = [f32::from_bits(0x7fc00001); 137];
            let bits = output.map(f32::to_bits);
            assert!(owner.read(&mut output).is_err());
            assert_eq!(output.map(f32::to_bits), bits);
            (
                result,
                owner.native.source.verified_end,
                owner.work(),
                owner.failed,
            )
        });
        wait_gate(&gate, &worker);
        cancel.store(true, Ordering::Release);
        drop(hold);
        let (result, verified, work, failed) = worker.join().unwrap();
        assert!(matches!(result, Err(DecoderError::Canceled)));
        assert!(verified > initial_verified);
        assert!(failed);
        accounting(work);
    }
}

#[test]
fn failed_physical_request_is_issued_but_never_counted_completed() {
    let mut owner = owner();
    let before = owner.work();
    let end = owner.native.source.len();
    assert!(
        owner
            .native
            .source
            .read_physical(end, &mut [0; 64])
            .is_err()
    );
    let work = owner.work().since(before);
    accounting(work);
    assert_eq!(work.io.playback.issued_bytes, 64);
    assert_eq!(work.io.playback.failed_calls, 1);
    assert_eq!(work.io.total().completed_bytes, 0);
    assert_eq!(work.io.total().completed_calls, 0);
}

#[test]
fn bulk_payload_crc_chunk_edges_truncation_and_trailing_bytes_fail_closed() {
    let root = crate::test_support::fixture_path(
        "dev/artifacts/production-flac-preparation-20261012/fixtures",
    );
    let mut valid = Decoder::open(&root.join("two-frames-unknown.flac"), token()).unwrap();
    valid.seek_frame(90000).unwrap();
    let mut output = [f32::NAN; 137];
    assert_eq!(valid.read(&mut output).unwrap(), 137);
    for (index, value) in output.iter().enumerate() {
        assert_eq!(value.to_bits(), oracle(90000 + index as u64).to_bits());
    }
    valid.seek_frame(131070).unwrap();
    assert_eq!(valid.read(&mut output).unwrap(), 0);
    assert!(!valid.total_frames_known());
    for name in [
        "bulk-corrupt-32767",
        "bulk-corrupt-32768",
        "bulk-corrupt-32769",
        "bulk-corrupt-65535",
        "bulk-corrupt-65537",
        "bulk-corrupt-98321",
        "bulk-truncated",
        "bulk-trailing",
    ] {
        let mut owner = Decoder::open(&root.join(format!("{name}.flac")), token()).unwrap();
        let result = owner.seek_frame(90000);
        if name.starts_with("bulk-corrupt") {
            assert!(
                matches!(
                    result,
                    Err(DecoderError::Invalid("FLAC physical frame CRC16"))
                ),
                "{name}: {result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(DecoderError::Invalid(_))),
                "{name}: {result:?}"
            );
        }
        let mut output = [f32::from_bits(0x7fc00001); 137];
        let bits = output.map(f32::to_bits);
        assert!(owner.read(&mut output).is_err());
        assert_eq!(output.map(f32::to_bits), bits);
        assert!(owner.seek_frame(0).is_err());
        assert!(!owner.total_frames_known());
        accounting(owner.work());
    }
}

#[test]
fn rice_and_rice2_uniform_and_mixed_unary_groups_match_independent_pcm() {
    use std::io::{Read, Seek, SeekFrom};
    let root = crate::test_support::fixture_path(
        "dev/artifacts/production-flac-preparation-20261012/fixtures-rice",
    );
    let total = 65536 + 67u64;
    for name in ["rice-q2", "rice2-q7", "rice-mixed"] {
        let mut owner = Decoder::open(&root.join(format!("{name}.flac")), token()).unwrap();
        let mut oracle = File::open(root.join(format!("{name}.f32"))).unwrap();
        let mut output = [f32::NAN; 274];
        let mut expected = [0; 274 * 4];
        let mut cursor = 0;
        loop {
            let count = owner.read(&mut output).unwrap();
            if count == 0 {
                break;
            }
            oracle.read_exact(&mut expected[..count * 8]).unwrap();
            for (actual, bytes) in output[..count * 2].iter().zip(expected.as_chunks::<4>().0) {
                assert_eq!(
                    actual.to_bits(),
                    u32::from_le_bytes(*bytes),
                    "{name} frame{cursor}"
                );
            }
            cursor += count as u64;
        }
        assert_eq!(cursor, total);
        assert_eq!(owner.position(), total);
        assert!(owner.decoder_eof);
        assert_eq!(oracle.read(&mut expected[..1]).unwrap(), 0);
        for target in [1, 32767, 32768, 32769, total - 1, total, 0] {
            owner.seek_frame(target).unwrap();
            let count = owner.read(&mut output).unwrap();
            assert_eq!(count as u64, (total - target).min(137));
            oracle.seek(SeekFrom::Start(target * 8)).unwrap();
            oracle.read_exact(&mut expected[..count * 8]).unwrap();
            for (actual, bytes) in output[..count * 2].iter().zip(expected.as_chunks::<4>().0) {
                assert_eq!(
                    actual.to_bits(),
                    u32::from_le_bytes(*bytes),
                    "{name} seek{target}"
                );
            }
            assert_eq!(owner.position(), target + count as u64);
        }
        accounting(owner.work());
    }
}

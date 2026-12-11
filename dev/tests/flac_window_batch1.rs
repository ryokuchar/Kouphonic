//! Synthetic independent constant-frame PCM plus window/anchor ownership checks.
use super::*;
use std::fs;

const BLOCK: usize = 16;
const FRAMES: usize = 4000;

fn sample(frame: usize) -> i16 {
    (((frame * 17) % 60001) as i32 - 30000) as i16
}

fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for byte in bytes {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 128 != 0 {
                (crc << 1) ^ 7
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for byte in bytes {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn media(known_total: bool) -> (Vec<u8>, Vec<usize>) {
    let mut bytes = b"fLaC\x80\0\0\x22".to_vec();
    let mut info = [0u8; 34];
    info[..2].copy_from_slice(&(BLOCK as u16).to_be_bytes());
    info[2..4].copy_from_slice(&(BLOCK as u16).to_be_bytes());
    let total = if known_total {
        (FRAMES * BLOCK) as u64
    } else {
        0
    };
    let packed = (48000u64 << 44) | (15 << 36) | total;
    info[10..18].copy_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&info);
    let mut offsets = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        offsets.push(bytes.len());
        let mut header = vec![255, 248, 0x60, 8];
        let mut number = [0; 4];
        // These frame numbers are below the surrogate range; FLAC's UTF-8
        // integer representation agrees with standard UTF-8 in this range.
        let encoded = char::from_u32(frame as u32)
            .unwrap()
            .encode_utf8(&mut number);
        header.extend_from_slice(encoded.as_bytes());
        header.push((BLOCK - 1) as u8);
        header.push(crc8(&header));
        let start = bytes.len();
        bytes.extend_from_slice(&header);
        bytes.push(0); // Constant subframe, no wasted bits.
        bytes.extend_from_slice(&sample(frame).to_be_bytes());
        bytes.extend_from_slice(&crc16(&bytes[start..]).to_be_bytes());
    }
    (bytes, offsets)
}

fn owner(path: &Path) -> Decoder {
    Decoder::open(path, Arc::new(AtomicBool::new(false))).unwrap()
}

fn exact(decoder: &mut Decoder, position: u64, count: usize) {
    let mut output = vec![f32::NAN; count];
    assert_eq!(decoder.read(&mut output).unwrap(), count);
    for (offset, value) in output.iter().enumerate() {
        let frame = (position as usize + offset) / BLOCK;
        assert_eq!(*value, f32::from(sample(frame)) / 32768.0);
    }
}

#[test]
fn persistent_window_crosses_refills_and_checks_each_ordinary_packet_once() {
    let sandbox = crate::test_support::Sandbox::new("audio-window-batch1");
    let path = sandbox.paths.root().join("constant.flac");
    let (bytes, _) = media(true);
    assert!(bytes.len() > IO_BYTES);
    fs::write(&path, &bytes).unwrap();
    VALIDATION_FLUSHES.with(|count| count.set(0));
    let mut decoder = owner(&path);
    let pointer = decoder.flac_read_cache.as_ref().unwrap().bytes.as_ptr();
    let mut position = 0;
    while position < (FRAMES * BLOCK) as u64 {
        let count = ((FRAMES * BLOCK) as u64 - position).min(137) as usize;
        exact(&mut decoder, position, count);
        position += count as u64;
        assert_eq!(
            decoder.flac_read_cache.as_ref().unwrap().bytes.as_ptr(),
            pointer
        );
        assert!(decoder.flac_packet_checked.is_none());
    }
    assert_eq!(decoder.read(&mut [f32::NAN; 1]).unwrap(), 0);
    assert_eq!(decoder.work().packets_read, FRAMES as u64);
    assert_eq!(decoder.flac_packet_checks.get(), FRAMES as u64);
    assert_eq!(decoder.work().validation_attempts, 2 * FRAMES as u64);
    assert_eq!(
        VALIDATION_FLUSHES.with(|count| count.get()),
        3 * FRAMES as u64
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
    println!(
        "one persistent window, {} ordinary packet CRC checks, {} native boundary trials",
        decoder.flac_packet_checks.get(),
        decoder.work().validation_attempts
    );
    println!(
        "explicit validation-window resets: {} for {} packets",
        VALIDATION_FLUSHES.with(|count| count.get()),
        FRAMES
    );
}

#[test]
fn batch2_success_skips_only_final_reset_and_native_refusal_keeps_cleanup() {
    let sandbox = crate::test_support::Sandbox::new("audio-flush-batch2");
    let path = sandbox.paths.root().join("constant.flac");
    let (bytes, offsets) = media(true);
    fs::write(&path, &bytes).unwrap();
    let mut decoder = owner(&path);
    VALIDATION_FLUSHES.with(|count| count.set(0));
    assert!(
        !decoder
            .validate_flac_candidate_for_test(offsets[0] as u64, offsets[1] as u64 - 1)
            .unwrap()
    );
    assert_eq!(VALIDATION_FLUSHES.with(|count| count.get()), 2);
    println!(
        "decoder cleanup resets: first-trial refusal={}",
        VALIDATION_FLUSHES.with(|count| count.get())
    );

    VALIDATION_FLUSHES.with(|count| count.set(0));
    assert!(
        decoder
            .validate_flac_candidate_for_test(offsets[0] as u64, offsets[1] as u64)
            .unwrap()
    );
    assert_eq!(VALIDATION_FLUSHES.with(|count| count.get()), 3);
    println!(
        "decoder cleanup resets: successful boundary={}",
        VALIDATION_FLUSHES.with(|count| count.get())
    );
    decoder.seek_frame(0).unwrap();
    exact(&mut decoder, 0, 137);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn batch2_cancellation_inside_trial_still_resets_and_joins_owner() {
    use crate::playback::test_hooks::Gate;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let sandbox = crate::test_support::Sandbox::new("audio-flush-cancel-batch2");
    let path = sandbox.paths.root().join("constant.flac");
    fs::write(&path, media(true).0).unwrap();
    let mut decoder = owner(&path);
    let cancel = decoder.native.source.cancel.clone();
    let gate = Arc::new(Gate::default());
    let hold = gate.arm();
    decoder.native.source.seek_validation_gate = Some(gate.clone());
    let worker = thread::spawn(move || {
        VALIDATION_FLUSHES.with(|count| count.set(0));
        let result = decoder.read(&mut [f32::NAN; BLOCK + 1]);
        let resets = VALIDATION_FLUSHES.with(|count| count.get());
        let before = decoder.work();
        let later = decoder.read(&mut [f32::NAN; 1]);
        assert_eq!(decoder.work(), before);
        (result, later, resets)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::yield_now();
    }
    let reached = gate.reached.load(Ordering::Acquire);
    cancel.store(true, Ordering::Release);
    drop(hold);
    let (result, later, resets) = worker.join().unwrap();
    // Release/join also happens on a missed deadline; no test owner detaches.
    assert!(reached, "native trial gate was not reached");
    assert!(matches!(result, Err(DecoderError::Canceled)));
    assert!(matches!(later, Err(DecoderError::Canceled)));
    assert_eq!(resets, 1);
    println!("decoder cleanup resets: early cancellation={resets}");
}

#[test]
fn window_reborrow_and_scalar_save_do_not_copy_or_allocate_payload() {
    let sandbox = crate::test_support::Sandbox::new("audio-window-storage-batch1");
    let path = sandbox.paths.root().join("constant.flac");
    fs::write(&path, media(true).0).unwrap();
    let mut decoder = owner(&path);
    let cache = decoder.flac_read_cache.as_mut().unwrap();
    let pointer = cache.bytes.as_ptr();
    let payload = cache.bytes;
    assert!(cache.start > 0 && cache.len > cache.start);
    let from = cache.base + cache.start as u64;
    let state = (cache.base, cache.start, cache.len);
    crate::playback::pcm::assert_no_heap(|| {
        for _ in 0..256 {
            let mut window = Window::new(
                &mut decoder.native.source,
                decoder.format,
                from,
                decoder.codec.as_mut().unwrap(),
                &mut decoder.packet,
                &mut decoder.frame,
                cache,
            );
            assert_eq!(window.cache.bytes.as_ptr(), pointer);
            assert_eq!(window.base + window.cursor as u64, from);
            window.save_cache();
        }
    });
    assert_eq!((cache.base, cache.start, cache.len), state);
    assert_eq!(cache.bytes, payload);
    cache.clear();
    assert_eq!((cache.start, cache.len), (0, 0));
}

#[test]
fn seek_unknown_eof_and_cancellation_keep_cache_and_packet_fences() {
    let sandbox = crate::test_support::Sandbox::new("audio-window-seek-batch1");
    let path = sandbox.paths.root().join("constant.flac");
    fs::write(&path, media(false).0).unwrap();
    let mut decoder = owner(&path);
    assert!(!decoder.total_frames_known());
    for target in [52003, 17, 33001, 0] {
        decoder.seek_frame(target).unwrap();
        assert!(decoder.flac_packet_checked.is_none());
        exact(&mut decoder, target, 137);
    }
    decoder.seek_frame(0).unwrap();
    let mut position = 0;
    while position < (FRAMES * BLOCK) as u64 {
        let count = ((FRAMES * BLOCK) as u64 - position).min(137) as usize;
        exact(&mut decoder, position, count);
        position += count as u64;
    }
    assert_eq!(decoder.read(&mut [0.0; 1]).unwrap(), 0);
    assert!(decoder.total_frames_known());
    assert_eq!(decoder.format().total_frames, (FRAMES * BLOCK) as u64);
    decoder.native.source.cancel.store(true, Ordering::Release);
    let before = decoder.work();
    assert!(matches!(
        decoder.read(&mut [f32::NAN; 1]),
        Err(DecoderError::Canceled)
    ));
    assert_eq!(decoder.work(), before);
}

#[test]
fn corrupted_or_truncated_refill_remains_sticky_without_later_io() {
    let sandbox = crate::test_support::Sandbox::new("audio-window-error-batch1");
    let (valid, offsets) = media(true);
    for truncated in [false, true] {
        let mut bytes = valid.clone();
        if truncated {
            bytes.pop();
        } else {
            let frame = offsets
                .iter()
                .position(|offset| *offset > offsets[0] + IO_BYTES)
                .unwrap();
            bytes[offsets[frame + 1] - 1] ^= 1;
        }
        let path = sandbox
            .paths
            .root()
            .join(if truncated { "short.flac" } else { "bad.flac" });
        fs::write(&path, &bytes).unwrap();
        let mut decoder = owner(&path);
        let mut output = [f32::NAN; 137];
        let mut rejected = false;
        for _ in 0..(FRAMES * BLOCK).div_ceil(output.len()) + 1 {
            match decoder.read(&mut output) {
                Ok(0) => panic!("invalid input reached EOF"),
                Ok(_) => {}
                Err(DecoderError::Invalid(_)) => {
                    rejected = true;
                    break;
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
        }
        assert!(
            rejected,
            "invalid input was not rejected within its frame extent"
        );
        let before = decoder.work();
        assert!(matches!(
            decoder.read(&mut output),
            Err(DecoderError::Invalid("decoder failed; reopen required"))
        ));
        assert!(matches!(
            decoder.seek_frame(0),
            Err(DecoderError::Invalid("decoder failed; reopen required"))
        ));
        assert_eq!(decoder.work(), before);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn retained_identity_open_keeps_flac_pcm_seek_and_counts() {
    let sandbox = crate::test_support::Sandbox::new("decoder-retained-flac");
    let path = sandbox.paths.root().join("generated-identity.flac");
    let bytes = media(true).0;
    fs::write(&path, &bytes).unwrap();
    let selected = crate::import_source::identify(&path).unwrap();
    let pin = crate::import_source::open_verified(&selected).unwrap();
    let mut direct = owner(&path);
    let mut retained = Decoder::open_source(&selected, Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(direct.format(), retained.format());
    assert_eq!(direct.work(), retained.work());
    exact(&mut direct, 0, 137);
    exact(&mut retained, 0, 137);
    assert_eq!(direct.work(), retained.work());
    for target in [33001, 17, 0] {
        direct.seek_frame(target).unwrap();
        retained.seek_frame(target).unwrap();
        exact(&mut direct, target, 137);
        exact(&mut retained, target, 137);
        assert_eq!(direct.work(), retained.work());
    }
    drop(pin);
    drop(retained);
    drop(direct);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

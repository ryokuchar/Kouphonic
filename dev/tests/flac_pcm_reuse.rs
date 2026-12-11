//! Fixed component comparison and native frame ownership observations.
use super::*;
use std::{cell::Cell, fs};

#[derive(Clone, Copy, Default, Debug)]
struct Observation {
    submissions: u64,
    peak_frames: usize,
    peak_logical_bytes: usize,
    peak_buffers: usize,
    peak_buffer_bytes: usize,
}
thread_local! {
    static OBSERVATION: Cell<Observation> = Cell::new(Observation::default());
}
pub(super) fn sent() {
    OBSERVATION.with(|value| {
        let mut observation = value.get();
        observation.submissions += 1;
        value.set(observation);
    });
}
/// Live AVFrame-owned PCM buffers only. Codec-private scratch, pools not owned
/// by these frames, headers and allocator overhead are outside this observation.
pub(super) fn observe(frame: &ffmpeg::frame::Audio, spare: Option<&ffmpeg::frame::Audio>) {
    let mut frames = 0;
    let mut logical = 0;
    let mut buffers = [(0usize, 0usize); 16];
    let mut buffer_count = 0;
    for frame in [Some(frame), spare].into_iter().flatten() {
        if frame.samples() == 0 {
            continue;
        }
        frames += 1;
        logical += frame.samples() * usize::from(frame.channels()) * frame.format().bytes();
        unsafe {
            let native = &*frame.as_ptr();
            assert_eq!(native.nb_extended_buf, 0);
            for buffer in native.buf.into_iter().filter(|buffer| !buffer.is_null()) {
                let data = (*buffer).data as usize;
                if !buffers[..buffer_count].iter().any(|entry| entry.0 == data) {
                    assert!(buffer_count < buffers.len());
                    buffers[buffer_count] = (data, (*buffer).size);
                    buffer_count += 1;
                }
            }
        }
    }
    let bytes = buffers[..buffer_count].iter().map(|entry| entry.1).sum();
    OBSERVATION.with(|value| {
        let mut observation = value.get();
        observation.peak_frames = observation.peak_frames.max(frames);
        observation.peak_logical_bytes = observation.peak_logical_bytes.max(logical);
        observation.peak_buffers = observation.peak_buffers.max(buffer_count);
        observation.peak_buffer_bytes = observation.peak_buffer_bytes.max(bytes);
        value.set(observation);
    });
}
fn crc(bytes: &[u8], width: u32, polynomial: u32) -> u32 {
    let mut value = 0;
    for byte in bytes {
        value ^= u32::from(*byte) << (width - 8);
        for _ in 0..8 {
            value = if value & (1 << (width - 1)) != 0 {
                (value << 1) ^ polynomial
            } else {
                value << 1
            };
            value &= (1 << width) - 1;
        }
    }
    value
}
fn geometry(kind: &str) -> (usize, usize, usize) {
    match kind {
        "small" => (16, 4000, 1),
        "stereo" => (4096, 64, 2),
        _ => panic!("unknown declared component"),
    }
}
fn integer(kind: &str, frame: usize, channel: usize) -> i16 {
    let index = if kind == "small" { frame / 16 } else { frame };
    (((index * 17 + channel * 12347) % 60001) as i32 - 30000) as i16
}
fn source(kind: &str) -> Vec<u8> {
    let (block, blocks, channels) = geometry(kind);
    let mut bytes = b"fLaC\x80\0\0\x22".to_vec();
    let mut info = [0u8; 34];
    info[..2].copy_from_slice(&(block as u16).to_be_bytes());
    info[2..4].copy_from_slice(&(block as u16).to_be_bytes());
    let packed =
        (48000u64 << 44) | (((channels - 1) as u64) << 41) | (15 << 36) | (block * blocks) as u64;
    info[10..18].copy_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&info);
    for number in 0..blocks {
        let start = bytes.len();
        bytes.extend_from_slice(&[
            255,
            248,
            if block == 16 { 0x60 } else { 0xc0 },
            (((channels - 1) as u8) << 4) | 8,
        ]);
        let mut encoded = [0; 4];
        bytes.extend_from_slice(
            char::from_u32(number as u32)
                .unwrap()
                .encode_utf8(&mut encoded)
                .as_bytes(),
        );
        if block == 16 {
            bytes.push(15);
        }
        bytes.push(crc(&bytes[start..], 8, 7) as u8);
        for channel in 0..channels {
            bytes.push(if kind == "small" { 0 } else { 2 });
            let count = if kind == "small" { 1 } else { block };
            for offset in 0..count {
                bytes.extend_from_slice(
                    &integer(kind, number * block + offset, channel).to_be_bytes(),
                );
            }
        }
        bytes.extend_from_slice(&(crc(&bytes[start..], 16, 0x8005) as u16).to_be_bytes());
    }
    bytes
}
fn decode(path: &Path, kind: &str) -> DecoderWork {
    let (block, blocks, channels) = geometry(kind);
    let mut decoder = Decoder::open(path, Arc::new(AtomicBool::new(false))).unwrap();
    let mut output = vec![f32::NAN; 1024 * channels];
    let mut position = 0;
    loop {
        let count = decoder.read(&mut output).unwrap();
        if count == 0 {
            break;
        }
        for frame in 0..count {
            for channel in 0..channels {
                assert_eq!(
                    output[frame * channels + channel],
                    f32::from(integer(kind, position + frame, channel)) / 32768.0
                );
            }
        }
        position += count;
    }
    assert_eq!(position, block * blocks);
    assert_eq!(decoder.position(), position as u64);
    assert!(decoder.decoder_eof);
    decoder.work()
}

#[test]
fn sequential_pcm_uses_full_trial_without_a_second_native_receive() {
    let sandbox = crate::test_support::Sandbox::new("pcm-reuse-sequential");
    for kind in ["small", "stereo"] {
        let path = sandbox.paths.root().join(format!("{kind}.flac"));
        let bytes = source(kind);
        fs::write(&path, &bytes).unwrap();
        OBSERVATION.with(|value| value.set(Observation::default()));
        let work = decode(&path, kind);
        let (block, blocks, _) = geometry(kind);
        assert_eq!(work.frames_decoded, 0);
        assert_eq!(work.reused_frames, (block * blocks) as u64);
        assert_eq!(work.validation_frames_decoded, work.reused_frames);
        assert_eq!(work.validation_attempts, 2 * blocks as u64);
        assert_eq!(OBSERVATION.with(Cell::get).submissions, 2 * blocks as u64);
        assert_eq!(OBSERVATION.with(Cell::get).peak_frames, 1);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn seek_positioning_and_queued_successor_keep_native_receive_path() {
    let sandbox = crate::test_support::Sandbox::new("pcm-reuse-seek");
    let path = sandbox.paths.root().join("small.flac");
    fs::write(&path, source("small")).unwrap();
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let before = decoder.work();
    decoder.seek_frame(17).unwrap();
    assert_eq!(decoder.work().since(before).reused_frames, 0);
    assert_eq!(decoder.flac_saved.as_ref().unwrap().samples(), 0);
    assert!(decoder.flac_queued.is_some());
    assert_eq!(decoder.read(&mut [0.0; 15]).unwrap(), 15);
    let before = decoder.work();
    assert_eq!(decoder.read(&mut [0.0; 16]).unwrap(), 16);
    let queued = decoder.work().since(before);
    assert_eq!((queued.frames_decoded, queued.reused_frames), (16, 0));
    let before = decoder.work();
    assert_eq!(decoder.read(&mut [0.0; 16]).unwrap(), 16);
    assert_eq!(decoder.work().since(before).reused_frames, 16);
}

#[test]
fn cancellation_while_full_pcm_is_saved_clears_both_owners_and_joins() {
    use crate::playback::test_hooks::Gate;
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let sandbox = crate::test_support::Sandbox::new("pcm-reuse-cancel");
    let path = sandbox.paths.root().join("small.flac");
    fs::write(&path, source("small")).unwrap();
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let gate = Arc::new(Gate::default());
    let hold = gate.arm();
    let cancel = decoder.native.source.cancel.clone();
    decoder.native.source.saved_frame_gate = Some(gate.clone());
    let worker = thread::spawn(move || {
        let result = decoder.read(&mut [f32::NAN; 17]);
        (decoder, result)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::yield_now();
    }
    let reached = gate.reached.load(Ordering::Acquire);
    cancel.store(true, Ordering::Release);
    drop(hold);
    let (mut decoder, result) = worker.join().unwrap();
    assert!(reached);
    assert!(matches!(result, Err(DecoderError::Canceled)));
    assert_eq!(decoder.flac_saved.as_ref().unwrap().samples(), 0);
    assert_eq!(decoder.frame.samples(), 0);
    let before = decoder.work();
    assert!(decoder.read(&mut [0.0; 1]).is_err());
    assert_eq!(decoder.work(), before);
    drop(decoder);
    assert!(fs::OpenOptions::new().write(true).open(path).is_ok());
}

#[test]
fn rejected_shortened_trial_observes_two_frames_then_releases_saved_pcm() {
    let sandbox = crate::test_support::Sandbox::new("pcm-reuse-two-frames");
    let path = sandbox.paths.root().join("small.flac");
    fs::write(&path, source("small")).unwrap();
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let begin = decoder.native.source.projection.audio_offset;
    // First constant frame: seven header bytes, three subframe bytes, CRC16.
    // An added byte admits the full frame, but removal still admits it, so the
    // complete/shortened boundary rule must reject while both PCM owners live.
    OBSERVATION.with(|value| value.set(Observation::default()));
    assert!(
        !decoder
            .validate_flac_reuse_candidate_for_test(begin, begin + 13)
            .unwrap()
    );
    let observation = OBSERVATION.with(Cell::get);
    assert_eq!(observation.peak_frames, 2);
    assert_eq!(observation.peak_logical_bytes, 64);
    assert_eq!(observation.peak_buffers, 2);
    assert_eq!(decoder.flac_saved.as_ref().unwrap().samples(), 0);
    assert_eq!(decoder.frame.samples(), 0);
    decoder.seek_frame(0).unwrap();
    assert_eq!(decoder.read(&mut [0.0; 17]).unwrap(), 17);
}

#[test]
fn largest_retained_boundary_case_accounts_for_two_native_pcm_buffers() {
    let root = crate::test_support::fixture_path("dev/target/flac-boundary-fixtures");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
    let case = manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "large-32-8-fixed")
        .unwrap();
    let path = root.join(case["file"].as_str().unwrap());
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let samples = decoder.frame.samples();
    assert_eq!(decoder.format.channels, 8);
    assert_eq!(decoder.format.bits_per_sample, 32);
    let begin = decoder.native.source.projection.audio_offset;
    let end = begin + decoder.flac_byte - decoder.native.source.projection.bytes.len() as u64;
    OBSERVATION.with(|value| value.set(Observation::default()));
    assert!(
        !decoder
            .validate_flac_reuse_candidate_for_test(begin, end + 1)
            .unwrap()
    );
    let observation = OBSERVATION.with(Cell::get);
    assert_eq!(observation.peak_frames, 2);
    assert_eq!(observation.peak_logical_bytes, 2 * samples * 8 * 4);
    assert!(observation.peak_logical_bytes <= 4 * 1024 * 1024);
    assert_eq!(observation.peak_buffers, 2);
    assert!(observation.peak_buffer_bytes >= observation.peak_logical_bytes);
    assert!(observation.peak_buffer_bytes <= 2 * MAX_FRAME_BYTES);
    assert_eq!(decoder.flac_saved.as_ref().unwrap().samples(), 0);
    println!(
        "PCM_REUSE_MAX_OWNERS {}",
        serde_json::json!({
            "frames":observation.peak_frames,"samples_per_frame":samples,
            "logical_bytes":observation.peak_logical_bytes,"owned_buffer_bytes":observation.peak_buffer_bytes,
            "scope":"AVFrame-owned buffers; codec-private scratch/pools, headers and allocator overhead excluded"
        })
    );
}

#[test]
#[ignore = "One fixed owner-authorized ABBA component comparison only"]
fn matched_component() {
    let kind = std::env::var("KOUPHONIC_PCM_REUSE_KIND").unwrap();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_PCM_REUSE_ROOT").unwrap());
    assert!(
        root.is_absolute()
            && root.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/artifacts"))
    );
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!("{kind}.flac"));
    let bytes = source(&kind);
    if path.exists() {
        assert_eq!(fs::read(&path).unwrap(), bytes);
    } else {
        fs::write(&path, &bytes).unwrap();
    }
    decode(&path, &kind);
    OBSERVATION.with(|value| value.set(Observation::default()));
    let started = Instant::now();
    let mut native_frames = 0;
    let mut validation_frames = 0;
    let mut reused_frames = 0;
    let mut packets = 0;
    for _ in 0..12 {
        let work = decode(&path, &kind);
        native_frames += work.frames_decoded;
        validation_frames += work.validation_frames_decoded;
        reused_frames += work.reused_frames;
        packets += work.packets_read;
    }
    let elapsed = started.elapsed();
    let observation = OBSERVATION.with(Cell::get);
    println!(
        "PCM_REUSE_COMPONENT {}",
        serde_json::json!({
            "kind":kind,"passes":12,"elapsed_ms":elapsed.as_secs_f64()*1000.0,
            "packets":packets,"packet_submissions":observation.submissions,
            "ordinary_native_pcm_frames":native_frames,"validation_native_pcm_frames":validation_frames,
        "reused_pcm_frames":reused_frames,
            "peak_owned_frames":observation.peak_frames,"peak_frame_logical_bytes":observation.peak_logical_bytes,
            "peak_owned_buffers":observation.peak_buffers,"peak_frame_buffer_bytes":observation.peak_buffer_bytes,
            "scope":"Release decode/open/independent PCM verification and owner drop; codec-private scratch/pools/allocator overhead not counted; no player or CPU percentage claim"
        })
    );
}

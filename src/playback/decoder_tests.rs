use super::*;
use std::{fs, path::PathBuf, sync::atomic::AtomicU64};

static NEXT: AtomicU64 = AtomicU64::new(0);
use crate::test_support::extensible_wav;

#[test]
fn extensible_wav_layout_admission_preserves_canonical_impulses_and_rejects_aliases() {
    for (channels, mask, admitted) in [
        (2, 3, true),
        (2, 5, false),
        (1, 4, true),
        (1, 1, false),
        (2, 0, false),
    ] {
        let file = Fixture::new(&extensible_wav::pcm16(channels, mask), "wav");
        // Metadata remains readable even when playback cannot route the layout.
        crate::metadata::probe(&file.0, &AtomicBool::new(false)).unwrap();
        let result = Decoder::open(&file.0, cancel());
        if admitted {
            let mut decoder = result.unwrap();
            let mut output = vec![f32::NAN; 256 * usize::from(channels)];
            assert_eq!(decoder.read(&mut output).unwrap(), 256);
            for frame in 0..256 {
                for channel in 0..usize::from(channels) {
                    let expected = match (frame, channel) {
                        (8, 0) => 0.5,
                        (24, 1) => -0.25,
                        _ => 0.0,
                    };
                    assert_eq!(output[frame * usize::from(channels) + channel], expected);
                }
            }
        } else {
            assert!(
                matches!(
                    result,
                    Err(DecoderError::Unsupported("WAV playback channel layout"))
                ),
                "mask={mask}"
            );
        }
    }
}
struct Fixture(PathBuf);
impl Fixture {
    fn new(bytes: &[u8], extension: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("local-private/verification/tests/playback-fixtures");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "generated-日本語 🎵-{}-{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            extension
        ));
        fs::write(&path, bytes).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
    }
}
#[derive(Clone, Copy, Debug)]
enum Encoding {
    U8,
    I16,
    I24,
    I32,
    F32,
}
impl Encoding {
    fn bits(self) -> u16 {
        match self {
            Self::U8 => 8,
            Self::I16 => 16,
            Self::I24 => 24,
            Self::I32 | Self::F32 => 32,
        }
    }
    fn integer(self, frame: u64, channel: u64) -> i64 {
        let bound = 1i64 << (self.bits() - 1);
        match frame % 97 {
            0 => -bound,
            1 => bound - 1,
            2 => -1,
            3 => 0,
            4 => 1,
            _ => ((frame * 1_000_003 + channel * 79_019) % (bound as u64 * 2)) as i64 - bound,
        }
    }
    fn float(self, frame: u64, channel: u64) -> f32 {
        // Binary-exact independent oracle, including finite values beyond the
        // endpoint range: source conversion must not clip/apply gain silently.
        (((frame * 37 + channel * 113) % 257) as i32 - 128) as f32 / 64.0
    }
    fn expected(self, frame: u64, channel: u64) -> f32 {
        match self {
            Self::F32 => self.float(frame, channel),
            _ => (self.integer(frame, channel) as f64 / (1u64 << (self.bits() - 1)) as f64) as f32,
        }
    }
}
fn wav(encoding: Encoding, frames: u32, channels: u16) -> Vec<u8> {
    let bits = encoding.bits();
    let align = bits / 8 * channels;
    let size = frames * u32::from(align);
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
    bytes.extend_from_slice(
        &(if matches!(encoding, Encoding::F32) {
            3u16
        } else {
            1u16
        })
        .to_le_bytes(),
    );
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&(48_000 * u32::from(align)).to_le_bytes());
    bytes.extend_from_slice(&align.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&size.to_le_bytes());
    for frame in 0..frames {
        for channel in 0..channels {
            let frame = u64::from(frame);
            let channel = u64::from(channel);
            match encoding {
                Encoding::U8 => bytes.push((encoding.integer(frame, channel) + 128) as u8),
                Encoding::I16 => bytes
                    .extend_from_slice(&(encoding.integer(frame, channel) as i16).to_le_bytes()),
                Encoding::I24 => bytes.extend_from_slice(
                    &(encoding.integer(frame, channel) as i32).to_le_bytes()[..3],
                ),
                Encoding::I32 => bytes
                    .extend_from_slice(&(encoding.integer(frame, channel) as i32).to_le_bytes()),
                Encoding::F32 => {
                    bytes.extend_from_slice(&encoding.float(frame, channel).to_le_bytes())
                }
            }
        }
    }
    if size & 1 != 0 {
        bytes.push(0);
    }
    let riff = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&riff.to_le_bytes());
    bytes
}
fn cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn assert_ordered(decoder: &mut Decoder, from: u64, encoding: Encoding) {
    let channels = usize::from(decoder.format().channels);
    // An odd caller block crosses native packet/frame boundaries frequently.
    let mut out = vec![f32::NAN; 137 * channels];
    let allocation = out.as_ptr();
    let mut cursor = from;
    loop {
        let count = decoder.read(&mut out).unwrap();
        assert_eq!(allocation, out.as_ptr());
        if count == 0 {
            break;
        }
        for frame in 0..count {
            for channel in 0..channels {
                assert_eq!(
                    out[frame * channels + channel].to_bits(),
                    encoding
                        .expected(cursor + frame as u64, channel as u64)
                        .to_bits(),
                    "encoding={encoding:?}, source={}, channel={channel}",
                    cursor + frame as u64
                );
            }
        }
        cursor += count as u64;
    }
    assert_eq!(cursor, decoder.format().total_frames);
    assert_eq!(decoder.position(), cursor);
    assert!(
        decoder.decoder_eof,
        "actual codec EOF after full drain required"
    );
    assert_eq!(decoder.read(&mut out).unwrap(), 0);
}

#[test]
fn wav_integer_float_ordered_full_decode_and_reused_seek_eof() {
    for encoding in [
        Encoding::U8,
        Encoding::I16,
        Encoding::I24,
        Encoding::I32,
        Encoding::F32,
    ] {
        let file = Fixture::new(&wav(encoding, 10_007, 2), "wav");
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert_eq!(
            decoder.format(),
            DecoderFormat {
                sample_rate: 48_000,
                channels: 2,
                bits_per_sample: encoding.bits(),
                total_frames: 10_007
            }
        );
        assert_ordered(&mut decoder, 0, encoding);
        for target in [9_999, 1, 4_097, 10_007, 0, 10_006, 97, 0] {
            decoder.seek_frame(target).unwrap();
            assert_eq!(decoder.position(), target);
            assert_ordered(&mut decoder, target, encoding);
        }
        drop(decoder);
        // Reopen after prior actual EOF is independent of the reused instance.
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert_ordered(&mut decoder, 0, encoding);
    }
}

#[test]
fn multichannel_pcm_plane_layout_keeps_channel_order() {
    for channels in [1, 6, 9, 32] {
        let file = Fixture::new(&wav(Encoding::I24, 1001, channels), "wav");
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert_ordered(&mut decoder, 0, Encoding::I24);
    }
}

#[test]
fn flac_generated_oracle_full_decode_repeated_seek_eof() {
    // Redistributable research fixture: original deterministic WAV is generated
    // by dev/research/probes/ffmpeg/main.rs, then encoded by dev/research/run-probes.ps1.
    // Runner pins fixture SHA256; sample oracle independently checks every PCM
    // value/count/order rather than trusting native timestamps or file duration.
    let bytes = fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/research/results/deterministic.flac"),
    )
    .unwrap();
    let file = Fixture::new(&bytes, "flac");
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    assert_eq!(
        decoder.format(),
        DecoderFormat {
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            total_frames: 44_100
        }
    );
    for target in [0, 4_410, 1, 4_095, 4_096, 44_099, 44_100, 0, 22_049, 0] {
        decoder.seek_frame(target).unwrap();
        let mut cursor = target;
        let mut out = [0.0; 514];
        loop {
            let count = decoder.read(&mut out).unwrap();
            if count == 0 {
                break;
            }
            for frame in 0..count {
                let x = (((cursor + frame as u64) * 73) % 60_001) as i32 - 30_000;
                assert_eq!(out[frame * 2], x as f32 / 32768.0);
                assert_eq!(out[frame * 2 + 1], -x as f32 / 32768.0);
            }
            cursor += count as u64;
        }
        assert_eq!(cursor, 44_100);
        assert!(decoder.decoder_eof);
        assert_eq!(decoder.read(&mut out).unwrap(), 0);
    }
}

#[test]
fn cancellation_open_read_seek_and_owner_release() {
    let file = Fixture::new(&wav(Encoding::I16, 10_000, 2), "wav");
    let cancel = cancel();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        Decoder::open(&file.0, cancel.clone()),
        Err(DecoderError::Canceled)
    ));
    cancel.store(false, Ordering::Release);
    let mut decoder = Decoder::open(&file.0, cancel.clone()).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        decoder.read(&mut [0.0; 20]),
        Err(DecoderError::Canceled)
    ));
    assert!(matches!(
        decoder.seek_frame(100),
        Err(DecoderError::Canceled)
    ));
    drop(decoder);
    // Windows permits write/delete only after the pinned owning native input
    // closes, proving cancellation did not leak the successful open's handle.
    let handle = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    drop(handle);
}

fn rf64(original: &[u8]) -> Vec<u8> {
    let data = original
        .windows(4)
        .position(|bytes| bytes == b"data")
        .unwrap();
    let size = u32::from_le_bytes(original[data + 4..data + 8].try_into().unwrap()) as u64;
    let align = u16::from_le_bytes(original[32..34].try_into().unwrap()) as u64;
    let mut bytes = b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0".to_vec();
    bytes.extend_from_slice(&(original.len() as u64 + 28).to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&(size / align).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&original[12..]);
    bytes[data + 40..data + 44].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes
}

#[test]
fn rf64_native_integer_decode_reused_seek_and_eof_are_exact() {
    for encoding in [Encoding::U8, Encoding::I16, Encoding::I24, Encoding::I32] {
        let file = Fixture::new(&rf64(&wav(encoding, 10_007, 2)), "wav");
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert_ordered(&mut decoder, 0, encoding);
        for target in [10_006, 1, 4_097, 10_007, 0] {
            decoder.seek_frame(target).unwrap();
            assert_ordered(&mut decoder, target, encoding);
        }
    }
}

#[test]
fn valid24_in32_extensible_riff_and_rf64_decode_exactly() {
    let mut original = wav(Encoding::I32, 10_007, 2);
    for frame in 0..10_007u64 {
        for channel in 0..2u64 {
            let offset = 44 + (frame * 2 + channel) as usize * 4;
            let sample = (Encoding::I24.integer(frame, channel) as i32) << 8;
            original[offset..offset + 4].copy_from_slice(&sample.to_le_bytes());
        }
    }
    original[16..20].copy_from_slice(&40u32.to_le_bytes());
    original[20..22].copy_from_slice(&65534u16.to_le_bytes());
    let extension = [
        22, 0, 24, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
    ];
    original.splice(36..36, extension);
    let size = original.len() as u32 - 8;
    original[4..8].copy_from_slice(&size.to_le_bytes());
    for bytes in [&original, &rf64(&original)] {
        let file = Fixture::new(bytes, "wav");
        let metadata = crate::metadata::probe(&file.0, &AtomicBool::new(false)).unwrap();
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert_eq!(decoder.format().bits_per_sample, 24);
        assert_eq!(metadata.bits_per_sample, 24);
        assert_eq!(metadata.duration_frames, decoder.format().total_frames);
        for target in [0, 10_006, 1, 4_097, 10_007, 0] {
            decoder.seek_frame(target).unwrap();
            assert_ordered(&mut decoder, target, Encoding::I24);
        }
    }
}

#[test]
fn finite_float_preserved_and_nonfinite_float_rejected() {
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut bytes = wav(Encoding::F32, 101, 2);
        bytes[44..48].copy_from_slice(&invalid.to_le_bytes());
        let file = Fixture::new(&bytes, "wav");
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        assert!(matches!(
            decoder.read(&mut [0.0; 2]),
            Err(DecoderError::Invalid("nonfinite PCM sample"))
        ));
    }
}

#[test]
fn invalid_truncated_and_corrupt_sources_fail_visibly() {
    let mut bytes = wav(Encoding::I16, 1000, 2);
    bytes.pop();
    let file = Fixture::new(&bytes, "wav");
    assert!(matches!(
        Decoder::open(&file.0, cancel()),
        Err(DecoderError::Invalid(_))
    ));
    let file = Fixture::new(b"unrelated input must not invoke another protocol", "wav");
    assert!(matches!(
        Decoder::open(&file.0, cancel()),
        Err(DecoderError::Unsupported(_))
    ));
    let mut bytes = fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/research/results/deterministic.flac"),
    )
    .unwrap();
    bytes.truncate(bytes.len() - 1000);
    let file = Fixture::new(&bytes, "flac");
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    let mut buffer = [0.0; 2048];
    loop {
        match decoder.read(&mut buffer) {
            Ok(n) => assert!(n > 0, "truncation must not appear as clean EOF"),
            Err(DecoderError::Invalid(_) | DecoderError::Native(_)) => break,
            other => panic!("unexpected truncated outcome: {other:?}"),
        }
    }
}

#[test]
fn explicit_packet_errors_exit_io_eof_are_distinct() {
    let file = Fixture::new(&wav(Encoding::I16, 20_000, 2), "wav");
    for fault in [sys::AVERROR_EXIT, -5] {
        let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
        decoder.unref_frame();
        decoder.frame_offset = 0;
        decoder.unref_packet();
        decoder.native.source.fault = fault;
        unsafe {
            let io = decoder.native.io;
            (*io).buf_ptr = (*io).buf_end;
            (*io).eof_reached = 0;
            (*io).error = 0;
        }
        let error = decoder.read(&mut [0.0; 2]).unwrap_err();
        assert!(
            matches!(error, DecoderError::Native(e) if e == ffmpeg::Error::from(fault)),
            "unexpected native read result: {error:?}"
        );
    }
    assert_eq!(
        packet_read(&AtomicBool::new(false), || Err(ffmpeg::Error::Eof)).unwrap(),
        PacketOutcome::Eof
    );
    assert!(matches!(
        packet_read(&AtomicBool::new(false), || Err(ffmpeg::Error::InvalidData)),
        Err(DecoderError::Native(ffmpeg::Error::InvalidData))
    ));
}

#[test]
fn packet_transient_deadline_and_cancellation_are_bounded() {
    let cancel = cancel();
    let started = Instant::now();
    let mut calls = 0;
    let result = packet_read(&cancel, || {
        calls += 1;
        Err(ffmpeg::Error::Other { errno: 11 })
    });
    assert!(matches!(
        result,
        Err(DecoderError::Limit("packet retry deadline"))
    ));
    assert!((2..=100).contains(&calls));
    assert!(started.elapsed() < Duration::from_secs(1));
    let result = packet_read(&cancel, || {
        cancel.store(true, Ordering::Release);
        Err(ffmpeg::Error::Other { errno: 11 })
    });
    assert!(matches!(result, Err(DecoderError::Canceled)));
}

#[test]
fn caller_buffer_and_seek_extent_validation() {
    let file = Fixture::new(&wav(Encoding::I16, 1000, 2), "wav");
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    assert!(matches!(
        decoder.read(&mut [0.0; 3]),
        Err(DecoderError::Invalid(_))
    ));
    decoder.seek_frame(0).unwrap();
    assert!(matches!(
        decoder.seek_frame(1001),
        Err(DecoderError::Invalid(_))
    ));
    decoder.seek_frame(999).unwrap();
    assert_eq!(decoder.read(&mut [0.0; 20]).unwrap(), 1);
    assert_eq!(decoder.read(&mut [0.0; 2]).unwrap(), 0);
}

#[test]
fn empty_pcm_source_reused_zero_seek_retains_actual_codec_eof() {
    let file = Fixture::new(&wav(Encoding::I16, 0, 2), "wav");
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    for _ in 0..3 {
        decoder.seek_frame(0).unwrap();
        assert_eq!(decoder.read(&mut [0.0; 2]).unwrap(), 0);
        assert!(decoder.decoder_eof);
    }
}

#[cfg(windows)]
#[test]
fn sparse_rf64_late_byte_offsets_above_four_gib_seek_exactly() {
    use std::{
        io::{Seek, SeekFrom, Write},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    let data_size = (1u64 << 32) + 8;
    let total = data_size / 8;
    let mut bytes = rf64(&wav(Encoding::I32, 0, 2));
    bytes[20..28].copy_from_slice(&(72 + data_size).to_le_bytes());
    bytes[28..36].copy_from_slice(&data_size.to_le_bytes());
    bytes[36..44].copy_from_slice(&total.to_le_bytes());
    let file = Fixture::new(&bytes, "wav");
    let mut handle = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    let mut returned = 0;
    // Sparse allocation is scoped only to this disposable generated input.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                0x0009_00c4,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        },
        0
    );
    handle.set_len(80 + data_size).unwrap();
    let targets = [0, total / 2, total - 7];
    for target in targets {
        handle.seek(SeekFrom::Start(80 + target * 8)).unwrap();
        for frame in target..target + 7 {
            for channel in 0..2 {
                handle
                    .write_all(&(Encoding::I32.integer(frame, channel) as i32).to_le_bytes())
                    .unwrap();
            }
        }
    }
    drop(handle);
    let metadata = crate::metadata::probe(&file.0, &AtomicBool::new(false)).unwrap();
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    assert_eq!(decoder.format().total_frames, total);
    assert_eq!(metadata.duration_frames, total);
    for target in [total - 7, total / 2, 0, total - 7, total] {
        let before = decoder.work();
        decoder.seek_frame(target).unwrap();
        let mut out = [f32::NAN; 14];
        let count = decoder.read(&mut out).unwrap();
        assert_eq!(count, if target == total { 0 } else { 7 });
        for frame in 0..count {
            for channel in 0..2 {
                assert_eq!(
                    out[frame * 2 + channel],
                    Encoding::I32.expected(target + frame as u64, channel as u64)
                );
            }
        }
        assert!(decoder.work().file_bytes_read - before.file_bytes_read <= 65_536);
        if target == total - 7 || target == total {
            assert_eq!(decoder.read(&mut out).unwrap(), 0);
            assert!(decoder.decoder_eof);
        }
    }
}

#[test]
fn wav_unrelated_chunks_are_not_materialized_by_native_demuxer() {
    let original = wav(Encoding::I24, 1001, 2);
    let mut bytes = original[..36].to_vec();
    bytes.extend_from_slice(b"JUNK");
    bytes.extend_from_slice(&(2 * 1024 * 1024u32).to_le_bytes());
    bytes.resize(bytes.len() + 2 * 1024 * 1024, 0xab);
    bytes.extend_from_slice(&original[36..]);
    bytes.extend_from_slice(b"JUNK\x04\0\0\0tail");
    let size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    let file = Fixture::new(&bytes, "wav");
    let mut decoder = Decoder::open(&file.0, cancel()).unwrap();
    assert_eq!(decoder.native.source.projection.bytes.len(), 44);
    assert_eq!(decoder.native.source.len(), 44 + 1001 * 6);
    assert_ordered(&mut decoder, 0, Encoding::I24);
}

#[test]
fn malformed_flac_payload_rejects_invalid_header_before_scanning() {
    let original = fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/research/results/deterministic.flac"),
    )
    .unwrap();
    let file = Fixture::new(&original, "flac");
    let flag = AtomicBool::new(false);
    let mut reader =
        reader::Reader::open_source(&crate::import_source::identify(&file.0).unwrap(), &flag)
            .unwrap();
    let projection = crate::metadata::admission::admit_playback(&mut reader, &flag).unwrap();
    let mut bytes = original[..projection.audio_offset as usize].to_vec();
    drop(reader);
    bytes.resize(bytes.len() + 10 * 1024 * 1024, 0);
    let corrupted = Fixture::new(&bytes, "flac");
    assert!(matches!(
        Decoder::open(&corrupted.0, cancel()),
        Err(DecoderError::Invalid("FLAC physical frame header"))
    ));
}

#[test]
fn valid_flac_header_unterminated_rice_payload_reaches_byte_limit_and_stays_failed() {
    // Independent bitwise CRC construction; no fixture/native parser rewrite.
    fn crc(bytes: &[u8], width: u32, polynomial: u16) -> u16 {
        let mut value = 0_u16;
        let top = 1_u16 << (width - 1);
        for byte in bytes {
            value ^= u16::from(*byte) << (width - 8);
            for _ in 0..8 {
                value = (value << 1) ^ if value & top != 0 { polynomial } else { 0 };
            }
            if width == 8 {
                value &= 255;
            }
        }
        value
    }
    fn header(number: u8) -> Vec<u8> {
        // Fixed block, 16 samples, 44.1 kHz, mono signed16, numbered 0/1.
        let mut bytes = vec![0xff, 0xf8, 0x69, 0x08, number, 15];
        bytes.push(crc(&bytes, 8, 0x07) as u8);
        bytes
    }
    let mut bytes = b"fLaC\x80\0\0\x22".to_vec();
    bytes.extend_from_slice(&16_u16.to_be_bytes());
    bytes.extend_from_slice(&16_u16.to_be_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&((44_100_u64 << 44) | (15 << 36) | 32).to_be_bytes());
    bytes.extend_from_slice(&[0; 16]);
    let mut first = header(0);
    first.extend_from_slice(&[0, 0, 0]); // Constant subframe, zero signed16.
    first.extend_from_slice(&crc(&first, 16, 0x8005).to_be_bytes());
    bytes.extend_from_slice(&first);
    let second = header(1);
    let format = DecoderFormat {
        sample_rate: 44_100,
        channels: 1,
        bits_per_sample: 16,
        total_frames: 32,
    };
    let mut payload = second.clone();
    // Fixed predictor order0, Rice method0/partition0/parameter0, then a
    // zero-only unary residual without a terminator beyond the physical cap.
    payload.push(0x10);
    payload.resize(MAX_PACKET_BYTES + IO_BYTES, 0);
    let anchor = flac_anchor::header(&payload, format, 16).unwrap();
    assert_eq!(anchor.start, 16);
    assert_eq!(anchor.samples, 16);
    bytes.extend_from_slice(&payload);
    let fixture = Fixture::new(&bytes, "flac");
    let flag = cancel();
    let worker_flag = flag.clone();
    let worker = std::thread::spawn(move || {
        let mut decoder = Decoder::open(&fixture.0, worker_flag).unwrap();
        let mut output = [f32::NAN; 16];
        assert_eq!(decoder.read(&mut output).unwrap(), 16);
        assert_eq!(output, [0.0; 16]);
        let before = decoder.work();
        assert!(matches!(
            decoder.read(&mut output),
            Err(DecoderError::Limit("FLAC physical frame bytes"))
        ));
        let work = decoder.work().since(before);
        assert!(decoder.failed);
        assert_eq!(decoder.position(), 16);
        for _ in 0..2 {
            assert!(matches!(
                decoder.read(&mut output),
                Err(DecoderError::Invalid("decoder failed; reopen required"))
            ));
            assert!(matches!(
                decoder.seek_frame(0),
                Err(DecoderError::Invalid("decoder failed; reopen required"))
            ));
        }
        assert_eq!(
            decoder.work().since(before),
            work,
            "sticky failure issues no more reads"
        );
        // Origin preflight may have cached one window. The operation must
        // actually traverse the cap and issue/complete at most one window extra.
        assert!(work.file_bytes_read >= (MAX_PACKET_BYTES - IO_BYTES) as u64);
        assert!(work.file_bytes_read <= (MAX_PACKET_BYTES + IO_BYTES) as u64);
        let io = work.io.total();
        assert_eq!(io.completed_bytes, work.file_bytes_read);
        assert_eq!(io.completed_calls, work.read_calls);
        assert_eq!(io.issued_bytes, io.completed_bytes);
        assert_eq!(io.issued_calls, io.completed_calls);
        assert!(io.issued_bytes <= (MAX_PACKET_BYTES + IO_BYTES) as u64);
        assert!(io.issued_calls <= (MAX_PACKET_BYTES / IO_BYTES + 1) as u64);
        assert_eq!((io.failed_calls, io.canceled_calls), (0, 0));
        println!(
            "QC_DEC_03 {{\"completed_bytes\":{},\"issued_bytes\":{},\"read_calls\":{},\"cap\":{},\"read_ahead\":{}}}",
            io.completed_bytes, io.issued_bytes, io.issued_calls, MAX_PACKET_BYTES, IO_BYTES
        );
        drop(decoder);
        drop(fixture);
    });
    let started = Instant::now();
    while !worker.is_finished() && started.elapsed() < Duration::from_secs(10) {
        std::thread::yield_now();
    }
    let completed = worker.is_finished();
    if !completed {
        flag.store(true, Ordering::Release);
    }
    worker.join().unwrap();
    assert!(
        completed,
        "physical byte-limit regression exceeded ten-second watchdog"
    );
}

#[cfg(windows)]
#[test]
fn pending_kernel_read_cancels_and_joins_before_handle_destruction() {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle},
        sync::mpsc,
        thread,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
                PIPE_WAIT,
            },
            Threading::GetThreadIOPendingFlag,
        },
    };
    // A generated local pipe deliberately supplies no bytes. It is an adapter
    // test, never an admitted playback source or a physical-driver deadline.
    let name: Vec<u16> = format!(
        r"\\.\pipe\kouphonic-decoder-cancel-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    let server = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            4096,
            0,
            ptr::null(),
        )
    };
    assert_ne!(
        server,
        INVALID_HANDLE_VALUE,
        "{}",
        io::Error::last_os_error()
    );
    let server = unsafe { File::from_raw_handle(server) };
    let client = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    assert_ne!(
        client,
        INVALID_HANDLE_VALUE,
        "{}",
        io::Error::last_os_error()
    );
    let client = unsafe { File::from_raw_handle(client) };
    let connected = unsafe { ConnectNamedPipe(server.as_raw_handle(), ptr::null_mut()) };
    assert!(
        connected != 0
            || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32)
    );
    let flag = cancel();
    let worker_flag = flag.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut bytes = [0xa5; 128];
        let mut operation = reader::ReadOperation::new().unwrap();
        let result = operation.read_at(&server, 0, &mut bytes, &worker_flag);
        // read_at returns only after CancelIoEx's actual OVERLAPPED completion.
        // Buffer/event/file therefore survive all kernel references.
        drop(operation);
        drop(server);
        tx.send(result).unwrap();
    });
    let started = Instant::now();
    loop {
        let mut pending = 0;
        assert_ne!(
            unsafe { GetThreadIOPendingFlag(worker.as_raw_handle(), &mut pending) },
            0
        );
        if pending != 0 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "controlled read never became pending"
        );
        thread::sleep(Duration::from_millis(1));
    }
    assert!(rx.try_recv().is_err(), "pending read must retain its owner");
    flag.store(true, Ordering::Release);
    let outcome = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.join().unwrap();
    assert!(matches!(outcome, Err(MetadataError::Canceled)));
    drop(client);
}

#[test]
fn retained_identity_open_keeps_wav_pcm_seek_and_eof() {
    for encoding in [Encoding::I16, Encoding::F32] {
        let file = Fixture::new(&wav(encoding, 4097, 2), "wav");
        let selected = crate::import_source::identify(&file.0).unwrap();
        let pin = crate::import_source::open_verified(&selected).unwrap();
        let mut direct = Decoder::open(&file.0, cancel()).unwrap();
        let mut retained = Decoder::open_source(&selected, cancel()).unwrap();
        assert_eq!(direct.format(), retained.format());
        assert_eq!(direct.work(), retained.work());
        assert_ordered(&mut direct, 0, encoding);
        assert_ordered(&mut retained, 0, encoding);
        assert_eq!(direct.work(), retained.work());
        for target in [2049, 0, 4097] {
            direct.seek_frame(target).unwrap();
            retained.seek_frame(target).unwrap();
            assert_ordered(&mut direct, target, encoding);
            assert_ordered(&mut retained, target, encoding);
            assert_eq!(direct.work(), retained.work());
        }
        drop(pin);
    }
}

#[test]
fn retained_identity_open_rejects_stale_facts_and_preopen_cancel() {
    let bytes = wav(Encoding::I16, 173, 2);
    let file = Fixture::new(&bytes, "wav");
    let selected = crate::import_source::identify(&file.0).unwrap();
    let pin = crate::import_source::open_verified(&selected).unwrap();
    for fact in 0..3 {
        let mut stale = selected.clone();
        match fact {
            0 => stale.path_key[0] ^= 1,
            1 => stale.size += 1,
            _ => stale.mtime_ns += 1,
        }
        assert!(matches!(
            Decoder::open_source(&stale, cancel()),
            Err(DecoderError::Io(_))
        ));
    }
    let mut missing = selected.clone();
    missing.path.set_file_name("never-created.wav");
    assert!(matches!(
        Decoder::open_source(&missing, Arc::new(AtomicBool::new(true))),
        Err(DecoderError::Canceled)
    ));
    drop(pin);
    assert_eq!(fs::read(&file.0).unwrap(), bytes);
}

#[test]
fn retained_identity_open_rejects_replacement_and_owns_new_read_handle() {
    let sandbox = crate::test_support::Sandbox::new("decoder-identity-lifetime");
    let path = sandbox.paths.root().join("generated-identity.wav");
    let retired = sandbox.paths.root().join("generated-retired.wav");
    let bytes = wav(Encoding::I16, 173, 2);
    fs::write(&path, &bytes).unwrap();
    let original = crate::import_source::identify(&path).unwrap();
    // No pin is held in this negative control: replacement must be rechecked.
    fs::rename(&path, &retired).unwrap();
    fs::write(&path, &bytes).unwrap();
    let selected = crate::import_source::identify(&path).unwrap();
    assert_ne!(original.path_key, selected.path_key);
    assert_eq!(original.size, selected.size);
    assert!(matches!(
        Decoder::open_source(&original, cancel()),
        Err(DecoderError::Io(_))
    ));
    let pin = crate::import_source::open_verified(&selected).unwrap();
    let mut decoder = Decoder::open_source(&selected, cancel()).unwrap();
    drop(pin);
    assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
    assert_ordered(&mut decoder, 0, Encoding::I16);
    drop(decoder);
    drop(fs::OpenOptions::new().write(true).open(&path).unwrap());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&retired).unwrap(), bytes);
}

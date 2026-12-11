//! Header/payload callback differential and independent constant-frame PCM.
use super::*;
use std::fs;

fn baseline() -> bool {
    std::env::var_os("KOUPHONIC_FLAC_READ_BASELINE").is_some()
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
fn sample(frame: usize) -> f32 {
    (((frame / 16 * 17) % 60_001) as i32 - 30_000) as f32 / 32768.0
}
fn source(blocks: usize, projected_header: usize, unknown: bool) -> Vec<u8> {
    assert!(projected_header == 54 || projected_header >= 64);
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    let mut info = [0; 34];
    info[..4].copy_from_slice(&[0, 16, 0, 16]);
    let total = if unknown { 0 } else { blocks as u64 * 16 };
    info[10..18].copy_from_slice(&((48_000u64 << 44) | (15 << 36) | total).to_be_bytes());
    bytes.extend_from_slice(&info);
    let mut comments = Vec::new();
    let mut remaining = projected_header - 54;
    let mut count = 0u32;
    while remaining != 0 {
        let record = remaining.min(4100);
        assert!(record >= 10);
        comments.extend_from_slice(&((record - 4) as u32).to_le_bytes());
        comments.extend_from_slice(b"TITLE=");
        comments.resize(comments.len() + record - 10, b'x');
        remaining -= record;
        count += 1;
    }
    let size = comments.len() + 8;
    bytes.extend_from_slice(&[132, (size >> 16) as u8, (size >> 8) as u8, size as u8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&comments);
    assert_eq!(bytes.len(), projected_header);
    for number in 0..blocks {
        let start = bytes.len();
        bytes.extend_from_slice(&[255, 248, 0x60, 8]);
        let mut encoded = [0; 4];
        bytes.extend_from_slice(
            char::from_u32(number as u32)
                .unwrap()
                .encode_utf8(&mut encoded)
                .as_bytes(),
        );
        bytes.push(15);
        bytes.push(crc(&bytes[start..], 8, 7) as u8);
        bytes.push(0); // Constant subframe; the independent oracle varies by block.
        let value = ((number * 17) % 60_001) as i32 - 30_000;
        bytes.extend_from_slice(&(value as i16).to_be_bytes());
        bytes.extend_from_slice(&(crc(&bytes[start..], 16, 0x8005) as u16).to_be_bytes());
    }
    bytes
}
fn token() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn callback(source: &mut Source, bytes: &mut [u8]) -> i32 {
    unsafe {
        read_bytes(
            (source as *mut Source).cast(),
            bytes.as_mut_ptr(),
            bytes.len() as i32,
        )
    }
}

#[test]
fn flac_reads_avio_open_work_pcm_seek_and_unknown_total_are_exact() {
    let sandbox = crate::test_support::Sandbox::new("flac-avio-open-reads");
    for (blocks, header, unknown) in [
        (4096, 54, false),
        (9, 64, false),
        (4096, IO_BYTES, false),
        (4096, IO_BYTES + 17, true),
    ] {
        let path = sandbox.paths.root().join("generated.flac");
        let bytes = source(blocks, header, unknown);
        fs::write(&path, &bytes).unwrap();
        let mut decoder = Decoder::open(&path, token()).unwrap();
        let audio = bytes.len() - header;
        let virtual_header = 54;
        assert_eq!(decoder.native.source.projection.bytes.len(), virtual_header);
        assert_eq!(decoder.native.source.projection.audio_offset, header as u64);
        let duplicate = if baseline() && virtual_header % IO_BYTES != 0 {
            audio.min(IO_BYTES - virtual_header % IO_BYTES)
        } else {
            0
        };
        let first_window = audio.min(IO_BYTES);
        let work = decoder.work();
        assert_eq!(work.io.total().issued_calls, 1 + u64::from(duplicate != 0));
        assert_eq!(
            work.io.total().issued_bytes,
            (first_window + duplicate) as u64
        );
        assert_eq!(
            work.io.total().completed_bytes,
            work.io.total().issued_bytes
        );
        assert_eq!(
            decoder.native.source.position,
            (virtual_header + duplicate) as u64
        );
        assert_eq!(decoder.total_frames_known(), !unknown);
        println!(
            "FLAC open blocks={blocks} source_header={header} virtual_header={virtual_header} unknown={unknown} issued={} bytes={} avio_position={}",
            work.io.total().issued_calls,
            work.io.total().issued_bytes,
            decoder.native.source.position
        );
        let mut output = [f32::NAN; 257];
        let mut position = 0;
        loop {
            let count = decoder.read(&mut output).unwrap();
            if count == 0 {
                break;
            }
            for (index, actual) in output[..count].iter().enumerate() {
                assert_eq!(*actual, sample(position + index));
            }
            position += count;
        }
        assert_eq!(position, blocks * 16);
        assert!(decoder.total_frames_known());
        assert_eq!(decoder.format().total_frames, position as u64);
        for target in [0, 17, position - 1, position] {
            decoder.seek_frame(target as u64).unwrap();
            let count = decoder.read(&mut output).unwrap();
            assert_eq!(count == 0, target == position);
            for (index, actual) in output[..count].iter().enumerate() {
                assert_eq!(*actual, sample(target + index));
            }
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn flac_reads_avio_positive_short_header_then_payload_actual_eof_and_cancel() {
    let sandbox = crate::test_support::Sandbox::new("flac-avio-callback");
    let path = sandbox.paths.root().join("generated.flac");
    let bytes = source(4096, 64, false);
    fs::write(&path, &bytes).unwrap();
    // Independent expected virtual file: unchanged STREAMINFO, empty comments,
    // then the exact original audio. Source and virtual origins now differ.
    let mut virtual_bytes = bytes[..42].to_vec();
    virtual_bytes.extend_from_slice(b"\x84\0\0\x08\0\0\0\0\0\0\0\0");
    let virtual_header = virtual_bytes.len();
    assert_eq!(virtual_header, 54);
    virtual_bytes.extend_from_slice(&bytes[64..]);
    let cancel = token();
    let mut decoder = Decoder::open(&path, cancel.clone()).unwrap();
    let source = &mut decoder.native.source;
    source.position = 0;
    source.operation_bytes = 0;
    let before = source.work;
    let mut buffer = [0xa5; IO_BYTES];
    let first = callback(source, &mut buffer);
    let expected = if baseline() { IO_BYTES } else { virtual_header };
    assert_eq!(first, expected as i32);
    assert_eq!(&buffer[..expected], &virtual_bytes[..expected]);
    assert!(buffer[expected..].iter().all(|byte| *byte == 0xa5));
    let delta = source.work.since(before).io.total();
    assert_eq!(delta.issued_calls, u64::from(baseline()));
    assert_eq!(
        delta.issued_bytes,
        if baseline() {
            (IO_BYTES - virtual_header) as u64
        } else {
            0
        }
    );
    println!(
        "FLAC callback header return={first} physical_issued={} physical_bytes={}",
        delta.issued_calls, delta.issued_bytes
    );
    source.position = virtual_header as u64 - 3;
    let count = callback(source, &mut buffer[..7]);
    assert_eq!(count, if baseline() { 7 } else { 3 });
    assert_eq!(
        &buffer[..count as usize],
        &virtual_bytes[virtual_header - 3..virtual_header - 3 + count as usize]
    );
    source.position = virtual_header as u64;
    assert_eq!(callback(source, &mut buffer[..7]), 7);
    assert_eq!(&buffer[..7], &bytes[64..71]);
    source.position = source.len() - 3;
    assert_eq!(callback(source, &mut buffer[..7]), 3);
    assert_eq!(&buffer[..3], &bytes[bytes.len() - 3..]);
    let before = source.work;
    assert_eq!(callback(source, &mut buffer[..7]), sys::AVERROR_EOF);
    assert_eq!(source.work, before);
    cancel.store(true, Ordering::Release);
    source.position = 0;
    assert_eq!(callback(source, &mut buffer[..7]), sys::AVERROR_EXIT);
    assert_eq!(source.work, before);
    assert!(source.first_error.is_none());
}

#[test]
fn flac_reads_avio_errors_remain_sticky_and_wav_refill_is_unchanged() {
    let sandbox = crate::test_support::Sandbox::new("flac-avio-errors");
    let path = sandbox.paths.root().join("generated.flac");
    fs::write(&path, source(9, 54, false)).unwrap();
    for limited in [false, true] {
        let mut decoder = Decoder::open(&path, token()).unwrap();
        let source = &mut decoder.native.source;
        source.position = source.len() - 1;
        if limited {
            source.operation_bytes = MAX_OPERATION_BYTES;
        } else {
            // Admit an extra virtual byte beyond the immutable physical extent.
            source.projection.audio_len += 1;
            source.position = source.len() - 1;
        }
        let mut buffer = [0xa5; 1];
        let position = source.position;
        assert!(callback(source, &mut buffer) < 0);
        assert_eq!(source.position, position);
        assert!(source.first_error.is_some());
        let work = source.work;
        assert_eq!(callback(source, &mut buffer), -5);
        assert_eq!(source.work, work);
    }
    let path = sandbox.paths.root().join("generated.wav");
    fs::write(&path, crate::test_support::extensible_wav::pcm16(2, 3)).unwrap();
    let mut decoder = Decoder::open(&path, token()).unwrap();
    let source = &mut decoder.native.source;
    source.position = 0;
    source.operation_bytes = 0;
    let header = source.projection.bytes.len();
    let expected = source.len().min(IO_BYTES as u64) as usize;
    assert!(expected > header);
    let mut buffer = [0; IO_BYTES];
    let before = source.work;
    assert_eq!(callback(source, &mut buffer), expected as i32);
    assert_eq!(
        source.work.since(before).io.total().issued_bytes,
        (expected - header) as u64
    );
}

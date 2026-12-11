use super::*;
#[path = "../../dev/tests/metadata_projection_batch1.rs"]
mod projection_batch1;
#[path = "../../dev/tests/support/metadata_provider_pcm.rs"]
pub(super) mod provider_pcm;
use std::{fs, path::PathBuf, sync::atomic::AtomicU64};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(bytes: &[u8], extension: &str) -> Self {
        let directory =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("local-private/verification/tests/metadata-fixtures");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!(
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
fn flac(tags: &[&[u8]], picture_size: usize) -> Vec<u8> {
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    let mut info = [0; 34];
    info[..4].copy_from_slice(&[0, 16, 0, 16]);
    let packed = (44_100u64 << 44) | (1 << 41) | (15 << 36) | 44_100;
    info[10..18].copy_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&info);
    if picture_size > 0 {
        bytes.extend_from_slice(&[
            6,
            (picture_size >> 16) as u8,
            (picture_size >> 8) as u8,
            picture_size as u8,
        ]);
        bytes.resize(bytes.len() + picture_size, 255);
    }
    let size = 8 + tags.iter().map(|tag| 4 + tag.len()).sum::<usize>();
    bytes.extend_from_slice(&[132, (size >> 16) as u8, (size >> 8) as u8, size as u8]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for tag in tags {
        bytes.extend_from_slice(&(tag.len() as u32).to_le_bytes());
        bytes.extend_from_slice(tag);
    }
    // No encoded frame is needed to establish header-only admission.
    bytes
}
fn wav(bits: u16, tags: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    let align = bits / 8 * 2;
    bytes.extend_from_slice(&(48_000u32 * u32::from(align)).to_le_bytes());
    bytes.extend_from_slice(&align.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    let mut list = b"INFO".to_vec();
    for (key, value) in tags {
        list.extend_from_slice(*key);
        list.extend_from_slice(&(value.len() as u32).to_le_bytes());
        list.extend_from_slice(value);
        if value.len() & 1 != 0 {
            list.push(0);
        }
    }
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&(list.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&list);
    bytes.extend_from_slice(b"data");
    let size = 48_000 * usize::from(align);
    bytes.extend_from_slice(&(size as u32).to_le_bytes());
    bytes.resize(bytes.len() + size, 0);
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn extensible_wav(container_bits: u16, valid_bits: u16) -> Vec<u8> {
    let mut bytes = wav(container_bits, &[]);
    bytes[16..20].copy_from_slice(&40u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&65534u16.to_le_bytes());
    let mut extension = 22u16.to_le_bytes().to_vec();
    extension.extend_from_slice(&valid_bits.to_le_bytes());
    extension.extend_from_slice(&3u32.to_le_bytes());
    extension.extend_from_slice(b"\x01\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71");
    bytes.splice(36..36, extension);
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn rf64(bytes: &[u8], table: &[([u8; 4], u64)]) -> Vec<u8> {
    let mut output = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    output.extend_from_slice(&(28 + table.len() as u32 * 12).to_le_bytes());
    output.extend_from_slice(&0u64.to_le_bytes());
    let mut cursor = 12;
    let mut data = None;
    while cursor < bytes.len() {
        let size = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
        if &bytes[cursor..cursor + 4] == b"data" {
            data = Some((cursor, size));
            break;
        }
        cursor += 8 + size + (size & 1);
    }
    let (data_offset, data_size) = data.unwrap();
    output.extend_from_slice(&(data_size as u64).to_le_bytes());
    // Zero means unspecified; admission independently calculates PCM frames.
    output.extend_from_slice(&0u64.to_le_bytes());
    output.extend_from_slice(&(table.len() as u32).to_le_bytes());
    for (id, size) in table {
        output.extend_from_slice(id);
        output.extend_from_slice(&size.to_le_bytes());
    }
    let prefix = output.len();
    output.extend_from_slice(&bytes[12..]);
    output[prefix + data_offset - 12 + 4..prefix + data_offset - 12 + 8]
        .copy_from_slice(&u32::MAX.to_le_bytes());
    let len = output.len() as u64 - 8;
    output[20..28].copy_from_slice(&len.to_le_bytes());
    output
}

#[test]
fn native_valid24_in32_extensible_pcm_preserves_container_and_valid_bits() {
    let original = extensible_wav(32, 24);
    let file = Fixture::new(&original, "wav");
    let cancel = AtomicBool::new(false);
    let result = probe(&file.0, &cancel).unwrap();
    assert_eq!(result.bits_per_sample, 24);
    assert_eq!(result.duration_frames, 48_000);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = admission::admit_playback(&mut reader, &cancel).unwrap();
    assert_eq!(projection.bits, 24);
    assert_eq!(&projection.bytes[34..36], &32u16.to_le_bytes());
    assert_eq!(&projection.bytes[38..40], &32u16.to_le_bytes());
    assert_eq!(&original[38..40], &24u16.to_le_bytes());
    assert!(reader.bytes_read < 256);
    assert_eq!(fs::read(&file.0).unwrap(), original);
    for (container, valid) in [(32, 0), (32, 33), (24, 32), (16, 12)] {
        let file = Fixture::new(&extensible_wav(container, valid), "wav");
        assert!(matches!(
            probe(&file.0, &cancel),
            Err(MetadataError::Unsupported("WAV padded sample format"))
        ));
    }
}

#[test]
fn native_rf64_integer_formats_and_valid24_use_exact_payload_extent() {
    for original in [
        rf64(&wav(8, &[(b"INAM", b"RF64 title\0")]), &[]),
        rf64(&wav(16, &[]), &[]),
        rf64(&wav(24, &[]), &[]),
        rf64(&wav(32, &[]), &[]),
        rf64(&extensible_wav(32, 24), &[]),
    ] {
        let file = Fixture::new(&original, "wav");
        let cancel = AtomicBool::new(false);
        let result = probe(&file.0, &cancel).unwrap();
        assert_eq!(result.duration_frames, 48_000);
        assert_eq!(result.duration_ms, 1000);
        let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
        let projection = admission::admit_playback(&mut reader, &cancel).unwrap();
        assert_eq!(&projection.bytes[..4], b"RF64");
        assert_eq!(projection.format, c"wav");
        assert_eq!(
            projection.audio_offset + projection.audio_len,
            original.len() as u64
        );
        assert_eq!(
            projection.virtual_len,
            projection.bytes.len() as u64 + projection.audio_len
        );
        assert!(reader.bytes_read < 256);
        assert_eq!(fs::read(&file.0).unwrap(), original);
    }
}

#[test]
fn rf64_size_table_is_bounded_consumed_and_checked_before_native() {
    let mut bytes = rf64(&wav(16, &[]), &[(*b"JUNK", 2)]);
    // Place a sentinel unrelated chunk before the fmt chunk. Only its extent
    // is traversed; it is absent from the native projection.
    bytes.splice(60..60, b"JUNK\xff\xff\xff\xff\0\0".iter().copied());
    let len = bytes.len() as u64 - 8;
    bytes[20..28].copy_from_slice(&len.to_le_bytes());
    let file = Fixture::new(&bytes, "wav");
    assert_eq!(
        probe(&file.0, &AtomicBool::new(false))
            .unwrap()
            .duration_frames,
        48_000
    );
    let mut missing = bytes.clone();
    missing[48..52].copy_from_slice(b"OTHR");
    let mut bad_extent = bytes.clone();
    bad_extent[52..60].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut bad_count = bytes.clone();
    bad_count[44..48].copy_from_slice(&2u32.to_le_bytes());
    let mut bad_samples = bytes.clone();
    bad_samples[36..44].copy_from_slice(&48_001u64.to_le_bytes());
    let mut bad_data_extent = bytes.clone();
    bad_data_extent[28..36].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut bad_file_extent = bytes.clone();
    bad_file_extent[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut bad_first_chunk = bytes.clone();
    bad_first_chunk[12..16].copy_from_slice(b"JUNK");
    let mut bad_sentinel = bytes.clone();
    bad_sentinel[4..8].copy_from_slice(&0u32.to_le_bytes());
    for original in [
        missing,
        bad_extent,
        bad_count,
        bad_samples,
        bad_data_extent,
        bad_file_extent,
        bad_first_chunk,
        bad_sentinel,
        rf64(&wav(16, &[]), &[(*b"JUNK", 2)]),
    ] {
        let file = Fixture::new(&original, "wav");
        assert!(probe(&file.0, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&file.0).unwrap(), original);
    }
    let mut huge_table = rf64(&wav(16, &[]), &[]);
    huge_table[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    let file = Fixture::new(&huge_table, "wav");
    assert!(matches!(
        probe(&file.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit("RF64 size table"))
    ));
}

#[test]
#[cfg(windows)]
fn sparse_rf64_larger_than_riff_limit_requires_only_bounded_header_reads() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    let mut pcm = wav(32, &[]);
    pcm.drain(36..48);
    let mut bytes = rf64(&pcm, &[]);
    bytes.truncate(80);
    let data_size = (1u64 << 32) + 8;
    bytes[20..28].copy_from_slice(&(72 + data_size).to_le_bytes());
    bytes[28..36].copy_from_slice(&data_size.to_le_bytes());
    bytes[36..44].copy_from_slice(&(data_size / 8).to_le_bytes());
    let file = Fixture::new(&bytes, "wav");
    let handle = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    let mut returned = 0;
    // FSCTL_SET_SPARSE applies only to this disposable generated fixture.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                0x0009_00c4,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        },
        0
    );
    handle.set_len(80 + data_size).unwrap();
    drop(handle);
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = admission::admit_playback(&mut reader, &cancel).unwrap();
    assert_eq!(projection.audio_len, data_size);
    assert_eq!(projection.duration_frames, data_size / 8);
    assert_eq!(projection.virtual_len, 80 + data_size);
    assert!(reader.bytes_read < 256);
    drop(reader);
    let result = probe(&file.0, &cancel).unwrap();
    assert_eq!(result.duration_frames, data_size / 8);
}

#[test]
fn unknown_total_flac_remains_explicit_without_whole_file_scan() {
    let mut bytes = flac(&[], 0);
    let packed = (44_100u64 << 44) | (1 << 41) | (15 << 36);
    bytes[18..26].copy_from_slice(&packed.to_be_bytes());
    bytes.resize(2 * 1024 * 1024, 0);
    let file = Fixture::new(&bytes, "flac");
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    assert_eq!(
        admission::admit(&mut reader, &cancel)
            .unwrap()
            .duration_frames,
        0
    );
    assert!(reader.bytes_read < 256);
    assert_eq!(
        admission::admit_playback(&mut reader, &cancel)
            .unwrap()
            .duration_frames,
        0
    );
}
#[test]
fn native_flac_unicode_tags_and_artwork_omission() {
    let original = flac(
        &[
            "TITLE=日本語 🎵".as_bytes(),
            b"ARTIST=Example",
            b"ALBUM=Album",
            b"OTHER=omitted",
        ],
        2 * 1024 * 1024,
    );
    let file = Fixture::new(&original, "flac");
    let cancel = AtomicBool::new(false);
    let result = probe(&file.0, &cancel).unwrap();
    assert_eq!(result.title, "日本語 🎵");
    assert_eq!(result.artist, "Example");
    assert_eq!(result.album, "Album");
    assert_eq!(
        (
            result.duration_ms,
            result.sample_rate,
            result.channels,
            result.bits_per_sample
        ),
        (1000, 44_100, 2, 16)
    );
    assert_eq!(result.duration_frames, 44_100);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = admission::admit(&mut reader, &cancel).unwrap();
    assert!(reader.bytes_read < 256);
    assert!(projection.bytes.len() < 256);
    assert_eq!(fs::read(&file.0).unwrap(), original);
}
#[test]
fn native_wav_pcm_8_16_24_32_without_audio_reads() {
    for bits in [8, 16, 24, 32] {
        let original = wav(
            bits,
            &[
                (b"INAM", "Unicode 日本語\0".as_bytes()),
                (b"IART", b"Artist\0"),
                (b"IPRD", b"Album\0"),
            ],
        );
        let file = Fixture::new(&original, "wav");
        let cancel = AtomicBool::new(false);
        let result = probe(&file.0, &cancel).unwrap();
        assert_eq!(result.title, "Unicode 日本語");
        assert_eq!(result.artist, "Artist");
        assert_eq!(result.album, "Album");
        assert_eq!(
            (
                result.duration_ms,
                result.sample_rate,
                result.channels,
                result.bits_per_sample
            ),
            (1000, 48_000, 2, bits)
        );
        assert_eq!(result.duration_frames, 48_000);
        let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
        admission::admit(&mut reader, &cancel).unwrap();
        assert!(reader.bytes_read < 256);
        assert_eq!(fs::read(&file.0).unwrap(), original);
    }
}
#[test]
fn rejects_oversize_nul_utf8_and_tag_count_before_native() {
    let oversized = vec![b'x'; MAX_FIELD_BYTES + 1];
    for tag in [&oversized[..], b"TITLE=bad\0value", b"TITLE=\xff"] {
        let file = Fixture::new(&flac(&[tag], 0), "flac");
        assert!(matches!(
            probe(&file.0, &AtomicBool::new(false)),
            Err(MetadataError::Limit(_) | MetadataError::Invalid(_))
        ));
    }
    let tags = vec![b"OTHER=x".as_slice(); MAX_TAGS + 1];
    let file = Fixture::new(&flac(&tags, 0), "flac");
    assert!(matches!(
        probe(&file.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit("tag count"))
    ));
}
#[test]
fn rejects_truncated_malformed_and_non_pcm_without_changes() {
    let mut pcm = wav(16, &[]);
    pcm[20..22].copy_from_slice(&3u16.to_le_bytes());
    for original in [
        b"invalid".to_vec(),
        flac(&[b"NO_EQUALS"], 0),
        pcm,
        flac(&[], 0)[..41].to_vec(),
    ] {
        let file = Fixture::new(&original, "wav");
        assert!(probe(&file.0, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&file.0).unwrap(), original);
    }
}
#[test]
fn cancellation_precedes_open_and_legacy_header_inspection() {
    assert!(matches!(
        probe(Path::new("nonexistent.flac"), &AtomicBool::new(true)),
        Err(MetadataError::Canceled)
    ));
    let file = Fixture::new(&flac(&[], 0), "flac");
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = admission::admit(&mut reader, &cancel).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        {
            let _ = projection;
            check_cancel(&cancel)
        },
        Err(MetadataError::Canceled)
    ));
}

// Native AVIO callback fault controls are retired with the removed native
// parser. Their original source/evidence is preserved in the before snapshot.
// New technical-port cancellation controls exercise the replacement boundary.

#[test]
#[ignore = "explicit fresh-process metadata resource diagnostic"]
#[cfg(windows)]
fn resource_diagnostic() {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetCurrentProcess, GetProcessHandleCount},
    };
    fn sample() -> (usize, usize, u32) {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        counters.cb = std::mem::size_of_val(&counters) as u32;
        let mut handles = 0;
        unsafe {
            assert_ne!(
                K32GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    counters.cb
                ),
                0
            );
            assert_ne!(GetProcessHandleCount(GetCurrentProcess(), &mut handles), 0);
        }
        (counters.PrivateUsage, counters.WorkingSetSize, handles)
    }
    let file = Fixture::new(&flac(&[b"TITLE=Resource"], 2 * 1024 * 1024), "flac");
    // Warm native/OS initialization before measuring repeated retention.
    for _ in 0..20 {
        probe(&file.0, &AtomicBool::new(false)).unwrap();
    }
    let before = sample();
    let start = std::time::Instant::now();
    let mut samples = vec![before];
    for index in 0..1000 {
        probe(&file.0, &AtomicBool::new(false)).unwrap();
        if (index + 1) % 250 == 0 {
            samples.push(sample());
        }
    }
    let after = samples.last().copied().unwrap();
    assert_eq!(
        before.2, after.2,
        "owned file/event handles must return to baseline"
    );
    println!(
        "metadata_resource_diagnostic={}",
        serde_json::json!({"cycles":1000,"elapsed_ms":start.elapsed().as_secs_f64()*1000.0,"samples_private_workingset_handles":samples,"native_heap_scope":"whole-process diagnostic; no native allocator isolation or long-run acceptance"})
    );
}

#[test]
fn preflight_handle_denies_source_write_and_stale_source_is_rejected() {
    let original = flac(&[b"TITLE=Original"], 0);
    let file = Fixture::new(&original, "flac");
    let source = crate::import_source::identify(&file.0).unwrap();
    let cancel = AtomicBool::new(false);
    let reader = reader::Reader::open_source(&source, &cancel).unwrap();
    #[cfg(windows)]
    assert!(fs::OpenOptions::new().write(true).open(&file.0).is_err());
    drop(reader);
    fs::write(&file.0, flac(&[b"TITLE=Replaced with a longer tag"], 0)).unwrap();
    assert!(matches!(
        probe_source(&source, &cancel),
        Err(MetadataError::Io(_))
    ));
}
#[test]
fn repeated_legacy_metadata_inspection() {
    let file = Fixture::new(&flac(&[b"TITLE=Bounded"], 0), "flac");
    for _ in 0..100 {
        assert_eq!(
            probe(&file.0, &AtomicBool::new(false)).unwrap().title,
            "Bounded"
        );
    }
}

#[test]
fn frame_duration_does_not_roundtrip_through_milliseconds() {
    let mut bytes = flac(&[], 0);
    let packed = (44_100u64 << 44) | (1 << 41) | (15 << 36) | 44_101;
    bytes[18..26].copy_from_slice(&packed.to_be_bytes());
    let file = Fixture::new(&bytes, "flac");
    let result = probe(&file.0, &AtomicBool::new(false)).unwrap();
    assert_eq!(result.duration_ms, 1000);
    assert_eq!(result.duration_frames, 44_101);
}

#[test]
fn rejects_header_count_and_traversal_limits() {
    let mut bytes = flac(&[], 0);
    bytes.truncate(42);
    for _ in 0..MAX_CHUNKS {
        bytes.extend_from_slice(&[1, 0, 0, 0]);
    }
    let file = Fixture::new(&bytes, "flac");
    assert!(matches!(
        probe(&file.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit("FLAC block count"))
    ));
    let mut bytes = wav(16, &[]);
    bytes.truncate(36);
    for _ in 0..MAX_CHUNKS {
        bytes.extend_from_slice(b"JUNK\0\0\0\0");
    }
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    let file = Fixture::new(&bytes, "wav");
    assert!(matches!(
        probe(&file.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit("WAV chunk count"))
    ));
    let mut bytes = flac(&[], 0);
    bytes.truncate(42);
    bytes.extend_from_slice(&[129, 255, 255, 255]);
    let file = Fixture::new(&bytes, "flac");
    // Extend an owned synthetic sparse file so admission rejects traversal
    // without materializing its padding bytes.
    let file_handle = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    file_handle.set_len(MAX_HEADER_BYTES + 128).unwrap();
    drop(file_handle);
    // Three more maximum padding blocks reach the total header boundary.
    let mut handle = fs::OpenOptions::new().write(true).open(&file.0).unwrap();
    use std::io::{Seek, SeekFrom, Write};
    for offset in [
        42 + 4 + 0xff_ffffu64,
        42 + 2 * (4 + 0xff_ffffu64),
        42 + 3 * (4 + 0xff_ffffu64),
    ] {
        handle.seek(SeekFrom::Start(offset)).unwrap();
        handle.write_all(&[1, 255, 255, 255]).unwrap();
    }
    handle.seek(SeekFrom::Start(42)).unwrap();
    handle.write_all(&[1, 255, 255, 255]).unwrap();
    drop(handle);
    assert!(matches!(
        probe(&file.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit("FLAC header traversal"))
    ));
}
#[test]
fn parity_date_tags_use_release_text_not_file_times_and_preserve_inputs() {
    for (tags, expected) in [
        (&[b"DATE=2026-10-10".as_slice()][..], "2026-10-10"),
        (&[b"YEAR=1999".as_slice()][..], "1999"),
        (&[b"DATE= 2026-10-10 ".as_slice()][..], "2026-10-10"),
        (
            &[b"DATE=   ".as_slice(), b"YEAR= 1998 ".as_slice()][..],
            "1998",
        ),
        (&[b"DATE=2024;2024-02-29".as_slice()][..], "2024-02-29"),
        (&[b"DATE=2023;2023-02-29".as_slice()][..], "2023;2023-02-29"),
    ] {
        let bytes = flac(tags, 0);
        let fixture = Fixture::new(&bytes, "flac");
        let m = probe(&fixture.0, &AtomicBool::new(false)).unwrap();
        assert_eq!(m.date, expected);
        assert_eq!(fs::read(&fixture.0).unwrap(), bytes);
    }
    let bytes = wav(16, &[(b"ICRD", b"1987-06-05\0")]);
    let fixture = Fixture::new(&bytes, "wav");
    assert_eq!(
        probe(&fixture.0, &AtomicBool::new(false)).unwrap().date,
        "1987-06-05"
    );
    assert_eq!(fs::read(&fixture.0).unwrap(), bytes);
    let fixture = Fixture::new(&wav(16, &[]), "wav");
    assert_eq!(probe(&fixture.0, &AtomicBool::new(false)).unwrap().date, "");
}
#[test]
fn parity_date_field_limits_and_unicode_normalization_are_bounded() {
    for text in [
        "2026;音音音音音",
        "2026;2026-99-99",
        "0000;0000-01-01",
        "2026;2025-01-01",
    ] {
        assert_eq!(normalize_date(text.into()), text);
    }
    let tag = format!("DATE={}", "x".repeat(MAX_FIELD_BYTES));
    let fixture = Fixture::new(&flac(&[tag.as_bytes()], 0), "flac");
    assert!(matches!(
        probe(&fixture.0, &AtomicBool::new(false)),
        Err(MetadataError::Limit(_))
    ));
}

#[test]
fn parity_correction_date_aliases_preserve_both_orders_blanks_unicode_and_normalization() {
    for (tags, expected) in [
        (
            vec![b"YEAR=1999".as_slice(), b"DATE=2026-10-10".as_slice()],
            "1999",
        ),
        (
            vec![b"DATE=2026-10-10".as_slice(), b"YEAR=1999".as_slice()],
            "2026-10-10",
        ),
        (
            vec![b"yEaR=  1999  ".as_slice(), b"dAtE=2026".as_slice()],
            "1999",
        ),
        (
            vec![b"YEAR=  ".as_slice(), b"DATE=2024;2024-02-29".as_slice()],
            "2024-02-29",
        ),
        (
            vec![b"DATE=  ".as_slice(), b"YEAR= 1998 ".as_slice()],
            "1998",
        ),
        (
            vec!["YEAR= 音楽 ".as_bytes(), b"DATE=2026".as_slice()],
            "音楽",
        ),
        (
            vec![b"YEAR=2023;2023-02-29".as_slice(), b"DATE=2026".as_slice()],
            "2023;2023-02-29",
        ),
        (vec![b"YEAR= ".as_slice(), b"DATE= \t".as_slice()], ""),
    ] {
        let bytes = flac(&tags, 0);
        let fixture = Fixture::new(&bytes, "flac");
        assert_eq!(
            probe(&fixture.0, &AtomicBool::new(false)).unwrap().date,
            expected
        );
        assert_eq!(fs::read(&fixture.0).unwrap(), bytes);
    }
}

#[path = "../../dev/tests/flac_mask_proposal.rs"]
mod flac_mask_proposal;

#[path = "../../dev/tests/flac_decoder_description_proposal.rs"]
mod flac_decoder_description_proposal;

//! Final projection capacity, wire layout and existing admission limits.
use super::*;

fn admitted(source: &[u8], extension: &str) -> admission::Projection {
    let file = Fixture::new(source, extension);
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    let projection = admission::admit(&mut reader, &cancel).unwrap();
    assert_eq!(projection.bytes.capacity(), projection.bytes.len());
    assert!(projection.bytes.len() <= MAX_METADATA_BYTES);
    assert_eq!(fs::read(&file.0).unwrap(), source);
    projection
}

#[test]
fn final_flac_projection_reserves_exact_small_and_near_limit_headers() {
    let empty = admitted(&flac(&[], 0), "flac");
    assert_eq!(empty.bytes.len(), 54);
    assert_eq!(empty.bytes[..42], flac(&[], 0)[..42]);
    assert_eq!(&empty.bytes[42..], b"\x84\0\0\x08\0\0\0\0\0\0\0\0");
    assert_eq!(empty.duration_frames, 44_100);
    assert_eq!(empty.audio_len, 0);

    let tags: &[&[u8]] = &[b"TITLE=small", "ARTIST=日本語 🎵".as_bytes()];
    let tagged = admitted(&flac(tags, 11), "flac");
    assert_eq!(
        tagged.bytes.len(),
        54 + tags.iter().map(|tag| 4 + tag.len()).sum::<usize>()
    );
    assert_eq!(tagged.audio_offset, flac(tags, 11).len() as u64);

    let mut tag = b"TITLE=".to_vec();
    tag.resize(4090, b'x');
    let tags = vec![tag.as_slice(); 32];
    let near = admitted(&flac(&tags, 0), "flac");
    assert_eq!(near.bytes.len(), MAX_METADATA_BYTES - 10);
    println!(
        "final FLAC projection capacities: tiny={}, near_cap={}",
        empty.bytes.capacity(),
        near.bytes.capacity()
    );
}

#[test]
fn final_wav_projection_keeps_riff_rf64_fmt_and_info_padding() {
    // No retained INFO fields: the empty original LIST is intentionally omitted.
    let small = admitted(&wav(16, &[]), "wav");
    assert_eq!(small.bytes.len(), 44);
    assert_eq!(small.duration_frames, 48_000);
    assert_eq!(
        u32::from_le_bytes(small.bytes[4..8].try_into().unwrap()) as u64 + 8,
        small.virtual_len
    );

    let tags: &[(&[u8; 4], &[u8])] = &[(b"INAM", b"abc"), (b"IART", b"de\0")];
    let source = wav(24, tags);
    let tagged = admitted(&source, "wav");
    assert_eq!(tagged.bytes.len(), tagged.audio_offset as usize);
    assert_eq!(
        &tagged.bytes[36..],
        &source[36..tagged.audio_offset as usize]
    );
    let large = admitted(&rf64(&source, &[]), "wav");
    assert_eq!(large.bytes.len(), tagged.bytes.len() + 36);
    assert_eq!(large.duration_frames, tagged.duration_frames);
    assert_eq!(large.audio_len, tagged.audio_len);
    assert_eq!(
        u64::from_le_bytes(large.bytes[20..28].try_into().unwrap()) + 8,
        large.virtual_len
    );

    let mut odd_fmt = wav(16, &[]);
    odd_fmt[16..20].copy_from_slice(&17u32.to_le_bytes());
    odd_fmt.splice(36..36, [0, 0]);
    let size = odd_fmt.len() as u32 - 8;
    odd_fmt[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(admitted(&odd_fmt, "wav").bytes.len(), 46);
    println!(
        "final WAV projection capacities: RIFF={}, RF64={}",
        small.bytes.capacity(),
        large.bytes.capacity()
    );
}

#[test]
fn projection_sizing_preserves_over_limit_and_truncated_rejections() {
    let mut tag = b"TITLE=".to_vec();
    tag.resize(4090, b'x');
    let tags = vec![tag.as_slice(); 33];
    let file = Fixture::new(&flac(&tags, 0), "flac");
    let cancel = AtomicBool::new(false);
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    assert!(matches!(
        admission::admit(&mut reader, &cancel),
        Err(MetadataError::Limit("Vorbis comments"))
    ));
    let mut source = wav(16, &[]);
    source.pop();
    let file = Fixture::new(&source, "wav");
    let mut reader = reader::Reader::open(&file.0, &cancel).unwrap();
    assert!(matches!(
        admission::admit(&mut reader, &cancel),
        Err(MetadataError::Invalid("chunk extent"))
    ));
}

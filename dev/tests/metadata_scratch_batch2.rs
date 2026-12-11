//! Retained-field capacity and unchanged malformed/count/size refusals.
use super::*;

fn comments(tags: &[&[u8]]) -> Vec<u8> {
    let mut bytes = 0u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for tag in tags {
        bytes.extend_from_slice(&(tag.len() as u32).to_le_bytes());
        bytes.extend_from_slice(tag);
    }
    bytes
}

fn info(fields: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, value) in fields {
        bytes.extend_from_slice(*name);
        bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
        bytes.extend_from_slice(value);
        if value.len() & 1 != 0 {
            bytes.push(0);
        }
    }
    bytes
}

#[test]
fn absent_and_ignored_tags_request_no_retained_scratch_allocation() {
    let empty = comments(&[]);
    let ignored = comments(&[b"COMMENT=unused"]);
    let ignored_info = info(&[(b"XXXX", b"unused")]);
    let mut retained = Vec::new();
    crate::playback::pcm::assert_no_heap(|| {
        let mut count = 0;
        vorbis(&empty, &mut retained, &mut count, None).unwrap();
        assert_eq!(count, 0);
        vorbis(&ignored, &mut retained, &mut count, None).unwrap();
        assert_eq!(count, 1);
        let mut info_count = 0;
        riff_info(&[], &mut retained, &mut info_count).unwrap();
        riff_info(&ignored_info, &mut retained, &mut info_count).unwrap();
        assert_eq!(info_count, 1);
    });
    assert_eq!((retained.len(), retained.capacity()), (0, 0));
}

#[test]
fn retained_wire_bytes_and_capacity_stay_bounded_for_typical_and_near_cap_tags() {
    let source = comments(&[b"TITLE=small", "ARTIST=日本語 🎵".as_bytes()]);
    let mut retained = Vec::new();
    let mut count = 0;
    vorbis(&source, &mut retained, &mut count, None).unwrap();
    assert_eq!(retained, source[8..]);
    assert_eq!(retained.capacity(), 256);
    assert_eq!(count, 2);

    let mut tag = b"TITLE=".to_vec();
    tag.resize(4090, b'x');
    let source = comments(&vec![tag.as_slice(); 32]);
    retained.clear();
    count = 0;
    vorbis(&source, &mut retained, &mut count, None).unwrap();
    assert_eq!(retained, source[8..]);
    assert_eq!(retained.len(), 131008);
    assert!(retained.capacity() <= MAX_METADATA_BYTES);

    let source = info(&[(b"INAM", b"abc"), (b"IART", b"de\0")]);
    let mut retained = Vec::new();
    let mut count = 0;
    riff_info(&source, &mut retained, &mut count).unwrap();
    assert_eq!(retained, source);
    assert_eq!(retained.capacity(), 256);
    assert_eq!(count, 2);
}

#[test]
fn capped_growth_and_overflow_refusal_preserve_existing_bytes() {
    let mut retained = Vec::new();
    for additional in [1000, 60000, 60000, 9000] {
        reserve_retained(&mut retained, additional).unwrap();
        retained.resize(retained.len() + additional, 17);
        assert!(retained.capacity() <= MAX_METADATA_BYTES);
    }
    assert_eq!(retained.len(), 130000);
    let before = retained.clone();
    let capacity = retained.capacity();
    for additional in [MAX_METADATA_BYTES - retained.len() + 1, usize::MAX] {
        assert!(matches!(
            reserve_retained(&mut retained, additional),
            Err(MetadataError::Limit("tag scratch bytes"))
        ));
        assert_eq!(retained, before);
        assert_eq!(retained.capacity(), capacity);
    }
}

#[test]
fn field_count_total_and_ignored_malformed_refusals_are_unchanged() {
    let mut retained = Vec::new();
    let mut count = 0;
    for source in [comments(&[b"COMMENT=\xff"]), comments(&[b"COMMENT=bad\0"])] {
        assert!(matches!(
            vorbis(&source, &mut retained, &mut count, None),
            Err(MetadataError::Invalid(_))
        ));
        assert_eq!(retained.capacity(), 0);
    }
    let source = comments(&vec![b"COMMENT=unused".as_slice(); MAX_TAGS + 1]);
    assert!(matches!(
        vorbis(&source, &mut retained, &mut count, None),
        Err(MetadataError::Limit("tag count"))
    ));
    let source = comments(&[&vec![b'x'; MAX_FIELD_BYTES + 1]]);
    assert!(matches!(
        vorbis(&source, &mut retained, &mut count, None),
        Err(MetadataError::Limit("tag field"))
    ));

    let mut tag = b"TITLE=".to_vec();
    tag.resize(4090, b'x');
    let source = comments(&vec![tag.as_slice(); 33]);
    assert!(matches!(
        vorbis(&source, &mut retained, &mut count, None),
        Err(MetadataError::Limit("tag total"))
    ));
    assert!(retained.capacity() <= MAX_METADATA_BYTES);

    let mut retained = Vec::new();
    let mut count = 0;
    let source = info(&[(b"XXXX", b"\xff")]);
    assert!(matches!(
        riff_info(&source, &mut retained, &mut count),
        Err(MetadataError::Invalid("tag UTF-8"))
    ));
    assert_eq!(retained.capacity(), 0);
    count = 0;
    let source = info(&vec![(b"XXXX", b"".as_slice()); MAX_TAGS + 1]);
    assert!(matches!(
        riff_info(&source, &mut retained, &mut count),
        Err(MetadataError::Limit("INFO tag count"))
    ));
    count = 0;
    let value = vec![b'x'; MAX_FIELD_BYTES];
    let source = info(&vec![(b"INAM", value.as_slice()); 32]);
    assert!(matches!(
        riff_info(&source, &mut retained, &mut count),
        Err(MetadataError::Limit("INFO tag total"))
    ));
    assert!(retained.capacity() <= MAX_METADATA_BYTES);
}

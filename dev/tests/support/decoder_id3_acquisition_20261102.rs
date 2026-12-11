// SPDX-License-Identifier: GPL-3.0-only
//! Leaf controls; D registers this module alongside `id3_acquisition` after API freeze.
//! Body fixtures have real text frames. Header-only extent controls deliberately
//! make no claim to validate an opaque metadata body or actual audio decoding.
use super::id3_acquisition::*;

fn header(major: u8, revision: u8, flags: u8, body: u32) -> [u8; 10] {
    assert!(body <= 0x0fff_ffff);
    let mut h = [b'I', b'D', b'3', major, revision, flags, 0, 0, 0, 0];
    for i in 0..4 {
        h[9 - i] = ((body >> (i * 7)) & 127) as u8;
    }
    h
}

fn footer(h: [u8; 10]) -> [u8; 10] {
    let mut f = h;
    f[..3].copy_from_slice(b"3DI");
    f
}

fn verified(h: &[u8], length: u64) -> Id3Envelope {
    match parse_header(h, length).unwrap() {
        Acquisition::Verified(value) => value,
        Acquisition::FooterRequired(_) => panic!("unexpected pending footer"),
    }
}

fn pending(h: &[u8], length: u64) -> PendingFooter {
    match parse_header(h, length).unwrap() {
        Acquisition::FooterRequired(value) => value,
        Acquisition::Verified(_) => panic!("footer authentication was bypassed"),
    }
}

// v2.4 TIT2, synchsafe payload length 2, zero flags, ISO-8859-1 text "A".
// There are no padding bytes; the zero encoding byte belongs to the frame.
const FRAME_24: [u8; 12] = *b"TIT2\0\0\0\x02\0\0\0A";
const ADTS_HEADER: [u8; 7] = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];

#[test]
fn every_compatible_revision_is_major_specific_and_ff_stays_unsupported() {
    for major in [2, 3, 4] {
        for revision in 0..=254 {
            let h = header(major, revision, 0, 12);
            let envelope = verified(&h, 29);
            assert_eq!(envelope.original_header(), h);
            assert_eq!(envelope.original_footer(), None);
            assert_eq!(envelope.footer_offset(), None);
            assert_eq!(envelope.body_bytes(), 12);
            assert_eq!(envelope.audio_start(), 22);
            assert_eq!(envelope.original_length(), 29);
        }
        let error = parse_header(&header(major, 255, 0, 12), 29).unwrap_err();
        assert_eq!(error, Error::UnsupportedRevision(255));
        assert_eq!(error.class(), Class::Unsupported);
    }
    for major in [0, 1, 5, 128, 254, 255] {
        let error = parse_header(&header(major, 0, 0, 12), 29).unwrap_err();
        assert_eq!(error, Error::UnsupportedVersion(major));
        assert_eq!(error.class(), Class::Unsupported);
    }
}

#[test]
fn all_major_specific_flags_and_reserved_bits_keep_their_classification() {
    for (major, allowed) in [(2, 0xc0), (3, 0xe0), (4, 0xf0)] {
        for flags in 0..=255 {
            let h = header(major, 1, flags, 12);
            let outcome = parse_header(&h, 39);
            if flags & !allowed != 0 {
                assert_eq!(outcome, Err(Error::ReservedFlags));
                assert_eq!(outcome.unwrap_err().class(), Class::Malformed);
            } else if major == 4 && flags & 0x10 != 0 {
                assert!(matches!(outcome, Ok(Acquisition::FooterRequired(_))));
            } else {
                assert!(matches!(outcome, Ok(Acquisition::Verified(_))));
            }
        }
    }
}

#[test]
fn short_borrowed_headers_bad_magic_and_synchsafe_errors_preserve_mp3_classes() {
    for actual in 0..10 {
        assert_eq!(
            parse_header(&[0; 10][..actual], 100),
            Err(Error::ShortHeader {
                required: 10,
                actual
            })
        );
    }
    assert_eq!(parse_header(&[0; 10], 100), Err(Error::BadMagic));
    for major in [2, 3, 4] {
        for index in 6..10 {
            for byte in 128..=255 {
                let mut h = header(major, 1, 0, 12);
                h[index] = byte;
                let error = parse_header(&h, u64::MAX).unwrap_err();
                assert_eq!(error, Error::UnsupportedSynchsafeSize);
                assert_eq!(error.class(), Class::Unsupported);
            }
        }
    }
}

#[test]
fn extent_boundaries_include_separate_footer_and_never_require_audio_bytes() {
    for body in [0, 1, 12, 127, 128, 262144, 262145, 16777216, 0x0fff_ffff] {
        for major in [2, 3, 4] {
            let h = header(major, 1, 0, body);
            let end = u64::from(body) + 10;
            assert_eq!(parse_header(&h, end - 1), Err(Error::PhysicalExtent));
            assert_eq!(verified(&h, end).audio_start(), end);
        }
        // Envelope-only control: no metadata-body validity claim for this size.
        let h = header(4, 1, 0x10, body);
        let end = u64::from(body) + 20;
        assert_eq!(parse_header(&h, end - 1), Err(Error::PhysicalExtent));
        let p = pending(&h, end);
        assert_eq!(p.footer_offset(), end - 10);
        assert_eq!(p.required_bytes(), 10);
        assert_eq!(p.original_header(), h);
        assert_eq!(p.original_length(), end);
        assert_eq!(p.body_bytes(), body);
    }
}

#[test]
fn real_text_frame_footer_witness_uses_two_disjoint_control_reads() {
    for revision in [0, 1, 127, 254] {
        let h = header(4, revision, 0x10, FRAME_24.len() as u32);
        let f = footer(h);
        let mut bytes = Vec::from(h);
        bytes.extend_from_slice(&FRAME_24);
        bytes.extend_from_slice(&f);
        bytes.extend_from_slice(&ADTS_HEADER);
        assert_eq!(&bytes[10..22], &FRAME_24);
        let p = pending(&bytes[..10], bytes.len() as u64);
        assert_eq!(p.footer_offset(), 22);
        let envelope = verify_footer(p, &bytes[22..32]).unwrap();
        assert_eq!(envelope.original_header(), h);
        assert_eq!(envelope.original_footer(), Some(f));
        assert_eq!(envelope.footer_offset(), Some(22));
        assert_eq!(envelope.audio_start(), 32);
        assert_eq!(envelope.view().physical_range(0, 7), Ok(32));
        assert_eq!(&bytes[32..39], &ADTS_HEADER);
        assert_eq!(10 + p.required_bytes() + ADTS_HEADER.len(), 27);
    }
}

#[test]
fn all_footer_byte_corruptions_fail_and_no_short_footer_publishes_an_envelope() {
    let h = header(4, 1, 0x10, FRAME_24.len() as u32);
    let f = footer(h);
    let p = pending(&h, 39);
    for actual in 0..10 {
        assert_eq!(
            verify_footer(p, &f[..actual]),
            Err(Error::ShortFooter {
                required: 10,
                actual
            })
        );
    }
    for index in 0..10 {
        for difference in 1..=255 {
            let mut changed = f;
            changed[index] ^= difference;
            let error = verify_footer(p, &changed).unwrap_err();
            assert_eq!(error.class(), Class::Malformed);
            if index < 3 {
                assert_eq!(error, Error::BadFooterMagic);
            } else {
                assert_eq!(error, Error::FooterMismatch { byte_index: index });
            }
        }
    }
    assert!(verify_footer(p, &h).is_err());
}

#[test]
fn borrowed_input_is_copied_into_fixed_authenticated_facts() {
    let mut h = header(4, 1, 0x10, FRAME_24.len() as u32);
    let original = h;
    let p = pending(&h, 39);
    h.fill(0);
    assert_eq!(p.original_header(), original);
    let mut f = footer(original);
    let envelope = verify_footer(p, &f).unwrap();
    f.fill(0);
    assert_eq!(envelope.original_header(), original);
    assert_eq!(envelope.original_footer(), Some(footer(original)));
    let mut oversized_header = Vec::from(original);
    oversized_header.extend_from_slice(&[255; 32]);
    assert_eq!(pending(&oversized_header, 39), p);
    let mut oversized_footer = Vec::from(footer(original));
    oversized_footer.extend_from_slice(&[255; 32]);
    assert_eq!(verify_footer(p, &oversized_footer), Ok(envelope));
}

#[test]
fn verified_views_check_original_eof_overflow_and_translate_once() {
    let h = header(4, 1, 0x10, FRAME_24.len() as u32);
    let envelope = verify_footer(pending(&h, 51), &footer(h)).unwrap();
    let view = envelope.view();
    assert_eq!(view.audio_start(), 32);
    assert_eq!(view.original_length(), 51);
    assert_eq!(view.logical_length(), 19);
    for logical in 0..=20 {
        for count in 0..=20 {
            assert_eq!(
                view.physical_range(logical, count),
                if logical + count as u64 <= 19 {
                    Ok(32 + logical)
                } else {
                    Err(Error::PhysicalExtent)
                }
            );
        }
    }
    assert_eq!(view.physical_range(19, 0), Ok(51));
    assert_eq!(view.physical_range(u64::MAX, 1), Err(Error::PhysicalExtent));
    assert_eq!(
        view.physical_range(1, usize::MAX),
        Err(Error::PhysicalExtent)
    );
    let raw = SourceView::raw(u64::MAX);
    assert_eq!(raw.audio_start(), 0);
    assert_eq!(raw.physical_range(u64::MAX, 0), Ok(u64::MAX));
    assert_eq!(raw.physical_range(u64::MAX, 1), Err(Error::PhysicalExtent));
}

#[test]
fn short_raw_sources_are_a_caller_choice_without_forced_id3_acquisition() {
    // Grammar APIs do no I/O; the caller can select raw before requesting ID3.
    for length in 0..10 {
        let raw = SourceView::raw(length);
        assert_eq!(raw.logical_length(), length);
        assert_eq!(raw.physical_range(0, length as usize), Ok(0));
    }
}

#[test]
fn preserved_source_conflict_and_incomplete_errors_remain_distinct() {
    for error in [
        Error::ConflictingRead {
            physical_offset: 22,
        },
        Error::IncompleteObservation {
            covered: 0,
            required: 0x7ffffff,
        },
    ] {
        assert_eq!(error.class(), Class::SourceChanged);
    }
}

#[test]
fn combined_faults_preserve_existing_header_error_precedence() {
    let mut h = header(5, 255, 1, 12);
    h[6] = 128;
    assert_eq!(parse_header(&h, 0), Err(Error::UnsupportedVersion(5)));
    h[3] = 4;
    assert_eq!(parse_header(&h, 0), Err(Error::UnsupportedRevision(255)));
    h[4] = 1;
    assert_eq!(parse_header(&h, 0), Err(Error::UnsupportedSynchsafeSize));
    h[6] = 0;
    assert_eq!(parse_header(&h, 0), Err(Error::ReservedFlags));
    h[5] = 0x10;
    assert_eq!(parse_header(&h, 0), Err(Error::PhysicalExtent));
    h[0] = b'X';
    assert_eq!(parse_header(&h, 0), Err(Error::BadMagic));
    assert_eq!(
        parse_header(&h[..9], 0),
        Err(Error::ShortHeader {
            required: 10,
            actual: 9
        })
    );
}

#[test]
fn partial_footer_must_be_completed_and_original_facts_remain_distinct() {
    let h = header(4, 1, 0x10, FRAME_24.len() as u32);
    let f = footer(h);
    let p = pending(&h, 39);
    let complete = verify_footer(p, &f).unwrap();
    for split in 0..10 {
        assert!(matches!(
            verify_footer(p, &f[..split]),
            Err(Error::ShortFooter { .. })
        ));
        let mut acquired = [0; 10];
        acquired[..split].copy_from_slice(&f[..split]);
        acquired[split..].copy_from_slice(&f[split..]);
        assert_eq!(verify_footer(p, &acquired), Ok(complete));
    }
    assert_ne!(verify_footer(pending(&h, 40), &f).unwrap(), complete);
    let revised = header(4, 2, 0x10, FRAME_24.len() as u32);
    assert_ne!(
        verify_footer(pending(&revised, 39), &footer(revised)).unwrap(),
        complete
    );
}

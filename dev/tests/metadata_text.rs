use super::*;
#[path = "metadata_text_review_repairs.rs"]
mod review_repairs;
use crate::{import_source, test_support::Sandbox};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}
fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut b = id.to_vec();
    b.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    b.extend(payload);
    if payload.len() % 2 == 1 {
        b.push(0);
    }
    b
}
fn id3(v: u8, fields: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, value) in fields {
        body.extend(id.as_bytes());
        if v == 2 {
            body.extend_from_slice(&(value.len() as u32).to_be_bytes()[1..]);
        } else {
            body.extend_from_slice(&if v == 4 {
                sync(value.len())
            } else {
                (value.len() as u32).to_be_bytes()
            });
            body.extend([0, 0]);
        }
        body.extend_from_slice(value);
    }
    let mut b = vec![b'I', b'D', b'3', v, 0, 0];
    b.extend(sync(body.len()));
    b.extend(body);
    b
}
fn info(fields: &[(&[u8; 4], &str)]) -> Vec<u8> {
    let mut b = b"INFO".to_vec();
    for (k, v) in fields {
        let mut v = v.as_bytes().to_vec();
        v.push(0);
        b.extend(chunk(k, &v));
    }
    chunk(b"LIST", &b)
}
fn wav(rf: bool, tags: &[u8]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    if rf {
        body.extend(chunk(b"ds64", &[0; 28]));
    }
    let fmt = [1, 0, 1, 0, 0x44, 0xac, 0, 0, 0x88, 0x58, 1, 0, 2, 0, 16, 0];
    body.extend(chunk(b"fmt ", &fmt));
    body.extend(tags);
    body.extend(chunk(b"data", &[0; 32]));
    let mut b = if rf {
        b"RF64".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    b.extend_from_slice(&(if rf { u32::MAX } else { body.len() as u32 }).to_le_bytes());
    b.extend(body);
    if rf {
        let size = (b.len() - 8) as u64;
        b[20..28].copy_from_slice(&size.to_le_bytes());
        b[28..36].copy_from_slice(&32u64.to_le_bytes());
        b[36..44].copy_from_slice(&16u64.to_le_bytes());
        let p = b.len() - 36;
        b[p..p + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    b
}
fn flac(items: &[&str], picture: usize) -> Vec<u8> {
    let mut b = b"fLaC\0\0\0\x22".to_vec();
    let mut stream = [0; 34];
    stream[..4].copy_from_slice(&[0, 16, 0, 16]);
    stream[10..18].copy_from_slice(&((44100u64 << 44) | (15 << 36) | 16).to_be_bytes());
    b.extend(stream);
    let mut c = vec![0, 0, 0, 0];
    c.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for item in items {
        c.extend_from_slice(&(item.len() as u32).to_le_bytes());
        c.extend(item.as_bytes());
    }
    b.push(if picture == 0 { 132 } else { 4 });
    b.extend_from_slice(&(c.len() as u32).to_be_bytes()[1..]);
    b.extend(c);
    if picture > 0 {
        b.push(134);
        b.extend_from_slice(&(picture as u32).to_be_bytes()[1..]);
        b.resize(b.len() + picture, 255);
    }
    b
}
fn fixture(bytes: &[u8]) -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new("metadata-text-fixture");
    let path = sandbox.paths.root().join("synthetic-雪.bin");
    std::fs::write(&path, bytes).unwrap();
    (sandbox, path)
}
fn outcome(bytes: &[u8], mapping: &Mapping) -> ReadOutcome {
    let (_sandbox, p) = fixture(bytes);
    let source = import_source::identify(&p).unwrap();
    read_source(&source, mapping, &AtomicBool::new(false))
}
fn complete(bytes: &[u8]) -> Snapshot {
    match outcome(bytes, &Mapping::defaults(7).unwrap()) {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        x => panic!("expected complete: {x:?}"),
    }
}
fn values(s: &Snapshot, id: FieldId) -> Vec<&str> {
    s.field(id).values.iter().map(|v| v.text.as_str()).collect()
}

#[test]
fn metadata_text_native_vorbis_order_and_literals() {
    let s = complete(&flac(
        &[
            "TITLE=  雪  ",
            "ARTIST=AC/DC",
            "artist=雪",
            "ARTIST=雪",
            "ARTISTS=Different",
            "YEAR=2001",
            "DATE=2002-03",
            "ALBUMARTIST=Group",
            "ALBUM ARTIST=Lower",
            "ORIGINALARTIST=Original",
        ],
        0,
    ));
    assert_eq!(values(&s, FieldId::Title), ["  雪  "]);
    assert_eq!(values(&s, FieldId::Artist), ["AC/DC", "雪", "雪"]);
    assert_eq!(values(&s, FieldId::Date), ["2001"]);
    assert!(
        s.field(FieldId::Date).values[0]
            .warnings
            .contains(&ValueWarning::ScalarConflict)
    );
    assert_eq!(values(&s, FieldId::AlbumArtist), ["Group"]);
    assert_eq!(values(&s, FieldId::OriginalArtist), ["Original"]);
    assert_eq!(s.fields().len(), 12);
    assert_eq!(s.mapping_revision(), 7);
    assert_eq!(s.adapter_id(), ADAPTER_ID);
    assert!(s.retained_capacity_bytes() > 0);
}
#[test]
fn metadata_text_id3_versions_and_custom_priority() {
    for (v, id, body) in [
        (2, "TP1", b"\0AC/DC; Artist+Name".as_slice()),
        (3, "TPE1", b"\0AC/DC; Artist+Name"),
        (4, "TPE1", "\x03AC/DC\0雪\0雪".as_bytes()),
    ] {
        let s = complete(&wav(false, &chunk(b"id3 ", &id3(v, &[(id, body)]))));
        assert_eq!(s.field(FieldId::Artist).values[0].id3_version, Some(v));
        assert_eq!(s.field(FieldId::Artist).values[0].selector.key(), "TPE1");
        assert_eq!(
            values(&s, FieldId::Artist),
            if v == 4 {
                vec!["AC/DC", "雪", "雪"]
            } else {
                vec!["AC/DC; Artist+Name"]
            }
        );
    }
    let tag = id3(
        4,
        &[
            ("TPE1", b"\x03Standard"),
            ("TXXX", b"\x03ARTIST:ALT\0Custom\0Second"),
        ],
    );
    let m = Mapping::new(
        8,
        vec![
            Selector::new(Family::Id3v2, "TXXX", Some("ARTIST:ALT")).unwrap(),
            Selector::new(Family::Id3v2, "TP1", None).unwrap(),
        ],
    )
    .unwrap();
    let ReadOutcome::Complete { snapshot, .. } = outcome(&wav(false, &chunk(b"ID3 ", &tag)), &m)
    else {
        panic!()
    };
    assert_eq!(values(&snapshot, FieldId::Artist), ["Custom", "Second"]);
    let wrong = Mapping::new(
        9,
        vec![Selector::new(Family::Id3v2, "TXXX", Some("artist:alt")).unwrap()],
    )
    .unwrap();
    let ReadOutcome::Complete { snapshot, .. } =
        outcome(&wav(false, &chunk(b"ID3 ", &tag)), &wrong)
    else {
        panic!()
    };
    assert!(values(&snapshot, FieldId::Artist).is_empty());
}
#[test]
fn metadata_text_wav_rf64_family_empty_and_conflict() {
    for rf in [false, true] {
        for artist in ["\u{2003}", "ID3 Artist"] {
            let mut text = vec![3];
            text.extend(artist.as_bytes());
            let tag = id3(4, &[("TPE1", &text), ("TRCK", b"\x0303/12")]);
            let tags = [
                info(&[(b"IART", "INFO Artist"), (b"IFRM", "99"), (b"INAM", "雪")]),
                chunk(b"id3 ", &tag),
            ]
            .concat();
            let s = complete(&wav(rf, &tags));
            assert_eq!(
                values(&s, FieldId::Artist),
                [if artist.trim().is_empty() {
                    "INFO Artist"
                } else {
                    artist
                }]
            );
            assert_eq!(values(&s, FieldId::Title), ["雪"]);
            assert_eq!(values(&s, FieldId::TrackTotal), ["12"]);
            assert_eq!(
                s.field(FieldId::TrackNumber).values[0].typed,
                Some(TypedValue::Number(3))
            );
        }
    }
}
#[test]
fn metadata_text_dates_numbers_and_no_joined_date_workaround() {
    let s = complete(&flac(
        &[
            "DATE=2024-02-29",
            "TRACKNUMBER=03/12",
            "TRACKTOTAL=13",
            "DISCNUMBER=A1",
            "DISCTOTAL=2",
            "GENRE=Rock/Pop;Other",
        ],
        0,
    ));
    assert_eq!(
        s.field(FieldId::Date).values[0].typed,
        Some(TypedValue::Date(CalendarDate {
            year: 2024,
            month: Some(2),
            day: Some(29)
        }))
    );
    assert_eq!(values(&s, FieldId::TrackNumber), ["03/12"]);
    assert_eq!(values(&s, FieldId::TrackTotal), ["13"]);
    assert!(
        s.field(FieldId::TrackTotal).values[0]
            .warnings
            .contains(&ValueWarning::ConflictingTotal)
    );
    assert_eq!(s.field(FieldId::DiscNumber).values[0].typed, None);
    assert_eq!(values(&s, FieldId::Genre), ["Rock/Pop;Other"]);
    for date in [
        "2023-02-29",
        "2024-13",
        "2024;2024-01-01",
        "0000",
        "2024-01-01T10:30",
    ] {
        let tag = format!("DATE={date}");
        let s = complete(&flac(&[&tag], 0));
        assert_eq!(values(&s, FieldId::Date), [date]);
        assert_eq!(s.field(FieldId::Date).values[0].typed, None);
    }
    for number in ["0", "A1", "1/0", "1/2/3", "4294967296", "9/2"] {
        let tag = format!("TRACKNUMBER={number}");
        let s = complete(&flac(&[&tag], 0));
        assert_eq!(s.field(FieldId::TrackNumber).values[0].typed, None);
    }
    let s = complete(&flac(&["TRACKNUMBER=9", "TRACKTOTAL=2"], 0));
    assert_eq!(s.field(FieldId::TrackNumber).values[0].typed, None);
    let s = complete(&wav(
        false,
        &chunk(
            b"id3 ",
            &id3(3, &[("TYER", b"\x002024"), ("TDAT", b"\x002209")]),
        ),
    ));
    assert_eq!(values(&s, FieldId::Date), ["2024"]);
}
#[test]
fn metadata_text_complete_empty_is_only_removal_outcome() {
    let s = complete(&flac(&[], 0));
    assert!(s.fields().iter().all(|f| f.values.is_empty()));
    let mut tag = id3(4, &[]);
    tag[9] = 3;
    tag.extend(b"TPE");
    assert!(matches!(
        outcome(
            &wav(false, &chunk(b"id3 ", &tag)),
            &Mapping::defaults(1).unwrap()
        ),
        ReadOutcome::Failed {
            failure: ReadFailure::Malformed(_),
            ..
        }
    ));
    let mut tag = id3(4, &[("TPE1", b"\x03Artist")]);
    tag[19] = 8;
    assert!(matches!(
        outcome(
            &wav(false, &chunk(b"id3 ", &tag)),
            &Mapping::defaults(1).unwrap()
        ),
        ReadOutcome::Partial { .. }
    ));
    let mut tag = id3(4, &[("TPE1", b"\x03Artist")]);
    tag[5] = 0x80;
    assert!(matches!(
        outcome(
            &wav(false, &chunk(b"id3 ", &tag)),
            &Mapping::defaults(1).unwrap()
        ),
        ReadOutcome::Partial { .. }
    ));
}
#[test]
fn metadata_text_malformed_and_duplicate_are_not_empty() {
    let m = Mapping::defaults(1).unwrap();
    let malformed = id3(4, &[("TPE1", &[3, 255])]);
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &malformed)), &m),
        ReadOutcome::Failed { .. }
    ));
    let duplicate = id3(4, &[("TPE1", b"\x03First"), ("TPE1", b"\x03Second")]);
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &duplicate)), &m),
        ReadOutcome::Partial { .. }
    ));
    let duplicate = id3(
        4,
        &[
            ("TXXX", b"\x03ARTIST\0First"),
            ("TXXX", b"\x03ARTIST\0Second"),
        ],
    );
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &duplicate)), &m),
        ReadOutcome::Partial { .. }
    ));
    let mut broken = flac(&["TITLE=Fine"], 0);
    broken.pop();
    assert!(matches!(outcome(&broken, &m), ReadOutcome::Failed { .. }));
    assert!(matches!(
        outcome(&flac(&["TITLE"], 0), &m),
        ReadOutcome::Failed { .. }
    ));
    let tags = chunk(
        b"LIST",
        &[b"INFO".as_slice(), &chunk(b"IART", b"A\0hidden\0")].concat(),
    );
    assert!(matches!(
        outcome(&wav(false, &tags), &m),
        ReadOutcome::Failed { .. }
    ));
    let tags = chunk(
        b"LIST",
        &[b"INFO".as_slice(), &chunk(b"IART", b"\xe9\0")].concat(),
    );
    assert!(matches!(
        outcome(&wav(false, &tags), &m),
        ReadOutcome::Failed { .. }
    ));
}
#[test]
fn metadata_text_cover_skips_and_limits() {
    let m = Mapping::defaults(1).unwrap();
    let b = flac(
        &["ARTIST=Text", "METADATA_BLOCK_PICTURE=!!!", "COVERART=!!!"],
        1_000_000,
    );
    let ReadOutcome::Complete { stats, .. } = outcome(&b, &m) else {
        panic!()
    };
    assert!(stats.source_bytes_requested < 1024);
    assert!(stats.view_bytes < 1024);
    let tag = id3(4, &[("APIC", &vec![255; 100_000]), ("TPE1", b"\x03Text")]);
    let b = wav(false, &chunk(b"id3 ", &tag));
    let ReadOutcome::Complete { snapshot, stats } = outcome(&b, &m) else {
        panic!()
    };
    assert_eq!(values(&snapshot, FieldId::Artist), ["Text"]);
    assert!(stats.source_bytes_requested < 1024);
    let large = format!("TITLE={}", "x".repeat(4097));
    assert!(matches!(
        outcome(&flac(&[&large], 0), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let all = vec!["ARTIST=x"; 129];
    assert!(matches!(
        outcome(&flac(&all, 0), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let all = vec!["ARTIST=x"; 33];
    assert!(matches!(
        outcome(&flac(&all, 0), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let all = (0..13)
        .map(|i| format!("ARTIST={}{}", i, "x".repeat(4000)))
        .collect::<Vec<_>>();
    let refs = all.iter().map(String::as_str).collect::<Vec<_>>();
    assert!(matches!(
        outcome(&flac(&refs, 0), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
}
#[test]
fn metadata_text_mapping_validation() {
    assert_eq!(
        Selector::new(Family::Id3v2, "TP1", None).unwrap(),
        Selector::new(Family::Id3v2, "TPE1", None).unwrap()
    );
    assert_eq!(
        Selector::new(Family::Vorbis, "artist", None).unwrap(),
        Selector::new(Family::Vorbis, "ARTIST", None).unwrap()
    );
    for (family, key, desc) in [
        (Family::Id3v2, "tpe1", None),
        (Family::Id3v2, "TXXX", None),
        (Family::Vorbis, "ARTIST", Some("x")),
        (Family::Vorbis, "COVERART", None),
        (Family::RiffInfo, "IART", Some("x")),
    ] {
        assert!(Selector::new(family, key, desc).is_err());
    }
    assert!(Mapping::defaults(0).is_err());
    assert!(
        Mapping::new(
            1,
            vec![
                Selector::new(Family::Id3v2, "TP1", None).unwrap(),
                Selector::new(Family::Id3v2, "TPE1", None).unwrap()
            ]
        )
        .is_err()
    );
    let m = Mapping::new(1, vec![]).unwrap();
    let ReadOutcome::Complete { snapshot, .. } = outcome(&flac(&["ARTIST=Not selected"], 0), &m)
    else {
        panic!()
    };
    assert!(values(&snapshot, FieldId::Artist).is_empty());
}
#[test]
fn metadata_text_cancellation_and_changed_source_preserve_input() {
    let bytes = flac(&["ARTIST=Text"], 0);
    let (_sandbox, p) = fixture(&bytes);
    let source = import_source::identify(&p).unwrap();
    let m = Mapping::defaults(1).unwrap();
    assert!(matches!(
        read_source(&source, &m, &AtomicBool::new(true)),
        ReadOutcome::Failed {
            failure: ReadFailure::Canceled,
            ..
        }
    ));
    assert_eq!(std::fs::read(&p).unwrap(), bytes);
    std::fs::write(&p, b"changed disposable source").unwrap();
    assert!(matches!(
        read_source(&source, &m, &AtomicBool::new(false)),
        ReadOutcome::Failed {
            failure: ReadFailure::IoOrSourceChanged,
            ..
        }
    ));
}
#[test]
fn metadata_text_technical_probe_stays_separate() {
    for rf in [false, true] {
        let b = wav(rf, &info(&[(b"IART", "Artist"), (b"INAM", "Title")]));
        let (_sandbox, p) = fixture(&b);
        let source = import_source::identify(&p).unwrap();
        let cancel = AtomicBool::new(false);
        let old = crate::metadata::probe_source(&source, &cancel).unwrap();
        let ReadOutcome::Complete { snapshot, .. } =
            read_source(&source, &Mapping::defaults(1).unwrap(), &cancel)
        else {
            panic!()
        };
        assert_eq!(old.artist, values(&snapshot, FieldId::Artist)[0]);
        assert_eq!(old.sample_rate, 44100);
        assert_eq!(old.duration_frames, 16);
        assert_eq!(std::fs::read(p).unwrap(), b);
    }
}

#[test]
fn metadata_text_every_container_truncation_refuses_replacement() {
    let mapping = Mapping::defaults(1).unwrap();
    for bytes in [
        flac(&["TITLE=Text", "ARTIST=雪"], 0),
        wav(false, &chunk(b"id3 ", &id3(4, &[("TPE1", b"\x03Artist")]))),
        wav(true, &info(&[(b"IART", "Artist")])),
    ] {
        for length in 0..bytes.len() {
            assert!(
                !matches!(
                    outcome(&bytes[..length], &mapping),
                    ReadOutcome::Complete { .. }
                ),
                "accepted truncation {length}/{}",
                bytes.len()
            );
        }
    }
}

#[test]
fn metadata_text_rf64_table_and_info_native_duplicates() {
    let tags = info(&[(b"IART", "First"), (b"IART", "Second"), (b"IART", "Second")]);
    let mut b = wav(true, &tags);
    // Add a ds64 table entry resolving a sentinel LIST size. Original extents
    // are kept; only the synthetic disposable container is changed.
    let list = b.windows(4).position(|w| w == b"LIST").unwrap();
    let size = u32::from_le_bytes(b[list + 4..list + 8].try_into().unwrap());
    b[list + 4..list + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    b[16..20].copy_from_slice(&40u32.to_le_bytes());
    b[44..48].copy_from_slice(&1u32.to_le_bytes());
    let entry = [b"LIST".as_slice(), &u64::from(size).to_le_bytes()].concat();
    b.splice(48..48, entry);
    let len = (b.len() - 8) as u64;
    b[20..28].copy_from_slice(&len.to_le_bytes());
    let snapshot = complete(&b);
    assert_eq!(
        values(&snapshot, FieldId::Artist),
        ["First", "Second", "Second"]
    );
    let len = b.len();
    b[len - 1..].copy_from_slice(&[255]); // source audio is irrelevant to text reading
    assert!(matches!(
        outcome(&b, &Mapping::defaults(1).unwrap()),
        ReadOutcome::Complete { .. }
    ));
    b[44..48].copy_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        outcome(&b, &Mapping::defaults(1).unwrap()),
        ReadOutcome::Failed { .. }
    ));
}

#[test]
fn metadata_text_budget_and_cancellation_phase_fences() {
    let m = Mapping::defaults(1).unwrap();
    let huge_cover = format!("METADATA_BLOCK_PICTURE={}", "A".repeat(128 * 1024));
    assert!(matches!(
        outcome(&flac(&[&huge_cover], 0), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let tag = id3(4, &[("TPE1", b"\x03Artist")]);
    let mut invalid = tag.clone();
    invalid[14] |= 128;
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &invalid)), &m),
        ReadOutcome::Failed { .. }
    ));
    let b = wav(false, &chunk(b"id3 ", &tag));
    let (_sandbox, p) = fixture(&b);
    let source = import_source::identify(&p).unwrap();
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open_source(&source, &cancel).unwrap();
    let view = framing::view(&mut reader, &cancel).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        parser::parse(view, &cancel),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(std::fs::read(&p).unwrap(), b);
}

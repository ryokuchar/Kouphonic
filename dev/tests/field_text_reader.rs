use super::*;
use crate::library_fields::{FieldId, FieldSnapshot, NativeSelector};
use crate::metadata::text::{TypedValue, ValueWarning};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new(b: &[u8]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(
            option_env!("KOUPHONIC_FIELD_TEST_PROJECT").unwrap_or(env!("CARGO_MANIFEST_DIR")),
        )
        .join("local-private/verification/tests/field-text-fixtures");
        std::fs::create_dir_all(&root).unwrap();
        let p = root.join(format!(
            "generated-{}-{}-雪.bin",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .unwrap();
        f.write_all(b).unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn outcome(b: &[u8], m: &FieldRegistry) -> FieldReadOutcome {
    let f = Fixture::new(b);
    read_fields(
        &crate::import_source::identify(&f.0).unwrap(),
        m,
        &AtomicBool::new(false),
    )
}
fn complete_with(b: &[u8], m: &FieldRegistry) -> FieldSnapshot {
    match outcome(b, m) {
        FieldReadOutcome::Complete { snapshot, .. } => {
            snapshot.validate().unwrap();
            snapshot
        }
        o => panic!("expected complete: {o:?}"),
    }
}
fn complete(b: &[u8]) -> FieldSnapshot {
    complete_with(b, &FieldRegistry::default())
}
fn field(s: &FieldSnapshot, id: FieldId) -> &crate::library_fields::SelectedField {
    s.fields.iter().find(|f| f.id == id).unwrap()
}
fn texts(s: &FieldSnapshot, id: FieldId) -> Vec<&str> {
    field(s, id)
        .values
        .iter()
        .map(|v| v.text.as_str())
        .collect()
}
fn typed(s: &FieldSnapshot, id: FieldId) -> Option<TypedValue> {
    field(s, id).values.first().and_then(|v| v.typed.clone())
}
fn selectors(m: &mut FieldRegistry, id: FieldId, family: NativeFamily, selectors: Vec<NativeSelector>) {
    let field = m.fields.iter_mut().find(|f| f.id == id).unwrap();
    field.selectors[family.index()] = selectors.into_iter()
        .map(|selector| selector.normalized(family, field.value_kind()).unwrap()).collect();
}
fn text(k: &str) -> NativeSelector {
    NativeSelector::Text { key: k.into() }
}
fn pair(k: &str) -> NativeSelector {
    NativeSelector::component(1, k)
}
fn comments(items: &[&str]) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend((items.len() as u32).to_le_bytes());
    for i in items {
        b.extend((i.len() as u32).to_le_bytes());
        b.extend(i.as_bytes());
    }
    b
}
fn flac(items: &[&str]) -> Vec<u8> {
    let mut b = b"fLaC\0\0\0\x22".to_vec();
    b.extend([0; 34]);
    let c = comments(items);
    b.push(132);
    b.extend(&(c.len() as u32).to_be_bytes()[1..]);
    b.extend(c);
    b
}
fn chunk(id: &[u8; 4], v: &[u8], be: bool) -> Vec<u8> {
    let mut b = id.to_vec();
    b.extend(if be {
        (v.len() as u32).to_be_bytes()
    } else {
        (v.len() as u32).to_le_bytes()
    });
    b.extend(v);
    if v.len() % 2 != 0 {
        b.push(0);
    }
    b
}
fn wav(v: &[u8], rf: bool) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    if rf {
        body.extend(chunk(b"ds64", &[0; 28], false));
    }
    // Float fmt demonstrates that text framing does not retain the old PCM fence.
    body.extend(chunk(
        b"fmt ",
        &[3, 0, 1, 0, 0x80, 0xbb, 0, 0, 0, 0xee, 2, 0, 4, 0, 32, 0],
        false,
    ));
    body.extend(v);
    body.extend(chunk(b"data", &[0; 32], false));
    let mut b = if rf {
        b"RF64".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    b.extend(if rf {
        u32::MAX.to_le_bytes()
    } else {
        (body.len() as u32).to_le_bytes()
    });
    b.extend(body);
    if rf {
        let n = (b.len() - 8) as u64;
        b[20..28].copy_from_slice(&n.to_le_bytes());
        b[28..36].copy_from_slice(&32u64.to_le_bytes());
        b[36..44].copy_from_slice(&8u64.to_le_bytes());
        let p = b.len() - 36;
        b[p..p + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    b
}
fn info(items: &[(&[u8; 4], &str)]) -> Vec<u8> {
    let mut b = b"INFO".to_vec();
    for (k, v) in items {
        let mut v = v.as_bytes().to_vec();
        v.push(0);
        b.extend(chunk(k, &v, false));
    }
    chunk(b"LIST", &b, false)
}
fn sync(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}
fn id3(v: u8, items: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, p) in items {
        body.extend(k.as_bytes());
        if v == 2 {
            body.extend(&(p.len() as u32).to_be_bytes()[1..]);
        } else {
            body.extend(if v == 4 {
                sync(p.len())
            } else {
                (p.len() as u32).to_be_bytes()
            });
            body.extend([0; 2]);
        }
        body.extend(*p);
    }
    let mut b = vec![b'I', b'D', b'3', v, 0, 0];
    b.extend(sync(body.len()));
    b.extend(body);
    b
}
fn mp3(tags: &[u8], ape: &[u8]) -> Vec<u8> {
    let mut b = tags.to_vec();
    b.extend([255, 251, 144, 0]);
    b.extend([0; 256]);
    b.extend(ape);
    b
}
fn ape(items: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (k, v, f) in items {
        body.extend((v.len() as u32).to_le_bytes());
        body.extend(f.to_le_bytes());
        body.extend(k.as_bytes());
        body.push(0);
        body.extend(*v);
    }
    let n = (body.len() + 32) as u32;
    body.extend(b"APETAGEX");
    body.extend(2000u32.to_le_bytes());
    body.extend(n.to_le_bytes());
    body.extend((items.len() as u32).to_le_bytes());
    body.extend([0; 12]);
    body
}
fn atom(k: &[u8; 4], b: &[u8]) -> Vec<u8> {
    let mut v = ((b.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend(k);
    v.extend(b);
    v
}
fn data(t: u32, b: &[u8]) -> Vec<u8> {
    let mut v = t.to_be_bytes().to_vec();
    v.extend([0; 4]);
    v.extend(b);
    atom(b"data", &v)
}
fn mp4(items: &[u8]) -> Vec<u8> {
    let mut meta = vec![0; 4];
    meta.extend(atom(b"ilst", items));
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0M4A ");
    b.extend(atom(b"moov", &atom(b"udta", &atom(b"meta", &meta))));
    b.extend(atom(b"mdat", &[0; 32]));
    b
}
fn freeform(mean: &str, name: &str, t: u32, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    for (k, s) in [(b"mean", mean), (b"name", name)] {
        let mut label = vec![0; 4];
        label.extend(s.as_bytes());
        v.extend(atom(k, &label));
    }
    v.extend(data(t, b));
    atom(b"----", &v)
}
fn ogg_page(serial: u32, seq: u32, flags: u8, laces: &[u8], body: &[u8]) -> Vec<u8> {
    let mut b = b"OggS\0".to_vec();
    b.push(flags);
    b.extend([0; 8]);
    b.extend(serial.to_le_bytes());
    b.extend(seq.to_le_bytes());
    b.extend([0; 4]);
    b.push(laces.len() as u8);
    b.extend(laces);
    b.extend(body);
    let mut c = 0u32;
    for v in &b {
        c ^= u32::from(*v) << 24;
        for _ in 0..8 {
            c = if c & 0x80000000 != 0 {
                (c << 1) ^ 0x04c11db7
            } else {
                c << 1
            };
        }
    }
    b[22..26].copy_from_slice(&c.to_le_bytes());
    b
}
fn ogg(opus: bool, items: &[&str]) -> Vec<u8> {
    let head = if opus {
        let mut b = b"OpusHead\x01\x02".to_vec();
        b.extend([0; 8]);
        b.push(0);
        b
    } else {
        let mut b = b"\x01vorbis".to_vec();
        b.extend([0; 4]);
        b.push(2);
        b.extend(48000u32.to_le_bytes());
        b.extend([0; 12]);
        b.extend([0x88, 1]);
        b
    };
    let mut c = if opus {
        b"OpusTags".to_vec()
    } else {
        b"\x03vorbis".to_vec()
    };
    c.extend(comments(items));
    if !opus {
        c.push(1);
    }
    let mut laces = vec![255; c.len() / 255];
    laces.push((c.len() % 255) as u8);
    let mut b = ogg_page(47, 0, 2, &[head.len() as u8], &head);
    b.extend(ogg_page(47, 1, 0, &laces, &c));
    b.extend(ogg_page(47, 2, 4, &[1], &[0]));
    b
}

#[test]
fn field_text_vorbis_order_repeats_unicode_and_invalid_winner() {
    let s = complete(&flac(&[
        "YEAR=2001",
        "DATE=bad-date",
        "ARTIST=  雪  ",
        "artist=雪",
        "ARTIST=雪",
        "TRACKNUMBER=3/12",
    ]));
    assert_eq!(texts(&s, FieldId::DATE), ["bad-date"]);
    assert_eq!(texts(&s, FieldId::ARTIST), ["  雪  ", "雪", "雪"]);
    assert!(
        field(&s, FieldId::DATE).values[0]
            .warnings
            .contains(&ValueWarning::InvalidDate)
    );
    assert_eq!(
        typed(&s, FieldId::TRACK_NUMBER),
        Some(TypedValue::Decimal("3".into()))
    );
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
    let v = &field(&s, FieldId::TRACK_TOTAL).values[0];
    assert_eq!(v.origin.original_text.as_deref(), Some("3/12"));
    assert_eq!(v.origin.occurrence, 5);
}
#[test]
fn field_text_empty_lists_and_pair_fallback_are_explicit() {
    let b = flac(&["TRACKNUMBER=3/12", "TRACKTOTAL=bad", "TOTALTRACKS=14"]);
    let mut m = FieldRegistry::default();
    selectors(&mut m, FieldId::TRACK_TOTAL, NativeFamily::Vorbis, vec![]);
    assert!(texts(&complete_with(&b, &m), FieldId::TRACK_TOTAL).is_empty());
    selectors(
        &mut m,
        FieldId::TRACK_TOTAL,
        NativeFamily::Vorbis,
        vec![pair("TRACKNUMBER"), text("TRACKTOTAL")],
    );
    assert_eq!(texts(&complete_with(&b, &m), FieldId::TRACK_TOTAL), ["12"]);
    selectors(
        &mut m,
        FieldId::TRACK_TOTAL,
        NativeFamily::Vorbis,
        vec![text("TRACKTOTAL"), pair("TRACKNUMBER")],
    );
    let s = complete_with(&b, &m);
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
}
#[test]
fn field_text_pair_absence_and_malformed_component() {
    let cases = [
        ("05", [Some("5"), None, None]),
        ("/08", [None, Some("8"), None]),
        ("05/", [Some("5"), None, None]),
        ("05//08", [Some("5"), None, Some("8")]),
        ("09/08", [Some("9"), Some("8"), None]),
        ("5.5/8.5", [Some("5.5"), Some("8.5"), None]),
        ("-05/+08", [Some("-5"), Some("8"), None]),
        (".5/5./5.0", [Some("0.5"), Some("5"), Some("5")]),
        ("-00.00/+0", [Some("0"), Some("0"), None]),
        ("5.5.5/8", [Some("invalid"), Some("8"), None]),
        ("5,5", [Some("5"), Some("5"), None]),
        ("1e3", [Some("1"), Some("3"), None]),
        ("5 6/8", [Some("invalid"), Some("8"), None]),
        ("5/8雪", [Some("invalid"), Some("invalid"), Some("invalid")]),
    ];
    let mut registry = FieldRegistry::default();
    for (source, expected) in cases {
        let fixture = Fixture::new(&flac(&[&format!("TRACKNUMBER={source}")]));
        let source = crate::import_source::identify(&fixture.0).unwrap();
        for (index, expected) in expected.into_iter().enumerate() {
            let id = FieldId::TRACK_NUMBER;
            selectors(&mut registry, id, NativeFamily::Vorbis,
                vec![NativeSelector::component(index as u16, "TRACKNUMBER")]);
            match read_fields_scoped(&source, &registry, Some(&[id]), &AtomicBool::new(false)) {
                FieldReadOutcome::Complete { snapshot, .. } => {
                    assert_eq!(texts(&snapshot, id), expected.into_iter().collect::<Vec<_>>());
                }
                FieldReadOutcome::InvalidNumber { diagnostic, .. } => {
                    assert_eq!(expected, Some("invalid"));
                    assert_eq!(diagnostic.field, id);
                    assert_eq!(diagnostic.selector.component_index(), Some(index as u16));
                    assert_eq!(diagnostic.occurrence, 0);
                }
                outcome => panic!("{outcome:?}"),
            }
        }
    }
}


#[test]
fn field_text_scalar_conflict_and_checked_dates() {
    let s = complete(&flac(&["TITLE=first", "TITLE=second", "DATE=2024-02-29"]));
    assert_eq!(texts(&s, FieldId::TITLE), ["first"]);
    assert_eq!(
        field(&s, FieldId::TITLE).values[0].warnings,
        [ValueWarning::ScalarConflict]
    );
    assert!(matches!(
        typed(&s, FieldId::DATE),
        Some(TypedValue::Date(_))
    ));
    assert!(
        typed(
            &complete(&flac(&["DATE=2023-02-29", "YEAR=2020"])),
            FieldId::DATE
        )
        .is_none()
    );
}
#[test]
fn field_text_custom_capture_and_family_order() {
    let mut m = FieldRegistry::default();
    let id = m.add_custom("Custom 雪".into()).unwrap();
    selectors(&mut m, id, NativeFamily::Vorbis, vec![text("ODD: KEY")]);
    m.extraction_revision = 19;
    let s = complete_with(&flac(&["ODD: KEY=a", "ODD: KEY=b"]), &m);
    assert_eq!(s.mapping, m);
    assert_eq!(texts(&s, id), ["a", "b"]);
    // Thirteen built-ins (including Lyrics), plus this captured custom field.
    assert_eq!(s.fields.len(), 14);
}
#[test]
fn field_text_id3_repeated_frames_and_txxx_are_distinct() {
    let tags = id3(
        4,
        &[
            ("TPE1", b"\x03one\0two"),
            ("TPE1", b"\x03three"),
            ("TXXX", b"\x03TPE1\0custom"),
            ("TXXX", b"\x03TPE1\0custom2"),
        ],
    );
    let b = mp3(&tags, &[]);
    let s = complete(&b);
    assert_eq!(texts(&s, FieldId::ARTIST), ["one", "two", "three"]);
    assert_eq!(field(&s, FieldId::ARTIST).values[2].origin.occurrence, 1);
    let mut m = FieldRegistry::default();
    selectors(
        &mut m,
        FieldId::ARTIST,
        NativeFamily::Id3v2,
        vec![
            NativeSelector::Id3UserText {
                description: "TPE1".into(),
            },
            text("TPE1"),
        ],
    );
    assert_eq!(
        texts(&complete_with(&b, &m), FieldId::ARTIST),
        ["custom", "custom2"]
    );
}
#[test]
fn field_text_id3_versions_aliases_and_original_dates() {
    for (v, k) in [(2, "TP1"), (3, "TPE1"), (4, "TPE1")] {
        let s = complete(&mp3(&id3(v, &[(k, b"\0AC/DC")]), &[]));
        assert_eq!(texts(&s, FieldId::ARTIST), ["AC/DC"]);
        assert_eq!(
            field(&s, FieldId::ARTIST).values[0].origin.id3_version,
            Some(v)
        );
        assert_eq!(
            field(&s, FieldId::ARTIST).values[0].origin.selector,
            text("TPE1")
        );
    }
    let s = complete(&mp3(
        &id3(
            4,
            &[
                ("TDRC", b"\x032024-02-30"),
                ("TDRC", b"\x032024"),
                ("TYER", b"\x032020"),
            ],
        ),
        &[],
    ));
    assert_eq!(texts(&s, FieldId::DATE), ["2024-02-30"]);
    assert!(typed(&s, FieldId::DATE).is_none());
}
#[test]
fn field_text_txxx_description_is_exact() {
    let b = mp3(
        &id3(
            4,
            &[
                ("TXXX", b"\x03 Exact: A \0yes"),
                ("TXXX", b"\x03exact: a\0wrong"),
            ],
        ),
        &[],
    );
    let mut m = FieldRegistry::default();
    selectors(
        &mut m,
        FieldId::ARTIST,
        NativeFamily::Id3v2,
        vec![NativeSelector::Id3UserText {
            description: " Exact: A ".into(),
        }],
    );
    assert_eq!(texts(&complete_with(&b, &m), FieldId::ARTIST), ["yes"]);
}
#[test]
fn field_text_wav_rf64_float_and_repeated_info() {
    for rf in [false, true] {
        let mut tags = info(&[(b"IART", "info"), (b"IART", "again")]);
        tags.extend(chunk(b"id3 ", &id3(4, &[("TPE1", b"\x03id3")]), false));
        let b = wav(&tags, rf);
        assert_eq!(texts(&complete(&b), FieldId::ARTIST), ["id3"]);
        let mut m = FieldRegistry::default();
        m.family_order = [
            NativeFamily::RiffInfo,
            NativeFamily::Id3v2,
            NativeFamily::Vorbis,
            NativeFamily::Ape,
            NativeFamily::Mp4,
        ];
        assert_eq!(
            texts(&complete_with(&b, &m), FieldId::ARTIST),
            ["info", "again"]
        );
    }
}
#[test]
fn field_text_aiff_aifc_id3() {
    for kind in [b"AIFF", b"AIFC"] {
        let mut body = kind.to_vec();
        body.extend(chunk(b"ID3 ", &id3(3, &[("TIT2", b"\0Form title")]), true));
        body.extend(chunk(b"SSND", &[0; 32], true));
        let mut b = b"FORM".to_vec();
        b.extend((body.len() as u32).to_be_bytes());
        b.extend(body);
        assert_eq!(texts(&complete(&b), FieldId::TITLE), ["Form title"]);
    }
}
#[test]
fn field_text_ape_repeats_values_and_mp3_family_fallback() {
    let a = ape(&[
        ("Artist", b"ape one\0ape two", 0),
        ("ARTIST", b"ape three", 0),
        ("TRACK", b"3/12", 0),
    ]);
    let b = mp3(&id3(4, &[("TPE1", b"\x03id3")]), &a);
    assert_eq!(texts(&complete(&b), FieldId::ARTIST), ["id3"]);
    let mut m = FieldRegistry::default();
    m.family_order = [
        NativeFamily::Ape,
        NativeFamily::Id3v2,
        NativeFamily::Vorbis,
        NativeFamily::Mp4,
        NativeFamily::RiffInfo,
    ];
    let s = complete_with(&b, &m);
    assert_eq!(
        texts(&s, FieldId::ARTIST),
        ["ape one", "ape two", "ape three"]
    );
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
    let mut w = b"wvpk".to_vec();
    w.extend([0; 28]);
    w.extend(a);
    assert_eq!(
        texts(&complete(&w), FieldId::ARTIST),
        ["ape one", "ape two", "ape three"]
    );
}
#[test]
fn field_text_independent_totals_across_families() {
    let b = mp3(
        &id3(4, &[("TRCK", b"\x033/12")]),
        &ape(&[("TRACKTOTAL", b"20", 0)]),
    );
    let mut m = FieldRegistry::default();
    selectors(&mut m, FieldId::TRACK_TOTAL, NativeFamily::Id3v2, vec![]);
    let s = complete_with(&b, &m);
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["20"]);
    assert!(
        !field(&s, FieldId::TRACK_TOTAL).values[0]
            .warnings
            .contains(&ValueWarning::ConflictingTotal)
    );
}
#[test]
fn field_text_number_and_total_resolve_independently() {
    let s = complete(&flac(&["TRACKNUMBER=20/30", "TRACKTOTAL=10"]));
    for (id, expected) in [(FieldId::TRACK_NUMBER, "20"), (FieldId::TRACK_TOTAL, "10")] {
        assert_eq!(texts(&s, id), [expected]);
        assert!(field(&s, id).values[0].warnings.is_empty());
    }
}


#[test]
fn field_text_ogg_vorbis_and_opus_comments() {
    for opus in [false, true] {
        let b = ogg(opus, &["TITLE=Ogg 雪", "ARTIST=one", "ARTIST=two"]);
        let s = complete(&b);
        assert_eq!(texts(&s, FieldId::TITLE), ["Ogg 雪"]);
        assert_eq!(texts(&s, FieldId::ARTIST), ["one", "two"]);
    }
}
#[test]
fn field_text_ogg_continued_comment() {
    let head = b"OpusHead\x01\x02\0\0\0\0\0\0\0\0\0";
    let value = format!("ARTIST={}", "x".repeat(600));
    let mut c = b"OpusTags".to_vec();
    c.extend(comments(&[&value]));
    let mut b = ogg_page(47, 0, 2, &[19], head);
    b.extend(ogg_page(47, 1, 0, &[255], &c[..255]));
    let tail = &c[255..];
    let mut l = vec![255; tail.len() / 255];
    l.push((tail.len() % 255) as u8);
    b.extend(ogg_page(47, 2, 1, &l, tail));
    b.extend(ogg_page(47, 3, 4, &[1], &[0]));
    assert_eq!(texts(&complete(&b), FieldId::ARTIST)[0].len(), 600);
}
#[test]
fn field_text_ogg_maximum_page_crc_covers_binary_tail_and_empty_continuation() {
    // The fixture builder uses the independent bit-at-a-time CRC oracle. The
    // maximum-size page carries a legal OpusTags binary tail, then a zero lace
    // terminates its exact-multiple-of-255 packet on the next page.
    let head = b"OpusHead\x01\x02\0\0\0\0\0\0\0\0\0";
    let title = "TITLE=雪;one";
    let mut packet = b"OpusTags".to_vec();
    packet.extend(comments(&[title, "ARTIST=first;second", "ARTIST=third"]));
    while packet.len() < 255 * 255 {
        packet.push((packet.len().wrapping_mul(173) >> 3) as u8);
    }
    let mut bytes = ogg_page(47, 0, 2, &[19], head);
    let page = bytes.len();
    bytes.extend(ogg_page(47, 1, 0, &[255; 255], &packet));
    let last_body = bytes.len() - 1;
    bytes.extend(ogg_page(47, 2, 1, &[0], &[]));
    bytes.extend(ogg_page(47, 3, 4, &[1], &[0]));
    let FieldReadOutcome::Complete { snapshot, stats } = outcome(&bytes, &FieldRegistry::default())
    else {
        panic!("maximum legal metadata page was refused");
    };
    assert_eq!(texts(&snapshot, FieldId::TITLE), ["雪;one"]);
    assert_eq!(
        texts(&snapshot, FieldId::ARTIST),
        ["first", "second", "third"]
    );
    assert_eq!(stats.exposed_values, 3);
    assert_eq!(stats.source_bytes_requested, bytes.len() + 11);
    for at in [page + 22, page + 27, last_body] {
        let mut corrupted = bytes.clone();
        corrupted[at] ^= 1;
        assert!(matches!(
            outcome(&corrupted, &FieldRegistry::default()),
            FieldReadOutcome::Failed {
                failure: ReadFailure::Malformed("field Ogg header CRC"),
                ..
            }
        ));
    }
}
#[test]
fn field_text_ogg_bad_crc_serial_and_continuation_are_incomplete() {
    let mut b = ogg(false, &["TITLE=x"]);
    b[22] ^= 1;
    assert!(!matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
    let mut b = ogg(true, &["TITLE=x"]);
    b.extend(ogg_page(48, 0, 6, &[1], &[0]));
    assert!(!matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
    let head = b"OpusHead\x01\x02\0\0\0\0\0\0\0\0\0";
    let mut b = ogg_page(47, 0, 2, &[19], head);
    b.extend(ogg_page(47, 1, 1, &[1], &[0]));
    assert!(!matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
}
#[test]
fn field_text_mp4_text_numeric_freeform_and_repeat_data() {
    let mut items = atom(b"\xa9ART", &[data(1, b"one"), data(1, b"two")].concat());
    items.extend(atom(b"\xa9ART", &data(1, b"three")));
    items.extend(atom(b"trkn", &data(0, &[0, 0, 0, 3, 0, 12, 0, 0])));
    items.extend(atom(b"disk", &data(0, &[0, 0, 0, 1, 0, 2])));
    items.extend(freeform(
        "com.apple.iTunes",
        "ORIGINALARTIST",
        1,
        b"Original",
    ));
    items.extend(freeform("foreign", "ORIGINALARTIST", 1, b"Foreign"));
    let s = complete(&mp4(&items));
    assert_eq!(texts(&s, FieldId::ARTIST), ["one", "two", "three"]);
    assert_eq!(
        typed(&s, FieldId::TRACK_NUMBER),
        Some(TypedValue::Decimal("3".into()))
    );
    assert_eq!(
        typed(&s, FieldId::TRACK_TOTAL),
        Some(TypedValue::Decimal("12".into()))
    );
    assert_eq!(typed(&s, FieldId::DISC_TOTAL), Some(TypedValue::Decimal("2".into())));
    assert_eq!(texts(&s, FieldId::ORIGINAL_ARTIST), ["Original"]);
    assert_eq!(
        field(&s, FieldId::ARTIST).values[0].origin.data_type,
        Some(1)
    );
    let values = &field(&s, FieldId::ARTIST).values;
    assert!(values[0].origin.occurrence < values[1].origin.occurrence);
    assert!(values[1].origin.occurrence < values[2].origin.occurrence);
}

#[test]
fn field_text_value_types_follow_the_definition_across_initial_and_added_ids() {
    use crate::library_fields::{FieldValueKind, snapshot::field_sort_key};
    let mut mapping = FieldRegistry::default();
    let number = mapping.add_custom("Position".into()).unwrap();
    let date = mapping.add_custom("Recorded on".into()).unwrap();
    let total = mapping.add_custom("Positions".into()).unwrap();
    let mp4_index = NativeFamily::Mp4.index();
    for f in &mut mapping.fields {
        match f.id {
            FieldId::TRACK_NUMBER => {
                f.value_kind = Some(FieldValueKind::TextList);
                f.selectors = std::array::from_fn(|_| Vec::new());
                f.selectors[mp4_index] = vec![text("©ART")];
            }
            FieldId::TRACK_TOTAL => {
                f.selectors = std::array::from_fn(|_| Vec::new());
            }
            id if id == number => {
                f.value_kind = Some(FieldValueKind::Number);
                f.selectors[mp4_index] = vec![NativeSelector::component(0, "trkn")];
            }
            id if id == total => {
                f.value_kind = Some(FieldValueKind::Number);
                f.selectors[mp4_index] = vec![NativeSelector::component(1, "trkn")];
            }
            id if id == date => {
                f.value_kind = Some(FieldValueKind::Date);
                f.selectors[mp4_index] = vec![text("©day")];
            }
            _ => {}
        }
    }
    let clip = |n| {
        let mut items = atom(b"\xa9ART", &[data(1, b"one"), data(1, b"two")].concat());
        items.extend(atom(b"\xa9day", &data(1, b"2024-02-29")));
        items.extend(atom(b"trkn", &data(0, &[0, 0, 0, n, 0, 12, 0, 0])));
        mp4(&items)
    };
    let first = complete_with(&clip(2), &mapping);
    let second = complete_with(&clip(10), &mapping);
    assert_eq!(texts(&first, FieldId::TRACK_NUMBER), ["one", "two"]);
    assert_eq!(typed(&first, FieldId::TRACK_NUMBER), None);
    assert_eq!(typed(&first, number), Some(TypedValue::Decimal("2".into())));
    assert_eq!(typed(&first, total), Some(TypedValue::Decimal("12".into())));
    assert!(matches!(typed(&first, date), Some(TypedValue::Date(_))));
    assert!(field_sort_key(field(&first, number)).unwrap() < field_sort_key(field(&second, number)).unwrap());

    let independent = complete_with(&clip(13), &mapping);
    assert_eq!(texts(&independent, number), ["13"]);
    assert_eq!(texts(&independent, total), ["12"]);
}
#[test]
fn field_text_mp4_utf16_and_zero_components() {
    let s = complete(&mp4(&[
        atom(b"\xa9nam", &data(2, &[0x96, 0xea])),
        atom(b"trkn", &data(0, &[0, 0, 0, 0, 0, 12, 0, 0])),
    ]
    .concat()));
    assert_eq!(texts(&s, FieldId::TITLE), ["雪"]);
    assert!(texts(&s, FieldId::TRACK_NUMBER).is_empty());
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
}
#[test]
fn field_text_mp4_genre_maps_one_based_codes_and_preserves_raw_codes() {
    for (code, mapped) in [(0u16, "0"), (1, "Blues"), (18, "Rock"),
        (192, lofty::id3::v1::GENRES[191]), (193, "193"), (257, "257"), (65535, "65535")] {
        let bytes = mp4(&atom(b"gnre", &data(0, &code.to_be_bytes())));
        let snap = complete(&bytes);
        let value = &field(&snap, FieldId::GENRE).values[0];
        assert_eq!(value.text, mapped);
        assert_eq!(value.origin.original_code, Some(code));
        assert!(value.warnings.is_empty());
        let mut registry = FieldRegistry::default();
        for (id, kind) in [(FieldId::GENRE, FieldValueKind::TextList), (FieldId::TRACK_NUMBER, FieldValueKind::Number)] {
            selectors(&mut registry, id, NativeFamily::Mp4,
                vec![NativeSelector::parse_line(r#"literal:"gnre""#, NativeFamily::Mp4, kind).unwrap()]);
            let snap = complete_with(&bytes, &registry);
            assert_eq!(texts(&snap, id), [code.to_string()]);
        }
    }
    let bytes = mp4(&[atom(b"gnre", &data(0, &[0, 18])), atom(b"\xa9gen", &data(1, b"Custom"))].concat());
    assert_eq!(texts(&complete(&bytes), FieldId::GENRE), ["Custom"]);
}


#[test]
fn field_text_mp4_selected_type_and_layout_do_not_clear() {
    for item in [
        atom(b"\xa9nam", &data(21, &[1])),
        atom(b"trkn", &data(0, &[0, 0, 0, 3])),
        atom(b"gnre", &data(1, b"17")),
    ] {
        assert!(matches!(
            outcome(&mp4(&item), &FieldRegistry::default()),
            FieldReadOutcome::Partial { .. }
        ));
    }
}
#[test]
fn field_text_adts_genuine_empty_and_unknown_signature() {
    let s = complete(&[255, 241, 80, 128, 1, 31, 252, 0, 0, 0, 0, 0]);
    assert!(s.fields.iter().all(|f| f.values.is_empty()));
    assert!(matches!(
        outcome(b"not an audio envelope", &FieldRegistry::default()),
        FieldReadOutcome::Partial { .. }
    ));
}
#[test]
fn field_text_malformed_selected_encodings_and_extents() {
    for b in [
        mp3(&id3(4, &[("TXXX", b"\x03unterminated")]), &[]),
        mp3(&id3(4, &[("TIT2", b"\x03\xff")]), &[]),
        mp3(&id3(4, &[("TIT2", b"\x02\x00")]), &[]),
        flac(&["TITLE=a\0b"]),
    ] {
        assert!(!matches!(
            outcome(&b, &FieldRegistry::default()),
            FieldReadOutcome::Complete { .. }
        ));
    }
    let mut b = wav(&info(&[(b"INAM", "x")]), false);
    b[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(!matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
}
#[test]
fn field_text_incomplete_higher_family_never_falls_through() {
    let mut tags = id3(4, &[("TPE1", b"\x03higher")]);
    tags[19] = 1;
    let b = mp3(&tags, &ape(&[("ARTIST", b"lower", 0)]));
    assert!(matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Partial { .. }
    ));
}
#[test]
fn field_text_bounds_and_stats_are_explicit() {
    let large = format!("ARTIST={}", "x".repeat(MAX_FIELD_BYTES + 1));
    assert!(!matches!(
        outcome(&flac(&[&large]), &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
    let repeated = vec!["ARTIST=x"; 129];
    assert!(matches!(
        outcome(&flac(&repeated), &FieldRegistry::default()),
        FieldReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let b = flac(&["TITLE=x"]);
    match outcome(&b, &FieldRegistry::default()) {
        FieldReadOutcome::Complete { stats, .. } => {
            assert!(stats.source_bytes_requested <= MAX_METADATA_BYTES + 16 * 1024);
            assert!(stats.view_bytes > 0);
            assert_eq!(stats.exposed_values, 1);
        }
        o => panic!("{o:?}"),
    }
}
#[test]
fn field_text_cancel_and_changed_observation_return_no_snapshot() {
    let f = Fixture::new(&flac(&["TITLE=original"]));
    let source = crate::import_source::identify(&f.0).unwrap();
    assert!(matches!(
        read_fields(&source, &FieldRegistry::default(), &AtomicBool::new(true)),
        FieldReadOutcome::Failed {
            failure: ReadFailure::Canceled,
            ..
        }
    ));
    std::fs::write(&f.0, flac(&["TITLE=different length"])).unwrap();
    assert!(matches!(
        read_fields(&source, &FieldRegistry::default(), &AtomicBool::new(false)),
        FieldReadOutcome::Failed {
            failure: ReadFailure::IoOrSourceChanged,
            ..
        }
    ));
}

#[test]
fn field_text_default_matrix_vorbis_ape_and_id3() {
    let items = [
        "TITLE=t",
        "ARTIST=a",
        "ALBUM=b",
        "DATE=2024-02",
        "ALBUM ARTIST=aa",
        "TRACKNUMBER=3/12",
        "DISCTOTAL=2",
        "DISCNUMBER=1",
        "GENRE=g",
        "COMPOSER=c",
        "ORIGINALARTIST=o",
    ];
    for b in [flac(&items), ogg(false, &items), ogg(true, &items)] {
        let s = complete(&b);
        for (id, want) in [
            (FieldId::TITLE, "t"),
            (FieldId::ARTIST, "a"),
            (FieldId::ALBUM, "b"),
            (FieldId::DATE, "2024-02"),
            (FieldId::ALBUM_ARTIST, "aa"),
            (FieldId::TRACK_NUMBER, "3"),
            (FieldId::TRACK_TOTAL, "12"),
            (FieldId::DISC_NUMBER, "1"),
            (FieldId::DISC_TOTAL, "2"),
            (FieldId::GENRE, "g"),
            (FieldId::COMPOSER, "c"),
            (FieldId::ORIGINAL_ARTIST, "o"),
        ] {
            assert_eq!(texts(&s, id), [want]);
        }
    }
    let tags = id3(
        4,
        &[
            ("TIT2", b"\x03t"),
            ("TPE1", b"\x03a"),
            ("TALB", b"\x03b"),
            ("TDRC", b"\x032024-02"),
            ("TPE2", b"\x03aa"),
            ("TRCK", b"\x033/12"),
            ("TPOS", b"\x031/2"),
            ("TCON", b"\x03(17)"),
            ("TCOM", b"\x03c"),
            ("TOPE", b"\x03o"),
        ],
    );
    let s = complete(&mp3(&tags, &[]));
    assert_eq!(s.fields.iter().filter(|f| !f.values.is_empty()).count(), 12);
    assert_eq!(texts(&s, FieldId::GENRE), ["(17)"]);
    assert_eq!(texts(&s, FieldId::DISC_TOTAL), ["2"]);
    let a = ape(&[
        ("TITLE", b"t", 0),
        ("ARTIST", b"a", 0),
        ("ALBUM", b"b", 0),
        ("DATE", b"2024", 0),
        ("ALBUMARTIST", b"aa", 0),
        ("TRACK", b"3/12", 0),
        ("DISC", b"1/2", 0),
        ("GENRE", b"g", 0),
        ("COMPOSER", b"c", 0),
        ("ORIGINALARTIST", b"o", 0),
    ]);
    let s = complete(&mp3(&[], &a));
    assert_eq!(s.fields.iter().filter(|f| !f.values.is_empty()).count(), 12);
}

#[test]
fn field_text_default_matrix_mp4_and_info() {
    let mut items = Vec::new();
    for (k, v) in [
        (b"\xa9nam", b"t".as_slice()),
        (b"\xa9ART", b"a"),
        (b"\xa9alb", b"b"),
        (b"\xa9day", b"2024"),
        (b"aART", b"aa"),
        (b"\xa9gen", b"g"),
        (b"\xa9wrt", b"c"),
    ] {
        items.extend(atom(k, &data(1, v)));
    }
    items.extend(atom(b"trkn", &data(0, &[0, 0, 0, 3, 0, 12, 0, 0])));
    items.extend(atom(b"disk", &data(0, &[0, 0, 0, 1, 0, 2])));
    items.extend(freeform("com.apple.iTunes", "ORIGINALARTIST", 1, b"o"));
    let s = complete(&mp4(&items));
    assert_eq!(s.fields.iter().filter(|f| !f.values.is_empty()).count(), 12);
    let s = complete(&wav(
        &info(&[
            (b"INAM", "t"),
            (b"IART", "a"),
            (b"IPRD", "b"),
            (b"ICRD", "2024"),
            (b"ITRK", "3/12"),
            (b"IGNR", "g"),
            (b"IMUS", "c"),
        ]),
        false,
    ));
    assert_eq!(s.fields.iter().filter(|f| !f.values.is_empty()).count(), 8);
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
}

#[test]
fn field_text_full_selected_budget_and_128_repeats() {
    let entries = vec!["ARTIST=x"; 128];
    let s = complete(&flac(&entries));
    assert_eq!(texts(&s, FieldId::ARTIST).len(), 128);
    let value = format!("ARTIST={}", "x".repeat(4096));
    let entries = vec![value.as_str(); 12];
    let s = complete(&flac(&entries));
    assert_eq!(texts(&s, FieldId::ARTIST).len(), 12);
    let entries = vec![value.as_str(); 13];
    assert!(matches!(
        outcome(&flac(&entries), &FieldRegistry::default()),
        FieldReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
}

#[test]
fn field_text_binary_bodies_are_skipped_and_source_bytes_unchanged() {
    let mut tags = id3(
        4,
        &[("TIT2", b"\x03kept"), ("APIC", &vec![255; 256 * 1024])],
    );
    // The metadata envelope is sparse: APIC never enters the decoded view.
    let b = mp3(&tags, &[]);
    let f = Fixture::new(&b);
    let source = crate::import_source::identify(&f.0).unwrap();
    match read_fields(&source, &FieldRegistry::default(), &AtomicBool::new(false)) {
        FieldReadOutcome::Complete { snapshot, stats } => {
            assert_eq!(texts(&snapshot, FieldId::TITLE), ["kept"]);
            assert!(stats.source_bytes_requested < 2048);
        }
        o => panic!("{o:?}"),
    }
    assert_eq!(std::fs::read(&f.0).unwrap(), b);
    tags[5] = 0x80;
    assert!(matches!(
        outcome(&mp3(&tags, &[]), &FieldRegistry::default()),
        FieldReadOutcome::Partial { .. }
    ));
}

#[test]
fn field_text_mp4_unknown_namespace_and_invalid_utf16_are_incomplete() {
    let mut handler = vec![0; 8];
    handler.extend(b"mdta");
    let mut meta = vec![0; 4];
    meta.extend(atom(b"hdlr", &handler));
    meta.extend(atom(b"ilst", &atom(b"\xa9nam", &data(1, b"x"))));
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0M4A ");
    b.extend(atom(b"moov", &atom(b"meta", &meta)));
    assert!(matches!(
        outcome(&b, &FieldRegistry::default()),
        FieldReadOutcome::Partial { .. }
    ));
    for raw in [&[0xd8, 0][..], &[0][..]] {
        assert!(!matches!(
            outcome(
                &mp4(&atom(b"\xa9nam", &data(2, raw))),
                &FieldRegistry::default()
            ),
            FieldReadOutcome::Complete { .. }
        ));
    }
}

#[test]
fn field_text_blank_values_allow_visible_candidate_fallback() {
    let s = complete(&flac(&["DATE= ", "YEAR=2024", "ARTIST=", "ARTIST=real"]));
    assert_eq!(texts(&s, FieldId::DATE), ["2024"]);
    assert_eq!(texts(&s, FieldId::ARTIST), ["real"]);
    let s = complete(&mp3(
        &id3(4, &[("TPE1", b"\x03 ")]),
        &ape(&[("ARTIST", b"fallback", 0)]),
    ));
    assert_eq!(texts(&s, FieldId::ARTIST), ["fallback"]);
    let s = complete(&wav(&info(&[(b"IART", ""), (b"IART", "real")]), false));
    assert_eq!(texts(&s, FieldId::ARTIST), ["real"]);
    let s = complete(&mp3(&[], &ape(&[("ARTIST", b"\0real", 0)])));
    assert_eq!(texts(&s, FieldId::ARTIST), ["real"]);
    let s = complete(&mp4(&[
        atom(b"\xa9gen", &data(1, b"")),
        atom(b"gnre", &data(0, &[0, 17])),
    ]
    .concat()));
    assert_eq!(texts(&s, FieldId::GENRE), ["Reggae"]);
}

#[test]
fn field_text_mp4_repeated_atoms_select_the_first_occurrence_before_components() {
    let items = [
        atom(b"trkn", &data(0, &[0, 0, 0, 0, 0, 12, 0, 0])),
        atom(b"trkn", &data(0, &[0, 0, 0, 20, 0, 24, 0, 0])),
    ].concat();
    let s = complete(&mp4(&items));
    assert!(texts(&s, FieldId::TRACK_NUMBER).is_empty());
    assert_eq!(texts(&s, FieldId::TRACK_TOTAL), ["12"]);
}


#[test]
fn field_text_mp4_repeated_numeric_data_children_keep_distinct_origins() {
    for (atom_key, number, total) in [
        (b"trkn", FieldId::TRACK_NUMBER, FieldId::TRACK_TOTAL),
        (b"disk", FieldId::DISC_NUMBER, FieldId::DISC_TOTAL),
    ] {
        let pair_data = |n: u16, t: u16| {
            let mut b = vec![0; 2];
            b.extend(n.to_be_bytes());
            b.extend(t.to_be_bytes());
            if atom_key == b"trkn" {
                b.extend([0; 2]);
            }
            data(0, &b)
        };
        for (first, expected) in [(pair_data(0, 12), Some("12")), (pair_data(0, 0), None)] {
            let item = atom(atom_key, &[first, pair_data(20, 24)].concat());
            let s = complete(&mp4(&item));
            assert!(texts(&s, number).is_empty());
            assert_eq!(texts(&s, total), expected.into_iter().collect::<Vec<_>>());
        }
        let s = complete(&mp4(&atom(atom_key, &pair_data(20, 12))));
        let n = &field(&s, number).values[0];
        let t = &field(&s, total).values[0];
        assert_eq!(n.origin.occurrence, t.origin.occurrence);
        assert_eq!(n.origin.original_code, Some(20));
        assert_eq!(t.origin.original_code, Some(12));
        assert!(n.warnings.is_empty() && t.warnings.is_empty());
    }
}

#[test]
fn field_text_scoped_number_ignores_out_of_scope_failure_on_same_identity() {
    let registry = FieldRegistry::default();
    let bytes = flac(&["TRACKNUMBER=5.5.5/8"]);
    assert!(matches!(outcome(&bytes, &registry), FieldReadOutcome::InvalidNumber { .. }));
    let fixture = Fixture::new(&bytes);
    let source = crate::import_source::identify(&fixture.0).unwrap();
    let FieldReadOutcome::Complete { snapshot, .. } =
        read_fields_scoped(&source, &registry, Some(&[FieldId::TRACK_TOTAL]), &AtomicBool::new(false))
    else { panic!("expected complete scoped total") };
    assert_eq!(texts(&snapshot, FieldId::TRACK_TOTAL), ["8"]);
}


#[test]
fn field_text_mp4_repeated_text_data_children_keep_distinct_origins() {
    let ordinary = atom(b"\xa9ART", &[data(1, b"same"), data(1, b"same")].concat());
    let mut labels = Vec::new();
    for (key, value) in [(b"mean", "com.apple.iTunes"), (b"name", "ORIGINALARTIST")] {
        let mut v = vec![0; 4];
        v.extend(value.as_bytes());
        labels.extend(atom(key, &v));
    }
    labels.extend(data(1, b"same"));
    labels.extend(data(1, b"same"));
    let s = complete(&mp4(&[ordinary, atom(b"----", &labels)].concat()));
    let mut occurrences = Vec::new();
    for id in [FieldId::ARTIST, FieldId::ORIGINAL_ARTIST] {
        assert_eq!(texts(&s, id), ["same", "same"]);
        let values = &field(&s, id).values;
        assert_ne!(values[0].origin.occurrence, values[1].origin.occurrence);
        occurrences.extend(values.iter().map(|v| v.origin.occurrence));
    }
    occurrences.sort_unstable();
    occurrences.dedup();
    assert_eq!(occurrences.len(), 4);
}

#[test]
fn field_text_id3_status_flags_and_structured_binary_exclusions() {
    for (v, status) in [(3, 0xe0), (4, 0x70)] {
        let mut tags = id3(v, &[("TPE1", if v == 3 { b"\0kept" } else { b"\x03kept" })]);
        tags[18] = status;
        assert_eq!(
            texts(&complete(&mp3(&tags, &[])), FieldId::ARTIST),
            ["kept"]
        );
    }
    let b = mp3(
        &id3(
            4,
            &[
                ("TPE1", b"\x03kept"),
                ("TIPL", b"broken structured"),
                ("SYLT", b"broken lyric"),
                ("USLT", b"broken lyric"),
            ],
        ),
        &[],
    );
    assert_eq!(texts(&complete(&b), FieldId::ARTIST), ["kept"]);
}

#[test]
fn field_text_ape_header_footer_and_type_refusal() {
    let mut a = ape(&[("ARTIST", b"kept", 0)]);
    let offset = a.len() - 32;
    a[offset + 20..offset + 24].copy_from_slice(&0x80000000u32.to_le_bytes());
    let mut head = a[offset..].to_vec();
    head[20..24].copy_from_slice(&0xa0000000u32.to_le_bytes());
    head.extend(a);
    let s = complete(&mp3(&[], &head));
    assert_eq!(texts(&s, FieldId::ARTIST), ["kept"]);
    head[8] = 1;
    assert!(!matches!(
        outcome(&mp3(&[], &head), &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
    assert!(matches!(
        outcome(
            &mp3(&[], &ape(&[("ARTIST", b"binary", 2)])),
            &FieldRegistry::default()
        ),
        FieldReadOutcome::Partial { .. }
    ));
}

#[test]
fn field_text_exact_chunk_and_page_count_boundaries() {
    let mut tags = Vec::new();
    for _ in 0..126 {
        tags.extend(chunk(b"JUNK", &[], false));
    }
    let s = complete(&wav(&tags, false));
    assert!(s.fields.iter().all(|f| f.values.is_empty()));
    let mut b = ogg(true, &["TITLE=x"]); // Replace its final EOS page with 126 audio pages.
    b.truncate(b.len() - 29);
    for seq in 2..128 {
        b.extend(ogg_page(
            47,
            seq,
            if seq == 127 { 4 } else { 0 },
            &[1],
            &[0],
        ));
    }
    assert_eq!(texts(&complete(&b), FieldId::TITLE), ["x"]);
}

#[test]
fn field_text_repair_opus_comment_tails_keep_framing_and_budget_guards() {
    let envelope = |tags: &[u8], continued: bool| {
        let head = b"OpusHead\x01\x02\0\0\0\0\0\0\0\0\0";
        let mut b = ogg_page(47, 0, 2, &[19], head);
        let (tail, seq, flags) = if continued {
            b.extend(ogg_page(47, 1, 0, &[255], &tags[..255]));
            (&tags[255..], 2, 1)
        } else {
            (tags, 1, 0)
        };
        let (mut tail, mut seq, mut flags) = (tail, seq, flags);
        while tail.len() >= 65_025 {
            b.extend(ogg_page(47, seq, flags, &[255; 255], &tail[..65_025]));
            tail = &tail[65_025..];
            seq += 1;
            flags = 1;
        }
        let mut laces = vec![255; tail.len() / 255];
        laces.push((tail.len() % 255) as u8);
        b.extend(ogg_page(47, seq, flags, &laces, tail));
        b.extend(ogg_page(47, seq + 1, 4, &[3], &[0xf8, 0xff, 0xfe]));
        b
    };
    let mut tags = b"OpusTags".to_vec();
    tags.extend(comments(&["TITLE=kept"]));
    let original = complete(&envelope(&tags, false));
    for padding in [vec![0; 512], vec![1, 255, 65]] {
        let mut padded = tags.clone();
        padded.extend(padding);
        for continued in [false, true]
            .into_iter()
            .filter(|c| !c || padded.len() > 255)
        {
            match outcome(&envelope(&padded, continued), &FieldRegistry::default()) {
                FieldReadOutcome::Complete { snapshot, stats } => {
                    assert_eq!(snapshot, original);
                    assert!(stats.view_bytes >= padded.len());
                    assert!(stats.source_bytes_requested >= padded.len());
                }
                o => panic!("permitted OpusTags tail: {o:?}"),
            }
        }
    }
    // Permitted bytes follow the complete declared list; they cannot repair
    // a truncated declaration, invalid text, CRC, or an exhausted input budget.
    let mut truncated = tags.clone();
    truncated[16..20].copy_from_slice(&1000u32.to_le_bytes());
    let mut invalid_text = tags.clone();
    *invalid_text.last_mut().unwrap() = 255;
    let mut over_budget = tags.clone();
    over_budget.extend(vec![0; MAX_METADATA_BYTES]);
    for invalid in [truncated, invalid_text, over_budget] {
        assert!(!matches!(
            outcome(
                &envelope(&invalid, invalid.len() > 255),
                &FieldRegistry::default()
            ),
            FieldReadOutcome::Complete { .. }
        ));
    }
    let mut padded = tags;
    padded.extend([0; 64]);
    let mut bad_crc = envelope(&padded, false);
    bad_crc[22] ^= 1;
    assert!(!matches!(
        outcome(&bad_crc, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
    let mut strict_flac = flac(&["TITLE=kept"]);
    let size = strict_flac.len() - 46 + 1;
    strict_flac[43..46].copy_from_slice(&(size as u32).to_be_bytes()[1..]);
    strict_flac.push(0);
    assert!(!matches!(
        outcome(&strict_flac, &FieldRegistry::default()),
        FieldReadOutcome::Complete { .. }
    ));
}

#[test]
fn field_text_repair_scoped_numeric_diagnostics_match_full_captured_mapping() {
    let fixtures = [
        flac(&[
            "TRACKNUMBER=20",
            "TRACKTOTAL=12",
            "DISCNUMBER=4",
            "DISCTOTAL=2",
        ]),
        flac(&["TRACKNUMBER=20/30", "TRACKTOTAL=10"]),
        mp3(
            &id3(4, &[("TRCK", b"\x0320")]),
            &ape(&[("TRACKTOTAL", b"12", 0)]),
        ),
        mp4(&[
            atom(b"trkn", &data(0, &[0, 0, 0, 0, 0, 12, 0, 0])),
            atom(b"trkn", &data(0, &[0, 0, 0, 20, 0, 0, 0, 0])),
        ]
        .concat()),
    ];
    for disabled in [
        None,
        Some(FieldId::TRACK_NUMBER),
        Some(FieldId::TRACK_TOTAL),
    ] {
        let mut registry = FieldRegistry::default();
        if let Some(id) = disabled {
            registry
                .fields
                .iter_mut()
                .find(|f| f.id == id)
                .unwrap()
                .selectors = Default::default();
        }
        for b in &fixtures {
            let full = complete_with(b, &registry);
            let source = Fixture::new(b);
            for id in [
                FieldId::TRACK_NUMBER,
                FieldId::TRACK_TOTAL,
                FieldId::DISC_NUMBER,
                FieldId::DISC_TOTAL,
            ] {
                match crate::metadata::text::read_fields_scoped(
                    &crate::import_source::identify(&source.0).unwrap(),
                    &registry,
                    Some(&[id]),
                    &AtomicBool::new(false),
                ) {
                    FieldReadOutcome::Complete { snapshot, .. } => {
                        assert_eq!(snapshot.mapping, registry);
                        assert_eq!(snapshot.fields, [field(&full, id).clone()]);
                    }
                    o => panic!("scoped numeric read: {o:?}"),
                }
            }
        }
    }
}

#[test]
fn deep_review_mp4_native_occurrences_do_not_depend_on_field_scope() {
    let bytes = mp4(&[
        atom(b"\xa9nam", &[data(1, b"Title"), data(1, b"Later title")].concat()),
        atom(b"covr", &data(13, &vec![0xff; 64 * 1024])),
        atom(b"\xa9ART", &data(1, "Artist 雪".as_bytes())),
        freeform("com.apple.iTunes", "ORIGINALARTIST", 1, b"Original"),
        atom(b"trkn", &data(0, &[0, 0, 0, 5, 0, 8, 0, 0])),
        atom(b"disk", &data(0, &[0, 0, 0, 2, 0, 3])),
    ].concat());
    let registry = FieldRegistry::default();
    let full = complete_with(&bytes, &registry);
    let fixture = Fixture::new(&bytes);
    let source = crate::import_source::identify(&fixture.0).unwrap();
    for id in [FieldId::ARTIST, FieldId::ORIGINAL_ARTIST, FieldId::TRACK_NUMBER,
        FieldId::TRACK_TOTAL, FieldId::DISC_NUMBER, FieldId::DISC_TOTAL]
    {
        let FieldReadOutcome::Complete { snapshot, stats } = read_fields_scoped(
            &source, &registry, Some(&[id]), &AtomicBool::new(false),
        ) else { panic!("Expected scoped MP4 read for {id:?}") };
        assert_eq!(snapshot.fields, [field(&full, id).clone()], "Scope changed native provenance for {id:?}");
        assert!(stats.source_bytes_requested < 8192, "Unselected artwork payload was read: {stats:?}");
    }
    assert_eq!(std::fs::read(&fixture.0).unwrap(), bytes);
}

#[test]
fn deep_review_mp4_number_diagnostic_keeps_scope_independent_occurrence() {
    let mut registry = FieldRegistry::default();
    let id = registry.add_custom("MP4 exact decimal".into()).unwrap();
    let definition = registry.fields.iter_mut().find(|f| f.id == id).unwrap();
    definition.value_kind = Some(FieldValueKind::Number);
    definition.split_values = Some(false);
    definition.selectors[NativeFamily::Mp4.index()] = vec![NativeSelector::component(1, "\u{a9}cmt")];
    let registry = registry.normalized().unwrap();
    let bytes = mp4(&[
        atom(b"\xa9nam", &[data(1, b"One"), data(1, b"Two")].concat()),
        atom(b"\xa9ART", &data(1, b"Artist")),
        atom(b"\xa9cmt", &data(1, b"5/8.9.0")),
    ].concat());
    let fixture = Fixture::new(&bytes);
    let source = crate::import_source::identify(&fixture.0).unwrap();
    let FieldReadOutcome::InvalidNumber { diagnostic: full, .. } = read_fields(
        &source, &registry, &AtomicBool::new(false),
    ) else { panic!("Expected full numeric failure") };
    let FieldReadOutcome::InvalidNumber { diagnostic: scoped, .. } = read_fields_scoped(
        &source, &registry, Some(&[id]), &AtomicBool::new(false),
    ) else { panic!("Expected scoped numeric failure") };
    assert_eq!(full, scoped);
    assert_eq!(std::fs::read(&fixture.0).unwrap(), bytes);
}

#[test]
fn deep_review_mp4_unselected_opaque_items_keep_existing_skip_semantics() {
    let bytes = mp4(&[
        atom(b"Xtra", b"opaque private metadata"),
        atom(b"\xa9nam", &data(1, b"Title")),
        atom(b"Xtr2", &[data(1, b"Unselected"), atom(b"priv", b"opaque tail")].concat()),
        atom(b"Xtr3", &[data(1, b"One"), data(1, b"Two")].concat()),
        atom(b"trkn", &data(0, &[0, 0, 0, 5, 0, 8, 0, 0])),
    ].concat());
    let registry = FieldRegistry::default();
    let full = complete_with(&bytes, &registry);
    let fixture = Fixture::new(&bytes);
    let source = crate::import_source::identify(&fixture.0).unwrap();
    for id in [FieldId::TITLE, FieldId::TRACK_NUMBER, FieldId::TRACK_TOTAL] {
        let FieldReadOutcome::Complete { snapshot, .. } = read_fields_scoped(
            &source, &registry, Some(&[id]), &AtomicBool::new(false),
        ) else { panic!("Expected scoped MP4 read for {id:?}") };
        assert_eq!(snapshot.fields, [field(&full, id).clone()]);
    }
    assert_eq!(std::fs::read(&fixture.0).unwrap(), bytes);
}

#[test]
fn deep_review_mp4_unselected_data_headers_keep_the_physical_box_limit() {
    for unknown_count in [60, 61] {
        let mut items = Vec::new();
        for _ in 0..unknown_count { items.extend(atom(b"Xtra", &data(1, b"Unselected"))); }
        items.extend(atom(b"\xa9nam", &data(1, b"Title")));
        let bytes = mp4(&items);
        match outcome(&bytes, &FieldRegistry::default()) {
            FieldReadOutcome::Complete { snapshot, .. } if unknown_count == 60 => {
                let title = &field(&snapshot, FieldId::TITLE).values[0];
                assert_eq!(title.text, "Title");
                assert_eq!(title.origin.occurrence, 121);
            }
            FieldReadOutcome::Failed { failure: ReadFailure::Limit(_), .. } if unknown_count == 61 => {}
            other => panic!("MP4 physical box limit with {unknown_count} unselected items: {other:?}"),
        }
    }
}

#[test]
fn field_text_repair_scoped_output_excludes_unrequested_count_and_text_clones() {
    let mut registry = FieldRegistry::default();
    let other = registry
        .add_custom("Same source, other field".into())
        .unwrap();
    selectors(
        &mut registry,
        other,
        NativeFamily::Vorbis,
        vec![text("ARTIST")],
    );
    for entries in [
        vec!["ARTIST=a".to_owned(); 65],
        vec![format!("ARTIST={}", "x".repeat(4096)); 7],
    ] {
        let strings: Vec<_> = entries.iter().map(String::as_str).collect();
        let b = flac(&strings);
        assert!(matches!(
            outcome(&b, &registry),
            FieldReadOutcome::Failed {
                failure: ReadFailure::Limit(_),
                ..
            }
        ));
        let source = Fixture::new(&b);
        for scope in [vec![FieldId::ARTIST], vec![]] {
            match crate::metadata::text::read_fields_scoped(
                &crate::import_source::identify(&source.0).unwrap(),
                &registry,
                Some(&scope),
                &AtomicBool::new(false),
            ) {
                FieldReadOutcome::Complete { snapshot, .. } => {
                    assert_eq!(snapshot.mapping, registry);
                    assert_eq!(snapshot.fields.len(), scope.len());
                    if !scope.is_empty() {
                        assert_eq!(texts(&snapshot, FieldId::ARTIST).len(), entries.len());
                        assert!(snapshot.fields.iter().all(|f| f.id != other));
                    }
                }
                o => panic!("bounded scoped read: {o:?}"),
            }
        }
    }
}

// The current root library feature exposes the original DB fixture graph while
// the public isolated reader harness keeps this persistence case out of scope.
#[cfg(feature = "application-queue-tests")]
#[test]
fn field_text_scoped_mapping_preserves_former_companion_and_unrelated_receipts() {
    use crate::{
        application::library_maintenance::LibraryReadIntent,
        database::{Database, import::ImportRow, metadata::TextAttempt},
        ownership::InstallationGuard,
        settings::{MetadataSettings, Settings},
        test_support::Sandbox,
        worker::SourceKind,
    };
    let sandbox = Sandbox::new("field-reader-scoped-persistence");
    let guard = std::sync::Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let db = Database::open_owned(sandbox.paths.clone(), guard.clone()).unwrap();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    let registry = settings.metadata.registry().unwrap();
    let bytes = flac(&["TRACKNUMBER=20", "NEWTRACK=8", "TRACKTOTAL=12", "DISCTOTAL=2"]);
    let file = Fixture::new(&bytes);
    let source = crate::import_source::identify(&file.0).unwrap();
    let cancel = AtomicBool::new(false);
    let row = ImportRow {
        path_key: source.path_key.clone(),
        original_path: source.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: None,
        sample_rate: None,
        channels: None,
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    let scan = db
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    let mut initial = TextAttempt::read_fields(
        read_fields(&source, &registry, &cancel),
        registry.extraction_revision,
    );
    initial.source_guard = Some(crate::import_source::open_verified(&source).unwrap());
    db.apply_text_batch(&[row], &[initial], Some(scan), &cancel)
        .unwrap();
    db.complete_root(scan).unwrap();
    let track = crate::query::TrackId::new(1).unwrap();
    let before = db.metadata_details(track, 0, None).unwrap().unwrap();
    let old_total = before
        .field_states
        .iter()
        .find(|f| f.field == FieldId::TRACK_TOTAL)
        .unwrap()
        .clone();
    let old_disc_total = before.field_states.iter().find(|f| f.field == FieldId::DISC_TOTAL).unwrap().clone();
    assert!(before.field_values.as_ref().unwrap().iter()
        .find(|v| v.field == FieldId::TRACK_TOTAL).unwrap().value.warnings
        .is_empty());
    assert!(old_total.receipt.is_some());
    let mut draft = registry.clone();
    selectors(
        &mut draft,
        FieldId::TRACK_NUMBER,
        NativeFamily::Vorbis,
        vec![text("NEWTRACK")],
    );
    let saved = draft.saved_after(&registry).unwrap();
    settings.metadata = MetadataSettings::from_registry(saved.clone()).unwrap();
    crate::settings::save_settings_owned(&sandbox.paths, &settings, &guard).unwrap();
    db.install_field_registry(&settings).unwrap();
    let captured = db
        .maintenance_capture(LibraryReadIntent::ApplyPending(
            db.maintenance_view().unwrap().pending_token,
        ))
        .unwrap();
    db.maintenance_scope(captured.operation_id).unwrap();
    let scope = db.maintenance_fields(captured.operation_id, track).unwrap();
    assert_eq!(scope, [FieldId::TRACK_NUMBER]);
    let (ceiling, count) = db
        .begin_metadata_refresh_adapter(captured.operation_id, saved.extraction_revision, ADAPTER)
        .unwrap();
    assert_eq!(count, 1);
    let target = db.metadata_target(0, ceiling).unwrap().unwrap();
    let mut attempt = TextAttempt::read_fields(
        crate::metadata::text::read_fields_scoped(
            &source,
            &captured.registry,
            Some(&scope),
            &cancel,
        ),
        saved.extraction_revision,
    );
    attempt.source_guard = Some(crate::import_source::open_verified(&source).unwrap());
    assert!(
        db.commit_metadata_refresh(&target, captured.operation_id, None, &attempt, &cancel)
            .unwrap()
    );
    db.finish_metadata_refresh(&crate::import::ImportProgress {
        request_id: captured.operation_id,
        mapping_revision: saved.extraction_revision,
        status: crate::import::ImportStatus::Completed,
        target: 1,
        processed: 1,
        committed: 1,
        ..Default::default()
    })
    .unwrap();
    db.maintenance_finish(captured.operation_id, false).unwrap();
    db.close().unwrap();
    let db = Database::open_owned(sandbox.paths.clone(), guard).unwrap();
    let after = db.metadata_details(track, 0, None).unwrap().unwrap();
    let total = after
        .field_states
        .iter()
        .find(|f| f.field == FieldId::TRACK_TOTAL)
        .unwrap();
    assert_eq!(total.basis, old_total.basis);
    assert_eq!(total.receipt, old_total.receipt);
    let disc_total = after.field_states.iter().find(|f| f.field == FieldId::DISC_TOTAL).unwrap();
    assert_eq!(disc_total.basis, old_disc_total.basis);
    assert_eq!(disc_total.receipt, old_disc_total.receipt);
    let values = after.field_values.as_ref().unwrap();
    assert_eq!(
        values
            .iter()
            .find(|v| v.field == FieldId::TRACK_TOTAL)
            .unwrap()
            .value.typed,
        Some(TypedValue::Decimal("12".into()))
    );
    let number = &values
        .iter()
        .find(|v| v.field == FieldId::TRACK_NUMBER)
        .unwrap()
        .value;
    assert_eq!(number.text, "8");
    assert_eq!(number.origin.selector, NativeSelector::component(0, "NEWTRACK"));
    assert_eq!(number.typed, Some(TypedValue::Decimal("8".into())));
    assert!(!number.warnings.contains(&ValueWarning::NumberExceedsTotal));
    assert!(after.mixed_provenance);
    assert_eq!(std::fs::read(&file.0).unwrap(), bytes);
    db.close().unwrap();
}

#[test]
fn field_text_ape_buffered_key_boundaries_preserve_value_offsets_and_refusals() {
    for key_len in [2, 30, 31, 32, 33, 63, 64, 127, 128, 254, 255] {
        let key = "K".repeat(key_len);
        for value_len in [0, 1, 33, 256 * 1024] {
            // Binary prefix lookahead is not part of the preceding ASCII key.
            let binary = vec![255; value_len];
            let b = mp3(&[], &ape(&[(&key, &binary, 2), ("ARTIST", b"kept", 0)]));
            let s = complete(&b);
            assert_eq!(texts(&s, FieldId::ARTIST), ["kept"]);
            assert_eq!(field(&s, FieldId::ARTIST).values[0].origin.occurrence, 1);
        }
        // A final empty item may end immediately after its key terminator.
        assert!(
            complete(&mp3(&[], &ape(&[(&key, b"", 0)])))
                .fields
                .iter()
                .all(|f| f.values.is_empty())
        );
    }
    for invalid in ["", "K", "K\x1f", "K\x7f", "Ké", &"K".repeat(256)] {
        assert!(matches!(
            outcome(
                &mp3(&[], &ape(&[(invalid, b"", 0)])),
                &FieldRegistry::default()
            ),
            FieldReadOutcome::Failed { .. }
        ));
    }
    let mut missing_nul = ape(&[("AB", b"", 0)]);
    missing_nul.remove(10);
    let footer = missing_nul.len() - 32;
    let size = missing_nul.len() as u32;
    missing_nul[footer + 12..footer + 16].copy_from_slice(&size.to_le_bytes());
    let mut truncated_value = ape(&[("ARTIST", b"kept", 0)]);
    truncated_value[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    for invalid in [missing_nul, truncated_value] {
        assert!(matches!(
            outcome(&mp3(&[], &invalid), &FieldRegistry::default()),
            FieldReadOutcome::Failed { .. }
        ));
    }
}

#[test]
fn field_text_ape_buffered_key_tight_mixed_carrier_budget_keeps_admission() {
    // Deliberately leave less headroom than speculative chunk lookahead would
    // consume. Buffering must preserve the original successful byte budget.
    let padding = 117 * 1024;
    let mut id3 = b"ID3\x04\0\0".to_vec();
    id3.extend(sync(padding));
    id3.extend(vec![0; padding]);
    let keys: Vec<_> = (0..127)
        .map(|i| format!("K{i:03}{}", "X".repeat(196)))
        .collect();
    let mut items: Vec<_> = keys
        .iter()
        .map(|k| (k.as_str(), b"kept".as_slice(), 0))
        .collect();
    items.push(("ARTIST", b"kept", 0));
    match outcome(&mp3(&id3, &ape(&items)), &FieldRegistry::default()) {
        FieldReadOutcome::Complete { snapshot, stats } => {
            assert_eq!(texts(&snapshot, FieldId::ARTIST), ["kept"]);
            assert!(stats.source_bytes_requested <= MAX_METADATA_BYTES + 16 * 1024);
            assert!(stats.source_bytes_requested > MAX_METADATA_BYTES + 14 * 1024);
        }
        o => panic!("tight-budget admitted source: {o:?}"),
    }
}

#[test]
fn field_text_ape_native_key_alphabet_matches_configured_selectors() {
    let mut registry = FieldRegistry::default();
    let id = registry.add_custom("APE native alphabet".into()).unwrap();
    selectors(
        &mut registry,
        id,
        NativeFamily::Ape,
        vec![text("USER=CREDIT"), text("PERSONNEL~NAME")],
    );
    for (key, expected) in [
        ("user=credit", "USER=CREDIT"),
        ("personnel~name", "PERSONNEL~NAME"),
    ] {
        let b = mp3(&[], &ape(&[(key, b"kept", 0)]));
        let s = complete_with(&b, &registry);
        assert_eq!(texts(&s, id), ["kept"]);
        assert_eq!(field(&s, id).values[0].origin.selector, text(expected));
    }
    let key = "K".repeat(128);
    selectors(&mut registry, id, NativeFamily::Ape, vec![text(&key)]);
    assert_eq!(
        texts(
            &complete_with(&mp3(&[], &ape(&[(&key, b"boundary", 0)])), &registry),
            id
        ),
        ["boundary"]
    );
    for reserved in ["ID3", "tag", "OgGs", "MP+"] {
        assert!(matches!(
            outcome(
                &mp3(&[], &ape(&[(reserved, b"ignored", 0)])),
                &FieldRegistry::default()
            ),
            FieldReadOutcome::Failed { .. }
        ));
    }
}

#[test]
fn field_text_ape_footer_precedes_payload_id3v1_lookalikes() {
    let mut id3v1 = vec![0; 128];
    id3v1[..3].copy_from_slice(b"TAG");
    let padding = vec![0; 256];
    let original = mp3(
        &[],
        &ape(&[("ARTIST", b"kept", 0), ("PADDING", &padding, 2)]),
    );
    let expected = complete(&original);
    for distance in [127, 128, 129] {
        let mut collision = original.clone();
        let at = collision.len() - distance;
        collision[at..at + 3].copy_from_slice(b"TAG");
        assert_eq!(complete(&collision), expected);
        collision.extend(&id3v1);
        assert_eq!(complete(&collision), expected);
    }
    let mut with_header = ape(&[("ARTIST", b"kept", 0)]);
    let footer = with_header.len() - 32;
    with_header[footer + 20..footer + 24].copy_from_slice(&0x80000000u32.to_le_bytes());
    let mut header = with_header[footer..].to_vec();
    header[20..24].copy_from_slice(&0xa0000000u32.to_le_bytes());
    header.extend(with_header);
    let mut wrapped = mp3(&[], &header);
    wrapped.extend(&id3v1);
    assert_eq!(texts(&complete(&wrapped), FieldId::ARTIST), ["kept"]);
    // A genuine ID3v1 tail can itself contain a marker-like string. The valid
    // APE footer before that tail still supplies unambiguous selection.
    let mut marker_tail = id3v1.clone();
    marker_tail[103..111].copy_from_slice(b"APETAGEX");
    let mut genuine = original.clone();
    genuine.extend(&marker_tail);
    assert_eq!(complete(&genuine), expected);
    for audio in [mp3(&[], &[]), vec![255, 251, 144, 0]] {
        assert!(complete(&audio).fields.iter().all(|f| f.values.is_empty()));
        let mut tagged = audio;
        tagged.extend(&id3v1);
        assert!(complete(&tagged).fields.iter().all(|f| f.values.is_empty()));
    }
}

#[test]
fn field_text_ape_malformed_or_recognizable_truncated_footer_is_not_empty() {
    let padding = vec![0; 256];
    let original = mp3(
        &[],
        &ape(&[("ARTIST", b"kept", 0), ("PADDING", &padding, 2)]),
    );
    let mut id3v1 = vec![0; 128];
    id3v1[..3].copy_from_slice(b"TAG");
    let mut malformed = Vec::new();
    for (field_offset, value) in [
        (8, 2001),
        (12, 31),
        (12, u32::MAX),
        (16, 129),
        (20, 1),
        (24, 1),
    ] {
        let mut b = original.clone();
        let at = b.len() - 128;
        b[at..at + 3].copy_from_slice(b"TAG");
        let footer = b.len() - 32;
        b[footer + field_offset..footer + field_offset + 4].copy_from_slice(&value.to_le_bytes());
        malformed.push(b.clone());
        b.extend(&id3v1);
        malformed.push(b);
    }
    // The complete marker still locates a candidate when only 8–31 footer
    // bytes survive. It must not be promoted to genuine absence.
    for missing in [1, 7, 16, 24] {
        let mut b = original.clone();
        b.truncate(b.len() - missing);
        malformed.push(b.clone());
        b.extend(&id3v1);
        malformed.push(b);
    }
    // R-M7-1: retain the actual-window truncation evidence even if a binary
    // value at the NEW EOF-128 imitates an ID3v1 suffix.
    let mut combined = original.clone();
    combined.truncate(combined.len() - 7);
    let at = combined.len() - 128;
    combined[at..at + 3].copy_from_slice(b"TAG");
    let observed = outcome(&combined, &FieldRegistry::default());
    match &observed {
        FieldReadOutcome::Complete { snapshot, stats } => println!(
            "R-M7-1 exact combined probe: Complete, selected_values={}, stats={stats:?}",
            snapshot
                .fields
                .iter()
                .map(|f| f.values.len())
                .sum::<usize>()
        ),
        FieldReadOutcome::Partial { reason, stats } => {
            println!("R-M7-1 exact combined probe: Partial({reason}), stats={stats:?}")
        }
        FieldReadOutcome::InvalidNumber { diagnostic, .. } => panic!("{diagnostic}"),
        FieldReadOutcome::Failed { failure, stats } => {
            println!("R-M7-1 exact combined probe: Failed({failure:?}), stats={stats:?}")
        }
    }
    assert!(!matches!(observed, FieldReadOutcome::Complete { .. }));
    combined.extend(&id3v1);
    malformed.push(combined);
    let footer = &original[original.len() - 32..];
    for surviving in [8, 15, 24, 27, 28, 31] {
        let mut short = vec![255, 251, 144, 0];
        short.extend(&footer[..surviving]);
        malformed.push(short.clone());
        short.extend(&id3v1);
        malformed.push(short);
    }
    for b in malformed {
        match outcome(&b, &FieldRegistry::default()) {
            FieldReadOutcome::Complete { .. } => {
                panic!("damaged APE candidate became an empty replacement")
            }
            FieldReadOutcome::Partial { stats, .. } | FieldReadOutcome::Failed { stats, .. } | FieldReadOutcome::InvalidNumber { stats, .. } => {
                assert!(stats.source_bytes_requested <= MAX_METADATA_BYTES + 16 * 1024)
            }
        }
    }
}

#[test]
fn split_values_literal_longest_unicode_preserves_native_order_and_scalar_selection() {
    let mut mapping = FieldRegistry::default();
    mapping.delimiters = Some(vec!["ab".into(), "abc".into(), "🌸".into(), ";".into()]);
    let snap = complete_with(&flac(&["ARTIST= xabcY🌸 雪 ; x ", "ARTIST=Last", "ALBUM=First; Second", "ALBUM=Ignored; scalar", "TITLE=Keep; title"]), &mapping);
    assert_eq!(texts(&snap, FieldId::ARTIST), ["x", "Y", "雪", "x", "Last"]);
    assert_eq!(texts(&snap, FieldId::ALBUM), ["First", "Second"]);
    assert!(field(&snap, FieldId::ALBUM).values.iter().all(|v| v.warnings.contains(&ValueWarning::ScalarConflict)));
    assert_eq!(texts(&snap, FieldId::TITLE), ["Keep; title"]);
    assert_eq!(field(&snap, FieldId::ARTIST).values[0].origin, field(&snap, FieldId::ARTIST).values[3].origin);
    mapping.delimiters.as_mut().unwrap().reverse();
    assert_eq!(complete_with(&flac(&["ARTIST=xabcY"]), &mapping).fields.iter().find(|f| f.id == FieldId::ARTIST).unwrap().values.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), ["x", "Y"]);
}
#[test]
fn split_values_off_native_multivalue_and_delimiter_only_winner_do_not_fall_back() {
    let mut mapping = FieldRegistry::default();
    mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().split_values = Some(false);
    let snap = complete_with(&flac(&["ARTIST= A; B ", "ARTIST=C"]), &mapping);
    assert_eq!(texts(&snap, FieldId::ARTIST), [" A; B ", "C"]);
    let artist = mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap();
    artist.split_values = Some(true);
    artist.selectors[0].push(text("ALT"));
    let snap = complete_with(&flac(&["ARTIST=;;;", "ALT=Fallback"]), &mapping);
    assert!(texts(&snap, FieldId::ARTIST).is_empty());
    mapping.delimiters = Some(vec![]);
    assert_eq!(texts(&complete_with(&flac(&["ARTIST=A;B"]), &mapping), FieldId::ARTIST), ["A;B"]);
}
#[test]
fn split_values_typed_projections_and_original_pair_are_retained() {
    let snap = complete(&flac(&["DATE=2020; 2021", "TRACKNUMBER=3/12"]));
    let dates = &field(&snap, FieldId::DATE).values;
    assert_eq!(dates.len(), 2);
    assert!(dates.iter().all(|v| matches!(v.typed, Some(TypedValue::Date(_))) && !v.warnings.contains(&ValueWarning::InvalidDate)));
    assert_eq!(texts(&snap, FieldId::TRACK_NUMBER), ["3"]);
    assert_eq!(typed(&snap, FieldId::TRACK_NUMBER), Some(TypedValue::Decimal("3".into())));
    let total = &field(&snap, FieldId::TRACK_TOTAL).values[0];
    assert_eq!(total.text, "12");
    assert_eq!(total.origin.original_text.as_deref(), Some("3/12"));
}
#[test]
fn split_values_expansion_exact_limit_overflow_and_native_id3_boundaries() {
    let exactly = vec!["a"; 128].join(";");
    let snap = complete(&flac(&[&format!("ARTIST={exactly}")]));
    assert_eq!(field(&snap, FieldId::ARTIST).values.len(), 128);
    let too_many = vec!["a"; 129].join(";");
    assert!(matches!(outcome(&flac(&[&format!("ARTIST={too_many}")]), &FieldRegistry::default()), FieldReadOutcome::Failed { failure: ReadFailure::Limit(_), .. }));
    let snap = complete(&mp3(&id3(4, &[("TPE1", b"\x03A;B\0C;D")]), &[]));
    assert_eq!(texts(&snap, FieldId::ARTIST), ["A", "B", "C", "D"]);
    let origins = &field(&snap, FieldId::ARTIST).values;
    assert!(origins.iter().all(|v| v.origin.id3_version == Some(4)));
}

#[test]
fn field_text_numeric_projection_and_provenance_share_snapshot_budget() {
    let original = "9".repeat(4096);
    let bytes = flac(&[&format!("TRACKNUMBER={original}")]);
    let mut registry = FieldRegistry::default();
    let admitted = complete_with(&bytes, &registry);
    assert_eq!(texts(&admitted, FieldId::TRACK_NUMBER), [original]);
    for i in 0..4 {
        let id = registry.add_custom(format!("Number {i}")).unwrap();
        registry.fields.last_mut().unwrap().value_kind = Some(FieldValueKind::Number);
        selectors(&mut registry, id, NativeFamily::Vorbis, vec![text("TRACKNUMBER")]);
    }
    assert!(matches!(outcome(&bytes, &registry),
        FieldReadOutcome::Failed {failure:ReadFailure::Limit(_),..}));
}


#[test]
fn field_text_shared_candidates_charge_only_final_fragments_across_fields() {
    let mut mapping = FieldRegistry::default();
    for i in 0..3 {
        let id = mapping.add_custom(format!("Shared artist {i}")).unwrap();
        selectors(&mut mapping, id, NativeFamily::Vorbis, vec![text("ARTIST")]);
    }
    let entry = format!("ARTIST={}", "雪".repeat(1365) + "x");
    let bytes = flac(&[&entry, &entry, &entry]);
    let snapshot = complete_with(&bytes, &mapping);
    assert_eq!(snapshot.fields.iter().map(|f| f.values.len()).sum::<usize>(), 12);
    assert_eq!(snapshot.fields.iter().flat_map(|f| &f.values).map(|v| v.text.len()).sum::<usize>(), 48 * 1024);
    let artists = &field(&snapshot, FieldId::ARTIST).values;
    for definition in mapping.fields.iter().filter(|f| !FieldId::INITIAL_FIELDS.contains(&f.id)) {
        assert_eq!(&field(&snapshot, definition.id).values, artists);
    }
    let id = mapping.add_custom("One over the output budget".into()).unwrap();
    selectors(&mut mapping, id, NativeFamily::Vorbis, vec![text("ARTIST")]);
    assert!(matches!(outcome(&bytes, &mapping), FieldReadOutcome::Failed { failure: ReadFailure::Limit(_), .. }));
}

#[test]
fn deep_review_text_sort_framing_exact_limit_and_one_byte_over() {
    // 128 value terminators plus the class/list terminator use 130 bytes.
    // The selected text remains below 48 KiB in both cases.
    for (last_length, admitted) in [(413, true), (414, false)] {
        let mut entries = vec![format!("ARTIST={}", "x".repeat(383)); 127];
        entries.push(format!("ARTIST={}", "y".repeat(last_length)));
        let refs: Vec<_> = entries.iter().map(String::as_str).collect();
        match outcome(&flac(&refs), &FieldRegistry::default()) {
            FieldReadOutcome::Complete { snapshot, .. } if admitted => {
                let artist = field(&snapshot, FieldId::ARTIST);
                assert_eq!(artist.values.len(), 128);
                assert_eq!(crate::library_fields::snapshot::field_sort_key(artist).unwrap().len(), 49_184);
            }
            FieldReadOutcome::Failed { failure: ReadFailure::Limit(_), .. } if !admitted => {}
            other => panic!("Sort-key framing boundary {last_length}: {other:?}"),
        }
    }
}

#[test]
fn deep_review_native_list_last_admitted_position_and_one_over() {
    for blanks in [127, 128] {
        let mut native = vec![0; blanks];
        native.push(b'5');
        let mut id3_payload = vec![3];
        id3_payload.extend_from_slice(&native);
        let fixtures = [
            mp3(&id3(4, &[("TRCK", &id3_payload)]), &[]),
            mp3(&[], &ape(&[("TRACK", &native, 0)])),
        ];
        for bytes in fixtures {
            match outcome(&bytes, &FieldRegistry::default()) {
                FieldReadOutcome::Complete { snapshot, .. } if blanks == 127 => {
                    let selected = &field(&snapshot, FieldId::TRACK_NUMBER).values[0];
                    assert_eq!(selected.text, "5");
                    assert_eq!(selected.origin.value_position, Some(127));
                }
                FieldReadOutcome::Failed { failure: ReadFailure::Limit(_), .. } if blanks == 128 => {}
                other => panic!("Native list boundary with {blanks} blanks: {other:?}"),
            }
        }
    }
}

#[test]
fn field_text_shared_delimiter_only_winners_are_not_raw_candidate_overflow() {
    let mut mapping = FieldRegistry::default();
    mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors[0].push(text("ALT"));
    for i in 0..20 {
        let id = mapping.add_custom(format!("Erased shared artist {i}")).unwrap();
        selectors(&mut mapping, id, NativeFamily::Vorbis, vec![text("ARTIST"), text("ALT")]);
        mapping.fields.iter_mut().find(|f| f.id == id).unwrap().split_values = Some(true);
    }
    let entry = format!("ARTIST={}", ";".repeat(4096));
    // Original carrier bytes and the Lofty view share the 128-KiB read budget.
    let mut entries = vec![entry.as_str(); 15];
    entries.push("ALT=Must not win");
    let snapshot = complete_with(&flac(&entries), &mapping);
    assert_eq!(snapshot.fields.len(), 33);
    assert!(snapshot.fields.iter().all(|f| f.values.is_empty()));
}

#[test]
fn field_text_literal_numbers_and_text_preserve_native_occurrences() {
    let cancel = AtomicBool::new(false);
    let mut mapping = FieldRegistry::default();
    let number = FieldId::TRACK_NUMBER;
    let kind = FieldValueKind::Number;
    selectors(&mut mapping, number, NativeFamily::Vorbis, vec![
        NativeSelector::parse_line(r#"literal:"TRACKNUMBER""#, NativeFamily::Vorbis, kind).unwrap(),
    ]);
    let snap = complete_with(&flac(&["TRACKNUMBER= \t ", "TRACKNUMBER= 005.50 ", "TRACKNUMBER=8"]), &mapping);
    let value = &field(&snap, number).values[0];
    assert_eq!(value.text, "5.5");
    assert_eq!(value.origin.occurrence, 1);
    assert_eq!(value.origin.original_text.as_deref(), Some(" 005.50 "));
    for raw in ["05/08", "5/é", "\u{a0}", "\t5"] {
        assert!(matches!(outcome(&flac(&[&format!("TRACKNUMBER={raw}")]), &mapping), FieldReadOutcome::InvalidNumber { .. }));
    }

    for (family, bytes, key) in [
        (NativeFamily::Id3v2, mp3(&id3(4, &[("TRCK", b"\x03 \0/08\x00-7/9")]), &[]), "TRCK"),
        (NativeFamily::Ape, mp3(&[], &ape(&[("TRACK", b" \0/08\x00-7/9", 0)])), "TRACK"),
    ] {
        let mut registry = FieldRegistry::default();
        selectors(&mut registry, number, family, vec![
            NativeSelector::component(0, key), NativeSelector::component(1, key),
        ]);
        let snapshot = complete_with(&bytes, &registry);
        let value = &field(&snapshot, number).values[0];
        assert_eq!(value.text, "8");
        assert_eq!(value.origin.value_position, Some(1));
        assert_eq!(value.origin.original_text.as_deref(), Some("/08"));
        assert_eq!(value.origin.selector.component_index(), Some(1));
    }

    for (id, kind) in [(FieldId::ALBUM, FieldValueKind::Text), (FieldId::ARTIST, FieldValueKind::TextList)] {
        selectors(&mut mapping, id, NativeFamily::Id3v2, vec![
            NativeSelector::parse_line(r#"literal:TXXX:" Exact: description ""#, NativeFamily::Id3v2, kind).unwrap(),
        ]);
    }
    let frame = "\u{3} Exact: description \0 \0雪, 月; \0雪, 月; ";
    let snap = complete_with(&mp3(&id3(4, &[("TXXX", frame.as_bytes())]), &[]), &mapping);
    assert_eq!(texts(&snap, FieldId::ALBUM), ["雪, 月; "]);
    assert_eq!(texts(&snap, FieldId::ARTIST), ["雪, 月; ", "雪, 月; "]);
    let values = &field(&snap, FieldId::ARTIST).values;
    assert_eq!(values[0].origin.occurrence, values[1].origin.occurrence);
    assert_eq!(values[0].origin.value_position, Some(1));
    assert_eq!(values[1].origin.value_position, Some(2));

    selectors(&mut mapping, number, NativeFamily::Vorbis, vec![NativeSelector::component(4096, "TRACKNUMBER")]);
    let fixture = Fixture::new(&flac(&[&format!("TRACKNUMBER={}", "/".repeat(4096))]));
    let source = crate::import_source::identify(&fixture.0).unwrap();
    let FieldReadOutcome::Complete { snapshot, .. } = read_fields_scoped(&source, &mapping, Some(&[number]), &cancel)
    else { panic!("empty component at index 4096 must complete") };
    assert!(texts(&snapshot, number).is_empty());
}

fn deep_numeric_carriers(values: &[&str]) -> Vec<(NativeFamily, NativeSelector, Vec<u8>)> {
    let comments: Vec<_> = values.iter().map(|v| format!("NUMBER={v}")).collect();
    let comments: Vec<_> = comments.iter().map(String::as_str).collect();
    let ordinary: Vec<Vec<u8>> = values.iter().map(|v| [b"\x03".as_slice(), v.as_bytes()].concat()).collect();
    let ordinary: Vec<_> = ordinary.iter().map(|v| ("TRCK", v.as_slice())).collect();
    let user: Vec<Vec<u8>> = values.iter().map(|v| format!("\u{3}Exact: 数値\0{v}").into_bytes()).collect();
    let user: Vec<_> = user.iter().map(|v| ("TXXX", v.as_slice())).collect();
    let ape_values: Vec<_> = values.iter().map(|v| ("NUMBER", v.as_bytes(), 0)).collect();
    let mp4_values: Vec<u8> = values.iter().flat_map(|v| atom(b"\xa9nam", &data(1, v.as_bytes()))).collect();
    let freeform_values: Vec<u8> = values.iter().flat_map(|v| freeform("org.example", "Exact: 数値", 1, v.as_bytes())).collect();
    let info_values: Vec<_> = values.iter().map(|v| (b"ICMT", *v)).collect();
    vec![
        (NativeFamily::Vorbis, text("NUMBER"), flac(&comments)),
        (NativeFamily::Id3v2, text("TRCK"), mp3(&id3(4, &ordinary), &[])),
        (NativeFamily::Id3v2, NativeSelector::Id3UserText { description: "Exact: 数値".into() }, mp3(&id3(4, &user), &[])),
        (NativeFamily::Ape, text("NUMBER"), mp3(&[], &ape(&ape_values))),
        (NativeFamily::Mp4, text("©nam"), mp4(&mp4_values)),
        (NativeFamily::Mp4, NativeSelector::Mp4Freeform { mean: "org.example".into(), name: "Exact: 数値".into() }, mp4(&freeform_values)),
        (NativeFamily::RiffInfo, text("ICMT"), wav(&info(&info_values), false)),
    ]
}

#[test]
fn deep_review_numeric_selection_matrix_across_native_carriers() {
    // The shared fixture also runs through the external public-API harness;
    // reason text is public without reaching into the private decimal module.
    const MALFORMED: &str = "requested value is not a signed decimal";
    const NON_ASCII: &str = "selected source contains non-ASCII characters";
    // Each column is a component, followed by a literal whole-value read.
    let cases: &[(&[&str], [Result<Option<&str>, &str>; 4])] = &[
        (&["", " \t\r\n", " /08 ", "05/10"], [Ok(None), Ok(Some("8")), Ok(None), Err(MALFORMED)]),
        (&["5.5.5/08", "9/10"], [Err(MALFORMED), Ok(Some("8")), Ok(None), Err(MALFORMED)]),
        (&["05/08雪", "9/10"], [Err(NON_ASCII), Err(NON_ASCII), Err(NON_ASCII), Err(NON_ASCII)]),
        (&["-00.00/+0"], [Ok(Some("0")), Ok(Some("0")), Ok(None), Err(MALFORMED)]),
        (&[" \t\r\n"], [Ok(None), Ok(None), Ok(None), Ok(None)]),
        (&[" 005.50 "], [Ok(Some("5.5")), Ok(None), Ok(None), Ok(Some("5.5"))]),
        (&[".5/5./5.0"], [Ok(Some("0.5")), Ok(Some("5")), Ok(Some("5")), Err(MALFORMED)]),
        (&["1e3"], [Ok(Some("1")), Ok(Some("3")), Ok(None), Err(MALFORMED)]),
    ];
    for &(values, expected) in cases {
        for (family, identity, bytes) in deep_numeric_carriers(values) {
            let file = Fixture::new(&bytes);
            let source = crate::import_source::identify(&file.0).unwrap();
            let mut mapping = FieldRegistry::default();
            let id = mapping.add_custom("Deep numeric field".into()).unwrap();
            for (index, expected) in expected.into_iter().enumerate() {
                let definition = mapping.fields.last_mut().unwrap();
                definition.value_kind = Some(FieldValueKind::Number);
                definition.split_values = Some(false);
                definition.selectors = Default::default();
                let selector = if index == 3 {
                    NativeSelector::Literal { identity: Box::new(identity.clone()) }
                } else {
                    NativeSelector::Component { index: index as u16, identity: Box::new(identity.clone()) }
                };
                definition.selectors[family.index()] = vec![selector.clone()];
                match read_fields_scoped(&source, &mapping, Some(&[id]), &AtomicBool::new(false)) {
                    FieldReadOutcome::Complete { snapshot, .. } => {
                        let expected = expected.unwrap_or_else(|e| panic!("Expected {e:?}: {family:?} {values:?} {index}"));
                        assert_eq!(texts(&snapshot, id), expected.into_iter().collect::<Vec<_>>(), "{family:?} {values:?} {index}");
                        if let Some(value) = field(&snapshot, id).values.first() { assert_eq!(value.origin.selector, selector); }
                    }
                    FieldReadOutcome::InvalidNumber { diagnostic, .. } => {
                        assert_eq!(Err(diagnostic.reason.to_string()), expected.map_err(str::to_owned), "{family:?} {values:?} {index}");
                        assert_eq!(diagnostic.field, id);
                        assert_eq!(diagnostic.selector, selector);
                    }
                    outcome => panic!("{family:?} {values:?} {index}: {outcome:?}"),
                }
            }
            assert_eq!(std::fs::read(&file.0).unwrap(), bytes);
        }
    }
}

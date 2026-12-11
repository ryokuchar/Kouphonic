//! Regression expectations for independent review F1-F4. Existing review fixtures
//! are read-only inputs; additions use the ordinary disposable fixture builder.
use super::*;

#[test]
fn metadata_text_review_utf16be_width() {
    let mapping = Mapping::defaults(51).unwrap();
    let fixture_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/artifacts/metadata-lofty-adapter-review-20261018-r1/rereview-r2/bridge-fixtures")
        .canonicalize()
        .unwrap();
    for name in [
        "be-valid-control",
        "be-odd-suffix",
        "be-one-byte",
        "le-odd-control",
        "be-surrogate-control",
        "be-ordinary-one-byte",
    ] {
        let path = fixture_root.join(format!("{name}-雪.wav"));
        let original = std::fs::read(&path).unwrap();
        let source = import_source::identify(&path).unwrap();
        let result = read_source(&source, &mapping, &AtomicBool::new(false));
        assert_eq!(std::fs::read(path).unwrap(), original);
        println!("WIDTH {name}: {result:?}");
        match name {
            "be-valid-control" => {
                let s = snapshot(result);
                assert_eq!(values(&s, FieldId::Date), ["2024"]);
                assert_eq!(
                    s.field(FieldId::Date).values[0].typed,
                    Some(TypedValue::Date(CalendarDate {
                        year: 2024,
                        month: None,
                        day: None
                    }))
                );
            }
            "le-odd-control" | "be-surrogate-control" => assert!(matches!(
                result,
                ReadOutcome::Failed {
                    failure: ReadFailure::Malformed(_),
                    ..
                }
            )),
            _ => assert!(matches!(
                result,
                ReadOutcome::Failed {
                    failure: ReadFailure::Malformed("odd-byte ID3 UTF-16BE text"),
                    ..
                }
            )),
        }
    }
    let with_info = |frame: &str, payload: &[u8]| {
        wav(
            false,
            &[
                info(&[(b"ICRD", "2000"), (b"IART", "INFO Artist")]),
                chunk(b"id3 ", &id3(4, &[(frame, payload)])),
            ]
            .concat(),
        )
    };
    // Valid empty and literal/list payloads must retain their full semantics;
    // byte-width validation is not an application-authored UTF decoder.
    for frame in ["TDRC", "TPE1"] {
        let s = snapshot(outcome(&with_info(frame, &[2]), &mapping));
        assert_eq!(
            values(
                &s,
                if frame == "TDRC" {
                    FieldId::Date
                } else {
                    FieldId::Artist
                }
            ),
            [if frame == "TDRC" {
                "2000"
            } else {
                "INFO Artist"
            }]
        );
    }
    let text = "2024-01-02T03:04:05Z\x002025-02\x002025-02";
    let mut payload = vec![2];
    for unit in text.encode_utf16() {
        payload.extend(unit.to_be_bytes());
    }
    for frame in ["TDRC", "TPE1"] {
        let m = Mapping::new(52, vec![Selector::new(Family::Id3v2, frame, None).unwrap()]).unwrap();
        let s = snapshot(outcome(&with_info(frame, &payload), &m));
        assert_eq!(
            values(&s, FieldId::Artist),
            ["2024-01-02T03:04:05Z", "2025-02", "2025-02"]
        );
        let mut malformed = payload.clone();
        malformed.push(255);
        assert!(matches!(
            outcome(&with_info(frame, &malformed), &m),
            ReadOutcome::Failed {
                failure: ReadFailure::Malformed("odd-byte ID3 UTF-16BE text"),
                ..
            }
        ));
    }
    // Custom text shares the same guard before description/content decoding.
    let mut custom = vec![2];
    for unit in "ARTIST\0Full\0Second".encode_utf16() {
        custom.extend(unit.to_be_bytes());
    }
    let m = Mapping::new(
        53,
        vec![
            Selector::new(Family::Id3v2, "TXXX", Some("ARTIST")).unwrap(),
            Selector::new(Family::RiffInfo, "IART", None).unwrap(),
        ],
    )
    .unwrap();
    let s = snapshot(outcome(&with_info("TXXX", &custom), &m));
    assert_eq!(values(&s, FieldId::Artist), ["Full", "Second"]);
    custom.push(255);
    assert!(matches!(
        outcome(&with_info("TXXX", &custom), &m),
        ReadOutcome::Failed {
            failure: ReadFailure::Malformed("odd-byte ID3 UTF-16BE text"),
            ..
        }
    ));
}

fn reviewed(name: &str, mapping: &Mapping) -> ReadOutcome {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/artifacts/metadata-lofty-adapter-review-20261018-r1/fixtures")
        .join(format!("{name}-雪.bin"))
        .canonicalize()
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    let source = import_source::identify(&path).unwrap();
    let result = read_source(&source, mapping, &AtomicBool::new(false));
    assert_eq!(std::fs::read(path).unwrap(), before);
    println!("REPAIRED {name}: {result:?}");
    result
}
fn snapshot(result: ReadOutcome) -> Snapshot {
    match result {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        other => panic!("expected complete: {other:?}"),
    }
}

#[test]
fn metadata_text_review_f1_original_vorbis_nul() {
    let mapping = Mapping::new(
        21,
        vec![
            Selector::new(Family::Vorbis, "ARTIST", None).unwrap(),
            Selector::new(Family::Vorbis, "ARTISTS", None).unwrap(),
        ],
    )
    .unwrap();
    for name in [
        "nul-vorbis-empty",
        "nul-vorbis-suffix",
        "nul-vorbis-interior",
    ] {
        assert!(matches!(
            reviewed(name, &mapping),
            ReadOutcome::Failed {
                failure: ReadFailure::Malformed("Vorbis text NUL"),
                ..
            }
        ));
    }
    // Default mapping must also refuse a clear; picture comments deliberately
    // remain outside the text slice even when their ignored payload has NULs.
    assert!(matches!(
        reviewed("nul-vorbis-empty", &Mapping::defaults(22).unwrap()),
        ReadOutcome::Failed { .. }
    ));
    let s = complete(&flac(
        &["TITLE=Fine", "METADATA_BLOCK_PICTURE=\0", "COVERART=\0"],
        0,
    ));
    assert_eq!(values(&s, FieldId::Title), ["Fine"]);
    let s = complete(&flac(&["ARTIST=\u{2003}", "TITLE="], 0));
    assert!(values(&s, FieldId::Artist).is_empty());
}

#[test]
fn metadata_text_review_f2_full_timestamp_text_and_lists() {
    let mapping = Mapping::defaults(23).unwrap();
    for (name, expected) in [
        ("date-full", "2024-01-02T03:04:05"),
        ("date-z", "2024-01-02T03:04:05Z"),
        ("date-suffix", "2024-01-02T03:04:05garbage"),
        ("date-multiple", "2024-01-02T03:04:05"),
        ("date-empty", "2000"),
        ("date-blank", "2000"),
        ("date-invalid-calendar", "2023-02-29"),
    ] {
        let s = snapshot(reviewed(name, &mapping));
        assert_eq!(values(&s, FieldId::Date), [expected]);
        let v = &s.field(FieldId::Date).values[0];
        assert_eq!(
            v.warnings.contains(&ValueWarning::ScalarConflict),
            name == "date-multiple"
        );
        if name != "date-empty" && name != "date-blank" {
            assert_eq!(v.typed, None);
        }
    }
    let list_mapping = Mapping::new(
        24,
        vec![Selector::new(Family::Id3v2, "TDRC", None).unwrap()],
    )
    .unwrap();
    let s = snapshot(reviewed("date-multiple", &list_mapping));
    assert_eq!(
        values(&s, FieldId::Artist),
        ["2024-01-02T03:04:05", "2025-02-03T04:05:06"]
    );
    // All five upstream timestamp IDs use the same public native text decoder,
    // including original UTF-16/BOM values and repeated lists.
    for key in ["TDEN", "TDOR", "TDRC", "TDRL", "TDTG"] {
        let text = "2024-01-02T03:04:05Z\x002025-02\x002025-02";
        for encoding in [0u8, 1, 2, 3] {
            let mut body = vec![encoding];
            match encoding {
                1 => {
                    body.extend([255, 254]);
                    for unit in text.encode_utf16() {
                        body.extend(unit.to_le_bytes());
                    }
                }
                2 => {
                    for unit in text.encode_utf16() {
                        body.extend(unit.to_be_bytes());
                    }
                }
                _ => body.extend(text.as_bytes()),
            }
            let bytes = wav(false, &chunk(b"id3 ", &id3(4, &[(key, &body)])));
            let m =
                Mapping::new(25, vec![Selector::new(Family::Id3v2, key, None).unwrap()]).unwrap();
            let s = snapshot(outcome(&bytes, &m));
            assert_eq!(
                values(&s, FieldId::Artist),
                ["2024-01-02T03:04:05Z", "2025-02", "2025-02"]
            );
        }
    }
    let duplicate = id3(4, &[("TDRC", b"\x032024"), ("TDRC", b"\x032025")]);
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &duplicate)), &mapping),
        ReadOutcome::Partial { .. }
    ));
    let malformed = id3(4, &[("TDRC", &[3, 255])]);
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &malformed)), &mapping),
        ReadOutcome::Failed { .. }
    ));
    let large = format!("\x03{}", "x".repeat(4097));
    let tag = id3(4, &[("TDRC", large.as_bytes())]);
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &tag)), &mapping),
        ReadOutcome::Failed {
            failure: ReadFailure::Limit(_),
            ..
        }
    ));
    let mut compressed = id3(4, &[("TDRC", b"\x032024")]);
    compressed[19] = 8;
    assert!(matches!(
        outcome(&wav(false, &chunk(b"id3 ", &compressed)), &mapping),
        ReadOutcome::Partial { .. }
    ));
}

#[test]
fn metadata_text_review_f3_structured_credits_are_not_selectable() {
    let mapping = Mapping::defaults(26).unwrap();
    for key in ["TMCL", "TIPL"] {
        let s = snapshot(reviewed(key, &mapping));
        assert_eq!(values(&s, FieldId::Artist), ["Artist"]);
        assert_eq!(values(&s, FieldId::Title), ["Title"]);
        assert_eq!(
            Selector::new(Family::Id3v2, key, None),
            Err(MappingError::UnsupportedSelector)
        );
    }
    assert_eq!(
        Selector::new(Family::Id3v2, "IPL", None),
        Err(MappingError::UnsupportedSelector)
    );
    for (version, key) in [(2, "IPL"), (3, "IPLS"), (4, "TMCL"), (4, "TIPL")] {
        let b = wav(
            false,
            &chunk(
                b"id3 ",
                &id3(
                    version,
                    &[
                        (key, b"\0guitar\0Person\0"),
                        (if version == 2 { "TP1" } else { "TPE1" }, b"\0Artist"),
                    ],
                ),
            ),
        );
        let s = complete(&b);
        assert_eq!(values(&s, FieldId::Artist), ["Artist"]);
    }
}

#[test]
fn metadata_text_review_f4_aliases_match_original_v22_bytes() {
    for key in ["TYE", "TDRC"] {
        let m = Mapping::new(27, vec![Selector::new(Family::Id3v2, key, None).unwrap()]).unwrap();
        let s = snapshot(reviewed(&format!("alias-{key}"), &m));
        assert_eq!(values(&s, FieldId::Artist), ["2024"]);
    }
    let m = Mapping::new(
        28,
        vec![Selector::new(Family::Id3v2, "TYER", None).unwrap()],
    )
    .unwrap();
    assert!(values(&snapshot(reviewed("alias-TYER", &m)), FieldId::Artist).is_empty());
    let s = snapshot(outcome(
        &wav(false, &chunk(b"id3 ", &id3(3, &[("TYER", b"\x002024")]))),
        &m,
    ));
    assert_eq!(values(&s, FieldId::Artist), ["2024"]);
    // Exhaust every three-character alias in the pinned upgrade_v2 table whose
    // canonical frame is selectable ordinary/custom/timestamp text.
    for key in [
        "TAL", "TBP", "TCM", "TCO", "TCP", "TCR", "TDY", "TEN", "TFT", "TKE", "TLA", "TLE", "TMT",
        "TOA", "TOF", "TOL", "TOR", "TOT", "TP1", "TP2", "TP3", "TP4", "TPA", "TPB", "TRC", "TRD",
        "TRK", "TS2", "TSA", "TSC", "TSP", "TSS", "TST", "TT1", "TT2", "TT3", "TXT", "TXX", "TYE",
        "TCT", "TDS", "TID", "TDR",
    ] {
        let canonical = lofty::id3::v2::upgrade_v2(key).unwrap();
        let custom = canonical == "TXXX";
        let selector = Selector::new(Family::Id3v2, key, custom.then_some("ALIAS")).unwrap();
        assert_eq!(selector.key(), canonical);
        let m = Mapping::new(29, vec![selector]).unwrap();
        let bytes = wav(
            false,
            &chunk(
                b"id3 ",
                &id3(
                    2,
                    &[(
                        key,
                        if custom {
                            b"\0ALIAS\x002024"
                        } else {
                            b"\x002024"
                        },
                    )],
                ),
            ),
        );
        let s = snapshot(outcome(&bytes, &m));
        assert_eq!(values(&s, FieldId::Artist), ["2024"], "alias {key}");
        assert_eq!(s.field(FieldId::Artist).values[0].selector.key(), canonical);
        assert_eq!(s.field(FieldId::Artist).values[0].id3_version, Some(2));
    }
    // Reuse the review's remaining four controls as well as its adverse cases.
    let s = snapshot(reviewed(
        "unicode-utf16-list",
        &Mapping::defaults(30).unwrap(),
    ));
    assert_eq!(values(&s, FieldId::Artist), ["雪", "𝄞", "雪"]);
    for (name, number, total) in [
        ("number-pair-overridden", None, Some(TypedValue::Number(12))),
        ("number-invalid-pair-overridden", None, None),
        (
            "number-control",
            Some(TypedValue::Number(9)),
            Some(TypedValue::Number(12)),
        ),
    ] {
        let s = snapshot(reviewed(name, &Mapping::defaults(31).unwrap()));
        assert_eq!(s.field(FieldId::TrackNumber).values[0].typed, number);
        assert_eq!(s.field(FieldId::TrackTotal).values[0].typed, total);
    }
}

//! Independent review observations. Included only by a temporary test-only overlay.
use super::*;

fn observe(name: &str, bytes: &[u8], mapping: &Mapping) -> ReadOutcome {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/artifacts/metadata-lofty-adapter-review-20261018-r1/fixtures");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!("{name}-雪.bin"));
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
    file.write_all(bytes).unwrap();
    drop(file);
    let source = import_source::identify(&path).unwrap();
    let result = read_source(&source, mapping, &AtomicBool::new(false));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    println!("CASE {name}: {result:?}");
    result
}

#[test]
fn independent_review_id3_ordinary_structured_and_aliases() {
    let mapping = Mapping::defaults(11).unwrap();
    for key in ["TMCL", "TIPL"] {
        let bytes = wav(false, &chunk(b"id3 ", &id3(4, &[
            ("TPE1", b"\x03Artist"), ("TIT2", b"\x03Title"),
            (key, b"\x03guitar\0Person\0"),
        ])));
        assert!(matches!(observe(key, &bytes, &mapping), ReadOutcome::Partial { .. }));
    }
    let bytes = wav(false, &chunk(b"id3 ", &id3(2, &[("TYE", b"\x002024")])));
    for key in ["TYE", "TYER", "TDRC"] {
        let m = Mapping::new(12, vec![Selector::new(Family::Id3v2, key, None).unwrap()]).unwrap();
        let ReadOutcome::Complete { snapshot, .. } = observe(&format!("alias-{key}"), &bytes, &m) else { panic!() };
        assert_eq!(values(&snapshot, FieldId::Artist), if key == "TDRC" { vec!["2024"] } else { vec![] });
    }
    assert!(Selector::new(Family::Id3v2, "TP3", None).is_err());
    assert!(Selector::new(Family::Id3v2, "TPE3", None).is_ok());
}

#[test]
fn independent_review_id3_timestamp_consumption_and_blank() {
    let mapping = Mapping::defaults(13).unwrap();
    for (name, text) in [
        ("date-full", "2024-01-02T03:04:05"),
        ("date-z", "2024-01-02T03:04:05Z"),
        ("date-suffix", "2024-01-02T03:04:05garbage"),
        ("date-multiple", "2024-01-02T03:04:05\02025-02-03T04:05:06"),
        ("date-empty", ""),
        ("date-blank", "   "),
        ("date-invalid-calendar", "2023-02-29"),
    ] {
        let mut body = vec![3];
        body.extend(text.as_bytes());
        let bytes = wav(false, &[
            info(&[(b"ICRD", "2000"), (b"IART", "INFO Artist")]),
            chunk(b"id3 ", &id3(4, &[("TDRC", &body), ("TPE1", b"\x03Artist")])),
        ].concat());
        let _ = observe(name, &bytes, &mapping);
    }
}

#[test]
fn independent_review_number_total_override() {
    let mapping = Mapping::defaults(14).unwrap();
    for (name, items) in [
        ("number-pair-overridden", vec!["TRACKNUMBER=9/2", "TRACKTOTAL=12"]),
        ("number-invalid-pair-overridden", vec!["TRACKNUMBER=3/0", "TRACKTOTAL=12"]),
        ("number-control", vec!["TRACKNUMBER=9/12", "TRACKTOTAL=12"]),
    ] {
        let _ = observe(name, &flac(&items, 0), &mapping);
    }
}

#[test]
fn independent_review_nul_and_utf16_followup() {
    let mapping = Mapping::new(15, vec![
        Selector::new(Family::Vorbis, "ARTIST", None).unwrap(),
        Selector::new(Family::Vorbis, "ARTISTS", None).unwrap(),
    ]).unwrap();
    for (name, items) in [
        ("nul-vorbis-empty", vec!["ARTIST=\0", "ARTISTS=Fallback"]),
        ("nul-vorbis-suffix", vec!["TITLE=Alpha\0"]),
        ("nul-vorbis-interior", vec!["TITLE=Alpha\0Hidden"]),
    ] {
        let bytes = flac(&items, 0);
        let result = observe(name, &bytes, &mapping);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("dev/artifacts/metadata-lofty-adapter-review-20261018-r1/fixtures");
        let source = import_source::identify(&root.join(format!("{name}-雪.bin"))).unwrap();
        let technical = crate::metadata::probe_source(&source, &AtomicBool::new(false));
        println!("TECHNICAL {name}: {technical:?}");
        assert!(technical.is_err());
        if name == "nul-vorbis-interior" {
            assert!(matches!(result, ReadOutcome::Failed { .. }));
        } else {
            assert!(matches!(result, ReadOutcome::Complete { .. }));
        }
    }
    let mut utf16 = vec![1, 255, 254];
    for unit in "雪\0𝄞\0雪".encode_utf16() { utf16.extend(unit.to_le_bytes()); }
    let bytes = wav(false, &chunk(b"id3 ", &id3(4, &[("TPE1", &utf16)])));
    let ReadOutcome::Complete { snapshot, .. } = observe("unicode-utf16-list", &bytes, &Mapping::defaults(16).unwrap()) else { panic!() };
    assert_eq!(values(&snapshot, FieldId::Artist), ["雪", "𝄞", "雪"]);
}

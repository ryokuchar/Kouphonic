//! Narrow independent check of the repair's native Lofty timestamp decoder bridge.
use super::*;

fn observe(name: &str, frame: &str, payload: &[u8]) -> ReadOutcome {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/artifacts/metadata-lofty-adapter-review-20261018-r1/rereview-r2/bridge-fixtures");
    std::fs::create_dir_all(&root).unwrap();
    let bytes = wav(false, &[
        info(&[(b"ICRD", "2000"), (b"IART", "INFO Artist")]),
        chunk(b"id3 ", &id3(4, &[(frame, payload)])),
    ].concat());
    let path = root.join(format!("{name}-雪.wav"));
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
    f.write_all(&bytes).unwrap();
    drop(f);
    let source = import_source::identify(&path).unwrap();
    let result = read_source(&source, &Mapping::defaults(41).unwrap(), &AtomicBool::new(false));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    println!("BRIDGE {name}: {result:?}");
    result
}

#[test]
fn independent_rereview_utf16be_decoder_consumption() {
    let full = [2, 0, b'2', 0, b'0', 0, b'2', 0, b'4'];
    let mut odd = full.to_vec();
    odd.push(255);
    let s = match observe("be-valid-control", "TDRC", &full) {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        result => panic!("valid control failed: {result:?}"),
    };
    assert_eq!(values(&s, FieldId::Date), ["2024"]);
    // These assertions document the actual adverse behavior, not acceptance.
    let s = match observe("be-odd-suffix", "TDRC", &odd) {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        result => panic!("observation changed: {result:?}"),
    };
    assert_eq!(values(&s, FieldId::Date), ["2024"]);
    let s = match observe("be-one-byte", "TDRC", &[2, 255]) {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        result => panic!("observation changed: {result:?}"),
    };
    assert_eq!(values(&s, FieldId::Date), ["2000"]);
    assert!(matches!(observe("le-odd-control", "TDRC", &[1, 255, 254, 255]), ReadOutcome::Failed { .. }));
    assert!(matches!(observe("be-surrogate-control", "TDRC", &[2, 0xd8, 0]), ReadOutcome::Failed { .. }));
    // The existing ordinary text path uses the same upstream decoder behavior.
    let s = match observe("be-ordinary-one-byte", "TPE1", &[2, 255]) {
        ReadOutcome::Complete { snapshot, .. } => snapshot,
        result => panic!("observation changed: {result:?}"),
    };
    assert_eq!(values(&s, FieldId::Artist), ["INFO Artist"]);
}

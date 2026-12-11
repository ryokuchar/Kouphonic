//! Admission-only tests; native/PCM behavior is exercised by the CLI and corpus.
use super::*;
use serde_json::{Value, json};

fn manifest() -> Value {
    json!({"cases":[{"name":"Unicode 音楽", "file":"audio.flac", "oracle":"audio.f32", "frames":256, "channels":1, "targets":[0,255,256]}]})
}
fn admit(value: &Value) -> Result<Manifest, String> {
    read_manifest(serde_json::to_vec(value).unwrap().as_slice())
}
#[test]
fn numerical_relations_and_dimensions_are_admitted_before_work() {
    for (field, value, message) in [
        ("frames", json!(0), "frame count"),
        ("frames", json!(u64::MAX), "oracle byte"),
        ("channels", json!(0), "channels"),
        ("channels", json!(9), "channels"),
        ("targets", json!([257]), "seek target"),
        ("targets", json!([u64::MAX]), "seek target"),
    ] {
        let mut m = manifest();
        m["cases"][0][field] = value;
        assert!(admit(&m).err().unwrap().contains(message));
    }
    assert!(oracle_offset(u64::MAX, 8).is_err());
    assert_eq!(oracle_offset(256, 8).unwrap(), 8192);
}
#[test]
fn exact_limits_and_cap_plus_one() {
    let mut m = manifest();
    m["cases"][0]["name"] = json!("n".repeat(256));
    m["cases"][0]["file"] = json!("f".repeat(MAX_PATH_BYTES));
    m["cases"][0]["oracle"] = json!("o".repeat(MAX_PATH_BYTES));
    m["cases"][0]["targets"] = json!(vec![0; MAX_TARGETS]);
    m["cases"][0]["frames"] = json!(MAX_ORACLE_BYTES / 4);
    assert!(admit(&m).is_ok());
    m["cases"][0]["frames"] = json!(MAX_ORACLE_BYTES / 4 + 1);
    assert!(admit(&m).err().unwrap().contains("oracle byte"));
    let mut m = manifest();
    m["cases"] = json!(vec![m["cases"][0].clone(); MAX_CASES]);
    assert!(admit(&m).is_ok());
    m["cases"]
        .as_array_mut()
        .unwrap()
        .push(manifest()["cases"][0].clone());
    assert!(admit(&m).err().unwrap().contains("case count"));
    let mut bytes = serde_json::to_vec(&manifest()).unwrap();
    bytes.resize(MAX_MANIFEST_BYTES as usize, b' ');
    assert!(read_manifest(bytes.as_slice()).is_ok());
    bytes.push(b' ');
    assert!(
        read_manifest(bytes.as_slice())
            .err()
            .unwrap()
            .contains("manifest byte")
    );
}
#[test]
fn bounded_reader_stops_at_cap_plus_one() {
    struct Endless(usize);
    impl Read for Endless {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            output.fill(b' ');
            self.0 += output.len();
            Ok(output.len())
        }
    }
    let mut endless = Endless(0);
    assert!(
        read_manifest(&mut endless)
            .err()
            .unwrap()
            .contains("manifest byte")
    );
    assert_eq!(endless.0, MAX_MANIFEST_BYTES as usize + 1);
}

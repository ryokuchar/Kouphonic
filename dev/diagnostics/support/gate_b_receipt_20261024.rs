//! GPL-3.0-only. Test-only pre-audio handshake publication; never replaces a receipt.
use std::{fs, io::Write, path::Path};

pub fn publish_new(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    let temp = path.with_file_name(format!(
        "{}.publishing",
        path.file_name()
            .ok_or("Missing receipt filename")?
            .to_string_lossy()
    ));
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    publish_complete(&temp, path)
}

fn publish_complete(temp: &Path, path: &Path) -> Result<(), String> {
    // A same-directory hard link makes the complete, closed file visible in one
    // filesystem operation and fails if the destination already exists.
    fs::hard_link(temp, path).map_err(|e| e.to_string())?;
    fs::remove_file(temp).map_err(|e| e.to_string())
}

pub fn read_new(path: &Path) -> Result<Option<serde_json::Value>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn diagnostic_publication_partial_ack_is_pending_until_complete() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("local-private/verification/tests/gate-b-receipts")
        .join(format!(
            "rust-publication-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&root).unwrap();
    let final_path = root.join("module-provenance-ack.json");
    let temp = root.join("module-provenance-ack.json.publishing");
    fs::write(&temp, b"{\"pid\":").unwrap();
    assert!(read_new(&final_path).unwrap().is_none());
    let expected = serde_json::json!({"pid":42,"verified_modules":5});
    fs::write(&temp, serde_json::to_vec(&expected).unwrap()).unwrap();
    publish_complete(&temp, &final_path).unwrap();
    assert_eq!(read_new(&final_path).unwrap(), Some(expected.clone()));
    assert!(!temp.exists());
    assert!(publish_new(&final_path, &serde_json::json!({"pid":99})).is_err());
    assert_eq!(read_new(&final_path).unwrap(), Some(expected));
    fs::write(root.join("malformed.json"), b"{").unwrap();
    assert!(read_new(&root.join("malformed.json")).is_err());
}

#[test]
fn diagnostic_publication_ready_is_complete_and_never_replaced() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("local-private/verification/tests/gate-b-receipts")
        .join(format!(
            "rust-ready-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("runtime-ready.json");
    let value = serde_json::json!({"pid":42,"approved_runtime_loaded":true});
    publish_new(&path, &value).unwrap();
    assert_eq!(read_new(&path).unwrap(), Some(value));
    assert!(!root.join("runtime-ready.json.publishing").exists());
}

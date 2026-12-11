// GPL-3.0-only. Read-only contextual probe of the first production startup path operation.
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

fn json(text: &str) -> String {
    let mut output = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            ch if ch < ' ' => output.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => output.push(ch),
        }
    }
    output.push('"');
    output
}

fn result(operation: &str, path: &Path, value: io::Result<String>) -> bool {
    match value {
        Ok(detail) => {
            println!("{{\"operation\":{},\"path\":{},\"passed\":true,\"detail\":{}}}", json(operation), json(&path.display().to_string()), json(&detail));
            true
        }
        Err(error) => {
            println!("{{\"operation\":{},\"path\":{},\"passed\":false,\"kind\":{},\"os_code\":{},\"full_error\":{}}}",json(operation),json(&path.display().to_string()),json(&format!("{:?}",error.kind())),error.raw_os_error().map_or("null".to_string(),|n|n.to_string()),json(&error.to_string()));
            false
        }
    }
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().collect();
    if arguments.len() != 2 {
        eprintln!("Exactly one absolute task-owned executable path is required.");
        std::process::exit(2);
    }
    let target = PathBuf::from(&arguments[1]);
    if !target.is_absolute() {
        eprintln!("Absolute path required; no CWD fallback.");
        std::process::exit(2);
    }
    let current = std::env::current_exe();
    result("diagnostic env::current_exe", &target, current.map(|p|p.display().to_string()));
    result("fs::symlink_metadata", &target, fs::symlink_metadata(&target).map(|m|format!("is_file={};bytes={};readonly={}",m.is_file(),m.len(),m.permissions().readonly())));
    result("File::open read only", &target, (||{
        let mut file=File::open(&target)?;let mut bytes=[0u8;64];
        let count=file.read(&mut bytes)?;Ok(format!("read {} bytes; content not emitted",count))
    })());
    // This is the unchanged std operation at src/storage.rs:33, not an alternate resolver.
    let admitted=result("fs::canonicalize (production AppPaths first path operation)",&target,fs::canonicalize(&target).map(|p|p.display().to_string()));
    println!("{{\"probe_complete\":true,\"production_first_path_operation_admitted\":{},\"lock_settings_database_or_audio_operations_executed\":false}}",admitted);
    if !admitted {std::process::exit(1);}
}

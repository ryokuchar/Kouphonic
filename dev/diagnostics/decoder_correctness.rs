//! GPL-3.0-only. Bounded generated-input decoder probe; no physical output.
use kouphonic::playback::decoder::{Decoder, DecoderWork};
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

// Diagnostic limits, not player format limits or measured RAM targets.
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_CASES: usize = 256;
const MAX_TARGETS: usize = 1024;
const MAX_TOTAL_TARGETS: usize = 16384;
const MAX_PATH_BYTES: usize = 4096;
const MAX_ORACLE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TOTAL_ORACLE_BYTES: u64 = 512 * 1024 * 1024;
const BLOCK_FRAMES: usize = 137;

#[derive(Deserialize)]
struct Case {
    name: String,
    file: String,
    oracle: String,
    frames: u64,
    channels: u16,
    #[serde(default)]
    targets: Vec<u64>,
}
#[derive(Deserialize)]
struct Manifest {
    root: Option<PathBuf>,
    cases: Vec<Case>,
}
fn bounded_string(value: &str, label: &str, limit: usize) -> Result<(), String> {
    if value.is_empty() || value.len() > limit || value.contains('\0') {
        return Err(format!(
            "{label} length/content admission exceeded (1..={limit} bytes)"
        ));
    }
    Ok(())
}
fn bounded_path(value: &Path, label: &str) -> Result<(), String> {
    let value = value
        .to_str()
        .ok_or_else(|| format!("{label} must be Unicode"))?;
    bounded_string(value, label, MAX_PATH_BYTES)
}
fn oracle_offset(frames: u64, channels: u16) -> Result<u64, String> {
    frames
        .checked_mul(u64::from(channels))
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "oracle byte arithmetic overflow".into())
}
fn read_manifest(reader: impl Read) -> Result<Manifest, String> {
    // Bound bytes before serde materializes strings/arrays. One extra byte
    // distinguishes exact-cap input from truncation; keep serde's recursion cap.
    let mut bytes = Vec::new();
    reader
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read decoder manifest: {error}"))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("decoder manifest byte admission exceeded (1 MiB)".into());
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("invalid decoder manifest: {error}"))?;
    if manifest.cases.is_empty() {
        return Err(
            "decoder manifest has no cases; correctness verification requires at least one case"
                .into(),
        );
    }
    if manifest.cases.len() > MAX_CASES {
        return Err("decoder manifest case count admission exceeded (256)".into());
    }
    if let Some(root) = &manifest.root {
        bounded_path(root, "root")?;
    }
    let mut total_bytes = 0u64;
    let mut total_targets = 0usize;
    for (index, case) in manifest.cases.iter().enumerate() {
        let admit = || -> Result<(), String> {
            bounded_string(&case.name, "name", 256)?;
            bounded_string(&case.file, "file", MAX_PATH_BYTES)?;
            bounded_string(&case.oracle, "oracle", MAX_PATH_BYTES)?;
            if !(1..=8).contains(&case.channels) {
                return Err("channels must be in 1..=8".into());
            }
            if case.frames == 0 {
                return Err("frame count must be positive".into());
            }
            let bytes = oracle_offset(case.frames, case.channels)?;
            if bytes > MAX_ORACLE_BYTES {
                return Err("oracle byte admission exceeded (256 MiB per case)".into());
            }
            if case.targets.len() > MAX_TARGETS {
                return Err("seek target count admission exceeded (1024 per case)".into());
            }
            if case.targets.iter().any(|&target| target > case.frames) {
                return Err("seek target exceeds declared frames".into());
            }
            Ok(())
        };
        admit().map_err(|error| format!("case {index}: {error}"))?;
        total_bytes = total_bytes
            .checked_add(oracle_offset(case.frames, case.channels)?)
            .ok_or("total oracle byte arithmetic overflow")?;
        if total_bytes > MAX_TOTAL_ORACLE_BYTES {
            return Err("total oracle byte admission exceeded (512 MiB)".into());
        }
        total_targets = total_targets
            .checked_add(case.targets.len())
            .ok_or("total seek target arithmetic overflow")?;
        if total_targets > MAX_TOTAL_TARGETS {
            return Err("total seek target admission exceeded (16384)".into());
        }
    }
    Ok(manifest)
}
fn work(w: DecoderWork) -> serde_json::Value {
    serde_json::json!({"bytes":w.file_bytes_read,"reads":w.read_calls,"packets":w.packets_read,
        "frames":w.frames_decoded,"validation_frames":w.validation_frames_decoded,
        "validation_attempts":w.validation_attempts})
}
fn compare_block(
    oracle: &mut File,
    expected: &mut [u8],
    output: &[f32],
    count: usize,
    channels: u16,
) -> Result<(), String> {
    let samples = count
        .checked_mul(usize::from(channels))
        .ok_or("sample arithmetic overflow")?;
    let bytes = samples
        .checked_mul(4)
        .ok_or("block byte arithmetic overflow")?;
    let expected = expected
        .get_mut(..bytes)
        .ok_or("decoder block exceeds admitted capacity")?;
    let output = output
        .get(..samples)
        .ok_or("decoder samples exceed admitted capacity")?;
    oracle
        .read_exact(expected)
        .map_err(|error| format!("read oracle: {error}"))?;
    for (sample, (actual, bytes)) in output.iter().zip(expected.as_chunks::<4>().0).enumerate() {
        if actual.to_bits() != u32::from_le_bytes(*bytes) {
            return Err(format!("PCM mismatch at block sample {sample}"));
        }
    }
    Ok(())
}
fn verify(
    case: &Case,
    root: &Path,
    exact: &mut u64,
    last_work: &mut Option<serde_json::Value>,
) -> Result<(), String> {
    // Admit oracle presence/length before native decoder allocation.
    let mut oracle =
        File::open(root.join(&case.oracle)).map_err(|error| format!("open oracle: {error}"))?;
    let bytes = oracle_offset(case.frames, case.channels)?;
    let metadata = oracle
        .metadata()
        .map_err(|error| format!("stat oracle: {error}"))?;
    if !metadata.is_file() || metadata.len() != bytes {
        return Err(format!("oracle size must be exactly {bytes} bytes"));
    }
    let mut decoder = Decoder::open(&root.join(&case.file), Arc::new(AtomicBool::new(false)))
        .map_err(|error| format!("open: {error}"))?;
    let result = (|| {
        if decoder.format().channels != case.channels {
            return Err("decoder channels differ from manifest".into());
        }
        if decoder.total_frames_known() && decoder.format().total_frames != case.frames {
            return Err("decoder total differs from declared frames".into());
        }
        let samples = BLOCK_FRAMES
            .checked_mul(usize::from(case.channels))
            .ok_or("buffer sample arithmetic overflow")?;
        let mut output = vec![0f32; samples];
        let mut expected = vec![
            0u8;
            samples
                .checked_mul(4)
                .ok_or("buffer byte arithmetic overflow")?
        ];
        loop {
            let count = decoder
                .read(&mut output)
                .map_err(|error| format!("read: {error}"))?;
            if count == 0 {
                break;
            }
            *exact = exact
                .checked_add(count as u64)
                .ok_or("decoded frame arithmetic overflow")?;
            if *exact > case.frames {
                return Err("decoded count exceeds declared frames".into());
            }
            compare_block(&mut oracle, &mut expected, &output, count, case.channels)
                .map_err(|error| format!("frame {exact}: {error}"))?;
            if decoder.position() != *exact {
                return Err("decoder position differs from exact decoded count".into());
            }
        }
        if *exact != case.frames {
            return Err("EOF count differs from declared frames".into());
        }
        if oracle
            .read(&mut expected[..1])
            .map_err(|error| format!("oracle EOF: {error}"))?
            != 0
        {
            return Err("oracle has trailing bytes".into());
        }
        if !decoder.total_frames_known() || decoder.format().total_frames != case.frames {
            return Err("decoder total not exact at EOF".into());
        }
        let last = case.frames.checked_sub(1).ok_or("frame count underflow")?;
        for target in case
            .targets
            .iter()
            .copied()
            .chain([0, case.frames / 2, last, case.frames, 0])
        {
            let remaining = case
                .frames
                .checked_sub(target)
                .ok_or("seek target exceeds declared frames")?;
            decoder
                .seek_frame(target)
                .map_err(|error| format!("seek {target}: {error}"))?;
            if decoder.position() != target {
                return Err(format!("seek {target}: decoder position mismatch"));
            }
            oracle
                .seek(SeekFrom::Start(oracle_offset(target, case.channels)?))
                .map_err(|error| format!("seek oracle: {error}"))?;
            let count = decoder
                .read(&mut output)
                .map_err(|error| format!("seek read: {error}"))?;
            if count as u64 != remaining.min(BLOCK_FRAMES as u64) {
                return Err(format!("seek {target}: count mismatch"));
            }
            compare_block(&mut oracle, &mut expected, &output, count, case.channels)
                .map_err(|error| format!("seek {target}: {error}"))?;
            if decoder.position()
                != target
                    .checked_add(count as u64)
                    .ok_or("seek position overflow")?
            {
                return Err(format!("seek {target}: post-read position mismatch"));
            }
        }
        Ok(())
    })();
    *last_work = Some(work(decoder.work()));
    result
}
fn run() -> Result<bool, String> {
    let default_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dev/target/flac-boundary-native-limitations");
    let manifest_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| default_root.join("manifest.json"));
    bounded_path(&manifest_path, "manifest path")?;
    let root_override = std::env::args_os().nth(2).map(PathBuf::from);
    if let Some(root) = &root_override {
        bounded_path(root, "override root")?;
    }
    let manifest = File::open(&manifest_path)
        .map_err(|error| format!("cannot open decoder manifest: {error}"))
        .and_then(read_manifest)?;
    // Keep immutable historical roots intact; explicit caller root takes priority.
    let root = root_override.or(manifest.root).unwrap_or_else(|| {
        manifest_path
            .parent()
            .unwrap_or(&default_root)
            .to_path_buf()
    });
    let mut records = Vec::new();
    let mut success = true;
    for case in manifest.cases {
        let mut exact = 0u64;
        let mut last_work = None;
        let failure = verify(&case, &root, &mut exact, &mut last_work).err();
        success &= failure.is_none();
        records.push(serde_json::json!({"name":case.name,"exact_frames":exact,"expected_frames":case.frames,"failure":failure,"work":last_work}));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&records)
            .map_err(|error| format!("serialize diagnostic records: {error}"))?
    );
    Ok(success)
}
fn main() {
    let success = match run() {
        Ok(success) => success,
        Err(error) => {
            println!("{}", serde_json::json!({"failure": error}));
            false
        }
    };
    if !success {
        eprintln!("decoder correctness failed; see JSON failure records");
        std::process::exit(1);
    }
}

#[cfg(test)]
#[path = "decoder_correctness_tests.rs"]
mod tests;

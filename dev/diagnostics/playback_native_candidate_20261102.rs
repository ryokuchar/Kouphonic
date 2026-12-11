//! GPL-3.0-only. Original-main runtime gate; no source open or audio endpoint.
use std::{fs, path::PathBuf};
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !matches!(args.len(), 2 | 3) || args[0] != "--verify-candidate" {
        return Err("Expected --verify-candidate <fresh-executable-root/data/report.json>".into());
    }
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let expected_policy = if args.len() == 3 {
        args[1]
            .to_str()
            .ok_or("Policy revision UTF-8")?
            .parse::<u32>()
            .map_err(|e| e.to_string())?
    } else {
        8
    };
    if !matches!(
        expected_policy,
        8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18
    ) {
        return Err("Exact implemented policy8 through18 revision required".into());
    }
    let output = PathBuf::from(&args[args.len() - 1]);
    if output != root.join("data/report.json") || root.join("data").exists() {
        return Err("Fresh executable-relative data/report.json required".into());
    }
    // Actual original serial main before any UI, COM or application worker.
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let mut modules = Vec::new();
    let approval = kouphonic_ffmpeg_host::approved()?;
    if runtime.available() {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
        for node in &approval.nodes {
            let name: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(name.as_ptr()) };
            if module.is_null() {
                return Err("Approved native node not loaded".into());
            }
            let mut buffer = vec![0u16; 32768];
            let count =
                unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) }
                    as usize;
            if count == 0 || count >= buffer.len() {
                return Err("Native origin readback".into());
            }
            let actual = fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..count],
            )))
            .map_err(|e| e.to_string())?;
            let expected = fs::canonicalize(root.join("native/ffmpeg").join(&node.name))
                .map_err(|e| e.to_string())?;
            let bytes = fs::read(&actual).map_err(|e| e.to_string())?;
            let hash = kouphonic_ffmpeg_host::hash(&bytes)?;
            if actual != expected
                || bytes.len() as u64 != node.bytes
                || !hash.eq_ignore_ascii_case(&node.sha256)
            {
                return Err("Native origin/identity mismatch".into());
            }
            modules.push(serde_json::json!({"name":node.name,"path":actual,"bytes":bytes.len(),"sha256":hash}));
        }
    }
    let policy = runtime.header_gain_policy();
    let policy_report = policy.as_ref().map(|p| {
        serde_json::json!({
            "revision":p.policy_revision.get(),
            "runtime_set_sha256":p.runtime_set_sha256,
            "decoder_policy_sha256":p.decoder_policy_sha256,
        })
    });
    let passed = runtime.available()
        && runtime.production_mask() == 31
        && policy
            .as_ref()
            .is_some_and(|p| p.policy_revision.get() == expected_policy)
        && modules.len() == 4;
    let report = serde_json::json!({"passed":passed,"available":runtime.available(),"reason":runtime.unavailable_reason(),"set_id":runtime.set_id(),"production_mask":runtime.production_mask(),"header_policy":policy_report,"loaded_modules":modules,"compiled_approval":approval,"source_opened":false,"audio_endpoint_opened":false,"numerical_codec_qualification":false,"scope":"Ordinary original-main host/provider initialization and exact module origin readback only; no media/device/Release acceptance."});
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    if !passed {
        return Err("Exact candidate unavailable; preserved data/report.json owns reason".into());
    }
    println!(
        "Ordinary original-main candidate available; four exact module origins; policy{expected_policy}; no media or endpoint opened."
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

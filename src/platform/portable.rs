//! Portable installation reporting reuses original-main optional-host admission.
//! This module never loads a DLL or changes the host's availability/trust policy.
use crate::decoder_provider::OptionalRuntime;
use std::ffi::c_void;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;

/// A snapshot of the existing runtime; native references remain owned by the host
/// through process teardown, including failed or unavailable admission.
pub struct Installation {
    root: PathBuf,
    runtime: Arc<OptionalRuntime>,
}

fn os_code(error: &std::io::Error) -> i32 {
    error.raw_os_error().unwrap_or(0)
}

fn prepare_from(
    executable: std::io::Result<PathBuf>,
    runtime: Arc<OptionalRuntime>,
) -> Result<Installation, String> {
    let executable = executable.map_err(|error| {
        format!(
            "Cannot locate Kouphonic.exe (OS error {}).",
            os_code(&error)
        )
    })?;
    let executable = fs::canonicalize(executable).map_err(|error| {
        format!(
            "Cannot resolve Kouphonic.exe (OS error {}).",
            os_code(&error)
        )
    })?;
    let root = executable
        .parent()
        .ok_or("Kouphonic.exe has no installation directory.")?
        .to_path_buf();
    // Optional unavailability is not a failure of ordinary portable startup.
    Ok(Installation { root, runtime })
}

/// Call after the ordinary original-main initializer. No second admission or
/// fallback loader is attempted, even when the original runtime is unavailable.
pub fn prepare() -> Result<Installation, String> {
    prepare_from(std::env::current_exe(), crate::playback::runtime::get())
}

fn module_path(module: *mut c_void) -> Result<PathBuf, String> {
    let mut buffer = [0u16; 32768];
    let count =
        unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if count == 0 || count >= buffer.len() {
        return Err("The loaded native module path is unavailable or too long.".into());
    }
    fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..count],
    )))
    .map_err(|error| {
        format!(
            "Cannot verify native module origin (OS error {}).",
            os_code(&error)
        )
    })
}

// Reporting only: the host has already authenticated the complete graph. Do not
// turn an observation here into a replacement admission or a native retry.
fn reported_origins(
    native: &Path,
    names: &[String],
    loaded: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    names
        .iter()
        .map(|name| {
            let mut matches = loaded.iter().filter(|path| {
                path.file_name()
                    .is_some_and(|value| value.to_string_lossy().eq_ignore_ascii_case(name))
            });
            let path = matches
                .next()
                .ok_or("An admitted optional native module is absent from the inventory.")?;
            if matches.next().is_some() || path.parent() != Some(native) {
                return Err("An admitted optional native module has an unexpected origin.".into());
            }
            Ok(path.clone())
        })
        .collect()
}

fn success_report(
    root: &Path,
    set_id: &str,
    production_mask: u64,
    origins: &[PathBuf],
    loaded: &[PathBuf],
) -> serde_json::Value {
    serde_json::json!({
        "status": "installation_check_passed",
        "runtime_contract": "optional-host-abi2",
        "scope": "Original-startup optional-host admission and observed module origins only; no UI, playback, storage or release acceptance",
        "root": root,
        "native_origins": origins,
        "loaded_modules": loaded,
        "optional_backend": {
            "available": true,
            "abi": kouphonic_ffmpeg_abi::ABI_VERSION,
            "set_id": set_id,
            "production_mask": production_mask
        },
        "data_modified": false,
        "ui_audio_initialized": false
    })
}

impl Installation {
    /// Strict headless diagnostic: missing/incompatible optional FFmpeg returns
    /// an error, while ordinary startup can retain supported Symphonia formats.
    pub fn report(&self) -> Result<serde_json::Value, String> {
        if !self.runtime.available() {
            return Err(format!(
                "Optional FFmpeg unavailable: {}",
                self.runtime.unavailable_reason()
            ));
        }
        let manifest: kouphonic_ffmpeg_host::Manifest = serde_json::from_slice(include_bytes!(
            "../../native/optional-ffmpeg/host/src/source-set.json"
        ))
        .map_err(|error| format!("Cannot read the compiled application native graph: {error}"))?;
        if manifest.set_id != self.runtime.set_id() {
            return Err("The installation report differs from original-startup admission.".into());
        }
        use windows_sys::Win32::System::{
            ProcessStatus::K32EnumProcessModules, Threading::GetCurrentProcess,
        };
        let mut modules = [std::ptr::null_mut(); 256];
        let mut needed = 0;
        if unsafe {
            K32EnumProcessModules(
                GetCurrentProcess(),
                modules.as_mut_ptr(),
                std::mem::size_of_val(&modules) as u32,
                &mut needed,
            )
        } == 0
            || needed as usize > std::mem::size_of_val(&modules)
            || !(needed as usize).is_multiple_of(std::mem::size_of::<*mut c_void>())
        {
            return Err("The bounded installation module inventory is unavailable.".into());
        }
        let loaded = modules
            .iter()
            .take(needed as usize / std::mem::size_of::<*mut c_void>())
            .map(|module| module_path(*module))
            .collect::<Result<Vec<_>, _>>()?;
        let native = fs::canonicalize(self.root.join("native/ffmpeg")).map_err(|error| {
            format!(
                "Cannot resolve the admitted optional native directory (OS error {}).",
                os_code(&error)
            )
        })?;
        let names = manifest
            .nodes
            .into_iter()
            .map(|node| node.name)
            .collect::<Vec<_>>();
        let origins = reported_origins(&native, &names, &loaded)?;
        Ok(success_report(
            &self.root,
            self.runtime.set_id(),
            self.runtime.production_mask(),
            &origins,
            &loaded,
        ))
    }
}

pub fn show_startup_error(message: &str) {
    super::window::show_startup_error(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_runtime_preserves_startup_but_strict_report_refuses() {
        let runtime = OptionalRuntime::unavailable("Sentinel missing compatible set");
        let installation = prepare_from(std::env::current_exe(), Arc::clone(&runtime)).unwrap();
        assert!(Arc::ptr_eq(&installation.runtime, &runtime));
        assert_eq!(
            installation.report().unwrap_err(),
            "Optional FFmpeg unavailable: Sentinel missing compatible set"
        );
        assert!(!runtime.available());
    }

    #[test]
    fn repeated_snapshots_reuse_original_runtime_without_re_admission() {
        let runtime = OptionalRuntime::unavailable("Original admission unavailable");
        let first = prepare_from(std::env::current_exe(), Arc::clone(&runtime)).unwrap();
        let second = prepare_from(std::env::current_exe(), Arc::clone(&runtime)).unwrap();
        assert!(Arc::ptr_eq(&first.runtime, &second.runtime));
        assert_eq!(first.root, second.root);
        assert_eq!(first.report(), second.report());
        assert_eq!(runtime.production_mask(), 0);
    }

    #[test]
    fn executable_resolution_failure_preserves_original_diagnostic() {
        let error = prepare_from(
            Err(std::io::Error::from_raw_os_error(5)),
            OptionalRuntime::unavailable("No native retry"),
        )
        .err()
        .expect("Missing executable must not use CWD as a fallback");
        assert_eq!(error, "Cannot locate Kouphonic.exe (OS error 5).");
    }

    #[test]
    fn observed_native_origins_preserve_unicode_and_manifest_order() {
        let native = Path::new(r"D:\Example 日本語\native\ffmpeg");
        let names = vec!["adapter.dll".into(), "codec.dll".into()];
        let loaded = vec![native.join("codec.dll"), native.join("adapter.dll")];
        assert_eq!(
            reported_origins(native, &names, &loaded).unwrap(),
            vec![native.join("adapter.dll"), native.join("codec.dll")]
        );
    }

    #[test]
    fn native_inventory_rejects_missing_conflicting_and_foreign_origins() {
        let native = Path::new(r"D:\Example\native\ffmpeg");
        let names = vec!["adapter.dll".into()];
        assert!(reported_origins(native, &names, &[]).is_err());
        assert!(
            reported_origins(native, &names, &[PathBuf::from(r"D:\Other\adapter.dll")]).is_err()
        );
        assert!(
            reported_origins(
                native,
                &names,
                &[native.join("adapter.dll"), native.join("ADAPTER.DLL")]
            )
            .is_err()
        );
    }

    #[test]
    fn report_describes_current_host_without_obsolete_delay_claims() {
        let root = Path::new(r"D:\Example 日本語");
        let origins = vec![root.join("native/ffmpeg/adapter.dll")];
        let report = success_report(root, "Sentinel reviewed set", 31, &origins, &origins);
        assert_eq!(report["status"], "installation_check_passed");
        assert_eq!(report["runtime_contract"], "optional-host-abi2");
        assert_eq!(
            report["optional_backend"]["set_id"],
            "Sentinel reviewed set"
        );
        assert_eq!(report["optional_backend"]["production_mask"], 31);
        assert_eq!(report["native_origins"], serde_json::json!(origins));
        assert_eq!(report["data_modified"], false);
        assert_eq!(report["ui_audio_initialized"], false);
        assert!(report.get("native_descriptors").is_none());
        assert!(report.get("resolved_function_imports").is_none());
        assert!(report.get("ffmpeg_release").is_none());
    }
}

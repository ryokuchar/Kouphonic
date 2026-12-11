// GPL-3.0-only. Context and original OS causes; no access fallback or fixture writes.
use super::{AppPaths, ExecutablePathError};
use std::cell::Cell;
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};

fn input() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("Diagnostic 音楽 player.exe")
}

#[test]
fn canonicalization_context_preserves_original_os_error_and_unicode_path() {
    let path = input();
    let calls = Cell::new(0);
    let error = AppPaths::resolve_executable(&path, |actual| {
        assert_eq!(actual, path);
        calls.set(calls.get() + 1);
        Err(io::Error::from_raw_os_error(5))
    })
    .unwrap_err();
    let original = error.source().unwrap().downcast_ref::<io::Error>().unwrap();
    assert_eq!(original.raw_os_error(), Some(5));
    assert_eq!(original.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        format!(
            "Cannot canonicalize installation executable '{}': {}",
            path.display(),
            io::Error::from_raw_os_error(5)
        )
    );
    assert_eq!(calls.get(), 1);
}

#[test]
fn boxed_startup_error_keeps_typed_os_cause() {
    let error: Box<dyn Error> =
        AppPaths::resolve_executable(&input(), |_| Err(io::Error::from_raw_os_error(5)))
            .unwrap_err()
            .into();
    assert!(
        error
            .to_string()
            .contains("Cannot canonicalize installation executable")
    );
    assert_eq!(
        error
            .source()
            .unwrap()
            .downcast_ref::<io::Error>()
            .unwrap()
            .raw_os_error(),
        Some(5)
    );
}

#[test]
fn existing_io_api_returns_original_os_error_without_wrapping() {
    let error = AppPaths::resolve_executable(&input(), |_| Err(io::Error::from_raw_os_error(5)))
        .map_err(ExecutablePathError::into_io_error)
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(5));
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        error.to_string(),
        io::Error::from_raw_os_error(5).to_string()
    );
}

#[test]
fn success_uses_only_resolved_executable_root_and_original_data_paths() {
    let resolved = std::env::current_exe().unwrap();
    let path = input();
    let calls = Cell::new(0);
    let paths = AppPaths::resolve_executable(&path, |actual| {
        assert_eq!(actual, path);
        calls.set(calls.get() + 1);
        Ok(resolved.clone())
    })
    .unwrap();
    let root = resolved.parent().unwrap();
    assert_eq!(paths.root(), root);
    assert_eq!(paths.data_dir(), root.join("data"));
    assert_eq!(paths.database_path(), root.join("data/library.db"));
    assert_eq!(paths.settings_path(), root.join("data/settings.json"));
    assert_eq!(paths.sqlite_temp_dir(), root.join("data/tmp/sqlite"));
    assert_eq!(calls.get(), 1);
}

#[test]
fn relative_input_is_rejected_before_canonicalization() {
    let calls = Cell::new(0);
    let error = AppPaths::resolve_executable(Path::new("relative.exe"), |_| {
        calls.set(calls.get() + 1);
        Ok(input())
    })
    .unwrap_err()
    .into_io_error();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(error.to_string(), "Executable path must be absolute");
    assert_eq!(calls.get(), 0);
}

#[test]
fn directory_remains_rejected_after_canonicalization() {
    let directory = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let error = AppPaths::resolve_executable(&input(), |_| Ok(directory))
        .unwrap_err()
        .into_io_error();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        error.to_string(),
        "Executable path must identify a regular file"
    );
}

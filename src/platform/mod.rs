//! Filesystem adapters; no Windows types cross into storage/settings policy.
#[cfg(all(windows, feature = "legacy-diagnostics"))]
pub(crate) mod audio;
#[cfg(all(windows, not(feature = "legacy-diagnostics")))]
#[path = "audio_description.rs"]
pub(crate) mod audio;
#[cfg(windows)]
pub mod file_picker;
pub(crate) mod import_source;
#[cfg(windows)]
pub(crate) mod output_events;
#[cfg(windows)]
pub(crate) mod output_query;
pub(crate) mod ownership;
#[cfg(windows)]
pub mod typed_audio;

/// Hold recovery inputs stable and reject native writers already using them.
pub(crate) fn recovery_input(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    validate_database_file(&file)?;
    Ok(file)
}
#[cfg(windows)]
mod windows;
#[cfg(all(test, windows, feature = "legacy-diagnostics"))]
pub(crate) use windows::thread_cpu_ticks;
#[cfg(windows)]
pub(crate) use windows::{
    is_redirected, replace_file, validate_database_file, validate_database_path,
    validate_sqlite_native,
};

#[cfg(not(windows))]
pub(crate) fn is_redirected(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}
#[cfg(not(windows))]
pub(crate) fn replace_file(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> std::io::Result<()> {
    std::fs::rename(source, destination)
}

#[cfg(windows)]
pub mod window;
#[cfg(windows)]
pub mod media_controls;
#[cfg(windows)]
pub mod activation;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod session_end;
#[cfg(windows)]
mod opening;

#[cfg(all(windows, feature = "portable"))]
pub mod portable;

#[cfg(not(windows))]
pub(crate) fn validate_database_file(_file: &std::fs::File) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "SQLite artifact link admission currently requires Windows",
    ))
}
#[cfg(not(windows))]
pub(crate) fn validate_database_path(_path: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "SQLite artifact link admission currently requires Windows",
    ))
}
#[cfg(not(windows))]
pub(crate) unsafe fn validate_sqlite_native(
    _file: *mut rusqlite::ffi::sqlite3_file,
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "SQLite artifact link admission currently requires Windows",
    ))
}

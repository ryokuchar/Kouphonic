//! OS ownership handle adapter; no Windows handles cross into library policy.

use std::fs::File;
use std::io;
use std::path::Path;

#[derive(Debug)]
pub(crate) struct FileLock {
    _file: File,
}

impl FileLock {
    #[cfg(windows)]
    pub(crate) fn acquire(path: &Path) -> io::Result<Self> {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

        // No truncation, deletion-on-close, payload write, or inherited handle.
        // Denying all sharing excludes both competitors and replacement/deletion
        // of this lock entry while the owner remains alive. Rust File closes the
        // handle on final drop; Windows also closes it after process termination.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|error| {
                if matches!(
                    error.raw_os_error().map(|code| code as u32),
                    Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                ) {
                    io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "Another Kouphonic instance owns this installation; this instance cannot acquire storage ownership",
                    )
                } else {
                    error
                }
            })?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || super::is_redirected(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Installation ownership handle is not a regular non-redirected file",
            ));
        }
        Ok(Self { _file: file })
    }

    #[cfg(not(windows))]
    pub(crate) fn acquire(_path: &Path) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Installation ownership is currently supported only on Windows",
        ))
    }
}

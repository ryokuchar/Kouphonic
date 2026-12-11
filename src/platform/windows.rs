use std::{
    fs::Metadata,
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub(crate) fn is_redirected(metadata: &Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(crate) fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // Same validated directory and volume. Settings syncs the completed staging
    // file before asking Windows to replace the directory entry.
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, feature = "legacy-diagnostics"))]
pub(crate) fn thread_cpu_ticks(handle: std::os::windows::io::RawHandle) -> io::Result<u64> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetThreadTimes};
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // The test owns a live JoinHandle through this query; no foreign thread or
    // thread settings are accessed. CPU accounting has coarse Windows granularity.
    if unsafe { GetThreadTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Ok(ticks(kernel) + ticks(user))
}

// This policy is for app-owned SQLite artifacts only. Music identity/read-only
// opening deliberately continues to accept multiple hard links.
fn single_link_handle(handle: windows_sys::Win32::Foundation::HANDLE) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SQLite artifact is not a regular non-redirected file",
        ));
    }
    if info.nNumberOfLinks != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "SQLite artifact must have exactly one hard link (found {}). Preserve all aliases and companions; no automatic repair is performed",
                info.nNumberOfLinks
            ),
        ));
    }
    Ok(())
}
pub(crate) fn validate_database_file(file: &std::fs::File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    single_link_handle(file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE)
}
pub(crate) fn validate_database_path(path: &Path) -> io::Result<()> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };
    let file = match OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    validate_database_file(&file).map_err(|error| {
        if error.raw_os_error().is_some() {
            error
        } else {
            io::Error::new(
                error.kind(),
                format!("SQLite artifact '{}': {error}", path.display()),
            )
        }
    })
}
/// The VFS owns the live native SQLite file; the HANDLE is borrowed, never closed.
pub(crate) unsafe fn validate_sqlite_native(
    native: *mut rusqlite::ffi::sqlite3_file,
) -> io::Result<()> {
    use rusqlite::ffi;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    if native.is_null() || unsafe { (*native).pMethods.is_null() } {
        return Err(io::Error::other("SQLite native file handle is unavailable"));
    }
    let control = unsafe { (*(*native).pMethods).xFileControl }
        .ok_or_else(|| io::Error::other("SQLite native file-control is unavailable"))?;
    let mut handle: HANDLE = std::ptr::null_mut();
    let code = unsafe {
        control(
            native,
            ffi::SQLITE_FCNTL_WIN32_GET_HANDLE,
            (&mut handle as *mut HANDLE).cast(),
        )
    };
    if code != ffi::SQLITE_OK || handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::other(
            "SQLite did not expose a valid Windows artifact handle",
        ));
    }
    single_link_handle(handle)
}

//! Windows handles and path encoding stay inside this adapter.
use crate::import_source::{IdentifiedSource, MAX_PATH_BYTES};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        ffi::OsString,
        fs::OpenOptions,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
            io::AsRawHandle,
        },
        path::{Component, Prefix},
    };
    use windows_sys::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED,
            FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FileIdInfo, GetDriveTypeW,
            GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
        },
    };

    // Retains every component without FILE_SHARE_DELETE while resolving the next
    // component. This is not universal rename or hostile-driver isolation;
    // callers still need their identity and publication/completion fences.
    pub(crate) struct DirectoryPin {
        _handles: Vec<File>,
    }
    // GetDriveTypeW's documented fixed/removable return values. Keeping these
    // here avoids enabling an unrelated WindowsProgramming API feature.
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    fn unsupported(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, message)
    }
    fn invalid(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }

    fn local_absolute(path: &Path) -> io::Result<PathBuf> {
        let mut units = 0;
        for unit in path.as_os_str().encode_wide().take(MAX_PATH_BYTES / 2 + 1) {
            units += 1;
            if unit == 0 {
                return Err(invalid("Invalid or oversized local source path"));
            }
        }
        if units == 0 || units * 2 > MAX_PATH_BYTES {
            return Err(invalid("Invalid or oversized local source path"));
        }
        let mut components = path.components();
        let drive = match components.next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)
                    if drive.is_ascii_alphabetic() =>
                {
                    drive
                }
                _ => {
                    return Err(unsupported(
                        "Only drive-rooted local source paths are supported",
                    ));
                }
            },
            _ => {
                return Err(unsupported(
                    "Source selection must be an absolute local path",
                ));
            }
        };
        if components.next() != Some(Component::RootDir) {
            return Err(unsupported("Drive-relative source paths are unsupported"));
        }
        let drive_root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
        match unsafe { GetDriveTypeW(drive_root.as_ptr()) } {
            DRIVE_FIXED | DRIVE_REMOVABLE => (),
            _ => {
                return Err(unsupported(
                    "Only fixed and removable local drives are supported",
                ));
            }
        }
        let mut result = PathBuf::from(format!("\\\\?\\{}:\\", char::from(drive)));
        let mut depth = 0;
        for component in components {
            match component {
                Component::Normal(value) => {
                    if value
                        .encode_wide()
                        .any(|unit| matches!(unit, 0 | 58 | 42 | 63))
                    {
                        return Err(invalid(
                            "Device streams, NUL and wildcard paths are unsupported",
                        ));
                    }
                    depth += 1;
                    if depth > 64 {
                        return Err(invalid("Source path component budget exceeded"));
                    }
                    result.push(value);
                }
                Component::CurDir => (),
                Component::ParentDir => {
                    if depth == 0 {
                        return Err(invalid("Source path escapes its drive root"));
                    }
                    result.pop();
                    depth -= 1;
                }
                _ => return Err(invalid("Invalid source path component")),
            }
        }
        if result.as_os_str().encode_wide().count() * 2 > MAX_PATH_BYTES {
            return Err(invalid("Canonical source path budget exceeded"));
        }
        Ok(result)
    }

    fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        let mut information: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut information) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        if information.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unsupported("Reparse source paths are unsupported"));
        }
        Ok(information)
    }

    fn opened(
        path: &Path,
        directory: bool,
        read: bool,
        overlapped: bool,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(File, DirectoryPin)> {
        check()?;
        let path = local_absolute(path)?;
        check()?;
        let mut components = path.components().peekable();
        let mut prefix = PathBuf::new();
        let mut ancestors = Vec::with_capacity(path.components().count());
        let mut index = 0;
        while let Some(component) = components.next() {
            let last = components.peek().is_none();
            prefix.push(component.as_os_str());
            if index == 0 {
                index += 1;
                continue;
            }
            check()?;
            let mut options = OpenOptions::new();
            options.access_mode(if last && read {
                windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_READ
            } else {
                FILE_READ_ATTRIBUTES
            });
            // Deny write as well as delete sharing while validating ancestors,
            // so a directory cannot acquire a reparse tag during resolution.
            options.share_mode(FILE_SHARE_READ);
            options.custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | if last && overlapped {
                        FILE_FLAG_OVERLAPPED
                    } else {
                        0
                    },
            );
            let file = options.open(&prefix)?;
            check()?;
            let information = information(&file)?;
            check()?;
            let is_directory = information.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            if is_directory != (!last || directory) {
                return Err(invalid("Source object has an unexpected file type"));
            }
            if last {
                return Ok((
                    file,
                    DirectoryPin {
                        _handles: ancestors,
                    },
                ));
            }
            ancestors.push(file);
            index += 1;
        }
        Err(invalid("Source path did not name an object"))
    }

    fn canonical_path(
        file: &File,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        check()?;
        let handle = file.as_raw_handle() as HANDLE;
        // Most paths fit in 1 KiB of stack scratch. Keep the full existing path
        // limit and heap fallback without allocating scratch for common paths.
        let mut scratch = [0u16; 512];
        let mut extended;
        let mut path = scratch.as_mut_slice();
        let mut length =
            unsafe { GetFinalPathNameByHandleW(handle, path.as_mut_ptr(), path.len() as u32, 0) };
        check()?;
        if length as usize >= path.len() {
            extended = vec![0u16; MAX_PATH_BYTES / 2 + 1];
            path = extended.as_mut_slice();
            length = unsafe {
                GetFinalPathNameByHandleW(handle, path.as_mut_ptr(), path.len() as u32, 0)
            };
            check()?;
        }
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length as usize >= path.len() {
            return Err(invalid("Canonical source path budget exceeded"));
        }
        let path = &path[..length as usize];
        if path.contains(&0) {
            return Err(invalid("Canonical source path contains NUL"));
        }
        let canonical = PathBuf::from(OsString::from_wide(path));
        // Revalidate drive category of the handle-derived normalized path too.
        local_absolute(&canonical)?;
        check()?;
        Ok(canonical)
    }

    // The persisted key stays byte-for-byte KFI0/KFI1. Verification uses this
    // bounded stack representation without materializing another source/path.
    fn object_key(file: &File, info: &BY_HANDLE_FILE_INFORMATION) -> io::Result<([u8; 36], usize)> {
        let handle = file.as_raw_handle() as HANDLE;
        let mut file_id: FILE_ID_INFO = unsafe { std::mem::zeroed() };
        let mut key = [0; 36];
        let length = if unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&mut file_id as *mut FILE_ID_INFO).cast(),
                std::mem::size_of::<FILE_ID_INFO>() as u32,
            )
        } != 0
        {
            key[..4].copy_from_slice(b"KFI1");
            key[4..12].copy_from_slice(&file_id.VolumeSerialNumber.to_le_bytes());
            key[12..28].copy_from_slice(&file_id.FileId.Identifier);
            36
        } else {
            let error = io::Error::last_os_error();
            // FAT/exFAT may expose only the older file-index API. Do not fall
            // back on access, lost-drive or arbitrary API errors. ReFS provides
            // FileIdInfo and never intentionally takes this 64-bit fallback.
            if !matches!(error.raw_os_error(), Some(1 | 50 | 87)) {
                return Err(error);
            }
            let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            if index == 0 {
                return Err(unsupported(
                    "Source filesystem exposes no usable file identity",
                ));
            }
            key[..4].copy_from_slice(b"KFI0");
            key[4..12].copy_from_slice(&u64::from(info.dwVolumeSerialNumber).to_le_bytes());
            key[12..20].copy_from_slice(&index.to_le_bytes());
            28
        };
        let created = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
            | u64::from(info.ftCreationTime.dwLowDateTime);
        key[length - 8..length].copy_from_slice(&created.to_le_bytes());
        Ok((key, length))
    }

    fn modified_ns(info: &BY_HANDLE_FILE_INFORMATION) -> io::Result<i64> {
        let modified = (u64::from(info.ftLastWriteTime.dwHighDateTime) << 32)
            | u64::from(info.ftLastWriteTime.dwLowDateTime);
        let unix_ns = (i128::from(modified) - 116_444_736_000_000_000) * 100;
        i64::try_from(unix_ns)
            .map_err(|_| invalid("Source timestamp exceeds supported signed nanoseconds"))
    }

    fn from_file(
        file: &File,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<IdentifiedSource> {
        check()?;
        let info = information(file)?;
        check()?;
        let canonical = canonical_path(file, &mut check)?;
        let path_bytes = canonical
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect();
        let (key, length) = object_key(file, &info)?;
        check()?;
        Ok(IdentifiedSource {
            path: canonical,
            path_bytes,
            path_key: key[..length].to_vec(),
            size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
            mtime_ns: modified_ns(&info)?,
        })
    }

    pub(crate) fn identify(path: &Path, directory: bool) -> io::Result<IdentifiedSource> {
        identify_checked(path, directory, || Ok(()))
    }

    fn identify_checked(
        path: &Path,
        directory: bool,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<IdentifiedSource> {
        let (file, _ancestors) = opened(path, directory, false, false, &mut check)?;
        from_file(&file, check)
    }

    pub(crate) fn identify_with_cancel(
        path: &Path,
        directory: bool,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> io::Result<IdentifiedSource> {
        identify_checked(path, directory, || check_cancel(cancel))
    }

    fn pin_directory_checked(
        path: &Path,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(IdentifiedSource, DirectoryPin)> {
        let (file, mut pin) = opened(path, true, false, false, &mut check)?;
        let source = from_file(&file, check)?;
        pin._handles.push(file);
        Ok((source, pin))
    }

    pub(crate) fn pin_directory_with_cancel(
        path: &Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> io::Result<(IdentifiedSource, DirectoryPin)> {
        pin_directory_checked(path, || check_cancel(cancel))
    }

    pub(crate) fn open_verified(source: &IdentifiedSource) -> io::Result<File> {
        verified(source, false, || Ok(()))
    }

    pub(crate) fn same_open_object(a: &File, b: &File) -> io::Result<bool> {
        Ok(object_key(a, &information(a)?)? == object_key(b, &information(b)?)?)
    }

    pub(crate) fn open_verified_overlapped(source: &IdentifiedSource) -> io::Result<File> {
        verified(source, true, || Ok(()))
    }

    pub(crate) fn open_verified_overlapped_with_cancel(
        source: &IdentifiedSource,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> io::Result<File> {
        verified(source, true, || check_cancel(cancel))
    }

    fn check_cancel(cancel: &std::sync::atomic::AtomicBool) -> io::Result<()> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Source open canceled",
            ))
        } else {
            Ok(())
        }
    }

    fn verified(
        source: &IdentifiedSource,
        overlapped: bool,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<File> {
        let (file, _ancestors) = opened(&source.path, false, true, overlapped, &mut check)?;
        let info = information(&file)?;
        check()?;
        let (key, length) = object_key(&file, &info)?;
        check()?;
        if key[..length] != source.path_key
            || ((u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow)) != source.size
            || modified_ns(&info)? != source.mtime_ns
        {
            return Err(io::Error::other("Source changed since identification"));
        }
        // A known stale selection can be refused before path materialization.
        // Every successful open still passes handle-derived path admission.
        canonical_path(&file, &mut check)?;
        Ok(file)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn enumeration_identity_and_pin_cancellation_retires_every_checkpoint() {
            let sandbox = crate::test_support::Sandbox::new("enumeration-open-cancel-stages");
            let mut parent = sandbox.paths.root().join("parent 日本語");
            // Exercise both canonical-path calls as well as component opens.
            for index in 0..3 {
                parent.push(format!("{index}{}", "長".repeat(180)));
            }
            std::fs::create_dir_all(&parent).unwrap();
            let path = parent.join("generated.wav");
            std::fs::write(&path, b"synthetic").unwrap();

            fn selection(
                path: &Path,
                mode: usize,
                check: impl FnMut() -> io::Result<()>,
            ) -> io::Result<(IdentifiedSource, Option<DirectoryPin>)> {
                if mode == 2 {
                    pin_directory_checked(path, check).map(|(source, pin)| (source, Some(pin)))
                } else {
                    identify_checked(path, mode == 1, check).map(|source| (source, None))
                }
            }
            for mode in 0..3 {
                let selected = if mode == 0 { &path } else { &parent };
                let mut checkpoints = 0;
                let (source, pin) = selection(selected, mode, || {
                    checkpoints += 1;
                    Ok(())
                })
                .unwrap();
                assert!(checkpoints > 20);
                assert_eq!(source, identify(selected, mode != 0).unwrap());
                if let Some(pin) = &pin {
                    assert!(pin._handles.len() > 3);
                    for handle in &pin._handles {
                        assert!(handle.metadata().unwrap().is_dir());
                    }
                }
                drop(pin);
                for cancel_at in 1..=checkpoints {
                    let mut reached = 0;
                    let result = selection(selected, mode, || {
                        reached += 1;
                        if reached == cancel_at {
                            Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "test cancellation",
                            ))
                        } else {
                            Ok(())
                        }
                    });
                    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
                    assert_eq!(reached, cancel_at);
                    // Ordinary writable opens remain usable after each refusal.
                    // Attribute-only pins do not universally deny data-write
                    // access, so this is not a universal sharing-fence proof.
                    for prefix in selected
                        .ancestors()
                        .take_while(|p| p.starts_with(sandbox.paths.root()))
                    {
                        OpenOptions::new()
                            .access_mode(
                                windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_WRITE,
                            )
                            .share_mode(FILE_SHARE_READ)
                            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                            .open(prefix)
                            .unwrap();
                    }
                }
            }
            let cancel = std::sync::atomic::AtomicBool::new(true);
            // Cancellation precedes even opening a path which no longer exists.
            let absent = parent.join("absent.wav");
            assert_eq!(
                identify_with_cancel(&absent, false, &cancel)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Interrupted
            );
            assert_eq!(
                pin_directory_with_cancel(&absent, &cancel)
                    .err()
                    .unwrap()
                    .kind(),
                io::ErrorKind::Interrupted
            );
        }

        #[test]
        fn verified_open_cancellation_retires_each_acquired_handle() {
            let sandbox = crate::test_support::Sandbox::new("verified-open-cancel-stages");
            let parent = sandbox.paths.root().join("parent 日本語");
            std::fs::create_dir(&parent).unwrap();
            let path = parent.join("generated.wav");
            std::fs::write(&path, b"synthetic").unwrap();
            let source = identify(&path, false).unwrap();
            let mut checkpoints = 0;
            let pin = verified(&source, true, || {
                checkpoints += 1;
                Ok(())
            })
            .unwrap();
            assert!(checkpoints > 10);
            assert!(std::fs::write(&path, b"synthetic").is_err());
            drop(pin);
            for cancel_at in 1..=checkpoints {
                let mut reached = 0;
                let error = verified(&source, true, || {
                    reached += 1;
                    if reached == cancel_at {
                        Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "test cancellation",
                        ))
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::Interrupted);
                assert_eq!(reached, cancel_at);
                // Actual retirement, not just an Interrupted return: an
                // Writable opens of all test-owned prefixes now work. These
                // would conflict with even attribute-only retained read pins.
                let selected_parent = identify(&parent, true).unwrap().path;
                for ancestor in [&source.path, &selected_parent] {
                    OpenOptions::new()
                        .access_mode(windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES)
                        .share_mode(FILE_SHARE_READ)
                        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                        .open(ancestor)
                        .unwrap();
                }
            }
        }

        #[test]
        fn object_key_encoding_and_handle_comparison_preserve_identity() {
            let sandbox = crate::test_support::Sandbox::new("object-key-encoding");
            let path = sandbox.paths.root().join("generated.wav");
            let alias = sandbox.paths.root().join("alias.wav");
            std::fs::write(&path, b"synthetic").unwrap();
            std::fs::hard_link(&path, &alias).unwrap();
            let source = identify(&path, false).unwrap();
            let first = open_verified(&source).unwrap();
            let second = open_verified(&identify(&alias, false).unwrap()).unwrap();
            assert!(same_open_object(&first, &second).unwrap());
            let info = information(&first).unwrap();
            let mut id: FILE_ID_INFO = unsafe { std::mem::zeroed() };
            let extended = unsafe {
                GetFileInformationByHandleEx(
                    first.as_raw_handle() as HANDLE,
                    FileIdInfo,
                    (&mut id as *mut FILE_ID_INFO).cast(),
                    std::mem::size_of::<FILE_ID_INFO>() as u32,
                )
            } != 0;
            let mut expected = Vec::new();
            if extended {
                expected.extend_from_slice(b"KFI1");
                expected.extend_from_slice(&id.VolumeSerialNumber.to_le_bytes());
                expected.extend_from_slice(&id.FileId.Identifier);
            } else {
                assert!(matches!(
                    io::Error::last_os_error().raw_os_error(),
                    Some(1 | 50 | 87)
                ));
                expected.extend_from_slice(b"KFI0");
                expected.extend_from_slice(&u64::from(info.dwVolumeSerialNumber).to_le_bytes());
                expected.extend_from_slice(
                    &((u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow))
                        .to_le_bytes(),
                );
            }
            expected.extend_from_slice(
                &((u64::from(info.ftCreationTime.dwHighDateTime) << 32)
                    | u64::from(info.ftCreationTime.dwLowDateTime))
                .to_le_bytes(),
            );
            assert_eq!(source.path_key, expected);
            let other = sandbox.paths.root().join("other.wav");
            std::fs::write(&other, b"synthetic").unwrap();
            let other = open_verified(&identify(&other, false).unwrap()).unwrap();
            assert!(!same_open_object(&first, &other).unwrap());
        }

        #[test]
        fn stored_utf16_scratch_boundary_preserves_units_and_nul_refusal() {
            for length in [511, 512, 513, MAX_PATH_BYTES / 2] {
                let mut units = vec![b'x' as u16; length];
                units[0] = 0xd800; // An unpaired unit must remain exact.
                if length > 512 {
                    units[511] = 0xd83c;
                    units[512] = 0xdfb5; // A pair straddling the scratch boundary.
                }
                let mut bytes: Vec<_> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                let decoded = decode_path(&bytes).unwrap();
                assert_eq!(decoded.as_os_str().encode_wide().collect::<Vec<_>>(), units);
                // NUL rejection applies at the end of either scratch owner.
                bytes[length * 2 - 2..].fill(0);
                assert_eq!(
                    decode_path(&bytes).unwrap_err().kind(),
                    io::ErrorKind::InvalidInput
                );
            }
        }
    }

    pub(crate) fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
        if bytes.is_empty() || bytes.len() > MAX_PATH_BYTES || !bytes.len().is_multiple_of(2) {
            return Err(invalid("Invalid stored UTF-16 source path"));
        }
        // Stored paths are reconstructed for library reads too. Keep common
        // UTF-16 decoding scratch on the stack, with the same bounded fallback.
        let units = bytes.len() / 2;
        let mut scratch = [0u16; 512];
        let mut extended;
        let decoded = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair));
        let wide = if units <= scratch.len() {
            let wide = &mut scratch[..units];
            for (unit, value) in wide.iter_mut().zip(decoded) {
                *unit = value;
            }
            wide
        } else {
            // Retain the original direct collection for longer paths instead
            // of zero-filling heap scratch before overwriting every unit.
            extended = decoded.collect::<Vec<_>>();
            extended.as_mut_slice()
        };
        if wide.contains(&0) {
            return Err(invalid("Stored source path contains NUL"));
        }
        Ok(PathBuf::from(OsString::from_wide(wide)))
    }
}

#[cfg(windows)]
pub(crate) use windows::{
    DirectoryPin, decode_path, identify, identify_with_cancel, open_verified,
    open_verified_overlapped, open_verified_overlapped_with_cancel, pin_directory_with_cancel,
};

#[cfg(not(windows))]
pub(crate) struct DirectoryPin;
#[cfg(not(windows))]
fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "Local imports require Windows")
}
#[cfg(not(windows))]
pub(crate) fn identify(_: &Path, _: bool) -> io::Result<IdentifiedSource> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn identify_with_cancel(
    _: &Path,
    _: bool,
    _: &std::sync::atomic::AtomicBool,
) -> io::Result<IdentifiedSource> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn pin_directory_with_cancel(
    _: &Path,
    _: &std::sync::atomic::AtomicBool,
) -> io::Result<(IdentifiedSource, DirectoryPin)> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn open_verified(_: &IdentifiedSource) -> io::Result<File> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn open_verified_overlapped(_: &IdentifiedSource) -> io::Result<File> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn open_verified_overlapped_with_cancel(
    _: &IdentifiedSource,
    _: &std::sync::atomic::AtomicBool,
) -> io::Result<File> {
    Err(unsupported())
}
#[cfg(not(windows))]
pub(crate) fn decode_path(_: &[u8]) -> io::Result<PathBuf> {
    Err(unsupported())
}

#[cfg(windows)]
pub(crate) use windows::same_open_object;

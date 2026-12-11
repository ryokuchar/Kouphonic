//! Owned native modal chooser. No media reads, SQL, persistent shell settings,
//! picker worker/queue, or borrowed COM object crosses this presentation adapter.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
            FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
            SIGDN_FILESYSPATH,
        },
    },
    core::{HRESULT, w},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
struct ShellPath(windows::core::PWSTR);
impl Drop for ShellPath {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
    }
}

/// The standard modal dialog pumps Windows messages and owns cancellation via
/// Cancel/Escape/close. Application playback/library workers continue; the
/// parent intentionally waits for a choice. Return exactly one bounded path.
pub fn pick(window: &slint::Window, folder: bool) -> Result<Option<PathBuf>, String> {
    let persistent = window.window_handle();
    let native = persistent
        .window_handle()
        .map_err(|error| error.to_string())?;
    let RawWindowHandle::Win32(native) = native.as_raw() else {
        return Err("A Windows application window is required for the picker.".into());
    };
    let owner = HWND(native.hwnd.get() as *mut _);
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            .ok()
            .map_err(|error| error.to_string())?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| error.to_string())?;
        let mut options =
            FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT | FOS_PATHMUSTEXIST;
        if folder {
            options |= FOS_PICKFOLDERS;
        } else {
            options |= FOS_FILEMUSTEXIST;
        }
        dialog
            .SetOptions(options)
            .map_err(|error| error.to_string())?;
        if !folder {
            dialog
                .SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Music files"),
                    pszSpec: w!("*.flac;*.wav;*.wave;*.mp3;*.aif;*.aiff;*.aifc;*.ogg;*.oga;*.m4a;*.mp4;*.alac;*.opus;*.wv;*.aac;*.adts"),
                }, COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") }])
                .map_err(|error| error.to_string())?;
        }
        if let Err(error) = dialog.Show(Some(owner)) {
            if error.code() == HRESULT(0x800704C7u32 as i32) {
                return Ok(None);
            }
            return Err(error.to_string());
        }
        let item = dialog.GetResult().map_err(|error| error.to_string())?;
        let path = ShellPath(
            item.GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|error| error.to_string())?,
        );
        if path.0.is_null() {
            return Err("The music picker returned no filesystem path.".into());
        }
        let mut length = 0;
        while length <= crate::import_source::MAX_PATH_BYTES / 2 && *path.0.0.add(length) != 0 {
            length += 1;
        }
        if length == 0 || length > crate::import_source::MAX_PATH_BYTES / 2 {
            return Err("The selected path exceeds the supported path limit.".into());
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
            path.0.0, length,
        )));
        if !path.is_absolute() {
            return Err("Choose an absolute local path.".into());
        }
        Ok(Some(path))
    }
}

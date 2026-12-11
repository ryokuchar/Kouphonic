//! Verified read-only source with one owned event and actual completion on return.
use super::*;
use std::io;

pub(super) struct FileSource {
    pub file: Arc<std::fs::File>,
    pub observation: IdentifiedSource,
    pub transport_cancel: Option<transport::Cancellation>,
    #[cfg(windows)]
    event: std::os::windows::io::OwnedHandle,
}
impl FileSource {
    pub fn new(
        file: Arc<std::fs::File>,
        observation: IdentifiedSource,
        transport_cancel: Option<transport::Cancellation>,
    ) -> io::Result<Self> {
        #[cfg(windows)]
        let event = {
            use std::os::windows::io::FromRawHandle;
            #[cfg(feature="native-owner-hooks")]
            let inject=crate::decoder_provider::ffmpeg::native_final::continuation::event_failure();
            #[cfg(not(feature="native-owner-hooks"))]
            let inject=false;
            #[cfg(all(feature="external-startup-verification",not(feature="native-owner-hooks")))]
            let inject=crate::decoder_provider::ffmpeg::preparation::diagnostic::event_failure();
            // A name with an extra object-directory component exercises actual
            // CreateEventW refusal without handle exhaustion or OS changes.
            let name=if inject{windows::core::w!("Local\\Kouphonic\\invalid").as_ptr()}else{std::ptr::null()};
            let handle = unsafe {
                windows_sys::Win32::System::Threading::CreateEventW(
                    std::ptr::null(),
                    1,
                    0,
                    name,
                )
            };
            if handle.is_null() {
                let error=io::Error::last_os_error();
                #[cfg(feature="native-owner-hooks")]
                if inject{crate::decoder_provider::ffmpeg::native_final::continuation::event_refused(&error);}
                return Err(error);
            }
            // New event, uniquely owned, and never closed during pending I/O.
            unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) }
        };
        Ok(Self {
            file,
            observation,
            transport_cancel,
            #[cfg(windows)]
            event,
        })
    }
    fn canceled(&self, cancel: &decode::Cancellation) -> bool {
        if self
            .transport_cancel
            .as_ref()
            .is_some_and(|c| c.is_requested())
        {
            cancel.request();
        }
        cancel.is_requested()
    }
    #[cfg(windows)]
    fn read_count(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &decode::Cancellation,
    ) -> io::Result<usize> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::{
                ERROR_HANDLE_EOF, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, WAIT_OBJECT_0,
                WAIT_TIMEOUT,
            },
            Storage::FileSystem::ReadFile,
            System::{
                IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
                Threading::{ResetEvent, WaitForSingleObject},
            },
        };
        let event = self.event.as_raw_handle();
        if unsafe { ResetEvent(event) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut operation = OVERLAPPED {
            hEvent: event,
            Anonymous: OVERLAPPED_0 {
                Anonymous: OVERLAPPED_0_0 {
                    Offset: offset as u32,
                    OffsetHigh: (offset >> 32) as u32,
                },
            },
            ..Default::default()
        };
        let file = self.file.as_raw_handle();
        let mut done = 0;
        let started = unsafe {
            ReadFile(
                file,
                dst.as_mut_ptr(),
                dst.len() as u32,
                std::ptr::null_mut(),
                &mut operation,
            )
        };
        if started == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
                return Ok(self.completed_count(0, cancel));
            }
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
            let mut cancel_issued = false;
            loop {
                if !cancel_issued && self.canceled(cancel) {
                    unsafe {
                        CancelIoEx(file, &operation);
                    }
                    cancel_issued = true;
                }
                match unsafe { WaitForSingleObject(event, 10) } {
                    WAIT_OBJECT_0 => break,
                    WAIT_TIMEOUT => (),
                    _ => {
                        let primary = io::Error::last_os_error();
                        unsafe {
                            CancelIoEx(file, &operation);
                            GetOverlappedResult(file, &operation, &mut done, 1);
                        }
                        return Err(primary);
                    }
                }
            }
        }
        if unsafe { GetOverlappedResult(file, &operation, &mut done, 0) } == 0 {
            let primary = io::Error::last_os_error();
            if primary.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
                return Ok(self.completed_count(0, cancel));
            }
            // A real unrelated I/O error wins over simultaneous cancellation.
            return Err(
                if primary.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32)
                    && self.canceled(cancel)
                {
                    io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Decode canceled after I/O completion",
                    )
                } else {
                    primary
                },
            );
        }
        Ok(self.completed_count(done as usize, cancel))
    }
    // Native completion is already owned and joined here. Return its actual
    // extent without cancellation classification: the caller must validate
    // short-read/growth facts first, preserving their priority over cancellation.
    fn completed_count(&self, count: usize, _cancel: &decode::Cancellation) -> usize {
        #[cfg(feature="native-owner-hooks")]crate::decoder_provider::ffmpeg::native_final::completed_io();
        #[cfg(test)]
        completion_races::after_completed_count(_cancel);
        count
    }
    fn completed_cancel(&self, cancel: &decode::Cancellation) -> io::Result<()> {
        if self.canceled(cancel) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Decode canceled",
            ))
        } else {
            Ok(())
        }
    }
    #[cfg(windows)]
    pub(super) fn verify_physical_eof(&mut self, cancel: &decode::Cancellation) -> io::Result<()> {
        let mut byte = [0u8; 1];
        if self.read_count(self.observation.size, &mut byte, cancel)? != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Source grew beyond admitted extent",
            ));
        }
        self.completed_cancel(cancel)
    }
    #[cfg(windows)]
    fn read(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &decode::Cancellation,
    ) -> io::Result<()> {
        if self.read_count(offset, dst, cancel)? != dst.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Short verified source read",
            ));
        }
        self.completed_cancel(cancel)
    }
    #[cfg(not(windows))]
    fn read(&mut self, _: u64, _: &mut [u8], _: &decode::Cancellation) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Verified file provider requires Windows",
        ))
    }
}
impl decode::AdmittedSource for FileSource {
    fn identity(&self) -> decode::SourceIdentity {
        decode::SourceIdentity {
            object_key: self.observation.path_key.clone(),
            size: self.observation.size,
            modification_ns: self.observation.mtime_ns,
        }
    }
    fn byte_len(&self) -> u64 {
        self.observation.size
    }
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &decode::Cancellation,
    ) -> io::Result<()> {
        if dst.len() > decode::MAX_READ_BYTES
            || offset
                .checked_add(dst.len() as u64)
                .is_none_or(|n| n > self.observation.size)
        {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Invalid bounded source range",
            ));
        }
        if self.canceled(cancel) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Decode canceled",
            ));
        }
        if dst.is_empty() {
            return Ok(());
        }
        self.read(offset, dst, cancel)
    }
}

#[cfg(all(test, windows))]
#[path = "../../dev/tests/support/adts_io_completion_races.rs"]
mod completion_races;

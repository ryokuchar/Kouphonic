use super::{MetadataError, check_cancel};
use std::{fs::File, sync::atomic::AtomicBool};

pub(crate) struct Reader<'a> {
    file: File,
    operation: ReadOperation,
    pub len: u64,
    cancel: &'a AtomicBool,
    pub bytes_read: usize,
    input_limit: usize,
}
impl<'a> Reader<'a> {
    pub fn open_source(
        source: &crate::import_source::IdentifiedSource,
        cancel: &'a AtomicBool,
    ) -> Result<Self, MetadataError> {
        Self::open_with_limit(source, cancel, super::MAX_METADATA_BYTES + 16 * 1024)
    }
    /// Independent lyric input owner. Existing metadata domains retain their
    /// original limit. The lyric selection owner also charges all candidates.
    #[allow(dead_code)] // The Stage 2 lyric source owner consumes this constructor.
    pub(crate) fn open_lyrics_source(
        source: &crate::import_source::IdentifiedSource,
        cancel: &'a AtomicBool,
    ) -> Result<Self, MetadataError> {
        Self::open_with_limit(
            source,
            cancel,
            crate::lyrics_contract::MAX_SOURCE_READ_BYTES,
        )
    }
    fn open_with_limit(
        source: &crate::import_source::IdentifiedSource,
        cancel: &'a AtomicBool,
        input_limit: usize,
    ) -> Result<Self, MetadataError> {
        check_cancel(cancel)?;
        let opened = crate::import_source::open_verified_overlapped_with_cancel(source, cancel);
        check_cancel(cancel)?;
        let file = opened?;
        let metadata = file.metadata()?;
        check_cancel(cancel)?;
        if !metadata.is_file() {
            return Err(MetadataError::Unsupported("regular local file required"));
        }
        if metadata.len() > i64::MAX as u64 {
            return Err(MetadataError::Limit("file size"));
        }
        Ok(Self {
            file,
            operation: ReadOperation::new()?,
            len: metadata.len(),
            cancel,
            bytes_read: 0,
            input_limit,
        })
    }
    #[cfg(test)]
    pub fn open(path: &std::path::Path, cancel: &'a AtomicBool) -> Result<Self, MetadataError> {
        Self::open_source(&crate::import_source::identify(path)?, cancel)
    }
    pub(crate) fn remaining_input_bytes(&self) -> usize {
        self.input_limit.saturating_sub(self.bytes_read)
    }
    pub fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), MetadataError> {
        self.admit_read(offset, bytes.len())?;
        self.operation
            .read_at(&self.file, offset, bytes, self.cancel)
    }
    /// Preserve logical request charging even when a caller can reuse bytes
    /// already acquired from this pinned source. No read-ahead allowance.
    fn admit_read(&mut self, offset: u64, len: usize) -> Result<(), MetadataError> {
        check_cancel(self.cancel)?;
        if offset
            .checked_add(len as u64)
            .is_none_or(|end| end > self.len)
        {
            return Err(MetadataError::Invalid("truncated header"));
        }
        self.bytes_read = self
            .bytes_read
            .checked_add(len)
            .ok_or(MetadataError::Limit("input bytes"))?;
        if self.bytes_read > self.input_limit {
            return Err(MetadataError::Limit("input bytes"));
        }
        Ok(())
    }
    #[cfg(any(test, feature = "legacy-diagnostics"))]
    pub(crate) fn into_parts(self) -> (File, ReadOperation) {
        (self.file, self.operation)
    }
}

/// Selected-field I/O only. Retain at most one exact acquired prefix, with no
/// speculative reads, heap allocation, detached work or cross-source lifetime.
/// Logical input charging remains identical to Reader, including reuse hits.
pub(crate) struct BufferedReader<'a> {
    inner: Reader<'a>,
    prefix: [u8; 64],
    start: u64,
    used: usize,
}
impl<'a> BufferedReader<'a> {
    pub(crate) fn open_source(
        source: &crate::import_source::IdentifiedSource,
        cancel: &'a AtomicBool,
    ) -> Result<Self, MetadataError> {
        Ok(Self {
            inner: Reader::open_source(source, cancel)?,
            prefix: [0; 64],
            start: 0,
            used: 0,
        })
    }
    pub(crate) fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), MetadataError> {
        self.inner.admit_read(offset, bytes.len())?;
        self.read_admitted(offset, bytes)
    }
    /// Admit cancellation, extent and the original cumulative input budget
    /// before allocating a variable payload. A refusal owns no payload buffer.
    pub(crate) fn region(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MetadataError> {
        self.inner.admit_read(offset, len)?;
        let mut bytes = vec![0; len];
        self.read_admitted(offset, &mut bytes)?;
        Ok(bytes)
    }
    fn read_admitted(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), MetadataError> {
        if let Some(relative) = offset.checked_sub(self.start)
            && relative <= self.used as u64
        {
            let relative = relative as usize;
            if bytes.len() <= self.used - relative {
                bytes.copy_from_slice(&self.prefix[relative..relative + bytes.len()]);
                return check_cancel(self.inner.cancel);
            }
        }
        // Failed/cancelled acquisitions never make destination bytes reusable.
        self.used = 0;
        self.inner
            .operation
            .read_at(&self.inner.file, offset, bytes, self.inner.cancel)?;
        self.used = bytes.len().min(self.prefix.len());
        self.start = offset;
        self.prefix[..self.used].copy_from_slice(&bytes[..self.used]);
        Ok(())
    }
}
impl<'a> std::ops::Deref for BufferedReader<'a> {
    type Target = Reader<'a>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl std::ops::DerefMut for BufferedReader<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

#[cfg(all(test, windows))]
#[path = "../../dev/tests/metadata_read_scheduling.rs"]
mod buffering_tests;

/// One sequential read owner. A mutable borrow excludes overlapping operations;
/// each call retires actual I/O before its operation storage can be reused.
pub(crate) struct ReadOperation {
    #[cfg(windows)]
    event: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(all(test, windows))]
    issued: usize,
    #[cfg(all(test, windows))]
    pending: usize,
    #[cfg(all(test, windows))]
    timeouts: usize,
    #[cfg(all(test, windows))]
    inline: usize,
    #[cfg(all(test, windows))]
    fail_next_wait: bool,
}
impl ReadOperation {
    pub(crate) fn new() -> Result<Self, MetadataError> {
        #[cfg(windows)]
        {
            let event = unsafe {
                windows_sys::Win32::System::Threading::CreateEventW(
                    std::ptr::null(),
                    1,
                    0,
                    std::ptr::null(),
                )
            };
            if event.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            #[cfg(test)]
            tests::event_created();
            Ok(Self {
                event,
                #[cfg(test)]
                issued: 0,
                #[cfg(test)]
                pending: 0,
                #[cfg(test)]
                timeouts: 0,
                #[cfg(test)]
                inline: 0,
                #[cfg(test)]
                fail_next_wait: false,
            })
        }
        #[cfg(not(windows))]
        Ok(Self {})
    }

    #[cfg(windows)]
    pub(crate) fn read_at(
        &mut self,
        file: &File,
        offset: u64,
        bytes: &mut [u8],
        cancel: &AtomicBool,
    ) -> Result<(), MetadataError> {
        use std::{io, os::windows::io::AsRawHandle};
        use windows_sys::Win32::{
            Foundation::{ERROR_IO_PENDING, WAIT_OBJECT_0, WAIT_TIMEOUT},
            Storage::FileSystem::ReadFile,
            System::{
                IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
                Threading::{ResetEvent, WaitForSingleObject},
            },
        };
        // The file, event, OVERLAPPED and borrowed destination remain alive through
        // actual completion, including after CancelIoEx. A stalled driver can delay
        // final completion indefinitely; no pending read is detached or freed.
        check_cancel(cancel)?;
        if bytes.len() > u32::MAX as usize {
            return Err(MetadataError::Limit("read size"));
        }
        // No operation is pending here. Reset before initializing fresh zeroed
        // OVERLAPPED storage; the manual-reset event is private to this owner.
        if unsafe { ResetEvent(self.event) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut overlap = OVERLAPPED {
            hEvent: self.event,
            Anonymous: OVERLAPPED_0 {
                Anonymous: OVERLAPPED_0_0 {
                    Offset: offset as u32,
                    OffsetHigh: (offset >> 32) as u32,
                },
            },
            ..Default::default()
        };
        let handle = file.as_raw_handle();
        let mut done = 0;
        #[cfg(test)]
        {
            self.issued += 1;
        }
        let started = unsafe {
            ReadFile(
                handle,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                std::ptr::null_mut(),
                &mut overlap,
            )
        };
        #[cfg(test)]
        if started != 0 {
            self.inline += 1;
        }
        if started == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error.into());
            }
            #[cfg(test)]
            {
                self.pending += 1;
            }
            let mut canceled = false;
            loop {
                if !canceled && check_cancel(cancel).is_err() {
                    unsafe {
                        CancelIoEx(handle, &overlap);
                    }
                    canceled = true;
                }
                let wait = unsafe { WaitForSingleObject(self.event, 10) };
                #[cfg(test)]
                let wait = if std::mem::take(&mut self.fail_next_wait) {
                    unsafe {
                        windows_sys::Win32::Foundation::SetLastError(
                            windows_sys::Win32::Foundation::ERROR_INVALID_FUNCTION,
                        );
                    }
                    windows_sys::Win32::Foundation::WAIT_FAILED
                } else {
                    wait
                };
                match wait {
                    WAIT_OBJECT_0 => break,
                    WAIT_TIMEOUT => {
                        #[cfg(test)]
                        {
                            self.timeouts += 1;
                        }
                    }
                    _ => {
                        let error = io::Error::last_os_error();
                        unsafe {
                            CancelIoEx(handle, &overlap);
                            GetOverlappedResult(handle, &overlap, &mut done, 1);
                        }
                        return Err(error.into());
                    }
                }
            }
        }
        // Retrieve the transfer count through the overlapped API even when ReadFile
        // completed inline; lpNumberOfBytesRead is not used for asynchronous handles.
        if unsafe { GetOverlappedResult(handle, &overlap, &mut done, 0) } == 0 {
            check_cancel(cancel)?;
            return Err(io::Error::last_os_error().into());
        }
        check_cancel(cancel)?;
        if done as usize != bytes.len() {
            return Err(MetadataError::Invalid("short header read"));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub(crate) fn read_at(
        &mut self,
        file: &File,
        offset: u64,
        bytes: &mut [u8],
        cancel: &AtomicBool,
    ) -> Result<(), MetadataError> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = file.try_clone()?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(bytes)?;
        check_cancel(cancel)
    }
}

#[cfg(windows)]
impl Drop for ReadOperation {
    fn drop(&mut self) {
        // read_at cannot return while pending; this handle has no kernel owner.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.event);
        }
        #[cfg(test)]
        tests::event_closed();
    }
}

#[cfg(all(test, windows))]
#[path = "../../dev/tests/reader_event_round4.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "../../dev/tests/flac_admission_reads.rs"]
mod flac_read_reduction_tests;

#[cfg(all(test, windows))]
mod open_tests {
    use super::*;

    #[test]
    fn canceled_open_preserves_typed_outcome_and_releases_source() {
        let sandbox = crate::test_support::Sandbox::new("reader-canceled-open");
        let path = sandbox.paths.root().join("generated.bin");
        std::fs::write(&path, b"synthetic").unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            Reader::open_source(&source, &cancel),
            Err(MetadataError::Canceled)
        ));
        cancel.store(false, std::sync::atomic::Ordering::Release);
        let mut reader = Reader::open_source(&source, &cancel).unwrap();
        let mut bytes = [0; 9];
        reader.read(0, &mut bytes).unwrap();
        assert_eq!(&bytes, b"synthetic");
        assert!(std::fs::write(&path, b"synthetic").is_err());
        drop(reader);
        std::fs::write(&path, b"synthetic").unwrap();
    }
}

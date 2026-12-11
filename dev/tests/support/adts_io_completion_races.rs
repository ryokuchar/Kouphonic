//! Generated file I/O: deterministic cancellation after actual OS completion.
use super::*;
use crate::{decoder_core::AdmittedSource, import_source};
use std::{cell::Cell, io::Write, path::PathBuf, sync::atomic::AtomicU64};

thread_local! {
    static CANCEL_AFTER_COMPLETION: Cell<bool> = const { Cell::new(false) };
}
pub(super) fn after_completed_count(cancel: &decode::Cancellation) {
    if CANCEL_AFTER_COMPLETION.with(|flag| flag.replace(false)) {
        cancel.request();
    }
}

struct Fixture {
    root: PathBuf,
    path: PathBuf,
    source: Option<FileSource>,
}
impl Fixture {
    fn new() -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OVERLAPPED, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap();
        let root = parent.join(format!(
            "adts-io-race-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        assert!(root.canonicalize().unwrap().starts_with(&parent));
        let path = root.join("generated.bin");
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        writer.write_all(b"abcd").unwrap();
        drop(writer);
        let observation = import_source::identify(&path).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .open(&path)
            .unwrap();
        let source = FileSource::new(Arc::new(file), observation, None).unwrap();
        Self {
            root,
            path,
            source: Some(source),
        }
    }
    fn resize(&self, length: u64) {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .unwrap();
        file.set_len(length).unwrap();
    }
    fn source(&mut self) -> &mut FileSource {
        self.source.as_mut().unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(self.source.take());
        std::fs::remove_file(&self.path).unwrap();
        std::fs::remove_dir(&self.root).unwrap();
    }
}

#[test]
fn completed_short_read_beats_simultaneous_cancel() {
    let mut f = Fixture::new();
    f.resize(2);
    let cancel = decode::Cancellation::default();
    CANCEL_AFTER_COMPLETION.with(|flag| flag.set(true));
    let error = f
        .source()
        .read_exact_at(0, &mut [0u8; 4], &cancel)
        .unwrap_err();
    assert!(cancel.is_requested());
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}

#[test]
fn completed_eof_growth_beats_simultaneous_cancel() {
    let mut f = Fixture::new();
    f.resize(5);
    let cancel = decode::Cancellation::default();
    CANCEL_AFTER_COMPLETION.with(|flag| flag.set(true));
    let error = f.source().verify_physical_eof(&cancel).unwrap_err();
    assert!(cancel.is_requested());
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn completed_full_read_retains_cancellation_after_extent_validation() {
    let mut f = Fixture::new();
    let cancel = decode::Cancellation::default();
    CANCEL_AFTER_COMPLETION.with(|flag| flag.set(true));
    let error = f
        .source()
        .read_exact_at(0, &mut [0u8; 4], &cancel)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
}

#[test]
fn completed_valid_eof_retains_cancellation_after_extent_validation() {
    let mut f = Fixture::new();
    let cancel = decode::Cancellation::default();
    CANCEL_AFTER_COMPLETION.with(|flag| flag.set(true));
    let error = f.source().verify_physical_eof(&cancel).unwrap_err();
    assert!(cancel.is_requested());
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
}

#[test]
fn completed_short_read_without_cancel_remains_unexpected_eof() {
    let mut f = Fixture::new();
    f.resize(2);
    let cancel = decode::Cancellation::default();
    assert_eq!(
        f.source()
            .read_exact_at(0, &mut [0u8; 4], &cancel)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert!(!cancel.is_requested());
}

#[test]
fn completed_full_read_and_real_eof_without_cancel_succeed() {
    let mut f = Fixture::new();
    let cancel = decode::Cancellation::default();
    let mut out = [0u8; 4];
    f.source().read_exact_at(0, &mut out, &cancel).unwrap();
    assert_eq!(&out, b"abcd");
    f.source().verify_physical_eof(&cancel).unwrap();
    assert!(!cancel.is_requested());
}

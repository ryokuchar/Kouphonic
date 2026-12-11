//! Read-only local source identity and bounded incremental directory traversal.
//!
//! Identity is a filesystem object identity, not a title or a content hash. A
//! recreated object normally gets a new key; file-ID reuse with an identical
//! creation timestamp is not detectable and must not be treated as a guarantee.
use std::{
    fs::{File, ReadDir},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_PATH_BYTES: usize = 32_768;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifiedSource {
    pub path: PathBuf,
    /// Exact canonical Windows UTF-16LE code units, without a terminator.
    pub path_bytes: Vec<u8>,
    /// Versioned volume/file ID plus creation time; hard links share this key.
    pub path_key: Vec<u8>,
    pub size: u64,
    pub mtime_ns: i64,
}

pub fn identify(path: &Path) -> io::Result<IdentifiedSource> {
    crate::platform::import_source::identify(path, false)
}

pub fn identify_directory(path: &Path) -> io::Result<IdentifiedSource> {
    crate::platform::import_source::identify(path, true)
}

/// Opens the selected object read-only and checks that its current identity,
/// size and modification hint match the selection. The returned file stays
/// pinned against deletion while owned; modification is denied on this handle.
pub fn open_verified(source: &IdentifiedSource) -> io::Result<File> {
    crate::platform::import_source::open_verified(source)
}

/// The same checked read-only selection with Windows overlapped I/O enabled.
/// This handle must be consumed by its owning cancellable Windows I/O adapter.
pub fn open_verified_overlapped(source: &IdentifiedSource) -> io::Result<File> {
    crate::platform::import_source::open_verified_overlapped(source)
}

/// Verified overlapped read with cancellation between filesystem operations.
/// A storage-driver call can still delay return. All acquired handles retire
/// before an error returns; successful handles retain the normal read pin.
pub fn open_verified_overlapped_with_cancel(
    source: &IdentifiedSource,
    cancel: &AtomicBool,
) -> io::Result<File> {
    crate::platform::import_source::open_verified_overlapped_with_cancel(source, cancel)
}

pub fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
    crate::platform::import_source::decode_path(bytes)
}

pub fn supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| {
            [
                "flac", "wav", "wave", "mp3", "aif", "aiff", "aifc", "ogg", "oga", "m4a", "mp4",
                "alac", "opus", "wv", "aac", "adts",
            ]
            .iter()
            .any(|hint| value.eq_ignore_ascii_case(hint))
        })
}

#[derive(Debug, Clone, Copy)]
pub struct EnumerationLimits {
    /// Open DFS directory frames, including the selected root.
    pub max_depth: usize,
    /// Retained directory path/key string extents, including the root copy.
    pub max_path_bytes: usize,
    /// Total entries examined, including unsupported files and directories.
    pub max_entries: u64,
}

impl Default for EnumerationLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_path_bytes: 256 * 1024,
            max_entries: 1_000_000,
        }
    }
}

struct Frame {
    directory: IdentifiedSource,
    entries: ReadDir,
    // Retain the ancestor handles while read_dir resolves paths. Sharing rules
    // are not a universal rename fence; EOF still revalidates path identity.
    _pin: crate::platform::import_source::DirectoryPin,
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum IdentityStage {
    DirectoryPin,
    File,
    DirectoryRevalidation,
}

pub struct Enumerator {
    root: IdentifiedSource,
    frames: Vec<Frame>,
    limits: EnumerationLimits,
    retained_path_bytes: usize,
    examined: u64,
    clean: bool,
    ended: bool,
    high_frames: usize,
    high_path_bytes: usize,
    #[cfg(test)]
    file_identity_calls: u64,
    #[cfg(test)]
    cancel_on_skip: bool,
    #[cfg(test)]
    before_metadata: Option<fn(&Path, &AtomicBool)>,
    #[cfg(test)]
    cancel_after_identity: Option<IdentityStage>,
}

impl Enumerator {
    pub fn new(root: &Path, limits: EnumerationLimits) -> io::Result<Self> {
        Self::new_with_cancel(root, limits, &AtomicBool::new(false))
    }

    /// Cancellation is observed while resolving and identifying the root too.
    /// A filesystem call already in progress can still delay retirement.
    pub fn new_with_cancel(
        root: &Path,
        limits: EnumerationLimits,
        cancel: &AtomicBool,
    ) -> io::Result<Self> {
        if limits.max_depth == 0
            || limits.max_depth > 64
            || limits.max_path_bytes == 0
            || limits.max_path_bytes > 256 * 1024
            || limits.max_entries == 0
        {
            return Err(invalid("Invalid directory enumeration limits"));
        }
        let (directory, pin) =
            crate::platform::import_source::pin_directory_with_cancel(root, cancel)?;
        let root_copy = directory.clone();
        let retained = extent(&directory)
            .checked_add(extent(&root_copy))
            .ok_or_else(|| invalid("Selected directory exceeds path budget"))?;
        if retained > limits.max_path_bytes {
            return Err(invalid("Selected directory exceeds path budget"));
        }
        let entries = std::fs::read_dir(&directory.path);
        if cancel.load(Ordering::Acquire) {
            return Err(interrupted());
        }
        let entries = entries?;
        Ok(Self {
            root: root_copy,
            frames: vec![Frame {
                directory,
                entries,
                _pin: pin,
            }],
            limits,
            retained_path_bytes: retained,
            examined: 0,
            clean: true,
            ended: false,
            high_frames: 1,
            high_path_bytes: retained,
            #[cfg(test)]
            file_identity_calls: 0,
            #[cfg(test)]
            cancel_on_skip: false,
            #[cfg(test)]
            before_metadata: None,
            #[cfg(test)]
            cancel_after_identity: None,
        })
    }

    pub fn root(&self) -> &IdentifiedSource {
        &self.root
    }
    pub fn is_complete(&self) -> bool {
        self.ended && self.clean
    }
    pub fn examined_entries(&self) -> u64 {
        self.examined
    }
    pub fn high_frames(&self) -> usize {
        self.high_frames
    }
    pub fn high_path_bytes(&self) -> usize {
        self.high_path_bytes
    }

    #[cfg(test)]
    pub(crate) fn file_identity_calls_for_test(&self) -> u64 {
        self.file_identity_calls
    }

    pub fn cancel(&mut self) {
        self.clean = false;
        self.ended = true;
        self.frames.clear();
        self.retained_path_bytes = extent(&self.root);
    }

    fn stop_if_cancelled(&mut self, cancel: &AtomicBool) -> bool {
        if cancel.load(Ordering::Acquire) {
            self.cancel();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    fn after_identity(&self, stage: IdentityStage, cancel: &AtomicBool) {
        if self.cancel_after_identity == Some(stage) {
            cancel.store(true, Ordering::Release);
        }
    }

    /// Cancellation is checked between filesystem operations. A hung storage
    /// driver can still delay an operation; this is not a driver deadline.
    pub fn next_with_cancel(
        &mut self,
        cancel: &AtomicBool,
    ) -> Option<io::Result<IdentifiedSource>> {
        self.next_matching_with_cancel(cancel, false)
    }

    /// Import-only selection: ignore unsupported regular files before identity
    /// work. Entry/metadata errors, reparse entries, traversal and all limits
    /// still affect completeness. General enumeration retains every file.
    pub fn next_supported_with_cancel(
        &mut self,
        cancel: &AtomicBool,
    ) -> Option<io::Result<IdentifiedSource>> {
        self.next_matching_with_cancel(cancel, true)
    }

    fn next_matching_with_cancel(
        &mut self,
        cancel: &AtomicBool,
        supported_only: bool,
    ) -> Option<io::Result<IdentifiedSource>> {
        loop {
            if self.ended {
                return None;
            }
            if self.stop_if_cancelled(cancel) {
                return Some(Err(interrupted()));
            }
            let entry = match self.frames.last_mut() {
                Some(frame) => frame.entries.next(),
                None => {
                    self.ended = true;
                    return None;
                }
            };
            if self.stop_if_cancelled(cancel) {
                return Some(Err(interrupted()));
            }
            let entry = match entry {
                None => {
                    let frame = self.frames.pop().expect("A directory frame was active");
                    self.retained_path_bytes -= extent(&frame.directory);
                    if self.stop_if_cancelled(cancel) {
                        return Some(Err(interrupted()));
                    }
                    let result = crate::platform::import_source::identify_with_cancel(
                        &frame.directory.path,
                        true,
                        cancel,
                    );
                    #[cfg(test)]
                    self.after_identity(IdentityStage::DirectoryRevalidation, cancel);
                    if self.stop_if_cancelled(cancel) {
                        return Some(Err(interrupted()));
                    }
                    match result {
                        Ok(now)
                            if now.path_key == frame.directory.path_key
                                && now.mtime_ns == frame.directory.mtime_ns =>
                        {
                            continue;
                        }
                        Ok(_) => {
                            self.clean = false;
                            return Some(Err(io::Error::other(
                                "Directory changed during enumeration",
                            )));
                        }
                        Err(error) => {
                            self.clean = false;
                            return Some(Err(error));
                        }
                    }
                }
                Some(Err(error)) => {
                    self.clean = false;
                    return Some(Err(error));
                }
                Some(Ok(entry)) => entry,
            };
            if self.examined == self.limits.max_entries {
                self.cancel();
                return Some(Err(invalid("Directory entry budget exceeded")));
            }
            self.examined += 1;
            let path = entry.path();
            #[cfg(test)]
            if let Some(hook) = self.before_metadata {
                hook(&path, cancel);
            }
            if self.stop_if_cancelled(cancel) {
                return Some(Err(interrupted()));
            }
            let metadata = std::fs::symlink_metadata(&path);
            if self.stop_if_cancelled(cancel) {
                return Some(Err(interrupted()));
            }
            let metadata = match metadata {
                Ok(value) => value,
                Err(error) => {
                    self.clean = false;
                    return Some(Err(error));
                }
            };
            if crate::platform::is_redirected(&metadata) {
                self.clean = false;
                return Some(Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Reparse entry skipped",
                )));
            }
            if metadata.is_dir() {
                if self.frames.len() == self.limits.max_depth {
                    self.clean = false;
                    return Some(Err(invalid("Directory depth budget exceeded")));
                }
                let result =
                    crate::platform::import_source::pin_directory_with_cancel(&path, cancel);
                #[cfg(test)]
                self.after_identity(IdentityStage::DirectoryPin, cancel);
                if self.stop_if_cancelled(cancel) {
                    return Some(Err(interrupted()));
                }
                let (directory, pin) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        self.clean = false;
                        return Some(Err(error));
                    }
                };
                let Some(retained) = self.retained_path_bytes.checked_add(extent(&directory))
                else {
                    self.clean = false;
                    return Some(Err(invalid("Directory path budget exceeded")));
                };
                if retained > self.limits.max_path_bytes {
                    self.clean = false;
                    return Some(Err(invalid("Directory path budget exceeded")));
                }
                let entries = std::fs::read_dir(&directory.path);
                if self.stop_if_cancelled(cancel) {
                    return Some(Err(interrupted()));
                }
                match entries {
                    Ok(entries) => {
                        self.frames.push(Frame {
                            directory,
                            entries,
                            _pin: pin,
                        });
                        self.retained_path_bytes = retained;
                        self.high_frames = self.high_frames.max(self.frames.len());
                        self.high_path_bytes = self.high_path_bytes.max(retained);
                    }
                    Err(error) => {
                        self.clean = false;
                        return Some(Err(error));
                    }
                }
                continue;
            }
            if !metadata.is_file() {
                self.clean = false;
                return Some(Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Non-file entry skipped",
                )));
            }
            if supported_only && !supported_extension(&path) {
                #[cfg(test)]
                if self.cancel_on_skip {
                    cancel.store(true, Ordering::Release);
                }
                continue;
            }
            #[cfg(test)]
            {
                self.file_identity_calls += 1;
            }
            let result = crate::platform::import_source::identify_with_cancel(&path, false, cancel);
            #[cfg(test)]
            self.after_identity(IdentityStage::File, cancel);
            if self.stop_if_cancelled(cancel) {
                return Some(Err(interrupted()));
            }
            if result.is_err() {
                self.clean = false;
            }
            return Some(result);
        }
    }
}

impl Iterator for Enumerator {
    type Item = io::Result<IdentifiedSource>;
    fn next(&mut self) -> Option<Self::Item> {
        self.next_with_cancel(&AtomicBool::new(false))
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Directory enumeration canceled")
}

fn extent(source: &IdentifiedSource) -> usize {
    source.path.capacity() + source.path_bytes.capacity() + source.path_key.capacity()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        ffi::OsString,
        fs,
        io::Read,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            process::CommandExt,
        },
        process::Command,
    };

    fn fixture(label: &str) -> (crate::test_support::Sandbox, PathBuf) {
        let sandbox = crate::test_support::Sandbox::new(label);
        let root = sandbox.paths.root().join("sources 日本語 space");
        fs::create_dir(&root).unwrap();
        (sandbox, root)
    }

    #[test]
    fn unicode_case_hardlink_identity_and_read_only_verified_open() {
        let (_sandbox, root) = fixture("source-identity");
        let file = root.join("音楽 test.WaV");
        fs::write(&file, b"synthetic source bytes").unwrap();
        let selected = identify(&file).unwrap();
        assert_eq!(decode_path(&selected.path_bytes).unwrap(), selected.path);
        let uppercase = PathBuf::from(file.as_os_str().to_str().unwrap().to_uppercase());
        assert_eq!(identify(&uppercase).unwrap().path_key, selected.path_key);
        let hardlink = root.join("alias.wav");
        fs::hard_link(&file, &hardlink).unwrap();
        assert_eq!(identify(&hardlink).unwrap().path_key, selected.path_key);
        assert!(supported_extension(&file));
        let overlapped = open_verified_overlapped(&selected).unwrap();
        assert!(fs::remove_file(&file).is_err());
        drop(overlapped);
        let mut opened = open_verified(&selected).unwrap();
        let mut bytes = Vec::new();
        opened.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"synthetic source bytes");
        assert!(fs::write(&file, b"cannot overwrite pinned read").is_err());
        drop(opened);
        fs::write(&file, b"changed").unwrap();
        assert!(open_verified(&selected).is_err());
    }

    #[test]
    fn rename_preserves_object_identity_and_path_replacement_is_new() {
        let (_sandbox, root) = fixture("source-replacement");
        let path = root.join("original.wav");
        fs::write(&path, b"first synthetic object").unwrap();
        let first = identify(&path).unwrap();
        let moved = root.join("moved.wav");
        fs::rename(&path, &moved).unwrap();
        assert_eq!(identify(&moved).unwrap().path_key, first.path_key);
        fs::write(&path, b"replacement synthetic object").unwrap();
        assert_ne!(identify(&path).unwrap().path_key, first.path_key);
        assert!(open_verified(&first).is_err());
    }

    #[test]
    fn verified_modes_reject_each_stale_hint_and_real_file_changes() {
        let (_sandbox, root) = fixture("verified-file-changes");
        let path = root.join("曲.wav");
        fs::write(&path, b"synthetic").unwrap();
        let source = identify(&path).unwrap();
        let cancel = AtomicBool::new(false);
        for hint in 0..3 {
            let mut stale = source.clone();
            match hint {
                0 => stale.path_key[4] ^= 1,
                1 => stale.size += 1,
                _ => stale.mtime_ns += 100,
            }
            assert!(open_verified(&stale).is_err());
            assert!(open_verified_overlapped(&stale).is_err());
            assert!(open_verified_overlapped_with_cancel(&stale, &cancel).is_err());
        }
        // Timestamp-only change with identical bytes must still invalidate all
        // opens; avoid depending on wall-clock or filesystem timestamp cadence.
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(modified + std::time::Duration::from_secs(2)),
        )
        .unwrap();
        drop(file);
        assert!(open_verified(&source).is_err());
        assert!(open_verified_overlapped(&source).is_err());
        assert!(open_verified_overlapped_with_cancel(&source, &cancel).is_err());
        let current = identify(&path).unwrap();
        assert_eq!(current.path_key, source.path_key);
        assert_eq!(current.size, source.size);
        assert_ne!(current.mtime_ns, source.mtime_ns);
        drop(open_verified_overlapped_with_cancel(&current, &cancel).unwrap());
        cancel.store(true, Ordering::Release);
        assert_eq!(
            open_verified_overlapped_with_cancel(&current, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        // Pre-cancellation is observed even if the stored spelling has vanished.
        fs::remove_file(&path).unwrap();
        assert_eq!(
            open_verified_overlapped_with_cancel(&current, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn utf16_unpaired_units_round_trip_without_loss() {
        let (_sandbox, root) = fixture("source-utf16");
        let name = OsString::from_wide(&[
            b'x' as u16,
            0xd800,
            b'.' as u16,
            b'w' as u16,
            b'a' as u16,
            b'v' as u16,
        ]);
        let file = root.join(name);
        fs::write(&file, b"synthetic").unwrap();
        let source = identify(&file).unwrap();
        let reconstructed = decode_path(&source.path_bytes).unwrap();
        assert_eq!(
            reconstructed.as_os_str().encode_wide().collect::<Vec<_>>(),
            source.path.as_os_str().encode_wide().collect::<Vec<_>>()
        );
        assert!(
            source
                .path
                .as_os_str()
                .encode_wide()
                .any(|unit| unit == 0xd800)
        );
        assert!(decode_path(&[0, 0]).is_err());
        assert!(decode_path(&[1]).is_err());
        assert!(decode_path(&[]).is_err());
        assert!(decode_path(&vec![1; MAX_PATH_BYTES + 2]).is_err());
    }

    #[test]
    fn rejects_remote_device_stream_relative_and_nul_selections() {
        for value in [
            r"\\server\share\file.wav",
            r"\\?\UNC\server\share\file.wav",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\file.wav",
            r"C:file.wav",
            "relative.wav",
            r"C:\file.wav:stream",
        ] {
            assert!(identify(Path::new(value)).is_err(), "{value}");
        }
        let nul = OsString::from_wide(&[b'C' as u16, b':' as u16, b'\\' as u16, 0, b'x' as u16]);
        assert!(identify(Path::new(&nul)).is_err());
    }

    #[test]
    fn scanner_filter_matches_general_supported_identities_without_identifying_other_files() {
        use std::collections::BTreeSet;
        let (_sandbox, root) = fixture("scanner-filter-mixed");
        let child = root.join("directory.txt");
        let deep = child.join("extensionless");
        fs::create_dir_all(&deep).unwrap();
        fs::write(root.join("曲.WaV"), b"generated").unwrap();
        fs::write(child.join("nested.FLAC"), b"generated").unwrap();
        let unpaired_stem = OsString::from_wide(&[
            b'x' as u16,
            0xd800,
            b'.' as u16,
            b'w' as u16,
            b'a' as u16,
            b'v' as u16,
        ]);
        fs::write(deep.join(unpaired_stem), b"generated").unwrap();
        for name in ["cover.JPG", "text.txt", "extensionless", ".wav"] {
            fs::write(root.join(name), b"generated nonmusic").unwrap();
        }
        let unpaired_extension = OsString::from_wide(&[b'x' as u16, b'.' as u16, 0xd800]);
        fs::write(root.join(unpaired_extension), b"generated nonmusic").unwrap();
        let mut general = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let expected: BTreeSet<_> = general
            .by_ref()
            .map(Result::unwrap)
            .filter(|source| supported_extension(&source.path))
            .map(|source| (source.path_bytes, source.path_key))
            .collect();
        assert_eq!(expected.len(), 3);
        assert_eq!(general.file_identity_calls_for_test(), 8);
        assert_eq!(general.examined_entries(), 10);
        assert!(general.is_complete());

        let mut filtered = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let cancel = AtomicBool::new(false);
        let mut actual = BTreeSet::new();
        while let Some(source) = filtered.next_supported_with_cancel(&cancel) {
            let source = source.unwrap();
            assert!(supported_extension(&source.path));
            actual.insert((source.path_bytes, source.path_key));
        }
        assert_eq!(actual, expected);
        assert_eq!(filtered.file_identity_calls_for_test(), 3);
        assert_eq!(filtered.examined_entries(), general.examined_entries());
        assert_eq!(filtered.high_frames(), 3);
        assert!(filtered.is_complete());
    }

    #[test]
    fn scanner_filter_keeps_entry_depth_path_and_mid_skip_cancel_bounds() {
        let (_sandbox, root) = fixture("scanner-filter-bounds");
        for index in 0..8 {
            fs::write(root.join(format!("{index}.txt")), b"generated").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut filtered = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        filtered.cancel_on_skip = true;
        assert_eq!(
            filtered
                .next_supported_with_cancel(&cancel)
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(filtered.examined_entries(), 1);
        assert_eq!(filtered.file_identity_calls_for_test(), 0);
        assert!(!filtered.is_complete());
        assert!(filtered.next_supported_with_cancel(&cancel).is_none());

        let cancel = AtomicBool::new(false);
        let child = root.join("directory.txt");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("nested.wav"), b"generated").unwrap();
        let root_extent = extent(&identify_directory(&root).unwrap());
        for limits in [
            EnumerationLimits {
                max_entries: 3,
                ..EnumerationLimits::default()
            },
            EnumerationLimits {
                max_depth: 1,
                ..EnumerationLimits::default()
            },
            EnumerationLimits {
                max_path_bytes: root_extent * 2,
                ..EnumerationLimits::default()
            },
        ] {
            let mut filtered = Enumerator::new(&root, limits).unwrap();
            let mut errors = 0;
            while let Some(source) = filtered.next_supported_with_cancel(&cancel) {
                errors += usize::from(source.is_err());
            }
            assert!(errors > 0);
            assert!(!filtered.is_complete());
            if limits.max_entries == 3 {
                assert_eq!(filtered.examined_entries(), 3);
                assert!(filtered.file_identity_calls_for_test() <= 1);
            } else {
                assert_eq!(filtered.file_identity_calls_for_test(), 0);
            }
        }
    }

    #[test]
    fn scanner_filter_preserves_unsupported_entry_metadata_failure() {
        let (_sandbox, root) = fixture("scanner-filter-metadata-failure");
        fs::write(root.join("removed-before-metadata.txt"), b"generated").unwrap();
        let mut filtered = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        // Remove this test-owned entry only after read_dir yields it, making the
        // metadata failure deterministic without relying on filesystem timing.
        filtered.before_metadata = Some(|path, _| fs::remove_file(path).unwrap());
        let cancel = AtomicBool::new(false);
        assert_eq!(
            filtered
                .next_supported_with_cancel(&cancel)
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(filtered.examined_entries(), 1);
        assert_eq!(filtered.file_identity_calls_for_test(), 0);
        while filtered.next_supported_with_cancel(&cancel).is_some() {}
        assert!(!filtered.is_complete());
    }

    #[test]
    fn streaming_eof_depth_entry_path_and_cancel_limits() {
        let (_sandbox, root) = fixture("source-enumeration");
        for index in 0..50 {
            fs::write(root.join(format!("{index}.wav")), b"synthetic").unwrap();
        }
        let child = root.join("child");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("nested.flac"), b"synthetic").unwrap();
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let mut count = 0;
        for source in scan.by_ref() {
            source.unwrap();
            count += 1;
        }
        assert_eq!(count, 51);
        assert!(scan.is_complete());
        assert_eq!(scan.examined_entries(), 52);
        assert_eq!(scan.high_frames(), 2);
        assert!(scan.high_path_bytes() <= 256 * 1024);

        let mut scan = Enumerator::new(
            &root,
            EnumerationLimits {
                max_depth: 1,
                ..EnumerationLimits::default()
            },
        )
        .unwrap();
        assert!(scan.by_ref().any(|value| value.is_err()));
        scan.by_ref().for_each(drop);
        assert!(!scan.is_complete());

        let mut scan = Enumerator::new(
            &root,
            EnumerationLimits {
                max_entries: 3,
                ..EnumerationLimits::default()
            },
        )
        .unwrap();
        scan.by_ref().for_each(drop);
        assert!(!scan.is_complete());
        assert_eq!(scan.examined_entries(), 3);

        let root_extent = extent(&identify_directory(&root).unwrap());
        let mut scan = Enumerator::new(
            &root,
            EnumerationLimits {
                max_path_bytes: root_extent * 2,
                ..EnumerationLimits::default()
            },
        )
        .unwrap();
        scan.by_ref().for_each(drop);
        assert!(!scan.is_complete());
        assert_eq!(scan.high_frames(), 1);

        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let canceled = AtomicBool::new(true);
        assert_eq!(
            scan.next_with_cancel(&canceled)
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(scan.next().is_none());
        assert!(!scan.is_complete());
    }

    #[test]
    fn scanner_cancel_between_entry_and_metadata_releases_directory_pins() {
        let (_sandbox, root) = fixture("scanner-cancel-before-metadata");
        fs::write(root.join("selected.wav"), b"generated").unwrap();
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let moved = root.with_file_name("moved source");
        // A canceled request must retire before the next filesystem operation,
        // even if the entry was removed after read_dir yielded its name.
        scan.before_metadata = Some(|path, cancel| {
            fs::remove_file(path).unwrap();
            cancel.store(true, Ordering::Release);
        });
        let cancel = AtomicBool::new(false);
        let error = scan
            .next_supported_with_cancel(&cancel)
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(scan.examined_entries(), 1);
        assert_eq!(scan.file_identity_calls_for_test(), 0);
        assert_eq!(scan.retained_path_bytes, extent(scan.root()));
        assert!(scan.frames.is_empty());
        assert!(!scan.is_complete());
        assert!(scan.next_supported_with_cancel(&cancel).is_none());
        // Original pins are released before the Enumerator itself is dropped.
        fs::rename(&root, &moved).unwrap();
    }

    #[test]
    fn scanner_cancellation_after_identity_retires_all_frames_before_return() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_WRITE, FILE_SHARE_READ,
        };
        for (index, stage) in [
            IdentityStage::DirectoryPin,
            IdentityStage::File,
            IdentityStage::DirectoryRevalidation,
        ]
        .into_iter()
        .enumerate()
        {
            let (_sandbox, root) = fixture(&format!("scanner-cancel-after-identity-{index}"));
            let child = root.join("child");
            fs::create_dir(&child).unwrap();
            fs::write(child.join("generated.wav"), b"synthetic").unwrap();
            let cancel = AtomicBool::new(false);
            let mut scan =
                Enumerator::new_with_cancel(&root, EnumerationLimits::default(), &cancel).unwrap();
            scan.cancel_after_identity = Some(stage);
            let mut returned = 0;
            loop {
                match scan.next_supported_with_cancel(&cancel).unwrap() {
                    Ok(_) => returned += 1,
                    Err(error) => {
                        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
                        break;
                    }
                }
            }
            assert_eq!(
                returned,
                usize::from(stage == IdentityStage::DirectoryRevalidation)
            );
            assert!(!scan.is_complete());
            assert!(scan.next_supported_with_cancel(&cancel).is_none());
            assert!(scan.frames.is_empty());
            assert_eq!(scan.retained_path_bytes, extent(scan.root()));
            for directory in [&root, &child] {
                // Ordinary writable opens remain usable while scan stays alive.
                // The empty frame owners above establish retirement through
                // RAII; attribute-only pins are not universal sharing fences.
                fs::OpenOptions::new()
                    .access_mode(FILE_GENERIC_WRITE)
                    .share_mode(FILE_SHARE_READ)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                    .open(directory)
                    .unwrap();
            }
        }
        let (_sandbox, root) = fixture("scanner-cancel-before-root");
        let cancel = AtomicBool::new(true);
        assert_eq!(
            Enumerator::new_with_cancel(
                &root.join("absent"),
                EnumerationLimits::default(),
                &cancel,
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn long_canonical_paths_keep_exact_identity_and_complete() {
        let (_sandbox, root) = fixture("scanner-long-canonical");
        let mut child = root.clone();
        for index in 0..3 {
            child.push(format!("{index}{}", "長".repeat(180)));
        }
        fs::create_dir_all(&child).unwrap();
        let path = child.join("曲.FLAC");
        fs::write(&path, b"generated").unwrap();
        let expected = identify(&path).unwrap();
        assert!(expected.path_bytes.len() > 512 * 2);
        assert_eq!(decode_path(&expected.path_bytes).unwrap(), expected.path);
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            scan.next_supported_with_cancel(&cancel).unwrap().unwrap(),
            expected
        );
        assert!(scan.next_supported_with_cancel(&cancel).is_none());
        assert!(scan.is_complete());
        assert!(scan.frames.is_empty());
        assert_eq!(scan.examined_entries(), 4);
        assert_eq!(scan.high_frames(), 4);
        assert_eq!(scan.retained_path_bytes, extent(scan.root()));
        fs::rename(&root, root.with_file_name("moved long source")).unwrap();
    }

    #[test]
    fn replaced_directory_at_eof_never_reports_complete() {
        let (_sandbox, root) = fixture("scanner-replaced-root");
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let moved = root.with_file_name("moved original");
        // Some hosts permit this rename despite the retained attribute handle.
        // If it is refused, retirement must release the original pin instead.
        if fs::rename(&root, &moved).is_err() {
            scan.cancel();
            fs::rename(&root, &moved).unwrap();
        } else {
            fs::create_dir(&root).unwrap();
            let replacement = identify_directory(&root).unwrap();
            assert_ne!(replacement.path_key, scan.root().path_key);
            assert!(scan.by_ref().any(|result| result.is_err()));
            scan.by_ref().for_each(drop);
        }
        assert!(!scan.is_complete());
        assert!(scan.frames.is_empty());
    }

    #[test]
    fn changed_directory_timestamp_at_eof_never_reports_complete() {
        let (_sandbox, root) = fixture("source-mutated-root");
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let mut filtered = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        // Natural directory timestamps may update lazily on NTFS. Set a real
        // different filesystem timestamp rather than relying on timing.
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::{
            Foundation::FILETIME,
            Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
                FILE_WRITE_ATTRIBUTES, SetFileTime,
            },
        };
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&root)
            .unwrap();
        let ticks =
            (scan.root().mtime_ns as i128 / 100 + 116_444_736_000_000_000 + 10_000_000) as u64;
        let modified = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        assert_ne!(
            unsafe {
                SetFileTime(
                    handle.as_raw_handle().cast(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &modified,
                )
            },
            0
        );
        drop(handle);
        scan.by_ref().for_each(drop);
        assert!(!scan.is_complete());
        let cancel = AtomicBool::new(false);
        while filtered.next_supported_with_cancel(&cancel).is_some() {}
        assert!(!filtered.is_complete());
        assert!(identify(&root.join("missing.wav")).is_err());
    }

    struct Junction(PathBuf);
    impl Drop for Junction {
        fn drop(&mut self) {
            fs::remove_dir(&self.0).unwrap();
        }
    }

    #[test]
    fn reparse_selected_and_enumerated_paths_are_rejected_without_following() {
        let (_sandbox, root) = fixture("source-reparse");
        let outside = root.parent().unwrap().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("external.wav"), b"synthetic external").unwrap();
        let alias = root.join("junction");
        // Windows PowerShell 5.1 prepends the NT prefix itself. Passing a
        // canonical verbatim target produces a malformed doubled prefix.
        let target = outside.to_str().unwrap();
        let target = target.strip_prefix(r"\\?\").unwrap_or(target);
        assert_eq!(target.as_bytes().get(1), Some(&b':'));
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:KOUPHONIC_SOURCE_LINK -Target $env:KOUPHONIC_SOURCE_TARGET -ErrorAction Stop | Out-Null"])
            .env("KOUPHONIC_SOURCE_LINK", &alias)
            .env("KOUPHONIC_SOURCE_TARGET", target)
            .creation_flags(0x08000000)
            .output().unwrap();
        assert!(
            output.status.success(),
            "Junction fixture path={alias:?} target={target:?} exit={:?}\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        let junction = Junction(alias.clone());
        assert!(identify_directory(&alias).is_err());
        assert!(identify(&alias.join("external.wav")).is_err());
        let mut scan = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let mut errors = 0;
        let mut files = 0;
        for result in scan.by_ref() {
            if result.is_err() {
                errors += 1;
            } else {
                files += 1;
            }
        }
        assert_eq!((files, errors), (0, 1));
        assert!(!scan.is_complete());
        let mut filtered = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
        let cancel = AtomicBool::new(false);
        let mut errors = 0;
        while let Some(result) = filtered.next_supported_with_cancel(&cancel) {
            assert!(result.is_err());
            errors += 1;
        }
        assert_eq!(errors, 1);
        assert_eq!(filtered.file_identity_calls_for_test(), 0);
        assert!(!filtered.is_complete());
        assert_eq!(
            fs::read(outside.join("external.wav")).unwrap(),
            b"synthetic external"
        );
        drop(junction);
    }
}

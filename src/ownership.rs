//! Lifetime ownership of one resolved portable installation.
//!
//! Acquisition precedes settings reads and database/recovery work. The persistent
//! lock file is never truncated, written, or removed: its existence is not a lock.
//! Only the OS handle establishes ownership, including across an abrupt exit.

use crate::platform::ownership::FileLock;
use crate::storage::AppPaths;
use std::fs;
use std::io;
use std::path::PathBuf;

pub const INSTALLATION_LOCK_NAME: &str = ".kouphonic.lock";

/// Owns one installation until the guard's final owner drops it.
///
/// Callers may retain an `Arc<InstallationGuard>` through validation, recovery,
/// settings activity, database work, and final native-resource closure. A guard
/// cannot be cloned into a second independent OS handle or explicitly unlocked.
#[derive(Debug)]
pub struct InstallationGuard {
    root: PathBuf,
    _lock: FileLock,
}

impl InstallationGuard {
    /// Acquires without waiting and without creating any data directories.
    ///
    /// Another owner produces `WouldBlock`; denied/invalid storage produces a
    /// distinct visible I/O error. The fixed root-local name is ownership metadata
    /// and cannot redirect through a pre-existing symlink/reparse point. As with
    /// AppPaths, hostile concurrent directory replacement is outside this model.
    pub fn acquire(paths: &AppPaths) -> io::Result<Self> {
        let lock_path = paths.root().join(INSTALLATION_LOCK_NAME);
        match fs::symlink_metadata(&lock_path) {
            Ok(metadata) => {
                if !metadata.is_file() || crate::platform::is_redirected(&metadata) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Installation ownership path is not a regular non-redirected file",
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        let lock = FileLock::acquire(&lock_path)?;
        Ok(Self {
            root: paths.root().to_path_buf(),
            _lock: lock,
        })
    }

    pub(crate) fn covers(&self, paths: &AppPaths) -> bool {
        self.root == paths.root()
    }
}

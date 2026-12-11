//! Validate native replay on a private copy before admitting original recovery.
//! Scratch is disposable; originals are never replaced or manually stripped of
//! companions. SQLite alone executes the admitted rollback/checkpoint protocol.

use super::*;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const SUFFIXES: [&str; 4] = ["", "-journal", "-wal", "-shm"];
const MAX_SHM_BYTES: u64 = 16 * 1024 * 1024;

fn artifact(paths: &AppPaths, suffix: &str) -> PathBuf {
    let mut name = paths.database_path().as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

pub(super) fn recover_if_needed_cancellable(
    paths: &AppPaths,
    installation: &Arc<InstallationGuard>,
    startup: &Arc<StartupControl>,
) -> Result<(), LibraryError> {
    startup.phase("recovery")?;
    // Refuse the complete original set before even reclaiming crash scratch.
    paths.validate_sqlite_artifacts()?;
    let mut present = [false; 4];
    for (index, suffix) in SUFFIXES.iter().enumerate() {
        startup.check()?;
        let path = artifact(paths, suffix);
        paths.validate_data_path(&path)?;
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if !metadata.is_file() {
                    return Err(LibraryError::RecoveryRequired);
                }
                present[index] = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    if !present[1..].iter().any(|x| *x) {
        // A process may have finished original recovery and exited before its
        // disposable snapshot was removed. Reclaim only known scratch entries.
        let scratch_paths = paths.recovery_paths();
        if scratch_paths.database_path().parent().unwrap().exists() {
            Scratch::prepare(&scratch_paths)?.cleanup()?;
        }
        return Ok(());
    }
    if !present[0] || present[1] && present[2] {
        return Err(LibraryError::RecoveryRequired);
    }
    // Fixed four input handles deny writes/deletion throughout snapshot creation
    // and validation, and reject an already active raw SQLite writer on Windows.
    let mut inputs: [Option<File>; 4] = std::array::from_fn(|_| None);
    for (index, suffix) in SUFFIXES.iter().enumerate() {
        if !present[index] {
            continue;
        }
        let file = crate::platform::recovery_input(&artifact(paths, suffix)).map_err(|error| {
            if matches!(error.raw_os_error(), Some(32 | 33)) {
                LibraryError::RecoveryRequired
            } else {
                error.into()
            }
        })?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || crate::platform::is_redirected(&metadata) {
            return Err(LibraryError::RecoveryRequired);
        }
        let limit = match index {
            0 => MAX_STARTUP_DATABASE_BYTES,
            3 => MAX_SHM_BYTES,
            _ => MAX_WAL_BYTES,
        };
        if metadata.len() > limit {
            return Err(LibraryError::ValidationLimit);
        }
        if index == 0 && metadata.permissions().readonly() {
            return Err(LibraryError::ReadOnlyStorage);
        }
        if index == 3 && metadata.len() % 32768 != 0 {
            return Err(LibraryError::RecoveryRequired);
        }
        inputs[index] = Some(file);
    }
    if present[1] {
        companions::validate_journal_cancellable(
            &artifact(paths, "-journal"),
            MAX_STARTUP_DATABASE_PAGES,
            MAX_WAL_BYTES,
            startup,
        )?;
    }
    if present[2] {
        companions::validate_wal_cancellable(
            &artifact(paths, "-wal"),
            MAX_STARTUP_DATABASE_PAGES,
            MAX_WAL_BYTES,
            startup,
        )?;
    }

    let scratch_paths = paths.recovery_paths();
    let scratch = Scratch::prepare(&scratch_paths)?;
    let mut buffer = [0u8; 64 * 1024];
    for index in 0..3 {
        let Some(input) = inputs[index].as_mut() else {
            continue;
        };
        let target = artifact(&scratch_paths, SUFFIXES[index]);
        scratch_paths.validate_data_path(&target)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
        loop {
            startup.check()?;
            let length = input.read(&mut buffer)?;
            if length == 0 {
                break;
            }
            output.write_all(&buffer[..length])?;
        }
        output.sync_all()?;
    }
    phase("snapshot");
    replay_and_validate(&scratch_paths, installation, startup)?;
    phase("validated-copy");
    // The private copy has proven the complete recovered logical image. Native
    // recovery on originals starts only after every admission check succeeded.
    drop(inputs);
    startup.phase("before-original-recovery")?;
    phase("before-original");
    replay_and_validate(paths, installation, startup)?;
    phase("validated-original");
    // Exclusive recovery never opens/trusts the derived SHM cache. Once the
    // recovered original is validated and closed in DELETE mode, retire only
    // this cache. A crash here can leave standalone SHM; next startup validates
    // a fresh private main-image copy before retiring that residue too.
    paths.validate_sqlite_artifacts()?;
    remove_if_present(&artifact(paths, "-shm"))?;
    phase("recovered-original");
    scratch.cleanup()?;
    Ok(())
}

fn replay_and_validate(
    paths: &AppPaths,
    installation: &Arc<InstallationGuard>,
    startup: &Arc<StartupControl>,
) -> Result<(), LibraryError> {
    let mut db =
        Database::connect_startup(paths, OpenFlags::SQLITE_OPEN_READ_WRITE, startup.clone())?;
    db.vfs.as_ref().unwrap().admit();
    db.installation = Some(Arc::clone(installation));
    if db.c().is_readonly("main")? {
        return Err(LibraryError::ReadOnlyStorage);
    }
    db.configure_runtime()?;
    // Forces native journal/WAL replay without assuming a recognized schema.
    db.c()
        .query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
            r.get::<_, i64>(0)
        })?;
    let checkpoint: (i64, i64, i64) =
        db.c()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
    if checkpoint.0 != 0 {
        return Err(LibraryError::RecoveryRequired);
    }
    db.c().pragma_update(None, "journal_mode", "DELETE")?;
    // An empty/non-hot rollback journal can survive a read-only replay when
    // DELETE was already selected. Let SQLite itself retire that admitted empty
    // companion; never strip a journal manually or relax immutable preflight.
    // This runs on the private image first, before any original recovery.
    let journal = artifact(paths, "-journal");
    paths.validate_data_path(&journal)?;
    match fs::symlink_metadata(&journal) {
        Ok(metadata) if metadata.is_file() && metadata.len() == 0 => {
            startup.check()?;
            if !db.c().is_autocommit() {
                return Err(LibraryError::RecoveryRequired);
            }
            // The matched pager retains empty journals in exclusive locking
            // mode. Hold an explicit EXCLUSIVE transaction across the mode
            // flag change and restore it before ending that transaction. The
            // physical exclusion is never surrendered to another SQL owner.
            db.c().execute_batch("BEGIN EXCLUSIVE")?;
            let retire = (|| -> Result<(), LibraryError> {
                let mode: String =
                    db.c()
                        .pragma_update_and_check(None, "locking_mode", "NORMAL", |row| {
                            row.get(0)
                        })?;
                if mode != "normal" {
                    return Err(LibraryError::RecoveryRequired);
                }
                startup.phase("empty-journal-normal-held")?;
                #[cfg(all(test, windows))]
                startup_empty_journal_tests::assert_other_sqlite_owner_excluded(paths);
                for (requested, expected) in [("TRUNCATE", "truncate"), ("DELETE", "delete")] {
                    let actual: String =
                        db.c()
                            .pragma_update_and_check(None, "journal_mode", requested, |row| {
                                row.get(0)
                            })?;
                    if actual != expected {
                        return Err(LibraryError::RecoveryRequired);
                    }
                }
                startup.phase("empty-journal-before-exclusive-restore")?;
                Ok(())
            })();
            if retire.is_err() {
                startup.begin_cleanup();
            }
            #[cfg(all(test, windows))]
            startup_empty_journal_tests::inject_restore_interruption_if_armed(&db);
            let restored: rusqlite::Result<String> =
                db.c()
                    .pragma_update_and_check(None, "locking_mode", "EXCLUSIVE", |row| row.get(0));
            let failure = match (retire, restored) {
                (Err(primary), Err(cleanup)) => {
                    Some(LibraryError::startup_cleanup(Some(primary), cleanup))
                }
                (Err(primary), Ok(_)) => Some(primary),
                (Ok(()), Err(error)) => Some(error.into()),
                (Ok(()), Ok(mode)) if mode != "exclusive" => Some(LibraryError::RecoveryRequired),
                (Ok(()), Ok(_)) => None,
            };
            if let Some(error) = failure {
                return Err(db.reject_startup_validation(error, startup));
            }
            if let Err(error) = db.c().execute_batch("ROLLBACK") {
                return Err(db.reject_startup_validation(error.into(), startup));
            }
        }
        Ok(metadata) if !metadata.is_file() => return Err(LibraryError::RecoveryRequired),
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    if fs::metadata(paths.database_path())?.len() != 0 {
        // Includes the active settings mirror, stored field bases, exact
        // decimal projections, sort keys and latest-attempt diagnostics.
        db.validate_schema()?;
    } else {
        // An interrupted initial schema transaction may roll back to no pages.
        // There is no committed schema or data to retain in that state.
        let objects: i64 = db
            .c()
            .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
        if objects != 0 {
            return Err(LibraryError::InvalidSchema);
        }
    }
    db.close()
}

struct Scratch {
    paths: AppPaths,
    live: bool,
}
impl Scratch {
    fn prepare(paths: &AppPaths) -> Result<Self, LibraryError> {
        paths.validate_sqlite_artifacts()?;
        let directory = paths.database_path().parent().unwrap();
        paths.validate_data_path(directory)?;
        if directory.exists() {
            // Crash residue is bounded to this fixed allowlist. Unknown entries
            // are never recursively deleted or treated as recoverable originals.
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                paths.validate_data_path(&entry.path())?;
                if !entry.file_type()?.is_file()
                    || !SUFFIXES
                        .iter()
                        .any(|suffix| entry.path() == artifact(paths, suffix))
                {
                    return Err(LibraryError::RecoveryRequired);
                }
            }
            for suffix in SUFFIXES {
                remove_if_present(&artifact(paths, suffix))?;
            }
            fs::remove_dir(directory)?;
        }
        fs::create_dir(directory)?;
        Ok(Self {
            paths: paths.clone(),
            live: true,
        })
    }
    fn cleanup(mut self) -> Result<(), LibraryError> {
        self.remove()?;
        self.live = false;
        Ok(())
    }
    fn remove(&self) -> std::io::Result<()> {
        // Complete-set check precedes the first unlink, including error cleanup.
        self.paths.validate_sqlite_artifacts()?;
        for suffix in SUFFIXES {
            let path = artifact(&self.paths, suffix);
            self.paths.validate_data_path(&path)?;
            remove_if_present(&path)?;
        }
        fs::remove_dir(self.paths.database_path().parent().unwrap())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if self.live {
            let _ = self.remove();
        }
    }
}
fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn phase(_name: &str) {
    #[cfg(test)]
    if std::env::var("KOUPHONIC_RECOVERY_TEST_PHASE").as_deref() == Ok(_name) {
        // Only test binaries contain this deterministic abrupt-exit fence.
        std::process::exit(81);
    }
}

#[cfg(all(test, windows))]
#[path = "../../dev/tests/database_single_link_recovery.rs"]
mod single_link_tests;

#[cfg(all(test, windows))]
#[path = "../../dev/tests/support/startup_empty_journal_20261102.rs"]
mod startup_empty_journal_tests;

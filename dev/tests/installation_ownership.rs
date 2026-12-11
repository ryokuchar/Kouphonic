#![cfg(windows)]

use kouphonic::ownership::{INSTALLATION_LOCK_NAME, InstallationGuard};
use kouphonic::storage::AppPaths;
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const READY_TIMEOUT: Duration = Duration::from_secs(15);

#[test]
fn transferred_guard_survives_application_close_until_original_main_releases_it() {
    use kouphonic::application::{Application,ApplicationState};
    let fixture=Fixture::new();
    let guard=Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
    let app=Application::start_owned(fixture.paths.clone(),guard.clone()).unwrap();
    let deadline=Instant::now()+READY_TIMEOUT;
    loop {
        if let Some(snapshot)=app.snapshot() {
            if snapshot.state==ApplicationState::Ready {break;}
            assert_ne!(snapshot.state,ApplicationState::Error,"{:?}",snapshot.error);
        }
        assert!(Instant::now()<deadline,"application startup did not complete");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_competing(&fixture.paths);
    app.request_close();
    while !app.is_finished(){assert!(Instant::now()<deadline);std::thread::sleep(Duration::from_millis(10));}
    app.join().unwrap();
    assert_competing(&fixture.paths);
    drop(guard);
    drop(InstallationGuard::acquire(&fixture.paths).unwrap());
}

struct Fixture {
    root: PathBuf,
    paths: AppPaths,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "ownership-test-{}-{} 日本語 space #%",
                std::process::id(),
                TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let executable = root.join("Kouphonic.exe");
        fs::write(&executable, b"owned synthetic executable fixture").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        Self { root, paths }
    }

    fn lock_path(&self) -> PathBuf {
        self.paths.root().join(INSTALLATION_LOCK_NAME)
    }

    fn seed_payloads(&self) {
        fs::create_dir(self.paths.data_dir()).unwrap();
        for (name, bytes) in [
            ("settings.json", b"settings preservation fixture".as_slice()),
            ("library.db", b"database preservation fixture".as_slice()),
            (
                "library.db-journal",
                b"journal preservation fixture".as_slice(),
            ),
            ("library.db-wal", b"wal preservation fixture".as_slice()),
            ("library.db-shm", b"shm preservation fixture".as_slice()),
        ] {
            fs::write(self.paths.data_dir().join(name), bytes).unwrap();
        }
    }

    fn payload_snapshot(&self) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let mut snapshot: Vec<_> = fs::read_dir(self.paths.data_dir())
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), fs::read(entry.path()).unwrap())
            })
            .collect();
        snapshot.sort_by(|left, right| left.0.cmp(&right.0));
        snapshot
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = fs::canonicalize(&self.root).unwrap();
        let parent = fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
        assert!(root.starts_with(&parent) && root != parent);
        fs::remove_dir_all(&root).unwrap();
    }
}

fn assert_competing(paths: &AppPaths) {
    let error = InstallationGuard::acquire(paths).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
    assert!(error.to_string().contains("Another Kouphonic instance"));
}

#[test]
fn ownership_is_a_live_handle_and_never_truncates_or_deletes_the_lock_file() {
    let fixture = Fixture::new();
    let sentinel = b"existing persistent lock bytes are not ownership evidence";
    fs::write(fixture.lock_path(), sentinel).unwrap();
    let owner = InstallationGuard::acquire(&fixture.paths).unwrap();
    assert!(!fixture.paths.data_dir().exists());
    assert_competing(&fixture.paths);
    assert!(fs::remove_file(fixture.lock_path()).is_err());
    let replacement = fixture.root.join("owned-replacement-fixture");
    fs::write(&replacement, b"replacement must remain unused").unwrap();
    assert!(fs::rename(&replacement, fixture.lock_path()).is_err());
    assert_eq!(
        fs::read(&replacement).unwrap(),
        b"replacement must remain unused"
    );
    drop(owner);
    assert_eq!(fs::read(fixture.lock_path()).unwrap(), sentinel);
    drop(InstallationGuard::acquire(&fixture.paths).unwrap());
    assert_eq!(fs::read(fixture.lock_path()).unwrap(), sentinel);
}

#[test]
fn the_final_arc_owner_controls_release_and_distinct_installations_are_independent() {
    let first = Fixture::new();
    let second = Fixture::new();
    let owner = Arc::new(InstallationGuard::acquire(&first.paths).unwrap());
    let retained_owner = Arc::clone(&owner);
    drop(owner);
    assert_competing(&first.paths);
    let independent = InstallationGuard::acquire(&second.paths).unwrap();
    assert_competing(&second.paths);
    drop(retained_owner);
    let reacquired = InstallationGuard::acquire(&first.paths).unwrap();
    assert_competing(&second.paths);
    drop((independent, reacquired));
    assert!(!first.paths.data_dir().exists());
    assert!(!second.paths.data_dir().exists());
}

#[test]
fn unicode_case_and_junction_aliases_share_the_same_installation_owner() {
    let fixture = Fixture::new();
    let alias_fixture = Fixture::new();
    let alias = alias_fixture.root.join("installation alias 日本語");
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:KOUPHONIC_OWNERSHIP_LINK -Target $env:KOUPHONIC_OWNERSHIP_TARGET -ErrorAction Stop | Out-Null"])
        .env("KOUPHONIC_OWNERSHIP_LINK", &alias)
        .env("KOUPHONIC_OWNERSHIP_TARGET", &fixture.root)
        .creation_flags(0x08000000)
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let junction = Junction(alias.clone());
    let alias_paths = AppPaths::from_executable(&alias.join("Kouphonic.exe")).unwrap();
    let uppercase = PathBuf::from(
        fixture
            .root
            .join("Kouphonic.exe")
            .to_str()
            .unwrap()
            .to_uppercase(),
    );
    let uppercase_paths = AppPaths::from_executable(&uppercase).unwrap();
    assert_eq!(fixture.paths.root(), alias_paths.root());
    assert_eq!(fixture.paths.root(), uppercase_paths.root());
    let owner = InstallationGuard::acquire(&fixture.paths).unwrap();
    assert_competing(&alias_paths);
    assert_competing(&uppercase_paths);
    let output = child_command(&fixture, "compete")
        .env("KOUPHONIC_OWNERSHIP_TEST_EXE", alias.join("Kouphonic.exe"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    drop(junction);
    drop(owner);
    drop(InstallationGuard::acquire(&alias_paths).unwrap());
    assert!(!fixture.paths.data_dir().exists());
}

#[test]
fn occupied_or_readonly_lock_storage_fails_visibly_without_payload_changes() {
    let fixture = Fixture::new();
    fixture.seed_payloads();
    let before = fixture.payload_snapshot();
    fs::create_dir(fixture.lock_path()).unwrap();
    let error = InstallationGuard::acquire(&fixture.paths).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    fs::remove_dir(fixture.lock_path()).unwrap();
    fs::write(fixture.lock_path(), b"preserve readonly lock").unwrap();
    let original = fs::metadata(fixture.lock_path()).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(fixture.lock_path(), readonly).unwrap();
    let result = InstallationGuard::acquire(&fixture.paths);
    fs::set_permissions(fixture.lock_path(), original).unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read(fixture.lock_path()).unwrap(),
        b"preserve readonly lock"
    );
    assert_eq!(fixture.payload_snapshot(), before);
}

struct Junction(PathBuf);
impl Drop for Junction {
    fn drop(&mut self) {
        // Remove only this owned junction entry, never recurse through it.
        fs::remove_dir(&self.0).unwrap();
    }
}

fn child_command(fixture: &Fixture, mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "ownership_child", "--ignored", "--nocapture"])
        .env(
            "KOUPHONIC_OWNERSHIP_TEST_EXE",
            fixture.root.join("Kouphonic.exe"),
        )
        .env("KOUPHONIC_OWNERSHIP_TEST_MODE", mode)
        .env(
            "KOUPHONIC_OWNERSHIP_TEST_READY",
            fixture.root.join("child-ready"),
        )
        .current_dir(fixture.root.parent().unwrap())
        .creation_flags(0x08000000);
    command
}

struct OwnedChild(Child);
impl OwnedChild {
    fn start_ready(fixture: &Fixture, mode: &str) -> Self {
        let child = child_command(fixture, mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut owned = Self(child);
        let start = Instant::now();
        while !fixture.root.join("child-ready").exists() {
            assert!(
                owned.0.try_wait().unwrap().is_none(),
                "Ownership child exited before readiness"
            );
            assert!(
                start.elapsed() < READY_TIMEOUT,
                "Ownership child readiness timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        owned
    }

    fn kill_and_join(&mut self) {
        self.0.kill().unwrap();
        assert!(!self.0.wait().unwrap().success());
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn a_rejected_process_leaves_settings_database_and_companions_unchanged() {
    let fixture = Fixture::new();
    fixture.seed_payloads();
    fs::write(fixture.lock_path(), b"preserve preexisting lock bytes").unwrap();
    let before = fixture.payload_snapshot();
    let owner = InstallationGuard::acquire(&fixture.paths).unwrap();
    let output = child_command(&fixture, "compete").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    assert_eq!(fixture.payload_snapshot(), before);
    drop(owner);
    assert_eq!(
        fs::read(fixture.lock_path()).unwrap(),
        b"preserve preexisting lock bytes"
    );
}

#[test]
fn killed_owner_releases_os_ownership_without_stale_file_cleanup() {
    let fixture = Fixture::new();
    fixture.seed_payloads();
    fs::write(
        fixture.lock_path(),
        b"stale persistent file survives process kill",
    )
    .unwrap();
    let before = fixture.payload_snapshot();
    let mut child = OwnedChild::start_ready(&fixture, "hold");
    assert_competing(&fixture.paths);
    assert_eq!(fixture.payload_snapshot(), before);
    child.kill_and_join();
    let replacement = InstallationGuard::acquire(&fixture.paths).unwrap();
    assert_competing(&fixture.paths);
    assert_eq!(fixture.payload_snapshot(), before);
    drop(replacement);
    assert_eq!(
        fs::read(fixture.lock_path()).unwrap(),
        b"stale persistent file survives process kill"
    );
}

#[test]
fn spawned_children_do_not_inherit_the_installation_handle() {
    let fixture = Fixture::new();
    let owner = InstallationGuard::acquire(&fixture.paths).unwrap();
    let mut child = OwnedChild::start_ready(&fixture, "idle");
    drop(owner);
    // The child remains alive while this succeeds. An inherited ownership handle
    // would incorrectly retain the parent's lock until that child exited.
    let reacquired = InstallationGuard::acquire(&fixture.paths).unwrap();
    assert!(child.0.try_wait().unwrap().is_none());
    child.kill_and_join();
    drop(reacquired);
}

#[test]
fn simultaneous_process_startup_has_exactly_one_owner_and_preserves_payloads() {
    let fixture = Fixture::new();
    fixture.seed_payloads();
    let before = fixture.payload_snapshot();
    let mut child = OwnedChild::start_ready(&fixture, "race");
    child.0.stdin.as_mut().unwrap().write_all(&[1]).unwrap();
    let parent_result = InstallationGuard::acquire(&fixture.paths);
    let result_path = fixture.root.join("race-result");
    let start = Instant::now();
    while !result_path.exists() {
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(
            start.elapsed() < READY_TIMEOUT,
            "Ownership race result timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let child_result = fs::read(result_path).unwrap();
    let child_owns = match child_result.as_slice() {
        b"owned" => true,
        b"blocked" => false,
        other => panic!("Unexpected ownership race result: {other:?}"),
    };
    assert_ne!(parent_result.is_ok(), child_owns);
    if let Err(error) = &parent_result {
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }
    assert_eq!(fixture.payload_snapshot(), before);
    drop(parent_result);
    child.kill_and_join();
    drop(InstallationGuard::acquire(&fixture.paths).unwrap());
    assert_eq!(fixture.payload_snapshot(), before);
}

#[test]
#[ignore = "Invoked only by the ownership process tests"]
fn ownership_child() {
    let executable = PathBuf::from(std::env::var_os("KOUPHONIC_OWNERSHIP_TEST_EXE").unwrap());
    let paths = AppPaths::from_executable(&executable).unwrap();
    let mode = std::env::var("KOUPHONIC_OWNERSHIP_TEST_MODE").unwrap();
    assert_ne!(paths.root(), std::env::current_dir().unwrap());
    if mode == "compete" {
        assert_competing(&paths);
        return;
    }
    if mode == "race" {
        let ready = PathBuf::from(std::env::var_os("KOUPHONIC_OWNERSHIP_TEST_READY").unwrap());
        assert_eq!(ready.parent().unwrap(), executable.parent().unwrap());
        fs::write(&ready, b"deterministic race readiness").unwrap();
        let mut start = [0];
        io::stdin().read_exact(&mut start).unwrap();
        let owner = InstallationGuard::acquire(&paths);
        let result = match &owner {
            Ok(_) => b"owned".as_slice(),
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
                b"blocked".as_slice()
            }
        };
        let staging = executable.parent().unwrap().join("race-result-staging");
        fs::write(&staging, result).unwrap();
        fs::rename(staging, executable.parent().unwrap().join("race-result")).unwrap();
        // Keep the winner alive until the parent records both outcomes.
        let _ = io::stdin().read(&mut start).unwrap();
        drop(owner);
        return;
    }
    let _owner = if mode == "hold" {
        Some(InstallationGuard::acquire(&paths).unwrap())
    } else {
        assert_eq!(mode, "idle");
        None
    };
    let ready = PathBuf::from(std::env::var_os("KOUPHONIC_OWNERSHIP_TEST_READY").unwrap());
    assert_eq!(ready.parent().unwrap(), executable.parent().unwrap());
    fs::write(&ready, b"deterministic child readiness").unwrap();
    let mut byte = [0];
    // Parent holds the pipe open and kills only this owned child after readiness.
    let _ = io::stdin().read(&mut byte).unwrap();
}

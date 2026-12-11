use crate::storage::AppPaths;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
#[path = "../dev/tests/support/extensible_wav.rs"]
pub(crate) mod extensible_wav;

#[cfg(all(windows, not(feature = "application-queue-tests")))]
#[track_caller]
pub(crate) fn latest_snapshot(
    app: &crate::application::Application,
) -> crate::application::ApplicationSnapshot {
    let start = std::time::Instant::now();
    loop {
        if let Some(snapshot) = app.snapshot() {
            return snapshot;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "Application snapshot remained unavailable"
        );
        std::thread::yield_now();
    }
}

/// Explicit opt-in routing for exact recovered historical verification inputs.
/// The recovery root preserves original `target/` and `artifacts/` keys. Never
/// regenerate media/oracles or silently fall back if an opted-in input is absent.
pub(crate) fn fixture_path(path: impl AsRef<std::path::Path>) -> PathBuf {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = path.as_ref();
    let relative = path.strip_prefix(&project).unwrap_or(path);
    let original = relative.strip_prefix("dev").unwrap_or(relative);
    let resolved = if let Some(root) = std::env::var_os("KOUPHONIC_TEST_FIXTURE_ROOT") {
        assert!(original.starts_with("target") || original.starts_with("artifacts"));
        PathBuf::from(root).join(original)
    } else {
        project.join("dev").join(original)
    };
    // Compatibility junctions are fixture locators. Playback and import use
    // the actual read-only input path so their reparse refusal stays active.
    fs::canonicalize(&resolved).unwrap_or(resolved)
}

pub(crate) struct Sandbox {
    pub paths: AppPaths,
    root: PathBuf,
}
impl Sandbox {
    pub fn new(label: &str) -> Self {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("local-private/verification")
            .join("tests");
        fs::create_dir_all(&base).unwrap();
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = base.join(format!(
            "{label}-{}-{epoch}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let executable = root.join("Kouphonic-test.exe");
        fs::write(&executable, b"isolated test path fixture").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        paths.ensure_directories().unwrap();
        Self {
            paths,
            root: fs::canonicalize(root).unwrap(),
        }
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // Preserve the failed fixture and the original assertion. Windows
            // may still hold file handles while the other owners unwind.
            return;
        }
        let base = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("local-private/verification")
                .join("tests"),
        )
        .unwrap();
        assert!(self.root.starts_with(&base) && self.root != base);
        fs::remove_dir_all(&self.root).unwrap();
    }
}

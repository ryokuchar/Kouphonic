use super::*;
use std::sync::atomic::AtomicU64;
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    paths: AppPaths,
}
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("dev/tmp")
            .join(format!(
                "thumbnail-cache-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("Kouphonic.exe");
        fs::write(&exe, b"synthetic exe").unwrap();
        let paths = AppPaths::from_executable(&exe).unwrap();
        paths.ensure_directories().unwrap();
        fs::write(paths.database_path(), b"synthetic database identity").unwrap();
        Self { root, paths }
    }
    fn open(&self) -> Cache {
        let cache = Cache::open(self.paths.clone(), Preferences::default(), 0);
        assert!(cache.healthy, "{:?}", cache.status);
        cache
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/tmp");
        if let (Ok(root), Ok(base)) = (fs::canonicalize(&self.root), fs::canonicalize(base)) {
            assert!(root.starts_with(&base) && root != base);
            let _ = fs::remove_dir_all(root);
        }
    }
}
fn observation() -> SourceObservation {
    SourceObservation {
        object_key: vec![1, 2, 3],
        size: 100,
        mtime_ns: 456,
    }
}
fn pixels() -> Pixels {
    Pixels {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 255, 0, 0, 255, 127],
    }
}
fn cancel() -> AtomicBool {
    AtomicBool::new(false)
}
#[test]
fn background_pressure_stops_without_inventory_or_eviction() {
    let fixture = Fixture::new(); let mut cache = fixture.open();
    cache.write(&observation(), 256, 1, &pixels(), &cancel());
    let path = cache.path(&cache.name(&observation(), 256, 1)).unwrap();
    let original = fs::read(&path).unwrap();
    cache.status.entries = MAX_ENTRIES;
    let mut other = observation(); other.object_key.push(99);
    assert!(!cache.write_background(&other, 256, 1, &pixels(), &cancel()));
    assert_eq!(cache.status.writes, 1); assert_eq!(fs::read(path).unwrap(), original);
    assert!(!cache.path("entry.stage").unwrap().exists());
}

#[test]
fn clean_restart_reuses_exact_pixels_and_revision_is_not_authority() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    assert_eq!(c.status.writes, 1);
    c.seal(0).unwrap();
    let mut c = f.open();
    let p = c.read(&observation(), 256, 7, &cancel()).unwrap();
    assert_eq!(p.rgba, pixels().rgba);
    assert!(c.read(&observation(), 256, 8, &cancel()).is_none());
    assert!(c.read(&observation(), 128, 7, &cancel()).is_none());
    let mut changed = observation();
    changed.mtime_ns += 1;
    assert!(c.read(&changed, 256, 7, &cancel()).is_none());
    assert_eq!(c.status.hits, 1);
    assert!(c.status.bytes.unwrap() < DISK_BYTES);
}
#[test]
fn unclean_restart_discards_entries_before_successor_reuse() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    drop(c);
    let mut c = f.open();
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
    assert_eq!(c.status.entries, 0);
}
#[test]
fn unchanged_observation_refresh_persists_boundary_before_successor_write() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    c.generation(1, &cancel());
    assert_eq!(c.status.entries, 0);
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    c.seal(1).unwrap();
    let mut c = f.open();
    assert!(c.read(&observation(), 256, 7, &cancel()).is_some());
}
#[test]
fn cancelled_generation_transition_preserves_cache_until_live_retry() {
    let sandbox = crate::test_support::Sandbox::new("thumbnail-cancel-generation");
    fs::write(sandbox.paths.database_path(), b"synthetic database identity").unwrap();
    let mut cache = Cache::open(sandbox.paths.clone(), Preferences::default(), 0);
    cache.write(&observation(), 256, 7, &pixels(), &cancel());
    let path = cache.path(&cache.name(&observation(), 256, 7)).unwrap();
    let original = fs::read(&path).unwrap();

    cache.generation(1, &AtomicBool::new(true));
    assert!(cache.available());
    assert_eq!(cache.generation, 0);
    assert_eq!(fs::read(&path).unwrap(), original);

    cache.generation(1, &cancel());
    assert!(cache.available());
    assert_eq!(cache.generation, 1);
    assert_eq!(cache.status().entries, 0);
    assert!(cache.write_background(&observation(), 256, 7, &pixels(), &cancel()));
    cache.seal(1).unwrap();
}
#[test]
fn late_original_generation_prevents_stale_clean_seal() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    c.seal(1).unwrap();
    let mut c = f.open();
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
}
#[test]
#[cfg(windows)]
fn seal_changed_generation_denied_marker_propagates_error_and_preserves_original_bytes() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let state = c.path("state.v1").unwrap();
    let entry = c.path(&c.name(&observation(), 256, 7)).unwrap();
    let original_state = fs::read(&state).unwrap();
    let original_entry = fs::read(&entry).unwrap();
    let held = crate::platform::recovery_input(&state).unwrap();
    let error = c
        .seal(1)
        .expect_err("late invalidation cannot disappear into a retired status record");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(fs::read(&state).unwrap(), original_state);
    assert_eq!(fs::read(&entry).unwrap(), original_entry);
    assert_eq!(
        original_state[16], 0,
        "a failed seal must not publish clean state"
    );
    drop(held);
    let c = f.open();
    assert_eq!(
        c.status.entries, 0,
        "dirty restart rejects the old namespace"
    );
}
#[test]
#[cfg(windows)]
fn seal_changed_generation_denied_entry_propagates_error_and_keeps_successor_dirty() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let state = c.path("state.v1").unwrap();
    let entry = c.path(&c.name(&observation(), 256, 7)).unwrap();
    let original_state = fs::read(&state).unwrap();
    let original_entry = fs::read(&entry).unwrap();
    let held = crate::platform::recovery_input(&entry).unwrap();
    // Windows/Rust versions classify sharing-based deletion denial differently.
    // Observe the held file's actual error instead of assuming that taxonomy.
    let native_denial = fs::remove_file(&entry).expect_err("held fixture must deny deletion");
    let native_kind = native_denial.kind();
    let native_cause = native_denial.to_string();
    let error = c
        .seal(1)
        .expect_err("late deletion denial must reach the existing shutdown error path");
    assert_eq!(error.kind(), native_kind);
    assert!(error.to_string().contains("Thumbnail deletion incomplete"));
    assert!(error.to_string().contains(&native_cause));
    let successor = fs::read(&state).unwrap();
    assert_eq!(successor[16], 0);
    assert!(u64_at(&successor, 8) > u64_at(&original_state, 8));
    assert_eq!(fs::read(&entry).unwrap(), original_entry);
    drop(held);
    let c = f.open();
    assert_eq!(
        c.status.entries, 0,
        "the partial successor was never sealed clean"
    );
}
#[test]
fn clear_rotates_epoch_and_acknowledges_actual_empty_storage() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let epoch = c.epoch;
    c.clear(12, &cancel());
    assert_eq!(c.status.clear_completed, 12);
    assert_eq!(c.status.entries, 0);
    assert!(c.epoch > epoch);
    assert_eq!(c.status.bytes, Some(STATE as u64));
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
}
#[test]
fn disabled_cache_retains_bytes_and_resolution_change_retires_namespace() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let before = c.status.bytes;
    c.set_preferences(
        Preferences {
            enabled: false,
            maximum_edge: 256,
        },
        &cancel(),
    );
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
    c.write(&observation(), 256, 8, &pixels(), &cancel());
    assert_eq!(c.status.bytes, before);
    c.set_preferences(
        Preferences {
            enabled: true,
            maximum_edge: 64,
        },
        &cancel(),
    );
    assert_eq!(c.status.entries, 0);
}
#[test]
fn corrupted_cache_falls_back_without_overwriting_evidence() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let path = c.path(&c.name(&observation(), 256, 7)).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    bytes[HEADER] ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert!(c.read(&observation(), 256, 7, &cancel()).is_none());
    assert!(!c.healthy);
    assert_eq!(fs::read(path).unwrap(), bytes);
}
#[test]
fn foreign_and_incompatible_storage_is_preserved() {
    let f = Fixture::new();
    let directory = f.paths.cache_dir().join("thumbnails");
    fs::create_dir(&directory).unwrap();
    let foreign = directory.join("personal.txt");
    fs::write(&foreign, b"preserve").unwrap();
    let mut c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    c.clear(1, &cancel());
    assert_eq!(fs::read(&foreign).unwrap(), b"preserve");
    assert!(!directory.join("state.v1").exists());
    fs::remove_file(foreign).unwrap();
    fs::write(directory.join("state.v1"), b"future state").unwrap();
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    assert_eq!(
        fs::read(directory.join("state.v1")).unwrap(),
        b"future state"
    );
}
#[test]
fn interrupted_write_has_no_published_entry_and_preferences_are_strict() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &AtomicBool::new(true));
    assert_eq!(c.status.entries, 0);
    assert!(c.healthy);
    for edge in [0, 31, 257, u16::MAX] {
        assert!(
            Preferences {
                enabled: true,
                maximum_edge: edge
            }
            .validate()
            .is_err()
        );
    }
    for edge in [32, 64, 256] {
        assert!(
            Preferences {
                enabled: true,
                maximum_edge: edge
            }
            .validate()
            .is_ok()
        );
    }
    assert!(serde_json::from_str::<Preferences>(r#"{"enabled":true}"#).is_err());
    assert!(
        serde_json::from_str::<Preferences>(r#"{"enabled":true,"maximum_edge":256,"foreign":1}"#)
            .is_err()
    );
}

#[test]
fn future_policy_and_oversized_staging_are_preserved_before_dirty_replacement() {
    let f = Fixture::new();
    let c = f.open();
    c.seal(0).unwrap();
    let state = f.paths.cache_dir().join("thumbnails/state.v1");
    let mut future = fs::read(&state).unwrap();
    future[18] = ARTWORK_FORMAT_POLICY + 1;
    let digest = hash(&future[..152]);
    future[152..].copy_from_slice(&digest.to_le_bytes());
    fs::write(&state, &future).unwrap();
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    assert_eq!(fs::read(&state).unwrap(), future);
    fs::remove_file(&state).unwrap();
    let c = f.open();
    let before = fs::read(&state).unwrap();
    let stage = c.path("entry.stage").unwrap();
    let file = File::create(&stage).unwrap();
    file.set_len((HEADER + MAX_PIXELS_BYTES + 1) as u64)
        .unwrap();
    drop(file);
    drop(c);
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    assert_eq!(fs::read(&state).unwrap(), before);
    assert_eq!(
        fs::metadata(stage).unwrap().len(),
        (HEADER + MAX_PIXELS_BYTES + 1) as u64
    );
}

#[test]
fn foreign_matching_filename_added_after_admission_survives_clear() {
    let f = Fixture::new();
    let mut c = f.open();
    let path = c.path("e0000000000000001-1111111111111111.rgba").unwrap();
    fs::write(&path, b"foreign bytes").unwrap();
    c.clear(5, &cancel());
    assert!(!c.healthy);
    assert_eq!(c.status.clear_completed, 5);
    assert!(c.status.clear_result.as_ref().unwrap().as_ref().unwrap_err().contains("incomplete"));
    assert_eq!(fs::read(path).unwrap(), b"foreign bytes");
    assert!(c.status.message.as_ref().unwrap().contains("incomplete"));
    let f = Fixture::new();
    let mut c = f.open();
    let path = c.path("e0000000000000001-1111111111111111.rgba").unwrap();
    let mut bytes = c
        .header(&observation(), 256, 7, 2, 1, &pixels().rgba)
        .to_vec();
    bytes[100] = 1;
    let digest = hash(&bytes[..184]);
    bytes[184..192].copy_from_slice(&digest.to_le_bytes());
    bytes.extend(pixels().rgba);
    fs::write(&path, &bytes).unwrap();
    c.clear(6, &cancel());
    assert!(!c.healthy);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn foreign_and_incompatible_staging_is_preserved_without_state_replacement() {
    for name in ["state.stage", "entry.stage"] {
        let f = Fixture::new();
        let c = f.open();
        let state = c.path("state.v1").unwrap();
        let before = fs::read(&state).unwrap();
        let stage = c.path(name).unwrap();
        fs::write(&stage, b"foreign stage bytes").unwrap();
        drop(c);
        let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
        assert!(!c.healthy);
        assert_eq!(fs::read(stage).unwrap(), b"foreign stage bytes");
        assert_eq!(fs::read(state).unwrap(), before);
    }
    let f = Fixture::new();
    let c = f.open();
    let state = c.path("state.v1").unwrap();
    let before = fs::read(&state).unwrap();
    let stage = c.path("state.stage").unwrap();
    let mut incompatible = before.clone();
    incompatible[22] = 1;
    let digest = hash(&incompatible[..152]);
    incompatible[152..].copy_from_slice(&digest.to_le_bytes());
    fs::write(&stage, &incompatible).unwrap();
    drop(c);
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    assert_eq!(fs::read(&stage).unwrap(), incompatible);
    assert_eq!(fs::read(state).unwrap(), before);
}

#[test]
fn failed_independent_checkpoint_preserves_old_state_and_reports_unresolved_restart_invalidation() {
    let f = Fixture::new();
    let c = f.open();
    c.seal(0).unwrap();
    let state = f.paths.cache_dir().join("thumbnails/state.v1");
    let before = fs::read(&state).unwrap();
    fs::write(f.paths.cache_dir().join("thumbnails/foreign"), b"preserved").unwrap();
    let mut c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(c.needs_checkpoint());
    c.checkpoint_result(Err("synthetic SQL denial".into()));
    assert!(!c.needs_checkpoint());
    assert!(!c.available());
    assert!(
        c.status
            .message
            .as_ref()
            .unwrap()
            .contains("Restart invalidation is unresolved")
    );
    assert_eq!(fs::read(state).unwrap(), before);
}

#[test]
#[cfg(windows)]
fn unreadable_prior_state_and_path_refusal_require_independent_checkpoint() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let c = f.open();
    c.seal(0).unwrap();
    let state = f.paths.cache_dir().join("thumbnails/state.v1");
    let before = fs::read(&state).unwrap();
    let denied = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&state)
        .unwrap();
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.available());
    assert!(c.needs_checkpoint());
    drop(c);
    drop(denied);
    assert_eq!(fs::read(state).unwrap(), before);
    let c = Cache::unavailable(Preferences::default(), 0, "bounded path refusal");
    assert!(c.needs_checkpoint());
    assert!(c.paths.is_none());
    assert!(c.directory.as_os_str().is_empty());
}

#[test]
fn aggregate_disk_limit_is_checked_before_mutation_and_eviction_is_bounded() {
    let f = Fixture::new();
    let mut c = f.open();
    let pixels = Pixels {
        width: 256,
        height: 256,
        rgba: vec![0; MAX_PIXELS_BYTES],
    };
    let header = c.header(&observation(), 256, 7, 256, 256, &pixels.rgba);
    let count =
        ((DISK_BYTES - OVERHEAD - STATE as u64) / (HEADER + MAX_PIXELS_BYTES) as u64) as usize;
    for i in 0..count {
        let path = c
            .path(&format!("e{:016x}-{:016x}.rgba", c.epoch, i))
            .unwrap();
        let mut file = File::create(path).unwrap();
        file.write_all(&header).unwrap();
        file.set_len((HEADER + MAX_PIXELS_BYTES) as u64).unwrap();
    }
    c.refresh_size(&cancel());
    assert!(c.healthy);
    assert_eq!(c.status.entries, count);
    c.write(&observation(), 256, 99, &pixels, &cancel());
    assert!(c.healthy);
    assert_eq!(c.status.writes, 1);
    assert_eq!(c.status.entries, count);
    assert!(c.status.bytes.unwrap() + OVERHEAD <= DISK_BYTES);
    // Add enough recognized entries to exceed the aggregate admitted extent.
    for i in count..count + 2 {
        let path = c
            .path(&format!("e{:016x}-{:016x}.rgba", c.epoch, i + 10_000))
            .unwrap();
        let mut file = File::create(path).unwrap();
        file.write_all(&header).unwrap();
        file.set_len((HEADER + MAX_PIXELS_BYTES) as u64).unwrap();
    }
    let state = c.path("state.v1").unwrap();
    let before = fs::read(&state).unwrap();
    drop(c);
    let c = Cache::open(f.paths.clone(), Preferences::default(), 0);
    assert!(!c.healthy);
    assert_eq!(fs::read(state).unwrap(), before);
}
#[test]
fn partial_deletion_reports_failure_and_never_seals_successor_namespace() {
    let f = Fixture::new();
    let mut c = f.open();
    c.write(&observation(), 256, 7, &pixels(), &cancel());
    let path = c.path(&c.name(&observation(), 256, 7)).unwrap();
    let held = crate::platform::recovery_input(&path).unwrap();
    c.clear(3, &cancel());
    assert_eq!(c.status.clear_completed, 3);
    assert!(!c.healthy);
    assert!(c.status.message.as_ref().unwrap().contains("incomplete"));
    assert!(path.exists());
    drop(held);
    c.clear(4, &cancel());
    assert!(c.healthy);
    assert_eq!(c.status.entries, 0);
    assert_eq!(c.status.clear_completed, 4);
    c.seal(0).unwrap();
    let c = f.open();
    assert_eq!(c.status.entries, 0);
}

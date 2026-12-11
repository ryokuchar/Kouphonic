//! Real embedded-art core, disk master and source-publication ownership seam.
use super::*;
#[test]
fn disk_only_fill_keeps_foreground_lru_and_owns_scratch_until_validation() {
    let sandbox = crate::test_support::Sandbox::new("thumbnail-background-core");
    let guard = Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    std::fs::write(sandbox.paths.database_path(), b"synthetic DB identity").unwrap();
    let path = sandbox.paths.root().join("first.flac");
    let other = sandbox.paths.root().join("second.flac");
    let bytes = flac(&[(3, png(128, 64, [20, 40, 60, 255]))]);
    std::fs::write(&path, &bytes).unwrap(); std::fs::write(&other, &bytes).unwrap();
    let mut core = Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(), 0, guard);
    let cancel = AtomicBool::new(false);
    let foreground = core.load(request(&path, 64), &cancel).unwrap();
    let retained = core.usage().retained;
    let source = crate::import_source::identify(&other).unwrap();
    let DiskFill::Prepared(pending) = core.prepare_disk_fill(&source, 1, &cancel).unwrap() else { panic!("prepared"); };
    assert_eq!(core.usage().retained, retained); assert_eq!(core.usage().jobs, JOB_BYTES);
    assert!(std::fs::OpenOptions::new().write(true).open(&other).is_err());
    assert!(core.commit_disk_fill(pending, &source, &cancel).unwrap());
    assert_eq!(core.usage().jobs, 0); assert_eq!(core.usage().retained, retained);
    let extractions = core.extractions();
    drop(core.load(request(&path, 64), &cancel).unwrap());
    assert_eq!(core.extractions(), extractions); assert_eq!(core.cache_hits(), 1);
    assert!(matches!(core.prepare_disk_fill(&source, 1, &cancel).unwrap(), DiskFill::Existing));
    drop(foreground);
}
#[test]
fn disk_only_fill_cancellation_generation_and_disabled_cache_preserve_write_fences() {
    let sandbox = crate::test_support::Sandbox::new("thumbnail-background-fences");
    let guard = Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    std::fs::write(sandbox.paths.database_path(), b"synthetic DB identity").unwrap();
    let path = sandbox.paths.root().join("art.flac");
    std::fs::write(&path, flac(&[(3, png(64, 32, [9, 19, 29, 255]))])).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let mut core = Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(), 0, guard);
    let cancel = AtomicBool::new(false);
    let DiskFill::Prepared(pending) = core.prepare_disk_fill(&source, 1, &cancel).unwrap() else { panic!("prepared"); };
    cancel.store(true, Ordering::Release);
    assert!(matches!(core.commit_disk_fill(pending, &source, &cancel), Err(LoadError::Canceled)));
    assert_eq!(core.disk_status().writes, 0); assert_eq!(core.usage().jobs, 0);
    cancel.store(false, Ordering::Release);
    let DiskFill::Prepared(pending) = core.prepare_disk_fill(&source, 1, &cancel).unwrap() else { panic!("prepared"); };
    core.clear_disk_cache(4);
    assert!(matches!(core.commit_disk_fill(pending, &source, &cancel), Err(LoadError::Stale)));
    let DiskFill::Prepared(pending) = core.prepare_disk_fill(&source, 1, &cancel).unwrap() else { panic!("prepared"); };
    core.disk_preferences(disk_cache::Preferences { enabled: true, maximum_edge: 32 });
    core.disk_preferences(disk_cache::Preferences::default());
    assert!(matches!(core.commit_disk_fill(pending, &source, &cancel), Err(LoadError::Stale)));
    let DiskFill::Prepared(pending) = core.prepare_disk_fill(&source, 1, &cancel).unwrap() else { panic!("prepared"); };
    core.set_generation(1);
    assert!(matches!(core.commit_disk_fill(pending, &source, &cancel), Err(LoadError::Stale)));
    core.disk_preferences(disk_cache::Preferences { enabled: false, maximum_edge: 256 });
    let before = core.extractions();
    assert!(matches!(core.prepare_disk_fill(&source, 1, &cancel).unwrap(), DiskFill::Unavailable));
    assert_eq!(core.extractions(), before); assert_eq!(core.disk_status().writes, 0);
}

#[test]
fn warm_master_skips_extraction_and_matches_cold_table_pixels() {
    let sandbox = crate::test_support::Sandbox::new("thumbnail-pipeline-warm");
    let guard = Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    std::fs::write(sandbox.paths.database_path(), b"synthetic DB identity only").unwrap();
    let source = sandbox.paths.root().join("synthetic.flac");
    std::fs::write(&source, flac(&[(3, png(512, 256, [90, 60, 30, 127]))])).unwrap();
    let mut core = Core::presentations();
    core.attach_disk_cache(
        sandbox.paths.clone(),
        disk_cache::Preferences::default(),
        0,
        guard.clone(),
    );
    let started = std::time::Instant::now();
    let cold = core
        .load(request(&source, 64), &AtomicBool::new(false))
        .unwrap();
    let cold_elapsed = started.elapsed();
    let expected = image(&cold).rgba().to_vec();
    assert_eq!(image(&cold).width(), 64);
    assert_eq!(core.extractions(), 1);
    assert_eq!(core.disk_status().writes, 1);
    assert_eq!(core.usage().jobs, 0);
    assert!(core.usage().retained <= RETAINED_BYTES);
    let cache = core.take_disk_cache().unwrap();
    drop(cold);
    core.clear();
    assert_eq!(
        core.usage().retained,
        disk_cache::METADATA_BYTES + OWNER_CHARGE
    );
    drop(core);
    cache.seal(0).unwrap();
    let mut core = Core::presentations();
    core.attach_disk_cache(
        sandbox.paths.clone(),
        disk_cache::Preferences::default(),
        0,
        guard.clone(),
    );
    let started = std::time::Instant::now();
    let warm = core
        .load(request(&source, 64), &AtomicBool::new(false))
        .unwrap();
    let warm_elapsed = started.elapsed();
    assert_eq!(image(&warm).rgba(), expected);
    assert_eq!(core.extractions(), 0);
    assert_eq!(core.disk_status().hits, 1);
    // A cache hit remains a source observation, with a separate publication pin.
    let pin = warm
        .pin_current(
            stamp(),
            &crate::import_source::identify(&source).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .is_err()
    );
    drop(pin);
    drop(warm);
    core.clear();
    println!(
        "synthetic 512x256 FLAC core load cold={cold_elapsed:?}, warm={warm_elapsed:?}; one extraction versus zero; no UI/process-resource claim"
    );
}

#[test]
fn explicit_same_observation_refresh_and_disabled_disk_keep_normal_extraction() {
    let sandbox = crate::test_support::Sandbox::new("thumbnail-pipeline-refresh");
    let guard = Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    std::fs::write(sandbox.paths.database_path(), b"synthetic DB identity only").unwrap();
    let path = sandbox.paths.root().join("synthetic.flac");
    std::fs::write(&path, flac(&[(3, png(64, 32, [9, 18, 27, 128]))])).unwrap();
    let mut core = Core::presentations();
    core.attach_disk_cache(
        sandbox.paths.clone(),
        disk_cache::Preferences::default(),
        0,
        guard,
    );
    drop(
        core.load(request(&path, 32), &AtomicBool::new(false))
            .unwrap(),
    );
    core.set_generation(1);
    drop(
        core.load(request(&path, 32), &AtomicBool::new(false))
            .unwrap(),
    );
    assert_eq!(core.extractions(), 2);
    assert_eq!(core.disk_status().hits, 0);
    assert_eq!(core.disk_status().writes, 2);
    core.disk_preferences(disk_cache::Preferences {
        enabled: false,
        maximum_edge: 256,
    });
    drop(
        core.load(request(&path, 32), &AtomicBool::new(false))
            .unwrap(),
    );
    assert_eq!(core.extractions(), 3);
    assert_eq!(core.disk_status().writes, 2);
}

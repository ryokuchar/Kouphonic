use super::*;
#[test]
fn presentation_admission_evicts_only_eligible_core_lru_and_keeps_live_pins() {
    let sb = crate::test_support::Sandbox::new("art-presentation-reserve");
    let mut core = Core::new();
    let cancel = AtomicBool::new(false);
    let mut held = None;
    for i in 0..31 {
        let path = sb.paths.root().join(format!("generated-{i}.flac"));
        std::fs::write(&path, flac(&[(3, png(256, 256, [i as u8, 2, 3, 255]))])).unwrap();
        let result = core.load(request(&path, 256), &cancel).unwrap();
        if i == 0 {
            held = Some(result);
        }
    }
    let held = held.unwrap();
    let pin = held
        .pin_current(
            held.stamp,
            &crate::import_source::identify(&sb.paths.root().join("generated-0.flac")).unwrap(),
            &cancel,
        )
        .unwrap();
    let count = core.cache.len();
    let before = core.usage().retained;
    let lease = core
        .reserve_presentation(image(&held), 1024 * 1024)
        .unwrap();
    assert!(core.cache.len() < count);
    assert!(
        core.cache
            .iter()
            .any(|e| e.observation.source == *held.observation())
    );
    assert_eq!(image(&held).rgba()[0], 0);
    assert!(core.usage().retained <= RETAINED_BYTES);
    println!(
        "core entries {count}->{}; retained before={before}, admitted={:?}",
        core.cache.len(),
        core.usage()
    );
    // Every remaining entry is live: no eviction can release another copy.
    let owners: Vec<_> = core
        .cache
        .iter()
        .map(|e| (e.observation.clone(), e.outcome.clone()))
        .collect();
    assert!(
        core.reserve_presentation(image(&held), RETAINED_BYTES)
            .is_none()
    );
    assert_eq!(core.cache.len(), owners.len());
    drop((owners, lease, pin, held));
    core.clear();
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn refresh_incarnation_invalidates_positive_and_negative_cache_hints() {
    let sb = crate::test_support::Sandbox::new("art-refresh-incarnation");
    let mut core = Core::new();
    let cancel = AtomicBool::new(false);
    for (name, art) in [("positive", true), ("negative", false)] {
        let path = sb.paths.root().join(format!("{name}.flac"));
        std::fs::write(
            &path,
            if art {
                flac(&[(3, png(4, 2, [1, 2, 3, 255]))])
            } else {
                flac(&[])
            },
        )
        .unwrap();
        let before = core.extractions();
        let first = core.load(request(&path, 32), &cancel).unwrap();
        let cached = core.load(request(&path, 32), &cancel).unwrap();
        assert_eq!(core.extractions(), before + 1);
        let mut refreshed = request(&path, 32);
        refreshed.stamp.content_revision += 1;
        let fresh = core.load(refreshed, &cancel).unwrap();
        assert_eq!(core.extractions(), before + 2);
        drop((first, cached, fresh));
    }
    core.clear();
    assert_eq!(core.usage().retained, 0);
}

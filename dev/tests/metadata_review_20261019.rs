// GPL-3.0-only. Independent controls; included only in a reviewed frozen snapshot.
use super::*;

#[test]
fn review_md01_encoding_and_truncated_extent_counterexamples() {
    let sandbox = Sandbox::new("review-text-extents");
    let path = sandbox.paths.root().join("counterexample.wav");
    let cancel = AtomicBool::new(false);
    let cases: &[(&str, &[u8], Option<&str>)] = &[
        ("big-endian-inherited", &[1,254,255,0,65,0,0,0,66], Some("B")),
        ("big-endian-repeated", &[1,254,255,0,65,0,0,254,255,0,66], Some("B")),
        ("big-endian-empty", &[1,254,255,0,65,0,0], Some("")),
        ("unaligned-false-separator", &[1,255,254,65,0,0,1], None),
        ("unpaired-high-surrogate", &[1,255,254,65,0,0,0,0,216], None),
        ("unpaired-low-surrogate", &[1,255,254,65,0,0,0,0,220], None),
        ("invalid-utf8-content", &[3,65,0,0xC0,0xAF], None),
        ("invalid-utf8-description", &[3,0xFF,0,66], None),
        ("invalid-encoding", &[4,65,0,66], None),
        ("bom-only-no-separator", &[1,255,254], None),
    ];
    for version in 2..=4 {
        for &(name, payload, expected) in cases {
            if version != 4 && payload[0] > 1 { continue; }
            let bytes = wav(&id3_version(version, if version == 2 { "TXX" } else { "TXXX" }, payload));
            std::fs::write(&path, &bytes).unwrap();
            let source = crate::import_source::identify(&path).unwrap();
            let result = text::read_source(&source, &custom_mapping(1), &cancel);
            if let Some(expected) = expected {
                let text::ReadOutcome::Complete { snapshot, .. } = &result else { panic!("{name} v{version}: {result:?}") };
                let actual: Vec<_> = snapshot.field(text::FieldId::Artist).values.iter().map(|v| v.text.as_str()).collect();
                let values: Vec<_> = if expected.is_empty() { vec![] } else { vec![expected] };
                assert_eq!(actual, values, "{name} v{version}");
            } else {
                assert!(!matches!(result, text::ReadOutcome::Complete { .. }), "{name} v{version}: {result:?}");
            }
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            println!("INDEPENDENT_TEXT v{version} {name}: {result:?}");
        }
    }
    let bytes = wav(&id3_custom(&[1,255,254,65,0,0,0,66,0]));
    for removed in 1..=16 {
        let truncated = &bytes[..bytes.len()-removed];
        std::fs::write(&path, truncated).unwrap();
        let result = text::read_source(&crate::import_source::identify(&path).unwrap(), &custom_mapping(1), &cancel);
        assert!(!matches!(result, text::ReadOutcome::Complete { .. }), "truncated {removed}: {result:?}");
        assert_eq!(std::fs::read(&path).unwrap(), truncated);
    }
    println!("INDEPENDENT_TRUNCATION 16 declared RIFF extents refused without replacement");
}

#[test]
fn review_md02_missing_cache_requires_real_worker_reprobe() {
    for busy in [false, true] {
        let sandbox = Sandbox::new("review-missing-cache");
        let path = sandbox.paths.root().join("original.wav");
        let alias = sandbox.paths.root().join("alias.wav");
        let bytes = wav(&id3_custom(&[1,255,254,65,0,0,0,66,0]));
        std::fs::write(&path, &bytes).unwrap();
        std::fs::hard_link(&path, &alias).unwrap();
        let probe = Arc::new(CountedProbe { calls: AtomicU64::new(0), busy: AtomicBool::new(false) });
        let worker = crate::worker::LibraryWorker::start(sandbox.paths.clone()).unwrap();
        worker.install_technical_probe(probe.clone()).unwrap();
        let first = retired(&worker, worker.try_import_with_mapping(&path, custom_mapping(1)).unwrap());
        assert_eq!((first.committed, first.errors), (1,0));
        close(worker);
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(db.c().execute("DELETE FROM track_technical", []).unwrap(), 1);
        db.close().unwrap();
        probe.busy.store(busy, Ordering::Release);
        let worker = crate::worker::LibraryWorker::start(sandbox.paths.clone()).unwrap();
        worker.install_technical_probe(probe.clone()).unwrap();
        let result = retired(&worker, worker.try_import_with_mapping(&alias, text::Mapping::new(2, vec![]).unwrap()).unwrap());
        assert_eq!(result.unchanged, 0);
        assert_eq!(probe.calls.load(Ordering::Relaxed), 2);
        if busy {
            assert_eq!((result.committed,result.errors), (0,1));
            assert_eq!(result.last_issue, crate::import::ImportIssue::TechnicalBusy);
            assert_eq!(artist(&worker), Some("B".into()));
            assert_eq!(details(&worker).applied_mapping_revision, Some(1));
            probe.busy.store(false, Ordering::Release);
            let retry = retired(&worker, worker.try_import_with_mapping(&alias, text::Mapping::new(3, vec![]).unwrap()).unwrap());
            assert_eq!((retry.committed,retry.errors), (1,0));
            assert_eq!(probe.calls.load(Ordering::Relaxed), 3);
        } else {
            assert_eq!((result.committed,result.errors), (1,0));
        }
        assert_eq!(artist(&worker), None);
        close(worker);
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(db.c().query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_,i64>(0)).unwrap(), 1);
        assert_eq!(db.c().query_row("SELECT count(*) FROM source_memberships", [], |r| r.get::<_,i64>(0)).unwrap(), 2);
        assert_eq!(db.c().query_row("SELECT count(*) FROM track_technical", [], |r| r.get::<_,i64>(0)).unwrap(), 1);
        db.close().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read(&alias).unwrap(), bytes);
        println!("INDEPENDENT_MISSING_CACHE busy={busy}: reprobe required, last-good preserved on Busy, later publication and two memberships verified");
    }
}

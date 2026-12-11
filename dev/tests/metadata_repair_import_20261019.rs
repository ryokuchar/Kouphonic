// GPL-3.0-only. Private scanner controls included only in the frozen test copy.
use super::*;
use crate::test_support::Sandbox;

#[test]
fn repair_md02_stale_identified_alias_cannot_use_cached_object() {
    let s = Sandbox::new("repair-stale-alias");
    let path = s.paths.root().join("original.wav");
    let alias = s.paths.root().join("alias.wav");
    tests::tagged_wav(&path, "Generated");
    std::fs::hard_link(&path, &alias).unwrap();
    let stale = import_source::identify(&alias).unwrap();
    std::fs::remove_file(&alias).unwrap();
    tests::tagged_wav(&alias, "Generated");
    assert_ne!(
        import_source::identify(&alias).unwrap().path_key,
        stale.path_key
    );
    let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let (worker, _) = w.import_test_owners();
    let control = Arc::new(ImportControl::new());
    let (sender, receiver) = mpsc::sync_channel(1);
    let client = Client::new(sender, worker, control);
    let mut progress = ImportProgress::default();
    process(
        stale,
        None,
        &metadata::text::Mapping::defaults(1).unwrap(),
        &mut ImportBatch::new().unwrap(),
        &mut SeenBatch::new(),
        &client,
        &mut progress,
    )
    .unwrap();
    assert_eq!(progress.last_issue, ImportIssue::SourceChanged);
    assert_eq!((progress.unchanged, progress.committed), (0, 0));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    drop(client);
    w.shutdown().unwrap();
    println!("STALE_ALIAS replaced after identify: refused before SQL Check/probe/membership");
}

#[test]
fn repair_md02_unchanged_pin_survives_seen_reply_and_cancel_stops_publication() {
    for cancel in [false, true] {
        let s = Sandbox::new("repair-pin-seen");
        let path = s.paths.root().join("original.wav");
        let alias = s.paths.root().join("alias.wav");
        tests::tagged_wav(&path, "Generated");
        std::fs::hard_link(&path, &alias).unwrap();
        let source = import_source::identify(&alias).unwrap();
        let w = crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
        let (worker, _) = w.import_test_owners();
        let control = Arc::new(ImportControl::new());
        let (sender, receiver) = mpsc::sync_channel::<ImportCommand>(1);
        let client = Client::new(sender, worker, control.clone());
        let checked_path = alias.clone();
        let service = std::thread::spawn(move || {
            // Deterministic fake SQL replies isolate the pin/cancel protocol;
            // actual SQL/membership semantics have separate database controls.
            let command = receiver.recv().unwrap();
            let Action::Check { key, path, .. } = command.action else {
                panic!("Check required")
            };
            assert!(
                std::fs::File::options()
                    .write(true)
                    .open(&checked_path)
                    .is_err()
            );
            if cancel {
                control.cancel();
            }
            command
                .reply
                .send(Ok(Reply::Unchanged {
                    unchanged: true,
                    key,
                    path,
                }))
                .unwrap();
            if !cancel {
                let command = receiver.recv().unwrap();
                assert!(matches!(command.action, Action::SeenPaths { .. }));
                assert!(
                    std::fs::File::options()
                        .write(true)
                        .open(&checked_path)
                        .is_err()
                );
                command.reply.send(Ok(Reply::Done(1))).unwrap();
            }
            // The caller drops its channel only after consuming the reply.
            assert!(receiver.recv().is_err());
        });
        let mut rows = ImportBatch::new().unwrap();
        let mut seen = SeenBatch::new();
        let mut progress = ImportProgress::default();
        process(
            source,
            None,
            &metadata::text::Mapping::defaults(2).unwrap(),
            &mut rows,
            &mut seen,
            &client,
            &mut progress,
        )
        .unwrap();
        assert_eq!(progress.unchanged, 1);
        assert_eq!(seen.guards.len(), 1);
        assert!(std::fs::File::options().write(true).open(&alias).is_err());
        let result = flush_seen(&mut seen, None, &client);
        if cancel {
            assert!(matches!(result, Err(LibraryError::ImportCancelled)));
        } else {
            result.unwrap();
        }
        drop(seen);
        assert!(std::fs::File::options().write(true).open(&alias).is_ok());
        drop(client);
        service.join().unwrap();
        w.shutdown().unwrap();
        println!(
            "UNCHANGED_PIN cancellation={cancel}: held through Check and Seen reply, no Seen on cancellation, original owners joined"
        );
    }
}

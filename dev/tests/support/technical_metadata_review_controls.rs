// GPL-3.0-only. Independent delta controls; reuse only the author's fixture helpers.
use super::*;

pub fn review_schema_corruption_preservation() {
    for case in 0..10 {
        let s = Sandbox::new("review-schema");
        let path = s.root.join("a.wav");
        wav(&path, false, "Original");
        let source = import_source::identify(&path).unwrap();
        let f = Facts::new(&source, stream()).unwrap();
        let db = s.db();
        db.apply_text_batch(
            &[row(&source, &f)],
            &[attempt(&source, f.clone())],
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        db.close().unwrap();
        s.raw(|c| match case {
            0 => {
                c.execute_batch("DROP TABLE track_technical").unwrap();
            }
            1 => {
                c.execute_batch("CREATE TABLE extra(value TEXT)").unwrap();
            }
            2 => {
                c.pragma_update(None, "user_version", 8).unwrap();
            }
            3 => {
                c.execute("UPDATE tracks SET sample_rate=48000", [])
                    .unwrap();
            }
            4 => {
                c.execute("UPDATE tracks SET path_key=x'01'", []).unwrap();
            }
            5 => {
                c.execute("UPDATE tracks SET duration_frames=NULL", [])
                    .unwrap();
            }
            _ => {
                let mut bytes = f.encode().unwrap();
                match case {
                    6 => bytes.push(b' '),
                    7 => {
                        bytes.splice(1..1, b"\"format_revision\":1,".iter().copied());
                    }
                    8 => {
                        bytes.splice(1..1, b"\"unexpected\":0,".iter().copied());
                    }
                    _ => {
                        let mut value = serde_json::to_value(&f).unwrap();
                        value["stream"]["channel_mask"] = serde_json::json!(0);
                        bytes = serde_json::to_vec(&value).unwrap();
                    }
                }
                c.execute("UPDATE track_technical SET payload=?1", [bytes])
                    .unwrap();
            }
        });
        let before = snapshot(&s);
        assert!(
            LibraryWorker::start(s.paths.clone()).is_err(),
            "schema case {case}"
        );
        assert_eq!(snapshot(&s), before, "schema case {case} altered storage");
    }
}

pub fn review_mid_transaction_cancellation() {
    let s = Sandbox::new("review-atomic");
    let mut sources = Vec::new();
    for n in 0..32 {
        let path = s.root.join(format!("{n}.wav"));
        wav(&path, false, "Original");
        sources.push(import_source::identify(&path).unwrap());
    }
    let db = s.db();
    let scan = db
        .begin_source(SourceKind::Folder, &[1], &sources[0].path_bytes)
        .unwrap();
    db.close().unwrap();
    let before = snapshot(&s);
    let db = s.db();
    let cancel = Arc::new(AtomicBool::new(false));
    let callbacks = Arc::new(AtomicU64::new(0));
    let c = cancel.clone();
    let ticks = callbacks.clone();
    db.set_cancellation(move || {
        ticks.fetch_add(1, Ordering::AcqRel);
        c.store(true, Ordering::Release);
        false // Let Rust's per-row/commit check request rollback after actual SQL work.
    });
    let facts: Vec<_> = sources
        .iter()
        .map(|source| Facts::new(source, stream()).unwrap())
        .collect();
    let rows: Vec<_> = sources.iter().zip(&facts).map(|(s, f)| row(s, f)).collect();
    let attempts: Vec<_> = sources
        .iter()
        .zip(facts)
        .map(|(s, f)| attempt(s, f))
        .collect();
    assert!(matches!(
        db.apply_text_batch(&rows, &attempts, Some(scan), &cancel),
        Err(LibraryError::ImportCancelled)
    ));
    assert!(callbacks.load(Ordering::Acquire) > 0);
    db.set_cancellation(|| false);
    db.close().unwrap();
    assert_eq!(snapshot(&s), before);
    assert_eq!(counts(&s), (0, 0, 0));
}

pub fn review_stale_refresh_fences() {
    for case in 0..5 {
        let s = Sandbox::new("review-stale");
        let path = s.root.join("a.wav");
        wav(&path, false, "Original");
        let source = import_source::identify(&path).unwrap();
        let f = Facts::new(&source, stream()).unwrap();
        let db = s.db();
        let scan = db
            .begin_source(SourceKind::File, &source.path_key, &source.path_bytes)
            .unwrap();
        db.apply_text_batch(
            &[row(&source, &f)],
            &[attempt(&source, f.clone())],
            Some(scan),
            &AtomicBool::new(false),
        )
        .unwrap();
        let (ceiling, _) = db.begin_metadata_refresh(1, 1).unwrap();
        let mut target = db.metadata_target(0, ceiling).unwrap().unwrap();
        match case {
            0 => target.revision += 1,
            1 => target.path[0] ^= 1,
            2 => target.bytes = Some(source.size as i64 + 1),
            3 => {
                db.begin_metadata_refresh(2, 1).unwrap();
            }
            _ => {
                db.remove_source(SourceId::new(scan.id).unwrap(), None)
                    .unwrap();
            }
        }
        let before_revision = db.revision().unwrap();
        let mut changed = f.clone();
        changed.stream.total_frames = Some(999);
        assert!(
            !db.commit_metadata_refresh(
                &target,
                1,
                Some(&row(&source, &changed)),
                &attempt(&source, changed),
                &AtomicBool::new(false)
            )
            .unwrap(),
            "stale case {case}"
        );
        assert_eq!(db.revision().unwrap(), before_revision);
        if case != 4 {
            assert_eq!(db.technical_facts(target.id).unwrap(), Some(f));
        } else {
            assert_eq!(db.technical_facts(target.id).unwrap(), None);
        }
        db.close().unwrap();
    }
}

struct SuccessAfterCancel {
    gate: GateProbe,
}
impl Probe for SuccessAfterCancel {
    fn probe(&self, source: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        let _ = self.gate.probe(source, cancel);
        Facts::new(source, stream()) // Deliberately return success after observed cancellation.
    }
}
pub fn review_cancellation_success_and_source_pin() {
    let s = Sandbox::new("review-cancel-success");
    let path = s.root.join("a.wav");
    wav(&path, false, "Original");
    let media = fs::read(&path).unwrap();
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    let probe = Arc::new(SuccessAfterCancel {
        gate: GateProbe {
            state: Mutex::new(GateState {
                entered: false,
                canceled: false,
                release: false,
            }),
            wake: Condvar::new(),
        },
    });
    w.install_technical_probe(probe.clone()).unwrap();
    let request = w.try_import_source(SourceKind::File, &path).unwrap();
    wait(|| probe.gate.state.lock().unwrap().entered);
    assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
    assert!(fs::rename(&path, s.root.join("moved.wav")).is_err());
    assert!(matches!(
        w.try_refresh_metadata(metadata::text::Mapping::defaults(1).unwrap()),
        Err(Admission::ImportBusy)
    ));
    w.cancel_import();
    wait(|| probe.gate.state.lock().unwrap().canceled);
    assert!(!w.import_progress().retired);
    assert!(matches!(
        w.install_technical_probe(Arc::new(HeaderProbe)),
        Err(Admission::ImportBusy)
    ));
    {
        let mut gate = probe.gate.state.lock().unwrap();
        gate.release = true;
        probe.gate.wake.notify_all();
    }
    assert_eq!(finish(&w, request).status, ImportStatus::Cancelled);
    w.request_shutdown();
    assert!(matches!(
        w.install_technical_probe(Arc::new(HeaderProbe)),
        Err(Admission::Closed)
    ));
    stop(w);
    assert_eq!(fs::read(&path).unwrap(), media);
    assert_eq!(counts(&s), (0, 0, 0));
}

pub fn review_complete_empty_replaces_last_good() {
    let s = Sandbox::new("review-empty");
    let path = s.root.join("a.wav");
    wav(&path, false, "Last good");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    assert_eq!(
        finish(&w, w.try_import(&path).unwrap()).status,
        ImportStatus::Completed
    );
    stop(w);
    wav(&path, false, "");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    let request = w
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    let result = finish(&w, request);
    assert_eq!(result.status, ImportStatus::Completed);
    assert_eq!(result.committed, 1);
    assert_eq!(result.text_unavailable, 0);
    stop(w);
    s.raw(|c| {
        let state:(String,i64,i64,i64)=c.query_row("SELECT title,applied_mapping,attempted_mapping,attempt_status FROM tracks JOIN track_metadata ON id=track_id",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
        assert_eq!(state,(String::new(),2,2,0));
        assert_eq!(c.query_row("SELECT count(*) FROM selected_values",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    });
}

struct MismatchedProbe;
impl Probe for MismatchedProbe {
    fn probe(&self, source: &IdentifiedSource, _: &AtomicBool) -> Result<Facts, ProbeError> {
        let mut facts = Facts::new(source, stream())?;
        facts.file_bytes += 1;
        Ok(facts)
    }
}
pub fn review_bad_probe_observation_is_not_published() {
    let s = Sandbox::new("review-bad-observation");
    let path = s.root.join("a.wav");
    wav(&path, false, "Original");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(MismatchedProbe))
        .unwrap();
    let p = finish(&w, w.try_import_source(SourceKind::File, &path).unwrap());
    assert_eq!(p.status, ImportStatus::Incomplete);
    assert_eq!(p.last_issue, crate::import::ImportIssue::SourceChanged);
    assert_eq!(p.committed, 0);
    stop(w);
    assert_eq!(counts(&s), (0, 0, 0));
}

pub fn review_failed_refresh_retains_facts_and_selected_values() {
    let s = Sandbox::new("review-failed-refresh");
    let path = s.root.join("a.wav");
    wav(&path, false, "Last good");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(HeaderProbe)).unwrap();
    assert_eq!(
        finish(&w, w.try_import(&path).unwrap()).status,
        ImportStatus::Completed
    );
    stop(w);
    let track = id(&s);
    let db = s.db();
    let previous = db.technical_facts(track).unwrap();
    db.close().unwrap();
    wav(&path, true, "Changed observation must remain unapplied");
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(ErrorProbe(ProbeError::RuntimeUnavailable)))
        .unwrap();
    let request = w
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    let result = finish(&w, request);
    assert_eq!(result.status, ImportStatus::Incomplete);
    assert_eq!(
        (result.committed, result.processed, result.errors),
        (0, 1, 1)
    );
    assert_eq!(
        result.last_issue,
        crate::import::ImportIssue::TechnicalRuntimeUnavailable
    );
    stop(w);
    let db = s.db();
    assert_eq!(db.technical_facts(track).unwrap(), previous);
    db.close().unwrap();
    s.raw(|c| {
        let state: (String, i64, i64, i64) = c.query_row("SELECT title,applied_mapping,attempted_mapping,attempt_status FROM tracks JOIN track_metadata ON id=track_id", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
        assert_eq!(state, ("Last good".into(), 1, 2, 2));
    });
}

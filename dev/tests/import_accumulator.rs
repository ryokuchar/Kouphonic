//! Independent old-charge oracle; generated rows/files, no timing campaign.
use super::*;
use crate::database::import::MAX_IMPORT_ROW_BYTES;

fn raw_owned(row: &ImportRow) -> usize {
    std::mem::size_of::<ImportRow>()
        + row.path_key.capacity()
        + row.original_path.capacity()
        + row.title.capacity()
        + row.artist.capacity()
        + row.album.capacity()
        + row.date.capacity()
        + row.sort_key.capacity()
        + row.search_key.capacity()
}
fn selected_charge(path: &Path) -> (usize, usize) {
    let source = import_source::identify(path).unwrap();
    let (snapshot, prior_bytes) = match metadata::text::read_source(
        &source,
        &metadata::text::Mapping::defaults(1).unwrap(),
        &AtomicBool::new(false),
    ) {
        metadata::text::ReadOutcome::Complete { snapshot, stats } => {
            (snapshot, stats.source_bytes_requested)
        }
        other => panic!("{other:?}"),
    };
    let facts = crate::metadata::technical::Probe::probe(
        &ScannerCompanionRealProbe,
        &source,
        &AtomicBool::new(false),
    )
    .unwrap();
    let loudness = metadata::loudness::read_source_after_text(
        &source,
        &facts,
        &AtomicBool::new(false),
        prior_bytes,
    );
    let loudness_bytes = match &loudness {
        crate::eq_contract::DomainRead::Complete(snapshot) => {
            snapshot.source.object_key.as_slice().len()
        }
        _ => 0,
    };
    // Technical rows retain no selected strings. Clearing the old tag reader's
    // Strings kept their capacities and charged text twice in this oracle.
    // Construct the expected current projection independently of row builders.
    let row = ImportRow {
        path_key: source.path_key,
        original_path: source.path_bytes,
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: "\n\n".to_owned(),
        duration_frames: facts.stream.total_frames.map(|n| n as i64),
        sample_rate: Some(i64::from(facts.stream.sample_rate)),
        channels: Some(i64::from(facts.stream.channels())),
        file_bytes: Some(facts.file_bytes as i64),
        modified_ns: Some(facts.modified_ns),
    };
    let outer = MAX_IMPORT_ROWS
        * (std::mem::size_of::<ImportRow>()
            + std::mem::size_of::<crate::database::metadata::TextAttempt>());
    let owned = raw_owned(&row)
        + std::mem::size_of::<crate::database::metadata::TextAttempt>()
        + snapshot.retained_capacity_bytes()
        + facts.object_key.capacity()
        + loudness_bytes;
    (outer, owned)
}
fn old_charge(rows: &Vec<ImportRow>) -> usize {
    rows.capacity() * std::mem::size_of::<ImportRow>() + rows.iter().map(raw_owned).sum::<usize>()
}
fn generated_row(index: usize, owned: usize) -> ImportRow {
    let mut row = ImportRow {
        path_key: index.to_le_bytes().to_vec(),
        original_path: vec![b'a', 0],
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: None,
        sample_rate: None,
        channels: None,
        file_bytes: None,
        modified_ns: None,
    };
    let base = raw_owned(&row);
    assert!(owned >= base);
    row.title = String::with_capacity(owned - base);
    assert_eq!(raw_owned(&row), owned);
    row
}

#[test]
fn accumulator_matches_old_capacities_every_prefix_and_reset_without_growth() {
    let mut batch = ImportBatch::new().unwrap();
    let pointer = batch.rows_for_test().as_ptr();
    let mut old_row_visits = 0;
    let mut admitted_owned_calls = 0;
    for index in 0..MAX_IMPORT_ROWS {
        let mut row = generated_row(index, 1024 + index * 257);
        // Include spare capacity in every owned field, not merely visible text.
        row.path_key.reserve_exact(13);
        row.original_path.reserve_exact(17);
        row.artist = String::with_capacity(31);
        row.album = String::with_capacity(37);
        row.date = String::with_capacity(41);
        row.sort_key = String::with_capacity(43);
        row.search_key = String::with_capacity(47);
        row.title.push('音');
        row.validate().unwrap();
        let owned = row.owned_bytes();
        admitted_owned_calls += 1;
        old_row_visits += batch.rows_for_test().len();
        assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
        assert_eq!(
            batch.needs_flush(owned).unwrap(),
            old_charge(batch.rows_for_test()) + raw_owned(&row) > MAX_IMPORT_BATCH_BYTES
        );
        batch.push(row, owned).unwrap();
        old_row_visits += batch.rows_for_test().len();
        assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
        assert_eq!(batch.rows_for_test().as_ptr(), pointer);
    }
    assert_eq!(old_row_visits, MAX_IMPORT_ROWS * MAX_IMPORT_ROWS);
    assert_eq!(admitted_owned_calls, MAX_IMPORT_ROWS);
    let expected = batch.bytes();
    let payload = batch.take().unwrap();
    assert_eq!(old_charge(&payload), expected);
    assert!(batch.rows_for_test().is_empty());
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    assert_eq!(batch.rows_for_test().capacity(), MAX_IMPORT_ROWS);
    assert_eq!(payload[0].title, "音");
    drop(payload); // Failed/cancelled RPC can drop this; replacement stays exact.
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    println!(
        "32-row accounting: old repeated row visits={old_row_visits}; candidate admitted-row owned calls={admitted_owned_calls}; exact charge/no growth/reset verified"
    );
}

#[test]
fn accumulator_exact_row_batch_byte_and_row_count_admission() {
    generated_row(0, MAX_IMPORT_ROW_BYTES).validate().unwrap();
    assert!(matches!(
        generated_row(0, MAX_IMPORT_ROW_BYTES + 1).validate(),
        Err(LibraryError::InvalidImport)
    ));
    let mut batch = ImportBatch::new().unwrap();
    for index in 0..2 {
        let row = generated_row(index, MAX_IMPORT_ROW_BYTES);
        row.validate().unwrap();
        let owned = row.owned_bytes();
        assert!(!batch.needs_flush(owned).unwrap());
        batch.push(row, owned).unwrap();
    }
    let remaining = MAX_IMPORT_BATCH_BYTES - batch.bytes();
    let row = generated_row(2, remaining);
    row.validate().unwrap();
    assert!(!batch.needs_flush(row.owned_bytes()).unwrap());
    batch.push(row, remaining).unwrap();
    assert_eq!(batch.bytes(), MAX_IMPORT_BATCH_BYTES);
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    assert!(!batch.needs_flush(0).unwrap());
    assert!(batch.needs_flush(1).unwrap());
    let before = (
        batch.bytes(),
        batch.rows_for_test().len(),
        batch.rows_for_test().as_ptr(),
    );
    let row = generated_row(3, 1024);
    let owned = row.owned_bytes();
    assert!(matches!(
        batch.push(row, owned),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(
        (
            batch.bytes(),
            batch.rows_for_test().len(),
            batch.rows_for_test().as_ptr()
        ),
        before
    );
    let payload = batch.take().unwrap();
    assert_eq!(old_charge(&payload), MAX_IMPORT_BATCH_BYTES);
    let row = generated_row(3, 1024);
    let owned = row.owned_bytes();
    assert!(!batch.needs_flush(owned).unwrap());
    batch.push(row, owned).unwrap();
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    drop(batch.take().unwrap());
    for index in 0..MAX_IMPORT_ROWS {
        let row = generated_row(index, 1024);
        let owned = row.owned_bytes();
        batch.push(row, owned).unwrap();
    }
    assert!(
        batch.needs_flush(usize::MAX).unwrap(),
        "full-row fence precedes addition as before"
    );
    let row = generated_row(33, 1024);
    assert!(matches!(
        batch.push(row, 1024),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(batch.rows_for_test().len(), MAX_IMPORT_ROWS);
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
}

#[test]
fn accumulator_checked_overflow_and_no_outer_growth_leave_state_intact() {
    assert!(matches!(
        ImportBatch::outer_bytes(usize::MAX),
        Err(LibraryError::InvalidImport)
    ));
    let mut batch = ImportBatch::new().unwrap();
    batch.set_bytes_for_test(usize::MAX); // Numeric fault injection, no impossible allocation.
    assert!(matches!(
        batch.needs_flush(1),
        Err(LibraryError::InvalidImport)
    ));
    let row = generated_row(0, 1024);
    assert!(matches!(
        batch.push(row, 1024),
        Err(LibraryError::InvalidImport)
    ));
    assert!(batch.rows_for_test().is_empty());
    assert_eq!(batch.bytes(), usize::MAX);
    batch.set_rows_for_test(Vec::new());
    batch.set_bytes_for_test(0);
    let row = generated_row(0, 1024);
    assert!(matches!(
        batch.push(row, 1024),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!((batch.rows_for_test().capacity(), batch.bytes()), (0, 0));
}

#[test]
fn accumulator_taken_payload_cancel_and_database_rejection_reset_before_retry() {
    let sandbox = Sandbox::new("import-accumulator-reply");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let query = Query::new("", Direction::Ascending).unwrap();
    let revision = db.revision().unwrap();
    let mut batch = ImportBatch::new().unwrap();
    let row = generated_row(1, 1024);
    row.validate().unwrap();
    batch.push(row, 1024).unwrap();
    let payload = batch.take().unwrap();
    assert!(matches!(
        db.apply_batch(&payload, None, &AtomicBool::new(true)),
        Err(LibraryError::ImportCancelled)
    ));
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(db.count(&query).unwrap(), 0);
    assert!(batch.rows_for_test().is_empty());
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    drop(payload);
    let mut row = generated_row(1, 1024);
    row.sample_rate = Some(0); // Real DB admission failure, no SQL mutation.
    batch.push(row, 1024).unwrap();
    let payload = batch.take().unwrap();
    assert!(matches!(
        db.apply_batch(&payload, None, &AtomicBool::new(false)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    drop(payload);
    let row = generated_row(1, 1024);
    row.validate().unwrap();
    batch.push(row, 1024).unwrap();
    assert_eq!(
        db.apply_batch(&batch.take().unwrap(), None, &AtomicBool::new(false))
            .unwrap(),
        1
    );
    assert_eq!(db.count(&query).unwrap(), 1);
    assert!(batch.rows_for_test().is_empty());
    assert_eq!(batch.bytes(), old_charge(batch.rows_for_test()));
    db.close().unwrap();
}

#[test]
fn accumulator_real_owned_byte_flush_precedes_row_limit_and_resets() {
    let sandbox = Sandbox::new("import-accumulator-byte-flush");
    let root = music(&sandbox);
    for index in 0..65 {
        let path = root.join(format!("generated-{index:03}.wav"));
        wav(&path);
        let mut bytes = fs::read(&path).unwrap();
        let mut info = b"INFO".to_vec();
        for (name, character) in [
            (b"INAM", 't'),
            (b"IART", 'a'),
            (b"IPRD", 'b'),
            (b"ICRD", 'd'),
        ] {
            let value = character.to_string().repeat(4095);
            info.extend_from_slice(name);
            info.extend_from_slice(&4096u32.to_le_bytes());
            info.extend_from_slice(value.as_bytes());
            info.push(0);
        }
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&(info.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&info);
        let size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        fs::write(&path, bytes).unwrap();
    }
    let (outer, owned) = selected_charge(&root.join("generated-000.wav"));
    let count_per_batch = (MAX_IMPORT_BATCH_BYTES - outer) / owned;
    assert!(count_per_batch < MAX_IMPORT_ROWS);
    let expected = outer + count_per_batch * owned;
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let first = add(&worker, &root);
    assert_eq!(
        (first.status, first.parsed, first.committed),
        (ImportStatus::Completed, 65, 65)
    );
    assert_eq!(first.peak_batch_rows, count_per_batch);
    assert_eq!(first.peak_batch_bytes, expected);
    assert_eq!(count(&worker), 65);
    let repeat = add(&worker, &root);
    assert_eq!(
        (repeat.status, repeat.unchanged, repeat.peak_batch_bytes),
        (ImportStatus::Completed, 65, 0)
    );
    worker.shutdown().unwrap();
    println!(
        "real owned-byte flush: rows per batch={count_per_batch}, exact peak charge={expected}, 65 committed, unchanged repeat=65"
    );
}

#[test]
fn accumulator_real_flush_repeat_and_cancel_preserve_rows_and_peak_charge() {
    let sandbox = Sandbox::new("import-accumulator-files");
    let root = music(&sandbox);
    for index in 0..65 {
        tagged_wav(
            &root.join(format!("generated-{index:03}.wav")),
            "Generated title",
        );
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let first = add(&worker, &root);
    assert_eq!(
        (first.status, first.parsed, first.committed),
        (ImportStatus::Completed, 65, 65)
    );
    assert_eq!(first.peak_batch_rows, MAX_IMPORT_ROWS);
    assert!(first.peak_batch_bytes <= MAX_IMPORT_BATCH_BYTES);
    // Include the separate selected snapshot and both outer reservations.
    let (outer, owned) = selected_charge(&root.join("generated-000.wav"));
    let expected = outer + MAX_IMPORT_ROWS * owned;
    assert_eq!(first.peak_batch_bytes, expected);
    assert_eq!(count(&worker), 65);
    let repeat = add(&worker, &root);
    assert_eq!(
        (
            repeat.status,
            repeat.unchanged,
            repeat.parsed,
            repeat.peak_batch_bytes
        ),
        (ImportStatus::Completed, 65, 0, 0)
    );
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::BeforeCompletion);
    let id = worker.try_import(&root).unwrap();
    hold.reached();
    worker.cancel_import();
    let cancelled = finish(&worker, id);
    assert_eq!(cancelled.status, ImportStatus::Cancelled);
    assert!(!cancelled.completion_fence);
    assert_eq!(count(&worker), 65);
    drop(hold);
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    worker.shutdown().unwrap();
}

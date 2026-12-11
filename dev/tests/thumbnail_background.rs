//! Actual importer, SQL authority and original artwork worker; no visible demand.
use super::*;
use crate::metadata::artwork::{self, background, disk_cache};
macro_rules! library_fixture_tests { ($($item:item)*) => {}; }
#[path = "../../src/ui/table_artwork.rs"]
#[allow(dead_code)]
mod table;
struct Authority {
    client: Client, serial: u64, foreground: Arc<AtomicBool>,
    foreground_source: Option<crate::import_source::IdentifiedSource>,
    fill_calls: Arc<AtomicU64>,
    observed: Option<Arc<Mutex<std::collections::BTreeSet<i64>>>>,
    drained: Option<Arc<AtomicBool>>,
}
struct Probe;
impl crate::metadata::technical::Probe for Probe {
    fn probe(&self, source: &crate::import_source::IdentifiedSource, cancelled: &AtomicBool)
        -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError> {
        use crate::metadata::technical::{Facts, ProbeError};
        if cancelled.load(Ordering::Acquire) { return Err(ProbeError::Canceled); }
        let inspection = crate::decoder_provider::inspect(source.clone(), crate::decoder_core::Cancellation::default())
            .map_err(|_| ProbeError::Backend)?;
        Facts::from_symphonia(source, inspection.technical().ok_or(ProbeError::Backend)?)
    }
}
impl table::SourceAuthority for Authority {
    fn fill_control(&self) -> Option<Arc<background::Control>> { Some(self.client.fill_control()) }
    fn fill_environment(&self) -> (u64, u64) { self.client.fill_environment() }
    fn resolve(&mut self, _: DemandStamp, _: &Cancellation) -> table::AuthorityResult {
        self.foreground.store(true, Ordering::Release);
        self.foreground_source.as_ref().map_or(table::AuthorityResult::Unavailable,
            |source| table::AuthorityResult::Current(source.clone()))
    }
    fn resolve_fill(&mut self, token: background::Token, exact: Option<TrackId>, cancel: &Cancellation) -> table::FillAuthority {
        self.fill_calls.fetch_add(1, Ordering::AcqRel);
        self.serial += 1;
        let reply = self.client.resolve_fill(self.serial, token, exact, cancel).unwrap();
        if reply.fill_idle() && let Some(drained) = &self.drained { drained.store(true, Ordering::Release); }
        if exact.is_none() && let Some(bound) = reply.fill_token()
            && let Some(observed) = &self.observed { observed.lock().unwrap().insert(bound.scope.source); }
        match reply.observation() {
            _ if reply.fill_idle() => table::FillAuthority::Idle,
            _ if reply.fill_progress() => table::FillAuthority::Progress,
            Observation::Current(source) => table::FillAuthority::Current(reply.fill_token().unwrap(), reply.fill_track().unwrap(), source.clone()),
            Observation::Unavailable if reply.fill_track().is_none() => table::FillAuthority::End { token: reply.fill_token().unwrap(), registered: reply.fill_registered() },
            Observation::Unavailable => table::FillAuthority::Skip(reply.fill_token().unwrap(), reply.fill_track().unwrap()),
            Observation::Stale | Observation::Busy | Observation::Cancelled => table::FillAuthority::Stale,
            _ => table::FillAuthority::Failed("test SQL owner closed".into()),
        }
    }
    fn finish_fill(&mut self, token: background::Token, advance: background::Advance, cancel: &Cancellation) -> Result<bool, Arc<str>> {
        self.serial += 1;
        self.client.finish_fill(self.serial, token, advance, cancel).map_err(|e| e.to_string().into())
    }
}
fn artwork_wave(path: &std::path::Path) {
    use image::ImageEncoder;
    crate::import::tests::tagged_wav(path, "Synthetic artwork");
    let mut bytes = std::fs::read(path).unwrap();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &[40, 80, 120, 255].repeat(64 * 32), 64, 32, image::ExtendedColorType::Rgba8).unwrap();
    let mut apic = vec![0]; apic.extend(b"image/png\0"); apic.extend([3, 0]); apic.extend(png);
    let mut frame = b"APIC".to_vec(); frame.extend((apic.len() as u32).to_be_bytes()); frame.extend([0, 0]); frame.extend(apic);
    let n = frame.len() as u32; let mut tag = b"ID3\x03\0\0".to_vec();
    tag.extend([(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]); tag.extend(frame);
    bytes.extend(b"id3 "); bytes.extend((tag.len() as u32).to_le_bytes()); bytes.extend(&tag);
    if tag.len() % 2 != 0 { bytes.push(0); }
    let n = bytes.len() as u32 - 8; bytes[4..8].copy_from_slice(&n.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}
fn start(label: &str) -> (Sandbox, LibraryWorker, table::ArtworkWorker) {
    let (sandbox, worker, artwork, _) = start_observed(label); (sandbox, worker, artwork)
}
fn start_observed(label: &str) -> (Sandbox, LibraryWorker, table::ArtworkWorker, Arc<AtomicBool>) {
    let sandbox = Sandbox::new(label);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(Probe)).unwrap();
    let client = worker.artwork_authority();
    let mut core = artwork::Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(),
        worker.artwork_generation(), client.cache_installation());
    let foreground = Arc::new(AtomicBool::new(false));
    let artwork = table::ArtworkWorker::start_prepared(Authority { client, serial: 0,
        foreground: foreground.clone(), foreground_source: None, fill_calls: Arc::default(), observed: None, drained: None }, core).unwrap();
    (sandbox, worker, artwork, foreground)
}
fn add(worker: &LibraryWorker, path: &std::path::Path) {
    let request = worker.try_import(path).unwrap();
    wait(|| { let p = worker.import_progress(); p.request_id == request && p.retired });
    let p = worker.import_progress();
    assert!(p.committed + p.unchanged > 0, "synthetic add produced no committed membership: {p:?}");
}
#[test]
fn visible_thumbnail_counts_before_the_background_cursor_and_skips_its_media_check() {
    let sandbox = Sandbox::new("thumbnail-visible-receipt");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(Probe)).unwrap();
    let folder = sandbox.paths.root().join("music");
    std::fs::create_dir(&folder).unwrap();
    artwork_wave(&folder.join("first.wav"));
    artwork_wave(&folder.join("second.wav"));
    add(&worker, &folder);

    let scope = open(&worker, songs());
    let client = worker.artwork_authority();
    let (generation, revision) = client.fill_environment();
    let control = client.fill_control();
    let pass = control.foreground_pass(generation, revision).unwrap();
    let cancel = Cancellation::default();
    let request = Request { request_id: 1, scope: Some(scope.token), demand: demand(scope, 2) };
    let first = client.resolve_at_generation(request, None, generation, &cancel).unwrap();
    let Observation::Current(source) = first.observation() else { panic!("{first:?}") };
    let source = source.clone();
    drop(first);

    let mut core = artwork::Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(),
        generation, client.cache_installation());
    let pressure = core.reserve_bridge_metadata(artwork::RETAINED_BYTES - core.usage().retained - 1024).unwrap();
    let path = source.path.clone();
    let (loaded, checked) = core.load_with_disk_check(
        artwork::Request { stamp: request.demand, source, edge: 32 }, cancel.flag(),
    );
    assert!(matches!(loaded, Err(artwork::LoadError::Busy)));
    let checked = checked.unwrap();
    assert_eq!(core.disk_status().writes, 1);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    let other = Request { demand: demand(scope, 1), ..request };
    let reply = client.resolve_visible_checked(other, generation, pass, &checked, &cancel).unwrap();
    assert!(matches!(reply.observation(), Observation::Current(_)));
    drop(reply);
    assert!(control.progress().is_none());
    for _ in 0..2 {
        let reply = client.resolve_visible_checked(request, generation, pass, &checked, &cancel).unwrap();
        assert!(matches!(reply.observation(), Observation::Current(_)));
        assert_eq!(control.progress().unwrap().checked, 1);
    }
    drop(checked);
    drop(pressure);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
    let (token, cancel) = control.next(generation, revision).unwrap();
    let reply = client.resolve_fill(2, token, None, &cancel).unwrap();
    assert_eq!(reply.fill_track(), Some(track(1)));
    let token = reply.fill_token().unwrap();
    drop(reply);
    assert!(client.finish_fill(3, token, background::Advance::Checked(track(1)), &cancel).unwrap());
    control.finished(token);

    let (token, cancel) = control.next(generation, revision).unwrap();
    let reply = client.resolve_fill(4, token, None, &cancel).unwrap();
    assert!(reply.fill_progress());
    assert!(reply.fill_track().is_none());
    drop(reply);
    control.finished(token);
    assert_eq!(control.progress().unwrap().checked, 2);
    let (token, cancel) = control.next(generation, revision).unwrap();
    let reply = client.resolve_fill(5, token, None, &cancel).unwrap();
    assert!(reply.fill_idle());
    drop(reply);
    control.idle(token);

    control.invalidated();
    let (token, cancel) = control.next(generation, revision).unwrap();
    let reply = client.resolve_fill(6, token, None, &cancel).unwrap();
    let token = reply.fill_token().unwrap();
    drop(reply);
    assert!(client.finish_fill(7, token, background::Advance::Checked(track(1)), &cancel).unwrap());
    control.finished(token);
    let (token, cancel) = control.next(generation, revision).unwrap();
    let reply = client.resolve_fill(8, token, None, &cancel).unwrap();
    assert_eq!(reply.fill_track(), Some(track(2)), "a successor pass must ignore older checks");
    drop(reply);
    control.finished(token);
    drop(core);
    worker.shutdown().unwrap();
}

#[test]
fn overlapping_registrations_count_one_track_and_can_try_another_unavailable_alias() {
    let sandbox = Sandbox::new("thumbnail-overlap-count");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(Probe)).unwrap();
    let folder = sandbox.paths.root().join("music");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("cover.wav");
    artwork_wave(&file);
    add(&worker, &file);
    add(&worker, &folder);
    let client = worker.artwork_authority();
    let (generation, revision) = client.fill_environment();
    let control = client.fill_control();
    let track = track(1);
    for unavailable in [false, true] {
        control.invalidated();
        let (first, cancel) = control.next(generation, revision).unwrap();
        let reply = client.resolve_fill(1, first, None, &cancel).unwrap();
        assert_eq!(reply.fill_track(), Some(track));
        let first = reply.fill_token().unwrap();
        drop(reply);
        let advance = if unavailable { background::Advance::Unavailable(track) }
            else { background::Advance::Checked(track) };
        assert!(client.finish_fill(2, first, advance, &cancel).unwrap());
        control.finished(first);
        assert_eq!(control.progress().unwrap().checked, 1);

        let (second, cancel) = control.next(generation, revision).unwrap();
        let reply = client.resolve_fill(3, second, None, &cancel).unwrap();
        let second = reply.fill_token().unwrap();
        assert_ne!(first.scope.source, second.scope.source);
        if unavailable {
            assert_eq!(reply.fill_track(), Some(track));
            drop(reply);
            assert!(client.finish_fill(4, second, background::Advance::Checked(track), &cancel).unwrap());
        } else {
            assert!(reply.fill_progress());
            assert!(reply.fill_track().is_none());
            drop(reply);
        }
        control.finished(second);
        assert_eq!(control.progress().unwrap().checked, 1);
    }
    worker.shutdown().unwrap();
}

#[test]
fn background_file_folder_and_overlapping_additions_fill_without_ui_and_replay_prior_scopes() {
    let (sandbox, worker, artwork) = start("thumbnail-background-adds");
    let first = sandbox.paths.root().join("first.wav"); artwork_wave(&first);
    add(&worker, &first);
    wait(|| artwork.cache_status().entries == 1);
    assert!(!artwork.has_result(), "background work never creates UI results");
    let folder = sandbox.paths.root().join("folder-音楽"); std::fs::create_dir(&folder).unwrap();
    artwork_wave(&folder.join("second.wav"));
    add(&worker, &folder);
    wait(|| artwork.cache_status().entries == 2);
    assert!(artwork.cache_status().writes >= 3, "later global invalidation actually refills the first completed scope");
    // A file registration overlapping the folder still yields two disk masters.
    add(&worker, &folder.join("second.wav"));
    wait(|| artwork.cache_status().entries == 2 && artwork.cache_status().writes >= 5);
    let mut shutdown = artwork.shutdown();
    assert_eq!(shutdown.usage.jobs, 0); assert!(shutdown.usage.high_retained <= artwork::RETAINED_BYTES);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_clear_waits_for_original_sql_retirement_and_fences_old_add() {
    let (sandbox, worker, artwork) = start("thumbnail-background-clear");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm();
    add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    artwork.clear_cache(91);
    assert_eq!(artwork.cache_status().clear_completed, 0, "Clear intent cannot manufacture original SQL completion");
    drop(hold);
    wait(|| artwork.cache_status().clear_completed == 91);
    assert_eq!(artwork.cache_status().entries, 0); assert_eq!(artwork.cache_status().writes, 0);
    // A later explicit addition is eligible after the Clear receipt.
    let second = sandbox.paths.root().join("second.wav"); artwork_wave(&second); add(&worker, &second);
    wait(|| artwork.cache_status().entries == 1);
    let mut shutdown = artwork.shutdown(); let generation = worker.artwork_generation();
    worker.shutdown().unwrap(); shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_cancel_progress_waits_for_held_sql_without_restarting_the_batch() {
    let (sandbox, worker, artwork) = start("thumbnail-background-cancel-progress");
    let source = sandbox.paths.root().join("first.wav");
    artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm();
    add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));

    let control = artwork.background_fill().unwrap();
    let progress = control.progress().unwrap();
    assert_eq!(progress.checked, 0);
    control.cancel_fill(progress.operation);
    assert_eq!(control.progress(), Some(background::Progress { stopping: true, ..progress }));
    drop(hold);
    wait(|| control.progress().is_none());

    let mut shutdown = artwork.shutdown();
    assert_eq!(shutdown.extractions, 0);
    assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation();
    worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_disable_fences_inflight_sql_and_enable_does_not_backfill() {
    let (sandbox, worker, artwork) = start("thumbnail-background-disable");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm(); add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    artwork.cache_preferences(disk_cache::Preferences { enabled: false, maximum_edge: 256 });
    drop(hold);
    // Clear is an acknowledged serialization fence after the disabled intent.
    artwork.clear_cache(92); wait(|| artwork.cache_status().clear_completed == 92);
    artwork.cache_preferences(disk_cache::Preferences::default());
    let mut shutdown = artwork.shutdown(); assert_eq!(shutdown.extractions, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_source_removal_and_readd_use_new_membership_and_track_identity() {
    let (sandbox, worker, artwork) = start("thumbnail-background-readd");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source); add(&worker, &source);
    wait(|| artwork.cache_status().entries == 1);
    worker.try_remove_source(crate::worker::SourceId::new(1).unwrap(), None, 201).unwrap();
    let mut removal = None;
    wait(|| { removal = worker.poll_source_result(); removal.is_some() });
    assert!(matches!(removal.unwrap().result.unwrap(), crate::worker::SourceResponse::Removed(r) if r.deleted_tracks == 1));
    add(&worker, &source);
    wait(|| artwork.cache_status().entries == 1 && artwork.cache_status().writes >= 2);
    worker.artwork_authority().fill_control().occupancy(true);
    let scope = open(&worker, songs()); let client = worker.artwork_authority();
    let old = client.resolve(Request { request_id: 202, scope: Some(scope.token), demand: demand(scope, 1) }, &Cancellation::default()).unwrap();
    assert!(!matches!(old.observation(), Observation::Current(_))); drop(old);
    let new = client.resolve(Request { request_id: 203, scope: Some(scope.token), demand: demand(scope, 2) }, &Cancellation::default()).unwrap();
    assert!(matches!(new.observation(), Observation::Current(_))); drop(new); drop(client);
    let mut shutdown = artwork.shutdown(); let generation = worker.artwork_generation();
    worker.shutdown().unwrap(); shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_shutdown_joins_held_original_sql_owner_before_returning() {
    let (sandbox, worker, artwork) = start("thumbnail-background-shutdown");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm(); add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    // Establish cancellation before releasing SQL. Spawning the shutdown thread
    // alone does not prove that its cancellation path has been scheduled yet.
    worker.artwork_authority().fill_control().occupancy(true);
    let shutdown = thread::spawn(move || artwork.shutdown());
    assert!(!shutdown.is_finished());
    drop(hold);
    let mut shutdown = shutdown.join().unwrap(); assert_eq!(shutdown.extractions, 0); assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_readd_at_former_saturation_and_new_file_folder_adds_keep_every_obligation() {
    let sandbox = Sandbox::new("thumbnail-background-unlimited-scopes");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(Probe)).unwrap();
    let first = sandbox.paths.root().join("empty-0");
    for n in 0..300 {
        let path = sandbox.paths.root().join(format!("empty-{n}")); std::fs::create_dir(&path).unwrap();
        let request = worker.try_import_source(crate::worker::SourceKind::Folder, &path).unwrap();
        wait(|| { let p = worker.import_progress(); p.request_id == request && p.retired });
        assert_eq!(worker.import_progress().status, crate::import::ImportStatus::Completed);
        if n == 255 {
            let repeat = worker.try_import_source(crate::worker::SourceKind::Folder, &first).unwrap();
            wait(|| { let p = worker.import_progress(); p.request_id == repeat && p.retired });
            assert_eq!(worker.import_progress().status, crate::import::ImportStatus::Completed);
        }
    }
    let source = sandbox.paths.root().join("new-after-300.wav"); artwork_wave(&source); add(&worker, &source);
    let client = worker.artwork_authority(); assert!(client.fill_control().error().is_none());
    let mut core = artwork::Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(),
        worker.artwork_generation(), client.cache_installation());
    let observed = Arc::new(Mutex::new(std::collections::BTreeSet::new())); let drained = Arc::new(AtomicBool::new(false));
    let artwork = table::ArtworkWorker::start_prepared(Authority { client, serial: 0,
        foreground: Arc::default(), foreground_source: None, fill_calls: Arc::default(),
        observed: Some(observed.clone()), drained: Some(drained.clone()) }, core).unwrap();
    let started = Instant::now();
    while !drained.load(Ordering::Acquire) {
        assert!(started.elapsed() < Duration::from_secs(45), "scope drain: {:?}", artwork.cache_status()); thread::yield_now();
    }
    assert_eq!(observed.lock().unwrap().len(), 301, "no accepted registration lost its fill obligation");
    assert_eq!(artwork.cache_status().entries, 1); assert!(artwork.cache_status().message.is_none());
    let mut shutdown = artwork.shutdown(); let generation = worker.artwork_generation();
    worker.shutdown().unwrap(); shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_yields_to_foreground_after_held_original_sql_retires() {
    let (sandbox, worker, artwork, foreground) = start_observed("thumbnail-background-priority");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm(); add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    let view = table::ViewStamp { library_revision: worker.database_generation(), content_revision: 0,
        table_scope: 1, demand_epoch: 1 };
    artwork.demand(table::Demand { view, tracks: vec![track(1)], edge: 64 }).unwrap();
    assert!(!foreground.load(Ordering::Acquire)); drop(hold);
    wait(|| foreground.load(Ordering::Acquire) && artwork.has_result());
    assert_eq!(artwork.cache_status().writes, 0, "foreground result precedes any background retry");
    drop(artwork.poll(view).unwrap());
    wait(|| artwork.cache_status().entries == 1);
    let mut shutdown = artwork.shutdown(); let generation = worker.artwork_generation();
    worker.shutdown().unwrap(); shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_edge_change_restarts_original_scope_at_current_edge() {
    let (sandbox, worker, artwork) = start("thumbnail-background-edge");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let hold = worker.control.artwork.step_gate.arm(); add(&worker, &source);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    artwork.cache_preferences(disk_cache::Preferences { enabled: true, maximum_edge: 32 });
    drop(hold); wait(|| artwork.cache_status().entries == 1);
    let revision = worker.database_generation(); let generation = worker.artwork_generation();
    let mut shutdown = artwork.shutdown(); worker.shutdown().unwrap();
    let mut cache = shutdown.disk_cache.take().unwrap();
    let source = crate::import_source::identify(&source).unwrap();
    let pixels = cache.read(&artwork::SourceObservation::from_source(&source), 32, revision, &AtomicBool::new(false)).unwrap();
    assert_eq!((pixels.width, pixels.height), (32, 16)); cache.seal(generation).unwrap();
}
#[test]
fn background_waits_without_sql_polling_for_retired_card_scratch_owner_release() {
    let sandbox = Sandbox::new("thumbnail-background-card-release");
    let source = sandbox.paths.root().join("first.wav"); artwork_wave(&source);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(Probe)).unwrap(); add(&worker, &source);
    let client = worker.artwork_authority(); let control = client.fill_control(); control.occupancy(true);
    let mut core = artwork::Core::presentations();
    core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(),
        worker.artwork_generation(), client.cache_installation());
    let calls = Arc::new(AtomicU64::new(0));
    let artwork = table::ArtworkWorker::start_prepared(Authority { client, serial: 0,
        foreground: Arc::default(), foreground_source: Some(crate::import_source::identify(&source).unwrap()),
        fill_calls: calls.clone(), observed: None, drained: None }, core).unwrap();
    let view = table::ViewStamp { library_revision: worker.database_generation(), content_revision: 0,
        table_scope: 0, demand_epoch: 1 };
    artwork.demand(table::Demand { view, tracks: vec![track(1)], edge: 128 }).unwrap();
    wait(|| artwork.has_result()); let held = artwork.poll(view).unwrap();
    assert!(matches!(&held, table::Completion::Ready { image, .. } if matches!(image.outcome, artwork::Outcome::Image(_))));
    artwork.retire_card(); control.occupancy(false);
    wait(|| calls.load(Ordering::Acquire) == 1);
    // A narrow negative control for the former 25ms Busy retry path. The held
    // original completion still owns scratch throughout this observation.
    thread::sleep(Duration::from_millis(120));
    assert_eq!(calls.load(Ordering::Acquire), 1, "Busy must not poll SQL");
    assert_eq!(artwork.cache_status().writes, 0);
    drop(held);
    wait(|| artwork.cache_status().entries == 1);
    let mut shutdown = artwork.shutdown(); assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_bookkeeping_failure_is_exposed_without_rejecting_library_import() {
    let (sandbox, worker, artwork) = start("thumbnail-background-bookkeeping-error");
    let control = worker.artwork_authority().fill_control();
    control.reserve(1);
    let cohort = control.reservation(1).unwrap();
    control.record_failure(1, cohort, 1, "Synthetic FILE TEMP storage denial");
    assert!(artwork.cache_status().message.unwrap().contains("bookkeeping incomplete"));
    let source = sandbox.paths.root().join("still-importable.wav"); artwork_wave(&source); add(&worker, &source);
    assert_eq!(worker.import_progress().status, crate::import::ImportStatus::Completed);
    assert!(artwork.cache_status().message.unwrap().contains("bookkeeping incomplete"), "later success cannot hide the failed obligation");
    let mut shutdown = artwork.shutdown(); let generation = worker.artwork_generation();
    worker.shutdown().unwrap(); shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
fn empty_registrations(sandbox: &Sandbox, worker: &LibraryWorker, count: usize) {
    for n in 0..count {
        let path = sandbox.paths.root().join(format!("empty-cleanup-{n}")); std::fs::create_dir(&path).unwrap();
        let request = worker.try_import_source(crate::worker::SourceKind::Folder, &path).unwrap();
        wait(|| { let p = worker.import_progress(); p.request_id == request && p.retired });
        assert_eq!(worker.import_progress().status, crate::import::ImportStatus::Completed);
    }
}
fn cleanup_observer(sandbox: &Sandbox, worker: &LibraryWorker, unavailable: bool)
    -> (table::ArtworkWorker, Arc<Mutex<std::collections::BTreeSet<i64>>>, Arc<AtomicBool>, Arc<AtomicU64>) {
    let client = worker.artwork_authority(); let mut core = artwork::Core::presentations();
    if unavailable {
        core.attach_unavailable_disk_cache(disk_cache::Preferences::default(), worker.artwork_generation(),
            client.cache_installation(), "Synthetic unavailable pixel cache");
    } else {
        core.attach_disk_cache(sandbox.paths.clone(), disk_cache::Preferences::default(),
            worker.artwork_generation(), client.cache_installation());
    }
    let observed = Arc::new(Mutex::new(std::collections::BTreeSet::new()));
    let drained = Arc::new(AtomicBool::new(false)); let calls = Arc::new(AtomicU64::new(0));
    let artwork = table::ArtworkWorker::start_prepared(Authority { client, serial: 0,
        foreground: Arc::default(), foreground_source: None, fill_calls: calls.clone(),
        observed: Some(observed.clone()), drained: Some(drained.clone()) }, core).unwrap();
    (artwork, observed, drained, calls)
}
#[test]
fn background_disable_drains_more_than_32_obsolete_rows_without_media_grants() {
    let sandbox = Sandbox::new("thumbnail-disabled-sql-cleanup");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap(); empty_registrations(&sandbox, &worker, 70);
    let hold = worker.control.artwork.step_gate.arm();
    let (artwork, observed, drained, calls) = cleanup_observer(&sandbox, &worker, false);
    wait(|| worker.control.artwork.step_gate.reached.load(Ordering::Acquire));
    artwork.cache_preferences(disk_cache::Preferences { enabled: false, maximum_edge: 256 });
    assert!(!drained.load(Ordering::Acquire)); drop(hold);
    wait(|| drained.load(Ordering::Acquire));
    assert!(calls.load(Ordering::Acquire) >= 4, "one cancelled grant and three bounded cleanup batches");
    assert!(observed.lock().unwrap().is_empty(), "disabled cleanup must not resolve any membership");
    let mut shutdown = artwork.shutdown(); assert_eq!(shutdown.extractions, 0); assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_unavailable_pixel_cache_still_drains_sql_only_cleanup() {
    let sandbox = Sandbox::new("thumbnail-unavailable-sql-cleanup");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap(); empty_registrations(&sandbox, &worker, 70);
    worker.artwork_authority().fill_control().clear();
    let (artwork, observed, drained, calls) = cleanup_observer(&sandbox, &worker, true);
    wait(|| drained.load(Ordering::Acquire));
    assert!(calls.load(Ordering::Acquire) >= 3); assert!(observed.lock().unwrap().is_empty());
    assert!(artwork.cache_status().message.unwrap().contains("unavailable"));
    let mut shutdown = artwork.shutdown(); assert_eq!(shutdown.extractions, 0); assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}
#[test]
fn background_clear_during_first_captured_insertion_schedules_late_obsolete_cleanup() {
    let sandbox = Sandbox::new("thumbnail-clear-first-insertion");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (artwork, observed, drained, _) = cleanup_observer(&sandbox, &worker, false);
    let gate = worker.artwork_authority().fill_control().record_gate_for_test(); let hold = gate.arm();
    let folder = sandbox.paths.root().join("first-folder"); std::fs::create_dir(&folder).unwrap();
    let request = worker.try_import_source(crate::worker::SourceKind::Folder, &folder).unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    artwork.clear_cache(811); wait(|| artwork.cache_status().clear_completed == 811);
    assert!(!worker.import_progress().retired, "cache Clear cannot retire the held original SQL receipt");
    assert!(!drained.load(Ordering::Acquire)); drop(hold);
    wait(|| { let p = worker.import_progress(); p.request_id == request && p.retired });
    wait(|| drained.load(Ordering::Acquire));
    assert!(observed.lock().unwrap().is_empty()); assert_eq!(artwork.cache_status().entries, 0);
    let mut shutdown = artwork.shutdown(); assert_eq!(shutdown.extractions, 0); assert_eq!(shutdown.usage.jobs, 0);
    let generation = worker.artwork_generation(); worker.shutdown().unwrap();
    shutdown.disk_cache.take().unwrap().seal(generation).unwrap();
}

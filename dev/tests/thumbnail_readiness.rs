//! Bounded synthetic worker/UI handoff observation; no native display or audio.
use super::*;
use artwork_worker::*;
use kouphonic::metadata::artwork::{self, disk_cache};
use std::sync::atomic::{AtomicBool, Ordering};

fn fixture(name: &str) -> (std::path::PathBuf, kouphonic::storage::AppPaths,
    Arc<kouphonic::ownership::InstallationGuard>, Vec<kouphonic::import_source::IdentifiedSource>) {
    use image::ImageEncoder;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/tmp")
        .join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let exe = root.join("Kouphonic.exe");
    std::fs::write(&exe, b"synthetic").unwrap();
    let paths = kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
    paths.ensure_directories().unwrap();
    std::fs::write(paths.database_path(), b"synthetic DB identity").unwrap();
    let guard = Arc::new(kouphonic::ownership::InstallationGuard::acquire(&paths).unwrap());
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &[30, 60, 90, 255].repeat(128 * 64), 128, 64, image::ExtendedColorType::Rgba8).unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes()); picture.extend(b"image/png"); picture.extend(0u32.to_be_bytes());
    for n in [128, 64, 32, 0, png.len() as u32] { picture.extend(n.to_be_bytes()); }
    picture.extend(png);
    let mut flac = b"fLaC".to_vec(); flac.extend([0, 0, 0, 34]); flac.extend([0; 34]);
    flac.push(134); flac.extend(&(picture.len() as u32).to_be_bytes()[1..]); flac.extend(picture);
    let sources = (0..8).map(|i| {
        let path = root.join(format!("synthetic-{i}.flac"));
        std::fs::write(&path, &flac).unwrap(); kouphonic::import_source::identify(&path).unwrap()
    }).collect();
    (root, paths, guard, sources)
}
struct Sources(Vec<kouphonic::import_source::IdentifiedSource>);
impl SourceAuthority for Sources {
    fn resolve(&mut self, stamp: artwork::DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation) -> AuthorityResult {
        if cancel.flag().load(Ordering::Acquire) { AuthorityResult::Cancelled }
        else { AuthorityResult::Current(self.0[stamp.track_id.get() as usize - 1].clone()) }
    }
}
#[test]
fn thumbnail_readiness_latency_observation() {
    let event_mode = std::env::var("KOUPHONIC_THUMBNAIL_WAKE").as_deref() == Ok("event");
    let (root, paths, guard, sources) = fixture("thumbnail-readiness");
    let mut first = Vec::new(); let mut filled = Vec::new();
    for repeat in 0..3 {
        let mut core = artwork::Core::presentations();
        core.attach_disk_cache(paths.clone(), disk_cache::Preferences::default(), 0, guard.clone());
        let view = ViewStamp { library_revision: 1, content_revision: 0, table_scope: 1, demand_epoch: 1 };
        if repeat == 0 {
            for (i, source) in sources.iter().enumerate() {
                drop(core.load(artwork::Request { stamp: view.track(kouphonic::query::TrackId::new(i as i64 + 1).unwrap()),
                    source: source.clone(), edge: 64 }, &AtomicBool::new(false)).unwrap());
            }
        }
        core.clear();
        let prior_extractions = core.extractions();
        let worker = ArtworkWorker::start_prepared(Sources(sources.clone()), core).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if event_mode { worker.set_ready_wake(Arc::new(move || { let _ = tx.try_send(()); })); }
        let tracks = (1..=8).map(|i| kouphonic::query::TrackId::new(i).unwrap()).collect();
        let demand = Demand { view, tracks, edge: 64 };
        let mut pool = UiImages::default(); pool.set_visible(&demand).unwrap();
        let start = Instant::now(); worker.demand(demand).unwrap();
        let mut published = 0;
        while published < 8 {
            if event_mode {
                let _ = rx.recv_timeout(Duration::from_millis(100));
                // Match the production continuation's finite 16ms service defer.
                std::thread::sleep(Duration::from_millis(16));
            } else { std::thread::sleep(Duration::from_millis(100)); }
            let next = if pool.has_pending() { pool.progress(&worker) }
                else { worker.poll(view).and_then(|c| pool.offer(&worker, c).ok().flatten()) };
            if let Some(publication) = next {
                publication.commit(|_, _| ()); published += 1;
                if published == 1 { first.push(start.elapsed().as_secs_f64() * 1000.); }
            }
            assert!(start.elapsed() < Duration::from_secs(10));
        }
        filled.push(start.elapsed().as_secs_f64() * 1000.);
        pool.retire(); assert!(pool.try_shutdown());
        let mut shutdown = worker.shutdown();
        assert_eq!(shutdown.extractions, prior_extractions); assert_eq!(shutdown.usage.jobs, 0);
        shutdown.disk_cache.take().unwrap().seal(0).unwrap();
    }
    println!("thumbnail readiness synthetic 8 clean disk hits; event_mode={event_mode}; first_ms={first:?}; fill_ms={filled:?}; 100ms fallback / 16ms event service; no SQL/native/process-resource claim");
    drop(guard);
    let root = std::fs::canonicalize(root).unwrap();
    let base = std::fs::canonicalize(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev/tmp")).unwrap();
    assert!(root.starts_with(&base) && root != base); std::fs::remove_dir_all(root).unwrap();
}

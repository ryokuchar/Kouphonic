//! Generated source fixtures and actual Slint CPU owners. No live window/media.
use super::*;
use image::{ExtendedColorType, ImageEncoder};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
fn track(value: i64) -> TrackId {
    TrackId::new(value).unwrap()
}
fn demand(epoch: u64) -> Demand {
    Demand {
        view: ViewStamp {
            library_revision: 1,
            content_revision: 1,
            table_scope: 1,
            demand_epoch: epoch,
        },
        tracks: vec![track(epoch as i64)],
        edge: 256,
    }
}
fn fixture(root: &std::path::Path, index: u64, w: u32, h: u32) -> IdentifiedSource {
    let mut png = Vec::new();
    let color = [index as u8, (index >> 8) as u8, 71, 255];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &color.repeat((w * h) as usize),
            w,
            h,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes());
    picture.extend(b"image/png");
    picture.extend(0u32.to_be_bytes());
    for n in [w, h, 32, 0, png.len() as u32] {
        picture.extend(n.to_be_bytes());
    }
    picture.extend(png);
    let mut bytes = b"fLaC".to_vec();
    bytes.extend([0, 0, 0, 34]);
    bytes.extend([0; 34]);
    bytes.push(134);
    bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]);
    bytes.extend(picture);
    let path = root.join(format!("generated-{index}.flac"));
    std::fs::write(&path, bytes).unwrap();
    kouphonic::import_source::identify(&path).unwrap()
}
struct Authority(Arc<Mutex<IdentifiedSource>>);
impl SourceAuthority for Authority {
    fn resolve(
        &mut self,
        _: DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        let cancel = cancel.flag();
        let source = (!cancel.load(Ordering::Acquire)).then(|| self.0.lock().unwrap().clone());
        source.map_or(AuthorityResult::Stale, AuthorityResult::Current)
    }
    fn resolve_media(&mut self, stamp: DemandStamp, _: &CoverKey, cancel: &Cancellation) -> AuthorityResult {
        self.resolve(stamp, cancel)
    }
}
fn wait<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "bounded fixture progress timeout"
        );
        std::thread::yield_now();
    }
}
fn complete(worker: &ArtworkWorker, demand: &Demand) -> Completion {
    wait(|| worker.poll(demand.view))
}
fn publish(pool: &mut UiImages, worker: &ArtworkWorker, completion: Completion) -> slint::Image {
    pool.offer(worker, completion)
        .ok()
        .unwrap()
        .unwrap_or_else(|| wait(|| pool.progress(worker)))
        .commit(|_, image| image)
}

fn media_key(id: i64, source: &IdentifiedSource) -> CoverKey {
    CoverKey {
        target: Arc::new(artwork::DisplayTarget {
            track: track(id),
            incarnation: id as u64,
            database: 1,
            source: SourceObservation::from_source(source),
        }),
        generation: 0,
    }
}

#[test]
fn media_cover_progresses_while_a_table_publication_is_held() {
    let sandbox = crate::test_support::Sandbox::new("media-cover-held-table");
    let source = fixture(sandbox.paths.root(), 1, 32, 32);
    let key = media_key(1, &source);
    let worker = ArtworkWorker::start(Authority(Arc::new(Mutex::new(source)))).unwrap();
    let mut table = demand(1);
    table.tracks.push(track(2));
    let view = table.view;
    worker.demand(table).unwrap();
    let held = wait(|| worker.poll(view));
    assert_eq!(held.stamp().track_id, track(1));
    assert!(worker.media_cover(Some(key.clone())).is_none());
    let cover = wait(|| worker.media_cover(Some(key.clone())));
    assert_eq!(cover.key, key);
    assert!(worker.poll(view).is_none());
    drop(cover);
    drop(held);
    assert_eq!(wait(|| worker.poll(view)).stamp().track_id, track(2));
    assert_eq!(worker.shutdown().usage.retained, 0);
}

#[test]
fn media_cover_retries_same_track_after_retained_pressure_releases() {
    let sandbox = crate::test_support::Sandbox::new("media-cover-retained-pressure");
    let source = fixture(sandbox.paths.root(), 1, COVER_EDGE, COVER_EDGE);
    let key = media_key(1, &source);
    let mut core = artwork::Core::presentations();
    let occupied = core.reserve_bridge_metadata(artwork::RETAINED_BYTES - 100 * 1024).unwrap();
    let worker = ArtworkWorker::start_prepared(Authority(Arc::new(Mutex::new(source))), core).unwrap();
    assert!(worker.media_cover(Some(key.clone())).is_none());
    wait(|| worker.mailbox.state.lock().unwrap().media_retry.as_ref()
        .is_some_and(|retry| matches!(retry, MediaRetry::Capacity(_))).then_some(()));
    assert!(worker.media_cover(Some(key.clone())).is_none());
    assert!(!worker.mailbox.state.lock().unwrap().media_pending);
    drop(occupied);
    let cover = wait(|| worker.media_cover(Some(key.clone())));
    assert_eq!(cover.key, key);
    drop(cover);
    assert_eq!(worker.shutdown().usage.retained, 0);
}

#[test]
fn media_cover_retries_same_track_after_sql_busy() {
    struct BusyOnce(IdentifiedSource, bool);
    impl SourceAuthority for BusyOnce {
        fn resolve(&mut self, _: DemandStamp, _: &Cancellation) -> AuthorityResult {
            unreachable!()
        }

        fn resolve_media(&mut self, _: DemandStamp, _: &CoverKey, _: &Cancellation) -> AuthorityResult {
            if std::mem::replace(&mut self.1, false) {
                AuthorityResult::Busy
            } else {
                AuthorityResult::Current(self.0.clone())
            }
        }
    }

    let sandbox = crate::test_support::Sandbox::new("media-cover-sql-busy");
    let source = fixture(sandbox.paths.root(), 1, 16, 16);
    let key = media_key(1, &source);
    let worker = ArtworkWorker::start(BusyOnce(source, true)).unwrap();
    assert!(worker.media_cover(Some(key.clone())).is_none());
    let cover = wait(|| worker.media_cover(Some(key.clone())));
    assert_eq!(cover.key, key);
    drop(cover);
    assert_eq!(worker.shutdown().usage.retained, 0);
}

#[test]
fn media_cover_discards_a_superseded_decode_and_delivers_the_current_track() {
    use std::sync::mpsc::{Receiver, Sender, channel};

    struct HeldAuthority {
        sources: [IdentifiedSource; 2],
        checks: usize,
        decoded: Sender<()>,
        release: Receiver<()>,
    }
    impl SourceAuthority for HeldAuthority {
        fn resolve(&mut self, _: DemandStamp, _: &Cancellation) -> AuthorityResult {
            AuthorityResult::Stale
        }

        fn resolve_media(&mut self, stamp: DemandStamp, _: &CoverKey, cancel: &Cancellation) -> AuthorityResult {
            self.checks += 1;
            if self.checks == 2 {
                self.decoded.send(()).unwrap();
                self.release.recv_timeout(Duration::from_secs(15)).unwrap();
                assert!(cancel.flag().load(Ordering::Acquire));
            }
            AuthorityResult::Current(self.sources[(stamp.track_id.get() - 1) as usize].clone())
        }
    }

    let sandbox = crate::test_support::Sandbox::new("media-cover-superseded");
    let first = fixture(sandbox.paths.root(), 1, 16, 8);
    let next = fixture(sandbox.paths.root(), 2, 8, 16);
    let first_key = media_key(1, &first);
    let next_key = media_key(2, &next);
    let (decoded, observe) = channel();
    let (release, held) = channel();
    let worker = ArtworkWorker::start(HeldAuthority { sources: [first, next], checks: 0, decoded, release: held }).unwrap();
    assert!(worker.media_cover(Some(first_key)).is_none());
    observe.recv_timeout(Duration::from_secs(15)).unwrap();
    assert!(worker.media_cover(Some(next_key.clone())).is_none());
    release.send(()).unwrap();
    let cover = wait(|| worker.media_cover(Some(next_key.clone())));
    assert_eq!(cover.key, next_key);
    drop(cover);
    assert_eq!(worker.shutdown().usage.retained, 0);
}

#[test]
fn nonallocating_unique_seam_and_checked_extent_with_threaded_pixel_owner() {
    type Buffer = slint::SharedPixelBuffer<slint::Rgba8Pixel>;
    assert!(Buffer::allocation_bytes_for_size(u32::MAX, u32::MAX).is_none());
    let mut buffer = Buffer::new(4, 2);
    let pointer = buffer.as_slice().as_ptr();
    let extent = buffer.allocation_bytes().unwrap();
    assert_eq!(Some(extent), Buffer::allocation_bytes_for_size(4, 2));
    assert!(extent > 32); // includes SharedVector header, not pixel bytes alone
    let image = slint::Image::from_rgba8(buffer.clone());
    let image_clone = image.clone();
    let scene_clone = image.to_rgba8().unwrap();
    drop(image);
    assert!(buffer.try_make_mut_slice_unique().is_none());
    drop(image_clone);
    assert!(buffer.try_make_mut_slice_unique().is_none());
    let (release, released) = std::sync::mpsc::channel();
    let joined = std::thread::spawn(move || {
        released.recv().unwrap();
        drop(scene_clone);
    });
    assert!(buffer.try_make_mut_slice_unique().is_none());
    release.send(()).unwrap();
    joined.join().unwrap();
    buffer.try_make_mut_slice_unique().unwrap()[0] = slint::Rgba8Pixel::new(11, 22, 33, 255);
    assert_eq!(buffer.as_slice().as_ptr(), pointer);
    assert_eq!(buffer.allocation_bytes(), Some(extent));
    assert_eq!(buffer.as_bytes()[0..4], [11, 22, 33, 255]);
}
#[test]
fn sustained_1105_distinct_representations_reuse_allocations_and_bound_high_water() {
    let sb = crate::test_support::Sandbox::new("art-pool-sustained");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 4, 2)));
    let worker = ArtworkWorker::start(Authority(source.clone())).unwrap();
    let mut pool = UiImages::default();
    let mut pointers = HashSet::new();
    for epoch in 1..=1105 {
        *source.lock().unwrap() = fixture(sb.paths.root(), epoch, 4, 2);
        let demand = demand(epoch);
        pool.set_visible(&demand).unwrap();
        worker.demand(demand_for(&demand)).unwrap();
        let image = publish(&mut pool, &worker, complete(&worker, &demand));
        let pixels = image.to_rgba8().unwrap();
        pointers.insert(pixels.as_slice().as_ptr() as usize);
        assert_eq!(
            &pixels.as_bytes()[..4],
            &[epoch as u8, (epoch >> 8) as u8, 71, 255]
        );
        assert!(pool.usage().slots <= 8);
    }
    let usage = pool.usage();
    assert_eq!(usage.allocations, 8);
    assert_eq!(usage.reuses, 1097);
    assert_eq!(usage.high_slots, 8);
    assert_eq!(pointers.len(), 8);
    assert_eq!(
        usage.high_bytes,
        8 * slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(4, 2).unwrap()
    );
    println!(
        "1105 representations: {usage:?}; distinct allocation addresses={}",
        pointers.len()
    );
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.usage.retained, 0);
    assert_eq!(report.usage.jobs, 0);
    assert!(report.usage.high_retained <= artwork::RETAINED_BYTES);
    println!("shared core/pool budget: {:?}", report.usage);
}
fn demand_for(d: &Demand) -> Demand {
    Demand {
        view: d.view,
        tracks: d.tracks.clone(),
        edge: d.edge,
    }
}
#[test]
fn held_240_images_and_scene_clone_delay_reuse_until_actual_last_owner() {
    let sb = crate::test_support::Sandbox::new("art-pool-held");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 4, 2)));
    let worker = ArtworkWorker::start(Authority(source.clone())).unwrap();
    let mut pool = UiImages::default();
    let mut held = Vec::new();
    for epoch in 1..=240 {
        *source.lock().unwrap() = fixture(sb.paths.root(), epoch, 4, 2);
        let d = demand(epoch);
        pool.set_visible(&d).unwrap();
        worker.demand(demand_for(&d)).unwrap();
        held.push(Some(publish(&mut pool, &worker, complete(&worker, &d))));
    }
    let scene = held[0].as_ref().unwrap().to_rgba8().unwrap();
    let second_address = held[1]
        .as_ref()
        .unwrap()
        .to_rgba8()
        .unwrap()
        .as_slice()
        .as_ptr() as usize;
    *source.lock().unwrap() = fixture(sb.paths.root(), 241, 4, 2);
    let d = demand(241);
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    assert!(
        pool.offer(&worker, complete(&worker, &d))
            .ok()
            .unwrap()
            .is_none()
    );
    assert!(pool.has_pending());
    assert_eq!(pool.usage().slots, 240);
    let charged = pool.usage().bytes;
    held[0] = None;
    for _ in 0..10 {
        assert!(pool.progress(&worker).is_none());
    }
    assert_eq!(scene.as_bytes()[0], 1);
    assert_eq!(pool.usage().bytes, charged);
    held[1] = None;
    let new = wait(|| pool.progress(&worker)).commit(|_, image| image);
    let pixels = new.to_rgba8().unwrap();
    assert_eq!(pixels.as_slice().as_ptr() as usize, second_address);
    assert_eq!(pixels.as_bytes()[0], 241);
    assert_eq!(scene.as_bytes()[0], 1);
    assert_eq!(pool.usage().allocations, 240);
    assert_eq!(pool.usage().reuses, 1);
    println!("held-clone transition: {:?}", pool.usage());
    assert!(!pool.try_shutdown());
    drop((held, scene, new, pixels));
    assert!(pool.try_shutdown());
    assert_eq!(worker.shutdown().usage.retained, 0);
}
#[test]
fn unequal_sizes_pending_cancellation_refresh_and_shutdown_preserve_charges() {
    let sb = crate::test_support::Sandbox::new("art-pool-refresh");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 4, 2)));
    let worker = ArtworkWorker::start(Authority(source.clone())).unwrap();
    let mut pool = UiImages::default();
    let d = demand(1);
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    let old = publish(&mut pool, &worker, complete(&worker, &d));
    let old_bytes = pool.usage().bytes;
    pool.retire();
    assert_eq!(pool.usage().retiring, 1);
    assert_eq!(pool.usage().bytes, old_bytes);
    *source.lock().unwrap() = fixture(sb.paths.root(), 2, 16, 8);
    let d = demand(2);
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    let ready = complete(&worker, &d);
    assert!(pool.offer(&worker, ready).ok().unwrap().is_none());
    // Retire while reservation is pending or completed-but-unconsumed.
    worker.retire();
    pool.retire();
    assert!(!pool.has_pending());
    let mut d = demand(3);
    d.view.content_revision = 2;
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    let new = publish(&mut pool, &worker, complete(&worker, &d));
    assert_eq!((new.size().width, new.size().height), (16, 8));
    assert_eq!(old.to_rgba8().unwrap().as_bytes()[0], 1);
    assert!(pool.usage().bytes > old_bytes);
    assert!(!pool.try_shutdown());
    drop(new);
    drop(old);
    assert!(pool.try_shutdown());
    // Refresh with unchanged source observation must decode again, not cache hit.
    worker.generation(1);
    let mut d = demand(4);
    d.view.content_revision = 3;
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    let stale = complete(&worker, &d);
    worker.generation(2);
    let mut next = demand(5);
    next.view.content_revision = 4;
    pool.set_visible(&next).unwrap();
    worker.demand(demand_for(&next)).unwrap();
    assert!(pool.offer(&worker, stale).ok().unwrap().is_none());
    let new = publish(&mut pool, &worker, complete(&worker, &next));
    drop(new);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert!(report.extractions >= 4);
    assert_eq!(report.usage.retained, 0);
    assert_eq!(report.usage.jobs, 0);
}

#[test]
fn same_visible_track_republication_and_commit_guard_retire_previous_representation() {
    let sb = crate::test_support::Sandbox::new("art-same-track");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 4, 2)));
    let worker = ArtworkWorker::start(Authority(source.clone())).unwrap();
    let mut pool = UiImages::default();
    for epoch in 1..=140 {
        *source.lock().unwrap() = fixture(sb.paths.root(), epoch, 4, 2);
        let mut d = demand(epoch);
        d.tracks = vec![track(1)];
        pool.set_visible(&d).unwrap();
        worker.demand(demand_for(&d)).unwrap();
        let ready = complete(&worker, &d);
        let publication = pool
            .offer(&worker, ready)
            .ok()
            .unwrap()
            .unwrap_or_else(|| wait(|| pool.progress(&worker)));
        assert!(worker.mailbox.state.lock().unwrap().decision.is_some());
        // Actual verified read handle is retained across post-return/pre-commit.
        let path = source.lock().unwrap().path.clone();
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        publication.commit(|stamp, image| {
            assert_eq!(stamp.track_id, track(1));
            assert_eq!(image.to_rgba8().unwrap().as_bytes()[0], epoch as u8);
            assert!(worker.mailbox.state.lock().unwrap().decision.is_some());
            assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        });
        assert!(worker.mailbox.state.lock().unwrap().decision.is_none());
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
        assert!(pool.usage().slots <= 9);
        assert_eq!(pool.usage().active, 1);
    }
    let usage = pool.usage();
    assert!(usage.reuses > 128);
    println!("same-track source replacement: {usage:?}");
    assert!(pool.try_shutdown());
    assert_eq!(worker.shutdown().usage.retained, 0);
}

#[test]
fn maximum_visible_working_set_uses_physical_sampling_admission_with_shared_byte_bound() {
    struct Sources(Vec<IdentifiedSource>);
    impl SourceAuthority for Sources {
        fn resolve(
            &mut self,
            stamp: DemandStamp,
            cancel: &kouphonic::worker::artwork_authority::Cancellation,
        ) -> AuthorityResult {
            let cancel = cancel.flag();
            let source = (|| -> Option<IdentifiedSource> {
                if cancel.load(Ordering::Acquire) {
                    return None;
                }
                self.0.get(stamp.track_id.get() as usize - 1).cloned()
            })();
            source.map_or(AuthorityResult::Stale, AuthorityResult::Current)
        }
    }
    let sb = crate::test_support::Sandbox::new("art-pool-max-working");
    let sources = (1..=240)
        .map(|i| fixture(sb.paths.root(), i, 96, 96))
        .collect();
    let worker = ArtworkWorker::start(Sources(sources)).unwrap();
    let edge = sampling_edge(256, 240).unwrap();
    assert!(edge < 256);
    assert!(edge >= 32);
    let mut d = demand(1);
    d.tracks = (1..=240).map(track).collect();
    d.edge = edge;
    let mut pool = UiImages::default();
    pool.set_visible(&d).unwrap();
    worker.demand(demand_for(&d)).unwrap();
    let mut held = Vec::new();
    for _ in 0..240 {
        let image = publish(&mut pool, &worker, complete(&worker, &d));
        assert_eq!((image.size().width, image.size().height), (edge, edge));
        held.push(image);
    }
    let usage = pool.usage();
    assert_eq!(usage.active, 240);
    assert_eq!(usage.slots, 240);
    assert_eq!(usage.allocations, 240);
    assert_eq!(usage.reuses, 0);
    assert!(!pool.try_shutdown());
    drop(held);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.usage.retained, 0);
    assert!(report.usage.high_retained <= artwork::RETAINED_BYTES);
    println!(
        "240 active images, physical edge256 admitted edge{edge}: {usage:?}; shared {:?}",
        report.usage
    );
}

struct SharedSources(Arc<Mutex<Vec<IdentifiedSource>>>);
impl SourceAuthority for SharedSources {
    fn resolve(
        &mut self,
        stamp: DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        let cancel = cancel.flag();
        let source = (|| -> Option<IdentifiedSource> {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            self.0
                .lock()
                .unwrap()
                .get(stamp.track_id.get() as usize - 1)
                .cloned()
        })();
        source.map_or(AuthorityResult::Stale, AuthorityResult::Current)
    }
}
fn full_demand(epoch: u64, edge: u32) -> Demand {
    let mut result = demand(epoch);
    result.tracks = (1..=240).map(track).collect();
    result.edge = edge;
    result
}
#[test]
fn full_active_same_ids_resample_then_source_replacement_eventually_progress() {
    let sb = crate::test_support::Sandbox::new("art-full-replacement");
    let sources = Arc::new(Mutex::new(
        (1..=240)
            .map(|i| fixture(sb.paths.root(), i, 96, 96))
            .collect(),
    ));
    let worker = ArtworkWorker::start(SharedSources(sources.clone())).unwrap();
    let mut pool = UiImages::default();
    let first = full_demand(1, sampling_edge(256, 240).unwrap());
    pool.set_visible(&first).unwrap();
    worker.demand(demand_for(&first)).unwrap();
    let mut cells = Vec::new();
    for _ in 0..240 {
        cells.push(Some(publish(&mut pool, &worker, complete(&worker, &first))));
    }
    assert_eq!(pool.usage().active, 240);
    assert_eq!(pool.usage().slots, 240);
    // Same IDs/revisions, only edge/epoch changes. Even every external clone is
    // already cleared: the old implementation still deadlocked at the slot cap.
    cells.clear();
    let second = full_demand(2, first.edge / 2);
    pool.set_visible(&second).unwrap();
    worker.demand(demand_for(&second)).unwrap();
    assert_eq!(pool.usage().active, 240);
    for _ in 0..240 {
        let image = publish(&mut pool, &worker, complete(&worker, &second));
        assert_eq!(
            (image.size().width, image.size().height),
            (second.edge, second.edge)
        );
        cells.push(Some(image));
        assert!(pool.usage().slots <= 240);
    }
    assert_eq!(pool.usage().active, 240);
    // Now retain the old displayed Images deliberately. Every same-ID fresh
    // source must expose a clear request and wait for that exact old owner.
    for index in 0..240 {
        sources.lock().unwrap()[index] = fixture(sb.paths.root(), 1001 + index as u64, 96, 96);
    }
    let third = full_demand(3, second.edge);
    pool.set_visible(&third).unwrap();
    worker.demand(demand_for(&third)).unwrap();
    for (index, cell) in cells.iter_mut().enumerate() {
        let ready = complete(&worker, &third);
        let stamp = ready.stamp();
        assert_eq!(stamp.track_id, track(index as i64 + 1));
        let old_address = cell
            .as_ref()
            .unwrap()
            .to_rgba8()
            .unwrap()
            .as_slice()
            .as_ptr() as usize;
        assert!(pool.offer(&worker, ready).ok().unwrap().is_none());
        assert_eq!(pool.retirement_request(), Some(stamp));
        assert_eq!(pool.usage().retiring, 1);
        let charged = pool.usage().bytes;
        for _ in 0..3 {
            assert!(pool.progress(&worker).is_none());
        }
        assert_eq!(pool.usage().bytes, charged);
        assert_eq!(
            cell.as_ref().unwrap().to_rgba8().unwrap().as_bytes()[0],
            (index + 1) as u8
        );
        drop(cell.take()); // actual cell/property retirement, not elapsed frames
        let publication = wait(|| pool.progress(&worker));
        assert_eq!(publication.stamp(), stamp);
        assert!(worker.mailbox.state.lock().unwrap().decision.is_some());
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&sources.lock().unwrap()[index].path)
                .is_err()
        );
        publication.commit(|_, image| {
            let pixels = image.to_rgba8().unwrap();
            assert_eq!(pixels.as_slice().as_ptr() as usize, old_address);
            assert_eq!(pixels.as_bytes()[0], (1001 + index) as u8);
            *cell = Some(image);
        });
        assert!(pool.retirement_request().is_none());
        assert_eq!(pool.usage().active, 240);
        assert_eq!(pool.usage().slots, 240);
    }
    let usage = pool.usage();
    assert_eq!(usage.reuses, 240);
    assert_eq!(usage.high_slots, 240);
    assert!(!pool.try_shutdown());
    drop(cells);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.usage.retained, 0);
    assert_eq!(report.usage.jobs, 0);
    assert!(report.usage.high_retained <= artwork::RETAINED_BYTES);
    println!(
        "240 active same-ID resample/source replacement: {usage:?}; shared {:?}",
        report.usage
    );
}
#[test]
fn shrink_240_to_one_cache_hit_enforces_warm_cap_and_keeps_retiring_charged() {
    let sb = crate::test_support::Sandbox::new("art-warm-cap");
    let sources = Arc::new(Mutex::new(
        (1..=240)
            .map(|i| fixture(sb.paths.root(), i, 4, 2))
            .collect(),
    ));
    let worker = ArtworkWorker::start(SharedSources(sources)).unwrap();
    let mut pool = UiImages::default();
    let full = full_demand(1, 256);
    pool.set_visible(&full).unwrap();
    worker.demand(demand_for(&full)).unwrap();
    let mut held = Vec::new();
    for _ in 0..240 {
        held.push(publish(&mut pool, &worker, complete(&worker, &full)));
    }
    let before = pool.usage();
    assert_eq!(before.active, 240);
    let mut one = demand(2);
    one.tracks = vec![track(1)];
    pool.set_visible(&one).unwrap();
    let shrinking = pool.usage();
    assert_eq!(shrinking.active, 1);
    assert_eq!(shrinking.warm, MAX_WARM);
    assert_eq!(shrinking.retiring, MAX_UI_IMAGES - 1 - MAX_WARM);
    assert_eq!(shrinking.bytes, before.bytes);
    worker.demand(demand_for(&one)).unwrap();
    let hit = publish(&mut pool, &worker, complete(&worker, &one));
    assert_eq!(pool.usage().warm, MAX_WARM);
    assert_eq!(pool.usage().retiring, MAX_UI_IMAGES - 1 - MAX_WARM);
    held.truncate(1);
    pool.sweep();
    let settled = pool.usage();
    assert_eq!(settled.slots, 9);
    assert_eq!(settled.active, 1);
    assert_eq!(settled.warm, MAX_WARM);
    assert_eq!(settled.retiring, 0);
    assert_eq!(
        settled.bytes,
        9 * slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(4, 2).unwrap()
    );
    drop((hit, held));
    assert!(pool.try_shutdown());
    assert_eq!(worker.shutdown().usage.retained, 0);
    println!("240->1 warm cap: before={before:?}; held={shrinking:?}; settled={settled:?}");
}
#[test]
fn replacement_does_not_retire_another_tracks_shared_representation() {
    let sb = crate::test_support::Sandbox::new("art-shared-replacement");
    let original = fixture(sb.paths.root(), 1, 4, 2);
    let sources = Arc::new(Mutex::new(vec![original.clone(), original]));
    let worker = ArtworkWorker::start(SharedSources(sources.clone())).unwrap();
    let mut pool = UiImages::default();
    let mut first = demand(1);
    first.tracks = vec![track(1), track(2)];
    pool.set_visible(&first).unwrap();
    worker.demand(demand_for(&first)).unwrap();
    let old_first = publish(&mut pool, &worker, complete(&worker, &first));
    let old_second = publish(&mut pool, &worker, complete(&worker, &first));
    assert_eq!(pool.usage().active, 1);
    assert_eq!(pool.slots[0].tracks.len(), 2);
    sources.lock().unwrap()[0] = fixture(sb.paths.root(), 3, 4, 2);
    let mut next = demand(2);
    next.tracks = first.tracks.clone();
    pool.set_visible(&next).unwrap();
    worker.demand(demand_for(&next)).unwrap();
    let new = publish(&mut pool, &worker, complete(&worker, &next));
    assert_eq!(pool.usage().active, 2);
    assert_eq!(pool.usage().retiring, 0);
    assert!(
        pool.slots
            .iter()
            .any(|s| s.tracks == vec![track(2)] && s.state == SlotState::Active)
    );
    assert_eq!(old_second.to_rgba8().unwrap().as_bytes()[0], 1);
    assert_eq!(new.to_rgba8().unwrap().as_bytes()[0], 3);
    drop((old_first, old_second, new));
    assert!(pool.try_shutdown());
    assert_eq!(worker.shutdown().usage.retained, 0);
}

// GPL-3.0-only. Append to the isolated existing artwork_pool module only.
struct MediaDistinctSources {
    sources: Arc<Mutex<Vec<IdentifiedSource>>>,
    resolves: Arc<std::sync::atomic::AtomicUsize>,
}
impl SourceAuthority for MediaDistinctSources {
    fn resolve(
        &mut self,
        stamp: DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        if cancel.flag().load(Ordering::Acquire) {
            return AuthorityResult::Cancelled;
        }
        self.resolves.fetch_add(1, Ordering::AcqRel);
        self.sources
            .lock()
            .unwrap()
            .get(stamp.track_id.get() as usize - 1)
            .cloned()
            .map_or(AuthorityResult::Unavailable, AuthorityResult::Current)
    }
}
fn media_demand(count: usize, epoch: u64, edge: u32) -> Demand {
    let mut d = demand(epoch);
    d.tracks = (1..=count).map(|i| track(i as i64)).collect();
    d.edge = edge;
    d
}
#[test]
fn table_revision_retained_129_240_overlap_revalidates_without_extraction() {
    for count in [129, 240] {
        let sb = crate::test_support::Sandbox::new(&format!("table-retained-{count}"));
        let sources = Arc::new(Mutex::new(
            (1..=count + 1)
                .map(|i| fixture(sb.paths.root(), i as u64, 16, 8))
                .collect(),
        ));
        let resolves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker = ArtworkWorker::start(MediaDistinctSources {
            sources,
            resolves: resolves.clone(),
        })
        .unwrap();
        let mut pool = UiImages::default();
        let first = media_demand(count, 1, 32);
        pool.set_visible(&first).unwrap();
        worker.demand(media_demand(count, 1, 32)).unwrap();
        let mut images = Vec::new();
        for _ in 0..count {
            images.push(publish(&mut pool, &worker, complete(&worker, &first)));
        }
        let prior_resolves = resolves.load(Ordering::Acquire);
        drop(images.remove(0));
        let second = Demand {
            view: ViewStamp {
                demand_epoch: 2,
                ..first.view
            },
            tracks: (2..=count + 1).map(|i| track(i as i64)).collect(),
            edge: 32,
        };
        pool.set_visible(&second).unwrap();
        let handle = worker
            .demand_reusing(
                Demand {
                    view: second.view,
                    tracks: second.tracks.clone(),
                    edge: 32,
                },
                Some(&pool),
            )
            .unwrap();
        for i in 0..count {
            let image = publish(&mut pool, &worker, complete(&worker, &second));
            if i < count - 1 {
                assert_eq!(image, images[i], "overlap lost original image identity");
            } else {
                images.push(image);
            }
        }
        assert!(resolves.load(Ordering::Acquire) >= prior_resolves + 2 * count);
        drop(handle);
        drop(images);
        assert!(pool.try_shutdown());
        let report = worker.shutdown();
        assert_eq!(report.extractions, (count + 1) as u64);
        assert_eq!(report.usage.retained, 0);
        assert_eq!(report.usage.jobs, 0);
        assert!(report.usage.high_retained <= artwork::RETAINED_BYTES);
    }
}
#[test]
fn table_revision_three_real_demand_holders_refuse_fourth_and_release() {
    let sb = crate::test_support::Sandbox::new("table-demand-arena");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 8, 4)));
    let worker = ArtworkWorker::start(Authority(source)).unwrap();
    let first = worker.demand_reusing(demand(1), None).unwrap();
    let second = worker.demand_reusing(demand(2), None).unwrap();
    let third = worker.demand_reusing(demand(3), None).unwrap();
    assert!(
        !Arc::ptr_eq(&first, &second)
            && !Arc::ptr_eq(&second, &third)
            && !Arc::ptr_eq(&first, &third)
    );
    assert!(worker.demand_reusing(demand(4), None).is_err());
    let completion = wait(|| worker.poll(third.view));
    assert_eq!(completion.stamp().demand_epoch, 3);
    drop(completion);
    drop(first);
    drop(second);
    drop(third);
    worker.retire();
    let report = worker.shutdown();
    assert_eq!(report.usage.retained, 0);
    assert_eq!(report.usage.jobs, 0);
}
#[test]
fn scrolling_only_requests_images_that_are_not_already_published() {
    let sb = crate::test_support::Sandbox::new("table-scroll-artwork");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 32, 16)));
    let worker = ArtworkWorker::start(Authority(source)).unwrap();
    let mut pool = UiImages::default();
    let first = demand(1);
    pool.set_visible(&first).unwrap();
    worker.demand(demand_for(&first)).unwrap();
    let image = publish(&mut pool, &worker, complete(&worker, &first));

    let mut card = demand(1);
    card.view.table_scope = 0;
    worker.demand(demand_for(&card)).unwrap();
    let held = complete(&worker, &card);
    let mut scrolled = demand(2);
    scrolled.tracks = vec![track(1), track(2)];
    let payload = worker.demand_visible(demand_for(&scrolled), Some(&pool), |id| id == track(1)).unwrap();
    pool.set_visible_payload(&payload);
    card.view.demand_epoch = 2;
    worker.demand(demand_for(&card)).unwrap();
    drop(held);
    let completion = wait(|| worker.poll(scrolled.view).or_else(|| worker.poll(card.view)));
    assert_eq!(completion.stamp().table_scope, scrolled.view.table_scope);
    assert_eq!(completion.stamp().track_id, track(2));
    drop(completion);
    drop(payload);
    drop(image);
    assert!(pool.try_shutdown());
    worker.shutdown();
}

#[test]
fn table_revision_edge_change_same_pixels_promotes_only_validated_ticket() {
    let sb = crate::test_support::Sandbox::new("table-edge-ticket");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 4, 2)));
    let path = source.lock().unwrap().path.clone();
    let worker = ArtworkWorker::start(Authority(source)).unwrap();
    let mut pool = UiImages::default();
    let mut first = demand(1);
    first.edge = 32;
    pool.set_visible(&first).unwrap();
    worker.demand(demand_for(&first)).unwrap();
    let image = publish(&mut pool, &worker, complete(&worker, &first));
    let mut second = demand_for(&first);
    second.view.demand_epoch = 2;
    second.edge = 64;
    pool.set_visible(&second).unwrap();
    let second_handle = worker
        .demand_reusing(demand_for(&second), Some(&pool))
        .unwrap();
    let refreshed = publish(&mut pool, &worker, complete(&worker, &second));
    assert_eq!(refreshed, image);
    let mut third = demand_for(&second);
    third.view.demand_epoch = 3;
    pool.set_visible(&third).unwrap();
    let third_handle = worker
        .demand_reusing(demand_for(&third), Some(&pool))
        .unwrap();
    let ready = complete(&worker, &third);
    assert!(matches!(&ready, Completion::Reuse { .. }));
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    let reused = publish(&mut pool, &worker, ready);
    assert_eq!(reused, image);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
    drop(second_handle);
    drop(third_handle);
    drop(image);
    drop(refreshed);
    drop(reused);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.extractions, 2);
    assert_eq!(report.usage.retained, 0);
}
#[test]
fn table_revision_reuse_ticket_requires_original_budget_edge_and_incarnation() {
    let sb = crate::test_support::Sandbox::new("table-ticket-provenance");
    let source = fixture(sb.paths.root(), 1, 16, 8);
    let mut core = artwork::Core::new();
    let d = media_demand(1, 1, 32);
    let stamp = d.view.track(track(1));
    let cancel = AtomicBool::new(false);
    let image = core
        .load(
            artwork::Request {
                stamp,
                source: source.clone(),
                edge: 32,
            },
            &cancel,
        )
        .unwrap();
    let ticket = core.issue_reuse(&image).unwrap();
    let mut foreign = artwork::Core::new();
    assert!(matches!(
        foreign.pin_reuse(&ticket, stamp, &source, 32, &cancel),
        Err(LoadError::Stale)
    ));
    assert!(matches!(
        core.pin_reuse(&ticket, stamp, &source, 31, &cancel),
        Err(LoadError::Stale)
    ));
    assert!(matches!(
        core.pin_reuse(
            &ticket,
            DemandStamp {
                content_revision: 2,
                ..stamp
            },
            &source,
            32,
            &cancel
        ),
        Err(LoadError::Stale)
    ));
    let pin = core
        .pin_reuse(
            &ticket,
            DemandStamp {
                demand_epoch: 2,
                ..stamp
            },
            &source,
            32,
            &cancel,
        )
        .unwrap();
    drop(pin);
    drop(ticket);
    drop(image);
    core.clear();
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn media_artwork_complete_distinct_128_129_240_and_admission_bounds() {
    assert_eq!((MAX_VISIBLE, MAX_UI_IMAGES), (240, 240));
    let sb = crate::test_support::Sandbox::new("media-distinct-boundary");
    let sources: Vec<_> = (1..=240)
        .map(|i| fixture(sb.paths.root(), i, 96, 96))
        .collect();
    let distinct: HashSet<_> = sources.iter().map(|s| s.path_key.clone()).collect();
    assert_eq!(
        distinct.len(),
        240,
        "distinct actual filesystem objects required"
    );
    for count in [128, 129, 240] {
        let edge = sampling_edge(256, count).unwrap();
        let bytes = |e: u32| {
            ((e as usize).pow(2) * 4
                + slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(e, e)
                    .unwrap()
                + 1536
                + artwork::reuse_ticket_charge())
                * (count + 8)
                + arena_charge()
                + 512
        };
        let table_budget = artwork::RETAINED_BYTES;
        assert!(bytes(edge) <= table_budget);
        assert!(bytes(edge + 1) > table_budget);
        let resolves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker = ArtworkWorker::start(MediaDistinctSources {
            sources: Arc::new(Mutex::new(sources.clone())),
            resolves: resolves.clone(),
        })
        .unwrap();
        let mut pool = UiImages::default();
        let d = media_demand(count, 1, edge);
        pool.set_visible(&d).unwrap();
        worker.demand(demand_for(&d)).unwrap();
        let mut images = Vec::new();
        let mut received = HashSet::new();
        for _ in 0..count {
            let ready = complete(&worker, &d);
            let stamp = ready.stamp();
            assert!(received.insert(stamp.track_id.get()));
            let image = publish(&mut pool, &worker, ready);
            let pixels = image.to_rgba8().unwrap();
            assert_eq!((pixels.width(), pixels.height()), (edge, edge));
            let index = stamp.track_id.get() as u64;
            assert_eq!(
                &pixels.as_bytes()[..4],
                &[index as u8, (index >> 8) as u8, 71, 255]
            );
            images.push(image);
        }
        assert_eq!(received.len(), count);
        assert_eq!(pool.usage().active, count);
        assert_eq!(pool.usage().slots, count);
        assert_eq!(resolves.load(Ordering::Acquire), count * 2);
        for _ in 0..20 {
            pool.sweep();
            assert!(worker.poll(d.view).is_none());
            assert!(pool.progress(&worker).is_none());
        }
        assert_eq!(
            resolves.load(Ordering::Acquire),
            count * 2,
            "settled polls must not perform source work"
        );
        drop(images);
        assert!(pool.try_shutdown());
        let report = worker.shutdown();
        assert_eq!(report.extractions, count as u64);
        assert_eq!(report.usage.retained, 0);
        assert_eq!(report.usage.jobs, 0);
        assert!(report.usage.high_retained <= artwork::RETAINED_BYTES);
        println!(
            "distinct count={count} edge={edge} actual_UI_bytes={} resolves={} extractions={} usage={:?}",
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(edge, edge)
                .unwrap(),
            count * 2,
            report.extractions,
            report.usage
        );
    }
    let worker = ArtworkWorker::start(MediaDistinctSources {
        sources: Arc::new(Mutex::new(sources)),
        resolves: Arc::default(),
    })
    .unwrap();
    let mut pool = UiImages::default();
    let invalid = media_demand(241, 1, 1);
    assert!(worker.demand(demand_for(&invalid)).is_err());
    assert!(pool.set_visible(&invalid).is_err());
    let mut capacity = media_demand(240, 2, 1);
    capacity.tracks.reserve_exact(1);
    assert!(capacity.tracks.capacity() > 240);
    assert!(!capacity.valid());
    assert!(worker.demand(capacity).is_err());
    let mut duplicate = media_demand(240, 3, 1);
    duplicate.tracks[239] = duplicate.tracks[0];
    assert!(!duplicate.valid());
    assert!(sampling_edge(32, 241).is_none());
    assert!(pool.try_shutdown());
    assert_eq!(worker.shutdown().extractions, 0);
}
#[test]
fn media_artwork_240_held_renderer_edge_source_change_and_stale_epoch() {
    let sb = crate::test_support::Sandbox::new("media-240-held-renderer");
    let sources = Arc::new(Mutex::new(
        (1..=240)
            .map(|i| fixture(sb.paths.root(), i, 64, 64))
            .collect::<Vec<_>>(),
    ));
    let resolves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let worker = ArtworkWorker::start(MediaDistinctSources {
        sources: sources.clone(),
        resolves: resolves.clone(),
    })
    .unwrap();
    let mut pool = UiImages::default();
    let old = media_demand(240, 1, 63);
    pool.set_visible(&old).unwrap();
    worker.demand(demand_for(&old)).unwrap();
    let mut images = Vec::new();
    for _ in 0..240 {
        images.push(publish(&mut pool, &worker, complete(&worker, &old)));
    }
    let scene = images[239].to_rgba8().unwrap();
    *sources.lock().unwrap() = (241..=480)
        .map(|i| fixture(sb.paths.root(), i, 64, 64))
        .collect();
    let next = media_demand(240, 2, 32);
    pool.set_visible(&next).unwrap();
    worker.demand(demand_for(&next)).unwrap();
    let stale = complete(&worker, &next);
    let current = media_demand(240, 3, 32);
    pool.set_visible(&current).unwrap();
    worker.demand(demand_for(&current)).unwrap();
    assert!(pool.offer(&worker, stale).ok().unwrap().is_none());
    let ready = complete(&worker, &current);
    assert!(pool.offer(&worker, ready).ok().unwrap().is_none());
    for _ in 0..20 {
        assert!(pool.progress(&worker).is_none());
    }
    assert_eq!(pool.usage().slots, 240);
    assert_eq!(scene.as_bytes()[0], 240);
    drop(images);
    let first = wait(|| pool.progress(&worker)).commit(|_, image| image);
    assert_eq!(first.size().width, 32);
    assert_eq!(scene.as_bytes()[0], 240);
    let mut fresh = vec![first];
    for _ in 1..239 {
        fresh.push(publish(&mut pool, &worker, complete(&worker, &current)));
    }
    let last = complete(&worker, &current);
    assert!(pool.offer(&worker, last).ok().unwrap().is_none());
    for _ in 0..20 {
        assert!(pool.progress(&worker).is_none());
    }
    drop(scene);
    fresh.push(wait(|| pool.progress(&worker)).commit(|_, image| image));
    assert_eq!(pool.usage().active, 240);
    assert_eq!(pool.usage().slots, 240);
    for image in &fresh {
        let px = image.to_rgba8().unwrap();
        assert_eq!(px.as_bytes()[2], 71);
        assert_eq!(px.width(), 32);
    }
    drop(fresh);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.usage.retained, 0);
    assert_eq!(report.usage.jobs, 0);
    assert!(report.extractions <= 481, "no per-poll extraction loop");
    println!(
        "held distinct sources/edge/epoch transition: extractions={} usage={:?}",
        report.extractions, report.usage
    );
}

#[test]
fn artwork_card_and_table_same_track_have_independent_retirement_and_one_ticket_namespace() {
    let sb=crate::test_support::Sandbox::new("artwork-card-table-owner");
    let source=Arc::new(Mutex::new(fixture(sb.paths.root(),1,512,512)));
    let worker=ArtworkWorker::start(Authority(source.clone())).unwrap();
    let mut table=UiImages::default();let mut card=UiImages::default();
    let mut td=demand(1);td.tracks=vec![track(1)];
    table.set_visible(&td).unwrap();worker.demand(demand_for(&td)).unwrap();
    let table_image=publish(&mut table,&worker,complete(&worker,&td));
    let table_ticket=table.ticket(track(1),td.view,td.edge).unwrap().id();
    let mut cd=demand(1);cd.view.table_scope=0;cd.tracks=vec![track(1)];cd.edge=512;
    card.set_visible(&cd).unwrap();worker.demand(demand_for(&cd)).unwrap();
    // Retiring/rebinding the table must not cancel the queued card demand.
    worker.retire();
    let card_image=publish(&mut card,&worker,complete(&worker,&cd));
    assert_eq!(card_image.size().width,512);assert_eq!(table_image.size().width,256);
    assert_ne!(table_ticket,card.ticket(track(1),cd.view,cd.edge).unwrap().id());
    card.retire();assert_eq!(table.usage().active,1);
    assert_eq!(card.usage().retiring,1);
    drop(card_image);card.sweep();assert!(card.try_shutdown());
    drop(table_image);table.retire();assert!(table.try_shutdown());
    let usage=worker.shutdown().usage;assert_eq!(usage.jobs,0);assert_eq!(usage.retained,0);
}

#[test]
fn artwork_table_continuation_progresses_under_repeated_card_replacement() {
    let sb=crate::test_support::Sandbox::new("artwork-lane-fairness");
    let source=Arc::new(Mutex::new(fixture(sb.paths.root(),1,8,4)));
    let worker=ArtworkWorker::start(Authority(source)).unwrap();
    let mut card=demand(1);card.view.table_scope=0;card.tracks=vec![track(1)];card.edge=512;
    worker.demand(demand_for(&card)).unwrap();
    // Hold the real card decision while installing both successor demands.
    let mut held=Some(complete(&worker,&card));
    let mut table=demand(1);table.tracks=vec![track(1),track(2),track(3)];
    worker.demand(demand_for(&table)).unwrap();
    let mut seen=HashSet::new();
    for epoch in 2..=14 {
        card.view.demand_epoch=epoch;
        worker.demand(demand_for(&card)).unwrap();
        drop(held.take());
        let completion=wait(|| worker.poll(table.view).or_else(||worker.poll(card.view)));
        if completion.stamp().table_scope != 0 {seen.insert(completion.stamp().track_id);}
        held=Some(completion);
        if seen.len()==3 {break;}
    }
    assert_eq!(seen.len(),3,"a new card cannot repeatedly restart table row zero");
    drop(held);
    let report=worker.shutdown();assert_eq!(report.usage.retained,0);assert_eq!(report.usage.jobs,0);
}

#[test]
fn artwork_sampling_uses_only_actual_card_headroom() {
    let plain=sampling_edge(256,240).unwrap();
    let pending=sampling_edge_retiring(256,240,0,2*512*512*4+4096).unwrap();
    let small=sampling_edge_retiring(256,240,0,2*4*2*4+4096).unwrap();
    assert!(pending<small && small<=plain);
    assert_eq!(sampling_edge_retiring(256,240,0,0),Some(plain));
}

#[test]
fn retired_artwork_lanes_release_cache_and_unused_tickets_before_renderer_release() {
    let sb = crate::test_support::Sandbox::new("artwork-idle-cache");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 256, 256)));
    let worker = ArtworkWorker::start(Authority(source)).unwrap();
    let mut pool = UiImages::default();
    let first = demand(1);
    pool.set_visible(&first).unwrap();
    worker.demand(demand_for(&first)).unwrap();
    let completion = complete(&worker, &first);
    let thumbnail = match &completion {
        Completion::Ready { image, .. } => match &image.outcome {
            Outcome::Image(image) => Arc::downgrade(image),
            _ => panic!("generated cover must decode"),
        },
        _ => panic!("expected original image"),
    };
    let renderer = publish(&mut pool, &worker, completion);
    let mut next = demand(2);
    next.tracks = first.tracks.clone();
    pool.set_visible(&next).unwrap();
    let payload = worker.demand_reusing(demand_for(&next), Some(&pool)).unwrap();
    assert!(payload.tickets[0].is_some());
    drop(complete(&worker, &next));
    drop(payload);

    // Match hidden-window ordering: drop presentation demand before retiring
    // both worker lanes, retaining a real external renderer image throughout.
    pool.retire();
    worker.retire();
    worker.retire_card();
    wait(|| thumbnail.upgrade().is_none().then_some(()));
    wait(|| {
        worker.arena.lock().unwrap().as_ref().unwrap().slots.iter()
            .all(|slot| slot.tickets.iter().all(Option::is_none)).then_some(())
    });
    assert_eq!(pool.usage().retiring, 1);
    assert!(pool.usage().bytes > 256 * 256 * 4);
    assert_eq!(&renderer.to_rgba8().unwrap().as_bytes()[..4], &[1, 0, 71, 255]);
    assert!(!pool.try_shutdown());
    drop(renderer);
    pool.sweep();
    assert!(pool.try_shutdown());

    let mut restored = demand(3);
    restored.tracks = first.tracks.clone();
    pool.set_visible(&restored).unwrap();
    worker.demand(demand_for(&restored)).unwrap();
    let image = publish(&mut pool, &worker, complete(&worker, &restored));
    assert_eq!(&image.to_rgba8().unwrap().as_bytes()[..4], &[1, 0, 71, 255]);
    drop(image);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.extractions, 2, "restore obtains a freshly validated image");
    assert_eq!(report.usage.jobs, 0);
    assert_eq!(report.usage.retained, 0);
}

#[test]
fn retiring_table_keeps_the_active_card_renderer_reusable() {
    let sb = crate::test_support::Sandbox::new("artwork-live-card-cache");
    let source = Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 8, 4)));
    let worker = ArtworkWorker::start(Authority(source)).unwrap();
    let table = demand(1);
    worker.demand(demand_for(&table)).unwrap();
    drop(complete(&worker, &table));
    let mut card = demand(1);
    card.view.table_scope = 0;
    card.edge = 512;
    let mut pool = UiImages::default();
    pool.set_visible(&card).unwrap();
    worker.demand(demand_for(&card)).unwrap();
    let renderer = publish(&mut pool, &worker, complete(&worker, &card));
    worker.retire();
    card.view.demand_epoch = 2;
    let payload = worker.demand_reusing(demand_for(&card), Some(&pool)).unwrap();
    pool.set_visible_payload(&payload);
    let completion = complete(&worker, &card);
    assert!(matches!(&completion, Completion::Reuse { .. }));
    assert_eq!(publish(&mut pool, &worker, completion), renderer);
    drop(payload);
    drop(renderer);
    assert!(pool.try_shutdown());
    let report = worker.shutdown();
    assert_eq!(report.extractions, 2);
    assert_eq!(report.usage.retained, 0);
}

#[test]
fn ui_adoption_retires_old_demand_after_worker_observes_generation() {
    use std::sync::atomic::AtomicU64;
    struct GenerationAuthority(Authority, Arc<AtomicU64>);
    impl SourceAuthority for GenerationAuthority {
        fn resolve(&mut self, stamp: DemandStamp, cancel: &Cancellation) -> AuthorityResult {
            self.0.resolve(stamp, cancel)
        }
        fn fill_control(&self) -> Option<Arc<artwork::background::Control>> {
            Some(Arc::default())
        }
        fn fill_environment(&self) -> (u64, u64) {
            (self.1.load(Ordering::Acquire), 1)
        }
    }
    let sb = crate::test_support::Sandbox::new("artwork-generation-adoption");
    let source = Authority(Arc::new(Mutex::new(fixture(sb.paths.root(), 1, 8, 4))));
    let generation = Arc::new(AtomicU64::new(0));
    let worker = ArtworkWorker::start(GenerationAuthority(source, generation.clone())).unwrap();
    let old = demand(1);
    worker.demand(demand_for(&old)).unwrap();
    wait(|| worker.has_result().then_some(()));
    generation.store(1, Ordering::Release);
    worker.refresh_cache_size();
    wait(|| (worker.mailbox.state.lock().unwrap().generation == 1).then_some(()));
    worker.generation(1);
    assert!(worker.poll(old.view).is_none());
    assert_eq!(worker.shutdown().usage.jobs, 0);
}

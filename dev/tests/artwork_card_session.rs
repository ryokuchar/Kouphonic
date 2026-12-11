//! Original worker/Slint CPU owners, generated cover and supplied display snapshot.
#[path = "artwork_card_capacity.rs"]
mod capacity;
use super::super::library_intent::table_artwork::{AuthorityResult, SourceAuthority};
use super::*;
use kouphonic::{
    application::{ApplicationSnapshot, ApplicationState},
    import_source::IdentifiedSource,
    metadata::artwork::{DemandStamp, DisplayTarget, SourceObservation},
    query::TrackId,
};
struct Art(IdentifiedSource);
impl SourceAuthority for Art {
    fn resolve(
        &mut self,
        _: DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        if cancel.flag().load(std::sync::atomic::Ordering::Acquire) {
            AuthorityResult::Cancelled
        } else {
            AuthorityResult::Current(self.0.clone())
        }
    }
}
fn until(mut f: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    while !f() {
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        std::thread::yield_now();
    }
}
#[test]
fn artwork_resolution_changes_fence_old_demand_and_keep_real_renderer_charges() {
    use image::ImageEncoder;
    let root = kouphonic::test_support::Sandbox::new("artwork-resolution-session");
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &[19, 41, 83, 255].repeat(1200 * 1200), 1200, 1200,
        image::ExtendedColorType::Rgba8,
    ).unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes()); picture.extend(b"image/png"); picture.extend(0u32.to_be_bytes());
    for v in [1200, 1200, 32, 0, png.len() as u32] { picture.extend(v.to_be_bytes()); }
    picture.extend(png);
    let mut bytes = b"fLaC".to_vec(); bytes.extend([0, 0, 0, 34]); bytes.extend([0; 34]);
    bytes.push(134); bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]); bytes.extend(picture);
    let path = root.paths.root().join("generated.flac"); std::fs::write(&path, bytes).unwrap();
    let source = kouphonic::import_source::identify(&path).unwrap();
    let view = super::super::tests::isolated_component();
    let table = Binding::default();
    let mut session = Session { worker: Some(ArtworkWorker::start(Art(source.clone())).unwrap()), ..Default::default() };
    let snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        artwork_target: Some(Arc::new(DisplayTarget {
            track: TrackId::new(1).unwrap(), source: SourceObservation::from_source(&source), database: 1, incarnation: 1,
        })), ..Default::default()
    };
    session.current(&view, &table, &snapshot);
    let old = session.card_demand.as_ref().unwrap().clone();
    // The original default-edge result may already be waiting in the worker.
    view.set_artwork_card_edge(128);
    session.current(&view, &table, &snapshot);
    assert_ne!(session.card_demand.as_ref().unwrap().view, old.view);
    drop(old);
    until(|| {
        session.tick(&view, &table);
        let width = view.get_current_artwork().size().width;
        assert!(width <= 128, "retired default-edge completion cannot publish");
        width == 128
    });
    assert_eq!(view.get_current_artwork().size().height, 128);
    let held = view.get_current_artwork();
    view.set_artwork_card_edge(1024);
    session.current(&view, &table, &snapshot);
    let edge = session.card_demand.as_ref().unwrap().edge;
    assert_eq!(edge, 1024);
    until(|| { session.tick(&view, &table); view.get_current_artwork().size().width == edge });
    assert_eq!(view.get_current_artwork().size().height, 1024);
    assert!(session.card_pool.retiring_bytes() > 0, "old held pixels remain charged");
    session.set_window_active(&view, &table, false);
    session.begin_close().unwrap(); until(|| session.poll_join().unwrap());
    assert!(!session.finish_renderer_retirement());
    drop(held); drop(view);
    assert!(session.finish_renderer_retirement());
    let usage = session.shutdown.as_ref().unwrap().usage;
    assert_eq!(usage.jobs, 0);
    assert!(usage.high_retained <= kouphonic::metadata::artwork::RETAINED_BYTES);
}
#[test]
fn artwork_card_1024_falls_back_under_held_renderer_pressure_then_recovers_full_quality() {
    fn square(root: &std::path::Path, color: u8) -> IdentifiedSource {
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(
            &[color, 41, 83, 255].repeat(1200 * 1200), 1200, 1200,
            image::ExtendedColorType::Rgba8,
        ).unwrap();
        let mut picture = 3u32.to_be_bytes().to_vec();
        picture.extend(9u32.to_be_bytes()); picture.extend(b"image/png"); picture.extend(0u32.to_be_bytes());
        for v in [1200, 1200, 32, 0, png.len() as u32] { picture.extend(v.to_be_bytes()); }
        picture.extend(png);
        let mut bytes = b"fLaC".to_vec(); bytes.extend([0, 0, 0, 34]); bytes.extend([0; 34]);
        bytes.push(134); bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]); bytes.extend(picture);
        let path = root.join(format!("generated-{color}.flac")); std::fs::write(&path, bytes).unwrap();
        kouphonic::import_source::identify(&path).unwrap()
    }
    struct Changing(Arc<std::sync::Mutex<IdentifiedSource>>);
    impl SourceAuthority for Changing {
        fn resolve(&mut self, _: DemandStamp, cancel: &kouphonic::worker::artwork_authority::Cancellation) -> AuthorityResult {
            if cancel.flag().load(std::sync::atomic::Ordering::Acquire) { AuthorityResult::Cancelled }
            else { AuthorityResult::Current(self.0.lock().unwrap().clone()) }
        }
    }
    let root = kouphonic::test_support::Sandbox::new("artwork-1024-pressure");
    let first = square(root.paths.root(), 19);
    let second = square(root.paths.root(), 29);
    let source = Arc::new(std::sync::Mutex::new(first.clone()));
    let mut session = Session { worker: Some(ArtworkWorker::start(Changing(source.clone())).unwrap()), ..Default::default() };
    let view = super::super::tests::isolated_component();
    let table = Binding::default();
    let snapshot = |source: &IdentifiedSource, incarnation| ApplicationSnapshot {
        state: ApplicationState::Ready,
        artwork_target: Some(Arc::new(DisplayTarget {
            track: TrackId::new(1).unwrap(), source: SourceObservation::from_source(source), database: 1, incarnation,
        })), ..Default::default()
    };
    session.current(&view, &table, &snapshot(&first, 1));
    assert_eq!(session.card_demand.as_ref().unwrap().edge, 1024);
    until(|| { session.tick(&view, &table); view.get_current_artwork().size().width == 1024 });
    assert_eq!(view.get_current_artwork().size().height, 1024);
    let held = view.get_current_artwork();
    *source.lock().unwrap() = second.clone();
    session.current(&view, &table, &snapshot(&second, 2));
    until(|| {
        session.tick(&view, &table);
        let image = view.get_current_artwork();
        image.size().width > 0 && image.to_rgba8().unwrap().as_bytes()[0] == 29
    });
    let reduced = view.get_current_artwork().size().width;
    assert!((128..1024).contains(&reduced), "real retained renderer forces lower sampling: {reduced}");
    assert_eq!(view.get_current_artwork().size().height, reduced);
    assert!(session.card_pool.retiring_bytes() >= 1024 * 1024 * 4);
    assert_eq!(held.to_rgba8().unwrap().as_bytes()[0], 19);
    drop(held);
    until(|| { session.tick(&view, &table); view.get_current_artwork().size().width == 1024 });
    assert_eq!(view.get_current_artwork().size().height, 1024);
    assert_eq!(view.get_current_artwork().to_rgba8().unwrap().as_bytes()[0], 29);
    let final_renderer = view.get_current_artwork();
    session.set_window_active(&view, &table, false);
    session.begin_close().unwrap(); until(|| session.poll_join().unwrap());
    assert_eq!(session.shutdown.as_ref().unwrap().usage.jobs, 0);
    assert!(session.shutdown.as_ref().unwrap().usage.high_retained <= kouphonic::metadata::artwork::RETAINED_BYTES);
    assert!(!session.finish_renderer_retirement());
    drop(final_renderer); drop(view);
    assert!(session.finish_renderer_retirement());
}
#[test]
fn artwork_card_session_hidden_demand_selection_independence_and_last_renderer_release() {
    use image::ImageEncoder;
    let root = kouphonic::test_support::Sandbox::new("artwork-card-session");
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[19, 41, 83, 255].repeat(8),
            4,
            2,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes());
    picture.extend(b"image/png");
    picture.extend(0u32.to_be_bytes());
    for v in [4, 2, 32, 0, png.len() as u32] {
        picture.extend(v.to_be_bytes());
    }
    picture.extend(png);
    let mut bytes = b"fLaC".to_vec();
    bytes.extend([0, 0, 0, 34]);
    bytes.extend([0; 34]);
    bytes.push(134);
    bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]);
    bytes.extend(picture);
    let path = root.paths.root().join("generated.flac");
    std::fs::write(&path, bytes).unwrap();
    let source = kouphonic::import_source::identify(&path).unwrap();
    let view = super::super::tests::isolated_component();
    let table = Binding::default();
    let clock = kouphonic::metadata::artwork::Generation::default();
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Art(source.clone())).unwrap()),
        generation_clock: Some(clock.clone()),
        ..Default::default()
    };
    let mut snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        playing: Some(TrackId::new(1).unwrap()),
        artwork_target: Some(Arc::new(DisplayTarget {
            track: TrackId::new(1).unwrap(),
            source: SourceObservation::from_source(&source),
            database: 1,
            incarnation: 1,
        })),
        ..Default::default()
    };
    view.set_section(2);
    session.current(&view, &table, &snapshot);
    session.tick(&view, &table);
    assert!(
        session.card_demand.is_none(),
        "hidden Settings must not initiate decode"
    );
    assert_eq!(session.card_allowance, 0);
    view.set_section(0);
    session.current(&view, &table, &snapshot);
    until(|| {
        session.tick(&view, &table);
        view.get_current_artwork().size().width == 4
    });
    let retained = view.get_current_artwork();
    assert_eq!(
        retained.to_rgba8().unwrap().as_bytes(),
        [19, 41, 83, 255].repeat(8)
    );
    assert!(
        session.card_allowance < 65536,
        "known small art must not reserve a512px square"
    );
    let epoch = session.card_epoch;
    snapshot.selected = Some(TrackId::new(2).unwrap());
    snapshot.transport_epoch += 1;
    session.current(&view, &table, &snapshot);
    session.rebind(None);
    session.tick(&view, &table);
    assert_eq!(session.card_epoch, epoch);
    assert_eq!(view.get_current_artwork(), retained);
    Arc::make_mut(snapshot.artwork_target.as_mut().unwrap()).incarnation += 2;
    session.current(&view, &table, &snapshot);
    until(|| {
        session.tick(&view, &table);
        !session.card_retry
            && !session.card_pool.has_pending()
            && view.get_current_artwork() == retained
    });
    assert!(
        session.card_epoch > epoch,
        "a missed A->B->A display changes publication currency"
    );
    assert_eq!(
        view.get_current_artwork(),
        retained,
        "equal source pixels remain reusable"
    );
    clock.advance();
    session.current(&view, &table, &snapshot);
    session.tick(&view, &table);
    assert_eq!(view.get_current_artwork().size().width, 0);
    assert!(
        session.card_demand.is_none(),
        "lagging snapshots cannot reissue old pixels"
    );
    snapshot.artwork_generation = 1;
    session.current(&view, &table, &snapshot);
    assert_eq!(view.get_current_artwork().size().width, 0);
    until(|| {
        session.tick(&view, &table);
        view.get_current_artwork().size().width == 4
    });
    let epoch = session.card_epoch;
    view.set_artwork_card_edge(128);
    session.current(&view, &table, &snapshot);
    assert_eq!(session.card_preferences.maximum_edge, 128);
    assert!(session.card_epoch > epoch);
    assert_eq!(session.card_demand.as_ref().unwrap().edge, 128);
    until(|| {
        session.tick(&view, &table);
        view.get_current_artwork().size().width == 4
    });
    view.set_current_artwork(Default::default());
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    assert!(
        !session.finish_renderer_retirement(),
        "held original renderer pixels remain charged"
    );
    drop(retained);
    drop(view);
    assert!(session.finish_renderer_retirement());
    assert_eq!(session.shutdown.as_ref().unwrap().usage.jobs, 0);
    assert_eq!(
        session.shutdown.as_ref().unwrap().extractions,
        3,
        "incarnation/seek reuse must not decode again; explicit reread and resolution changes must"
    );
}

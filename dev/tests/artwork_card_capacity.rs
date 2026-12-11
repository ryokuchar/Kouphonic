//! Full-budget progress with real held Slint pixel owners, not elapsed release.
use super::*;
use slint::{ComponentHandle, Model};
struct Changing(Arc<std::sync::Mutex<IdentifiedSource>>);
impl SourceAuthority for Changing {
    fn resolve(
        &mut self,
        _: DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        if cancel.flag().load(std::sync::atomic::Ordering::Acquire) {
            AuthorityResult::Cancelled
        } else {
            AuthorityResult::Current(self.0.lock().unwrap().clone())
        }
    }
}
fn cover(root: &std::path::Path, index: u8) -> IdentifiedSource {
    use image::ImageEncoder;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[index, 37, 73, 255].repeat(512 * 512),
            512,
            512,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut picture = 3u32.to_be_bytes().to_vec();
    picture.extend(9u32.to_be_bytes());
    picture.extend(b"image/png");
    picture.extend(0u32.to_be_bytes());
    for n in [512, 512, 32, 0, png.len() as u32] {
        picture.extend(n.to_be_bytes());
    }
    picture.extend(png);
    let mut bytes = b"fLaC".to_vec();
    bytes.extend([0, 0, 0, 34]);
    bytes.extend([0; 34]);
    bytes.push(134);
    bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]);
    bytes.extend(picture);
    let path = root.join(format!("{index}.flac"));
    std::fs::write(&path, bytes).unwrap();
    kouphonic::import_source::identify(&path).unwrap()
}

#[test]
fn successive_tracks_reuse_one_card_buffer_after_original_pixels_retire() {
    let root = kouphonic::test_support::Sandbox::new("card-buffer-replacement");
    let source = Arc::new(std::sync::Mutex::new(cover(root.paths.root(), 1)));
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Changing(source.clone())).unwrap()),
        ..Default::default()
    };
    let view = super::super::super::tests::isolated_component();
    let table = Binding::default();
    for index in 1..=10u8 {
        if index != 1 {
            *source.lock().unwrap() = cover(root.paths.root(), index);
        }
        let snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            artwork_target: Some(Arc::new(DisplayTarget {
                track: TrackId::new(index as i64).unwrap(),
                source: SourceObservation::from_source(&source.lock().unwrap()),
                database: 1,
                incarnation: index as u64,
            })),
            ..Default::default()
        };
        session.current(&view, &table, &snapshot);
        assert_eq!(view.get_current_artwork().size().width, 0);
        until(|| {
            session.tick(&view, &table);
            view.get_current_artwork().to_rgba8().is_some_and(|buffer| {
                buffer.width() == 512 && buffer.as_bytes()[0] == index
            })
        });
        assert_eq!(session.card_pool.usage().allocations, 1);
    }
    session.set_window_active(&view, &table, false);
    assert_eq!(session.card_pool.representations(), 0);
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    drop(view);
    assert!(session.finish_renderer_retirement());
}

#[test]
fn session_retirement_releases_demand_before_original_worker_sweeps_unused_tickets() {
    use crate::ui::library_intent::table_artwork::{Completion, ViewStamp};
    let root = kouphonic::test_support::Sandbox::new("artwork-retirement-order");
    let source = Arc::new(std::sync::Mutex::new(cover(root.paths.root(), 29)));
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Changing(source)).unwrap()),
        ..Default::default()
    };
    let view_stamp = ViewStamp {
        library_revision: 0,
        content_revision: 0,
        table_scope: 1,
        demand_epoch: 1,
    };
    let demand = |view| Demand {
        view,
        tracks: vec![TrackId::new(1).unwrap()],
        edge: 64,
    };
    let worker = session.worker.as_ref().unwrap();
    session.demand = Some(worker.demand_reusing(demand(view_stamp), None).unwrap());
    session.pool.set_visible_payload(session.demand.as_ref().unwrap());
    let mut completion = None;
    until(|| {
        completion = worker.poll(view_stamp);
        completion.is_some()
    });
    let mut publication = session.pool.offer(worker, completion.take().unwrap()).ok().unwrap();
    until(|| {
        if publication.is_none() {
            publication = session.pool.progress(worker);
        }
        publication.is_some()
    });
    let renderer = publication.unwrap().commit(|_, image| image);
    let next = ViewStamp { demand_epoch: 2, ..view_stamp };
    session.demand = Some(worker.demand_reusing(demand(next), Some(&session.pool)).unwrap());
    until(|| {
        completion = worker.poll(next);
        completion.is_some()
    });
    assert!(matches!(completion, Some(Completion::Reuse { .. })));
    drop(completion);

    // Force the worker's real cancellation/cleanup pass to precede retire's
    // return. With the old ordering, Session still holds the last external
    // demand Arc during that pass, then releases it without another wake.
    worker.synchronous_retirement_for_test();
    session.retire();
    let stale_tickets = session.worker.as_ref().unwrap().unused_tickets_for_test();
    let renderer_valid = renderer.to_rgba8().unwrap().as_bytes()[0] == 29;
    let still_charged = session.pool.retiring_bytes() > 0;
    drop(renderer);
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    let retired = session.finish_renderer_retirement();
    let usage = session.shutdown.as_ref().unwrap().usage;
    assert!(renderer_valid && still_charged && retired);
    assert_eq!(usage.jobs, 0);
    assert_eq!(usage.retained, 0);
    assert_eq!(stale_tickets, 0, "session demand must retire before the last worker wake");
}
#[test]
fn hidden_window_cancels_inflight_source_authority_without_joining_on_ui() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Held {
        entered: Arc<AtomicBool>,
        cancelled: Arc<AtomicBool>,
    }
    impl SourceAuthority for Held {
        fn resolve(
            &mut self,
            _: DemandStamp,
            cancel: &kouphonic::worker::artwork_authority::Cancellation,
        ) -> AuthorityResult {
            self.entered.store(true, Ordering::Release);
            while !cancel.flag().load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            self.cancelled.store(true, Ordering::Release);
            AuthorityResult::Cancelled
        }
    }
    let root = kouphonic::test_support::Sandbox::new("hidden-artwork-inflight");
    let source = cover(root.paths.root(), 23);
    let entered = Arc::new(AtomicBool::new(false));
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut session = Session {
        worker: Some(
            ArtworkWorker::start(Held {
                entered: entered.clone(),
                cancelled: cancelled.clone(),
            })
            .unwrap(),
        ),
        ..Default::default()
    };
    let view = super::super::super::tests::isolated_component();
    let table = Binding::default();
    let snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        artwork_target: Some(Arc::new(DisplayTarget {
            track: TrackId::new(1).unwrap(),
            source: SourceObservation::from_source(&source),
            database: 1,
            incarnation: 1,
        })),
        ..Default::default()
    };
    session.current(&view, &table, &snapshot);
    until(|| entered.load(Ordering::Acquire));
    session.set_window_active(&view, &table, false);
    until(|| cancelled.load(Ordering::Acquire));
    for _ in 0..20 {
        session.current(&view, &table, &snapshot);
        session.tick(&view, &table);
        assert!(session.card_demand.is_none());
        assert_eq!(view.get_current_artwork().size().width, 0);
    }
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    drop(view);
    assert!(session.finish_renderer_retirement());
    let usage = &session.shutdown.as_ref().unwrap().usage;
    assert_eq!(usage.jobs, 0);
    assert_eq!(session.shutdown.as_ref().unwrap().extractions, 0);
}
#[test]
fn hidden_window_retires_pixels_preserves_scope_and_reopens_current_demand() {
    let root = kouphonic::test_support::Sandbox::new("hidden-artwork-window");
    let source = Arc::new(std::sync::Mutex::new(cover(root.paths.root(), 17)));
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Changing(source.clone())).unwrap()),
        ..Default::default()
    };
    let view = super::super::super::tests::isolated_component();
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.window().set_size(slint::LogicalSize::new(1150., 800.));
    view.show().unwrap();
    let db = kouphonic::database::Database::open(root.paths.clone()).unwrap();
    kouphonic::database::tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    let sql = kouphonic::worker::LibraryWorker::start(root.paths.clone()).unwrap();
    let table = crate::ui::table_binding::register(&view, std::rc::Rc::new(|_, _, _| {}));
    let scope = crate::ui::collection_composition_tests::open(&view, &table, &sql);
    session.rebind(Some(scope));
    table
        .publish_visible(
            &view,
            2,
            &[crate::ui::table_binding::Visible {
                index: 0,
                track: TrackId::new(1).unwrap(),
                checked: Some(false),
            }],
        )
        .unwrap();
    let current = source.lock().unwrap().clone();
    let mut snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        artwork_target: Some(Arc::new(DisplayTarget {
            track: TrackId::new(1).unwrap(),
            source: SourceObservation::from_source(&current),
            database: 1,
            incarnation: 1,
        })),
        ..Default::default()
    };
    session.current(&view, &table, &snapshot);
    session.demand(&view, &table, 64).unwrap();
    until(|| {
        session.tick(&view, &table);
        view.get_current_artwork().size().width > 0
            && table.cells.row_data(0).unwrap().artwork.size().width > 0
    });
    let held_card = view.get_current_artwork();
    let held_cell = table.cells.row_data(0).unwrap().artwork;
    let worker = session.worker.as_ref().unwrap() as *const ArtworkWorker;
    session.set_window_active(&view, &table, false);
    view.hide().unwrap();
    assert!(session.demand.is_none() && session.card_demand.is_none());
    assert_eq!(view.get_current_artwork().size().width, 0);
    assert_eq!(table.cells.row_data(0).unwrap().artwork.size().width, 0);
    assert_eq!(table.live.get(), Some(scope));
    assert_eq!(session.bound_scope, Some(scope));
    assert_eq!(
        session.pool.usage().active + session.card_pool.usage().active,
        0
    );
    assert!(
        session.pool.retiring_bytes() > 0 && session.card_pool.retiring_bytes() > 0,
        "held original image clones stay charged after hiding"
    );
    Arc::make_mut(snapshot.artwork_target.as_mut().unwrap()).track = TrackId::new(2).unwrap();
    let epochs = (session.epoch, session.card_epoch);
    for _ in 0..20 {
        session.set_window_active(&view, &table, false);
        session.current(&view, &table, &snapshot);
        session.demand(&view, &table, 72).unwrap();
        session.tick(&view, &table);
        assert!(session.demand.is_none() && session.card_demand.is_none());
    }
    assert_eq!((session.epoch, session.card_epoch), epochs);
    drop(held_card);
    drop(held_cell);
    // No content presentation turn: lifecycle alone must reclaim late releases
    // while a Ready/sort gate is withholding the normal collection projection.
    session.set_window_active(&view, &table, false);
    assert_eq!(
        session.pool.retiring_bytes() + session.card_pool.retiring_bytes(),
        0
    );
    assert_eq!(
        session.worker.as_ref().unwrap() as *const ArtworkWorker,
        worker
    );
    view.show().unwrap();
    session.set_window_active(&view, &table, true);
    session.current(&view, &table, &snapshot);
    until(|| {
        session.tick(&view, &table);
        view.get_current_artwork().size().width > 0
            && table.cells.row_data(0).unwrap().artwork.size().width > 0
    });
    assert_eq!(
        session.card_demand.as_ref().unwrap().tracks,
        [TrackId::new(2).unwrap()]
    );
    assert_eq!(session.demand.as_ref().unwrap().edge, 72);
    assert_eq!(table.live.get(), Some(scope));
    session.set_window_active(&view, &table, false);
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    drop(view);
    drop(table);
    assert!(session.finish_renderer_retirement());
    sql.shutdown().unwrap();
}
#[test]
fn artwork_card_full_budget_drops_held_result_then_resumes_after_real_clone_release() {
    let root = kouphonic::test_support::Sandbox::new("artwork-card-capacity");
    let source = Arc::new(std::sync::Mutex::new(cover(root.paths.root(), 0)));
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Changing(source.clone())).unwrap()),
        ..Default::default()
    };
    let view = super::super::super::tests::isolated_component();
    view.set_section(0);
    let db = kouphonic::database::Database::open(root.paths.clone()).unwrap();
    kouphonic::database::tests::seed(&db, 2).unwrap();
    db.close().unwrap();
    let sql = kouphonic::worker::LibraryWorker::start(root.paths.clone()).unwrap();
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.window().set_size(slint::LogicalSize::new(1150., 800.));
    view.show().unwrap();
    let table = crate::ui::table_binding::register(&view, std::rc::Rc::new(|_, _, _| {}));
    let scope = crate::ui::collection_composition_tests::open(&view, &table, &sql);
    session.rebind(Some(scope));
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(
        vec![slint::StandardListViewItem::from("Generated"); 2],
    )));
    view.set_song_data(slint::ModelRc::new(slint::VecModel::from(
        vec![crate::ui::SongRow::default(); 2],
    )));
    let visible = [
        crate::ui::table_binding::Visible {
            index: 0,
            track: TrackId::new(1).unwrap(),
            checked: Some(false),
        },
        crate::ui::table_binding::Visible {
            index: 1,
            track: TrackId::new(2).unwrap(),
            checked: Some(false),
        },
    ];
    table.publish_visible(&view, 2, &visible).unwrap();
    session.demand(&view, &table, 64).unwrap();
    until(|| {
        session.tick(&view, &table);
        let _ = view.window().take_snapshot().unwrap();
        table.cells.row_data(0).unwrap().artwork.size().width > 0
    });
    let mut held = Vec::new();
    let mut latest = 0;
    for index in 1..=12 {
        *source.lock().unwrap() = cover(root.paths.root(), index);
        let current = source.lock().unwrap().clone();
        let snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            playing: Some(TrackId::new(1).unwrap()),
            artwork_target: Some(Arc::new(DisplayTarget {
                track: TrackId::new(1).unwrap(),
                source: SourceObservation::from_source(&current),
                database: 1,
                incarnation: 1,
            })),
            ..Default::default()
        };
        session.current(&view, &table, &snapshot);
        until(|| {
            session.tick(&view, &table);
            let _ = view.window().take_snapshot().unwrap();
            session.waiting_releases || session.card_pressure_edge.is_some()
                || view.get_current_artwork().size().width == 512
        });
        latest = index;
        if session.waiting_releases || session.card_pressure_edge.is_some() {
            break;
        }
        held.push(view.get_current_artwork());
    }
    assert!(
        session.waiting_releases || session.card_pressure_edge.is_some(),
        "held owners must really refuse the full requested sample"
    );
    assert!(!held.is_empty());
    assert!(
        !session.card_pool.has_pending(),
        "busy result/pin must be dropped before waiting"
    );
    assert!(!session.worker.as_ref().unwrap().has_result());
    // Rebinding a hidden table does not destroy the independent card target.
    view.set_section(2);
    session.rebind(None);
    let rebound = crate::ui::collection_composition_tests::open(&view, &table, &sql);
    session.rebind(Some(rebound));
    table.publish_visible(&view, 2, &visible).unwrap();
    session.demand(&view, &table, 64).unwrap(); // Hidden demand remains pending.
    view.set_section(0);
    for _ in 0..5 {
        session.tick(&view, &table);
        let _ = view.window().take_snapshot().unwrap();
    }
    assert!(view.get_current_artwork().size().width < 512,
        "pressure can display a smaller sample while original held owners remain charged");
    drop(held.remove(0));
    until(|| {
        session.tick(&view, &table);
        let _ = view.window().take_snapshot().unwrap();
        view.get_current_artwork().size().width == 512
            && visible
                .iter()
                .all(|v| table.cells.row_data(v.index).unwrap().artwork.size().width > 0)
    });
    assert_eq!(
        view.get_current_artwork().to_rgba8().unwrap().as_bytes()[0],
        latest
    );
    for v in &visible {
        assert_eq!(
            table
                .cells
                .row_data(v.index)
                .unwrap()
                .artwork
                .to_rgba8()
                .unwrap()
                .as_bytes()[0],
            latest
        );
    }
    held.clear();
    table.clear_all_artwork(&view);
    table.cells.retire();
    view.set_song_cells(Default::default());
    view.set_detail_cells(Default::default());
    view.set_current_artwork(Default::default());
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    view.hide().unwrap();
    drop(view);
    assert!(session.finish_renderer_retirement());
    sql.shutdown().unwrap();
    let usage = session.shutdown.as_ref().unwrap().usage;
    assert!(usage.high_retained <= kouphonic::metadata::artwork::RETAINED_BYTES);
    assert_eq!(usage.jobs, 0);
}

#[test]
fn artwork_improvement_sampling_refusal_retains_intent_until_actual_release() {
    let root = kouphonic::test_support::Sandbox::new("artwork-sampling-intent");
    let source = Arc::new(std::sync::Mutex::new(cover(root.paths.root(), 0)));
    let mut session = Session {
        worker: Some(ArtworkWorker::start(Changing(source.clone())).unwrap()),
        ..Default::default()
    };
    let view = super::super::super::tests::isolated_component();
    let db = kouphonic::database::Database::open(root.paths.clone()).unwrap();
    kouphonic::database::tests::seed(&db, 128).unwrap();
    db.close().unwrap();
    let sql = kouphonic::worker::LibraryWorker::start(root.paths.clone()).unwrap();
    view.set_ready(true);
    view.set_section(0);
    view.set_motion_speed_index(3);
    view.window().set_size(slint::LogicalSize::new(1150., 800.));
    view.show().unwrap();
    let table = crate::ui::table_binding::register(&view, std::rc::Rc::new(|_, _, _| {}));
    let scope = crate::ui::collection_composition_tests::open(&view, &table, &sql);
    session.rebind(Some(scope));
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(
        vec![slint::StandardListViewItem::from("Generated"); 128],
    )));
    view.set_song_data(slint::ModelRc::new(slint::VecModel::from(
        vec![crate::ui::SongRow::default(); 128],
    )));
    let visible: Vec<_> = (0..128)
        .map(|index| crate::ui::table_binding::Visible {
            index,
            track: TrackId::new(index as i64 + 1).unwrap(),
            checked: Some(false),
        })
        .collect();
    let mut held = Vec::new();
    let mut pressure = false;
    for index in 1..=80 {
        *source.lock().unwrap() = cover(root.paths.root(), index);
        // Retire real cache/UI owners exactly as an explicit source reread does.
        session.current(
            &view,
            &table,
            &ApplicationSnapshot {
                state: ApplicationState::Ready,
                artwork_generation: index as u64,
                ..Default::default()
            },
        );
        table.publish_visible(&view, 128, &visible[..1]).unwrap();
        session.demand(&view, &table, 256).unwrap();
        until(|| {
            session.tick(&view, &table);
            let _ = view.window().take_snapshot().unwrap();
            table.cells.row_data(0).unwrap().artwork.size().width > 0
        });
        held.push(table.cells.row_data(0).unwrap().artwork.clone());
        session.retire_presentation(&view, &table);
        until(|| !session.worker.as_ref().unwrap().has_result());
        pressure = sampling_edge_retiring(256, 128, session.pool.retiring_bytes(), 0).is_none();
        if pressure {
            break;
        }
    }
    // Real rebind plus one new viewport demand. No later viewport/input event
    // is allowed to repair the refused request after renderer clones release.
    view.set_section(2);
    session.rebind(None);
    let rebound = crate::ui::collection_composition_tests::open(&view, &table, &sql);
    session.rebind(Some(rebound));
    table.publish_visible(&view, 128, &visible).unwrap();
    view.set_section(0);
    let epoch = session.epoch;
    let intent_accepted = session.demand(&view, &table, 256).is_ok();
    let preworker = session.epoch == epoch && session.demand.is_none();
    for _ in 0..12 {
        session.tick(&view, &table);
        let _ = view.window().take_snapshot().unwrap();
    }
    let did_not_spin = session.epoch == epoch;
    let before_release = session.pool.release_serial();
    let retiring = session.pool.retiring_bytes();
    held.clear();
    let start = std::time::Instant::now();
    let mut recovered = false;
    while start.elapsed() < std::time::Duration::from_secs(3) {
        session.tick(&view, &table);
        let _ = view.window().take_snapshot().unwrap();
        // The regression is lost admission, not a throughput deadline for128
        // serial publications. Require the complete renewed demand and actual
        // fresh first-row delivery; close cancels/joins its remaining work.
        let image = table.cells.row_data(0).unwrap().artwork;
        recovered = session.epoch > epoch
            && session
                .demand
                .as_ref()
                .is_some_and(|d| d.tracks.len() == 128)
            && image.size().width > 0
            && image.to_rgba8().unwrap().as_bytes()[0] == session.generation as u8;
        if recovered {
            break;
        }
        std::thread::yield_now();
    }
    let actually_released = session.pool.release_serial() > before_release;
    let recovery_state = format!(
        "epoch {epoch}->{}, retry {}, parked {:?}, waiting {}, demand {:?}, delivered {}, viewport {}",
        session.epoch,
        session.retry,
        session.sampling_wait,
        session.waiting_releases,
        session.demand.as_ref().map(|d| (d.tracks.len(), d.edge)),
        visible
            .iter()
            .filter(|v| table.cells.row_data(v.index).unwrap().artwork.size().width > 0)
            .count(),
        view.get_track_viewport_active(),
    );
    // Always join the original owners before the red/green assertion.
    table.clear_all_artwork(&view);
    table.cells.retire();
    view.set_song_cells(Default::default());
    view.set_detail_cells(Default::default());
    session.begin_close().unwrap();
    until(|| session.poll_join().unwrap());
    view.hide().unwrap();
    drop(view);
    let retired = session.finish_renderer_retirement();
    sql.shutdown().unwrap();
    assert!(
        pressure && retiring > 0,
        "real held owners must refuse minimum sampling"
    );
    assert!(
        intent_accepted,
        "parked intent must acknowledge frontend geometry"
    );
    assert!(
        preworker,
        "refusal must occur before worker/demand admission"
    );
    assert!(
        did_not_spin,
        "unchanged capacity must not repeatedly admit demand"
    );
    assert!(
        actually_released && retired,
        "actual clone/sentinel owners must retire"
    );
    assert!(
        recovered,
        "sampling-refused intent must recover without another viewport event: {recovery_state}"
    );
}

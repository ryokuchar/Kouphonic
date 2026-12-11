use super::{table_actions::*, table_artwork::*, table_cells::TableCells};
use kouphonic::{
    query::{Direction, Query, TrackId},
    worker::{
        LibraryWorker,
        collections::{
            Cancellation, Request as CR, Response as CP,
            selection::{CaptureKind, Request, Response, Source},
        },
    },
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

slint::slint! {
    import { SharedSongTable, SongRow, SongCell } from "../../src/song_table.slint";
    import { SongPress } from "../../src/song_press.slint";
    export component TableHarness inherits Window {
        preferred-width: 900px; preferred-height: 500px; min-width: 0px; min-height: 0px;
        in property <[StandardListViewItem]> rows;
        in property <[SongRow]> data;
        in property <[SongCell]> cells;
        in-out property <string> scope: "songs-1";
        in-out property <string> display: "display-1";
        in-out property <bool> table-visible: true;
        in-out property <bool> table-enabled: true;
        in-out property <bool> has-checked: true;
        out property <string> capture;
        callback begin-press(SongPress) -> string;
        callback consume-press(string,SongPress) -> SongPress;
        callback validate-press(SongPress) -> SongPress;
        callback cancel-press(string);
        callback retire-press() -> string;
        callback validated(SongPress);
        callback keyboard-request(int,int,string,string) -> bool;
        callback keyboard-cancelled;
        callback viewport;
        public function retire-keyboard() {table.retire-keyboard();}
        public function keyboard-row(index: int, action: int) {table.keyboard-row(index,action);}
        out property <bool> list-focused: table.has-focus;
        out property <int> first-row: table.first-row;
        out property <int> visible-count: table.visible-count;
        out property <length> scroll-y: table.scroll-y;
        public function retire() {table.retire-presses();}
        public function immediate(index: int, action: int) {table.immediate-row(index,action,false);}
        in-out property <bool> detail;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        in-out property <int> current: 1;
        in-out property <bool> motion-allowed: true;
        out property <length> row-height: table.row-height;
        out property <length> leading: table.leading-width;
        out property <bool> shown: table.menu-shown;
        out property <float> progress: table.menu-progress;
        out property <bool> active: table.menu-motion-active;
        out property <float> menu-x: table.menu-rect.x / 1px;
        out property <float> menu-y: table.menu-rect.y / 1px;
        out property <float> menu-width: table.menu-rect.width / 1px;
        out property <float> menu-height: table.menu-rect.height / 1px;
        out property <int> focused-header: table.focused-header;
        out property <bool> header-visible: table.focused-header-visible;
        public function focus-header(index: int) {table.focus-header(index);}
        public function focus-control(index: int) {table.focus-control(index);}
        callback checked(int,bool,bool);
        callback row-menu(int,length,length);
        callback checked-menu;
        callback chosen(string,int);
        callback dismissed(string);
        public function present(capture: string, row: int, bulk: bool) {root.capture = capture; table.present-menu(capture,row,bulk,80px,80px);}
        public function dismiss() {table.dismiss-menu();}
        public function focus-table() {table.focus-table();}
        public function scroll-to(y: length) {table.scroll-to(y);}
        table := SharedSongTable {
            width: parent.width; height: parent.height;
            model: root.rows; data: root.data; cells: root.cells; scope: root.scope; detail: root.detail; display: root.display;
            visible: root.table-visible; enabled: root.table-enabled;
            press-begin(intent) => {return root.begin-press(intent);}
            press-consume(ticket,intent) => {return root.consume-press(ticket,intent);}
            press-validate(intent) => {return root.validate-press(intent);}
            press-cancel(ticket) => {root.cancel-press(ticket);}
            press-retired => {return root.retire-press();}
            keyboard-request(index,action,scope,display) => {return root.keyboard-request(index,action,scope,display);}
            keyboard-cancelled => {root.keyboard-cancelled();}
            viewport-changed => {root.viewport();}
            intent(intent,x,y) => {
                let action = intent.action; let index = intent.index; let state = !intent.checked; let shift = intent.shift;
                root.validated(intent);
                if action == 0 {root.checked(index,state,shift);}
                else if action == 1 {root.row-menu(index,x,y);}
                else if action == 2 && root.current != index {table.retire-presses(); root.current = index;}
                else if action == 4 {root.checked-menu();}
            }
            current-item <=> root.current; motion-allowed: root.motion-allowed;
            has-checked: root.has-checked; footer-text: "3 Songs";
            checked(index,state,shift) => {root.checked(index,state,shift);}
            row-menu(index,x,y) => {root.row-menu(index,x,y);}
            checked-menu(x,y) => {root.checked-menu();}
            chosen(capture,action) => {root.chosen(capture,action);}
            dismissed(capture) => {root.dismissed(capture);}
        }
    }
}
fn track(n: i64) -> TrackId {
    TrackId::new(n).unwrap()
}
fn wait(mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn request(worker: &LibraryWorker, ctl: &mut TableActions, req: (u64, Request)) {
    let (id, req) = req;
    worker
        .try_collection(id, CR::Selection(req), Cancellation::default())
        .unwrap();
    let mut result = None;
    wait(|| {
        result = worker.poll_collection();
        result.is_some()
    });
    let reply = result.unwrap();
    assert_eq!(reply.request_id(), id);
    let CP::Selection(response) = reply.result().unwrap() else {
        panic!()
    };
    ctl.accept(id, response).unwrap();
}
fn open(worker: &LibraryWorker, ctl: &mut TableActions) {
    ctl.replace_scope(
        Source::Songs(Query::new("", Direction::Ascending).unwrap()),
        1,
        1,
    )
    .unwrap();
    while let Some(req) = ctl.next() {
        request(worker, ctl, req);
    }
}

#[test]
fn sql_controller_immediate_points_ranges_frozen_capture_and_retirement() {
    let sb = crate::test_support::Sandbox::new("stage4b-selection");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 270).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut ctl = TableActions::default();
    open(&worker, &mut ctl);
    ctl.focused = Some(track(9));
    let req = ctl.click(track(1), true, false).unwrap();
    assert!(matches!(req.1, Request::Click { shift: false, .. }));
    request(&worker, &mut ctl, req);
    assert!(ctl.next().is_none()); // no full-library BuildScope
    let req = ctl.open_menu(CaptureKind::SingleRow(track(270))).unwrap();
    request(&worker, &mut ctl, req);
    let single = ctl.menu().unwrap();
    assert!(single.ready);
    assert_eq!(single.kind, CaptureKind::SingleRow(track(270)));
    assert_eq!(ctl.focused, Some(track(9)));
    assert_eq!(
        ctl.target(single.serial, Action::RemoveFromPlaylist),
        Err(Refusal::NotDetail)
    );
    ctl.dismiss();
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    let req = ctl.click(track(270), true, true).unwrap();
    request(&worker, &mut ctl, req);
    let mut steps = 0;
    while let Some(req) = ctl.next() {
        assert!(matches!(req.1, Request::ContinueRange(_)));
        request(&worker, &mut ctl, req);
        steps += 1;
        assert!(steps < 40);
    }
    assert!(steps > 2);
    let req = ctl.open_menu(CaptureKind::Checked).unwrap();
    request(&worker, &mut ctl, req);
    let capture = ctl.menu().unwrap();
    assert!(!capture.ready);
    let req = ctl.click(track(1), false, false).unwrap();
    request(&worker, &mut ctl, req);
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    assert!(ctl.menu().unwrap().ready);
    let mut after = None;
    let mut ids = vec![];
    loop {
        worker
            .try_collection(
                900,
                CR::Selection(Request::CapturePage {
                    token: capture.token,
                    after,
                }),
                Cancellation::default(),
            )
            .unwrap();
        let mut r = None;
        wait(|| {
            r = worker.poll_collection();
            r.is_some()
        });
        let reply = r.unwrap();
        let CP::Selection(Response::Page(page)) = reply.result().unwrap() else {
            panic!()
        };
        ids.extend(page.rows().map(|r| r.track()));
        after = page.next_after();
        if after.is_none() {
            break;
        }
    }
    assert_eq!(ids, (1..=270).map(track).collect::<Vec<_>>());
    assert_eq!(ctl.focused, Some(track(9)));
    ctl.leave();
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    assert!(ctl.menu().is_none());
    // Retired SQL sets must be reclaimed, or the four-set admission cap would
    // make repeated navigation/menu dismissal fail permanently.
    for _ in 0..7 {
        open(&worker, &mut ctl);
        for _ in 0..7 {
            let req = ctl.open_menu(CaptureKind::SingleRow(track(1))).unwrap();
            request(&worker, &mut ctl, req);
            ctl.dismiss();
            while let Some(req) = ctl.next() {
                request(&worker, &mut ctl, req);
            }
        }
        ctl.leave();
        while let Some(req) = ctl.next() {
            request(&worker, &mut ctl, req);
        }
    }
    worker.shutdown().unwrap();
}

#[test]
fn sparse_cells_refuse_recycled_or_old_scope_results_and_retire_owners() {
    let cells = TableCells::<Option<Arc<u8>>>::default();
    let image = Arc::new(7);
    cells.replace(100_000, 1, &[(130, track(2))]).unwrap();
    assert!(cells.publish(1, 130, track(2), Some(image.clone())));
    assert_eq!(Arc::strong_count(&image), 2);
    cells.replace(100_000, 2, &[(130, track(3))]).unwrap();
    assert_eq!(Arc::strong_count(&image), 1);
    assert!(!cells.publish(1, 130, track(2), Some(image.clone())));
    assert!(!cells.publish(2, 130, track(2), Some(image.clone())));
    assert!(cells.row_data(129).unwrap().is_none());
    assert!(
        cells
            .replace(100_000, 3, &vec![(0, track(1)); 129])
            .is_err()
    );
    cells.retire();
    assert!(cells.row_data(130).unwrap().is_none());
}
use kouphonic::{
    import_source::{self, IdentifiedSource},
    metadata::artwork::{Outcome, Terminal},
};
fn fixture_art(sb: &crate::test_support::Sandbox, art: bool) -> IdentifiedSource {
    use image::{ExtendedColorType, ImageEncoder};
    let mut bytes = b"fLaC".to_vec();
    bytes.extend([if art { 0 } else { 128 }, 0, 0, 34]);
    bytes.extend([0; 34]);
    if art {
        let mut png = vec![];
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &[230, 20, 40, 255].repeat(8),
                4,
                2,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let mut picture = 3u32.to_be_bytes().to_vec();
        picture.extend(9u32.to_be_bytes());
        picture.extend(b"image/png");
        picture.extend(0u32.to_be_bytes());
        for n in [4u32, 2, 32, 0, png.len() as u32] {
            picture.extend(n.to_be_bytes());
        }
        picture.extend(png);
        bytes.push(134);
        bytes.extend(&(picture.len() as u32).to_be_bytes()[1..]);
        bytes.extend(picture);
    }
    let path = sb.paths.root().join("generated-art-音楽.flac");
    std::fs::write(&path, bytes).unwrap();
    import_source::identify(&path).unwrap()
}
struct Authority {
    source: Arc<Mutex<Option<IdentifiedSource>>>,
    calls: Arc<AtomicUsize>,
}
impl SourceAuthority for Authority {
    fn resolve(
        &mut self,
        _stamp: kouphonic::metadata::artwork::DemandStamp,
        cancel: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> super::table_artwork::AuthorityResult {
        let cancel = cancel.flag();
        let source = (|| -> Option<IdentifiedSource> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            self.source.lock().unwrap().clone()
        })();
        source.map_or(
            super::table_artwork::AuthorityResult::Stale,
            super::table_artwork::AuthorityResult::Current,
        )
    }
}
fn view(epoch: u64) -> ViewStamp {
    ViewStamp {
        library_revision: 1,
        content_revision: 2,
        table_scope: 3,
        demand_epoch: epoch,
    }
}
fn demand(epoch: u64, tracks: Vec<TrackId>) -> Demand {
    Demand {
        view: view(epoch),
        tracks,
        edge: 32,
    }
}
fn completion(worker: &ArtworkWorker, stamp: ViewStamp) -> Completion {
    let mut result = None;
    wait(|| {
        result = worker.poll(stamp);
        result.is_some()
    });
    result.unwrap()
}
fn platform() -> Rc<Cell<Duration>> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform {
        time: Rc<Cell<Duration>>,
    }
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.time.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Platform { time: time.clone() })).unwrap();
    time
}
fn click(v: &TableHarness, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    v.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    v.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    v.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}
fn key(v: &TableHarness, text: slint::SharedString, pressed: bool) {
    use slint::platform::WindowEvent;
    v.window().dispatch_event(if pressed {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    });
    slint::platform::update_timers_and_animations();
}

#[test]
fn real_thumbnail_to_sparse_slint_pixels_whitespace_checkbox_focus_and_popup_geometry() {
    let time = platform();
    let sb = crate::test_support::Sandbox::new("stage4b-pixels");
    let source = fixture_art(&sb, true);
    let worker = ArtworkWorker::start(Authority {
        source: Arc::new(Mutex::new(Some(source))),
        calls: Arc::default(),
    })
    .unwrap();
    worker.demand(demand(1, vec![track(1)])).unwrap();
    let result = completion(&worker, view(1));
    let mut images = UiImages::default();
    images.set_visible(&demand(1, vec![track(1)])).unwrap();
    let mut published = images.offer(&worker, result).ok().unwrap();
    wait(|| {
        if published.is_none() {
            published = images.progress(&worker);
        }
        published.is_some()
    });
    let publication = published.unwrap();
    assert_eq!(
        (
            publication.image().size().width,
            publication.image().size().height
        ),
        (4, 2)
    );
    let cells = Rc::new(TableCells::<SongCell>::default());
    cells
        .replace(3, 1, &[(0, track(1)), (1, track(2)), (2, track(3))])
        .unwrap();
    publication.commit(|_, image| {
        cells.publish(
            1,
            0,
            track(1),
            SongCell {
                identity: "1".into(),
                artwork: image,
                ready: true,
                checked: false,
            },
        )
    });
    cells.publish(
        1,
        1,
        track(2),
        SongCell {
            identity: "2".into(),
            ready: true,
            checked: true,
            ..Default::default()
        },
    );
    cells.publish(
        1,
        2,
        track(3),
        SongCell {
            identity: "3".into(),
            ready: true,
            ..Default::default()
        },
    );
    let v = TableHarness::new().unwrap();
    let _presses = wire_presses(&v, cells.clone());
    v.set_rows(ModelRc::new(VecModel::from(
        vec![slint::StandardListViewItem::from("Empty title"); 3],
    )));
    v.set_data(ModelRc::new(VecModel::from(vec![
        SongRow {
            accessible_name: "Empty title".into(),
            ..Default::default()
        };
        3
    ])));
    v.set_cells(ModelRc::from(cells.clone()));
    v.show().unwrap();
    v.window().set_size(slint::PhysicalSize::new(900, 500));
    let snap = v.window().take_snapshot().unwrap();
    let h = v.get_row_height();
    // This fixture owns its output directory; never append to a historical packet.
    let snapshot = sb.paths.data_dir().join("shared-table-pixels.png");
    image::save_buffer(
        &snapshot,
        snap.as_bytes(),
        snap.width(),
        snap.height(),
        image::ColorType::Rgba8,
    )
    .unwrap();
    println!("Actual shared-table pixel snapshot: {}", snapshot.display());
    // The real core's red rectangle is visible in the actual Artwork cell.
    let red = snap
        .as_slice()
        .iter()
        .filter(|p| p.r > 200 && p.g < 45 && p.b < 65)
        .count();
    assert!(red > 100, "red pixel count {red}");
    let menus = Rc::new(Cell::new(-1));
    let m = menus.clone();
    v.on_row_menu(move |i, _, _| m.set(i));
    pointer_button(&v, v.get_leading() + 140., h * 1.5, true, slint::platform::PointerEventButton::Right);
    pointer_button(&v, v.get_leading() + 140., h * 1.5, false, slint::platform::PointerEventButton::Right);
    assert_eq!(menus.get(), 0);
    assert_eq!(v.get_current(), 1);
    pointer_button(&v, h + 8., h * 1.5, true, slint::platform::PointerEventButton::Right);
    pointer_button(&v, h + 8., h * 1.5, false, slint::platform::PointerEventButton::Right);
    assert_eq!(menus.get(), 0); // Artwork whitespace
    let checks = Rc::new(Cell::new(None));
    let c = checks.clone();
    v.on_checked(move |i, state, shift| c.set(Some((i, state, shift))));
    click(&v, 20., h * 1.5);
    assert_eq!(checks.get(), Some((0, true, false)));
    assert_eq!(v.get_current(), 1);
    v.invoke_focus_table();
    key(&v, slint::platform::Key::Shift.into(), true);
    key(&v, slint::platform::Key::Space.into(), true);
    key(&v, slint::platform::Key::Space.into(), false);
    key(&v, slint::platform::Key::Shift.into(), false);
    assert_eq!(checks.get(), Some((1, false, true)));
    assert_eq!(v.get_current(), 1);
    let dismissed = Rc::new(Cell::new(0));
    let d = dismissed.clone();
    v.on_dismissed(move |_| d.set(d.get() + 1));
    v.invoke_present("frozen-1".into(), 0, false);
    assert!(v.get_shown());
    slint::platform::update_timers_and_animations();
    let _ = v.window().take_snapshot().unwrap();
    time.set(Duration::from_millis(300));
    slint::platform::update_timers_and_animations();
    let _ = v.window().take_snapshot().unwrap();
    assert!(!v.get_active());
    assert_eq!(v.get_progress(), 1.);
    v.set_scope("detail-2".into());
    slint::platform::update_timers_and_animations();
    let _ = v.window().take_snapshot().unwrap();
    assert!(!v.get_shown());
    assert_eq!(dismissed.get(), 1);
    v.window().set_size(slint::PhysicalSize::new(260, 280));
    v.set_font_size(32.);
    v.set_motion_allowed(false);
    v.set_detail(true);
    v.invoke_present("detail-3".into(), 0, false);
    let _ = v.window().take_snapshot().unwrap();
    assert!(
        v.get_menu_width() <= 244.,
        "menu width {}, window {:?}",
        v.get_menu_width(),
        v.window().size()
    );
    assert!(v.get_menu_height() <= 264.);
    assert!(v.get_menu_x() >= 0.);
    assert!(v.get_menu_y() >= 0.);
    assert!(!v.get_active());
    key(&v, slint::platform::Key::Escape.into(), true);
    key(&v, slint::platform::Key::Escape.into(), false);
    assert!(!v.get_shown());
    v.invoke_focus_header(0);
    for index in 0..4 {
        let _ = v.window().take_snapshot().unwrap();
        assert_eq!(v.get_focused_header(), index);
        assert!(v.get_header_visible());
        if index < 3 {
            key(&v, slint::platform::Key::Tab.into(), true);
            key(&v, slint::platform::Key::Tab.into(), false);
        }
    }
    v.set_cells(ModelRc::default());
    cells.retire();
    let report = worker.shutdown();
    assert_eq!(report.usage.jobs, 0);
    assert!(report.usage.retained > 0); // retiring UI/renderer lease still owned
    assert_eq!(images.representations(), 1);
    v.hide().unwrap();
    drop(v);
    drop(cells);
    assert!(images.try_shutdown()); // actual last pixel owner, then leases
    drop(images);
}

#[test]
fn negative_cache_latest_scroll_retirement_and_full_slot_shutdown() {
    let sb = crate::test_support::Sandbox::new("stage4b-negative");
    let source = fixture_art(&sb, false);
    let calls = Arc::new(AtomicUsize::new(0));
    let worker = ArtworkWorker::start(Authority {
        source: Arc::new(Mutex::new(Some(source))),
        calls: calls.clone(),
    })
    .unwrap();
    for epoch in 1..=2 {
        worker.demand(demand(epoch, vec![track(1)])).unwrap();
        let Completion::Ready { image, .. } = completion(&worker, view(epoch)) else {
            panic!()
        };
        assert!(matches!(image.outcome, Outcome::Terminal(Terminal::Absent)));
    }
    worker.demand(demand(3, vec![track(1), track(2)])).unwrap();
    wait(|| worker.has_result());
    assert!(worker.poll(view(2)).is_none()); // old scope cannot accept current slot
    worker.retire();
    assert!(!worker.has_result());
    assert!(worker.demand(demand(3, vec![])).is_err());
    for epoch in 4..20 {
        worker.demand(demand(epoch, vec![track(2)])).unwrap();
    }
    wait(|| worker.has_result());
    let c = completion(&worker, view(19));
    assert_eq!(c.stamp().track_id, track(2));
    drop(c);
    worker.demand(demand(20, vec![track(1), track(2)])).unwrap();
    wait(|| worker.has_result());
    let report = worker.shutdown();
    // Each replacement demand may cancel an extraction before the cache
    // publishes its result. Cache hits across the settled demands still prove
    // that the negative entry is reused.
    assert!(report.cache_hits >= 2);
    assert_eq!(report.usage.jobs, 0);
    assert_eq!(report.usage.retained, 0);
}

#[test]
fn replacement_between_decode_and_fresh_authority_refuses_old_pixels() {
    struct Replace {
        source: IdentifiedSource,
        calls: Arc<AtomicUsize>,
        bytes: Vec<u8>,
    }
    impl SourceAuthority for Replace {
        fn resolve(
            &mut self,
            _: kouphonic::metadata::artwork::DemandStamp,
            _: &kouphonic::worker::artwork_authority::Cancellation,
        ) -> super::table_artwork::AuthorityResult {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                std::fs::write(&self.source.path, &self.bytes).unwrap();
                self.source = import_source::identify(&self.source.path).unwrap();
            }
            let source = Some(self.source.clone());
            source.map_or(
                super::table_artwork::AuthorityResult::Stale,
                super::table_artwork::AuthorityResult::Current,
            )
        }
    }
    let sb = crate::test_support::Sandbox::new("stage4b-replacement");
    let source = fixture_art(&sb, true);
    let calls = Arc::new(AtomicUsize::new(0));
    let mut absent = b"fLaC".to_vec();
    absent.extend([128, 0, 0, 34]);
    absent.extend([0; 34]);
    let worker = ArtworkWorker::start(Replace {
        source,
        calls: calls.clone(),
        bytes: absent,
    })
    .unwrap();
    worker.demand(demand(1, vec![track(1)])).unwrap();
    wait(|| calls.load(Ordering::SeqCst) >= 2);
    worker.demand(demand(2, vec![track(1)])).unwrap();
    let Completion::Ready { image, .. } = completion(&worker, view(2)) else {
        panic!()
    };
    assert!(matches!(image.outcome, Outcome::Terminal(Terminal::Absent)));
    drop(image);
    let report = worker.shutdown();
    assert_eq!(report.extractions, 2);
    assert_eq!(report.usage.retained, 0);
}
fn captured_tracks(
    worker: &LibraryWorker,
    token: kouphonic::worker::collections::selection::CaptureToken,
) -> Vec<TrackId> {
    worker
        .try_collection(
            910,
            CR::Selection(Request::CapturePage { token, after: None }),
            Cancellation::default(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    let CP::Selection(Response::Page(page)) = reply.result().unwrap() else {
        panic!()
    };
    page.rows().map(|r| r.track()).collect()
}
#[test]
fn controller_playlist_stored_sorted_modes_and_late_open_retirement() {
    use kouphonic::collections::{CollectionName, selection::MemberOrder};
    let sb = crate::test_support::Sandbox::new("stage4b-members");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut playlist = db
        .create_playlist(CollectionName::new("Generated playlist").unwrap())
        .unwrap();
    for id in [3, 1, 2] {
        playlist = db.append_member(playlist, track(id)).unwrap();
    }
    db.close().unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut ctl = TableActions::default();
    for (epoch, order, expected) in [
        (1, MemberOrder::Stored, vec![track(3), track(1), track(2)]),
        (2, MemberOrder::Sorted, vec![track(1), track(2), track(3)]),
    ] {
        ctl.replace_scope(
            Source::Members {
                stamp: playlist,
                query: Query::new("", Direction::Ascending).unwrap(),
                order,
            },
            epoch,
            epoch,
        )
        .unwrap();
        while let Some(req) = ctl.next() {
            request(&worker, &mut ctl, req);
        }
        for id in [1, 2, 3] {
            let req = ctl.click(track(id), true, false).unwrap();
            request(&worker, &mut ctl, req);
        }
        let req = ctl.open_menu(CaptureKind::Checked).unwrap();
        request(&worker, &mut ctl, req);
        while let Some(req) = ctl.next() {
            request(&worker, &mut ctl, req);
        }
        let menu = ctl.menu().unwrap();
        assert_eq!(captured_tracks(&worker, menu.token), expected);
        ctl.dismiss();
        while let Some(req) = ctl.next() {
            request(&worker, &mut ctl, req);
        }
        let req = ctl.open_menu(CaptureKind::SingleRow(track(2))).unwrap();
        request(&worker, &mut ctl, req);
        let menu = ctl.menu().unwrap();
        assert_eq!(
            ctl.target(menu.serial, Action::RemoveFromPlaylist).unwrap(),
            menu.token
        );
    }
    ctl.leave();
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    ctl.replace_scope(
        Source::Songs(Query::new("", Direction::Ascending).unwrap()),
        3,
        3,
    )
    .unwrap();
    let opening = ctl.next().unwrap();
    assert!(matches!(opening.1, Request::OpenScope { .. }));
    ctl.leave();
    request(&worker, &mut ctl, opening); // late matching reply is still owned and retired
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    assert!(matches!(
        ctl.click(track(1), true, false),
        Err(Refusal::NoScope)
    ));
    worker.shutdown().unwrap();
}
#[test]
fn active_authority_cancellation_retires_before_latest_demand_and_original_join() {
    struct Held {
        source: IdentifiedSource,
        started: Arc<AtomicBool>,
        retired: Arc<AtomicBool>,
        first: bool,
    }
    impl SourceAuthority for Held {
        fn resolve(
            &mut self,
            _: kouphonic::metadata::artwork::DemandStamp,
            cancel: &kouphonic::worker::artwork_authority::Cancellation,
        ) -> super::table_artwork::AuthorityResult {
            let cancel = cancel.flag();
            let source = (|| -> Option<IdentifiedSource> {
                if self.first {
                    self.first = false;
                    self.started.store(true, Ordering::Release);
                    while !cancel.load(Ordering::Acquire) {
                        std::thread::yield_now();
                    }
                    self.retired.store(true, Ordering::Release);
                    return None;
                }
                Some(self.source.clone())
            })();
            source.map_or(
                super::table_artwork::AuthorityResult::Stale,
                super::table_artwork::AuthorityResult::Current,
            )
        }
    }
    let sb = crate::test_support::Sandbox::new("stage4b-cancel-authority");
    let source = fixture_art(&sb, false);
    let started = Arc::new(AtomicBool::new(false));
    let retired = Arc::new(AtomicBool::new(false));
    let worker = ArtworkWorker::start(Held {
        source,
        started: started.clone(),
        retired: retired.clone(),
        first: true,
    })
    .unwrap();
    worker.demand(demand(1, vec![track(1)])).unwrap();
    wait(|| started.load(Ordering::Acquire));
    worker.retire();
    worker.demand(demand(2, vec![track(2)])).unwrap();
    let result = completion(&worker, view(2));
    assert!(retired.load(Ordering::Acquire));
    assert_eq!(result.stamp().track_id, track(2));
    drop(result);
    let report = worker.shutdown();
    assert_eq!(report.usage.jobs, 0);
    assert_eq!(report.usage.retained, 0);
}
fn host_press(
    view: &TableHarness,
    cells: &TableCells<SongCell>,
    value: &SongPress,
) -> Option<PressIntent> {
    if !value.valid
        || !view.get_table_visible()
        || !view.get_table_enabled()
        || value.scope != view.get_scope()
        || value.display != view.get_display()
    {
        return None;
    }
    let track = if (0..=3).contains(&value.action) {
        let cell = cells.row_data(usize::try_from(value.index).ok()?)?;
        if !cell.ready || cell.identity != value.identity || cell.checked != value.checked {
            return None;
        }
        Some(TrackId::new(value.identity.parse().ok()?).ok()?)
    } else {
        if value.index != -1 || !value.identity.is_empty() {
            return None;
        }
        if value.action == 4 && (!view.get_has_checked() || view.get_shown()) {
            return None;
        }
        if (5..=9).contains(&value.action)
            && (!view.get_shown() || value.capture != view.get_capture())
        {
            return None;
        }
        None
    };
    Some(PressIntent {
        track,
        index: value.index,
        scope: value.scope.to_string(),
        display: value.display.to_string(),
        capture: value.capture.to_string(),
        checked: value.checked,
        shift: value.shift,
        action: value.action,
    })
}
fn projected_press(p: PressIntent) -> SongPress {
    SongPress {
        valid: true,
        identity: p
            .track
            .map(|id| id.get().to_string())
            .unwrap_or_default()
            .into(),
        scope: p.scope.into(),
        display: p.display.into(),
        capture: p.capture.into(),
        index: p.index,
        checked: p.checked,
        shift: p.shift,
        action: p.action,
    }
}
fn wire_presses(v: &TableHarness, cells: Rc<TableCells<SongCell>>) -> Rc<RefCell<PressIntents>> {
    let presses = Rc::new(RefCell::new(PressIntents::default()));
    let weak = v.as_weak();
    let c = cells.clone();
    let p = presses.clone();
    v.on_begin_press(move |value| {
        let Some(value) = weak.upgrade().and_then(|v| host_press(&v, &c, &value)) else {
            p.borrow_mut().invalidate();
            return "".into();
        };
        p.borrow_mut().begin(value).unwrap_or_default().into()
    });
    let weak = v.as_weak();
    let c = cells.clone();
    let p = presses.clone();
    v.on_consume_press(move |ticket, value| {
        let Some(value) = weak.upgrade().and_then(|v| host_press(&v, &c, &value)) else {
            p.borrow_mut().invalidate();
            return SongPress::default();
        };
        p.borrow_mut()
            .consume(ticket.as_str(), &value)
            .map(projected_press)
            .unwrap_or_default()
    });
    let weak = v.as_weak();
    let c = cells.clone();
    let p = presses.clone();
    v.on_validate_press(move |value| {
        let Some(value) = weak.upgrade().and_then(|v| host_press(&v, &c, &value)) else {
            p.borrow_mut().invalidate();
            return SongPress::default();
        };
        p.borrow_mut()
            .immediate(value)
            .map(projected_press)
            .unwrap_or_default()
    });
    let p = presses.clone();
    v.on_cancel_press(move |ticket| p.borrow_mut().cancel(ticket.as_str()));
    let p = presses.clone();
    v.on_retire_press(move || p.borrow_mut().invalidate().into());
    presses
}
type PressFixture = (
    TableHarness,
    Rc<TableCells<SongCell>>,
    Rc<RefCell<Vec<SongPress>>>,
);
fn press_fixture(count: usize) -> PressFixture {
    let v = TableHarness::new().unwrap();
    let cells = Rc::new(TableCells::default());
    let visible = (0..count.min(128))
        .map(|i| (i, track(i as i64 + 1)))
        .collect::<Vec<_>>();
    cells.replace(count, 1, &visible).unwrap();
    for (i, id) in &visible {
        cells.publish(
            1,
            *i,
            *id,
            SongCell {
                identity: id.get().to_string().into(),
                ready: true,
                ..Default::default()
            },
        );
    }
    v.set_cells(ModelRc::from(cells.clone()));
    v.set_rows(ModelRc::new(VecModel::from(
        vec![slint::StandardListViewItem::from("Generated row"); count],
    )));
    v.set_data(ModelRc::new(VecModel::from(vec![
        SongRow {
            accessible_name: "Generated row".into(),
            ..Default::default()
        };
        count
    ])));
    v.set_motion_allowed(false);
    wire_presses(&v, cells.clone());
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = events.clone();
    v.on_validated(move |intent| e.borrow_mut().push(intent));
    v.show().unwrap();
    v.window().set_size(slint::PhysicalSize::new(900, 500));
    let _ = v.window().take_snapshot().unwrap();
    (v, cells, events)
}
fn pointer(v: &TableHarness, x: f32, y: f32, down: bool) {
    pointer_button(v, x, y, down, slint::platform::PointerEventButton::Left);
}
fn pointer_button(
    v: &TableHarness,
    x: f32,
    y: f32,
    down: bool,
    button: slint::platform::PointerEventButton,
) {
    use slint::platform::WindowEvent;
    let position = slint::LogicalPosition::new(x, y);
    v.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    v.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position,
            button,
        }
    } else {
        WindowEvent::PointerReleased { position, button }
    });
}
#[test]
fn press_guard_consumes_once_and_invalidation_is_sticky_across_aba() {
    let mut p = PressIntents::default();
    let a = PressIntent {
        track: Some(track(1)),
        index: 0,
        scope: "scope".into(),
        display: "incarnation".into(),
        capture: String::new(),
        checked: false,
        shift: true,
        action: 0,
    };
    let t = p.begin(a.clone()).unwrap();
    let mut b = a.clone();
    b.checked = true;
    assert!(p.consume(&t, &b).is_none());
    assert!(p.consume(&t, &a).is_none());
    let t = p.begin(a.clone()).unwrap();
    p.invalidate();
    assert!(p.consume(&t, &a).is_none());
    let t = p.begin(a.clone()).unwrap();
    assert_eq!(p.consume(&t, &a), Some(a.clone()));
    assert!(p.consume(&t, &a).is_none());
    let old = p.begin(a.clone()).unwrap();
    p.immediate(a.clone()).unwrap();
    assert!(p.consume(&old, &a).is_none());
    let old = p.begin(a.clone()).unwrap();
    let newer = p.begin(a.clone()).unwrap();
    p.cancel(&old);
    assert!(p.consume(&newer, &a).is_some());
    let old = p.begin(a.clone()).unwrap();
    let mut second = PressIntents::default();
    let next = second.begin(a.clone()).unwrap();
    assert_ne!(old, next);
    assert!(second.consume(&old, &a).is_none());
    assert!(second.consume(&next, &a).is_some());
}
#[test]
fn press_row_checkbox_footer_and_menu_rebind_release_emit_no_actions() {
    let _time = platform();
    let (v, cells, events) = press_fixture(3);
    let h = v.get_row_height();
    // Artwork/title, row background, checkbox: Down A, publish B, publish A,
    // release without an event-loop turn between publications. No ABA revival.
    for x in [v.get_leading() + 100., v.get_leading() + 190., 20.] {
        pointer(&v, x, h * 1.5, true);
        v.invoke_retire();
        cells
            .replace(3, 2, &[(0, track(2)), (1, track(1)), (2, track(3))])
            .unwrap();
        cells.publish(
            2,
            0,
            track(2),
            SongCell {
                identity: "2".into(),
                ready: true,
                ..Default::default()
            },
        );
        v.invoke_retire();
        cells
            .replace(3, 1, &[(0, track(1)), (1, track(2)), (2, track(3))])
            .unwrap();
        for i in 0..3 {
            cells.publish(
                1,
                i,
                track(i as i64 + 1),
                SongCell {
                    identity: (i + 1).to_string().into(),
                    ready: true,
                    ..Default::default()
                },
            );
        }
        pointer(&v, x, h * 1.5, false);
        assert!(events.borrow().is_empty());
    }
    pointer(&v, 20., h * 1.5, true);
    for state in [true, false] {
        v.invoke_retire();
        cells.publish(
            1,
            0,
            track(1),
            SongCell {
                identity: "1".into(),
                ready: true,
                checked: state,
                ..Default::default()
            },
        );
    }
    pointer(&v, 20., h * 1.5, false);
    assert!(events.borrow().is_empty());
    // Footer captures scope/display and cannot follow same-scope checked state
    // or A->B->A scope publication, even if the same glyph is under the pointer.
    pointer(&v, 880., 480., true);
    v.invoke_retire();
    v.set_scope("other".into());
    v.set_has_checked(false);
    v.invoke_retire();
    v.set_scope("songs-1".into());
    v.set_has_checked(true);
    pointer(&v, 880., 480., false);
    assert!(events.borrow().is_empty());
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let c = chosen.clone();
    v.on_chosen(move |serial, action| c.borrow_mut().push((serial, action)));
    v.invoke_present("menu-a".into(), 0, false);
    let _ = v.window().take_snapshot().unwrap();
    let (x, y) = (v.get_menu_x() + 25., v.get_menu_y() + 25.);
    pointer(&v, x, y, true);
    v.invoke_present("menu-b".into(), 0, false);
    v.invoke_present("menu-a".into(), 0, false);
    pointer(&v, x, y, false);
    assert!(chosen.borrow().is_empty());
    assert!(events.borrow().is_empty());
    // A fresh real click remains operational and targets the captured serial.
    click(&v, x, y);
    assert_eq!(chosen.borrow().as_slice(), &[("menu-a".into(), 0)]);
    v.hide().unwrap();
}
#[test]
fn press_scroll_hide_disable_and_immediate_intents_cancel_old_mouse() {
    let _time = platform();
    let (v, cells, events) = press_fixture(270);
    let h = v.get_row_height();
    let x = v.get_leading() + 100.;
    pointer(&v, x, h * 1.5, true);
    v.invoke_retire();
    cells
        .replace(270, 2, &[(128, track(129)), (129, track(130))])
        .unwrap();
    for i in [128, 129] {
        cells.publish(
            2,
            i,
            track(i as i64 + 1),
            SongCell {
                identity: (i + 1).to_string().into(),
                ready: true,
                ..Default::default()
            },
        );
    }
    v.invoke_scroll_to(-h * 128.);
    let _ = v.window().take_snapshot().unwrap();
    pointer(&v, x, h * 1.5, false);
    assert!(events.borrow().is_empty());
    v.invoke_retire();
    v.invoke_scroll_to(0.);
    cells.replace(270, 3, &[(0, track(1))]).unwrap();
    cells.publish(
        3,
        0,
        track(1),
        SongCell {
            identity: "1".into(),
            ready: true,
            ..Default::default()
        },
    );
    let _ = v.window().take_snapshot().unwrap();
    for hide in [true, false] {
        pointer(&v, x, h * 1.5, true);
        v.invoke_retire();
        if hide {
            v.set_table_visible(false);
            v.set_table_visible(true);
        } else {
            v.set_table_enabled(false);
            v.set_table_enabled(true);
        }
        pointer(&v, x, h * 1.5, false);
        assert!(events.borrow().is_empty());
    }
    // The real Slint PointerExited route emits PointerEvent Cancel while grabbed.
    pointer(&v, 20., h * 1.5, true);
    v.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    pointer(&v, 20., h * 1.5, false);
    assert!(events.borrow().is_empty());
    pointer(&v, 20., h * 1.5, true);
    v.invoke_immediate(0, 0);
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(events.borrow()[0].identity, "1");
    pointer(&v, 20., h * 1.5, false);
    assert_eq!(events.borrow().len(), 1);
    v.hide().unwrap();
}
#[test]
fn press_native_double_click_is_same_release_and_reentrant_retirement_cancels_derivative() {
    let _time = platform();
    let (v, cells, events) = press_fixture(3);
    let h = v.get_row_height();
    let x = v.get_leading() + 190.;
    click(&v, x, h * 1.5);
    click(&v, x, h * 1.5);
    assert_eq!(
        events.borrow().iter().map(|p| p.action).collect::<Vec<_>>(),
        vec![2, 2, 3]
    );
    assert!(events.borrow().iter().all(|p| p.identity == "1"));
    events.borrow_mut().clear();
    let e = events.clone();
    let c = cells.clone();
    let weak = v.as_weak();
    v.on_validated(move |intent| {
        e.borrow_mut().push(intent.clone());
        if intent.action == 2 {
            let v = weak.upgrade().unwrap();
            v.invoke_retire();
            c.replace(3, 2, &[(0, track(2))]).unwrap();
            c.publish(
                2,
                0,
                track(2),
                SongCell {
                    identity: "2".into(),
                    ready: true,
                    ..Default::default()
                },
            );
            v.invoke_retire();
            c.replace(3, 1, &[(0, track(1))]).unwrap();
            c.publish(
                1,
                0,
                track(1),
                SongCell {
                    identity: "1".into(),
                    ready: true,
                    ..Default::default()
                },
            );
        }
    });
    click(&v, x, h * 1.5);
    click(&v, x, h * 1.5);
    assert_eq!(
        events.borrow().iter().map(|p| p.action).collect::<Vec<_>>(),
        vec![2, 2]
    );
    assert!(events.borrow().iter().all(|p| p.identity == "1"));
    v.hide().unwrap();
}

#[derive(Debug, PartialEq, Eq)]
struct KeyAdmission(u64); // deliberately not Clone: original admission moves once
#[derive(Default)]
struct KeyProbe {
    continuation: RefCell<KeyboardContinuation<KeyAdmission>>,
    serial: Cell<u64>,
    navigation: Cell<u64>,
    retired: RefCell<Vec<u64>>,
    trace: RefCell<Vec<&'static str>>,
}
impl KeyProbe {
    fn context(&self, v: &TableHarness) -> KeyboardContext {
        KeyboardContext {
            scope: v.get_scope().to_string(),
            navigation: format!("navigation:{}", self.navigation.get()),
        }
    }
    fn retire(&self) {
        if let Some(admission) = self.continuation.borrow_mut().retire() {
            self.retired.borrow_mut().push(admission.0);
        }
    }
    fn arrive(
        &self,
        v: &TableHarness,
        cells: &TableCells<SongCell>,
    ) -> KeyboardProgress<KeyAdmission> {
        let context = self.context(v);
        let row = self.continuation.borrow().target().and_then(|target| {
            let cell = cells.row_data(target.index as usize)?;
            // Test owner uses a stable logical context and stamped sparse cells;
            // real root must additionally validate its page/scope proof here.
            cell.ready
                .then(|| cell.identity.parse().ok().map(|n| (target.index, track(n))))
                .flatten()
        });
        self.continuation.borrow_mut().advance(&context, row)
    }
}
fn wire_keyboard(v: &TableHarness) -> Rc<KeyProbe> {
    let probe = Rc::new(KeyProbe::default());
    let p = probe.clone();
    let weak = v.as_weak();
    v.on_keyboard_request(move |index, action, scope, display| {
        let v = weak.upgrade().unwrap();
        p.trace.borrow_mut().push("request");
        p.retire();
        if scope != v.get_scope()
            || display != v.get_display()
            || !v.get_table_enabled()
            || !v.get_table_visible()
            || scope.is_empty()
        {
            return true; // refusal MUST NOT fall through and mint a fresh action
        }
        let action = match action {
            2 => KeyboardAction::Select,
            3 => KeyboardAction::Activate,
            _ => return true,
        };
        let serial = p.serial.get() + 1;
        p.serial.set(serial);
        p.continuation
            .borrow_mut()
            .begin(
                KeyboardTarget {
                    context: p.context(&v),
                    index,
                    action,
                },
                KeyAdmission(serial),
            )
            .unwrap();
        true
    });
    let p = probe.clone();
    v.on_keyboard_cancelled(move || p.retire());
    let p = probe.clone();
    v.on_viewport(move || p.trace.borrow_mut().push("viewport"));
    probe
}
fn key_stroke(v: &TableHarness, k: slint::platform::Key) {
    key(v, k.into(), true);
    key(v, k.into(), false);
}
fn keyboard_page(v: &TableHarness, cells: &TableCells<SongCell>, index: i32, incarnation: u64) {
    v.invoke_retire(); // publication-only pointer fence preserves cold keyboard
    let id = track(index as i64 + 1);
    cells
        .replace(270, incarnation, &[(index as usize, id)])
        .unwrap();
    cells.publish(
        incarnation,
        index as usize,
        id,
        SongCell {
            identity: id.get().to_string().into(),
            ready: true,
            ..Default::default()
        },
    );
    v.set_display(format!("page:{incarnation}").into());
    let _ = v.window().take_snapshot().unwrap();
}

#[test]
fn keyboard_cold_end_home_page_and_enter_retain_original_admission_through_arrival() {
    let _time = platform();
    let (v, cells, events) = press_fixture(270);
    v.invoke_focus_table();
    let probe = wire_keyboard(&v);
    for (incarnation, key, action, expected) in [
        (
            2,
            slint::platform::Key::End,
            KeyboardAction::Select,
            Some(269),
        ),
        (
            3,
            slint::platform::Key::Home,
            KeyboardAction::Select,
            Some(0),
        ),
        (
            4,
            slint::platform::Key::PageDown,
            KeyboardAction::Select,
            None,
        ),
        (
            5,
            slint::platform::Key::Return,
            KeyboardAction::Activate,
            None,
        ),
    ] {
        // Remove all cached identities without changing the logical ordered view.
        v.invoke_retire();
        cells.replace(270, incarnation * 10, &[]).unwrap();
        probe.trace.borrow_mut().clear();
        key_stroke(&v, key);
        let target = probe.continuation.borrow().target().cloned().unwrap();
        if let Some(index) = expected {
            assert_eq!(target.index, index);
        }
        assert_eq!(target.action, action);
        assert_eq!(probe.trace.borrow()[0], "request");
        assert!(matches!(
            probe.arrive(&v, &cells),
            KeyboardProgress::Pending
        ));
        let original = probe.serial.get();
        keyboard_page(&v, &cells, target.index, incarnation);
        let KeyboardProgress::Ready(ready) = probe.arrive(&v, &cells) else {
            panic!("lost cold key")
        };
        assert_eq!(ready.admission, KeyAdmission(original));
        assert_eq!(probe.serial.get(), original, "arrival must not re-admit");
        assert_eq!(ready.track, track(target.index as i64 + 1));
        assert_eq!(ready.target, target);
        v.set_current(target.index);
        assert!(matches!(
            probe.arrive(&v, &cells),
            KeyboardProgress::Pending
        ));
        assert!(
            events.borrow().is_empty(),
            "keyboard does not replay pointer intent"
        );
    }
    assert!(probe.retired.borrow().is_empty());
    v.hide().unwrap();
}

#[test]
fn keyboard_superseding_key_and_wrong_page_do_not_dispatch_old_target() {
    let _time = platform();
    let (v, cells, _) = press_fixture(270);
    v.invoke_focus_table();
    let probe = wire_keyboard(&v);
    key_stroke(&v, slint::platform::Key::End);
    let original = probe.serial.get();
    key_stroke(&v, slint::platform::Key::Home);
    assert_eq!(*probe.retired.borrow(), vec![original]);
    let latest = probe.serial.get();
    keyboard_page(&v, &cells, 269, 2);
    assert!(matches!(
        probe.arrive(&v, &cells),
        KeyboardProgress::Pending
    ));
    keyboard_page(&v, &cells, 0, 3);
    let KeyboardProgress::Ready(ready) = probe.arrive(&v, &cells) else {
        panic!()
    };
    assert_eq!((ready.admission.0, ready.track), (latest, track(1)));
    assert_eq!(ready.target.action, KeyboardAction::Select);
    v.invoke_retire();
    cells.replace(270, 4, &[]).unwrap();
    v.invoke_keyboard_row(269, 3);
    let activation = probe.serial.get();
    key_stroke(&v, slint::platform::Key::Space); // cold checkbox still supersedes Play
    assert!(probe.continuation.borrow().target().is_none());
    assert!(probe.retired.borrow().contains(&activation));
    v.hide().unwrap();
}

#[test]
fn keyboard_navigation_aba_scope_hide_and_disable_retire_without_late_action() {
    let _time = platform();
    let (v, cells, _) = press_fixture(270);
    v.invoke_focus_table();
    let probe = wire_keyboard(&v);
    for boundary in 0..4 {
        v.invoke_keyboard_row(269, 3);
        let original = probe.serial.get();
        v.invoke_retire_keyboard(); // synchronous BEFORE publication, including ABA
        if boundary == 0 {
            probe.navigation.set(probe.navigation.get() + 1);
            v.set_scope("other".into());
            v.set_scope("songs-1".into());
        } else if boundary == 1 {
            v.set_scope("other".into());
            probe.navigation.set(probe.navigation.get() + 1);
        } else if boundary == 2 {
            v.set_table_visible(false);
            v.set_table_visible(true);
        } else {
            v.set_table_enabled(false);
            v.set_table_enabled(true);
        }
        keyboard_page(&v, &cells, 269, boundary + 2);
        assert!(matches!(
            probe.arrive(&v, &cells),
            KeyboardProgress::Pending
        ));
        assert!(probe.retired.borrow().contains(&original));
    }
    // Even a missed explicit cancellation fails closed on a nonmatching context.
    v.invoke_keyboard_row(269, 3);
    probe.navigation.set(probe.navigation.get() + 1);
    assert!(matches!(
        probe.arrive(&v, &cells),
        KeyboardProgress::Retired(_)
    ));
    for control in [0, 4, 5, 6] {
        v.invoke_keyboard_row(269, 3);
        let original = probe.serial.get();
        v.invoke_focus_control(control);
        assert!(probe.continuation.borrow().target().is_none());
        assert!(probe.retired.borrow().contains(&original));
        assert!(matches!(
            probe.arrive(&v, &cells),
            KeyboardProgress::Pending
        ));
    }
    v.hide().unwrap();
}

#[test]
fn keyboard_pointer_down_cancels_pending_key_and_never_replays_after_rebind() {
    let time = platform();
    let (v, cells, events) = press_fixture(270);
    let probe = wire_keyboard(&v);
    let weak = v.as_weak();
    v.on_viewport(move || weak.upgrade().unwrap().invoke_retire()); // root-like pointer fence
    v.invoke_keyboard_row(269, 3);
    let h = v.get_row_height();
    let x = v.get_leading() + 190.; // row background, outside Artwork/Title menu
    pointer(&v, x, h * 1.5, true);
    assert!(probe.continuation.borrow().target().is_none());
    // Pointer Down A is cancelled before A->B->A publication; no cold key lane
    // can convert its later release into selection/play of the rebound cell.
    keyboard_page(&v, &cells, 1, 2);
    keyboard_page(&v, &cells, 0, 3);
    pointer(&v, x, h * 1.5, false);
    assert!(events.borrow().is_empty());
    assert!(matches!(
        probe.arrive(&v, &cells),
        KeyboardProgress::Pending
    ));
    click(&v, x, h * 1.5);
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(
        (
            events.borrow()[0].action,
            events.borrow()[0].identity.as_str()
        ),
        (2, "1")
    );
    assert!(
        v.get_list_focused(),
        "validated row pointer must focus the table"
    );
    assert_eq!(v.get_first_row(), 0);
    assert!(v.get_visible_count() > 0);
    assert_eq!(
        probe.serial.get(),
        1,
        "pointer must not mint keyboard authority"
    );
    events.borrow_mut().clear();
    time.set(Duration::from_secs(1));
    click(&v, x, h * 1.5);
    click(&v, x, h * 1.5);
    assert_eq!(
        events.borrow().iter().map(|p| p.action).collect::<Vec<_>>(),
        vec![2, 2, 3],
        "ordinary visible row focus must preserve the accepted native derivative"
    );
    events.borrow_mut().clear();
    time.set(Duration::from_secs(2));
    v.invoke_scroll_to(-h * 0.5);
    let _ = v.window().take_snapshot().unwrap();
    assert!(v.get_scroll_y() < -h * 0.4);
    click(&v, x, h * 1.25); // visible bottom quarter of clipped row0
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(events.borrow()[0].identity, "1");
    assert!(v.get_list_focused());
    assert!(
        (v.get_scroll_y() + h * 0.5).abs() < 0.5,
        "Pointer focus keeps the clicked row under the pointer"
    );
    v.hide().unwrap();
}

#[test]
fn native06_action_retirement_dirty_edge_survives_old_reply_and_keeps_live_capture() {
    let sb = crate::test_support::Sandbox::new("native06-table-reclaim-edge");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 270).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut ctl = TableActions::default();
    open(&worker, &mut ctl);
    let original_scope = ctl.scope().unwrap();
    ctl.focused = Some(track(9));
    let req = ctl.click(track(1), true, false).unwrap();
    request(&worker, &mut ctl, req);
    let req = ctl.open_menu(CaptureKind::SingleRow(track(270))).unwrap();
    request(&worker, &mut ctl, req);
    let original_menu = ctl.menu().unwrap();
    ctl.action_retired();
    assert!(ctl.reclaiming() && ctl.pending());
    assert!(matches!(
        ctl.open_menu(CaptureKind::Checked),
        Err(Refusal::Busy)
    ));
    let (local, req) = ctl.next().unwrap();
    assert!(matches!(req, Request::Reclaim));
    worker
        .try_collection(local, CR::Selection(req), Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    let CP::Selection(response @ Response::Reclaimed(progress)) = reply.result().unwrap() else {
        panic!()
    };
    assert!(!progress.pending && progress.removed_rows == 0);
    // A later retirement notification cannot be cleared by this older result.
    ctl.action_retired();
    ctl.accept(local, response).unwrap();
    drop(reply);
    assert!(ctl.reclaiming() && ctl.pending());
    assert!(matches!(
        ctl.click(track(1), false, false),
        Err(Refusal::Busy)
    ));
    let req = ctl.next().unwrap();
    assert!(matches!(req.1, Request::Reclaim));
    request(&worker, &mut ctl, req);
    assert!(!ctl.reclaiming() && !ctl.pending());
    assert_eq!(ctl.scope(), Some(original_scope));
    assert_eq!(ctl.menu(), Some(original_menu));
    assert_eq!(
        ctl.target(original_menu.serial, Action::AddQueue),
        Ok(original_menu.token)
    );
    assert_eq!(ctl.focused, Some(track(9)));
    let (local, req) = ctl.inspect(track(1)).unwrap();
    worker
        .try_collection(local, CR::Selection(req), Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    let CP::Selection(response @ Response::Point(point)) = reply.result().unwrap() else {
        panic!()
    };
    assert!(point.checked);
    ctl.accept(local, response).unwrap();
    drop(reply);
    ctl.leave();
    while let Some(req) = ctl.next() {
        request(&worker, &mut ctl, req);
    }
    assert!(ctl.quiescent());
    worker.shutdown().unwrap();
}

//! Bounded viewport and original SQL/application ownership; no local paging controls.
use super::*;
pub(super) use kouphonic::source_viewport;
use source_viewport::{Action, Catalog, Request, SourceViewport};
pub(super) struct Binding {
    data_revision: u64,
    owner: SourceViewport,
    pending: Option<Request>,
    range: std::ops::Range<usize>,
    shown: Option<(Catalog, std::ops::Range<usize>, Vec<u64>)>,
    blocked: bool,
}
pub(super) fn register(
    view: &MainWindow,
    app: &Rc<Application>,
    state: &Rc<RefCell<DisplayState>>,
) -> Rc<RefCell<Binding>> {
    let binding = Rc::new(RefCell::new(Binding {
        data_revision: 0,
        owner: SourceViewport::new(Catalog {
            incarnation: 0,
            membership: 0,
            count: 0,
        }),
        pending: None,
        range: 0..0,
        shown: None,
        blocked: false,
    }));
    let b = binding.clone();
    let weak = view.as_weak();
    view.on_source_demand(move |first, count, _focus| {
        if let Some(v) = weak.upgrade() {
            let mut b = b.borrow_mut();
            let range = b
                .owner
                .demand(first.max(0) as usize, count.clamp(1, 56) as usize);
            if b.range != range {
                b.blocked = false;
            }
            b.range = range;
            v.set_source_window_first(b.range.start as i32);
        }
    });
    let weak = view.as_weak();
    let a = app.clone();
    let st = state.clone();
    let b = binding.clone();
    view.on_source_remove(move |id, request| {
        if let (Some(v), Ok(id), Ok(request)) =
            (weak.upgrade(), id.parse::<i64>(), request.parse::<u64>())
        {
            if v.get_collection_recovery_visible() { return; }
            let b = b.borrow();
            let action = Action {
                id,
                request,
                catalog: b.owner.catalog(),
            };
            if b.owner.accepts(action)
                && let Some(path) = b
                    .owner
                    .pages()
                    .find(|p| p.request.serial == request)
                    .and_then(|p| p.rows.iter().find(|r| r.id == id))
                    .map(|r| r.path.clone())
            {
                send(&a, &v, &st, Command::WindowSourceRemoval { action, path });
            }
        }
    });
    for confirm in [false, true] {
        let weak = view.as_weak();
        let a = app.clone();
        let st = state.clone();
        let action = move |token: SharedString| {
            if let Some(v) = weak.upgrade() {
                if v.get_collection_recovery_visible() { return; }
                let accepted = if let Ok(value) = token.parse::<u64>() { send(
                    &a,
                    &v,
                    &st,
                    if confirm {
                        Command::ConfirmSourceRemoval { token: value }
                    } else {
                        Command::CancelSourceRemoval { token: value }
                    },
                ) } else { false };
                v.invoke_source_removal_admission(token, accepted);
            }
        };
        if confirm {
            view.on_source_confirm(action)
        } else {
            view.on_source_cancel(action)
        }
    }
    binding
}
pub(super) fn present_viewport(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    binding: &RefCell<Binding>,
    app: &Application,
) {
    let source = &snapshot.sources;
    let mut b = binding.borrow_mut();
    if b.data_revision != source.data_revision {
        view.set_source_rows(ModelRc::default());
        b.owner.refresh_data();
        b.shown = None;
        b.blocked = false;
        b.data_revision = source.data_revision;
    }
    // Display strings and catalog/request authority do not depend on geometry.
    // Slint reflows rows and retires held pointer gestures on width/font changes;
    // retain the bounded pages so resizing never starts a replacement SQL read.
    if let Some(catalog) = source.catalog {
        if b.owner.catalog() != catalog {
            let prior = b.owner.catalog();
            view.set_source_rows(ModelRc::default());
            b.owner.replace_catalog(catalog);
            b.shown = None;
            b.blocked = false;
            let first = source
                .anchor
                .map(|a| a.rank)
                .unwrap_or_else(|| view.get_source_viewport_first().max(0) as usize);
            let count = view.get_source_viewport_count().clamp(1, 56) as usize;
            b.range = b.owner.demand(first, count);
            if prior.incarnation == catalog.incarnation && source.anchor.is_some() {
                view.invoke_anchor_source(first as i32);
            }
        }
        view.set_source_total(catalog.count.min(i32::MAX as usize) as i32);
        view.set_source_catalog(format!("{}:{}", catalog.incarnation, catalog.membership).into());
    }
    if let Some(request) = b.pending.as_ref() {
        let serial = request.fetch.serial;
        if let Some(window) = source
            .windows
            .iter()
            .find(|w| w.request.fetch.serial == serial)
        {
            let mut retained = [0; 2];
            for (i, id) in b
                .owner
                .pages()
                .map(|p| p.request.serial)
                .chain(std::iter::once(serial))
                .take(2)
                .enumerate()
            {
                retained[i] = id;
            }
            if app
                .try_command(Command::SourceWindowConsumed { serial, retained })
                .is_ok()
            {
                let request = b.pending.take().unwrap();
                if window.data_revision < b.data_revision {
                    b.owner.failed(request);
                } else {
                    b.owner.complete(request, window.first, window.rows.clone());
                }
                b.shown = None;
            }
        } else if source.window_failed == Some(serial) {
            let request = b.pending.take().unwrap();
            b.owner.failed(request);
            b.shown = None;
            b.blocked = true;
        }
    }
    let key = (
        b.owner.catalog(),
        b.range.clone(),
        b.owner
            .pages()
            .map(|p| p.request.serial)
            .collect::<Vec<_>>(),
    );
    if b.shown.as_ref() != Some(&key) {
        view.set_source_rows(ModelRc::default());
        if let Some(rows) = ViewportRows::new(&b.owner, b.range.clone()) {
            view.set_source_rows(ModelRc::new(rows));
            view.set_source_window_first(b.range.start as i32);
            view.set_source_rows_catalog(view.get_source_catalog());
            b.shown = Some(key);
        }
    }
    // Suspend demand while hidden. Existing requests still retire by exact reply.
    if view.get_section() == 2
        && view.get_settings_category() == 0
        && !view.get_closing()
        && !b.blocked
        && b.pending.is_none()
        && b.range.clone().any(|rank| !b.owner.loaded(rank))
    {
        // Release rich root copies before the bounded policy attempts eviction.
        view.set_source_rows(ModelRc::default());
        b.shown = None;
        if let Some(request) = b.owner.next_request() {
            let mut retained = [0; 2];
            for (i, page) in b.owner.pages().take(2).enumerate() {
                retained[i] = page.request.serial;
            }
            if app
                .try_command(Command::SourceWindow {
                    request: request.clone(),
                    retained,
                })
                .is_ok()
            {
                b.pending = Some(request);
            } else {
                b.owner.failed(request);
            }
        }
        if let Some(rows) = ViewportRows::new(&b.owner, b.range.clone()) {
            view.set_source_rows(ModelRc::new(rows));
            view.set_source_window_first(b.range.start as i32);
            view.set_source_rows_catalog(view.get_source_catalog());
        }
    }
    view.set_source_pending(source.pending);
    view.set_source_message(source.message.as_ref().into());
    view.set_source_confirm_path(
        source
            .confirmation
            .as_ref()
            .map_or("", |c| c.path.as_ref())
            .into(),
    );
    view.set_source_confirm_token(
        source
            .confirmation
            .as_ref()
            .map(|c| c.token.to_string())
            .unwrap_or_default()
            .into(),
    );
    view.set_source_confirm_open(source.confirmation.is_some());
}
/// Historical snapshot fixtures still exercise the explicitly retained headless
/// one-page API. This adapter is absent from the production application.
#[cfg(test)]
pub(super) fn present(view: &MainWindow, snapshot: &ApplicationSnapshot) {
    let s = &snapshot.sources;
    if view.get_source_page_request() != s.page_request.to_string() {
        let rows = s
            .page
            .as_ref()
            .map(|p| {
                p.sources
                    .iter()
                    .map(|r| SourceRow {
                        id: r.id.get().to_string().into(),
                        request: s.page_request.to_string().into(),
                        path: r.path.as_str().into(),
                        name: r.path.as_str().into(),
                        kind: format!("{:?}", r.kind).into(),
                        details: format!("{:?}", r.status).into(),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        view.set_source_total(rows.len() as i32);
        view.set_source_rows(ModelRc::new(slint::VecModel::from(rows)));
        view.set_source_page_request(s.page_request.to_string().into());
    }
    view.set_source_pending(s.pending);
    view.set_source_message(s.message.as_ref().into());
    view.set_source_confirm_path(
        s.confirmation
            .as_ref()
            .map_or("", |c| c.path.as_ref())
            .into(),
    );
    view.set_source_confirm_token(
        s.confirmation
            .as_ref()
            .map(|c| c.token.to_string())
            .unwrap_or_default()
            .into(),
    );
    view.set_source_confirm_open(s.confirmation.is_some());
}
pub(super) struct ViewportRows {
    rows: Vec<SourceRow>,
    _leases: Vec<source_viewport::SourceProjectionLease>,
    tracker: slint::ModelNotify,
}
impl ViewportRows {
    /// None means old UI/accessibility models must actually retire first.
    pub(super) fn new(
        owner: &source_viewport::SourceViewport,
        range: std::ops::Range<usize>,
    ) -> Option<Self> {
        let first = range.start;
        let count = range.len().min(64);
        let pages = owner
            .pages()
            .filter(|p| p.first < first + count && p.first + p.rows.len() > first)
            .collect::<Vec<_>>();
        let leases = pages
            .iter()
            .map(|p| p.reserve_projection())
            .collect::<Option<Vec<_>>>()?;
        let rows = (first..first + count)
            .map(|rank| {
                let Some(page) = pages
                    .iter()
                    .find(|p| rank >= p.first && rank < p.first + p.rows.len())
                else {
                    return SourceRow {
                        name: "Loading source…".into(),
                        ..Default::default()
                    };
                };
                let row = &page.rows[rank - page.first];
                SourceRow {
                    id: row.id.to_string().into(),
                    request: page.request.serial.to_string().into(),
                    name: row.name.as_str().into(),
                    path: row.path.as_str().into(),
                    kind: row.kind.as_str().into(),
                    details: row.details.as_str().into(),
                }
            })
            .collect();
        Some(Self {
            rows,
            _leases: leases,
            tracker: slint::ModelNotify::default(),
        })
    }
}
impl Model for ViewportRows {
    type Data = SourceRow;
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_data(&self, index: usize) -> Option<SourceRow> {
        self.rows.get(index).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.tracker
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
#[cfg(test)]
mod integration_tests {
    use super::*;
    #[test]
    fn integration_review_source_rows_refresh_status_and_count_without_catalog_mutation() {
        use crate::{
            application::library_maintenance::LibraryReadIntent, database::Database,
            test_support::Sandbox, worker::SourceKind,
        };
        let sb = Sandbox::new("source-data-currency");
        let folder = sb.paths.root().join("new-members");
        std::fs::create_dir(&folder).unwrap();
        let absent = sb.paths.root().join("missing-registration.wav");
        let db = Database::open(sb.paths.clone()).unwrap();
        for (kind, path) in [
            (SourceKind::File, absent),
            (SourceKind::Folder, folder.clone()),
        ] {
            // Seed the same registration spelling used by the importer. The
            // AppPaths root is canonical (extended Windows prefix); importer
            // registration spelling removes that prefix before persistence.
            let spelling = path.to_string_lossy();
            let text = spelling.strip_prefix("\\\\?\\").unwrap_or(&spelling);
            let raw = text
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            let key = crate::import_source::identify_directory(&path)
                .map(|s| s.path_key)
                .unwrap_or_default();
            let scan = db.begin_source(kind, &key, &raw).unwrap();
            db.finish_source_status(scan, 1).unwrap();
        }
        db.close().unwrap();
        let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
        let view = super::super::tests::isolated_component();
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        view.set_ready(true);
        view.set_section(2);
        view.show().unwrap();
        let state = Rc::new(RefCell::new(DisplayState::default()));
        let binding = register(&view, &app, &state);
        let stage = std::cell::Cell::new("initial");
        let wait = |test: &mut dyn FnMut() -> bool| {
            let start = std::time::Instant::now();
            while !test() {
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "stage={} rows={:?} binding={:?} snapshot={:?}",
                    stage.get(),
                    (0..view.get_source_rows().row_count())
                        .filter_map(|n| view.get_source_rows().row_data(n))
                        .map(|r| (r.id, r.details))
                        .collect::<Vec<_>>(),
                    (
                        binding.borrow().owner.catalog(),
                        binding.borrow().data_revision,
                        binding.borrow().range.clone(),
                        binding.borrow().pending.as_ref().map(|r| r.fetch.serial),
                        binding.borrow().blocked
                    ),
                    app.snapshot()
                        .map(|s| (s.sources, s.library_read, s.import, s.error))
                );
                if let Some(snapshot) = app.snapshot() {
                    present_viewport(&view, &snapshot, &binding, &app);
                }
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
                std::thread::yield_now();
            }
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wait(&mut || {
                view.get_source_rows().row_count() >= 2
                    && view
                        .get_source_rows()
                        .row_data(0)
                        .is_some_and(|r| r.details.contains("Ready"))
                    && app.snapshot().is_some_and(|s| s.fields.ready())
            });
            let catalog = binding.borrow().owner.catalog();
            let data = binding.borrow().data_revision;
            let old = view.get_source_rows().row_data(0).unwrap();
            let model = view.get_source_rows();
            let serials = binding.borrow().owner.pages().map(|p| p.request.serial).collect::<Vec<_>>();
            for (width, height, font, scale) in [
                (900., 650., 14., 1.), (1100., 750., 14., 1.),
                (624., 700., 40., 1.25), (1000., 700., 14., 1.),
            ] {
                view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: scale });
                view.window().set_size(slint::LogicalSize::new(width, height));
                view.set_song_font_size(font);
                for _ in 0..3 {
                    present_viewport(&view, &app.snapshot().unwrap(), &binding, &app);
                    slint::platform::update_timers_and_animations();
                    view.window().take_snapshot().unwrap();
                    assert_eq!(view.get_source_rows(), model, "geometry retains the original rich model");
                    for index in 0..2 {
                        let row = view.get_source_rows().row_data(index).unwrap();
                        assert!(!row.id.is_empty());
                        assert_ne!(row.name, "Loading source…");
                    }
                    assert!(binding.borrow().pending.is_none(), "geometry must not request SQL replacement");
                    assert_eq!(binding.borrow().owner.pages().map(|p| p.request.serial).collect::<Vec<_>>(), serials);
                }
            }
            drop(model);
            assert!(
                view.get_source_rows()
                    .row_data(1)
                    .unwrap()
                    .details
                    .contains("0 tracks")
            );
            crate::import::tests::tagged_wav(
                &folder.join("discovered.wav"),
                "Owned generated metadata",
            );
            stage.set("maintenance");
            let token = app.snapshot().unwrap().library_read.saved_token;
            app.try_library_read(LibraryReadIntent::ForceAll(token))
                .unwrap();
            wait(&mut || {
                view.get_source_rows()
                    .row_data(0)
                    .is_some_and(|r| r.details.contains("Offline"))
                    && view
                        .get_source_rows()
                        .row_data(1)
                        .is_some_and(|r| r.details.contains("1 tracks"))
                    && app
                        .snapshot()
                        .is_some_and(|s| s.import.retired && s.import.request_id > 0)
            });
            assert_eq!(binding.borrow().owner.catalog(), catalog);
            assert!(binding.borrow().data_revision > data);
            assert_eq!(view.get_source_viewport_first(), 0);
            assert!(
                binding.borrow().owner.reserved_bytes() <= 2 * source_viewport::PAGE_RESERVATION
            );
            assert!(view.get_source_rows().row_count() <= 64);
            view.invoke_source_remove(old.id, old.request);
            assert!(!view.get_source_confirm_open());
        }));
        stage.set("close");
        view.set_closing(true);
        app.request_close();
        wait(&mut || app.is_finished());
        view.hide().unwrap();
        drop(binding);
        drop(view);
        drop(state);
        Rc::try_unwrap(app)
            .ok()
            .expect("original application")
            .join()
            .unwrap();
        if let Err(error) = outcome {
            std::panic::resume_unwind(error);
        }
    }
    #[test]
    fn settings_library_integration_actual_source_root_traverses_evicted_pages_and_removes_captured_identity()
     {
        use crate::{database::Database, test_support::Sandbox, worker::SourceKind};
        let sb = Sandbox::new("composed-source-viewport");
        let db = Database::open(sb.paths.clone()).unwrap();
        for i in 0..97 {
            let path = format!("D:\\Generated\\source-{i:03}");
            let raw = path
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            db.begin_source(SourceKind::Folder, path.as_bytes(), &raw)
                .unwrap();
        }
        db.close().unwrap();
        let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
        let view = super::super::tests::isolated_component();
        let state = Rc::new(RefCell::new(DisplayState::default()));
        let binding = register(&view, &app, &state);
        view.window().set_size(slint::LogicalSize::new(1000., 700.));
        view.set_ready(true);
        view.set_section(2);
        view.set_settings_category(0);
        view.set_collection_motion(false);
        view.show().unwrap();
        let stage = Cell::new("initial");
        let wait = |check: &mut dyn FnMut() -> bool| {
            let start = std::time::Instant::now();
            while !check() {
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "stage={} catalog={:?} range={:?} pending={:?} blocked={} slots={} pages={:?} source={:?}",
                    stage.get(),
                    binding.borrow().owner.catalog(),
                    binding.borrow().range,
                    binding.borrow().pending.as_ref().map(|r| r.fetch),
                    binding.borrow().blocked,
                    binding.borrow().owner.reserved_bytes(),
                    binding
                        .borrow()
                        .owner
                        .pages()
                        .map(|p| (p.first, p.rows.len(), p.request.serial))
                        .collect::<Vec<_>>(),
                    app.snapshot().map(|s| (
                        s.sources.pending,
                        s.sources.window_failed,
                        s.sources.windows.len(),
                        s.sources.message.clone()
                    ))
                );
                if let Some(snapshot) = app.snapshot() {
                    present_viewport(&view, &snapshot, &binding, &app);
                }
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
                std::thread::yield_now();
            }
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wait(&mut || {
                binding.borrow().owner.catalog().count == 97 && binding.borrow().owner.loaded(0)
            });
            for rank in [96, 48, 0, 80, 32, 0] {
                stage.set("far traversal");
                eprintln!("SOURCE_ROOT requested rank {rank}");
                view.invoke_anchor_source(rank);
                slint::platform::update_timers_and_animations();
                view.invoke_source_demand(rank, 6, -1);
                wait(&mut || binding.borrow().owner.loaded(rank as usize));
                assert!(
                    binding.borrow().owner.reserved_bytes()
                        <= 2 * source_viewport::PAGE_RESERVATION
                );
                assert!(view.get_source_rows().row_count() <= 64);
            }
            let b = binding.borrow();
            let page = b
                .owner
                .pages()
                .find(|p| p.rows.iter().any(|r| r.id == 1))
                .unwrap();
            let token = page.request.serial;
            drop(b);
            stage.set("confirmation");
            view.invoke_source_remove("1".into(), token.to_string().into());
            wait(&mut || view.get_source_confirm_open());
            let confirmation = view.get_source_confirm_token();
            stage.set("recovery cover");
            view.set_collection_recovery_notice("Generated recovery cover".into());
            assert!(view.get_collection_recovery_visible());
            view.invoke_source_confirm(confirmation.clone());
            view.invoke_source_cancel(confirmation.clone());
            view.invoke_source_remove("1".into(),token.to_string().into());
            // The next original FIFO command is a barrier after the attempted
            // callbacks. Covered actions must not consume the real confirmation.
            let request_id=app.snapshot().unwrap().query_request_id+1;
            app.try_command(Command::QueryRequest { query:crate::query::Query::new("recovery-barrier",crate::query::Direction::Ascending).unwrap(),request_id }).unwrap();
            wait(&mut || app.snapshot().is_some_and(|s|s.query_request_id==request_id));
            assert_eq!(binding.borrow().owner.catalog().count,97);
            assert!(view.get_source_confirm_open());
            assert_eq!(view.get_source_confirm_token(),confirmation);
            view.invoke_dismiss_collection_recovery();
            stage.set("removal");
            view.invoke_source_confirm(confirmation);
            wait(&mut || binding.borrow().owner.catalog().count == 96);
            view.invoke_source_remove("1".into(), token.to_string().into());
            assert!(!view.get_source_confirm_open());
        }));
        view.set_closing(true);
        app.request_close();
        wait(&mut || app.is_finished());
        view.hide().unwrap();
        drop(binding);
        drop(view);
        drop(state);
        Rc::try_unwrap(app)
            .ok()
            .expect("original application")
            .join()
            .unwrap();
        if let Err(error) = outcome {
            std::panic::resume_unwind(error);
        }
    }
}

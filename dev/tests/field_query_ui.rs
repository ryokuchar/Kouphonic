// GPL-3.0-only. Isolated real Slint components, generated pages, no native app.
// The library test target owns the composed UI fixture and allocation counter.
macro_rules! library_fixture_tests {
    ($($item:item)*) => {};
}

#[allow(dead_code)]
#[path = "../../src/ui/table_cells.rs"]
mod cells_adapter;
#[allow(dead_code)]
#[path = "../../src/ui/field_settings.rs"]
mod field_settings;
#[allow(dead_code)]
#[path = "../../src/ui/field_groups.rs"]
mod group_adapter;
#[allow(dead_code)]
#[path = "../../src/ui/field_table.rs"]
mod table_adapter;
// Compilation-only shape for the unused retained-width adapter in this isolated
// component harness. Composed width tests use the actual private Coordinator
// proof; no test here constructs or admits this fixture as production authority.
mod collections_binding {
    use kouphonic::library_fields::projection::ProjectionStamp;
    pub struct WidthAdoption {
        old: ProjectionStamp,
        new: ProjectionStamp,
        count: u64,
    }
    impl WidthAdoption {
        pub fn old_projection(&self) -> ProjectionStamp {
            self.old
        }
        pub fn new_projection(&self) -> ProjectionStamp {
            self.new
        }
        pub fn count(&self) -> u64 {
            self.count
        }
    }
}
use kouphonic::{
    library_fields::{
        FieldId, FieldRegistry,
        projection::{ProjectionStamp, RegistryStamp},
    },
    page::{FieldColumns, FieldUiBudget, PageBudget},
    query::{Direction, GroupId, Query, TrackId},
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
slint::slint! {
    export { FieldCell } from "../../src/field_table_types.slint";
    import { SharedSongTable,SongCell,FieldTableColumn,FieldTableRow } from "../../src/song_table.slint";
    import { FieldTableHeader } from "../../src/field_table_header.slint";
    import { FieldGroupBrowser,FieldValueOverviewEntry,GroupValueEntry,GroupFieldRow,GroupValueRow } from "../../src/field_group_browser.slint";
    import { SongPress } from "../../src/song_press.slint";
    export component TableHarness inherits Window {
        preferred-width:640px; preferred-height:500px; min-width:0px; min-height:0px; max-width:20000px; max-height:20000px;
        in-out property <float> font-size:14; default-font-size:root.font-size * 1px;
        in property <[FieldTableColumn]> columns;
        in property <[FieldTableRow]> rows;
        in property <[SongCell]> cells;
        in property <[StandardListViewItem]> items;
        in-out property <string> scope:"s1";
        in-out property <string> display:"d1";
        in-out property <string> header-authority:"h1";
        in-out property <bool> geometry-interactive:true;
        in-out property <float> geometry-scale:1;
        in-out property <string> receipt;
        in-out property <length> ancestor-clip-width:root.width;
        in-out property <bool> dynamic:true;
        in-out property <bool> shown:true;
        in-out property <bool> detail;
        in-out property <string> sort-field:"1";
        in-out property <length> horizontal;
        out property <float> row-height:table.row-height / 1px;
        out property <float> body-height:table.row-visible-height / 1px;
        out property <float> footer-height:table.footer-height / 1px;
        out property <float> content-width:table.content-width / 1px;
        out property <float> first-width:table.effective-width(0);
        out property <float> second-left:table.effective-left(1);
        out property <bool> resizing:table.resize-active;
        out property <float> table-left:table.absolute-position.x / 1px;
        out property <float> table-width:table.width / 1px;
        out property <float> clip-left:clipper.absolute-position.x / 1px;
        public function cancel-geometry() {table.cancel-header-geometry();}
        public function cancel-resize() -> bool {return table.cancel-active-resize();}
        public function outcome(request:string,status:int) {table.width-outcome(request,status);}
        out property <float> leading-width:table.leading-width / 1px;
        out property <float> body-width:table.row-visible-width / 1px;
        out property <float> body-top:table.body-y / 1px;
        out property <float> body-left:table.body-x / 1px;
        out property <int> realized:table.visible-count;
        out property <int> first-row:table.first-row;
        out property <int> focused-header:table.focused-header;
        out property <bool> header-visible:table.focused-header-visible;
        out property <float> scroll-y:table.scroll-y / 1px;
        in-out property <int> current:-1;
        callback sorted(string,string,string);
        callback resized(string,float,string,string);
        callback intent(SongPress);
        public function focus-header(index:int) {table.focus-header(index);}
        public function focus-rows() {table.focus-table();}
        public function scroll(y:float) {table.scroll-to(y * 1px);}
        public function activate-row(index:int,action:int,shift:bool) {table.immediate-row(index,action,shift);}
        clipper := Rectangle {
        x:0px;y:0px;width:root.ancestor-clip-width;height:root.height;clip:true;
        table := SharedSongTable {
            x:0px;y:0px;
            width:root.width; height:root.height; dynamic-fields:root.dynamic; detail:root.detail;
            geometry-clip:{x:clipper.absolute-position.x,y:clipper.absolute-position.y,width:clipper.width,height:clipper.height};
            visible:root.shown;
            field-columns:root.columns; field-data:root.rows; cells:root.cells; model:root.items;
            scope:root.scope; display:root.display; header-authority:root.header-authority;geometry-interactive:root.geometry-interactive;geometry-scale:root.geometry-scale; sort-field:root.sort-field; current-item <=> root.current;
            selection-ready:true; content-x <=> root.horizontal;
            field-sort(token,scope,display) => {root.sorted(token,scope,display);}
            field-column-resized(token,width,scope,display) => {root.resized(token,width,scope,display);return root.receipt;}
            press-validate(intent) => {return intent;}
            press-begin(intent) => {return "receipt";}
            press-consume(ticket,intent) => {return intent;}
            press-retired => {return "boundary";}
            intent(intent,x,y) => {root.intent(intent);}
        }
        }
    }
    export component HeaderHarness inherits Window {
        width:240px; height:44px;
        in-out property <string> token:"1";
        in-out property <string> scope:"s1";
        in-out property <string> display:"d1";
        in-out property <float> column-width:240;
        in-out property <int> epoch;
        in-out property <length> offset;
        in-out property <float> clip-width:240;
        callback sorted(string,string,string);
        callback resized(string,float,string,string);
        public function begin() {header.begin();}
        public function release() {header.release();}
        public function drag-begin(x:float) {header.drag-begin(x * 1px);}
        public function drag-end(x:float) {header.drag-end(x * 1px);}
        public function focus-header() {header.focus();}
        public function captured-current() -> bool {return header.captured-current();}
        header := FieldTableHeader {width:parent.width; height:parent.height; geometry-epoch:root.epoch;geometry-offset:root.offset;gesture-clip:{x:0px,y:0px,width:root.clip-width * 1px,height:root.height}; column:{token:root.token,label:"Title",width:root.column-width};scope:root.scope;display:root.display;sorted(token,scope,display) => {root.sorted(token,scope,display);}resized(token,width,scope,display) => {root.resized(token,width,scope,display);}}
    }
    export component BrowserHarness inherits Window {
        preferred-width:600px; preferred-height:500px; min-width:0px; min-height:0px; max-width:20000px; max-height:20000px;
        in property <[GroupFieldRow]> fields;
        in property <[GroupValueRow]> values;
        in-out property <string> scope:"s1";
        in-out property <string> display:"d1";
        in-out property <bool> loading;
        in-out property <bool> has-more;
        in-out property <bool> shuffle-available;
        in-out property <string> error;
        in-out property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        out property <int> realized:browser.realized-values;
        out property <int> focused:browser.focused-value;
        out property <int> first-realized:browser.first-realized-value;
        out property <bool> pending-focus:browser.focus-transfer-pending;
        out property <float> body-x:browser.body-rect.x / 1px;
        out property <float> body-height:browser.body-rect.height / 1px;
        out property <float> footer-y:browser.footer-rect.y / 1px;
        out property <float> footer-height:browser.footer-rect.height / 1px;
        out property <float> focus-top:browser.focused-control-rect.y / 1px;
        out property <float> focus-height:browser.focused-control-rect.height / 1px;
        out property <float> row-height:browser.row-height / 1px;
        callback opened(string,string,string);
        callback action(string,int,string,string);
        callback more(string,string);
        public function next() {browser.request-more();}
        public function focus-value(index:int) {browser.focus-value(index);}
        browser := FieldGroupBrowser {width:parent.width;height:parent.height;fields:root.fields;values:root.values;field-token:"2";field-label:"Artist";scope:root.scope;display:root.display;available:true;loading:root.loading;has-more:root.has-more;error:root.error;shuffle-available:root.shuffle-available;group-opened(token,scope,display) => {root.opened(token,scope,display);}group-action(token,action,scope,display) => {root.action(token,action,scope,display);}more(scope,display) => {root.more(scope,display);}}
    }
    export component ValueRowHarness inherits Window {
        preferred-width:600px; preferred-height:180px; min-width:0px; min-height:0px; max-width:20000px; max-height:20000px;
        in-out property <float> font-size:14; default-font-size:root.font-size * 1px;
        in-out property <string> token:"10";
        in-out property <string> field:"2";
        in-out property <string> scope:"s1";
        in-out property <string> display:"d1";
        in-out property <bool> enabled:true;
        in-out property <bool> shuffle-available:true;
        out property <float> row-height:entry.height / 1px;
        out property <float> unit:entry.unit / 1px;
        out property <float> name-width:entry.name-rect.width / 1px;
        out property <float> action-x:entry.actions-rect.x / 1px;
        out property <float> action-y:entry.actions-rect.y / 1px;
        out property <float> action-unit:entry.action-unit / 1px;
        callback opened(string,string,string);
        callback action(string,int,string,string);
        entry := FieldValueOverviewEntry {
            x:0px; y:0px; width:parent.width; row-data:{token:root.token,label:"Unknown 音楽",missing:true,count:"1234"}; field:root.field;scope:root.scope;display:root.display;enabled:root.enabled;shuffle-available:root.shuffle-available;
            opened(token,scope,display)=>{root.opened(token,scope,display);}
            action(token,action,scope,display)=>{root.action(token,action,scope,display);}
        }
    }
    export component GroupEntryHarness inherits Window {
        width:300px;height:44px;
        in-out property <string> token:"10";
        in-out property <string> field:"2";
        in-out property <string> display:"d1";
        callback opened(string,string,string);
        public function begin() {entry.begin();}
        public function release() {entry.release();}
        entry := GroupValueEntry {width:parent.width;height:parent.height;row-data:{token:root.token,label:"Unknown",missing:true,count:"1"};field:root.field;scope:"s1";display:root.display;opened(token,scope,display) => {root.opened(token,scope,display);}}
    }
}
#[path = "rendering_table.rs"]
mod rendering_table;
fn platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform;
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
}
fn render(view: &impl ComponentHandle, width: u32, height: u32) {
    view.window()
        .set_size(slint::PhysicalSize::new(width, height));
    view.show().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn stamp() -> ProjectionStamp {
    ProjectionStamp {
        registry: RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 7,
        scope_id: 8,
        scope_revision: 7,
        display_generation: 9,
    }
}
fn page(
    start: u64,
    count: usize,
    registry: &FieldRegistry,
    budget: &FieldUiBudget,
) -> Rc<table_adapter::ProjectedPage> {
    let mut builder = PageBudget::new()
        .reserve_fields(FieldColumns::from_registry(registry).unwrap())
        .unwrap();
    let text = "😀".repeat(1024);
    let values = vec![text.as_str(); FieldColumns::from_registry(registry).unwrap().len()];
    for index in 0..count {
        builder
            .push(
                TrackId::new((start + index as u64 + 1) as i64).unwrap(),
                start + index as u64,
                index % 2 == 0,
                &values,
            )
            .unwrap();
    }
    let page = builder.finish(stamp(), start, count, None);
    table_adapter::ProjectedPage::new(&page, start, budget).unwrap()
}
#[test]
fn field_query_ui_header_press_resize_and_stale_publication() {
    platform();
    let view = HeaderHarness::new().unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    view.on_sorted(move |token, scope, display| {
        sink.borrow_mut()
            .push((token.to_string(), scope.to_string(), display.to_string()))
    });
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let sink = sizes.clone();
    view.on_resized(move |token, width, scope, display| {
        sink.borrow_mut().push((
            token.to_string(),
            width,
            scope.to_string(),
            display.to_string(),
        ))
    });
    render(&view, 240, 44);
    view.invoke_begin();
    view.set_token("2".into());
    view.set_display("d2".into());
    view.invoke_release();
    assert!(calls.borrow().is_empty());
    view.invoke_begin();
    view.invoke_release();
    assert_eq!(&*calls.borrow(), &[("2".into(), "s1".into(), "d2".into())]);
    view.invoke_drag_begin(100.0);
    view.invoke_drag_end(180.0);
    assert_eq!(sizes.borrow()[0].1, 320.0);
    view.invoke_drag_begin(100.0);
    view.set_display("d3".into());
    view.invoke_drag_end(190.0);
    assert_eq!(sizes.borrow().len(), 1);
    view.invoke_drag_begin(100.0);
    view.invoke_drag_end(-1000.0);
    assert_eq!(sizes.borrow()[1].1, 40.0);
    view.invoke_focus_header();
    key(&view, slint::platform::Key::Return);
    assert_eq!(calls.borrow().len(), 2);
}
#[test]
fn table_guard_release_rejects_epoch_and_external_offset_without_render() {
    platform();
    let header = HeaderHarness::new().unwrap();
    let sorts = Rc::new(Cell::new(0));
    let sink = sorts.clone();
    header.on_sorted(move |_, _, _| sink.set(sink.get() + 1));
    let widths = Rc::new(Cell::new(0));
    let sink = widths.clone();
    header.on_resized(move |_, _, _, _| sink.set(sink.get() + 1));
    render(&header, 240, 44);
    header.invoke_begin();
    header.set_epoch(1);
    assert!(
        !header.invoke_captured_current(),
        "epoch must be compared directly without a render turn"
    );
    header.invoke_release();
    assert_eq!(sorts.get(), 0);
    header.invoke_begin();
    header.set_offset(-10.0);
    assert!(
        !header.invoke_captured_current(),
        "held sort must compare its original offset"
    );
    header.invoke_release();
    assert_eq!(sorts.get(), 0);
    header.invoke_drag_begin(100.0);
    header.set_epoch(2);
    header.invoke_drag_end(140.0);
    assert_eq!(
        widths.get(),
        0,
        "release-time move must not revive an old epoch"
    );
    header.invoke_begin();
    header.invoke_release();
    assert_eq!(sorts.get(), 1);
    header.hide().unwrap();

    let view = TableHarness::new().unwrap();
    view.set_columns(ModelRc::new(VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.0,
            width: 120.0,
            linked:false,
        },
        FieldTableColumn {
            token: "2".into(),
            label: "Artist".into(),
            left: 120.0,
            width: 700.0,
            linked:false,
        },
    ])));
    view.set_receipt("42".into());
    let commits = Rc::new(Cell::new(0));
    let sink = commits.clone();
    view.on_resized(move |_, _, _, _| sink.set(sink.get() + 1));
    render(&view, 640, 500);
    assert_eq!(
        view.get_clip_left(),
        0.0,
        "test clipping ancestor must be anchored at the window origin"
    );
    assert_eq!(
        view.get_table_left(),
        0.0,
        "test table must retain its full unclipped origin"
    );
    let x = view.get_leading_width() + 116.0;
    pointer(&view, x, 16.0, true);
    view.invoke_cancel_geometry();
    pointer(&view, x + 35.0, 16.0, false);
    assert_eq!(commits.get(), 0);
    assert_eq!(view.get_first_width(), 120.0);
    pointer(&view, x, 16.0, true);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x + 15.0, 16.0),
        });
    assert!(view.get_resizing());
    view.set_horizontal(-30.0);
    pointer(&view, x + 35.0, 16.0, false);
    assert_eq!(
        commits.get(),
        0,
        "final move overwrote evidence of external scrolling"
    );
    assert_eq!(
        view.get_horizontal(),
        -30.0,
        "cancel must retain the external offset"
    );
    assert_eq!(view.get_first_width(), 120.0);
    let shifted = x - 30.0;
    pointer(&view, shifted, 16.0, true);
    pointer(&view, shifted + 20.0, 16.0, false);
    assert_eq!(commits.get(), 1, "fresh current gesture must remain usable");
    view.invoke_outcome("42".into(), 2);
    view.hide().unwrap();
}
#[test]
fn table_guard_effective_ancestor_clip_rejects_hidden_release_and_clip_change() {
    platform();
    let view = TableHarness::new().unwrap();
    view.set_columns(ModelRc::new(VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.0,
            width: 120.0,
            linked:false,
        },
        FieldTableColumn {
            token: "2".into(),
            label: "Artist".into(),
            left: 120.0,
            width: 150.0,
            linked:false,
        },
    ])));
    view.set_ancestor_clip_width(240.0);
    view.set_receipt("42".into());
    let commits = Rc::new(Cell::new(0));
    let sink = commits.clone();
    view.on_resized(move |_, _, _, _| sink.set(sink.get() + 1));
    let sorts = Rc::new(Cell::new(0));
    let sink = sorts.clone();
    view.on_sorted(move |_, _, _| sink.set(sink.get() + 1));
    render(&view, 640, 500);
    let x = view.get_leading_width() + 116.0;
    pointer(&view, x, 16.0, true);
    let active_at_down = view.get_resizing();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x + 15.0, 16.0),
        });
    assert!(
        view.get_resizing(),
        "clip fixture drag: down={active_at_down} x={x} table_left={} width={} clip_left={} clip_width={} leading={} horizontal={} preview={}",
        view.get_table_left(),
        view.get_table_width(),
        view.get_clip_left(),
        view.get_ancestor_clip_width(),
        view.get_leading_width(),
        view.get_horizontal(),
        view.get_first_width()
    );
    pointer(&view, 258.0, 16.0, false); // inside640px table, outside240px clipping parent
    assert_eq!(commits.get(), 0);
    assert_eq!(view.get_first_width(), 120.0);
    pointer(&view, x, 16.0, true);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x + 15.0, 16.0),
        });
    view.set_ancestor_clip_width(210.0);
    pointer(&view, 208.0, 16.0, false); // still inside new clip: captured clip identity changed
    assert_eq!(
        commits.get(),
        0,
        "clip displacement must reject even a currently visible up"
    );
    view.set_ancestor_clip_width(120.0);
    render(&view, 640, 500);
    pointer(&view, 100.0, 16.0, true);
    pointer(&view, 150.0, 16.0, false);
    assert_eq!(
        sorts.get(),
        0,
        "sort up was inside header but outside ancestor clip"
    );
    view.set_ancestor_clip_width(640.0);
    render(&view, 640, 500);
    pointer(&view, 100.0, 16.0, true);
    pointer(&view, 100.0, 16.0, false);
    assert_eq!(sorts.get(), 1, "fresh visible sort must remain usable");
    view.hide().unwrap();
}
#[test]
fn table_revision_live_geometry_one_commit_and_external_cancel() {
    platform();
    let view = TableHarness::new().unwrap();
    view.set_columns(ModelRc::new(VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.0,
            width: 120.0,
            linked:false,
        },
        FieldTableColumn {
            token: "2".into(),
            label: "Artist".into(),
            left: 120.0,
            width: 150.0,
            linked:false,
        },
    ])));
    view.set_items(ModelRc::new(VecModel::from(
        vec![slint::StandardListViewItem::from("Generated"); 4],
    )));
    view.set_rows(ModelRc::new(VecModel::from(vec![
        FieldTableRow {
            segments:ModelRc::default(),
            accessible_name: "Generated".into(),
            values: ModelRc::new(VecModel::from(vec![
                "CELL:live".into(),
                "CELL:artist".into()
            ])),
        };
        4
    ])));
    let actual_body_width = || {
        use slint::private_unstable_api::re_exports::{
            ComplexText, ItemRc, SimpleText, WindowInner,
        };
        let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
        let mut widths = Vec::new();
        root.visit_descendants(|item| {
            let text = if let Some(t) = item.downcast::<SimpleText>() {
                Some(t.as_pin_ref().text())
            } else {
                item.downcast::<ComplexText>()
                    .map(|t| t.as_pin_ref().text())
            };
            if text.is_some_and(|t| t == "CELL:live") {
                widths.push(item.geometry().size.width);
            }
            std::ops::ControlFlow::<()>::Continue(())
        });
        assert!(!widths.is_empty(), "actual body Text must be realized");
        widths
    };
    let commits = Rc::new(RefCell::new(Vec::new()));
    let sink = commits.clone();
    view.on_resized(move |_, width, _, proof| {
        assert_eq!(proof, "h1");
        sink.borrow_mut().push(width);
    });
    view.set_receipt("42".into());
    render(&view, 640, 500);
    let x = view.get_leading_width() + 116.0;
    pointer(&view, x, 16.0, true);
    for delta in [25.0, 55.0] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(x + delta, 16.0),
            });
        render(&view, 640, 500);
        assert!(view.get_resizing());
        assert_eq!(view.get_first_width(), 120.0 + delta);
        assert_eq!(view.get_second_left(), 120.0 + delta);
        for width in actual_body_width() {
            assert_eq!(width, 120.0 + delta - 16.0);
        }
        assert!(commits.borrow().is_empty());
    }
    // Row/image publication is a different identity from header geometry.
    view.set_display("cover-d2".into());
    render(&view, 640, 500);
    assert!(view.get_resizing());
    pointer(&view, x + 55.0, 16.0, false);
    assert_eq!(&*commits.borrow(), &[175.0]);
    assert!(!view.get_resizing());
    assert_eq!(view.get_first_width(), 175.0);
    view.invoke_outcome("unrelated".into(), 2);
    assert_eq!(view.get_first_width(), 175.0);
    view.invoke_outcome("42".into(), 2);
    assert_eq!(view.get_first_width(), 120.0);
    pointer(&view, x, 16.0, true);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x + 20.0, 16.0),
        });
    assert!(view.invoke_cancel_resize());
    pointer(&view, x + 20.0, 16.0, false);
    assert_eq!(commits.borrow().len(), 1);
    assert_eq!(view.get_first_width(), 120.0);
    pointer(&view, x, 16.0, true);
    view.set_geometry_interactive(false);
    render(&view, 640, 500);
    pointer(&view, x + 35.0, 16.0, false);
    assert_eq!(commits.borrow().len(), 1);
    assert!(!view.get_resizing());
    view.set_geometry_interactive(true);
    pointer(&view, x, 16.0, true);
    view.set_geometry_scale(2.0);
    render(&view, 640, 500);
    pointer(&view, x + 35.0, 16.0, false);
    assert_eq!(commits.borrow().len(), 1);
    view.set_columns(ModelRc::new(VecModel::from(vec![
        FieldTableColumn {
            token: "1".into(),
            label: "Title".into(),
            left: 0.0,
            width: 120.0,
            linked:false,
        },
        FieldTableColumn {
            token: "2".into(),
            label: "Artist".into(),
            left: 120.0,
            width: 500.0,
            linked:false,
        },
    ])));
    view.set_horizontal(-40.0);
    render(&view, 640, 500);
    let shifted_x = view.get_leading_width() + 116.0 - 40.0;
    pointer(&view, shifted_x, 16.0, true);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(shifted_x - 80.0, 16.0),
        });
    render(&view, 640, 500);
    assert!(view.get_resizing());
    assert_eq!(view.get_first_width(), 40.0);
    assert_eq!(
        view.get_horizontal(),
        0.0,
        "own preview must clamp its offset without cancelling"
    );
    key(&view, slint::platform::Key::Escape);
    assert!(!view.get_resizing());
    assert_eq!(view.get_horizontal(), -40.0);
    pointer(&view, shifted_x - 80.0, 16.0, false);
    assert_eq!(commits.borrow().len(), 1);
    pointer(&view, shifted_x, 16.0, true);
    pointer(&view, shifted_x + 10.0, -10.0, false);
    assert_eq!(commits.borrow().len(), 1, "outside release must not save");
    view.hide().unwrap();
}
#[test]
fn table_revision_sparse_intersection_keeps_pixels_and_notifies_edges_only() {
    use slint::private_unstable_api::re_exports::{
        ModelChangeListener, ModelChangeListenerContainer,
    };
    use std::pin::Pin;
    struct Observer {
        rows: Rc<RefCell<Vec<usize>>>,
        resets: Rc<Cell<usize>>,
    }
    impl ModelChangeListener for Observer {
        fn row_changed(self: Pin<&Self>, row: usize) {
            self.rows.borrow_mut().push(row);
        }
        fn row_added(self: Pin<&Self>, _: usize, _: usize) {
            panic!("unexpected add");
        }
        fn row_removed(self: Pin<&Self>, _: usize, _: usize) {
            panic!("unexpected remove");
        }
        fn reset(self: Pin<&Self>) {
            self.resets.set(self.resets.get() + 1);
        }
    }
    let model = cells_adapter::TableCells::<slint::Image>::default();
    let ids: Vec<_> = (1..=4).map(|i| TrackId::new(i).unwrap()).collect();
    model
        .replace(8, 1, &[(0, ids[0]), (1, ids[1]), (2, ids[2])])
        .unwrap();
    let image = slint::Image::from_rgba8(slint::SharedPixelBuffer::new(4, 4));
    for i in 0..3 {
        assert!(model.publish(1, i, ids[i], image.clone()));
    }
    let rows = Rc::new(RefCell::new(Vec::new()));
    let resets = Rc::new(Cell::new(0));
    let listener = Box::pin(ModelChangeListenerContainer::new(Observer {
        rows: rows.clone(),
        resets: resets.clone(),
    }));
    model
        .model_tracker()
        .attach_peer(listener.as_ref().model_peer());
    model
        .reconcile(8, 2, &[(1, ids[1]), (2, ids[2]), (3, ids[3])], true)
        .unwrap();
    assert_eq!(resets.get(), 0);
    assert_eq!(&*rows.borrow(), &[0, 3]);
    assert_eq!(model.row_data(1).unwrap(), image);
    assert_eq!(model.row_data(2).unwrap(), image);
    assert_eq!(model.row_data(0).unwrap().size().width, 0);
    assert_eq!(model.row_data(3).unwrap().size().width, 0);
    assert!(
        !model.publish(1, 1, ids[1], image.clone()),
        "old action incarnation revived"
    );
    rows.borrow_mut().clear();
    assert!(model.publish_if_changed(2, 1, ids[1], image));
    assert!(rows.borrow().is_empty());
    model.reconcile(8, 3, &[(1, ids[1])], false).unwrap();
    assert_eq!(resets.get(), 1);
    assert_eq!(model.row_data(1).unwrap().size().width, 0);
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    slint::platform::update_timers_and_animations();
}
fn control_key(view: &impl ComponentHandle, text: &str) {
    use slint::platform::{Key, WindowEvent};
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    slint::platform::update_timers_and_animations();
}
fn registry(count: usize) -> FieldRegistry {
    let mut registry = FieldRegistry::default();
    while registry.fields.len() < count {
        registry
            .add_custom(format!("Custom {}", registry.fields.len()))
            .unwrap();
    }
    for (index, field) in registry.fields.iter_mut().enumerate() {
        field.songs = index < count;
    }
    registry
}
#[test]
fn field_query_ui_columns_follow_stable_order_and_header_requests_keep_group_filter() {
    let mut registry = registry(33);
    registry.fields.swap(1, 32);
    let budget = FieldUiBudget::default();
    let columns = table_adapter::columns(&registry, &budget).unwrap();
    assert_eq!(columns.row_count(), 33);
    assert_eq!(columns.row_data(0).unwrap().token, "1");
    assert_eq!(columns.row_data(1).unwrap().token, "33");
    let mut left = 0.0;
    for index in 0..33 {
        let column = columns.row_data(index).unwrap();
        assert_eq!(column.left, left);
        left += column.width;
    }
    let query = Query::for_field(" needle ", FieldId::TITLE, Direction::Ascending)
        .unwrap()
        .in_group(GroupId::new(9).unwrap());
    let authority =
        table_adapter::HeaderAuthority::new(stamp(), "scope-a", "display-a", &registry, query)
            .unwrap();
    let sorted = authority.sort("33", "scope-a", "display-a").unwrap();
    assert_eq!(sorted.field(), Some(FieldId::new(33).unwrap()));
    assert_eq!(sorted.search(), " needle ");
    assert_eq!(sorted.group(), Some(GroupId::new(9).unwrap()));
    assert_eq!(sorted.direction(), Direction::Ascending);
    let title = authority.sort("1", "scope-a", "display-a").unwrap();
    assert_eq!(title.direction(), Direction::Descending);
    assert!(authority.sort("33", "scope-a", "old-display").is_err());
    assert!(authority.sort("033", "scope-a", "display-a").is_err());
    assert_eq!(
        authority
            .resize("33", 201.4, "scope-a", "display-a")
            .unwrap(),
        (FieldId::new(33).unwrap(), 201)
    );
    assert!(
        authority
            .resize("33", f32::NAN, "scope-a", "display-a")
            .is_err()
    );
    drop(columns);
    assert_eq!(budget.used_bytes(), 0);
}
#[test]
fn field_query_ui_bounded_two_page_projection_handles_demand_and_retiring_clones() {
    let budget = FieldUiBudget::default();
    let registry = registry(33);
    let first = page(119, 128, &registry, &budget);
    let second = page(247, 128, &registry, &budget);
    let model = Rc::new(table_adapter::FieldRowsModel::default());
    model
        .replace(stamp(), 1000, [Some(first.clone()), Some(second.clone())])
        .unwrap();
    assert_eq!(model.row_count(), 1000);
    assert_eq!(model.row_data(119).unwrap().values.row_count(), 33);
    assert_eq!(model.row_data(0).unwrap().accessible_name, "Loading song");
    assert!(!model.viewport(127, 240).unwrap());
    assert!(model.viewport(900, 20).unwrap());
    assert!(!model.viewport(900, 20).unwrap());
    assert_eq!(model.take_demand().unwrap().first, 892);
    let handle = model.handle(119).unwrap();
    assert!(model.accepts(handle));
    let mut stale = handle;
    stale.stamp.registry.incarnation += 1;
    assert!(!model.accepts(stale));
    let row = model.row_data(119).unwrap();
    assert!(row.accessible_name.len() <= 1536);
    for index in 0..33 {
        assert!(row.values.row_data(index).unwrap().len() <= if index == 0 { 384 } else { 36 });
    }
    assert_eq!(
        budget.used_bytes(),
        2 * kouphonic::page::UI_FIELD_PAGE_BYTES
    );
    let retired = model.retire();
    assert!(!model.accepts(handle));
    drop(retired);
    drop(first);
    drop(second);
    assert_eq!(budget.used_bytes(), kouphonic::page::UI_FIELD_PAGE_BYTES);
    drop(row);
    assert_eq!(budget.used_bytes(), 0);
    let first = page(0, 128, &registry, &budget);
    model.replace(stamp(), 1000, [Some(first), None]).unwrap();
    assert!(model.viewport(120, 20).unwrap());
    assert_eq!(model.take_demand().unwrap().first, 0);
    let other = FieldUiBudget::default();
    let _full = other.reserve(kouphonic::page::UI_FIELD_BYTES).unwrap();
    let mut backend = PageBudget::new()
        .reserve_fields(FieldColumns::from_registry(&registry).unwrap())
        .unwrap();
    backend
        .push(TrackId::new(1).unwrap(), 0, false, &["x"; 33])
        .unwrap();
    let backend = backend.finish(stamp(), 0, 1, None);
    assert!(table_adapter::ProjectedPage::new(&backend, 0, &other).is_err());
}
#[test]
fn field_query_ui_actual_dynamic_headers_keyboard_reveal_and_same_row_intents() {
    platform();
    let registry = registry(33);
    let budget = FieldUiBudget::default();
    let model = Rc::new(table_adapter::FieldRowsModel::default());
    model
        .replace(
            stamp(),
            256,
            [
                Some(page(0, 128, &registry, &budget)),
                Some(page(128, 128, &registry, &budget)),
            ],
        )
        .unwrap();
    let view = TableHarness::new().unwrap();
    view.set_columns(table_adapter::columns(&registry, &budget).unwrap());
    view.set_rows(ModelRc::from(model.clone()));
    view.set_items(model.list_model());
    view.set_cells(model.cells_model());
    let sorts = Rc::new(RefCell::new(Vec::new()));
    let sink = sorts.clone();
    view.on_sorted(move |token, scope, display| {
        sink.borrow_mut()
            .push((token.to_string(), scope.to_string(), display.to_string()))
    });
    let intents = Rc::new(RefCell::new(Vec::new()));
    let sink = intents.clone();
    view.on_intent(move |intent| {
        sink.borrow_mut()
            .push((intent.action, intent.identity.to_string(), intent.shift))
    });
    render(&view, 900, 520);
    snapshot(&view, "dynamic-table");
    render(&view, 360, 500);
    view.invoke_focus_header(32);
    render(&view, 360, 500);
    assert_eq!(view.get_focused_header(), 32);
    assert!(view.get_header_visible());
    assert_eq!(view.get_current(), -1);
    key(&view, slint::platform::Key::Return);
    assert_eq!(sorts.borrow()[0], ("33".into(), "s1".into(), "h1".into()));
    for detail in [false, true] {
        view.set_detail(detail);
        view.invoke_activate_row(1, 0, true);
        view.invoke_activate_row(1, 1, false);
        view.invoke_activate_row(1, 2, false);
        view.invoke_activate_row(1, 3, false);
    }
    assert_eq!(intents.borrow().len(), 8);
    for values in intents.borrow().chunks(4) {
        assert_eq!(values[0], (0, "t:2".into(), true));
        assert_eq!(values[1].0, 1);
        assert_eq!(values[2].0, 2);
        assert_eq!(values[3].0, 3);
    }
    assert!(view.get_realized() <= 240);
}
#[test]
fn field_query_ui_actual_maximum_viewport_and_font_horizontal_anchor() {
    platform();
    let registry = registry(4);
    let budget = FieldUiBudget::default();
    let model = Rc::new(table_adapter::FieldRowsModel::default());
    model
        .replace(
            stamp(),
            1000,
            [
                Some(page(0, 128, &registry, &budget)),
                Some(page(128, 128, &registry, &budget)),
            ],
        )
        .unwrap();
    let view = TableHarness::new().unwrap();
    view.set_columns(table_adapter::columns(&registry, &budget).unwrap());
    view.set_rows(ModelRc::from(model.clone()));
    view.set_items(model.list_model());
    view.set_cells(model.cells_model());
    render(&view, 360, 10000);
    assert!(view.get_body_height() <= 240.0 * view.get_row_height() + 0.5);
    view.invoke_scroll(-3.5);
    render(&view, 360, 10000);
    assert!(view.get_realized() <= 240);
    assert!((view.get_scroll_y() / view.get_row_height()).fract().abs() < 0.01);
    render(&view, 360, 500);
    view.set_horizontal(-100.0);
    render(&view, 360, 500);
    let before = view.get_horizontal();
    let small = view.get_row_height();
    view.set_font_size(30.0);
    render(&view, 360, 500);
    let large = view.get_row_height();
    assert!((view.get_horizontal() - (before + 2.0 * (small - large))).abs() < 1.0);
    view.set_font_size(14.0);
    render(&view, 360, 500);
    assert!((view.get_horizontal() - before).abs() < 1.0);
}
fn catalog_stamp(request: u64) -> group_adapter::CatalogStamp {
    group_adapter::CatalogStamp {
        registry: stamp().registry,
        database_revision: 7,
        field: FieldId::ARTIST,
        request,
        display_generation: request,
    }
}
#[test]
fn field_query_ui_catalog_unknown_identity_stale_handles_and_monotonic_requests() {
    let budget = FieldUiBudget::default();
    let registry = registry(12);
    let rail = group_adapter::field_rail(&registry, Some(FieldId::ARTIST), &budget).unwrap();
    assert!(rail.row_count() <= 33);
    assert_eq!(rail.row_data(0).unwrap().token, "1");
    assert_eq!(
        (0..rail.row_count())
            .map(|index| rail.row_data(index).unwrap().icon_index)
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 7, 8]
    );
    let mut browser = group_adapter::GroupBrowser::default();
    let one = catalog_stamp(1);
    browser.expect(one).unwrap();
    let input = [
        group_adapter::CatalogItem {
            id: GroupId::new(10).unwrap(),
            missing: true,
            label: "",
            tracks: 3,
        },
        group_adapter::CatalogItem {
            id: GroupId::new(11).unwrap(),
            missing: false,
            label: "Unknown",
            tracks: 1,
        },
    ];
    assert!(
        browser
            .publish(one, &input, None, Some(GroupId::new(11).unwrap()), &budget)
            .unwrap()
    );
    assert_eq!(
        browser.rows.row_data(0).unwrap().label,
        browser.rows.row_data(1).unwrap().label
    );
    assert_ne!(
        browser.rows.row_data(0).unwrap().missing,
        browser.rows.row_data(1).unwrap().missing
    );
    let handle = browser
        .capture("10", &one.scope_key(), &one.display_key())
        .unwrap();
    assert_eq!(
        browser.tracks_query(handle).unwrap().group(),
        Some(GroupId::new(10).unwrap())
    );
    assert_eq!(
        browser
            .selected_field("2", &one.scope_key(), &one.display_key(), &registry)
            .unwrap(),
        FieldId::ARTIST
    );
    browser.expect(catalog_stamp(2)).unwrap();
    assert!(!browser.accepts(handle));
    assert!(!browser.publish(one, &input, None, None, &budget).unwrap());
    assert!(browser.failed(catalog_stamp(2), "Failed to load"));
    assert!(
        browser
            .capture("10", &one.scope_key(), &one.display_key())
            .is_err()
    );
    let retired = browser.retire();
    assert!(browser.expect(one).is_err());
    assert!(browser.expect(catalog_stamp(3)).is_ok());
    drop(browser);
    drop(retired);
    drop(rail);
    assert_eq!(budget.used_bytes(), 0);
}
#[test]
fn field_query_ui_group_entry_rejects_recycled_field_and_publication() {
    platform();
    let view = GroupEntryHarness::new().unwrap();
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    view.on_opened(move |_, _, _| count.set(count.get() + 1));
    render(&view, 300, 44);
    view.invoke_begin();
    view.set_token("11".into());
    view.invoke_release();
    assert_eq!(calls.get(), 0);
    view.invoke_begin();
    view.set_field("3".into());
    view.invoke_release();
    assert_eq!(calls.get(), 0);
    view.invoke_begin();
    view.set_display("d2".into());
    view.invoke_release();
    assert_eq!(calls.get(), 0);
    view.invoke_begin();
    view.invoke_release();
    assert_eq!(calls.get(), 1);
}
#[test]
fn field_query_ui_group_browser_bounds_rows_and_only_explicit_continuation() {
    platform();
    let view = BrowserHarness::new().unwrap();
    view.set_fields(
        group_adapter::field_rail(
            &registry(12),
            Some(FieldId::ARTIST),
            &FieldUiBudget::default(),
        )
        .unwrap(),
    );
    view.set_values(ModelRc::new(VecModel::from(
        (1..=128)
            .map(|id| GroupValueRow {
                token: id.to_string().into(),
                label: if id <= 2 {
                    "Unknown".into()
                } else {
                    format!("Value {id}").into()
                },
                missing: id == 1,
                selected: id == 1,
                count: "1".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    view.set_has_more(true);
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    view.on_more(move |_, _| count.set(count.get() + 1));
    render(&view, 600, 500);
    snapshot(&view, "group-browser");
    assert!(view.get_realized() <= 128);
    render(&view, 220, 300);
    render(&view, 220, 300);
    assert_eq!(calls.get(), 0);
    view.invoke_next();
    assert_eq!(calls.get(), 1);
    view.set_loading(true);
    view.invoke_next();
    assert_eq!(calls.get(), 1);
    view.set_loading(false);
    view.set_error("Read failed".into());
    view.invoke_next();
    assert_eq!(calls.get(), 1);
    view.set_error("".into());
    view.set_values(ModelRc::default());
    render(&view, 220, 300);
    view.invoke_next();
    assert_eq!(calls.get(), 2);
}

#[test]
fn field_query_ui_catalog_retiring_model_requires_explicit_owner_transfer() {
    let budget = FieldUiBudget::default();
    let mut browser = group_adapter::GroupBrowser::default();
    // Distinct identities force new models. An unchanged page reuses its owner.
    let [first_page, second_page, third_page] = [(1, "One"), (2, "Two"), (3, "Three")]
        .map(|(id, label)| [group_adapter::CatalogItem {
            id: GroupId::new(id).unwrap(),
            missing: false,
            label,
            tracks: 1,
        }]);
    browser.expect(catalog_stamp(1)).unwrap();
    browser
        .publish(catalog_stamp(1), &first_page, None, None, &budget)
        .unwrap();
    let first = budget.used_bytes();
    assert!(first > 0);
    browser.expect(catalog_stamp(2)).unwrap();
    browser
        .publish(catalog_stamp(2), &second_page, None, None, &budget)
        .unwrap();
    assert_eq!(budget.used_bytes(), 2 * first);
    browser.expect(catalog_stamp(3)).unwrap();
    assert!(
        browser
            .publish(catalog_stamp(3), &third_page, None, None, &budget)
            .is_err()
    );
    let retiring = browser.take_retired_rows().unwrap();
    assert_eq!(retiring.row_data(0).unwrap().token, "1");
    assert!(
        browser
            .publish(catalog_stamp(3), &third_page, None, None, &budget)
            .unwrap()
    );
    assert_eq!(budget.used_bytes(), 3 * first);
    drop(retiring);
    let retired = browser.retire();
    assert_eq!(budget.used_bytes(), 2 * first);
    drop(retired);
    assert_eq!(budget.used_bytes(), 0);
}
fn pointer(view: &impl ComponentHandle, x: f32, y: f32, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        }
    } else {
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        }
    });
}
#[test]
fn field_query_ui_header_pointer_receipt_and_alt_resize_keep_original_publication() {
    platform();
    let view = HeaderHarness::new().unwrap();
    let sorts = Rc::new(Cell::new(0));
    let count = sorts.clone();
    view.on_sorted(move |_, _, _| count.set(count.get() + 1));
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let sink = sizes.clone();
    view.on_resized(move |_, width, _, _| sink.borrow_mut().push(width));
    render(&view, 240, 44);
    pointer(&view, 40.0, 20.0, true);
    view.set_display("replacement".into());
    render(&view, 240, 44);
    pointer(&view, 40.0, 20.0, false);
    assert_eq!(sorts.get(), 0);
    pointer(&view, 40.0, 20.0, true);
    pointer(&view, 40.0, 20.0, false);
    assert_eq!(sorts.get(), 1);
    view.invoke_focus_header();
    use slint::platform::{Key, WindowEvent};
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Alt.into(),
    });
    key(&view, Key::RightArrow);
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Alt.into(),
    });
    assert_eq!(&*sizes.borrow(), &[248.0]);
    assert_eq!(view.get_column_width(), 240.0);
}

fn snapshot(view: &impl ComponentHandle, name: &str) {
    use std::io::Write;
    let Some(folder) = std::env::var_os("KOUPHONIC_FIELD_TABLE_QA_DIR") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    assert!(
        folder.is_absolute()
            && folder
                .canonicalize()
                .unwrap()
                .starts_with(project.join("dev/artifacts"))
    );
    let image = view.window().take_snapshot().unwrap();
    let mut file = std::io::BufWriter::new(
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(folder.join(format!("{name}.ppm")))
            .unwrap(),
    );
    write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
    for pixel in image.as_slice() {
        file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
    }
}

#[test]
fn workspace_shared_value_rows_keep_group_action_identity_and_cancel_recycled_press() {
    platform();
    let view = ValueRowHarness::new().unwrap();
    let opened = Rc::new(RefCell::new(Vec::new()));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let sink = opened.clone();
    view.on_opened(move |token, scope, display| sink.borrow_mut().push((token, scope, display)));
    let sink = actions.clone();
    view.on_action(move |token, action, scope, display| {
        sink.borrow_mut().push((token, action, scope, display))
    });
    render(&view, 640, 180);
    println!(
        "VALUE_GEOMETRY unit={} row={} name={} action=({},{}),{} enabled={}",
        view.get_unit(),
        view.get_row_height(),
        view.get_name_width(),
        view.get_action_x(),
        view.get_action_y(),
        view.get_action_unit(),
        view.get_enabled()
    );
    snapshot(&view, "value-row-wide");
    pointer(&view, 18., view.get_unit() / 2., true);
    pointer(&view, 18., view.get_unit() / 2., false);
    assert_eq!(opened.borrow().len(), 1);
    for (index, action) in [1, 0, 3].into_iter().enumerate() {
        let x = view.get_action_x()
            + index as f32 * (view.get_action_unit() + 6.)
            + view.get_action_unit() / 2.;
        let y = view.get_action_y() + view.get_unit() / 2.;
        pointer(&view, x, y, true);
        pointer(&view, x, y, false);
        let last = actions.borrow().last().cloned().unwrap();
        assert_eq!(
            (last.0.as_str(), last.1, last.2.as_str(), last.3.as_str()),
            ("10", action, "s1", "d1")
        );
    }
    assert_eq!(
        opened.borrow().len(),
        1,
        "Action buttons must not also open details"
    );
    let x = view.get_action_x() + view.get_action_unit() / 2.;
    let y = view.get_action_y() + view.get_unit() / 2.;
    pointer(&view, x, y, true);
    view.set_token("20".into());
    view.set_field("3".into());
    render(&view, 640, 180);
    view.set_token("10".into());
    view.set_field("2".into());
    view.set_display("d2".into());
    render(&view, 640, 180);
    pointer(&view, x, y, false);
    assert_eq!(
        actions.borrow().len(),
        3,
        "A→B→A cannot revive the old display receipt"
    );
    view.set_enabled(false);
    pointer(&view, x, y, true);
    pointer(&view, x, y, false);
    assert_eq!(actions.borrow().len(), 3);
    view.set_enabled(true);
    view.set_shuffle_available(false);
    let x = view.get_action_x() + 2. * (view.get_action_unit() + 6.) + view.get_action_unit() / 2.;
    pointer(&view, x, y, true);
    pointer(&view, x, y, false);
    assert_eq!(
        actions.borrow().len(),
        3,
        "Shuffle has no action authority before typed backend admission"
    );
    for region in [-1, 0, 1] {
        let x = if region < 0 {
            18.
        } else {
            view.get_action_x()
                + region as f32 * (view.get_action_unit() + 6.)
                + view.get_action_unit() / 2.
        };
        pointer(&view, x, y, true);
        pointer(&view, x, y, false);
        let before = actions.borrow().len();
        control_key(&view, "s");
        assert_eq!(
            actions.borrow().len(),
            before,
            "Disabled Shuffle from region {region}"
        );
        for (shortcut, action) in [("p", 0), ("q", 1), ("l", 2)] {
            control_key(&view, shortcut);
            assert_eq!(
                actions.borrow().last().cloned().unwrap(),
                ("10".into(), action, "s1".into(), "d2".into())
            );
        }
        view.set_shuffle_available(true);
        let before = actions.borrow().len();
        control_key(&view, "s");
        assert_eq!(
            actions.borrow().len(),
            before + 1,
            "One enabled Shuffle from region {region}"
        );
        assert_eq!(
            actions.borrow().last().cloned().unwrap(),
            ("10".into(), 3, "s1".into(), "d2".into())
        );
        view.set_shuffle_available(false);
    }
    view.set_shuffle_available(true);
    for font in [14., 40.] {
        view.set_font_size(font);
        render(&view, 220, 400);
        snapshot(&view, &format!("value-row-compact-{font}"));
        let before = actions.borrow().len();
        assert!(view.get_action_y() >= view.get_unit());
        for index in 0..3 {
            let x = view.get_action_x()
                + index as f32 * (view.get_action_unit() + 6.)
                + view.get_action_unit() / 2.;
            let y = view.get_action_y() + view.get_unit() / 2.;
            pointer(&view, x, y, true);
            pointer(&view, x, y, false);
        }
        assert_eq!(actions.borrow().len(), before + 3);
    }
    view.hide().unwrap();
}

#[test]
fn workspace_value_overview_uses_full_card_without_inner_rail_at_large_fonts() {
    platform();
    let view = BrowserHarness::new().unwrap();
    view.set_values(ModelRc::new(VecModel::from(
        (1..=128)
            .map(|id| GroupValueRow {
                token: id.to_string().into(),
                label: format!("Unicode value 演奏者 {id}").into(),
                count: "12345".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    for font in [14., 40.] {
        view.set_font_size(font);
        for (width, height) in [(624, 441), (1400, 900), (220, 300)] {
            render(&view, width, height);
            render(&view, width, height);
            assert_eq!(view.get_body_x(), 12., "No inner field-selector rail");
            assert!(view.get_body_height() > 0.);
            assert!(view.get_footer_y() + view.get_footer_height() <= height as f32 + 0.5);
            assert!(view.get_realized() > 0 && view.get_realized() <= 128);
        }
    }
    view.hide().unwrap();
}

#[test]
fn workspace_value_overview_keyboard_focus_reaches_evicted_end_and_keeps_stamp() {
    platform();
    let view = BrowserHarness::new().unwrap();
    view.set_values(ModelRc::new(VecModel::from(
        (1..=128)
            .map(|id| GroupValueRow {
                token: id.to_string().into(),
                label: format!("Value 演奏者 {id}").into(),
                count: "1".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let sink = opened.clone();
    view.on_opened(move |token, scope, display| sink.borrow_mut().push((token, scope, display)));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let sink = actions.clone();
    view.on_action(move |token, action, scope, display| {
        sink.borrow_mut().push((token, action, scope, display))
    });
    view.set_shuffle_available(true);
    let visible_focus = |view: &BrowserHarness| {
        let top = view.get_focus_top();
        let extent = view.get_focus_height().min(view.get_body_height());
        assert!(extent > 0.);
        assert!(
            top >= -0.75,
            "Focused top {top}, body {}",
            view.get_body_height()
        );
        assert!(
            top + extent <= view.get_body_height() + 0.75,
            "Focused extent {top}+{extent}, body {}",
            view.get_body_height()
        );
        assert!(view.get_realized() < 128);
    };
    for (font, width, height) in [(14., 624, 441), (40., 220, 300), (40., 220, 240)] {
        view.set_font_size(font);
        render(&view, width, height);
        view.invoke_focus_value(0);
        render(&view, width, height);
        assert_eq!(view.get_focused(), 0);
        visible_focus(&view);
        if font == 40. {
            assert!(view.get_body_height() < view.get_row_height());
        }
        key(&view, slint::platform::Key::End);
        render(&view, width, height);
        render(&view, width, height);
        eprintln!("OVERVIEW_END focused={} first={} pending={} top={} body={}",view.get_focused(),view.get_first_realized(),view.get_pending_focus(),view.get_focus_top(),view.get_body_height());
        assert_eq!(view.get_focused(), 127);
        visible_focus(&view);
        println!(
            "FOCUS_NAME font={font} top={} height={} body={} realized={} opened={} actions={}",
            view.get_focus_top(),
            view.get_focus_height(),
            view.get_body_height(),
            view.get_realized(),
            opened.borrow().len(),
            actions.borrow().len()
        );
        snapshot(&view, &format!("keyboard-name-{font}-{width}-{height}"));
        let opened_before = opened.borrow().len();
        key(&view, slint::platform::Key::Return);
        assert_eq!(
            opened.borrow().len(),
            opened_before + 1,
            "Name Return at font {font}"
        );
        assert_eq!(
            opened.borrow().last().cloned().unwrap(),
            ("128".into(), "s1".into(), "d1".into())
        );
        for action in [1, 0, 3] {
            key(&view, slint::platform::Key::Tab);
            render(&view, width, height);
            render(&view, width, height);
            assert_eq!(view.get_focused(), 127);
            visible_focus(&view);
            println!(
                "FOCUS_ACTION font={font} action={action} top={} height={} actions={}",
                view.get_focus_top(),
                view.get_focus_height(),
                actions.borrow().len()
            );
            let action_before = actions.borrow().len();
            key(&view, slint::platform::Key::Return);
            assert_eq!(
                actions.borrow().len(),
                action_before + 1,
                "Action Return at font {font}/{action}"
            );
            assert_eq!(
                actions.borrow().last().cloned().unwrap(),
                ("128".into(), action, "s1".into(), "d1".into())
            );
        }
        println!(
            "FOCUS_REVEAL font={font} client={width}x{height} body={} row={} top={} extent={}",
            view.get_body_height(),
            view.get_row_height(),
            view.get_focus_top(),
            view.get_focus_height().min(view.get_body_height())
        );
        snapshot(&view, &format!("keyboard-short-{font}-{width}-{height}"));
        key(&view, slint::platform::Key::Home);
        render(&view, width, height);
        render(&view, width, height);
        assert_eq!(view.get_focused(), 0);
        visible_focus(&view);
        key(&view, slint::platform::Key::Return);
        assert_eq!(
            opened.borrow().last().cloned().unwrap(),
            ("1".into(), "s1".into(), "d1".into())
        );
    }
    view.hide().unwrap();
}

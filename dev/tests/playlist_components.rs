// GPL-3.0-only. Actual isolated Slint components, synthetic data, no app imports.
#[allow(dead_code, reason = "The admission controls use identity and byte budgets without reading the displayed count")]
#[path = "../../src/ui/playlists.rs"]
mod presentation;
// Exercise the same shared overview presentation with separate group owners.
#[path = "field_query_ui.rs"]
mod field_query_ui;
#[path = "interaction_presentation.rs"]
mod interaction_presentation;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

slint::slint! {
    export { Palette } from "std-widgets.slint";
    import { PlaylistRow, PlaylistAction, PlaylistDialogKind, PlaylistSubmission } from "../../src/playlist_types.slint";
    import { UiColors,WorkspaceMetrics,WorkspaceScene,DividerSpec,CardRect } from "../../src/workspace.slint";
    export { Typography } from "../../src/workspace.slint";
    export { MainWindow } from "../../src/main_window.slint";
    import { GroupValueEntry } from "../../src/field_group_browser.slint";
    import { PlaylistsOverview, PlaylistEntry } from "../../src/playlists.slint";
    import { PlaylistDialog } from "../../src/playlist_dialog.slint";
    import { PlaylistDetail } from "../../src/playlist_detail.slint";
    import { SharedSongTable } from "../../src/song_table.slint";
    import { PlaylistCheckBox } from "../../src/playlist_gestures.slint";
    export component OverviewHarness inherits Window {
        preferred-width: 780px; preferred-height: 700px;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        background: UiColors.window; default-font-family: "Segoe UI";
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        in property <[PlaylistRow]> rows;
        in-out property <string> revision: "catalog-1";
        in-out property <string> selection: "selection-1";
        in-out property <int> selected-count: 2;
        in-out property <int> total-count: 3;
        out property <bool> create-focused: overview.create-focused;
        out property <bool> header-wrapped:overview.header-wrapped;
        out property <float> inline-minimum:overview.inline-header-minimum / 1px;
        out property <CardRect> create-rect:overview.create-rect;
        out property <float> create-scroll:overview.create-scroll-x / 1px;
        out property <bool> bulk-visible: overview.bulk-visible;
        out property <float> body-height: overview.body-height / 1px;
        out property <CardRect> footer-rect: overview.footer-rect;
        out property <float> footer-y: overview.footer-rect.y / 1px;
        out property <float> footer-height: overview.footer-rect.height / 1px;
        out property <float> footer-scroll-y: overview.footer-scroll-y / 1px;
        out property <string> footer-label:overview.footer-label;
        out property <float> footer-actions-x:overview.footer-actions-x / 1px;
        out property <float> footer-action-unit:overview.footer-action-unit / 1px;
        out property <float> row-unit:overview.row-unit / 1px;
        out property <float> body-y:overview.body-y / 1px;
        out property <float> header-check-x:overview.header-check-x / 1px;
        out property <float> body-check-x:overview.body-check-x / 1px;
        out property <float> row-play-x:(overview.width - 12px - 2 * (overview.row-unit + 6px) + overview.row-unit / 2) / 1px;
        in-out property <bool> selection-ready:true;
        in-out property <bool> selection-pending;
        in-out property <bool> selection-partial;
        in-out property <bool> all-checked;
        in-out property <string> next-page:"next-128";
        out property <int> focused-bulk: overview.focused-bulk;
        out property <int> focused-row:overview.focused-value;
        out property <int> focused-region:overview.focused-region;
        out property <bool> pending-focus:overview.focus-transfer-pending;
        out property <bool> bulk-focus-contained: overview.bulk-focus-contained;
        callback opened(string,string);
        callback row-action(PlaylistAction,string,string);
        callback bulk-action(PlaylistAction,string,string);
        callback checked(string,bool,string);
        callback all-requested(bool,string);
        callback page-requested(string,string);
        callback create-requested;
        callback fallback;
        public function focus-create() { overview.focus-create(); }
        public function focus-playlist(index: int, token: string) { overview.focus-playlist(index,token); }
        overview := PlaylistsOverview {
            x: 8px; y: 8px; width: max(0px,parent.width - 16px); height: max(0px,parent.height - 16px);
            rows: root.rows; revision: root.revision; selection-capture: root.selection;
            selected-count: root.selected-count; total-count: root.total-count;
            selection-ready:root.selection-ready; selection-pending:root.selection-pending; selection-partial:root.selection-partial;
            all-checked:root.all-checked;
            next-page: root.next-page;
            opened(token,rev) => { root.opened(token,rev); }
            row-action(action,token,rev) => { root.row-action(action,token,rev); }
            bulk-action(action,token,rev) => { root.bulk-action(action,token,rev); }
            checked(token,state,rev) => { root.checked(token,state,rev); }
            all-requested(state,rev) => { root.all-requested(state,rev); }
            page-requested(page,rev) => { root.page-requested(page,rev); }
            create-requested => { root.create-requested(); }
            focus-fallback => { root.fallback(); }
        }
    }
    export component LayoutGeometryHarness inherits Window {
        preferred-width:624px;preferred-height:1000px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <bool> expanded;
        in-out property <[float]> ratios:[0.6,0.45,0.5,0.35,0.7,0.6,0.35,0.35,0.65,0.6,0.35,0.65,0.8];
        in-out property <float> expanded-right-ratio;
        out property <WorkspaceScene> scene:metrics.scene;
        out property <[DividerSpec]> seams:metrics.dividers;
        out property <int> mode:metrics.mode;
        metrics := WorkspaceMetrics {width:parent.width;height:parent.height;artwork-focus:root.expanded;ratios:root.ratios;expanded-right-ratio:root.expanded-right-ratio;}
    }
    export component GroupNameGeometryHarness inherits Window {
        preferred-width:212px;preferred-height:100px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <float> font-size:14;default-font-size:root.font-size * 1px;
        in-out property <string> count:"1";
        out property <CardRect> name-rect:entry.label-rect;
        out property <CardRect> count-rect:entry.count-rect;
        out property <float> gap:entry.name-count-gap / 1px;
        entry := GroupValueEntry {width:parent.width;height:parent.height;field:"2";scope:"scope";display:"display";row-data:{token:"value",label:"Long Unicode 演奏者 name",count:root.count};}
    }
    export component EntryHarness inherits Window {
        preferred-width: 600px; preferred-height: 200px; background: UiColors.surface;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        default-font-family: "Segoe UI";
        in-out property <float> font-size: 14; default-font-size: root.font-size * 1px;
        in-out property <bool> ready: true;
        in-out property <bool> row-checked;
        out property <float> row-height: entry.height / 1px;
        out property <float> unit: entry.unit / 1px;
        out property <float> name-x: (entry.name-rect.x + entry.name-rect.width - 2px) / 1px;
        out property <float> name-y: (entry.name-rect.y + entry.name-rect.height / 2) / 1px;
        out property <float> check-x: (entry.check-rect.x + entry.check-rect.width / 2) / 1px;
        out property <float> actions-x: entry.actions-rect.x / 1px;
        out property <float> actions-y: (entry.actions-rect.y + entry.actions-rect.height / 2) / 1px;
        out property <float> actions-right: (entry.actions-rect.x + entry.actions-rect.width) / 1px;
        callback opened;
        callback checked(bool);
        callback acted(PlaylistAction);
        entry := PlaylistEntry {
            x: 0px; y: 0px; width: parent.width; row-data: {token:"row-b",name:"Duplicate name 音楽",checked:root.row-checked,ready:root.ready};
            opened => { root.opened(); } checked(value) => { root.checked(value); } acted(action) => { root.acted(action); }
        }
    }
    export component OwnerCheckHarness inherits Window {
        width:160px; height:160px; background:UiColors.surface;
        default-font-family:"Segoe UI"; default-font-size:40px;
        in-out property <bool> owner-checked;
        in-out property <bool> enabled:true;
        in-out property <bool> partial;
        callback requested(bool);
        public function focus-check() { check.focus(); }
        public function activate-ax() { check.accessible-action-default(); }
        check := PlaylistCheckBox {
            width:120px; height:120px; checked:root.owner-checked;
            enabled:root.enabled; partial:root.partial; target:"checkbox-owner"; revision:"owner-revision";
            label:"Controlled checkbox"; toggled(desired) => { root.requested(desired); }
        }
    }
    export component DialogHarness inherits Window {
        preferred-width: 640px; preferred-height: 720px;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        background: UiColors.window; default-font-family: "Segoe UI";
        in-out property <float> font-size: 14; default-font-size: root.font-size * 1px;
        in-out property <string> revision: "catalog-1";
        in-out property <int> speed;
        in-out property <bool> motion-allowed: true;
        in property <[PlaylistRow]> destinations;
        in-out property <string> validated;
        in-out property <string> normalized;
        out property <bool> shown: dialog.shown;
        out property <bool> pending: dialog.pending;
        out property <bool> can-submit: dialog.can-submit;
        out property <string> draft: dialog.draft;
        out property <string> notice: dialog.notice;
        out property <int> serial: dialog.request-serial;
        out property <bool> name-focused: dialog.name-focused;
        out property <bool> cancel-focused: dialog.cancel-focused;
        out property <bool> opener-focused: opener.has-focus;
        out property <float> progress: dialog.opening-progress;
        out property <bool> active: dialog.motion-active;
        out property <float> surface-x: dialog.surface-rect.x / 1px;
        out property <float> surface-y: dialog.surface-rect.y / 1px;
        out property <float> surface-width: dialog.surface-rect.width / 1px;
        out property <float> surface-height: dialog.surface-rect.height / 1px;
        out property <float> content-y: dialog.content-y / 1px;
        callback submitted(PlaylistSubmission,int,string,string,string,string);
        callback edited(string);
        callback dismissed(string);
        callback underlay;
        public function open(kind: PlaylistDialogKind, target: string, label: string, source: string) { dialog.open(kind,target,label,source); }
        public function submit() { dialog.submit(); }
        public function choose(index: int) { dialog.choose(index); }
        public function outcome(serial: int, ok: bool, message: string) { dialog.outcome(serial,ok,message); }
        public function dismiss() { dialog.dismiss(); }
        TouchArea { clicked => { root.underlay(); } }
        opener := FocusScope { width: 10px; height: 10px; }
        dialog := PlaylistDialog {
            width: parent.width; height: parent.height;
            revision: root.revision; motion-speed: root.speed; motion-allowed: root.motion-allowed;
            destinations: root.destinations; validated-draft: root.validated; normalized-name: root.normalized;
            submitted(action,serial,target,name,rev,source) => { root.submitted(action,serial,target,name,rev,source); }
            draft-edited(value) => { root.edited(value); }
            dismissed(source) => { root.dismissed(source); }
            return-focus => { opener.focus(); }
        }
    }
    export component DetailHarness inherits Window {
        preferred-width: 780px; preferred-height: 720px;
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        background: UiColors.window; default-font-family: "Segoe UI";
        in-out property <float> font-size: 14; default-font-size: root.font-size * 1px;
        in-out property <bool> available: true;
        in-out property <string> search-owner-text;
        in-out property <string> search-context:"visit-1";
        in-out property <string> display:"display-1";
        out property <string> search-draft:detail.search-draft;
        out property <float> body-y: detail.content-rect.y / 1px;
        out property <float> body-height: detail.content-rect.height / 1px;
        out property <float> edit-x: (detail.edit-rect.x + detail.edit-rect.width / 2) / 1px;
        out property <float> delete-x: (detail.delete-rect.x + detail.delete-rect.width / 2) / 1px;
        out property <float> delete-right: (detail.delete-rect.x + detail.delete-rect.width) / 1px;
        out property <float> action-y: (detail.edit-rect.y + detail.edit-rect.height / 2) / 1px;
        out property <[float]> heading-action-edges: [detail.edit-rect.width / 1px, detail.edit-rect.height / 1px, detail.delete-rect.width / 1px, detail.delete-rect.height / 1px];
        out property <float> regular-line-height: regular-metric.preferred-height / 1px;
        regular-metric := Text { visible:false; text:"Ag"; }
        out property <bool> back-focused: detail.back-focused;
        out property <bool> menu-shown: table.menu-shown;
        callback back;
        callback edited(string,string);
        callback deleted(string,string);
        callback searched(string,string);
        callback search-settings-requested(string);
        public function focus-back() { detail.focus-back(); }
        public function focus-edit() {detail.focus-edit();}
        public function focus-delete() {detail.focus-delete();}
        public function focus-search() {detail.focus-search();}
        public function show-menu() { table.present-menu("track-capture",0,false,20px,20px); }
        detail := PlaylistDetail {
            width: parent.width; height: parent.height; token: "playlist-id-7"; scope: "head-content-library-1"; name: "Unicode 音楽"; available: root.available;
            search-enabled:true;search-text:root.search-owner-text;search-context:root.search-context;display:root.display;
            search-edited(text,context)=>{root.searched(text,context);}
            search-settings-requested(context)=>{root.search-settings-requested(context);}
            back => { root.back(); } edit-requested(token,scope) => { root.edited(token,scope); } delete-requested(token,scope) => { root.deleted(token,scope); }
            table := SharedSongTable { x:0px; y:0px; width: detail.content-rect.width; height: detail.content-rect.height; detail:true; enabled:root.available; scope: "head-content-library-1"; model: [{text:"Synthetic track"}]; data: [{title:"Synthetic track",artist:"Artist",album:"Album",date:"2026",accessible-name:"Synthetic track"}]; cells: [{ready:true,checked:false}]; motion-allowed:false; focus-fallback => { detail.focus-back(); } }
        }
    }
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
fn show(view: &impl ComponentHandle, w: u32, h: u32) {
    view.window().set_size(slint::PhysicalSize::new(w, h));
    view.show().unwrap();
    render(view);
}
fn render(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    slint::platform::update_timers_and_animations();
}
fn click(view: &impl ComponentHandle, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}
fn shift_tab(view: &impl ComponentHandle) {
    use slint::platform::{Key, WindowEvent};
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(view, Key::Tab);
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}
fn snapshot(view: &impl ComponentHandle, name: &str) {
    if let Some(folder) = std::env::var_os("KOUPHONIC_PLAYLIST_QA_DIR") {
        use std::io::Write;
        let folder = std::path::PathBuf::from(folder);
        assert!(
            folder.is_absolute()
                && folder.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
        let image = view.window().take_snapshot().unwrap();
        let file = std::fs::File::create_new(folder.join(format!("{name}.ppm"))).unwrap();
        let mut file = std::io::BufWriter::new(file);
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for p in image.as_slice() {
            file.write_all(&[p.r, p.g, p.b]).unwrap();
        }
        file.flush().unwrap();
    }
}
#[test]
fn layout_released_measured_heading_count_and_expanded_grid_preserve_collapsed_geometry() {
    use slint::Model;
    let _time = platform();
    let overview = OverviewHarness::new().unwrap();
    overview.set_rows(rows());
    for (regular, large) in [(10., 40.), (14., 20.), (40., 10.), (40., 40.)] {
        overview.set_font_size(regular);
        overview.global::<Typography>().set_large(large);
        show(&overview, 700, 700);
        let minimum = overview.get_inline_minimum();
        for width in [
            212.,
            minimum + 16. - 1.,
            minimum + 16.,
            minimum + 16. + 1.,
            624.,
        ] {
            overview
                .window()
                .set_size(slint::LogicalSize::new(width, 700.));
            render(&overview);
            assert_eq!(
                overview.get_header_wrapped(),
                width - 16. < minimum,
                "fit {regular}/{large}/{width}/{minimum}"
            );
            overview.invoke_focus_create();
            render(&overview);
            assert!(overview.get_create_focused());
            let rect = overview.get_create_rect();
            assert!(rect.width > 0. && rect.height > 0.);
            if rect.width <= width - 40. {
                assert!(rect.x >= 11.5 && rect.x + rect.width <= width - 27.5);
            }
        }
    }
    overview.hide().unwrap();
    let name = GroupNameGeometryHarness::new().unwrap();
    for font in [10., 14., 40.] {
        name.set_font_size(font);
        show(&name, 212, 100);
        for count in ["1", "123456789"] {
            name.set_count(count.into());
            render(&name);
            let label = name.get_name_rect();
            let count = name.get_count_rect();
            assert!(
                (count.x + count.width - 200.).abs() < 0.6,
                "font={font}, count={count:?}, window={:?}",
                name.window().size()
            );
            assert!((label.width - (count.x - name.get_gap() - label.x).max(0.)).abs() < 0.6);
            assert!(count.width > 0. && label.width >= 0.);
        }
    }
    name.hide().unwrap();
    let workspace = LayoutGeometryHarness::new().unwrap();
    let close = |a: f32, b: f32| assert!((a - b).abs() < 0.6, "{a} != {b}");
    for (width, height) in [(362, 1000), (624, 441), (1100, 700), (1800, 700)] {
        show(&workspace, width, height);
        workspace.set_expanded(false);
        render(&workspace);
        let baseline = workspace.get_scene();
        let w = width as f32 - 24.;
        let h = height as f32 - 20.;
        let mode = workspace.get_mode();
        let left = match mode {
            2 => w * 0.35 - 4.,
            1 => w * 0.6,
            _ => w - (w * 0.35).min((w - 8.) / 2.) - 8.,
        };
        close(baseline.library.x, 12.);
        close(baseline.library.y, 12.);
        close(baseline.library.width, left);
        close(baseline.library.height, h);
        if mode == 0 {
            close(baseline.queue.x, 12. + left + 8.);
            close(baseline.queue.y, 12.);
            close(baseline.queue.height, h * 0.35 - 4.);
            close(baseline.artwork.y, 12. + h * 0.65 + 4.);
        }
        if mode == 1 {
            close(baseline.artwork.x, 12. + left + 8.);
            close(baseline.artwork.y, 12. + h * 0.5 + 4.);
            close(baseline.queue.height, h * 0.5 - 4.);
        }
        if mode == 2 {
            close(baseline.artwork.x, 12. + left + 8.);
            close(baseline.information.x, 12. + w * 0.65 + 4.);
            close(baseline.queue.x, 12. + w * 0.8 + 4.);
        }
        for (column, left_row, right_row) in [(0.12, 0.12, 0.88), (0.35, 0.6, 0.6), (0.88, 0.88, 0.12)] {
            let mut ratios = vec![
                0.6, 0.45, 0.5, 0.35, 0.7, 0.6, 0.35, 0.35, 0.65, 0.6, 0.35, 0.65, 0.8,
            ];
            ratios[6] = column;
            ratios[9] = left_row;
            workspace.set_ratios(ModelRc::new(VecModel::from(ratios)));
            workspace.set_expanded_right_ratio(right_row);
            workspace.set_expanded(true);
            render(&workspace);
            let s = workspace.get_scene();
            if mode == 0 {
                close(s.artwork.x, s.lyrics.x);
                close(s.queue.x, s.information.x);
                close(s.artwork.y, s.queue.y);
                close(s.artwork.width, s.lyrics.width);
                close(s.queue.width, s.information.width);
                close(s.artwork.height, h * left_row - 4.);
                close(s.queue.height, h * right_row - 4.);
                close(s.lyrics.height, h * (1. - left_row) - 4.);
                close(s.information.height, h * (1. - right_row) - 4.);
                close(s.queue.x - s.artwork.x - s.artwork.width, 8.);
                close(s.lyrics.y - s.artwork.y - s.artwork.height, 8.);
                close(s.information.y - s.queue.y - s.queue.height, 8.);
            } else if mode == 1 {
                close(s.lyrics.y, s.artwork.y);
                close(s.lyrics.height, s.artwork.height);
                close(s.artwork.x - s.lyrics.x - s.lyrics.width, 8.);
                close(s.queue.x, s.information.x);
                close(s.information.y - s.queue.y - s.queue.height, 8.);
                assert!(s.queue.x >= s.artwork.x + s.artwork.width);
            } else {
                for card in [&s.artwork, &s.information, &s.queue] {
                    close(card.y, s.lyrics.y);
                    close(card.height, s.lyrics.height);
                }
                assert!(s.artwork.x >= s.lyrics.x + s.lyrics.width);
                assert!(s.information.x >= s.artwork.x + s.artwork.width);
                assert!(s.queue.x >= s.information.x + s.information.width);
            }
            for card in [&s.artwork, &s.lyrics, &s.queue, &s.information] {
                assert!(card.x >= 0. && card.y >= 0. && card.width >= 0. && card.height >= 0.);
                assert!(
                    card.x + card.width <= width as f32 && card.y + card.height <= height as f32
                );
            }
            let seams = workspace.get_seams();
            assert_eq!(seams.row_count(), 3);
            if mode == 0 {
                assert_eq!(seams.row_data(0).unwrap().key, 6);
                assert_eq!(seams.row_data(0).unwrap().direction, -1.);
                let left = seams.row_data(1).unwrap();
                let right = seams.row_data(2).unwrap();
                assert_eq!(left.key, 9);
                assert_eq!(right.key, 13);
                close(left.rect.y, s.artwork.y + s.artwork.height);
                close(right.rect.y, s.queue.y + s.queue.height);
            } else {
                let expected = if mode == 1 { [3, 4, 5] } else { [10, 11, 12] };
                assert_eq!(seams.iter().map(|s| s.key).collect::<Vec<_>>(), expected);
            }
        }
        workspace.set_ratios(ModelRc::new(VecModel::from(vec![
            0.6, 0.45, 0.5, 0.35, 0.7, 0.6, 0.35, 0.35, 0.65, 0.6, 0.35, 0.65, 0.8,
        ])));
        workspace.set_expanded(false);
        render(&workspace);
        assert_eq!(workspace.get_scene(), baseline);
    }
    workspace.hide().unwrap();
}

#[test]
fn layout_shared_detail_preserves_same_visit_draft_and_emits_edits() {
    let _time = platform();
    let view = DetailHarness::new().unwrap();
    show(&view, 212, 441);
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = edits.clone();
    view.on_searched(move |text, context| {
        seen.borrow_mut()
            .push((text.to_string(), context.to_string()))
    });
    let settings = Rc::new(RefCell::new(Vec::new()));
    let opened = settings.clone();
    view.on_search_settings_requested(move |context| opened.borrow_mut().push(context));
    view.invoke_focus_search();
    render(&view);
    for ch in "abcdef".chars() {
        let text = ch.to_string();
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: text.clone().into(),
            });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: text.into() });
    }
    render(&view);
    assert_eq!(view.get_search_draft(), "abcdef");
    key(&view, slint::platform::Key::Home);
    view.set_search_owner_text("".into());
    view.set_display("image-publication-2".into());
    view.window().set_size(slint::LogicalSize::new(240., 441.));
    render(&view);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: "X".into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: "X".into() });
    render(&view);
    assert_eq!(
        view.get_search_draft(),
        "Xabcdef",
        "same visit equal projection/resize/image preserves draft/caret"
    );
    assert_eq!(edits.borrow().len(), 7);
    assert_eq!(edits.borrow().last().unwrap(), &("Xabcdef".into(), "visit-1".into()));
    key(&view, slint::platform::Key::Return);
    assert_eq!(edits.borrow().len(), 7);
    assert!(settings.borrow().is_empty());
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    render(&view);
    assert_eq!(edits.borrow().len(), 7);
    assert_eq!(&*settings.borrow(), &["visit-1"]);
    view.set_search_context("visit-2".into());
    render(&view);
    assert_eq!(view.get_search_draft(), "");
    view.set_search_owner_text("owner".into());
    render(&view);
    assert_eq!(view.get_search_draft(), "owner");
    view.set_search_context("".into());
    render(&view);
    view.invoke_focus_search();
    key(&view, slint::platform::Key::Return);
    render(&view);
    assert_eq!(edits.borrow().len(), 7);
    assert_eq!(&*settings.borrow(), &["visit-1"]);
    view.hide().unwrap();
}

#[test]
fn interaction_layout_uses_identical_breakpoint_equality_in_both_states() {
    let _time = platform();
    let view = LayoutGeometryHarness::new().unwrap();
    for (width, height, mode) in [
        (1049, 700, 0),
        (1050, 700, 1),
        (1349, 700, 1),
        (1350, 700, 2),
        (1099, 1000, 0),
        (1100, 1000, 1),
        (1800, 1000, 1),
        (1801, 1000, 2),
    ] {
        for expanded in [false, true] {
            view.set_expanded(expanded);
            show(&view, width, height);
            render(&view);
            assert_eq!(
                view.get_mode(),
                mode,
                "{width}x{height} expanded={expanded}"
            );
            let scene = view.get_scene();
            if expanded && mode == 0 {
                assert!(scene.lyrics.y >= scene.artwork.y + scene.artwork.height);
            }
            if expanded && mode > 0 {
                assert!(scene.artwork.x >= scene.lyrics.x + scene.lyrics.width);
            }
        }
    }
}

#[test]
fn layout_root_expansion_uses_displayed_grid_and_restores_collapsed_cards() {
    let reserve = env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap();
    std::thread::Builder::new()
        .name("playlist-layout-ui-render".into())
        .stack_size(reserve)
        .spawn(check_root_expansion_layout)
        .unwrap()
        .join()
        .unwrap();
}

fn check_root_expansion_layout() {
    use slint::Model;
    let _time = platform();
    let view = MainWindow::new().unwrap();
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_field_table_mode(true);
    view.set_field_search_context("songs-visit".into());
    view.set_rail_choice(1);
    view.set_collection_motion(false);
    for (regular, large) in [(14., 20), (10., 40), (40., 10)] {
        view.set_song_font_size(regular);
        view.set_large_font_size(large);
        for (width, height) in [(624, 441), (624, 1000), (1800, 700)] {
            show(&view, width, height);
            view.set_section(0);
            view.set_artwork_focus(false);
            render(&view);
            render(&view);
            let collapsed = view.get_displayed_scene();
            let ratios = view.get_layout_ratios();
            let clip = view.get_song_geometry_clip();
            let client = view.window().size();
            assert!(clip.x >= 0. && clip.y >= 0. && clip.width >= 0. && clip.height >= 0.);
            assert!(
                clip.x + clip.width <= client.width as f32 + 0.6
                    && clip.y + clip.height <= client.height as f32 + 0.6
            );
            view.invoke_toggle_artwork();
            render(&view);
            render(&view);
            assert!(view.get_lyrics_visible() && view.get_artwork_expanded());
            assert_eq!(view.get_song_geometry_clip().width, 0.);
            assert_eq!(view.get_detail_geometry_clip().width, 0.);
            let expanded = view.get_displayed_scene();
            if view.get_workspace_mode() == 0 {
                assert!((expanded.artwork.x - expanded.lyrics.x).abs() < 0.6);
                assert!((expanded.queue.x - expanded.information.x).abs() < 0.6);
                assert!((expanded.artwork.y - expanded.queue.y).abs() < 0.6);
                assert!((expanded.lyrics.y - expanded.information.y).abs() < 0.6);
                assert!(expanded.queue.x >= expanded.artwork.x + expanded.artwork.width);
                assert!(expanded.lyrics.y >= expanded.artwork.y + expanded.artwork.height);
            } else {
                assert!(expanded.artwork.x >= expanded.lyrics.x + expanded.lyrics.width);
                if view.get_workspace_mode() == 1 {
                    assert!((expanded.queue.x - expanded.information.x).abs() < 0.6);
                    assert!(expanded.information.y >= expanded.queue.y + expanded.queue.height);
                } else {
                    assert!(expanded.information.x >= expanded.artwork.x + expanded.artwork.width);
                    assert!(
                        expanded.queue.x >= expanded.information.x + expanded.information.width
                    );
                }
            }
            let extent = view.window().size().width as f32 - expanded.rail;
            for rect in [
                &expanded.artwork,
                &expanded.queue,
                &expanded.information,
                &expanded.lyrics,
            ] {
                assert!(rect.x >= 0. && rect.y >= 0. && rect.width >= 0. && rect.height >= 0.);
                assert!(
                    rect.x + rect.width <= extent + 0.6
                        && rect.y + rect.height <= view.get_workspace_support_height() + 0.6
                );
            }
            view.set_motion_active(true);
            assert!(!view.get_divider_input_enabled());
            view.set_motion_active(false);
            assert!(view.get_divider_input_enabled());
            view.set_eq_visible(true);
            assert!(!view.get_divider_input_enabled());
            view.set_eq_visible(false);
            assert!(view.get_divider_input_enabled());
            view.set_section(1);
            render(&view);
            render(&view);
            assert!(!view.get_artwork_expanded() && !view.get_lyrics_visible());
            let back = view.get_displayed_scene();
            assert_eq!(back.artwork, collapsed.artwork);
            assert_eq!(back.queue, collapsed.queue);
            assert_eq!(back.information, collapsed.information);
            view.set_section(0);
            view.set_artwork_focus(false);
            render(&view);
            assert_eq!(
                view.get_layout_ratios().iter().collect::<Vec<_>>(),
                ratios.iter().collect::<Vec<_>>()
            );
        }
    }
    view.set_section(4);
    view.set_detail_available(true);
    view.set_playlist_search_context("playlist-visit".into());
    view.set_song_font_size(40.);
    show(&view, 624, 441);
    render(&view);
    render(&view);
    assert!(
        !view.get_track_viewport_active(),
        "short font40 detail has no visible track body"
    );
    view.hide().unwrap();
}

fn rows() -> ModelRc<PlaylistRow> {
    ModelRc::new(VecModel::from(
        (0..3)
            .map(|i| PlaylistRow {
                count: "".into(),
                token: format!("id-{i}").into(),
                name: "Duplicate name 音楽".into(),
                ready: true,
                checked: i != 1,
            })
            .collect::<Vec<_>>(),
    ))
}
fn dialog() -> DialogHarness {
    let view = DialogHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.set_motion_allowed(false);
    view.set_destinations(rows());
    let weak = view.as_weak();
    view.on_edited(move |draft| {
        let view = weak.upgrade().unwrap();
        view.set_validated(draft.clone());
        view.set_normalized(presentation::normalized_name(&draft).unwrap_or("").into());
    });
    show(&view, 640, 720);
    view
}

#[test]
fn bounded_borrowed_page_and_unicode_name_admission() {
    use presentation::*;
    assert_eq!(MAX_PAGE_BYTES, 256 * 1024);
    assert_eq!(normalized_name(" \t音楽\u{3000}"), Some("音楽"));
    for bad in [
        "".to_string(),
        " \u{3000}\t".to_string(),
        "bad\0name".to_string(),
        "x".repeat(129),
        "😀".repeat(129),
        " ".repeat(513),
    ] {
        assert_eq!(normalized_name(&bad), None);
    }
    assert_eq!(normalized_name(&"😀".repeat(128)).unwrap().len(), 512);
    let row = Row {
        count: None,
        token: "id",
        name: "音楽",
        ready: true,
    };
    assert_eq!(admit_page(&[row], "rev"), Ok(()));
    assert_eq!(admit_page(&[row; 129], "rev"), Err(AdmissionError::Count));
    assert_eq!(
        admit_page(&[row, row], "rev"),
        Err(AdmissionError::Identity)
    );
    assert_eq!(
        admit_page(
            &[
                Row {
                    token: "different",
                    ..row
                },
                row
            ],
            "rev"
        ),
        Ok(())
    );
    assert_eq!(
        admit_page(&[Row { token: "", ..row }], "rev"),
        Err(AdmissionError::Identity)
    );
    assert_eq!(
        admit_page(&[Row { name: " ", ..row }], "rev"),
        Err(AdmissionError::Name)
    );
    assert_eq!(
        admit_page(
            &[Row {
                token: "",
                name: "",
                count: None,
                ready: false
            }],
            "rev"
        ),
        Ok(())
    );
    assert_eq!(admit_page(&[], ""), Err(AdmissionError::Identity));
}

#[test]
fn row_whitespace_opens_and_actions_checks_are_isolated_even_with_other_selection() {
    platform();
    let view = EntryHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    show(&view, 600, 200);
    let opened = Rc::new(Cell::new(0));
    let seen = opened.clone();
    view.on_opened(move || seen.set(seen.get() + 1));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let seen = actions.clone();
    view.on_acted(move |a| seen.borrow_mut().push(a));
    let checks = Rc::new(Cell::new(0));
    let seen = checks.clone();
    view.on_checked(move |_| seen.set(seen.get() + 1));
    for (w, font) in [(600, 14.), (240, 40.)] {
        view.window().set_size(slint::PhysicalSize::new(w, 260));
        view.set_font_size(font);
        render(&view);
        assert!(view.get_row_height() <= 260.);
        click(&view, view.get_name_x(), view.get_name_y());
        assert_eq!(opened.get(), 1);
        click(&view, view.get_check_x(), view.get_name_y());
        assert_eq!(checks.get(), 1);
        assert!(view.get_actions_right() <= w as f32);
        let step = (view.get_actions_right() - view.get_actions_x()) / 3.;
        for i in 0..3 {
            click(
                &view,
                view.get_actions_x() + step * (i as f32 + 0.5) - 3.,
                view.get_actions_y(),
            );
        }
        assert_eq!(
            &*actions.borrow(),
            &[
                PlaylistAction::AddQueue,
                PlaylistAction::Play,
                PlaylistAction::Shuffle
            ]
        );
        assert_eq!(opened.get(), 1);
        snapshot(&view, &format!("entry-{w}-{font}"));
        opened.set(0);
        checks.set(0);
        actions.borrow_mut().clear();
    }
    view.set_ready(false);
    render(&view);
    click(&view, view.get_name_x(), view.get_name_y());
    assert_eq!(opened.get(), 0);
}

#[test]
fn overview_bulk_is_one_capture_and_row_keeps_its_id() {
    let time = platform();
    let view = OverviewHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.set_rows(rows());
    show(&view, 780, 700);
    let acts = Rc::new(RefCell::new(Vec::new()));
    let seen = acts.clone();
    view.on_bulk_action(move |a, id, rev| {
        seen.borrow_mut().push((a, id.to_string(), rev.to_string()))
    });
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    view.on_opened(move |id, _| seen.borrow_mut().push(id.to_string()));
    view.invoke_focus_playlist(1, "id-1".into());
    render(&view);
    time.set(Duration::from_millis(2));
    render(&view);
    key(&view, slint::platform::Key::Return);
    assert_eq!(&*opened.borrow(), &["id-1"]);
    // Bottom actions: Add Queue / Play / Shuffle / Delete, one captured intent.
    click(
        &view,
        8. + view.get_footer_actions_x() + 2.5 * view.get_footer_action_unit() + 8.,
        8. + view.get_footer_y() + view.get_footer_height() / 2.,
    );
    assert_eq!(
        &*acts.borrow(),
        &[(
            PlaylistAction::Shuffle,
            "selection-1".to_string(),
            "catalog-1".to_string()
        )]
    );
    view.invoke_focus_playlist(1, "stale".into());
    assert!(view.get_create_focused());
    view.set_selected_count(0);
    render(&view);
    assert!(!view.get_bulk_visible());
    assert!(view.get_footer_height() > 0.);
    assert_eq!(view.get_footer_label(), "3 playlists");
    view.set_rows(ModelRc::default());
    view.set_total_count(0);
    render(&view);
    snapshot(&view, "overview-empty");
}

#[test]
fn repair_persistent_footer_counts_alignment_and_selection_readiness() {
    platform();
    let view = OverviewHarness::new().unwrap();
    view.set_rows(rows());
    show(&view, 780, 700);
    assert_eq!(view.get_header_check_x(), view.get_body_check_x());
    view.set_next_page("".into());
    render(&view);
    assert_eq!(view.get_body_y() + view.get_body_height(), view.get_footer_y());
    assert_eq!(
        view.get_footer_label(),
        "3 playlists · 2 playlists selected"
    );
    let before = (
        view.get_footer_y(),
        view.get_footer_height(),
        view.get_body_height(),
    );
    view.set_selected_count(0);
    render(&view);
    assert_eq!(
        before,
        (
            view.get_footer_y(),
            view.get_footer_height(),
            view.get_body_height()
        )
    );
    assert_eq!(view.get_footer_label(), "3 playlists");
    view.set_total_count(1);
    view.set_selected_count(1);
    render(&view);
    assert_eq!(view.get_footer_label(), "1 playlist · 1 playlist selected");
    let calls = Rc::new(Cell::new(0));
    let seen = calls.clone();
    view.on_all_requested(move |_, _| seen.set(seen.get() + 1));
    view.set_selection_ready(false);
    render(&view);
    click(&view, 38., 38.);
    assert_eq!(calls.get(), 0);
    view.set_selection_ready(true);
    view.set_selection_pending(true);
    render(&view);
    assert_eq!(
        view.get_footer_label(),
        "1 playlist · 1 playlist selected · Updating selection…"
    );
    click(&view, 38., 38.);
    assert_eq!(calls.get(), 0);
    view.set_selection_pending(false);
    view.set_selection_partial(true);
    render(&view);
    click(&view, 38., 38.);
    assert_eq!(calls.get(), 1);
}

fn repair_check_pixel(view: &impl ComponentHandle, x: f32, y: f32) -> (u8, u8, u8) {
    render(view);
    let image = view.window().take_snapshot().unwrap();
    let pixel = image.as_slice()[y.round() as usize * image.width() as usize + x.round() as usize];
    (pixel.r, pixel.g, pixel.b)
}

#[test]
fn repair_controlled_header_follows_async_owner_for_five_offscreen_rows() {
    platform();
    let view = OverviewHarness::new().unwrap();
    view.set_font_size(40.);
    view.set_next_page("".into());
    view.set_rows(ModelRc::new(VecModel::from(
        (1..=5)
            .map(|i| PlaylistRow {
                count: "".into(),
                token: format!("p:{i}").into(),
                name: format!("Generated {i}").into(),
                checked: false,
                ready: true,
            })
            .collect::<Vec<_>>(),
    )));
    view.set_total_count(5);
    view.set_selected_count(0);
    view.set_revision("catalog:1:initial".into());
    show(&view, 800, 500);
    assert!(
        view.get_body_height() < view.get_row_unit() * 5.,
        "the five-row selection includes offscreen rows"
    );
    let sample = || {
        repair_check_pixel(
            &view,
            8. + view.get_header_check_x() + view.get_row_unit() * 0.30,
            16. + view.get_row_unit() * 0.30,
        )
    };
    let empty = sample();
    view.set_all_checked(true);
    view.set_selected_count(5);
    let checked = sample();
    assert_ne!(empty, checked);
    view.set_all_checked(false);
    view.set_selected_count(0);
    assert_eq!(sample(), empty, "owner calibration follows true and false");
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let weak = view.as_weak();
    view.on_all_requested(move |desired, revision| {
        seen.borrow_mut().push((desired, revision.to_string()));
        weak.upgrade().unwrap().set_selection_pending(true);
    });
    for (i, desired) in [true, false, true].into_iter().enumerate() {
        let previous_owner = view.get_all_checked();
        let revision = view.get_revision().to_string();
        click(
            &view,
            8. + view.get_header_check_x() + view.get_row_unit() / 2.,
            16. + view.get_row_unit() / 2.,
        );
        assert_eq!(events.borrow()[i], (desired, revision));
        assert_eq!(
            view.get_all_checked(),
            previous_owner,
            "input emits a request without changing its owner"
        );
        assert!(view.get_selection_pending());
        view.set_all_checked(desired);
        view.set_selected_count(if desired { 5 } else { 0 });
        view.set_revision(format!("catalog:1:after-{i}").into());
        view.set_selection_pending(false);
        assert_eq!(
            sample(),
            if desired { checked } else { empty },
            "actual header follows asynchronous owner completion {i}"
        );
        assert_eq!(
            view.get_footer_label(),
            if desired {
                "5 playlists · 5 playlists selected"
            } else {
                "5 playlists"
            }
        );
    }
    assert_eq!(
        events.borrow().iter().map(|e| e.0).collect::<Vec<_>>(),
        vec![true, false, true]
    );
    // Reach the real header FocusScope from Create, then request clear by Space.
    view.invoke_focus_create();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Tab);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Space);
    assert_eq!(events.borrow().last().unwrap().0, false);
    assert_eq!(events.borrow().len(), 4);
    view.set_all_checked(false);
    view.set_selected_count(0);
    view.set_revision("catalog:1:after-keyboard".into());
    view.set_selection_pending(false);
    assert_eq!(sample(), empty);
    println!(
        "controlled actual header: desired=true,false,true; owner=5,0,5; pixels={checked:?},{empty:?},{checked:?}; keyboard clear follows owner"
    );
}

#[test]
fn repair_controlled_row_and_ax_checkbox_emit_requests_without_local_state() {
    platform();
    let row = EntryHarness::new().unwrap();
    show(&row, 600, 200);
    let sample = || repair_check_pixel(&row, row.get_unit() * 0.3, row.get_unit() * 0.3);
    let empty = sample();
    row.set_row_checked(true);
    let checked = sample();
    row.set_row_checked(false);
    assert_eq!(sample(), empty);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    row.on_checked(move |desired| seen.borrow_mut().push(desired));
    for desired in [true, false] {
        click(&row, row.get_check_x(), row.get_name_y());
        assert_eq!(events.borrow().last(), Some(&desired));
        assert_eq!(row.get_row_checked(), !desired);
        assert_eq!(
            sample(),
            if desired { empty } else { checked },
            "no optimistic child mutation"
        );
        row.set_row_checked(desired);
        assert_eq!(
            sample(),
            if desired { checked } else { empty },
            "row owner update remains bound after input"
        );
    }
    key(&row, slint::platform::Key::Space);
    assert_eq!(&*events.borrow(), &[true, false, true]);
    row.set_row_checked(true);
    assert_eq!(sample(), checked);
    let control = OwnerCheckHarness::new().unwrap();
    show(&control, 160, 160);
    let ax_events = Rc::new(RefCell::new(Vec::new()));
    let seen = ax_events.clone();
    control.on_requested(move |desired| seen.borrow_mut().push(desired));
    control.invoke_activate_ax();
    control.invoke_activate_ax(); // refused/no acknowledgement: same owner value
    assert!(!control.get_owner_checked());
    assert_eq!(&*ax_events.borrow(), &[true, true]);
    control.set_owner_checked(true);
    control.invoke_activate_ax();
    assert!(control.get_owner_checked());
    assert_eq!(&*ax_events.borrow(), &[true, true, false]);
    control.set_owner_checked(false);
    control.invoke_focus_check();
    key(&control, slint::platform::Key::Space);
    assert_eq!(&*ax_events.borrow(), &[true, true, false, true]);
    control.set_enabled(false);
    render(&control);
    control.invoke_activate_ax();
    key(&control, slint::platform::Key::Space);
    assert!(!control.get_owner_checked());
    assert_eq!(
        ax_events.borrow().len(),
        4,
        "disabled input cannot change or request state"
    );
}

#[test]
fn repair_controlled_header_rejects_stale_held_publications_and_preserves_partial_refusal() {
    platform();
    let view = OverviewHarness::new().unwrap();
    view.set_rows(rows());
    view.set_total_count(5);
    view.set_selected_count(0);
    show(&view, 780, 700);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    view.on_all_requested(move |desired, revision| {
        seen.borrow_mut().push((desired, revision.to_string()))
    });
    let x = 8. + view.get_header_check_x() + view.get_row_unit() / 2.;
    let y = 16. + view.get_row_unit() / 2.;
    for change in ["revision", "state", "partial", "ready", "pending"] {
        view.set_all_checked(false);
        view.set_selection_partial(false);
        view.set_selection_ready(true);
        view.set_selection_pending(false);
        view.set_revision(format!("before:{change}").into());
        render(&view);
        let count = events.borrow().len();
        pointer_phase(&view, x, y, true);
        match change {
            "revision" => view.set_revision("replacement".into()),
            "state" => view.set_all_checked(true),
            "partial" => view.set_selection_partial(true),
            "ready" => view.set_selection_ready(false),
            "pending" => view.set_selection_pending(true),
            _ => unreachable!(),
        }
        render(&view);
        pointer_phase(&view, x, y, false);
        assert_eq!(
            events.borrow().len(),
            count,
            "held input rejects {change} publication"
        );
    }
    view.set_all_checked(false);
    view.set_selection_partial(true);
    view.set_selected_count(2);
    view.set_selection_ready(true);
    view.set_selection_pending(false);
    view.set_revision("partial-refused".into());
    let mixed = repair_check_pixel(&view, x - 6., y - 6.);
    let before = events.borrow().len();
    click(&view, x, y);
    click(&view, x, y); // owner refuses both: each request remains explicit true
    assert_eq!(
        &events.borrow()[before..],
        &[
            (true, "partial-refused".into()),
            (true, "partial-refused".into())
        ]
    );
    assert!(!view.get_all_checked() && view.get_selection_partial());
    assert_eq!(repair_check_pixel(&view, x - 6., y - 6.), mixed);
    for total in [0, -1] {
        view.set_total_count(total);
        view.set_all_checked(false);
        view.set_selected_count(0);
        view.set_selection_partial(false);
        view.set_selection_ready(false);
        render(&view);
        let count = events.borrow().len();
        click(&view, x, y);
        assert_eq!(
            events.borrow().len(),
            count,
            "empty/unknown owner refuses input without local change"
        );
        assert!(!view.get_all_checked());
    }
}

#[test]
fn explicit_submit_matching_outcome_reentrancy_and_stale_retirement() {
    platform();
    let view = dialog();
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let weak = view.as_weak();
    view.on_submitted(move |a, s, t, n, r, c| {
        seen.borrow_mut().push((
            a,
            s,
            t.to_string(),
            n.to_string(),
            r.to_string(),
            c.to_string(),
        ));
        weak.upgrade()
            .unwrap()
            .invoke_outcome(s, false, "Rejected".into());
    });
    view.invoke_open(PlaylistDialogKind::Create, "".into(), "".into(), "".into());
    render(&view);
    assert!(view.get_name_focused());
    assert_eq!(view.get_draft(), "");
    assert!(!view.get_can_submit());
    // Real editor key input. Enter submits the validated Unicode name.
    for ch in [" ", "音", "楽", " "] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: ch.into() });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: ch.into() });
    }
    key(&view, slint::platform::Key::Return);
    key(&view, slint::platform::Key::Tab);
    assert_eq!(events.borrow().len(), 1);
    assert!(!view.get_pending());
    assert_eq!(view.get_notice(), "Rejected");
    assert_eq!(events.borrow()[0].3, "音楽");
    view.invoke_submit();
    assert_eq!(events.borrow().len(), 2);
    assert!(events.borrow()[1].1 > events.borrow()[0].1);
    let seen = events.clone();
    view.on_submitted(move |a, s, t, n, r, c| {
        seen.borrow_mut().push((
            a,
            s,
            t.to_string(),
            n.to_string(),
            r.to_string(),
            c.to_string(),
        ))
    });
    view.invoke_submit();
    let serial = view.get_serial();
    assert!(view.get_pending());
    view.invoke_submit();
    assert_eq!(events.borrow().len(), 3);
    view.invoke_outcome(serial - 1, true, "".into());
    assert!(view.get_shown());
    assert!(view.get_pending());
    view.set_revision("catalog-2".into());
    render(&view);
    assert!(!view.get_shown());
    assert!(view.get_opener_focused());
    view.invoke_open(
        PlaylistDialogKind::Rename,
        "playlist-id".into(),
        "Same name".into(),
        "".into(),
    );
    view.invoke_submit();
    assert!(view.get_pending());
    view.invoke_outcome(serial, true, "".into());
    assert!(view.get_shown());
    view.invoke_outcome(view.get_serial(), true, "".into());
    assert!(!view.get_shown());
}

#[test]
fn destination_single_id_capture_and_create_and_append() {
    platform();
    let view = dialog();
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    view.on_submitted(move |a, s, t, n, r, c| {
        seen.borrow_mut().push((
            a,
            s,
            t.to_string(),
            n.to_string(),
            r.to_string(),
            c.to_string(),
        ))
    });
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "track-capture".into(),
    );
    render(&view);
    view.invoke_choose(-1);
    view.invoke_choose(3);
    assert!(events.borrow().is_empty());
    view.invoke_choose(1);
    view.invoke_choose(0);
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(events.borrow()[0].0, PlaylistSubmission::Append);
    assert_eq!(events.borrow()[0].2, "id-1");
    assert_eq!(events.borrow()[0].5, "track-capture");
    view.invoke_outcome(view.get_serial(), true, "".into());
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "second-capture".into(),
    );
    render(&view);
    for ch in ["N", "e", "w"] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: ch.into() });
    }
    view.invoke_submit();
    assert_eq!(events.borrow()[1].0, PlaylistSubmission::CreateAndAppend);
    assert_eq!(events.borrow()[1].5, "second-capture");
    view.invoke_outcome(view.get_serial(), true, "".into());
    view.window().set_size(slint::PhysicalSize::new(240, 340));
    view.set_font_size(40.);
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "keyboard-source".into(),
    );
    render(&view);
    key(&view, slint::platform::Key::Tab);
    render(&view);
    snapshot(&view, "destination-keyboard-target-240-40");
    key(&view, slint::platform::Key::Return);
    assert_eq!(events.borrow().len(), 3);
    assert_eq!(events.borrow()[2].0, PlaylistSubmission::Append);
    assert_eq!(events.borrow()[2].2, "id-0");
    assert_eq!(events.borrow()[2].5, "keyboard-source");
}

#[test]
fn compact_playlist_dialog_body_stays_above_its_footer() {
    use slint::private_unstable_api::re_exports::{
        AccessibleStringProperty, Flickable, ItemRc, WindowInner,
    };
    use std::ops::ControlFlow;

    platform();
    let view = dialog();
    for (width, height, font) in [(640, 720, 14.), (240, 340, 40.)] {
        view.window().set_size(slint::PhysicalSize::new(width, height));
        view.set_font_size(font);
        for (kind, confirm_label) in [
            (PlaylistDialogKind::Create, "Create"),
            (PlaylistDialogKind::Rename, "Save"),
            (PlaylistDialogKind::Delete, "Delete playlist"),
        ] {
            view.invoke_open(kind, "playlist-id".into(), "Evening 音楽".into(), "".into());
            render(&view);

            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            let mut viewport = None;
            let mut cancel = None;
            let mut confirm = None;
            root.visit_descendants(|item| {
                if item.is_visible() {
                    let bounds = item.geometry();
                    let position = item.map_to_window(bounds.origin);
                    if item.downcast::<Flickable>().is_some() {
                        viewport = Some((position.y, bounds.size.height));
                    } else if !item.supported_accessibility_actions().is_empty() {
                        let action = item.accessible_string_property(AccessibleStringProperty::Label);
                        let extents = (position.y, position.y + bounds.size.height);
                        match action.as_deref() {
                            Some("Cancel") => cancel = Some(extents),
                            Some(label) if label == confirm_label => confirm = Some(extents),
                            _ => {}
                        }
                    }
                }
                ControlFlow::<()>::Continue(())
            });
            let (top, body_height) = viewport.expect("visible dialog body");
            let (cancel_top, cancel_bottom) = cancel.expect("visible Cancel button");
            let (confirm_top, confirm_bottom) = confirm.expect("visible confirmation button");
            let actions_top = cancel_top.min(confirm_top);
            let actions_bottom = cancel_bottom.max(confirm_bottom);
            assert!(
                (top - view.get_surface_y()).abs() < 0.5,
                "{kind:?} body starts at the surface top in a {width}×{height} window"
            );
            assert!(
                body_height > 0. && top + body_height <= actions_top,
                "{kind:?} body ({top} + {body_height}) stays above the actions ({actions_top}) in a {width}×{height} window"
            );
            assert!(actions_bottom <= top + view.get_surface_height());

            click(&view, view.get_surface_x() + 2., top + 2.);
            assert!(view.get_shown());
            key(&view, slint::platform::Key::Escape);
            assert!(!view.get_shown());
            assert!(view.get_opener_focused());
        }
    }
}

#[test]
fn dialog_motion_containment_escape_focus_trap_and_whitespace_hits() {
    let time = platform();
    let view = dialog();
    let under = Rc::new(Cell::new(0));
    let seen = under.clone();
    view.on_underlay(move || seen.set(seen.get() + 1));
    for (speed, ms) in [(0, 260), (1, 182), (2, 117), (3, 0)] {
        view.set_motion_allowed(true);
        view.set_speed(speed);
        view.invoke_open(PlaylistDialogKind::Create, "".into(), "".into(), "".into());
        render(&view);
        if ms > 0 {
            assert!(view.get_progress() < 1.);
            time.set(time.get() + Duration::from_millis(ms / 2));
            render(&view);
            assert!(view.get_progress() > 0. && view.get_progress() < 1.);
        }
        time.set(time.get() + Duration::from_millis(ms + 1));
        render(&view);
        assert_eq!(view.get_progress(), 1.);
        assert!(!view.get_active());
        assert!(!view.window().has_active_animations());
        view.invoke_dismiss();
        render(&view);
    }
    view.set_motion_allowed(false);
    for (w, h, font, scale) in [
        (240, 340, 40., 1.),
        (640, 720, 14., 1.5),
        (640, 720, 40., 2.),
    ] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        view.window().set_size(slint::PhysicalSize::new(
            (w as f32 * scale) as u32,
            (h as f32 * scale) as u32,
        ));
        view.set_font_size(font);
        view.invoke_open(
            PlaylistDialogKind::Destination,
            "".into(),
            "".into(),
            "source".into(),
        );
        render(&view);
        assert!(view.get_surface_x() >= 0. && view.get_surface_y() >= 0.);
        assert!(view.get_surface_x() + view.get_surface_width() <= w as f32 + 0.5);
        assert!(view.get_surface_y() + view.get_surface_height() <= h as f32 + 0.5);
        click(&view, view.get_surface_x() + 2., view.get_surface_y() + 2.);
        assert!(view.get_shown());
        assert_eq!(under.get(), 0);
        shift_tab(&view);
        render(&view);
        assert!(view.get_cancel_focused());
        key(&view, slint::platform::Key::Tab);
        render(&view);
        assert!(view.get_name_focused());
        snapshot(&view, &format!("destination-{w}-{font}-{scale}"));
        key(&view, slint::platform::Key::Escape);
        assert!(!view.get_shown());
        assert!(view.get_opener_focused());
    }
    view.invoke_open(PlaylistDialogKind::Create, "".into(), "".into(), "".into());
    render(&view);
    click(&view, 1., 1.);
    assert!(!view.get_shown());
    assert_eq!(under.get(), 0);
}

#[test]
fn shared_table_slot_detail_actions_back_and_menu_escape() {
    use slint::Model;
    platform();
    let view = DetailHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    show(&view, 780, 720);
    let backs = Rc::new(Cell::new(0));
    let seen = backs.clone();
    view.on_back(move || seen.set(seen.get() + 1));
    let acts = Rc::new(RefCell::new(Vec::new()));
    let seen = acts.clone();
    view.on_edited(move |t, s| {
        seen.borrow_mut()
            .push(("edit", t.to_string(), s.to_string()))
    });
    let seen = acts.clone();
    view.on_deleted(move |t, s| {
        seen.borrow_mut()
            .push(("delete", t.to_string(), s.to_string()))
    });
    for (w, font) in [(780, 14.), (240, 40.)] {
        view.window().set_size(slint::PhysicalSize::new(w, 720));
        view.set_font_size(font);
        for title_font in [40., 20.] {
            view.global::<Typography>().set_large(title_font);
            render(&view);
            let expected_edge = (view.get_regular_line_height() + 12.).max(36.);
            assert_eq!(
                view.get_heading_action_edges().iter().collect::<Vec<_>>(),
                [expected_edge; 4],
                "heading action sizes with regular text {font} and title text {title_font}"
            );
        }
        assert!(view.get_body_height() > 100.);
        view.invoke_focus_edit();
        render(&view);
        click(&view, view.get_edit_x(), view.get_action_y());
        view.invoke_focus_delete();
        render(&view);
        assert!(view.get_delete_right() <= w as f32);
        click(&view, view.get_delete_x(), view.get_action_y());
        assert_eq!(
            &*acts.borrow(),
            &[
                (
                    "edit",
                    "playlist-id-7".into(),
                    "head-content-library-1".into()
                ),
                (
                    "delete",
                    "playlist-id-7".into(),
                    "head-content-library-1".into()
                )
            ]
        );
        acts.borrow_mut().clear();
        snapshot(&view, &format!("detail-{w}-{font}"));
    }
    view.invoke_show_menu();
    render(&view);
    assert!(view.get_menu_shown());
    key(&view, slint::platform::Key::Escape);
    render(&view);
    assert!(!view.get_menu_shown());
    assert_eq!(backs.get(), 0);
    view.invoke_focus_back();
    key(&view, slint::platform::Key::Escape);
    assert_eq!(backs.get(), 1);
    view.set_available(false);
    render(&view);
    click(&view, view.get_edit_x(), view.get_action_y());
    click(&view, view.get_delete_x(), view.get_action_y());
    assert!(acts.borrow().is_empty());
}

#[test]
fn overview_scaled_page_action_id_and_page_checkbox_intents() {
    let time = platform();
    let view = OverviewHarness::new().unwrap();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.set_rows(rows());
    show(&view, 780, 700);
    let acts = Rc::new(RefCell::new(Vec::new()));
    let seen = acts.clone();
    view.on_row_action(move |a, id, rev| {
        seen.borrow_mut().push((a, id.to_string(), rev.to_string()))
    });
    let all = Rc::new(RefCell::new(Vec::new()));
    let seen = all.clone();
    view.on_all_requested(move |checked, rev| seen.borrow_mut().push((checked, rev.to_string())));
    click(&view, 38., 38.);
    assert_eq!(&*all.borrow(), &[(true, "catalog-1".into())]);
    // Unchecked middle row; other rows are checked. Action still targets id-1.
    click(
        &view,
        8. + view.get_row_play_x(),
        8. + view.get_body_y() + view.get_row_unit() * 1.5,
    );
    assert_eq!(
        &*acts.borrow(),
        &[(PlaylistAction::Play, "id-1".into(), "catalog-1".into())]
    );
    for (w, font, scale) in [(780, 14., 1.), (240, 40., 1.), (640, 40., 1.5)] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        view.window().set_size(slint::PhysicalSize::new(
            (w as f32 * scale) as u32,
            (700. * scale) as u32,
        ));
        view.set_font_size(font);
        render(&view);
        assert!(
            view.get_body_height() >= 80.,
            "usable playlist viewport at {w}/{font}"
        );
        let footer = view.get_footer_rect();
        assert_eq!(footer.x, 4.);
        assert_eq!(footer.width, w as f32 - 16. - 2. * footer.x);
        assert_eq!(footer.y + footer.height, 680.);
        assert_eq!(view.get_footer_action_unit(), footer.height.min(44.));
        if w >= 640 {
            let actions_right = view.get_footer_actions_x() + 4. * view.get_footer_action_unit() + 12.;
            assert_eq!(actions_right, footer.x + footer.width);
        }
        snapshot(&view, &format!("overview-{w}-{font}-{scale}"));
        view.invoke_focus_create();
        let mut reached_last = false;
        for _ in 0..40 {
            key(&view, slint::platform::Key::Tab);
            render(&view);

            if view.get_focused_bulk() >= 0 {
                assert!(
                    view.get_bulk_focus_contained(),
                    "focused bulk action fully revealed at {w}/{font}"
                );
            }
            if view.get_focused_bulk() == 3 {
                reached_last = true;
                break;
            }
        }
        assert!(reached_last, "Delete reachable by keyboard at {w}/{font}");
        snapshot(
            &view,
            &format!("overview-delete-focused-{w}-{font}-{scale}"),
        );
        shift_tab(&view);
        render(&view);
        assert_eq!(view.get_focused_bulk(), 2);
        assert!(view.get_bulk_focus_contained());
    }
    view.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1. });
    view.window().set_size(slint::PhysicalSize::new(780, 700));
    view.set_font_size(14.);
    view.set_rows(ModelRc::new(VecModel::from(
        (0..128)
            .map(|i| PlaylistRow {
                count: "".into(),
                token: format!("p-{i}").into(),
                name: format!("Playlist {i}").into(),
                ready: true,
                checked: false,
            })
            .collect::<Vec<_>>(),
    )));
    view.invoke_focus_playlist(127, "p-127".into());
    render(&view);
    time.set(Duration::from_millis(2));
    render(&view);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    view.on_opened(move |id, _| seen.borrow_mut().push(id.to_string()));
    key(&view, slint::platform::Key::Return);
    assert_eq!(&*opened.borrow(), &["p-127"]);
}

#[test]
fn delete_confirmation_cancel_and_pending_escape_are_single_intents() {
    platform();
    let view = dialog();
    let submits = Rc::new(Cell::new(0));
    let seen = submits.clone();
    view.on_submitted(move |a, _, target, _, _, _| {
        assert_eq!(a, PlaylistSubmission::Delete);
        assert_eq!(target, "captured-selection");
        seen.set(seen.get() + 1);
    });
    view.invoke_open(
        PlaylistDialogKind::Delete,
        "captured-selection".into(),
        "2 playlists".into(),
        "".into(),
    );
    render(&view);
    assert!(view.get_cancel_focused());
    key(&view, slint::platform::Key::Space);
    assert!(!view.get_shown());
    assert_eq!(submits.get(), 0);
    view.invoke_open(
        PlaylistDialogKind::Delete,
        "captured-selection".into(),
        "2 playlists".into(),
        "".into(),
    );
    render(&view);
    key(&view, slint::platform::Key::Return);
    view.invoke_submit();
    assert_eq!(submits.get(), 1);
    let serial = view.get_serial();
    key(&view, slint::platform::Key::Escape);
    assert!(!view.get_shown());
    assert!(view.get_opener_focused());
    view.invoke_outcome(serial, true, "".into());
    assert!(!view.get_shown());
}

#[test]
fn reduced_motion_mid_open_settles_and_invalidated_validation_cannot_submit() {
    let time = platform();
    let view = dialog();
    view.set_motion_allowed(true);
    view.invoke_open(
        PlaylistDialogKind::Rename,
        "id".into(),
        "Existing name".into(),
        "".into(),
    );
    render(&view);
    time.set(Duration::from_millis(60));
    render(&view);
    assert!(view.get_progress() > 0. && view.get_progress() < 1.);
    view.set_motion_allowed(false);
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    time.set(Duration::from_millis(61));
    render(&view);
    assert!(!view.window().has_active_animations());
    view.set_motion_allowed(true);
    time.set(Duration::from_millis(62));
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    assert!(!view.window().has_active_animations());
    view.set_validated("different draft".into());
    assert!(!view.get_can_submit());
    view.invoke_submit();
    assert!(!view.get_pending());
    view.invoke_dismiss();
    view.invoke_open(
        PlaylistDialogKind::Rename,
        "".into(),
        "Missing ID".into(),
        "".into(),
    );
    assert!(!view.get_shown());
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "".into(),
    );
    assert!(!view.get_shown());
}

fn pointer_phase(view: &impl ComponentHandle, x: f32, y: f32, pressed: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    if pressed {
        view.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    }
    view.window().dispatch_event(if pressed {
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
fn regression_recycled_overview_gestures_cancel_identity_or_revision_changes() {
    platform();
    let view = OverviewHarness::new().unwrap();
    let model = Rc::new(VecModel::from(vec![PlaylistRow {
                count: "".into(),
        token: "old".into(),
        name: "Same name".into(),
        checked: false,
        ready: true,
    }]));
    view.set_rows(model.clone().into());
    show(&view, 780, 700);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    view.on_row_action(move |_, id, _| seen.borrow_mut().push(("action", id.to_string())));
    let seen = events.clone();
    view.on_opened(move |id, _| seen.borrow_mut().push(("open", id.to_string())));
    let seen = events.clone();
    view.on_checked(move |id, _, _| seen.borrow_mut().push(("check", id.to_string())));
    for (change_id, change_revision) in [(true, false), (true, true), (false, true)] {
        for (x, kind) in [(38., "check"), (100., "open"), (660., "action")] {
            slint::Model::set_row_data(
                model.as_ref(),
                0,
                PlaylistRow {
                count: "".into(),
                    token: "old".into(),
                    name: "Same name".into(),
                    checked: false,
                    ready: true,
                },
            );
            view.set_revision("catalog-before".into());
            render(&view);
            click(&view, x, 94.);
            assert_eq!(
                &*events.borrow(),
                &[(kind, "old".into())],
                "stable control {kind}"
            );
            events.borrow_mut().clear();
            pointer_phase(&view, x, 94., true);
            let id = if change_id { "replacement" } else { "old" };
            slint::Model::set_row_data(
                model.as_ref(),
                0,
                PlaylistRow {
                count: "".into(),
                    token: id.into(),
                    name: "Same name".into(),
                    checked: false,
                    ready: true,
                },
            );
            if change_revision {
                view.set_revision("catalog-after".into());
            }
            render(&view);
            pointer_phase(&view, x, 94., false);
            render(&view);
            assert!(
                events.borrow().is_empty(),
                "{kind} release must cancel id={change_id}/revision={change_revision}"
            );
            click(&view, x, 94.);
            assert_eq!(
                &*events.borrow(),
                &[(kind, id.into())],
                "fresh gesture accepts current {kind}"
            );
            events.borrow_mut().clear();
        }
    }
    let seen = events.clone();
    view.on_bulk_action(move |_, capture, _| seen.borrow_mut().push(("bulk", capture.to_string())));
    let y = 8. + view.get_footer_y() + view.get_footer_height() / 2.;
    let x = 8. + view.get_footer_actions_x() + 2.5 * view.get_footer_action_unit() + 8.;
    pointer_phase(&view, x, y, true);
    view.set_selection("new-selection".into());
    render(&view);
    pointer_phase(&view, x, y, false);
    assert!(events.borrow().is_empty());
    click(&view, x, y);
    assert_eq!(&*events.borrow(), &[("bulk", "new-selection".into())]);
}

#[test]
fn regression_destination_gesture_cannot_append_to_recycled_target_or_new_opening() {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    platform();
    let view = dialog();
    let destination_name = "First destination";
    let point = || {
        let mut pending = vec![ItemRc::new_root(
            WindowInner::from_pub(view.window()).component(),
        )];
        while let Some(item) = pending.pop() {
            if item.is_visible()
                && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()
                    == Some(destination_name)
            {
                let geometry = item.geometry();
                let origin = item.map_to_window(geometry.origin);
                return (origin.x + geometry.size.width / 2., origin.y + geometry.size.height / 2.);
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                pending.push(item);
            }
        }
        panic!("visible destination button missing");
    };
    let model = Rc::new(VecModel::from(
        (0..3)
            .map(|i| PlaylistRow {
                count: "".into(),
                token: format!("old-{i}").into(),
                name: if i == 0 { destination_name.into() } else { format!("Destination {i}").into() },
                checked: false,
                ready: true,
            })
            .collect::<Vec<_>>(),
    ));
    view.set_destinations(model.clone().into());
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    view.on_submitted(move |a, _, id, _, revision, source| {
        seen.borrow_mut()
            .push((a, id.to_string(), revision.to_string(), source.to_string()))
    });
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "frozen-source".into(),
    );
    render(&view);
    let (x, y) = point();
    click(&view, x, y);
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(events.borrow()[0].1, "old-0");
    view.invoke_outcome(view.get_serial(), false, "Rejected".into());
    view.invoke_dismiss();
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "frozen-source".into(),
    );
    render(&view);
    events.borrow_mut().clear();
    let (x, y) = point();
    pointer_phase(&view, x, y, true);
    slint::Model::set_row_data(
        model.as_ref(),
        0,
        PlaylistRow {
            count: "".into(),
            token: "replacement".into(),
            name: destination_name.into(),
            checked: false,
            ready: true,
        },
    );
    render(&view);
    pointer_phase(&view, x, y, false);
    render(&view);
    assert!(events.borrow().is_empty());
    let (x, y) = point();
    click(&view, x, y);
    assert_eq!(events.borrow().len(), 1);
    assert_eq!(events.borrow()[0].1, "replacement");
    assert_eq!(events.borrow()[0].3, "frozen-source");
    view.invoke_outcome(view.get_serial(), true, "".into());
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "frozen-source".into(),
    );
    render(&view);
    events.borrow_mut().clear();
    let (x, y) = point();
    pointer_phase(&view, x, y, true);
    view.invoke_dismiss();
    view.invoke_open(
        PlaylistDialogKind::Destination,
        "".into(),
        "".into(),
        "frozen-source".into(),
    );
    render(&view);
    pointer_phase(&view, x, y, false);
    assert!(events.borrow().is_empty());
}

#[test]
fn regression_pending_delete_traps_both_tab_directions_and_retains_owner() {
    platform();
    let view = dialog();
    let submitted = Rc::new(Cell::new(0));
    let seen = submitted.clone();
    view.on_submitted(move |_, _, _, _, _, _| seen.set(seen.get() + 1));
    view.invoke_open(
        PlaylistDialogKind::Delete,
        "capture".into(),
        "Review".into(),
        "retained-owner".into(),
    );
    render(&view);
    assert!(view.get_cancel_focused());
    key(&view, slint::platform::Key::Tab);
    render(&view);
    key(&view, slint::platform::Key::Return);
    render(&view);
    assert!(view.get_pending());
    assert_eq!(submitted.get(), 1);
    assert!(view.get_cancel_focused());
    let serial = view.get_serial();
    for _ in 0..4 {
        shift_tab(&view);
        render(&view);
        assert!(view.get_cancel_focused());
        assert!(!view.get_opener_focused());
        key(&view, slint::platform::Key::Tab);
        render(&view);
        assert!(view.get_cancel_focused());
        assert!(!view.get_opener_focused());
        assert!(view.get_shown() && view.get_pending());
        assert_eq!(view.get_serial(), serial);
        assert_eq!(submitted.get(), 1);
    }
    key(&view, slint::platform::Key::Escape);
    render(&view);
    assert!(!view.get_shown());
    assert!(view.get_opener_focused());
    view.invoke_outcome(serial, true, "".into());
    assert_eq!(submitted.get(), 1);
}


// GPL-3.0-only. Actual isolated lyric panel, synthetic data, fake monotonic owner.
use kouphonic::lyrics::model::ResidentRows;
use kouphonic::{
    lyrics::{parser::parse, presentation::*, state::*},
    lyrics_contract::*,
    query::TrackId,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
slint::slint! {
    import { LyricsPanel, LyricPanelLine, LyricPanelRow } from "../../src/lyrics_panel.slint";
    export component GeometryReference inherits Window {
        width:400px;height:1000px;default-font-family:"Segoe UI";
        in-out property <string> text;
        in-out property <float> font:12;
        in-out property <int> weight:400;
        in-out property <float> wrap-width:200;
        out property <float> height-required:max(28px,metric.preferred-height+12px)/1px;
        metric:=Text {visible:false;width:root.wrap-width*1px;text:root.text;font-size:root.font*1px;font-weight:root.weight;wrap:word-wrap;}
    }
    export component LineHarness inherits Window {
        preferred-width:480px;preferred-height:150px;default-font-family:"Segoe UI";
        min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <bool> active-line;
        in-out property <bool> synced:true;
        in-out property <bool> enabled:true;
        in-out property <bool> motion:true;
        in-out property <int> speed;
        in-out property <string> token:"cue-a";
        in-out property <string> lyric:"Generated lyric 世界";
        in-out property <float> current:29;
        in-out property <float> other:20;
        out property <float> size:line.displayed-size/1px;
        out property <float> lyric-opacity:line.displayed-opacity;
        out property <float> measured:line.measured-height/1px;
        out property <float> reference:max(28px,reference.preferred-height+12px)/1px;
        reference:=Text {visible:false;width:max(1px,parent.width - 24px);text:root.lyric;font-size:root.other*1px;font-weight:400;wrap:word-wrap;}
        callback activated(string);callback wheel(float);
        public function focus-row(){line.focus-row();}
        public function ax(){line.accessible-action-default();}
        line:=LyricPanelLine {
            width:parent.width;height:120px;row-data:{index:0,text:root.lyric,token:root.token,top:0,height:120,active:root.active-line,seekable:root.synced};
            synchronized:root.synced;current-size:root.current*1px;other-size:root.other*1px;
            enabled:root.enabled;motion-allowed:root.motion;motion-speed:root.speed;
            activated(token)=>{root.activated(token);}manual-scroll(delta)=>{root.wheel(delta);}
        }
    }
    export component PanelHarness inherits Window {
        preferred-width:500px;preferred-height:400px;default-font-family:"Segoe UI";
        min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <[LyricPanelRow]> rows;
        in-out property <string> layout-token;
        in-out property <string> message;
        in-out property <bool> synced:true;
        in-out property <bool> qualified;
        in-out property <bool> motion:true;
        in-out property <float> current:29;
        in-out property <float> other:20;
        in-out property <float> scroll;
        in-out property <float> content;
        in-out property <int> total;
        in-out property <length> lyric-layout-width:root.width;
        in-out property <length> lyric-layout-height:root.height;
        out property <int> count:panel.live-row-count;
        out property <float> displayed-scroll:panel.displayed-scroll;
        out property <float> viewport:panel.viewport-height/1px;
        out property <float> viewport-width:panel.viewport-width/1px;
        callback activated(string);callback wheel(float);callback position(float);
        callback measured(string,int,float);callback geometry(float,float);callback focus-line(int);
        public function focus-panel(){panel.focus-panel();}
        panel:=LyricsPanel {
            width:parent.width;height:parent.height;rows:root.rows;layout-token:root.layout-token;
            layout-width:root.lyric-layout-width;layout-height:root.lyric-layout-height;
            message:root.message;synchronized:root.synced;qualified:root.qualified;
            scroll-y:root.scroll;content-height:root.content;total-rows:root.total;motion-allowed:root.motion;
            current-size:root.current*1px;other-size:root.other*1px;
            activated(token)=>{root.activated(token);}manual-scroll(delta)=>{root.wheel(delta);}manual-position(value)=>{root.position(value);}
            measured(token,index,height)=>{root.measured(token,index,height);}geometry-changed(w,h)=>{root.geometry(w,h);}
            focus-line(index)=>{root.focus-line(index);}
        }
    }
}
mod original_geometry {
    slint::slint! {
        import { LyricPanelLine } from "support/ui_continuity_lyrics_before.slint";
        export component OriginalLineHarness inherits Window {
            width:220px;height:400px;default-font-family:"Segoe UI";
            in-out property <string> text;
            out property <float> measured:line.measured-height/1px;
            line:=LyricPanelLine {width:parent.width;height:parent.height;current-size:64px;other-size:12px;motion-allowed:false;row-data:{text:root.text,active:false};}
        }
    }
}

#[test]
fn continuity_inactive_metric_matches_its_actual_font_and_original_reserves_current_size() {
    platform();
    let text = "Generated wrapped lyric 世界 with several words and a second sentence.";
    let view = LineHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(220, 400));
    view.set_current(64.0);
    view.set_other(12.0);
    view.set_motion(false);
    view.set_lyric(text.into());
    view.show().unwrap();
    render(&view);
    let original = original_geometry::OriginalLineHarness::new().unwrap();
    original
        .window()
        .set_size(slint::PhysicalSize::new(220, 400));
    original.set_text(text.into());
    original.show().unwrap();
    render(&original);
    assert!((view.get_measured() - view.get_reference()).abs() < 0.1);
    let inactive = view.get_measured();
    view.set_current(32.0);
    render(&view);
    assert_eq!(
        view.get_measured(),
        inactive,
        "Current size must not enlarge inactive rows"
    );
    assert!(
        original.get_measured() > view.get_reference() + 100.0,
        "preserved original must expose the oversized inactive metric"
    );
    eprintln!(
        "CONTINUITY_INACTIVE original={} actual={} independent_reference={}",
        original.get_measured(),
        view.get_measured(),
        view.get_reference()
    );
}

#[test]
fn continuity_probe_commits_font_and_wrap_height_together_and_rejects_stale_samples() {
    use std::io::Write;
    let time = platform();
    let view = PanelHarness::new().unwrap();
    view.set_current(64.0);
    view.set_other(12.0);
    view.window().set_size(slint::PhysicalSize::new(330, 400));
    let reference = GeometryReference::new().unwrap();
    reference
        .window()
        .set_size(slint::PhysicalSize::new(400, 1000));
    reference.show().unwrap();
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    let text = (0..100)
        .map(|i| {
            format!(
                "[{:02}:{:02}]Wrapped lyric {i} 世界 with words and a boundary",
                i / 60,
                i % 60
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    p.publish_document(identity(1), Arc::new(parse(&text).unwrap()), false);
    p.set_actionable(true);
    p.admit_transport(transport(1), Mode::Running);
    p.set_preferences(
        Preferences {
            current_size: 64.0,
            other_size: 12.0,
            ..Preferences::default()
        },
        0,
    );
    p.resize(316.0, 336.0, 0);
    p.observe_clock(clock(transport(1), 20000));
    let rows = ResidentRows::default();
    view.set_rows(rows.model());
    let reports = Rc::new(RefCell::new(Vec::<(String, usize, f64)>::new()));
    let out = reports.clone();
    view.on_measured(move |key, index, height| {
        out.borrow_mut()
            .push((key.to_string(), index as usize, height as f64));
    });
    let manual = Rc::new(Cell::new(0));
    let out = manual.clone();
    view.on_position(move |_| out.set(out.get() + 1));
    view.show().unwrap();
    let mut accepted = 0;
    let mut samples = 0;
    let mut max_anchor_error = 0.0f64;
    let mut max_manual_error = 0.0f64;
    let mut stale = None;
    let mut sizes = Vec::new();
    let mut wrapped = false;
    let mut trace=std::env::var_os("KOUPHONIC_WIDGET_TRACE_ROOT").map(|path| {
        let path=std::path::PathBuf::from(path);
        assert!(path.is_absolute() && path.starts_with(std::env::current_dir().unwrap().join("dev/artifacts")));
        let mut file=std::io::BufWriter::new(std::fs::File::create_new(path.join("geometry.csv")).unwrap());
        writeln!(file,"frame,time_ms,row,active,paint_font,weight,wrap_width,allocated_height,reference_height,top,scroll,probe_font,geometry_key").unwrap();file
    });
    for frame in 0..120u64 {
        let now = frame * 16;
        time.set(Duration::from_millis(now));
        if frame == 20 {
            p.observe_clock(clock(transport(1), 21000));
        }
        if frame == 24 {
            p.observe_clock(clock(transport(1), 22000));
        }
        if frame == 45 {
            p.manual_by(100.0, now);
        }
        if frame == 50 {
            p.observe_clock(clock(transport(1), 23000));
        }
        if frame == 55 {
            p.resize(276.0, 336.0, now);
            view.window().set_size(slint::PhysicalSize::new(290, 400));
        }
        if frame == 70 {
            p.observe_clock(clock(transport(1), 24000));
        }
        let before = p.project(now);
        apply(&view, &rows, &before);
        render(&view);
        assert!(
            (view.get_viewport_width() - (if frame < 55 { 316.0 } else { 276.0 })).abs() < 0.1,
            "fixture viewport must match the owner geometry: {}",
            view.get_viewport_width()
        );
        let batch = std::mem::take(&mut *reports.borrow_mut());
        if frame == 0 {
            stale = batch.first().cloned();
        }
        if frame == 25 {
            let (key, index, height) = stale.as_ref().unwrap();
            assert!(!p.measure(key, *index, *height + 100.0, now));
        }
        let anchor = before
            .rows
            .iter()
            .find(|r| {
                r.active
                    && r.paint_ready
                    && r.y + r.height >= before.scroll_y
                    && r.y <= before.scroll_y + 336.0
            })
            .map(|r| (r.index, r.y + r.height / 2.0 - before.scroll_y));
        let manual_anchor = before
            .rows
            .iter()
            .find(|r| r.paint_ready && r.y + r.height > before.scroll_y)
            .map(|r| (r.index, r.y - before.scroll_y));
        accepted += p.measure_batch(&batch, now);
        let after = p.project(now);
        apply(&view, &rows, &after);
        render(&view);
        if frame < 45 && before.scroll_y > 1.0 && after.scroll_y > 1.0 {
            if let Some((index, y)) = anchor {
                if let Some(row) = after.rows.iter().find(|r| r.index == index) {
                    max_anchor_error =
                        max_anchor_error.max((row.y + row.height / 2.0 - after.scroll_y - y).abs());
                }
            }
        }
        if frame >= 45 && before.scroll_y > 1.0 && after.scroll_y > 1.0 {
            if let Some((index, y)) = manual_anchor {
                if let Some(row) = after.rows.iter().find(|r| r.index == index) {
                    max_manual_error = max_manual_error.max((row.y - after.scroll_y - y).abs());
                }
            }
        }
        for pair in after.rows.windows(2) {
            assert!(pair[0].y + pair[0].height <= pair[1].y + 0.001);
        }
        for row in &after.rows {
            if !row.paint_ready {
                continue;
            }
            reference.set_text(row.text.clone().into());
            reference.set_font(row.paint_size as f32);
            reference.set_weight(row.paint_weight);
            reference.set_wrap_width(row.paint_width as f32);
            let required = f64::from(reference.get_height_required());
            if let Some(file) = &mut trace {
                writeln!(
                    file,
                    "{frame},{now},{},{},{},{},{},{},{required},{},{},{},{}",
                    row.index,
                    row.active,
                    row.paint_size,
                    row.paint_weight,
                    row.paint_width,
                    row.height,
                    row.y,
                    after.scroll_y,
                    row.probe_size,
                    row.geometry_key
                )
                .unwrap();
            }
            assert!(
                required <= row.height + 0.1,
                "frame {frame} row {} painted size {} needs {required} but allocated {}",
                row.index,
                row.paint_size,
                row.height
            );
            assert!(
                (required - row.height).abs() < 0.51,
                "geometry must use actual committed metric"
            );
            if row.paint_size > 12.01 && row.paint_size < 63.99 {
                samples += 1;
            }
            if row.active {
                sizes.push(row.paint_size);
                if required > row.paint_size * 2.0 + 12.0 {
                    wrapped = true;
                }
            }
        }
        assert!(after.rows.len() <= MAX_WINDOW_ROWS);
    }
    assert!(
        accepted > 100 && samples > 10 && wrapped,
        "probe must exercise intermediate wrapped growth and shrink"
    );
    assert!(
        max_anchor_error < 0.01,
        "same-frame geometry correction moved active center {max_anchor_error}px"
    );
    assert!(
        max_manual_error < 0.01,
        "same-frame geometry correction moved manual anchor {max_manual_error}px"
    );
    assert_eq!(
        manual.get(),
        0,
        "owner geometry must not become manual scrolling"
    );
    let end = p.project(7000);
    apply(&view, &rows, &end);
    time.set(Duration::from_millis(7000));
    render(&view);
    let batch = std::mem::take(&mut *reports.borrow_mut());
    p.measure_batch(&batch, 7000);
    let end = p.project(8000);
    apply(&view, &rows, &end);
    time.set(Duration::from_millis(8000));
    render(&view);
    let batch = std::mem::take(&mut *reports.borrow_mut());
    p.measure_batch(&batch, 8000);
    let settled = p.project(9000);
    assert!(p.next_wake_ms(9000).is_none());
    for row in settled.rows.iter().filter(|r| r.paint_ready && !r.active) {
        assert!((row.paint_size - 12.0).abs() < 0.01);
    }
    let held = settled.rows[0].geometry_key.clone();
    let index = settled.rows[0].index;
    p.set_visible(false, 9000);
    assert!(!p.measure(&held, index, 100.0, 9000));
    assert!(p.next_wake_ms(9000).is_none());
    eprintln!(
        "CONTINUITY_GEOMETRY accepted={accepted} intermediate_samples={samples} max_same_frame_anchor_error={max_anchor_error} max_manual_error={max_manual_error} active_size_samples={}",
        sizes.len()
    );
}

#[test]
fn continuity_geometry_keys_reject_old_sample_width_role_and_document_without_retiring_seek_tokens()
{
    let mut p = presenter(40);
    p.resize(300.0, 336.0, 0);
    p.observe_clock(clock(transport(1), 10000));
    let first = p.project(0);
    let row = first.rows.iter().find(|r| r.active).unwrap();
    let token = row.token.clone();
    let index = row.index;
    assert!(p.measure(&row.geometry_key, index, 80.0, 0));
    assert!(p.activate(&token).is_some());
    p.observe_clock(clock(transport(1), 11000));
    let role = p.project(100);
    assert!(!p.measure(&row.geometry_key, index, 80.0, 100));
    let outgoing = role.rows.iter().find(|r| r.index == index).unwrap();
    let sample = p.project(116);
    let fresh = sample.rows.iter().find(|r| r.index == index).unwrap();
    assert_ne!(fresh.geometry_key, outgoing.geometry_key);
    assert!(!p.measure(&outgoing.geometry_key, index, 90.0, 116));
    assert!(!p.measure(&fresh.geometry_key, index + 1, 90.0, 116));
    assert!(
        p.activate(&token).is_some(),
        "geometry changes must not mint or retire seek authority"
    );
    p.resize(280.0, 336.0, 116);
    p.project(116);
    assert!(!p.measure(&fresh.geometry_key, index, 90.0, 116));
    p.begin_document(identity(2));
    assert!(!p.measure(&fresh.geometry_key, index, 90.0, 116));
    assert!(p.activate(&token).is_none());
}
fn identity(n: u64) -> DocumentIdentity {
    DocumentIdentity {
        track: TrackId::new(7).unwrap(),
        source_session: 10,
        incarnation: n,
    }
}
fn transport(n: u64) -> Transport {
    Transport {
        document: identity(1),
        generation: n,
        output_epoch: 20 + n,
        request_id: 40 + n,
    }
}
fn clock(t: Transport, ms: u64) -> Clock {
    Clock {
        transport: t,
        source_sample_rate: 1000,
        played_position_frames: ms,
        clock_available: true,
    }
}
fn text(rows: usize) -> String {
    (0..rows)
        .map(|i| format!("[{:02}:{:02}]Generated 世界 line {i}\n", i / 60, i % 60))
        .collect()
}
fn presenter(rows: usize) -> Presenter {
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    assert!(p.publish_document(identity(1), Arc::new(parse(&text(rows)).unwrap()), false));
    p.set_actionable(true);
    p.admit_transport(transport(1), Mode::Running);
    p.resize(480.0, 200.0, 0);
    p
}
#[test]
fn presentation_stale_gestures_completions_and_layout_reports_are_rejected() {
    let mut p = presenter(30);
    let initial = p.project(0);
    let old = initial
        .rows
        .iter()
        .find(|r| r.seekable)
        .unwrap()
        .token
        .clone();
    assert!(p.activate(&old).is_some());
    p.admit_transport(transport(2), Mode::Paused(AckKind::Pause));
    assert!(p.activate(&old).is_none());
    let fresh = p.project(0);
    assert!(p.activate(&fresh.rows[0].token).is_some());
    p.begin_document(identity(2));
    assert!(!p.publish_document(identity(1), Arc::new(parse("[00:01]stale").unwrap()), false));
    assert!(p.activate(&old).is_none());
    assert!(p.publish_document(
        identity(2),
        Arc::new(parse("plain Unicode 世界").unwrap()),
        true
    ));
    let plain = p.project(0);
    assert!(!plain.synchronized);
    assert!(plain.rows.iter().all(|r| !r.seekable && r.token.is_empty()));
    assert!(plain.qualified);
    assert!(!p.measure(&initial.layout_token, 0, 70.0, 0));
    p.clear(Status::Unavailable);
    assert_eq!(p.project(0).message, "Lyrics could not be read.");
    assert!(p.project(0).rows.is_empty());
}
#[test]
fn presentation_window_coverage_jumps_long_text_and_geometry_limit_are_bounded() {
    let mut p = presenter(2000);
    p.resize(200.0, MAX_VIEWPORT_HEIGHT * 2.0, 0);
    for position in [0.0, 20000.0, 80000.0, 2000.0, 0.0] {
        p.manual_to(position, 100);
        let view = p.project(100);
        assert!(view.rows.len() <= MAX_WINDOW_ROWS);
        assert!(view.viewport_height <= MAX_VIEWPORT_HEIGHT);
        assert!(
            view.rows
                .windows(2)
                .all(|rows| rows[1].index == rows[0].index + 1)
        );
        assert!(view.rows.first().unwrap().y <= view.scroll_y);
        let last = view.rows.last().unwrap();
        assert!(
            last.y + last.height >= view.scroll_y + view.viewport_height
                || last.index + 1 == view.total_rows
        );
        assert!(view.retained_capacity_bytes() < 2 * 1024 * 1024);
    }
    let old = p.project(100).layout_token;
    p.resize(500.0, 200.0, 100);
    assert!(!p.measure(&old, 0, 300.0, 100));
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    p.publish_document(
        identity(1),
        Arc::new(parse(&("界".repeat(2700) + "\n").repeat(15)).unwrap()),
        false,
    );
    p.resize(1.0, 200.0, 0);
    assert_eq!(p.project(0).status, Status::GeometryLimit);
    assert!(p.project(0).rows.is_empty());
    assert!(p.next_wake_ms(0).is_none());
}
#[test]
fn presentation_scroll_retargets_from_displayed_position_and_has_no_idle_wake() {
    let mut p = presenter(100);
    p.observe_clock(clock(transport(1), 20000));
    let start = p.project(0).scroll_y;
    let midway = p.project(210).scroll_y;
    assert!(midway > start);
    p.observe_clock(clock(transport(1), 30000));
    let retarget = p.project(210).scroll_y;
    assert!((retarget - midway).abs() < 0.01);
    assert!(p.project(420).scroll_y > retarget);
    p.project(630);
    assert!(p.next_wake_ms(630).is_none());
    let mut prefs = Preferences::default();
    prefs.motion_allowed = false;
    p.set_preferences(prefs, 700);
    p.observe_clock(clock(transport(1), 40000));
    let immediate = p.project(700);
    assert!(immediate.scroll_y > retarget);
    assert!(p.next_wake_ms(700).is_none());
    p.set_visible(false, 800);
    assert!(p.project(800).rows.is_empty());
    assert!(p.next_wake_ms(800).is_none());
}

#[test]
fn presentation_offscreen_cue_style_keeps_manual_browse_anchor() {
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    let lyrics = format!("[00:00]{}\n{}", "wrapped words ".repeat(55), text(300));
    assert!(p.publish_document(identity(1), Arc::new(parse(&lyrics).unwrap()), false));
    p.admit_transport(transport(1), Mode::Running);
    p.resize(320.0, 360.0, 0);
    assert!(p.manual_to(4500.0, 0));
    let before = p.project(0);
    let anchor = before
        .rows
        .iter()
        .find(|row| row.y + row.height > before.scroll_y)
        .unwrap();
    assert!(before.rows[0].index > 1);

    assert!(p.observe_clock(clock(transport(1), 0)));
    let after = p.project(100);
    let row = after
        .rows
        .iter()
        .find(|row| row.y + row.height > after.scroll_y)
        .unwrap();
    assert!(after.scroll_y > before.scroll_y + 100.0);
    assert_eq!(row.index, anchor.index);
    assert!(((row.y - after.scroll_y) - (anchor.y - before.scroll_y)).abs() < 0.01);
}

#[test]
fn presentation_applies_font_preferences_set_while_lyrics_load() {
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    let prefs = Preferences {
        current_size: 36.0,
        other_size: 26.0,
        ..Preferences::default()
    };
    assert!(p.set_preferences(prefs, 0));
    assert_eq!(p.project(0).status, Status::Loading);
    assert!(p.publish_document(
        identity(1),
        Arc::new(parse("First\nSecond").unwrap()),
        false
    ));
    let row = p.project(1).rows.remove(0);
    assert_eq!(row.probe_size, 26.0);
    assert!(p.measure(&row.geometry_key, row.index, 48.0, 2));
    assert_eq!(p.project(2).rows[0].paint_size, 26.0);
}
#[test]
fn presentation_deadline_latest_manual_input_and_active_click_preserve_suspension() {
    let mut p = presenter(100);
    let mut prefs = Preferences::default();
    prefs.motion_allowed = false;
    p.set_preferences(prefs, 0);
    p.observe_clock(clock(transport(1), 10000));
    p.project(0);
    p.manual_to(0.0, 1000);
    p.observe_clock(clock(transport(1), 20000));
    let browsing = p.project(2000);
    assert_eq!(browsing.scroll_y, 0.0);
    let token = browsing
        .rows
        .iter()
        .find(|r| r.seekable)
        .unwrap()
        .token
        .clone();
    assert!(p.activate(&token).is_some());
    assert_eq!(p.next_wake_ms(2000), Some(6000));
    p.manual_by(50.0, 5000);
    assert_eq!(p.next_wake_ms(5000), Some(10000));
    let before = p.project(6000).scroll_y;
    let expired = p.project(10000).scroll_y;
    assert!(expired > before);
    assert!(p.next_wake_ms(10000).is_none());
}
fn platform() -> Rc<Cell<Duration>> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Platform(time.clone()))).unwrap();
    time
}
fn render(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}

#[test]
fn animated_viewport_sizes_share_the_expanded_lyric_layout() {
    let _time = platform();
    let view = PanelHarness::new().unwrap();
    let geometry = Rc::new(RefCell::new(Vec::new()));
    let measurements = Rc::new(RefCell::new(Vec::new()));
    let reports = geometry.clone();
    view.on_geometry(move |width, height| reports.borrow_mut().push((width, height)));
    let reports = measurements.clone();
    view.on_measured(move |_, _, height| reports.borrow_mut().push(height));
    view.set_lyric_layout_width(480.0);
    view.set_lyric_layout_height(380.0);
    view.set_content(1000.0);
    let rows = ResidentRows::default();
    rows.update(vec![LyricPanelRow {
        text: "A wrapping lyric 世界 with several words to measure at its final width.".into(),
        height: 120.0,
        geometry_key: "first-sample".into(),
        probe_size: 20.0,
        probe_weight: 400,
        ..Default::default()
    }]);
    view.set_rows(rows.model());
    view.window().set_size(slint::PhysicalSize::new(320, 180));
    view.show().unwrap();
    render(&view);
    render(&view);
    assert_eq!(geometry.borrow().last(), Some(&(466.0, 340.0)));
    assert!(!measurements.borrow().is_empty());
    geometry.borrow_mut().clear();
    measurements.borrow_mut().clear();

    for (width, height) in [(360, 220), (400, 260), (440, 340), (480, 380)] {
        view.window().set_size(slint::PhysicalSize::new(width, height));
        render(&view);
        assert_eq!(view.get_viewport_width(), width as f32 - 14.0);
        assert_eq!(view.get_viewport(), height as f32 - 40.0);
    }
    assert!(geometry.borrow().is_empty());
    assert!(measurements.borrow().is_empty());

    view.set_lyric_layout_width(320.0);
    render(&view);
    assert_eq!(geometry.borrow().last(), Some(&(306.0, 340.0)));
    view.hide().unwrap();
}

#[test]
fn animation_keeps_the_scrollbar_end_at_the_presenter_offset() {
    use slint::platform::{PointerEventButton, WindowEvent};

    let _time = platform();
    let view = PanelHarness::new().unwrap();
    view.set_motion(false);
    view.set_lyric_layout_width(480.0);
    view.set_lyric_layout_height(380.0);
    view.set_content(1000.0);
    let bottom = 1000.0 - (380.0 - 40.0);
    view.set_scroll(bottom);
    let position = Rc::new(Cell::new(None));
    let received = position.clone();
    view.on_position(move |offset| received.set(Some(offset)));

    view.window().set_size(slint::PhysicalSize::new(320, 180));
    view.show().unwrap();
    render(&view);
    let down_arrow = slint::LogicalPosition::new(313.0, 12.0 + view.get_viewport() - 7.0);
    for event in [
        WindowEvent::PointerMoved {
            position: down_arrow,
        },
        WindowEvent::PointerPressed {
            position: down_arrow,
            button: PointerEventButton::Left,
        },
        WindowEvent::PointerReleased {
            position: down_arrow,
            button: PointerEventButton::Left,
        },
    ] {
        view.window().dispatch_event(event);
    }
    assert_eq!(position.get(), Some(bottom));

    view.set_scroll(340.0);
    let pointer = |y| slint::LogicalPosition::new(313.0, y);
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: pointer(75.0),
    });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: pointer(75.0),
        button: PointerEventButton::Left,
    });
    view.window().set_size(slint::PhysicalSize::new(320, 210));
    render(&view);
    position.set(None);
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: pointer(85.0),
    });
    assert_eq!(position.get(), Some(340.0));
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: pointer(100.0),
    });
    assert!(position.get().is_some_and(|offset| offset > 340.0 && offset < bottom));
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: pointer(100.0),
        button: PointerEventButton::Left,
    });
    view.hide().unwrap();
}
fn pointer(view: &impl ComponentHandle, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(100.0, 50.0);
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
    render(view);
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    render(view);
}
#[test]
fn component_active_inactive_keyboard_ax_and_held_pointer_actions_are_exact() {
    let _time = platform();
    let view = LineHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(480, 150));
    view.show().unwrap();
    render(&view);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let capture = calls.clone();
    view.on_activated(move |token| capture.borrow_mut().push(token.to_string()));
    pointer(&view, true);
    pointer(&view, false);
    assert_eq!(calls.borrow().as_slice(), ["cue-a"]);
    view.set_active_line(true);
    render(&view);
    pointer(&view, true);
    pointer(&view, false);
    assert_eq!(calls.borrow().len(), 2);
    view.invoke_focus_row();
    key(&view, slint::platform::Key::Return);
    assert_eq!(calls.borrow().len(), 3);
    view.invoke_ax();
    assert_eq!(calls.borrow().len(), 4);
    pointer(&view, true);
    view.set_token("cue-b".into());
    render(&view);
    pointer(&view, false);
    assert_eq!(calls.borrow().len(), 4);
    pointer(&view, true);
    pointer(&view, false);
    assert_eq!(calls.borrow().last().unwrap(), "cue-b");
    view.invoke_focus_row();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
    view.set_token("cue-c".into());
    render(&view);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressRepeated {
            text: slint::platform::Key::Return.into(),
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
    render(&view);
    assert_eq!(calls.borrow().len(), 5); // Held auto-repeat must not acquire the new token.
    view.invoke_focus_row();
    key(&view, slint::platform::Key::Return);
    assert_eq!(calls.borrow().last().unwrap(), "cue-c");
    view.set_enabled(false);
    view.invoke_ax();
    assert_eq!(calls.borrow().len(), 6);
}
#[test]
fn component_finite_size_opacity_transition_retarget_and_reduced_motion_plain() {
    let time = platform();
    let view = LineHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(480, 150));
    view.show().unwrap();
    render(&view);
    time.set(Duration::from_millis(400));
    render(&view);
    assert!((view.get_size() - 20.0).abs() < 0.1);
    view.set_active_line(true);
    render(&view);
    time.set(Duration::from_millis(550));
    render(&view);
    let halfway = view.get_size();
    assert!(halfway > 20.0 && halfway < 29.0);
    assert!(view.get_lyric_opacity() > 0.70 && view.get_lyric_opacity() < 1.0);
    view.set_active_line(false);
    render(&view);
    assert!((view.get_size() - halfway).abs() < 0.1);
    time.set(Duration::from_millis(1000));
    render(&view);
    assert!((view.get_size() - 20.0).abs() < 0.1);
    view.set_motion(false);
    view.set_active_line(true);
    render(&view);
    assert!((view.get_size() - 29.0).abs() < 0.1);
    assert!((view.get_lyric_opacity() - 1.0).abs() < 0.01);
    view.set_synced(false);
    render(&view);
    assert!((view.get_lyric_opacity() - 0.84).abs() < 0.01);
    assert!((view.get_size() - 20.0).abs() < 0.1);
    view.set_current(64.0);
    view.set_other(63.0);
    render(&view);
    assert!(view.get_measured() >= 28.0);
}
fn apply(view: &PanelHarness, resident: &ResidentRows<LyricPanelRow>, p: &Projection) {
    assert!(
        resident.update(
            p.rows
                .iter()
                .map(|r| LyricPanelRow {
                    index: r.index as i32,
                    text: r.text.clone().into(),
                    token: r.token.clone().into(),
                    top: r.y as f32,
                    height: r.height as f32,
                    active: r.active,
                    seekable: r.seekable,
                    paint_size: r.paint_size as f32,
                    paint_weight: r.paint_weight,
                    paint_width: r.paint_width as f32,
                    paint_opacity: r.paint_opacity as f32,
                    paint_ready: r.paint_ready,
                    probe_size: r.probe_size as f32,
                    probe_weight: r.probe_weight,
                    geometry_key: r.geometry_key.clone().into()
                })
                .collect::<Vec<_>>()
        )
    );
    view.set_layout_token(p.layout_token.clone().into());
    view.set_message(p.message.into());
    view.set_synced(p.synchronized);
    view.set_scroll(p.scroll_y as f32);
    view.set_content(p.content_height as f32);
    view.set_total(p.total_rows as i32);
    view.set_qualified(p.qualified);
}

#[test]
fn pending_seek_preserves_lyrics_pixels_and_viewport() {
    let _time = platform();
    let view = PanelHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(500, 400));
    view.show().unwrap();
    let resident = ResidentRows::default();
    view.set_rows(resident.model());
    let mut p = presenter(8);
    p.resize(view.get_viewport_width().into(), view.get_viewport().into(), 0);
    assert!(p.observe_clock(clock(transport(1), 0)));
    let first = p.project(0);
    for row in first.rows {
        p.measure(&row.geometry_key, row.index, row.height, 0);
    }
    apply(&view, &resident, &p.project(0));
    render(&view);
    let before = view.window().take_snapshot().unwrap();
    let viewport = view.get_viewport();

    assert!(p.admit_transport(transport(2), Mode::PendingSeek));
    let pending = p.project(0);
    assert!(pending.seeking && pending.rows[0].active);
    assert!(pending.rows.iter().all(|row| !row.seekable));
    apply(&view, &resident, &pending);
    render(&view);
    assert_eq!(view.get_viewport(), viewport);
    let after = view.window().take_snapshot().unwrap();
    assert!(before.as_bytes() == after.as_bytes(), "seeking changed the Lyrics card");
}

#[test]
fn cue_opacity_advances_with_the_row_as_the_window_moves() {
    let mut p = presenter(80);
    assert!(p.manual_to(900.0, 0));
    let initial = p.project(0);
    let cue = initial.rows[3].index;
    let row = &initial.rows[3];
    assert!(p.measure(&row.geometry_key, cue, row.height, 0));
    assert!(p.observe_clock(clock(transport(1), cue as u64 * 1000)));
    let mut previous = 0.70;
    let mut first_index = None;
    let mut shifted = false;
    for (now, offset) in [(10, 900.0), (42, 950.0), (74, 850.0), (150, 1000.0), (310, 900.0)] {
        assert!(p.manual_to(offset, now));
        let projection = p.project(now);
        let start = projection.rows[0].index;
        shifted |= *first_index.get_or_insert(start) != start;
        let row = projection.rows.iter().find(|row| row.index == cue).unwrap();
        assert!(row.active);
        assert!(row.paint_opacity >= previous && row.paint_opacity <= 1.0);
        if now == 74 {
            assert!(row.paint_opacity > 0.70 && row.paint_opacity < 1.0);
        }
        previous = row.paint_opacity;
        p.measure(&row.geometry_key, cue, row.height, now);
    }
    assert!(shifted && previous == 1.0);
}

#[test]
fn interaction_motion_lyric_layout_feedback() {
    interaction_motion_probe(false);
}

#[test]
fn interaction_motion_lyric_height_retarget_and_no_manual_feedback() {
    interaction_motion_probe(true);
}

fn interaction_motion_probe(retarget: bool) {
    let time = platform();
    let view = PanelHarness::new().unwrap();
    let mut p = presenter(100);
    p.resize(486.0, 336.0, 0);
    assert!(p.observe_clock(clock(transport(1), 50000)));
    p.project(0);
    p.project(1000);
    let resident = ResidentRows::default();
    view.set_rows(resident.model());
    let measurements = Rc::new(RefCell::new(Vec::new()));
    let out = measurements.clone();
    view.on_measured(move |token, index, height| {
        out.borrow_mut()
            .push((token.to_string(), index as usize, height as f64));
    });
    let manual = Rc::new(Cell::new(0usize));
    let out = manual.clone();
    view.on_position(move |_| out.set(out.get() + 1));
    view.show().unwrap();
    let mut max_jump = 0.0f64;
    let mut max_visual_jump = 0.0f64;
    let mut max_frame_jump = 0.0f64;
    let mut previous_visual = None::<f64>;
    let mut accepted = 0;
    for frame in 0..if retarget { 72 } else { 36 } {
        let now = 1000 + frame * 16;
        time.set(Duration::from_millis(now));
        let step = if frame < 36 {
            frame as u32
        } else {
            71 - frame as u32
        };
        let width = 500 - step * 4;
        let height = if retarget { 400 - step * 2 } else { 400 };
        view.window()
            .set_size(slint::PhysicalSize::new(width, height));
        p.resize((width - 14) as f64, (height - 64) as f64, now);
        let estimated = p.project(now);
        let before = estimated.scroll_y;
        let before_visual = estimated
            .rows
            .iter()
            .find(|r| r.active)
            .map(|r| r.y + r.height / 2.0 - before);
        assert!(
            before_visual.is_some(),
            "active cue must be realized for the motion discriminator at frame {frame}, scroll={before}"
        );
        if let (Some(previous), Some(current)) = (previous_visual, before_visual) {
            max_frame_jump = max_frame_jump.max((current - previous).abs());
        }
        apply(&view, &resident, &estimated);
        render(&view);
        for _ in 0..4 {
            let reports = std::mem::take(&mut *measurements.borrow_mut());
            for (token, index, height) in reports {
                accepted += usize::from(p.measure(&token, index, height, now));
            }
            let measured = p.project(now);
            max_jump = max_jump.max((measured.scroll_y - before).abs());
            if let (Some(before), Some(row)) =
                (before_visual, measured.rows.iter().find(|r| r.active))
            {
                max_visual_jump = max_visual_jump
                    .max((row.y + row.height / 2.0 - measured.scroll_y - before).abs());
            }
            apply(&view, &resident, &measured);
            render(&view);
        }
        previous_visual = p
            .project(now)
            .rows
            .iter()
            .find(|r| r.active)
            .map(|r| r.y + r.height / 2.0 - p.project(now).scroll_y);
    }
    eprintln!(
        "LYRIC_MOTION accepted={accepted} max_same_frame_scroll_jump={max_jump} max_visual_jump={max_visual_jump} max_frame_jump={max_frame_jump}"
    );
    assert!(accepted > 0);
    assert_eq!(
        manual.get(),
        0,
        "programmatic motion must not become manual browsing"
    );
    assert!(
        max_visual_jump < 24.0,
        "measurement feedback moves active text {max_visual_jump}px during smooth 4px/frame resizing"
    );
    assert!(
        max_frame_jump < 24.0,
        "resize moves active text {max_frame_jump}px between 4px width steps"
    );
    p.project(4000);
    assert!(
        p.next_wake_ms(4000).is_none(),
        "motion and measurement must settle without an idle wake"
    );
}

#[test]
fn interaction_lyric_resize_preserves_manual_anchor_and_stale_reports() {
    let mut p = presenter(100);
    p.set_preferences(
        Preferences {
            motion_speed: 3,
            ..Preferences::default()
        },
        0,
    );
    assert!(p.manual_to(1800.0, 100));
    let before = p.project(100);
    let row = before
        .rows
        .iter()
        .find(|r| r.y + r.height > before.scroll_y)
        .unwrap();
    let (index, relative) = (row.index, row.y - before.scroll_y);
    p.resize(280.0, 180.0, 100);
    let after = p.project(100);
    let row = after.rows.iter().find(|r| r.index == index).unwrap();
    assert!((row.y - after.scroll_y - relative).abs() < 0.01);
    assert!(!p.measure(&before.layout_token, index, 100.0, 100));
    assert!(p.measure(&row.geometry_key, index, 100.0, 100));
    let measured = p.project(100);
    let row = measured.rows.iter().find(|r| r.index == index).unwrap();
    assert!((row.y - measured.scroll_y - relative).abs() < 0.01);
    assert_eq!(p.next_wake_ms(100), Some(5100));
}
#[test]
fn component_panel_wheel_keyboard_and_bounded_projection_are_live_intents() {
    use slint::platform::WindowEvent;
    let _time = platform();
    let view = PanelHarness::new().unwrap();
    let mut p = presenter(300);
    p.resize(492.0, 336.0, 0);
    let projected = p.project(0);
    let resident = ResidentRows::default();
    view.set_rows(resident.model());
    apply(&view, &resident, &projected);
    view.window().set_size(slint::PhysicalSize::new(500, 400));
    view.show().unwrap();
    render(&view);
    assert_eq!(view.get_count() as usize, projected.rows.len());
    assert!(view.get_count() as usize <= MAX_WINDOW_ROWS);
    let deltas = Rc::new(RefCell::new(Vec::new()));
    let capture = deltas.clone();
    view.on_wheel(move |delta| capture.borrow_mut().push(delta));
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(250.0, 200.0),
    });
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(250.0, 200.0),
        delta_x: 0.0,
        delta_y: -96.0,
    });
    render(&view);
    assert_eq!(deltas.borrow().as_slice(), [96.0]);
    view.invoke_focus_panel();
    key(&view, slint::platform::Key::PageDown);
    assert!(deltas.borrow().len() >= 2);
    assert!(p.manual_by(deltas.borrow()[0] as f64, 1000));
    // Manual wheel motion starts at the displayed offset and advances finitely.
    apply(&view, &resident, &p.project(1080));
    render(&view);
    assert!(view.get_displayed_scroll() > 0.0);
    p.clear(Status::Unavailable);
    apply(&view, &resident, &p.project(1000));
    render(&view);
    assert_eq!(view.get_count(), 0);
    assert_eq!(view.get_message(), "Lyrics could not be read.");
}

#[test]
fn component_panel_keeps_viewport_in_sync_after_lyric_row_focus() {
    use i_slint_core::{
        input::{BackendMouseEvent, TouchPhase},
        lengths::LogicalPoint,
    };
    use slint::platform::{InternalEvent, WindowEvent};
    let time = platform();
    let view = PanelHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(500, 400));
    let mut p = presenter(300);
    p.resize(486.0, 360.0, 0);
    let resident = ResidentRows::default();
    view.set_rows(resident.model());
    let pending = Rc::new(RefCell::new(Vec::new()));
    let capture = pending.clone();
    view.on_measured(move |token, index, height| {
        capture
            .borrow_mut()
            .push((token.to_string(), index as usize, height as f64));
    });
    let positions = Rc::new(Cell::new(0));
    let capture = positions.clone();
    view.on_position(move |_| capture.set(capture.get() + 1));
    let deltas = Rc::new(RefCell::new(Vec::new()));
    let capture = deltas.clone();
    view.on_wheel(move |delta| capture.borrow_mut().push(delta));
    let activations = Rc::new(Cell::new(0));
    let capture = activations.clone();
    view.on_activated(move |_| capture.set(capture.get() + 1));
    view.show().unwrap();

    let publish = |p: &mut Presenter, now| {
        time.set(Duration::from_millis(now));
        apply(&view, &resident, &p.project(now));
        render(&view);
        let measured = p.measure_batch(&mut pending.borrow_mut(), now);
        pending.borrow_mut().clear();
        if measured > 0 {
            apply(&view, &resident, &p.project(now));
            render(&view);
        }
        assert_eq!(view.get_displayed_scroll(), view.get_scroll());
    };
    let assert_text_visible = || {
        let image = view.window().take_snapshot().unwrap();
        let pixels = image.as_slice();
        assert!(
            pixels
                .chunks(image.width() as usize)
                .skip(20)
                .take(330)
                .any(|row| row[120..365].iter().any(|pixel| *pixel != row[20])),
            "the lyric viewport must still contain rendered text"
        );
    };
    p.observe_clock(clock(transport(1), 0));
    publish(&mut p, 0);
    pointer(&view, true);
    pointer(&view, false);
    assert_eq!(activations.get(), 1);
    key(&view, slint::platform::Key::PageDown);
    assert_eq!(deltas.borrow_mut().pop(), Some(view.get_viewport() * 0.85));

    p.observe_clock(clock(transport(1), 60_000));
    publish(&mut p, 16);
    publish(&mut p, 600);
    let followed = view.get_displayed_scroll();
    assert!(followed > 1_000.0);
    assert_text_visible();
    key(&view, slint::platform::Key::Return);
    assert_eq!(
        activations.get(),
        1,
        "focus on a recycled row must not seek"
    );
    key(&view, slint::platform::Key::PageDown);
    assert_eq!(deltas.borrow_mut().pop(), Some(view.get_viewport() * 0.85));

    for now in [700, 1000, 1300, 1600] {
        view.window()
            .dispatch_event(WindowEvent::internal(BackendMouseEvent::Wheel {
                position: LogicalPoint::new(250.0, 200.0),
                delta_x: 0.0,
                delta_y: -480.0,
                phase: TouchPhase::Moved,
            }));
        assert_eq!(deltas.borrow_mut().pop(), Some(480.0));
        assert!(p.manual_by(480.0, now));
        publish(&mut p, now);
        publish(&mut p, now + 200);
        assert_text_visible();
    }
    assert!(view.get_displayed_scroll() > followed + 1_000.0);
    assert_eq!(positions.get(), 0);
    publish(&mut p, 6600);
    publish(&mut p, 7200);
    assert!((view.get_displayed_scroll() - followed).abs() < 48.0);
    assert_text_visible();

    let dispatch_touch = |id, phase, y| {
        view.window()
            .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
                id,
                position: LogicalPoint::new(250.0, y),
                phase,
            }));
    };
    let touch = |phase, y| dispatch_touch(0, phase, y);
    touch(TouchPhase::Started, 200.0);
    touch(TouchPhase::Moved, 170.0);
    assert_eq!(deltas.borrow_mut().pop(), Some(30.0));
    assert!(p.manual_by(30.0, 7300));
    publish(&mut p, 7500);
    touch(TouchPhase::Moved, 140.0);
    assert_eq!(deltas.borrow_mut().pop(), Some(30.0));
    touch(TouchPhase::Ended, 140.0);
    assert_eq!(activations.get(), 1, "a touch drag must not seek");
    assert_text_visible();

    publish(&mut p, 7600);
    touch(TouchPhase::Started, 330.0);
    touch(TouchPhase::Moved, 40.0);
    assert_eq!(deltas.borrow_mut().pop(), Some(290.0));
    assert!(p.manual_by(290.0, 7600));
    publish(&mut p, 7800);
    touch(TouchPhase::Moved, 20.0);
    assert_eq!(deltas.borrow_mut().pop(), Some(20.0));
    touch(TouchPhase::Ended, 20.0);
    assert_eq!(
        activations.get(),
        1,
        "recycling rows during a drag must not seek"
    );

    touch(TouchPhase::Started, 200.0);
    touch(TouchPhase::Cancelled, 200.0);
    assert_eq!(activations.get(), 1, "a cancelled tap must not seek");
    touch(TouchPhase::Started, 200.0);
    dispatch_touch(1, TouchPhase::Started, 220.0);
    assert_eq!(activations.get(), 1, "a second finger must not seek");
    dispatch_touch(1, TouchPhase::Cancelled, 220.0);
    touch(TouchPhase::Cancelled, 200.0);
    touch(TouchPhase::Started, 200.0);
    touch(TouchPhase::Ended, 200.0);
    assert_eq!(activations.get(), 2, "a completed tap still seeks");

    touch(TouchPhase::Started, 200.0);
    assert!(p.manual_to(f64::from(followed) + 1500.0, 7900));
    publish(&mut p, 7900);
    touch(TouchPhase::Ended, 200.0);
    assert_eq!(
        activations.get(),
        2,
        "a held tap must not seek a replacement row"
    );
}

#[test]
fn component_tab_reveals_the_adjacent_clipped_lyric() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    let _time = platform();
    let view = PanelHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(500, 400));
    view.set_content(480.0);
    view.set_scroll(40.0);
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(
        (0..12)
            .map(|index| LyricPanelRow {
                index,
                text: format!("Lyric {index}").into(),
                token: index.to_string().into(),
                top: index as f32 * 40.0,
                height: 40.0,
                seekable: true,
                ..LyricPanelRow::default()
            })
            .collect::<Vec<_>>(),
    )));
    let focused = Rc::new(Cell::new(-1));
    let observed = focused.clone();
    let weak = view.as_weak();
    view.on_focus_line(move |index| {
        observed.set(index);
        let view = weak.unwrap();
        let top = index as f32 * 40.0;
        let scroll = view
            .get_scroll()
            .clamp(top + 40.0 - view.get_viewport(), top);
        view.set_scroll(scroll);
    });
    view.show().unwrap();
    render(&view);
    let click = |y| {
        let position = slint::LogicalPosition::new(200.0, y);
        for event in [
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            view.window().dispatch_event(event);
        }
        render(&view);
    };

    click(350.0);
    assert_eq!(focused.get(), 9);
    key(&view, Key::Tab);
    assert_eq!(focused.get(), 10);
    assert_eq!(view.get_displayed_scroll(), 80.0);

    click(30.0);
    assert_eq!(focused.get(), 2);
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&view, Key::Tab);
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    assert_eq!(focused.get(), 1);
    assert_eq!(view.get_displayed_scroll(), 40.0);

    view.set_lyric_layout_height(520.0);
    render(&view);
    click(350.0);
    assert_eq!(focused.get(), 9);
    key(&view, Key::Tab);
    assert_ne!(focused.get(), 10, "Tab must not request a row clipped by the animation");
    assert_eq!(view.get_displayed_scroll(), 40.0);
}

#[test]
fn component_resident_model_and_host_font_measurement_feedback_settle() {
    let time = platform();
    let view = PanelHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(500, 400));
    let mut p = presenter(80);
    p.resize(492.0, 336.0, 0);
    let resident = ResidentRows::default();
    view.set_rows(resident.model());
    let pending = Rc::new(RefCell::new(Vec::new()));
    let capture = pending.clone();
    view.on_measured(move |token, index, height| {
        capture
            .borrow_mut()
            .push((token.to_string(), index, height))
    });
    apply(&view, &resident, &p.project(0));
    view.show().unwrap();
    render(&view);
    let mut settled = false;
    let mut accepted = 0;
    for _ in 0..32 {
        let reports = std::mem::take(&mut *pending.borrow_mut());
        let mut changed = false;
        for (token, index, height) in reports {
            if index >= 0 && p.measure(&token, index as usize, height as f64, 0) {
                accepted += 1;
                changed = true;
            }
        }
        if !changed {
            settled = true;
            break;
        }
        apply(&view, &resident, &p.project(0));
        render(&view);
    }
    assert!(settled);
    assert!(accepted > 0);
    assert!(view.get_count() as usize <= MAX_WINDOW_ROWS);
    assert!(p.project(0).rows.iter().all(|r| r.height >= 28.0));
    assert!(!resident.update(vec![LyricPanelRow::default(); MAX_WINDOW_ROWS + 1]));
    assert!(view.get_count() > 0);
    p.observe_clock(clock(transport(1), 10000));
    apply(&view, &resident, &p.project(0));
    render(&view);
    assert!(p.next_wake_ms(0).is_some());
    p.project(500);
    apply(&view, &resident, &p.project(500));
    time.set(Duration::from_millis(500));
    render(&view);
    assert!(p.next_wake_ms(500).is_none());
    capture_frame(&view, "synced");
}

fn capture_frame(view: &impl ComponentHandle, name: &str) {
    if let Some(root) = std::env::var_os("KOUPHONIC_LYRICS_RENDER_ROOT") {
        use std::io::Write;
        let image = view.window().take_snapshot().unwrap();
        let root = std::path::PathBuf::from(root);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(format!("{name}.rgba")))
            .unwrap();
        file.write_all(image.as_bytes()).unwrap();
        std::fs::write(
            root.join(format!("{name}.size")),
            format!("{} {}", image.width(), image.height()),
        )
        .unwrap();
    }
}

#[test]
fn native_repair_rendered_lyrics_center_each_plain_active_and_wrapped_line() {
    let _time = platform();
    let view = LineHarness::new().unwrap();
    view.set_motion(false);
    view.show().unwrap();
    for (case, width, active, synced, text) in [
        ("short", 480, false, true, "Short"),
        ("active", 480, true, true, "A longer current lyric 世界"),
        ("plain", 320, false, false, "Plain lyrics 音楽"),
        (
            "wrapped",
            240,
            false,
            true,
            "A centered lyric with enough words to wrap",
        ),
        (
            "explicit-lines",
            480,
            false,
            false,
            "Short\nA much longer second line",
        ),
    ] {
        view.window().set_size(slint::PhysicalSize::new(width, 150));
        view.set_active_line(active);
        view.set_synced(synced);
        view.set_lyric(text.into());
        render(&view);
        capture_frame(&view, &format!("center-{case}"));
        let image = view.window().take_snapshot().unwrap();
        let background = image.as_slice()[0];
        assert_eq!(
            image.width(),
            width,
            "The resize fixture must use the requested physical viewport"
        );
        let mut lines: Vec<(u32, u32)> = Vec::new();
        let mut bounds: Option<(u32, u32)> = None;
        for row in image.as_slice().chunks(image.width() as usize).take(120) {
            let xs = row
                .iter()
                .enumerate()
                .filter(|(_, p)| **p != background)
                .map(|(x, _)| x as u32)
                .collect::<Vec<_>>();
            if let (Some(left), Some(right)) = (xs.first(), xs.last()) {
                bounds =
                    Some(bounds.map_or((*left, *right), |(a, b)| (a.min(*left), b.max(*right))));
            } else if let Some(line) = bounds.take() {
                lines.push(line);
            }
        }
        if let Some(line) = bounds {
            lines.push(line);
        }
        assert!(!lines.is_empty(), "No rendered text for {case}");
        if case == "wrapped" || case == "explicit-lines" {
            assert!(lines.len() >= 2, "Expected separate rendered lines: {case}");
        }
        for (left, right) in lines {
            let center = (left + right + 1) as f32 / 2.0;
            assert!(
                (center - width as f32 / 2.0).abs() <= 3.0,
                "{case}: rendered ink {left}..{right} centered at {center}, expected {}",
                width / 2
            );
        }
    }
}

#[test]
fn presentation_unchanged_snapshot_visibility_does_not_restart_animation() {
    let mut p = presenter(100);
    p.set_visible(true, 0);
    p.observe_clock(clock(transport(1), 20000));
    p.project(0);
    assert!(p.next_wake_ms(0).is_some());
    for now in [100, 200, 300, 400, 420] {
        // Same calls as the periodic root binding, in its publication order.
        p.set_visible(true, now);
        p.admit_transport(transport(1), Mode::Running);
        p.observe_clock(clock(transport(1), 20000));
        p.project(now);
    }
    let settled = p.project(420).scroll_y;
    assert!(settled > 0.0);
    assert_eq!(p.next_wake_ms(420), None);
    assert_eq!(p.project(1000).scroll_y, settled);
    p.observe_clock(clock(transport(1), 30000));
    p.project(1000);
    assert!(p.next_wake_ms(1000).is_some());
    p.resize(500.0, 300.0, 1100);
    p.project(1520);
    assert_eq!(p.next_wake_ms(1520), None);
    p.set_visible(false, 1520);
    assert_eq!(p.next_wake_ms(1520), None);
}

#[test]
fn improvement_focus_reveal_minimum_and_oversized_leading_edge() {
    for synchronized in [false, true] {
        let mut p = Presenter::default();
        p.begin_document(identity(1));
        let source = if synchronized {
            text(30)
        } else {
            "line\n".repeat(30)
        };
        p.publish_document(identity(1), Arc::new(parse(&source).unwrap()), false);
        p.admit_transport(transport(1), Mode::Running);
        p.set_actionable(true);
        p.set_preferences(
            Preferences {
                motion_allowed: false,
                ..Default::default()
            },
            0,
        );
        p.resize(480.0, 200.0, 0);
        let before = p.project(0);
        let row = before
            .rows
            .iter()
            .find(|r| r.y < 200.0 && r.y + r.height > 200.0)
            .unwrap();
        let expected = row.y + row.height - 200.0;
        let token = row.token.clone();
        assert!(p.reveal(row.index, 1));
        assert!((p.project(1).scroll_y - expected).abs() < 0.001);
        if synchronized {
            assert_eq!(p.next_wake_ms(1), Some(5001));
            assert!(p.activate(&token).is_some());
        }
        p.manual_to(70.0, 2);
        assert!(!p.reveal(2, 3));
        assert_eq!(p.project(3).scroll_y, 70.0);
    }
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    p.publish_document(
        identity(1),
        Arc::new(parse(&format!("first\n{}\nlast", "long ".repeat(200))).unwrap()),
        false,
    );
    p.resize(480.0, 200.0, 0);
    let view = p.project(0);
    assert!(view.rows[1].height > 200.0);
    let top = view.rows[1].y;
    assert!(p.reveal(1, 1));
    assert_eq!(p.project(1).scroll_y, top);
}

#[test]
fn improvement_projection_invalidates_geometry_authority_follow_style_and_document() {
    let mut p = presenter(80);
    let mut prefs = Preferences {
        motion_allowed: false,
        ..Default::default()
    };
    p.set_preferences(prefs, 0);
    p.observe_clock(clock(transport(1), 10000));
    let first = p.project_if_changed(0).unwrap();
    let held = first
        .rows
        .iter()
        .find(|r| r.seekable)
        .unwrap()
        .token
        .clone();
    for now in [100, 200, 300] {
        p.admit_transport(transport(1), Mode::Running);
        p.observe_clock(clock(transport(1), 10001));
        assert!(p.project_if_changed(now).is_none());
        assert!(p.activate(&held).is_some());
    }
    p.observe_clock(clock(transport(1), 11000));
    assert!(p.project_if_changed(400).is_some());
    p.admit_transport(transport(2), Mode::Paused(AckKind::Pause));
    let renewed = p.project_if_changed(500).unwrap();
    assert!(p.activate(&held).is_none());
    let current = renewed
        .rows
        .iter()
        .find(|r| r.seekable)
        .unwrap()
        .token
        .clone();
    assert!(p.activate(&current).is_some());
    p.admit_transport(transport(3), Mode::PendingSeek);
    assert!(p.project_if_changed(600).unwrap().seeking);
    assert!(p.activate(&current).is_none());
    p.admit_transport(transport(3), Mode::Paused(AckKind::PausedSeek));
    assert!(!p.project_if_changed(700).unwrap().seeking);
    p.set_actionable(false);
    p.set_actionable(true); // Net-equal state still retired the published tokens.
    assert!(p.project_if_changed(800).is_some());
    p.set_visible(false, 900);
    p.set_visible(true, 900);
    assert!(p.project_if_changed(900).is_some());
    p.manual_to(0.0, 1000);
    assert!(p.project_if_changed(1000).is_some());
    assert_eq!(p.next_wake_ms(1000), Some(6000));
    p.reveal(20, 1100);
    assert!(p.project_if_changed(1100).is_some());
    assert_eq!(p.next_wake_ms(1100), Some(6100));
    assert!(p.project_if_changed(6100).is_some());
    assert_eq!(p.next_wake_ms(6100), None);
    p.resize(500.0, 220.0, 6200);
    let geometry = p.project_if_changed(6200).unwrap();
    let row = &geometry.rows[0];
    assert!(p.measure(&row.geometry_key, row.index, row.height + 10.0, 6201));
    assert!(p.project_if_changed(6201).is_some());
    assert!(!p.measure("stale-layout", row.index, row.height + 20.0, 6202));
    assert!(p.project_if_changed(6202).is_none());
    prefs.inactive_opacity = 45;
    p.set_preferences(prefs, 6300);
    assert_eq!(
        p.project_if_changed(6300)
            .unwrap()
            .preferences
            .inactive_opacity,
        45
    );
    prefs.current_size = 35.0;
    p.set_preferences(prefs, 6400);
    assert_eq!(
        p.project_if_changed(6400).unwrap().preferences.current_size,
        35.0
    );
    p.invalidate_projection(); // External message/diagnostic invalidation.
    assert!(p.project_if_changed(6500).is_some());
    p.begin_document(identity(2));
    assert_eq!(p.project_if_changed(6600).unwrap().status, Status::Loading);
    p.fail_document(identity(2));
    assert_eq!(
        p.project_if_changed(6700).unwrap().status,
        Status::Unavailable
    );
    let replacement = DocumentIdentity {
        track: TrackId::new(8).unwrap(),
        ..identity(3)
    };
    p.begin_document(replacement);
    p.publish_document(
        replacement,
        Arc::new(parse("replacement plain").unwrap()),
        true,
    );
    let replaced = p.project_if_changed(6800).unwrap();
    assert!(replaced.qualified && !replaced.synchronized);
    assert_eq!(replaced.rows[0].text, "replacement plain");
    assert!(p.activate(&current).is_none());
    p.clear(Status::Empty);
    assert!(p.project_if_changed(6900).unwrap().rows.is_empty());
}

#[test]
fn improvement_projection_keeps_finite_animation_and_deadline_service() {
    let mut p = presenter(80);
    p.observe_clock(clock(transport(1), 20000));
    let first = p.project_if_changed(0).unwrap().scroll_y;
    assert!(p.next_wake_ms(0).is_some());
    assert!(p.project_if_changed(210).unwrap().scroll_y > first);
    p.project_if_changed(420);
    assert!(p.next_wake_ms(420).is_none());
    assert!(p.project_if_changed(421).is_none());
    p.manual_to(0.0, 1000);
    p.project_if_changed(1000).unwrap();
    assert!(p.project_if_changed(2000).is_none());
    assert_eq!(p.next_wake_ms(2000), Some(6000));
    p.project_if_changed(6000).unwrap();
    assert!(p.next_wake_ms(6000).is_some());
    assert!(p.project_if_changed(6210).unwrap().scroll_y > 0.0);
    p.project_if_changed(6420);
    assert!(p.next_wake_ms(6420).is_none());
    p.set_visible(false, 6500);
    assert!(p.project_if_changed(6500).unwrap().rows.is_empty());
    assert!(p.next_wake_ms(6500).is_none());
    assert!(p.project_if_changed(6600).is_none());
}

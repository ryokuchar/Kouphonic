// GPL-3.0-only. Synthetic production parser/presenter ownership controls.
use crate::{
    lyrics::{parser::parse, presentation::*, state::*},
    query::TrackId,
};
use std::sync::Arc;

fn identity(n: u64) -> DocumentIdentity {
    DocumentIdentity {
        track: TrackId::new(7).unwrap(),
        source_session: 1,
        incarnation: n,
    }
}
fn transport(n: u64) -> Transport {
    Transport {
        document: identity(1),
        generation: n,
        output_epoch: n,
        request_id: n,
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
        .map(|n| format!("[{:02}:{:02}]Generated 世界 {n}\n", n / 60, n % 60))
        .collect()
}
fn presenter(rows: usize) -> Presenter {
    let mut p = Presenter::default();
    assert!(p.begin_document(identity(1)));
    assert!(p.publish_document(identity(1), Arc::new(parse(&text(rows)).unwrap()), false));
    assert!(p.admit_transport(transport(1), Mode::Running));
    p.set_actionable(true);
    assert!(p.set_preferences(
        Preferences {
            motion_allowed: false,
            ..Default::default()
        },
        0
    ));
    p
}

#[test]
fn removed_word_markers_release_payload_capacity_and_keep_unicode() {
    for suffix in ["世界", "世界<unfinished"] {
        let line = "<00:01>".repeat(1100) + suffix;
        let input = (0..16)
            .map(|_| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let d = parse(&input).unwrap();
        assert_eq!(d.rows.len(), 16);
        assert!(d.eligible);
        for row in &d.rows {
            assert_eq!(row.text, suffix);
            assert!(row.text.capacity() <= suffix.len() * 2);
        }
        assert!(d.retained_capacity_bytes() < 2048);
    }
    let d = parse("[00:02][00:01]first\n[00:01]second\n[00:00.5]third\n[offset:1000]").unwrap();
    assert_eq!(
        d.cues.iter().map(|c| c.id).collect::<Vec<_>>(),
        [1, 2, 3, 0]
    );
    assert_eq!(
        d.groups
            .iter()
            .map(|g| (g.effective_ms, g.cue_count))
            .collect::<Vec<_>>(),
        [(0, 3), (1000, 1)]
    );
}

#[test]
fn display_order_and_actions_keep_untimed_attachments_and_occurrence_ids() {
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    p.publish_document(
        identity(1),
        Arc::new(parse("lead\n[00:03]late\nbridge\n[00:01][00:02]repeat\ntail").unwrap()),
        false,
    );
    p.admit_transport(transport(1), Mode::Running);
    p.set_actionable(true);
    let view = p.project(0);
    assert_eq!(
        view.rows
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        ["bridge", "repeat", "repeat", "lead", "late", "tail"]
    );
    let actions: Vec<_> = view
        .rows
        .iter()
        .filter_map(|row| p.activate(&row.token))
        .map(|a| (a.cue_id, a.effective_ms))
        .collect();
    assert_eq!(actions, [(1, 1000), (2, 2000), (0, 3000)]);
    assert_eq!(p.lines.capacity(), p.lines.len());
}

#[test]
fn hidden_releases_offscreen_styles_and_preserves_original_pending_probe() {
    let mut p = presenter(1800);
    let view = p.project(0);
    let row = &view.rows[1];
    let visible = p.retained_capacity_bytes();
    let document = p.document.as_ref().unwrap().clone();
    p.set_visible(false, 1);
    let hidden = p.retained_capacity_bytes();
    assert!(p.styles.is_empty());
    assert!(p.suspended_styles.len() <= MAX_WINDOW_ROWS);
    assert!(hidden < visible / 3, "visible={visible} hidden={hidden}");
    assert!(Arc::ptr_eq(&document, p.document.as_ref().unwrap()));
    assert!(p.activate(&row.token).is_none());
    assert!(p.project_if_changed(1).unwrap().rows.is_empty());
    assert!(p.project_if_changed(5000).is_none());
    assert_eq!(p.next_wake_ms(5000), None);
    p.set_visible(true, 5001);
    assert!(p.is_current_geometry(&row.geometry_key, row.index));
    assert!(p.measure(&row.geometry_key, row.index, 40.0, 5001));
    let restored = p.project(5001);
    let measured = restored.rows.iter().find(|r| r.index == row.index).unwrap();
    assert!(measured.paint_ready);
    assert_eq!(measured.height, 40.0);
    assert!(p.activate(&measured.token).is_some());
    let restored_bytes = p.retained_capacity_bytes();
    p.clear(Status::Empty);
    let cleared = p.retained_capacity_bytes();
    assert!(cleared <= 8, "clear retained {cleared}");
    eprintln!(
        "LYRICS_CAPACITY rows=1800 visible={visible} hidden={hidden} restored={restored_bytes} cleared={cleared}"
    );
}

#[test]
fn hidden_transport_font_and_width_updates_reject_old_reports_on_restore() {
    let mut p = presenter(300);
    let view = p.project(0);
    let old = &view.rows[1];
    p.set_visible(false, 1);
    assert!(p.admit_transport(transport(2), Mode::Paused(AckKind::PausedSeek)));
    assert!(p.observe_ack(PositionAck {
        transport: transport(2),
        kind: AckKind::PausedSeek,
        frames: 250000,
        source_sample_rate: 1000
    }));
    assert!(p.set_preferences(
        Preferences {
            current_size: 48.0,
            other_size: 24.0,
            motion_allowed: false,
            ..Default::default()
        },
        2
    ));
    assert!(p.resize(750.0, 600.0, 3));
    assert!(p.styles.is_empty());
    assert_eq!(p.next_wake_ms(9000), None);
    p.set_visible(true, 9000);
    let restored = p.project(9000);
    assert!(!p.measure(&old.geometry_key, old.index, 999.0, 9000));
    assert!(p.activate(&old.token).is_none());
    let active = restored.rows.iter().find(|r| r.active).unwrap();
    assert_eq!(active.probe_size, 48.0);
    assert_eq!(p.activate(&active.token).unwrap().generation, 2);
    for row in &restored.rows {
        assert_eq!(row.probe_size, if row.active { 48.0 } else { 24.0 });
    }
}

#[test]
fn hidden_replacement_and_repeated_visibility_keep_styles_bounded() {
    let mut p = presenter(800);
    p.project(0);
    p.set_visible(false, 1);
    p.begin_document(identity(2));
    p.publish_document(identity(2), Arc::new(parse(&text(1200)).unwrap()), false);
    assert!(p.styles.is_empty());
    assert!(p.suspended_styles.is_empty());
    assert!(p.project(2).rows.is_empty());
    for n in 3..13 {
        p.set_visible(true, n);
        assert!(!p.project(n).rows.is_empty());
        p.set_visible(false, n);
        let hidden = p.retained_capacity_bytes();
        p.set_visible(false, n + 1);
        assert_eq!(p.retained_capacity_bytes(), hidden);
        assert!(p.styles.is_empty());
        assert!(p.suspended_styles.len() <= MAX_WINDOW_ROWS);
    }
}

#[test]
fn hidden_width_change_preserves_manual_leading_anchor_after_relayout() {
    let mut p = presenter(300);
    assert!(p.manual_to(8000.0, 10));
    let anchor = p.layout_anchor().unwrap();
    p.set_visible(false, 20);
    p.resize(180.0, 350.0, 30);
    p.set_visible(true, 40);
    let restored = p.layout_anchor().unwrap();
    assert_eq!(anchor.0, restored.0);
    assert!((anchor.2 - restored.2).abs() < 0.01);
    assert_eq!(p.next_wake_ms(40), Some(5010));
}

#[test]
fn offscreen_geometry_is_reprobed_after_compact_hidden_retention() {
    let mut p = presenter(1000);
    p.project(0);
    p.set_visible(false, 1);
    p.set_visible(true, 2);
    assert!(p.manual_to(1_000_000.0, 3));
    let view = p.project(3);
    let row = view.rows.last().unwrap();
    assert!(row.index > 900);
    assert!(!row.paint_ready);
    assert!(p.measure(&row.geometry_key, row.index, 60.0, 4));
    assert_eq!(p.heights[row.index], 60.0);
}

#[test]
fn geometry_limit_never_indexes_partial_offsets_and_can_recover() {
    let mut p = Presenter::default();
    p.begin_document(identity(1));
    let input = (0..900)
        .map(|n| format!("[{:02}:{:02}]{}\n", n / 60, n % 60, "é".repeat(60)))
        .collect::<String>();
    p.publish_document(identity(1), Arc::new(parse(&input).unwrap()), false);
    p.admit_transport(transport(1), Mode::Running);
    p.observe_clock(clock(transport(1), 899000));
    p.project(0);
    assert!(p.resize(25.0, 300.0, 1));
    assert_eq!(p.project(1).status, Status::GeometryLimit);
    assert!(p.resize(26.0, 300.0, 2));
    assert!(p.resize(1000.0, 300.0, 3));
    assert_eq!(p.project(3).status, Status::Ready);
}

#[test]
fn unchanged_snapshot_after_restore_does_not_republish_or_wake() {
    let mut p = presenter(100);
    let first = p.project(0);
    for row in &first.rows {
        p.measure(&row.geometry_key, row.index, 43.0, 1);
    }
    p.set_visible(false, 2);
    p.set_visible(true, 3);
    p.project_if_changed(3).unwrap();
    for now in 4..100 {
        assert!(p.project_if_changed(now).is_none());
        assert_eq!(p.next_wake_ms(now), None);
    }
}

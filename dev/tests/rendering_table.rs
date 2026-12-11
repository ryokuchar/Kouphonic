// GPL-3.0-only. Walk actual generated item trees, not an intersection counter.
use super::*;
use slint::private_unstable_api::re_exports::{
    AccessibleStringProperty, ComplexText, ItemRc, SimpleText, WindowInner,
};
use std::{collections::BTreeSet, ops::ControlFlow};

struct Values {
    row: usize,
    reads: Rc<Cell<usize>>,
    tracker: slint::ModelNotify,
}
impl Model for Values {
    type Data = slint::SharedString;
    fn row_count(&self) -> usize {
        33
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        if index >= 33 {
            return None;
        }
        self.reads.set(self.reads.get() + 1);
        Some(format!("CELL:{}:{index}", self.row).into())
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.tracker
    }
}
fn realized(view: &TableHarness) -> BTreeSet<String> {
    let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
    let mut texts = BTreeSet::new();
    let mut count = 0;
    root.visit_descendants(|item| {
        let text = if let Some(t) = item.downcast::<SimpleText>() {
            Some(t.as_pin_ref().text())
        } else {
            item.downcast::<ComplexText>()
                .map(|t| t.as_pin_ref().text())
        };
        if let Some(text) = text
            && text.starts_with("CELL:")
        {
            count += 1;
            texts.insert(text.to_string());
        }
        ControlFlow::<()>::Continue(())
    });
    assert_eq!(count, texts.len(), "duplicate dynamic body Text instance");
    texts
}
fn assert_window(view: &TableHarness, columns: &[FieldTableColumn], baseline: bool) -> usize {
    let actual = realized(view);
    let expected = |margin: f64| {
        (view.get_first_row()..view.get_first_row() + view.get_realized())
            .flat_map(|row| {
                columns.iter().enumerate().filter_map(move |(col, c)| {
                    // Public geometry is f32. The independent f64 oracle allows a
                    // 0.001px boundary band for internal expression rounding; the
                    // +/-0.25px partial-edge cases remain strictly required.
                    let left = view.get_horizontal() as f64
                        + view.get_leading_width() as f64
                        + c.left as f64;
                    (baseline
                        || (left < view.get_body_width() as f64 + margin
                            && left + c.width as f64 > -margin))
                        .then(|| format!("CELL:{row}:{col}"))
                })
            })
            .collect::<BTreeSet<_>>()
    };
    let required = expected(-0.001);
    let allowed = expected(0.001);
    assert!(
        required.is_subset(&actual) && actual.is_subset(&allowed),
        "horizontal={} viewport={} leading={}",
        view.get_horizontal(),
        view.get_body_width(),
        view.get_leading_width()
    );
    actual.len()
}
fn make_columns() -> Vec<FieldTableColumn> {
    (0..33)
        .map(|i| FieldTableColumn {
            token: (i + 1).to_string().into(),
            label: format!("Column {i}").into(),
            left: i as f32 * 100.0,
            width: 100.0,
            linked: false,
        })
        .collect()
}
#[test]
fn rendering_table_actual_text_nodes_value_reads_edges_and_retained_action() {
    platform();
    let baseline = std::env::var_os("KOUPHONIC_RENDERING_BASELINE").is_some();
    let view = TableHarness::new().unwrap();
    let reads = Rc::new(Cell::new(0));
    let rows = (0..4)
        .map(|row| FieldTableRow {
            segments:ModelRc::default(),
            values: ModelRc::new(Values {
                row,
                reads: reads.clone(),
                tracker: Default::default(),
            }),
            accessible_name: format!("Full row {row}: all 33 columns including last field 音楽")
                .into(),
        })
        .collect::<Vec<_>>();
    view.set_rows(ModelRc::new(VecModel::from(rows)));
    view.set_items(ModelRc::new(VecModel::from(
        (0..4)
            .map(|_| slint::StandardListViewItem::default())
            .collect::<Vec<_>>(),
    )));
    view.set_cells(ModelRc::new(VecModel::from(
        (0..4)
            .map(|i| SongCell {
                identity: format!("track-{i}").into(),
                ready: true,
                checked: i == 0,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let mut columns = make_columns();
    view.set_columns(ModelRc::new(VecModel::from(columns.clone())));
    render(&view, 360, 500);
    let initial = assert_window(&view, &columns, baseline);
    assert_eq!(
        reads.get(),
        initial,
        "each constructed body Text loads one cached cell"
    );
    if !baseline {
        assert!(initial < 4 * 33 / 4);
    }
    // Equal warmup, then ten fixed forward/reverse navigation cycles. This is
    // logical component work, not a wall-clock/native/process benchmark.
    for offset in [0.0, -1000.25, 0.0] {
        view.set_horizontal(offset);
        render(&view, 360, 500);
        assert_window(&view, &columns, baseline);
    }
    reads.set(0);
    let mut node_samples = Vec::new();
    for _ in 0..10 {
        for offset in [-2500.25, -100.0, -1000.25, 0.0] {
            view.set_horizontal(offset);
            render(&view, 360, 500);
            node_samples.push(assert_window(&view, &columns, baseline));
        }
    }
    println!(
        "RENDERING_TABLE baseline={baseline} initial_texts={initial} cycles=10 samples={} retained_texts_sum={} cell_reads={}",
        node_samples.len(),
        node_samples.iter().sum::<usize>(),
        reads.get()
    );
    for font in [14.0, 40.0, 14.0] {
        view.set_font_size(font);
        for (width, height) in [(624, 441), (1400, 900), (360, 500)] {
            render(&view, width, height);
            for col in [0, 1, 32, 16, 0] {
                view.invoke_focus_header(col);
                render(&view, width, height);
                assert!(view.get_header_visible());
                assert_window(&view, &columns, baseline);
            }
        }
    }
    // Exact edge and both fractional neighbors exclude only non-intersecting
    // columns, including leading checkbox/artwork geometry exactly once.
    for delta in [0.0, -0.25, 0.25] {
        view.set_horizontal(-view.get_leading_width() - 100.0 + delta);
        render(&view, 360, 500);
        assert_window(&view, &columns, baseline);
    }
    columns[1].width = 140.0;
    for c in columns.iter_mut().skip(2) {
        c.left += 40.0;
    }
    view.set_columns(ModelRc::new(VecModel::from(columns.clone())));
    render(&view, 360, 500);
    assert_window(&view, &columns, baseline);
    columns.swap(1, 2);
    let mut left = 0.0;
    for c in &mut columns {
        c.left = left;
        left += c.width;
    }
    view.set_columns(ModelRc::new(VecModel::from(columns.clone())));
    render(&view, 360, 500);
    assert_window(&view, &columns, baseline);
    columns.remove(1);
    let mut left = 0.0;
    for c in &mut columns {
        c.left = left;
        left += c.width;
    }
    view.set_columns(ModelRc::new(VecModel::from(columns.clone())));
    render(&view, 360, 500);
    assert_window(&view, &columns, baseline);
    // Hold an actual artwork-cell pointer press while only horizontal text
    // realization changes. Original checked row and intent must survive.
    view.set_horizontal(0.0);
    render(&view, 360, 500);
    let intents = Rc::new(RefCell::new(Vec::new()));
    let sink = intents.clone();
    view.on_intent(move |p| sink.borrow_mut().push(p));
    view.set_current(0);
    let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
    let mut full_label = false;
    root.visit_descendants(|item| {
        if item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|s| s == "Full row 0: all 33 columns including last field 音楽")
        {
            full_label = true;
        }
        ControlFlow::<()>::Continue(())
    });
    assert!(full_label);
    let position = slint::LogicalPosition::new(
        view.get_body_left() + view.get_row_height() * 1.5,
        view.get_body_top() + view.get_row_height() * 0.5,
    );
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    view.set_horizontal(-0.25);
    render(&view, 360, 500);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    assert_eq!(
        intents.borrow().len(),
        1,
        "held artwork action was lost or duplicated during passive Text change"
    );
    assert_eq!(intents.borrow()[0].identity, "track-0");
    assert!(intents.borrow()[0].checked);
    // Immediate captured row actions also use the same full owner proof after a far scroll.
    view.set_horizontal(-2500.25);
    render(&view, 360, 500);
    view.invoke_activate_row(0, 1, false);
    let p = intents.borrow().last().unwrap().clone();
    assert_eq!(p.identity, "track-0");
    assert!(p.checked);
    assert_eq!(p.scope, "s1");
    assert_eq!(p.display, "d1");
    assert_eq!(view.get_current(), 0);
    if !baseline {
        view.set_shown(false);
        render(&view, 360, 500);
        assert!(realized(&view).is_empty());
        view.set_shown(true);
        view.set_dynamic(false);
        render(&view, 360, 500);
        assert!(realized(&view).is_empty());
    }
    view.set_items(ModelRc::default());
    render(&view, 360, 500);
    assert!(realized(&view).is_empty());
    view.hide().unwrap();
}

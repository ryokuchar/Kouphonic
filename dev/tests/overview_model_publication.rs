//! Shared publisher identity, coherent notifications and original lease release.
use super::*;
use slint::private_unstable_api::re_exports::{ModelChangeListener, ModelChangeListenerContainer};
use slint::{Model, ModelRc};
use std::{
    cell::{Cell, RefCell},
    pin::Pin,
    rc::Rc,
};

#[derive(PartialEq)]
struct Row {
    id: u32,
    value: u32,
}
thread_local! { static CLONES: Cell<usize> = const { Cell::new(0) }; }
impl Clone for Row {
    fn clone(&self) -> Self {
        CLONES.with(|c| c.set(c.get() + 1));
        Self {
            id: self.id,
            value: self.value,
        }
    }
}
impl OverviewRow for Row {
    fn same_identity(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
struct Lease {
    live: Rc<Cell<usize>>,
}
impl Lease {
    fn new(live: &Rc<Cell<usize>>) -> Self {
        live.set(live.get() + 1);
        Self { live: live.clone() }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}
type Rows = OverviewModel<Row, Lease>;
fn rows(values: [u32; 3]) -> Vec<Row> {
    values
        .into_iter()
        .enumerate()
        .map(|(i, value)| Row {
            id: i as u32,
            value,
        })
        .collect()
}
struct Observer {
    model: ModelRc<Row>,
    notifications: Rc<RefCell<Vec<(usize, Vec<u32>)>>>,
    live: Rc<Cell<usize>>,
}
impl ModelChangeListener for Observer {
    fn row_changed(self: Pin<&Self>, row: usize) {
        assert_eq!(
            self.live.get(),
            1,
            "Successor lease must cover every notification"
        );
        let values = self.model.iter().map(|r| r.value).collect();
        self.notifications.borrow_mut().push((row, values));
    }
    fn row_added(self: Pin<&Self>, _: usize, _: usize) {
        panic!("Unexpected addition");
    }
    fn row_removed(self: Pin<&Self>, _: usize, _: usize) {
        panic!("Unexpected removal");
    }
    fn reset(self: Pin<&Self>) {
        panic!("Compatible refresh must preserve delegates");
    }
}

#[test]
fn render_models_overview_refresh_publishes_complete_rows_before_notification() {
    let live = Rc::new(Cell::new(0));
    let (current, _) = Rows::publish(&ModelRc::default(), rows([1, 2, 3]), Lease::new(&live));
    let notifications = Rc::new(RefCell::new(Vec::new()));
    let observer = Box::pin(ModelChangeListenerContainer::new(Observer {
        model: current.clone(),
        notifications: notifications.clone(),
        live: live.clone(),
    }));
    current
        .model_tracker()
        .attach_peer(observer.as_ref().model_peer());
    let (next, retired) = Rows::publish(&current, rows([10, 20, 3]), Lease::new(&live));
    assert!(current == next);
    assert!(retired.is_none());
    assert_eq!(
        &*notifications.borrow(),
        &[(0, vec![10, 20, 3]), (1, vec![10, 20, 3])]
    );
    notifications.borrow_mut().clear();
    let (same, retired) = Rows::publish(&next, rows([10, 20, 3]), Lease::new(&live));
    assert!(same == next);
    assert!(retired.is_none());
    assert!(notifications.borrow().is_empty());
    drop(observer);
    drop(current);
    drop(next);
    drop(same);
    assert_eq!(live.get(), 0);
}

#[test]
fn render_models_overview_unchanged_refresh_avoids_row_clones_and_keeps_retirement() {
    let live = Rc::new(Cell::new(0));
    let (current, _) = Rows::publish(&ModelRc::default(), rows([1, 2, 3]), Lease::new(&live));
    CLONES.with(|c| c.set(0));
    for _ in 0..100 {
        let (next, retired) = Rows::publish(&current, rows([1, 2, 3]), Lease::new(&live));
        assert!(current == next);
        assert!(retired.is_none());
    }
    assert_eq!(CLONES.with(Cell::get), 0);
    assert_eq!(live.get(), 1);
    let mut different = rows([1, 2, 3]);
    different[1].id = 99;
    let (next, retired) = Rows::publish(&current, different, Lease::new(&live));
    assert!(current != next);
    assert!(retired.as_ref().is_some_and(|old| *old == current));
    assert_eq!(live.get(), 2);
    drop(current);
    assert_eq!(live.get(), 2);
    drop(retired);
    assert_eq!(live.get(), 1);
    drop(next);
    assert_eq!(live.get(), 0);
}

#[test]
fn render_models_overview_full_page_keeps_boundary_notifications_and_direct_updates() {
    let live = Rc::new(Cell::new(0));
    let make_rows = || {
        (0..128)
            .map(|i| Row { id: i, value: i })
            .collect::<Vec<_>>()
    };
    let (current, _) = Rows::publish(&ModelRc::default(), make_rows(), Lease::new(&live));
    let notifications = Rc::new(RefCell::new(Vec::new()));
    let observer = Box::pin(ModelChangeListenerContainer::new(Observer {
        model: current.clone(),
        notifications: notifications.clone(),
        live: live.clone(),
    }));
    current
        .model_tracker()
        .attach_peer(observer.as_ref().model_peer());
    let mut successor = make_rows();
    successor[0].value = 200;
    successor[127].value = 300;
    let expected = successor.iter().map(|r| r.value).collect::<Vec<_>>();
    let (next, retired) = Rows::publish(&current, successor, Lease::new(&live));
    assert!(current == next);
    assert!(retired.is_none());
    assert_eq!(
        &*notifications.borrow(),
        &[(0, expected.clone()), (127, expected)]
    );
    notifications.borrow_mut().clear();
    let model = next.as_any().downcast_ref::<Rows>().unwrap();
    model.update(127, |r| r.value = 301);
    model.update(127, |r| r.value = 301);
    model.update(128, |_| panic!("Out of range update must be ignored"));
    let notifications = notifications.borrow();
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].0, 127);
    assert_eq!(notifications[0].1[127], 301);
}

//! Weak focus return for a recovery cover; no dialog or action ownership.
use super::MainWindow;
use i_slint_core::item_tree::ParentItemTraversalMode;
use slint::{
    ComponentHandle,
    private_unstable_api::re_exports::{FocusReason, ItemRc, ItemWeak, WindowInner},
};
use std::cell::RefCell;

pub(super) fn attach(view: &MainWindow) {
    let saved = RefCell::new(None::<ItemWeak>);
    let weak = view.as_weak();
    view.on_recovery_focus_covered(move |covered| {
        let Some(view) = weak.upgrade() else { return; };
        let window = WindowInner::from_pub(view.window());
        if covered {
            *saved.borrow_mut() = Some(window.focus_item.borrow().clone());
        } else {
            let target = saved.borrow_mut().take().and_then(|item| item.upgrade());
            if view.get_closing() || view.get_collection_recovery_visible() { return; }
            if target.is_none_or(|target| !restore_item(window, target)) {
                view.invoke_recovery_focus_fallback();
            }
        }
    });
}

pub(super) fn restore_item(window: &WindowInner, item: ItemRc) -> bool {
    if !item.is_visible() {
        return false;
    }
    // An accessibility client may still hold a dismissed toolkit popup.
    let mut root = item.clone();
    while let Some(parent) = root.parent_item(ParentItemTraversalMode::StopAtPopups) {
        root = parent;
    }
    let attached = root == ItemRc::new_root(window.component())
        || window
            .active_popups()
            .iter()
            .any(|popup| root == ItemRc::new_root(popup.component.clone()));
    if !attached {
        return false;
    }
    window.set_focus_item(&item, true, FocusReason::Programmatic);
    window.focus_item.borrow().upgrade().as_ref() == Some(&item)
}

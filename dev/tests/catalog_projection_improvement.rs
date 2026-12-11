// GPL-3.0-only. Actual root projection counts; generated SQL, software-only UI.
use super::*;

fn settled_catalog(owner: &Coordinator, view: &MainWindow) -> bool {
    view.get_playlist_rows().row_count() == 128
        && owner.selection.borrow().scope().is_some()
        && !owner.selection.borrow().busy()
        && owner.pending.borrow().is_empty()
}

#[test]
fn catalog_navigation_releases_hidden_names_preserving_page_and_intent_retirement() {
    fixture(|owner, view, model, window| {
        view.invoke_playlist_page(view.get_playlist_next(), view.get_playlist_revision(), false);
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 2
                && view.get_playlist_selection_ready()
                && owner.pending.borrow().is_empty()
        });
        let original = view.get_playlist_rows().row_data(0).unwrap();
        let revision = view.get_playlist_revision();
        let scope = owner.selection.borrow().scope();
        let name = Arc::downgrade(&owner.catalog.borrow().page().unwrap().rows[0].name);
        // Navigate before this edit is dispatched. Its original FIFO owner must
        // finish even though the catalog strings and frontend rows are released.
        view.invoke_playlist_checked(original.token.clone(), true, revision.clone());
        // Settings needs no competing table page, so pressure-driven eviction
        // cannot hide a catalog that still retains its original strings.
        view.invoke_navigate(2);
        until(owner, view, model, window, || {
            owner.section.get() == 2 && !owner.selection.borrow().busy()
        });
        assert_eq!(view.get_playlist_rows().row_count(), 0);
        assert!(name.upgrade().is_none(), "Hidden catalog retained its name owner");
        assert!(owner.selection.borrow().scope().is_none());
        assert_eq!(owner.selection.borrow().checked_count(), 0);
        assert!(owner.selection.borrow().error().is_none());
        assert!(owner.lookup(&original.token, &revision, false).is_none());
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 2
                && view.get_playlist_selection_ready()
                && owner.pending.borrow().is_empty()
        });
        assert_eq!(owner.catalog.borrow().page().unwrap().index, 1);
        let restored = view.get_playlist_rows().row_data(0).unwrap();
        assert_eq!(restored.token, original.token);
        assert_eq!(restored.name, original.name);
        // Navigation has always retired checkbox scope. Back preserves page
        // position while issuing fresh selection/display authority.
        assert!(!restored.checked);
        assert_ne!(owner.selection.borrow().scope(), scope);
        assert_ne!(view.get_playlist_revision(), revision);
        assert!(owner.lookup(&original.token, &revision, false).is_none());
        println!("CATALOG_HIDDEN name released, pending edit drained without error, page=1 restored under fresh scope/display authority");
    });
}
fn fixture(test: impl FnOnce(&Coordinator, &MainWindow, &ContinuousModel, &MinimalSoftwareWindow)) {
    let sb = crate::test_support::Sandbox::new("catalog-precopy");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    for n in 0..130 {
        db.create_playlist(CollectionName::new(&format!("Generated {n:03}")).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || settled_catalog(owner, view));
        test(owner, view, model, window);
    });
}
fn reset_work() {
    CATALOG_PROJECTION_WORK.with(|counter| counter.set(CatalogProjectionWork::default()));
}
fn work() -> CatalogProjectionWork {
    CATALOG_PROJECTION_WORK.with(Cell::get)
}
fn one_publication(rows: usize) -> CatalogProjectionWork {
    CatalogProjectionWork {
        page_vectors: 1,
        rows,
        leases: 1,
        check_vectors: 1,
        check_values: 128,
        publications: 1,
    }
}
fn ids(owner: &Coordinator) -> Vec<PlaylistId> {
    owner
        .catalog
        .borrow()
        .page()
        .unwrap()
        .rows
        .iter()
        .map(|row| match row.stamp.id {
            CollectionId::Playlist(id) => id,
            _ => panic!("Expected playlist catalog"),
        })
        .collect()
}
// Suspend normal present and deliver only this exact registered request through
// the existing sole consumer. No private token is fabricated or dropped.
fn deliver(
    owner: &Coordinator,
    view: &MainWindow,
    client: Client,
    route: Route,
    request: w::Request,
) {
    assert!(owner.pending.borrow().is_empty());
    assert!(owner.enqueue(client, route, request));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        owner.dispatch();
        if let Some(completion) = owner.app.take_collection_completion() {
            assert_eq!(completion.client, client);
            assert!(completion.admission.is_none());
            assert!(completion.result.is_ok());
            owner.completion(view, completion);
            assert!(owner.pending.borrow().is_empty());
            return;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn catalog_precopy_stable_pair_has_zero_materialization_and_keeps_live_model_lease() {
    fixture(|owner, view, _, _| {
        assert!(owner.destinations.borrow().page().is_none());
        let old = view.get_playlist_rows();
        let revision = view.get_playlist_revision();
        let navigation = view.get_playlist_navigation();
        let scope = owner.selection.borrow().scope();
        let used = owner.app.collection_page_budget().metrics().used_slots;
        assert!(used > 0);
        reset_work();
        for _ in 0..100 {
            owner.publish_catalog(view, false);
            owner.publish_catalog(view, true);
        }
        println!("CATALOG_STABLE_100_PAIRS {:?}", work());
        assert!(old == view.get_playlist_rows());
        assert_eq!(view.get_playlist_revision(), revision);
        assert_eq!(view.get_playlist_navigation(), navigation);
        assert_eq!(owner.selection.borrow().scope(), scope);
        assert_eq!(
            owner.app.collection_page_budget().metrics().used_slots,
            used
        );
        assert_eq!(work(), CatalogProjectionWork::default());
    });
}

#[test]
fn catalog_precopy_equal_publication_observes_check_readiness_order_and_length() {
    use i_slint_core::item_tree::ParentItemTraversalMode;
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, WindowInner};

    fixture(|owner, view, model, window| {
        let ids = ids(owner);
        let publication = owner.catalog.borrow().publication();
        let navigation = view.get_playlist_navigation();
        let revision = view.get_playlist_revision();
        let original = view.get_playlist_rows();
        let scope = owner.selection.borrow().scope();
        let target = original.row_data(70).unwrap();
        view.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        view.invoke_restore_playlist_focus(70, target.token.clone());
        let name_is_focused = || {
            let window = WindowInner::from_pub(view.window());
            let mut focused = window.focus_item.borrow().upgrade();
            while let Some(item) = focused {
                if item.accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|label| label == "Open Generated 070")
                {
                    return true;
                }
                focused = item.parent_item(ParentItemTraversalMode::StopAtPopups);
            }
            false
        };
        until(owner, view, model, window, || {
            view.get_playlist_scroll_y() < -100.0 && name_is_focused()
        });
        let scroll = view.get_playlist_scroll_y();
        // Forget just the first point through the supported bounded page API.
        owner.selection.borrow_mut().set_page(&ids[1..]).unwrap();
        owner.selection.borrow_mut().set_page(&ids).unwrap();
        reset_work();
        owner.publish_catalog(view, false);
        assert_eq!(work(), one_publication(128));
        assert!(!view.get_playlist_rows().row_data(0).unwrap().ready);
        // This is checkbox hydration under the same catalog page and SQL scope.
        // Readiness fences checkbox input separately; changing the page/action
        // revision here would cancel unrelated row gestures on every readback.
        assert_eq!(view.get_playlist_revision(), revision);
        assert!(original == view.get_playlist_rows());
        assert_eq!(owner.selection.borrow().scope(), scope);
        assert_eq!(view.get_playlist_navigation(), navigation);
        // Real matching SQL Point(false), not a counter-only/fabricated ACK.
        reset_work();
        until(owner, view, model, window, || settled_catalog(owner, view));
        assert_eq!(work(), one_publication(128));
        let first = view.get_playlist_rows().row_data(0).unwrap();
        assert!(first.ready && !first.checked);
        assert_eq!(owner.catalog.borrow().publication(), publication);
        assert_eq!(view.get_playlist_navigation(), navigation);
        assert_eq!(view.get_playlist_revision(), revision);
        assert!(original == view.get_playlist_rows());
        assert_eq!(owner.selection.borrow().scope(), scope);
        assert_eq!(view.get_playlist_scroll_y(), scroll);
        let mut reordered = ids.clone();
        reordered.swap(0, 1);
        owner.selection.borrow_mut().set_page(&reordered).unwrap();
        reset_work();
        owner.publish_catalog(view, false);
        assert_eq!(work(), one_publication(128));
        assert_eq!(owner.seen_checks.borrow()[0].0, ids[1]);
        assert_eq!(view.get_playlist_navigation(), navigation);
        assert_eq!(view.get_playlist_revision(), revision);
        owner.selection.borrow_mut().set_page(&ids[1..]).unwrap();
        reset_work();
        owner.publish_catalog(view, false);
        let mut expected = one_publication(128);
        expected.check_values = 127;
        assert_eq!(work(), expected);
        assert_eq!(owner.seen_checks.borrow().len(), 127);
        assert_eq!(view.get_playlist_revision(), revision);
        owner.selection.borrow_mut().set_page(&ids).unwrap();
        until(owner, view, model, window, || settled_catalog(owner, view));
        assert_eq!(owner.selection.borrow().scope(), scope);
        assert!(original == view.get_playlist_rows());
        assert_eq!(view.get_playlist_scroll_y(), scroll);
        assert!(name_is_focused(), "Checkbox updates moved keyboard focus");
        assert!(owner.lookup(&target.token, &revision, false).is_some());
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
        until(owner, view, model, window, || view.get_section() == 4);
        assert_eq!(view.get_detail_name(), "Generated 070", "Checkbox hydration must preserve the focused row");
        println!(
            "CATALOG_CHECK_CONTROLS equal publication: Unknown->Known(false), reordered IDs and changed length each publish; revision/scope/model/scroll remain; original focused row opens by keyboard"
        );
    });
}

#[test]
fn catalog_precopy_readiness_roundtrip_retires_held_header_without_changing_revision() {
    fixture(|owner, view, model, window| {
        until(owner, view, model, window, || view.get_playlist_selection_ready());
        let revision = view.get_playlist_revision();
        let scope = owner.selection.borrow().scope();
        let original = view.get_playlist_rows();
        let ids = ids(owner);
        let held = view.get_playlist_header_check_rect();
        controlled_header_pointer(view, held.clone(), true);
        owner.selection.borrow_mut().set_page(&ids[1..]).unwrap();
        owner.selection.borrow_mut().set_page(&ids).unwrap();
        owner.publish_catalog(view, false);
        owner.publish_selection_state(view, &latest_snapshot(&owner.app));
        assert!(!view.get_playlist_selection_ready());
        assert_eq!(view.get_playlist_revision(), revision);
        render(window); // Observe the actual disabled header before readback.
        until(owner, view, model, window, || {
            settled_catalog(owner, view) && view.get_playlist_selection_ready()
        });
        assert_eq!(view.get_playlist_revision(), revision);
        assert_eq!(owner.selection.borrow().scope(), scope);
        assert!(original == view.get_playlist_rows());
        controlled_header_pointer(view, held, false);
        for _ in 0..8 { turn(owner, view, model, window); }
        assert!(!owner.selection.borrow().all_pending());
        assert!(owner.selection.borrow().all_progress().is_none());
        assert_eq!(owner.selection.borrow().checked_count(), 0);
        controlled_header_click(view, view.get_playlist_header_check_rect());
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
                && !owner.selection.borrow().busy()
                && owner.selection.borrow().checked_count() == 130
        });
        let receipt = owner.selection.borrow().all_progress().unwrap();
        assert_eq!(receipt.total, Some(130));
        assert_eq!(receipt.checked_count, 130);
        assert!(receipt.checked);
        assert_eq!(view.get_playlist_revision(), revision);
        println!("CATALOG_READINESS_GUARD stable revision: disabled/ready roundtrip rejects the held header release; fresh pointer selects all 130 through the original SQL owner");
    });
}

#[test]
fn catalog_precopy_rechecks_scope_after_original_retirement_and_revision_invalidation() {
    fixture(|owner, view, model, window| {
        let navigation = view.get_playlist_navigation();
        let publication = owner.catalog.borrow().publication();
        owner.selection.borrow_mut().leave();
        owner.publish_catalog(view, false); // acknowledge the now-empty checks
        assert!(owner.selection.borrow().busy());
        reset_work();
        owner.publish_catalog(view, false);
        assert_eq!(work(), CatalogProjectionWork::default());
        assert!(owner.selection.borrow().scope().is_none());
        loop {
            let next = owner.selection.borrow_mut().next();
            let Some((local, request)) = next else { break };
            deliver(
                owner,
                view,
                Client::Playlists,
                Route::Selection(local),
                request,
            );
        }
        assert!(!owner.selection.borrow().busy());
        assert!(owner.selection.borrow().scope().is_none());
        assert!(owner.seen_checks.borrow().is_empty());
        reset_work();
        owner.publish_catalog(view, false);
        assert_eq!(work(), one_publication(128));
        assert!(owner.selection.borrow().busy());
        assert_eq!(owner.catalog.borrow().publication(), publication);
        assert_eq!(view.get_playlist_navigation(), navigation);
        until(owner, view, model, window, || settled_catalog(owner, view));
        let scope = owner.selection.borrow().scope();
        // Invalidate only the memoized catalog revision. The live old SQL scope
        // must retire normally before a replacement is accepted.
        owner.catalog_revision.set(None);
        reset_work();
        owner.publish_catalog(view, false);
        assert_eq!(work(), one_publication(128));
        assert!(owner.selection.borrow().busy());
        until(owner, view, model, window, || settled_catalog(owner, view));
        assert_ne!(owner.selection.borrow().scope(), scope);
        assert_eq!(view.get_playlist_navigation(), navigation);
        println!(
            "CATALOG_SCOPE_CONTROLS equal page/check publication: busy retirement stays quiet; absent-ready scope and revision invalidation each publish once and preserve navigation"
        );
    });
}

#[test]
fn catalog_precopy_destination_overview_epochs_clear_and_live_lease_are_independent() {
    fixture(|owner, view, model, window| {
        let overview = view.get_playlist_rows();
        let overview_revision = view.get_playlist_revision();
        let navigation = view.get_playlist_navigation();
        owner.destinations.borrow_mut().reset(None);
        let (local, request) = owner.destinations.borrow_mut().next().unwrap();
        deliver(
            owner,
            view,
            Client::Catalog,
            Route::Catalog(local, true),
            request,
        );
        reset_work();
        owner.publish_catalog(view, true);
        assert_eq!(work(), one_publication(128));
        let destination = view.get_playlist_destinations();
        assert_eq!(destination.row_count(), 128);
        assert!(overview == view.get_playlist_rows());
        assert_eq!(view.get_playlist_revision(), overview_revision);
        assert_eq!(view.get_playlist_navigation(), navigation);
        let ids = ids(owner);
        let old_row = overview.row_data(0).unwrap();
        let mut reordered = ids.clone();
        reordered.swap(0, 1);
        owner.selection.borrow_mut().set_page(&reordered).unwrap();
        reset_work();
        owner.publish_catalog(view, true);
        assert_eq!(work(), CatalogProjectionWork::default());
        assert!(destination == view.get_playlist_destinations());
        owner.publish_catalog(view, false);
        assert_eq!(work(), one_publication(128));
        assert_eq!(view.get_playlist_navigation(), navigation);
        owner.destinations.borrow_mut().clear();
        let used = owner.app.collection_page_budget().metrics().used_slots;
        reset_work();
        owner.publish_catalog(view, true);
        assert_eq!(work().publications, 1);
        assert_eq!(work().rows, 0);
        assert_eq!(work().check_vectors, 0);
        assert_eq!(view.get_playlist_destinations().row_count(), 0);
        assert_eq!(
            owner.app.collection_page_budget().metrics().used_slots,
            used
        );
        drop(destination); // last old destination model owner releases its lease
        assert_eq!(
            owner.app.collection_page_budget().metrics().used_slots,
            used - 1
        );
        // A genuine overview page/reset publication must still change navigation.
        owner.selection.borrow_mut().set_page(&ids).unwrap();
        until(owner, view, model, window, || settled_catalog(owner, view));
        view.invoke_playlist_page(
            view.get_playlist_next(),
            view.get_playlist_revision(),
            false,
        );
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 2
                && !owner.selection.borrow().busy()
                && owner.pending.borrow().is_empty()
        });
        assert_ne!(view.get_playlist_navigation(), navigation);
        assert_ne!(view.get_playlist_revision(), overview_revision);
        assert!(owner.lookup(&old_row.token, &overview_revision, false).is_none());
        let current = view.get_playlist_rows().row_data(0).unwrap();
        assert!(owner.lookup(&current.token, &overview_revision, false).is_none());
        assert!(owner.lookup(&current.token, &view.get_playlist_revision(), false).is_some());
        assert_eq!(view.get_playlist_scroll_y(), 0.0);
        println!(
            "CATALOG_MODE_CONTROLS independent destination/overview seen epochs, destination clear and last-model lease release, real page navigation reset pass"
        );
    });
}

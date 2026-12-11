//! Group selection composition. No new worker, SQL owner or action coordinator.
use super::*;

impl Coordinator {
    pub(super) fn retire_group_visit(&self, view: &MainWindow) {
        // Navigation is an intent edge, including away/back between present
        // turns. Revoke visible authority now; original SQL/Driver tokens drain
        // on their existing lanes before the latest desired visit can open.
        self.fields.group_identity.set(None);
        self.fields.catalog.set(None);
        self.fields.catalog_wanted.set(false);
        self.fields.browser.borrow_mut().revoke_demand();
        self.groups.borrow_mut().navigate();
        self.project_group_browser(view);
        self.project_group_check_state(view);
    }
    pub(super) fn group_check_callbacks(owner: &Rc<Self>, view: &MainWindow) {
        let weak = Rc::downgrade(owner);
        view.on_group_checked(move |token, desired, display| {
            let Some(o) = weak.upgrade() else {
                return;
            };
            let Some(v) = o.view.upgrade() else {
                return;
            };
            if o.closing.get() || v.get_section() != 5 || v.get_collection_modal() {
                return;
            }
            let proof = {
                let g = o.groups.borrow();
                if g.display_key() != display.as_str() {
                    return;
                }
                g.proof()
            };
            let Some(proof) = proof else {
                return;
            };
            let Some(document) = o.field_document() else {
                return;
            };
            let handle = o.fields.browser.borrow().capture(
                &token,
                &v.get_group_scope(),
                &v.get_group_display(),
            );
            if let Ok(handle) = handle {
                match o
                    .groups
                    .borrow_mut()
                    .check_proved(handle.id, proof, desired, Some(document))
                {
                    Ok(()) => o
                        .fields
                        .browser
                        .borrow()
                        .intend_check(Some(handle.id), desired),
                    Err(error) => o.error(error),
                }
            }
            o.project_group_check_state(&v);
        });
        let weak = Rc::downgrade(owner);
        view.on_group_all(move |desired, display| {
            let Some(o) = weak.upgrade() else {
                return;
            };
            let Some(v) = o.view.upgrade() else {
                return;
            };
            if o.closing.get()
                || v.get_section() != 5
                || v.get_collection_modal()
                || o.groups.borrow().display_key() != display.as_str()
                || display.is_empty()
            {
                return;
            }
            let Some(document) = o.field_document() else {
                return;
            };
            match o
                .groups
                .borrow_mut()
                .select_all_proved(desired, Some(document))
            {
                Ok(()) => o.fields.browser.borrow().intend_check(None, desired),
                Err(error) => o.error(error),
            }
            o.project_group_check_state(&v);
        });
        let weak = Rc::downgrade(owner);
        view.on_group_bulk_action(move |action, display| {
            let Some(o) = weak.upgrade() else {
                return;
            };
            let Some(v) = o.view.upgrade() else {
                return;
            };
            if o.closing.get()
                || v.get_section() != 5
                || v.get_collection_modal()
                || o.action.borrow().is_some()
                || o.source.borrow().is_some()
                || o.staging.borrow().is_some()
                || display.is_empty()
                || o.groups.borrow().display_key() != display.as_str()
            {
                return;
            }
            let Some(document) = o.field_document() else {
                return;
            };
            match o.groups.borrow_mut().prepare(action) {
                Ok(()) => o.fields.group_operation_proof.set(Some(document)),
                Err(error) => o.error(error),
            }
            o.project_group_check_state(&v);
        });
    }
    pub(super) fn project_group_check_state(&self, view: &MainWindow) {
        let groups = self.groups.borrow();
        let count = groups.displayed_checked();
        let total = groups.total();
        let key = groups.display_key();
        let ready = groups.input_ready() && !key.is_empty();
        let selecting = groups.selecting();
        let bulk = groups.can_prepare()
            && self.action.borrow().is_none()
            && self.source.borrow().is_none()
            && self.staging.borrow().is_none();
        let intended_all = groups.intended_all();
        let error = groups.error.clone();
        drop(groups);
        if key.is_empty() {
            self.fields.browser.borrow().invalidate_checks(selecting);
        }
        view.set_group_check_display(key.into());
        view.set_group_selection_ready(ready);
        view.set_group_selection_pending(selecting);
        view.set_group_checked_count(count.min(i32::MAX as u64) as i32);
        view.set_group_total_count(total.map_or(-1, |n| n.min(i32::MAX as u64) as i32));
        view.set_group_all_checked(
            intended_all.unwrap_or_else(|| total.is_some_and(|n| n > 0 && n == count)),
        );
        view.set_group_selection_partial(
            intended_all.is_none() && total.is_some_and(|n| count > 0 && count < n),
        );
        view.set_group_bulk_available(bulk);
        let browser = self.fields.browser.borrow();
        view.set_group_error(if browser.error.is_empty() {
            error.into()
        } else {
            browser.error.as_str().into()
        });
    }
    pub(super) fn observe_group_checks(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if self
            .action
            .borrow()
            .as_ref()
            .is_some_and(|a| a.groups_transferred)
        {
            self.groups.borrow_mut().handoff_finished();
        }
        let source = (!self.closing.get() && view.get_section() == 5 && snapshot.fields.ready())
            .then(|| {
                Some((
                    self.fields.field.get()?,
                    snapshot.fields.stamp?,
                    snapshot.fields.registry_document.clone()?,
                ))
            })
            .flatten();
        if let Some((field, registry, document)) = source {
            let identity = (field, registry, snapshot.database_generation);
            if let Some(proof) = snapshot.fields.action_proof() {
                self.groups.borrow_mut().reconcile_read_proof(proof);
            }
            if self.fields.group_identity.get() != Some(identity)
                || self.groups.borrow().needs_read_demand()
            {
                // Scope desire is a new intent here, rather than at its later next().
                let Some(proof) = snapshot.fields.action_proof() else {
                    return;
                };
                self.fields.group_identity.set(Some(identity));
                self.fields.group_scope_proof.set(Some(proof));
                self.fields.group_operation_proof.set(Some(proof));
                let serial = match snapshot.fields.document_sync {
                    kouphonic::application::FieldDocumentSync::Synced { serial } => serial,
                    _ => return,
                };
                if let Err(error) = self.groups.borrow_mut().desire_proved(
                    field,
                    registry,
                    document.clone(),
                    snapshot.database_generation,
                    proof,
                    serial,
                ) {
                    self.error(error);
                }
            } else if let (
                kouphonic::application::FieldDocumentSync::Synced { serial },
                Some(proof),
            ) = (
                snapshot.fields.document_sync,
                snapshot.fields.action_proof(),
            ) {
                let retained = {
                    let groups = self.groups.borrow();
                    groups.document_renewal_target()
                };
                if let Some((scope, old_ack, old_serial)) = retained
                    && (old_serial != serial || old_ack.as_ref() != document.as_ref())
                {
                    let result = self.groups.borrow_mut().renew_document(
                        group_checks::DocumentRenewal {
                            scope,
                            registry,
                            library: snapshot.database_generation,
                            old_ack,
                            new_ack: document.clone(),
                            sync_serial: serial,
                            proof,
                        },
                        snapshot,
                    );
                    if let Err(error) = result {
                        self.error(format!("Group document renewal was refused: {error:?}"));
                    }
                }
                // A scope Open already in flight retains its original wanted
                // document until its real reply; renew it at that progress edge.
            }
            if (self.fields.catalog.get().is_none()
                || self.groups.borrow().needs_catalog()
                || self.groups.borrow().catalog_deferred())
                && !self.fields.browser.borrow().loading
                && !self.fields.catalog_wanted.get()
            {
                self.request_current_group_checks_page(view);
            }
        } else {
            self.fields.group_identity.set(None);
            if self.closing.get() || view.get_closing() {
                self.groups.borrow_mut().leave();
            } else {
                self.groups.borrow_mut().suspend_view();
            }
            let group_picker = matches!(self.source.borrow().as_ref(), Some(Source::Groups { .. }));
            if group_picker {
                self.dismiss_source();
                if matches!(
                    self.dialog.borrow().as_ref(),
                    Some(Dialog::CapturedDestination(_))
                ) {
                    self.dialog.borrow_mut().take();
                    view.invoke_dismiss_playlist_dialog();
                }
            }
        }
        if self.groups.borrow().proof().is_none() {
            self.fields
                .browser
                .borrow()
                .invalidate_checks(self.groups.borrow().selecting());
        }
    }
    pub(super) fn advance_checked_groups(&self, view: &MainWindow) {
        if self.action.borrow().is_some() || self.source.borrow().is_some() || self.closing.get() {
            return;
        }
        let Some((capture, action)) = self.groups.borrow().prepared() else {
            return;
        };
        match action {
            0 | 3 => {
                let order = if action == 3 {
                    w::actions::TrackOrder::Shuffle {
                        seed: self.bump() ^ 0x9e3779b97f4a7c15,
                    }
                } else {
                    w::actions::TrackOrder::Stored
                };
                self.start_action(
                    Input::CapturedGroups { capture, order },
                    w::actions::Destination::Temporary,
                    PreparedDestination::Temporary,
                    None,
                    false,
                );
                if self.action.borrow().is_some() {
                    if let Err(error) = self.groups.borrow_mut().handoff(capture) {
                        self.error(error);
                    }
                } else {
                    self.groups.borrow_mut().dismiss_capture();
                }
            }
            1 => {
                *self.source.borrow_mut() = Some(Source::Groups { capture });
                view.set_queue_source_capture(format!("group-capture:{}", self.bump()).into());
                view.set_queue_anchor_x(24.0);
                view.set_queue_anchor_y(80.0);
                view.invoke_open_queue_popup(true);
            }
            2 => {
                *self.source.borrow_mut() = Some(Source::Groups { capture });
                self.destinations.borrow_mut().reset(None);
                self.open_dialog(Dialog::CapturedDestination(self.bump()));
            }
            _ => self.groups.borrow_mut().dismiss_capture(),
        }
    }
}

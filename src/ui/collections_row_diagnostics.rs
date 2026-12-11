//! Diagnostic-only views of existing owners. No admission, wake or reply consumer.
use super::super::row_input_diagnostics as d;
use super::*;
impl Coordinator {
    pub(super) fn row_diagnostic_context(&self) -> [u64; 5] {
        let action = self.action.borrow();
        let flags = u64::from(self.table.actions.borrow().reclaiming())
            | (u64::from(self.table.actions.borrow().pending()) << 1)
            | (u64::from(action.is_some()) << 2)
            | (u64::from(action.as_ref().is_some_and(|a| a.diagnostic_waiting_ack())) << 3)
            | (u64::from(self.keyboard_retirement.borrow().is_some()) << 4)
            | (u64::from(self.staging.borrow().is_some()) << 5)
            | (u64::from(self.deletion.borrow().busy()) << 6)
            | (u64::from(self.closing.get()) << 7)
            | (u64::from(self.selection.borrow().reclaiming()) << 8)
            | (u64::from(self.fatal_sql.get()) << 9)
            | (u64::from(self.source.borrow().is_some()) << 10)
            | (u64::from(self.groups.borrow().blocked().is_some()) << 11)
            | (u64::from(self.deletion.borrow().startup_ready()) << 12);
        let pending = self.pending.borrow();
        [
            flags,
            pending.len() as u64,
            pending
                .iter()
                .find(|p| p.client == Client::Table)
                .map_or(0, |p| p.local),
            u64::from(self.table.has_queued()),
            self.fields.stamp.get().map_or(0, |s| s.incarnation),
        ]
    }
    pub(super) fn row_diagnostic_install(owner: &Rc<Self>) {
        if let Some(trace) = &owner.table.diagnostics {
            let weak = Rc::downgrade(owner);
            trace.set_probe(Box::new(move || {
                weak.upgrade()
                    .map_or([0; 5], |owner| owner.row_diagnostic_context())
            }));
        }
    }
    pub(super) fn row_diagnostic_enqueue(
        &self,
        client: Client,
        mailbox: u64,
        route: Route,
        request: &w::Request,
    ) {
        if let (Some(t), Client::Table, Route::Table(local, _), w::Request::Selection(r)) =
            (&self.table.diagnostics, client, route, request)
        {
            d::request(t, local, r);
            t.record(42, [local, mailbox, 0, 0, 0]);
        }
    }
    pub(super) fn row_diagnostic_admission(
        &self,
        client: Client,
        local: u64,
        result: &Result<(), kouphonic::application::CollectionAdmissionError>,
    ) {
        if client != Client::Table {
            return;
        }
        if let Some(t) = &self.table.diagnostics {
            let code = match result {
                Ok(()) => 0,
                Err((kouphonic::application::CommandAdmission::Busy, _)) => 1,
                Err((kouphonic::application::CommandAdmission::Full, _)) => 2,
                Err((kouphonic::application::CommandAdmission::Closed, _)) => 3,
                Err((kouphonic::application::CommandAdmission::Invalid, _)) => 4,
                Err((kouphonic::application::CommandAdmission::Superseded, _)) => 5,
            };
            t.record(43, [local, code, 0, 0, 0]);
        }
    }
    pub(super) fn row_diagnostic_completion(
        &self,
        c: &kouphonic::application::CollectionCompletion,
    ) {
        if c.client != Client::Table {
            return;
        }
        if let Some(t) = &self.table.diagnostics {
            let policy = match c.policy {
                Some(kouphonic::collections::CollectionError::Stale) => 1,
                Some(kouphonic::collections::CollectionError::Busy) => 2,
                Some(_) => 3,
                None => 0,
            };
            t.record(
                44,
                [
                    c.local_ticket,
                    c.diagnostic_worker_request,
                    u64::from(c.result.is_err()),
                    policy,
                    u64::from(c.admission.is_some()),
                ],
            );
        }
    }
}

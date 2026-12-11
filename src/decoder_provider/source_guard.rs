//! Serial-worker source identity, authority and first-failure ownership.
//! Backends choose their existing check sequence; this is not a decoder adapter.
use super::*;

pub(super) struct SourceGuard<A: Authority> {
    segment: worker::Segment,
    cancel: transport::Cancellation,
    local_cancel: decode::Cancellation,
    authority: Rc<RefCell<A>>,
    diagnostic: Arc<Mutex<Option<Diagnostic>>>,
    terminal: bool,
}

impl<A: Authority> SourceGuard<A> {
    pub(super) fn new(
        segment: worker::Segment,
        cancel: transport::Cancellation,
        authority: Rc<RefCell<A>>,
        diagnostic: Arc<Mutex<Option<Diagnostic>>>,
    ) -> Self {
        Self::with_local_cancel(segment,cancel,decode::Cancellation::default(),authority,diagnostic)
    }
    pub(super) fn with_local_cancel(segment:worker::Segment,cancel:transport::Cancellation,
        local_cancel:decode::Cancellation,authority:Rc<RefCell<A>>,diagnostic:Arc<Mutex<Option<Diagnostic>>>)->Self {
        Self {
            segment,
            cancel,
            local_cancel,
            authority,
            diagnostic,
            terminal: false,
        }
    }

    pub(super) fn segment(&self) -> &worker::Segment {
        &self.segment
    }

    pub(super) fn local_cancel(&self) -> &decode::Cancellation {
        &self.local_cancel
    }

    pub(super) fn cancel_requested(&self) -> bool {
        self.cancel.is_requested()
    }

    /// A stale caller cannot poison or operate on the currently owned source.
    /// Preserve the fence-before-terminal ordering even after retirement.
    pub(super) fn check_fence(
        &self,
        fence: SourceFence,
    ) -> std::result::Result<(), transport::SourceFault> {
        if fence.identity != self.segment.identity
            || fence.decode_generation != self.segment.decode_generation
        {
            // This interface returns only the scalar fault. Formatting a
            // discarded diagnostic would allocate on every stale caller.
            return Err(transport::SourceFault::SourceChanged);
        }
        if self.terminal {
            return Err(transport::SourceFault::Internal);
        }
        Ok(())
    }

    pub(super) fn validate_authority(&self) -> Result<()> {
        validate_authority(&self.authority, &self.segment)
    }

    /// Relay only at the backend's existing relay points. Read callback checks
    /// that previously returned a consumer error remain separate at call sites.
    pub(super) fn check_cancel(&self, detail: &str) -> Result<()> {
        if self.cancel.is_requested() {
            self.local_cancel.request();
            return Err(failure(
                transport::SourceFault::Canceled,
                Cause::Canceled,
                detail,
            ));
        }
        Ok(())
    }

    /// Successful reconstruction/publication needs a cancellation recheck after
    /// authority returns. Earlier backend failures must never call this instead.
    pub(super) fn publication_check(&self, before: &str, after: &str) -> Result<()> {
        self.check_cancel(before)?;
        self.validate_authority()?;
        self.check_cancel(after)
    }

    pub(super) fn mark_terminal(&mut self) {
        self.terminal = true;
    }

    pub(super) fn fail(&mut self, error: Error) -> transport::SourceFault {
        self.mark_terminal();
        let mut diagnostic = self.diagnostic.lock().unwrap_or_else(|e| e.into_inner());
        if diagnostic.is_none() {
            *diagnostic = Some(error.diagnostic);
        }
        error.fault
    }
}

#[cfg(test)]
#[path = "../../dev/tests/audio_source_guard.rs"]
mod tests;

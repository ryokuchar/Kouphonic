//! Click-time maintenance intents. SQL owns desired state and durable coverage.
use crate::library_fields::FieldRegistry;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavedRegistryToken(pub u64);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingToken(pub u64);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetainedWorkToken(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryReadIntent {
    ApplyPending(PendingToken),
    ForceAll(SavedRegistryToken),
    RetryRemaining(RetainedWorkToken, SavedRegistryToken),
    Cancel(u64),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryReadPhase {
    #[default]
    Idle,
    Capturing,
    Reconciling,
    Reading,
    WaitingForRetirement,
    Interrupted,
    Complete,
}
#[derive(Clone, Debug, Default)]
pub struct LibraryReadView {
    pub saved_token: SavedRegistryToken,
    pub pending_token: PendingToken,
    pub retained_work_token: Option<RetainedWorkToken>,
    pub active_id: Option<u64>,
    pub phase: LibraryReadPhase,
    pub pending_fields: Option<u64>,
    /// Registrations awaiting Apply pending, independent of the retained cohort.
    pub pending_roots: u64,
    /// Unfinished active registrations, or retained registrations when idle.
    pub remaining_roots: u64,
    pub remaining_objects: u64,
    pub committed_progress: u64,
    pub error: Option<std::sync::Arc<str>>,
    /// Original terminal occurrence, separate from any successor's active view.
    pub terminal_failure: Option<(u64, std::sync::Arc<str>)>,
    pub retired: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct CapturedRead {
    pub operation_id: u64,
    pub registry: FieldRegistry,
    /// Immutable read scope, independent of the complete captured configuration.
    /// Retry reconstructs this subset from its retained cohort; restart never
    /// resumes an abandoned active request or changes the capture document.
    pub fields: Vec<crate::library_fields::FieldId>,
    pub force: bool,
    pub work_epoch: u64,
    pub registration_ceiling: i64,
}

impl super::Application {
    pub fn try_library_read(
        &self,
        intent: LibraryReadIntent,
    ) -> Result<(), super::CommandAdmission> {
        self.try_command(super::Command::LibraryRead(intent))
    }
}
impl super::Owner {
    pub(super) fn library_read_intent(&mut self, intent: LibraryReadIntent) {
        let cancel = matches!(intent, LibraryReadIntent::Cancel(_));
        if !cancel && (self.view.metadata.save_pending || !self.view.fields.ready()) {
            self.view.library_read.error =
                Some("Wait for saved fields to finish admission.".into());
            return;
        }
        let registry = match self.view.metadata.saved.registry() {
            Ok(r) => r,
            Err(error) => {
                self.view.library_read.error = Some(error.to_string().into());
                return;
            }
        };
        match self
            .library
            .try_library_read(intent, registry, self.view.playing)
        {
            Ok(_) => {
                self.view.library_read = self.library.library_read_view();
                self.view.library_read.error = None;
            }
            Err(error) => {
                self.view.library_read.error =
                    Some(format!("Library read rejected: {error:?}").into())
            }
        }
    }
}

//! Shared tracked-intent projection; a processed watermark retires the ticket.
use super::MainWindow;
use kouphonic::{
    application::{ApplicationSnapshot, ApplicationState, TransportTicket},
    playback::device::DeviceState,
};
use std::cell::RefCell;

pub(crate) fn project_play_availability(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    pending: bool,
) {
    let active = snapshot.playback.as_ref().is_some_and(|p| {
        matches!(
            p.state,
            DeviceState::Opening
                | DeviceState::Playing
                | DeviceState::Draining
                | DeviceState::Paused
        )
    });
    let available = if let Some(selected) = snapshot.queues.selected {
        (!snapshot.queues.busy || snapshot.queues.checkpoint_allows_play)
            && snapshot.queues.rows.iter().any(|row| {
                row.stamp.id == kouphonic::collections::CollectionId::Queue(selected)
                    && row.stamp.library_revision == snapshot.database_generation
                    && row.count.is_some_and(|count| count > 0)
            })
            && (active || !pending)
    } else {
        active || (snapshot.selected.is_some() && !pending)
    };
    view.set_can_play(snapshot.state == ApplicationState::Ready && available);
}

/// One newest admitted request; old publications cannot recapture its intent.
#[derive(Default)]
pub(crate) struct TransportIntent {
    pub(crate) pending: Option<(TransportTicket, bool)>,
    pub(crate) processed: u64,
}
pub(crate) fn present_transport_snapshot(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    intent: &RefCell<TransportIntent>,
) {
    let mut intent = intent.borrow_mut();
    if view.get_closing() {
        intent.pending = None;
        drop(intent);
        view.set_transport_stoppable(false);
        return;
    }
    if snapshot.transport_processed < intent.processed {
        return;
    }
    intent.processed = snapshot.transport_processed;
    if let Some((ticket, _)) = intent.pending {
        if !snapshot.transport_settled(ticket) {
            return;
        }
        intent.pending = None;
    }
    drop(intent);
    view.set_transport_stoppable(snapshot.transport_stoppable);
}

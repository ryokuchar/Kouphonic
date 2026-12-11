//! Final queue return after actual owner completion, outside native service.
//! Direct sessions and persistent-decoder tasks retain distinct public reports.
use super::{DecodeExit, Fault, Joined, OpenFailure, OutputExit, serial::Retirement, t};

pub(super) struct Finalized {
    decoder: Option<Fault>,
    source_cleanup: Option<t::Error>,
    output: Option<OpenFailure>,
    cursor: t::Cursor,
    submissions: t::Submissions,
    output_ack: bool,
    source_retired: bool,
    output_released: bool,
}

/// Call only after the decoder returned/unwound and the original output joined.
/// This does not assert that a persistent decoder thread has terminated.
pub(super) fn finalize(mut decoder: DecodeExit, mut output: OutputExit) -> Finalized {
    // Before the renderer is transferred, cancellation can drop one end of
    // the setup channel. Use the joined peer's actual result to distinguish
    // that missing message from a failure during initialization.
    if output.renderer.is_none()
        && let Some(failure) = &mut output.fault
    {
        match (&decoder.fault, &failure.primary) {
            (Some(Fault::Transport(t::Error::Canceled)), Fault::Disconnected) => {
                failure.primary = Fault::Transport(t::Error::Canceled);
            }
            (Some(Fault::Disconnected), Fault::Transport(t::Error::Canceled)) => {
                decoder.fault = Some(Fault::Transport(t::Error::Canceled));
            }
            _ => {}
        }
    }
    finish_source_return(&mut output);
    let output_released = output
        .fault
        .as_ref()
        .is_none_or(|f| f.cleanup.is_none() && f.close.is_none())
        && (output.renderer.is_none() || output.ack);
    // The last queue endpoint is destroyed here on the non-render owner, after
    // the original completion boundary and any in-flight source publication.
    #[cfg(feature="ordinary-owner-verification")]
    let observed_renderer=output.renderer.as_ref().map(|r|r.allocation_identity());
    #[cfg(feature="ordinary-owner-verification")]
    if let Some(pointer)=observed_renderer{crate::ordinary_owner_verification::before_renderer_drop(pointer);}
    drop(output.renderer);
    #[cfg(feature="ordinary-owner-verification")]
    if let Some(pointer)=observed_renderer{crate::ordinary_owner_verification::after_renderer_drop(pointer);}
    // Optional DSP failure can leave a published graph without progress Weak
    // witnesses. Its same original construction owner returns only now, after
    // decoder unwind/return, original output join and actual Renderer drop.
    drop(decoder.unbound_retirement);
    Finalized {
        decoder: decoder.fault,
        source_cleanup: decoder.cleanup,
        output: output.fault,
        cursor: output.cursor,
        submissions: output.submissions,
        output_ack: output.ack,
        source_retired: decoder.retired,
        output_released,
    }
}

fn finish_source_return(output: &mut OutputExit) {
    let safe = output.ack
        && output
            .fault
            .as_ref()
            .is_none_or(|f| f.cleanup.is_none() && f.close.is_none());
    if let Some(renderer) = &mut output.renderer
        && let Err(error) = renderer.finish_source_retirement(safe)
    {
        if let Some(fault) = output.fault.as_mut() {
            fault.cleanup.get_or_insert(error);
        } else {
            output.fault = Some(OpenFailure {
                primary: Fault::Transport(error),
                cleanup: Some(error),
                close: None,
            });
        }
    }
}

pub(super) fn reusable(
    decoder: &Option<Fault>,
    source_cleanup: &Option<t::Error>,
    output: &Option<OpenFailure>,
    source_retired: bool,
    output_released: bool,
) -> bool {
    output_released
        && source_retired
        && source_cleanup.is_none()
        && !matches!(decoder, Some(Fault::DecoderPanicked))
        && !matches!(
            output.as_ref().map(|f| &f.primary),
            Some(Fault::OutputPanicked)
        )
}

impl From<Finalized> for Joined {
    fn from(value: Finalized) -> Self {
        Self {
            decoder: value.decoder,
            source_cleanup: value.source_cleanup,
            output: value.output,
            cursor: value.cursor,
            submissions: value.submissions,
            output_ack: value.output_ack,
            source_retired: value.source_retired,
            output_released: value.output_released,
        }
    }
}

impl From<Finalized> for Retirement {
    fn from(value: Finalized) -> Self {
        Self {
            decoder: value.decoder,
            source_cleanup: value.source_cleanup,
            output: value.output,
            cursor: value.cursor,
            submissions: value.submissions,
            output_ack: value.output_ack,
            source_retired: value.source_retired,
            output_released: value.output_released,
        }
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/audio_retirement_assembly.rs"]
mod tests;

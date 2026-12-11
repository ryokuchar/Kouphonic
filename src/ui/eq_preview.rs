// GPL-3.0-only. Runs inside the existing canceled display worker, never on UI/render.
use super::eq_graph::{GraphError, Publication, RoundedResponse};
use kouphonic::processing::eq::{self as p, BandSpec, ProfileDspSpec};

pub fn prepare(
    mut publication: Publication,
    canceled: &impl Fn() -> bool,
    compiles: &mut u64,
) -> Result<Publication, GraphError> {
    if canceled() {
        return Err(GraphError::Canceled);
    }
    if publication.saved_or_draft.is_some()
        && (publication.intent.shape.enabled || publication.disabled_preview.is_some())
    {
        publication.validate()?;
        return if canceled() {
            Err(GraphError::Canceled)
        } else {
            Ok(publication)
        };
    }
    let intent = &publication.intent;
    let bands: Vec<_> = intent
        .shape
        .points
        .as_slice()
        .iter()
        .map(|point| BandSpec {
            id: point.id.get(),
            frequency_hz: point.frequency_hz.get(),
            gain_db: point.gain_db.get(),
            q: point.q.get(),
        })
        .collect();
    let mut compile = |enabled| {
        *compiles = compiles.saturating_add(1);
        let response = p::compile_response(
            ProfileDspSpec {
                enabled,
                bands: &bands,
                suppress_boosts: false,
            },
            intent.rate,
            intent.precision,
            canceled,
        )
        .map_err(|error| {
            if error == p::DspError::Canceled {
                GraphError::Canceled
            } else {
                GraphError::CoefficientsUnavailable(error)
            }
        })?;
        RoundedResponse::from_preview(&response)
    };
    if publication.saved_or_draft.is_none() {
        publication.saved_or_draft = Some(compile(intent.shape.enabled)?);
        publication.display_only = true;
    }
    if !intent.shape.enabled && publication.disabled_preview.is_none() {
        publication.disabled_preview = Some(compile(true)?);
        publication.display_only = true;
    }
    publication.validate()?;
    if canceled() {
        return Err(GraphError::Canceled);
    }
    Ok(publication)
}

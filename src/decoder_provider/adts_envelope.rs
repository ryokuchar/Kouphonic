//! Exact original raw/ID3-ADTS observation, shared with the native view parser.
use super::*;
pub(super) use checked::{Capture, Observation};
use decode::source_envelope as checked;

pub(super) fn error(error: checked::Error) -> Error {
    let (fault, cause) = match error.class() {
        checked::Class::Unsupported => (transport::SourceFault::Unsupported, Cause::Unsupported),
        checked::Class::Malformed => (transport::SourceFault::Malformed, Cause::Malformed),
        checked::Class::SourceChanged => (
            transport::SourceFault::SourceChanged,
            Cause::ConfigurationChanged,
        ),
    };
    failure(
        fault,
        cause,
        format_args!("Original ADTS source envelope: {error:?}"),
    )
}
pub(super) fn looks_adts(header: &[u8]) -> bool {
    header.len() >= 2 && header[0] == 0xff && header[1] & 0xf6 == 0xf0
}
pub(super) fn check(capture: &Capture) -> Result<()> {
    if let checked::State::Failed(fault) = capture.state() {
        Err(error(fault))
    } else {
        Ok(())
    }
}
pub(super) fn observation(capture: &Capture) -> Result<Observation> {
    // A successfully opened callback is already complete and cannot regress.
    // Clone only the fixed inline state; no second source/view or heap owner.
    let mut snapshot = *capture;
    snapshot.finish().map_err(error)
}

pub(super) fn pce_error(error: adts_pce_capture::Error) -> Error {
    use adts_pce_capture::Class;
    let (fault, cause) = match error.class() {
        Class::Unsupported => (transport::SourceFault::Unsupported, Cause::Unsupported),
        Class::Malformed => (transport::SourceFault::Malformed, Cause::Malformed),
        Class::ResourceLimit => (transport::SourceFault::ResourceLimit, Cause::Limit),
        Class::SourceChanged => (
            transport::SourceFault::SourceChanged,
            Cause::ConfigurationChanged,
        ),
    };
    failure(fault, cause, format_args!("Original ADTS PCE: {error:?}"))
}

/// Exact parser-requested prefix on the same verified original physical view.
/// Expected bytes do not establish native read coverage.
pub(super) fn acquire_pce(
    origin: Observation,
    mut read: impl FnMut(u64, &mut [u8]) -> Result<()>,
) -> Result<Option<adts_pce_capture::Expected>> {
    use adts_framing as grammar;
    use adts_pce_capture::Error as PceError;
    let header =
        grammar::header(origin.first_header()).map_err(|e| pce_error(PceError::Parse(e)))?;
    if !header.needs_pce() {
        return Ok(None);
    }
    let mut prefix = [0; grammar::MAX_PCE_BYTES];
    let mut used = 0;
    loop {
        match grammar::pce_prefix(header, &prefix[..used])
            .map_err(|e| pce_error(PceError::Parse(e)))?
        {
            grammar::PceRead::Complete(pce) => {
                return adts_pce_capture::Expected::new(origin, pce)
                    .map(Some)
                    .map_err(pce_error);
            }
            grammar::PceRead::Need(required) => {
                if required <= used || required > prefix.len() || required > header.length() - 7 {
                    return Err(pce_error(PceError::PhysicalExtent));
                }
                let physical = origin
                    .view()
                    .physical_range(7 + used as u64, required - used)
                    .map_err(|_| pce_error(PceError::PhysicalExtent))?;
                read(physical, &mut prefix[used..required])?;
                used = required;
            }
        }
    }
}

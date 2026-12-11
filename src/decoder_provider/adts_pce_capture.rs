//! Exact original leading PCE observation. No body copy, I/O or codec permit.
//! The parent supplies the exact shared/adopted ADTS parser as adts_framing.
use super::adts_framing as grammar;
use kouphonic_decoder_core::source_envelope::Observation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Parse(grammar::Error),
    WrongProfile,
    PhysicalExtent,
    ConflictingRead { physical_offset: u64 },
    Incomplete { covered: u16, required: u16 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Unsupported,
    Malformed,
    ResourceLimit,
    SourceChanged,
}
impl Error {
    pub(crate) fn class(self) -> Class {
        match self {
            Self::Parse(e) => match e.kind {
                grammar::Kind::Unsupported => Class::Unsupported,
                grammar::Kind::Invalid => Class::Malformed,
                grammar::Kind::Limit => Class::ResourceLimit,
            },
            Self::ConflictingRead { .. } | Self::Incomplete { .. } => Class::SourceChanged,
            _ => Class::Malformed,
        }
    }
}

/// Source-bound expectation only; parsing never seeds native read coverage.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Expected {
    pce: grammar::Pce,
    physical_start: u64,
    original_length: u64,
}
impl std::fmt::Debug for Expected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // PCE comments are opaque original bytes, not diagnostic/UI text.
        f.debug_struct("ExpectedPce")
            .field("physical_start", &self.physical_start)
            .field("encoded_bytes", &self.pce.encoded().len())
            .field("facts", &self.pce.facts())
            .finish()
    }
}
impl Expected {
    pub(crate) fn new(origin: Observation, pce: grammar::Pce) -> Result<Self, Error> {
        let header = grammar::header(origin.first_header()).map_err(Error::Parse)?;
        if !header.needs_pce() {
            return Err(Error::WrongProfile);
        }
        // Recheck the actual private parsed descriptor against this original
        // header. Equal channel/rate scalars alone never construct this value.
        match grammar::pce_prefix(header, pce.encoded()).map_err(Error::Parse)? {
            grammar::PceRead::Complete(checked) if checked == pce => (),
            _ => return Err(Error::PhysicalExtent),
        }
        let view = origin.view();
        view.physical_range(0, header.length())
            .map_err(|_| Error::PhysicalExtent)?;
        let physical_start = view
            .physical_range(7, pce.encoded().len())
            .map_err(|_| Error::PhysicalExtent)?;
        Ok(Self {
            pce,
            physical_start,
            original_length: view.original_length(),
        })
    }
    pub(crate) fn pce(&self) -> &grammar::Pce {
        &self.pce
    }
    #[cfg(test)]
    pub(crate) fn physical_start(self) -> u64 {
        self.physical_start
    }
    #[cfg(test)]
    pub(crate) fn original_length(self) -> u64 {
        self.original_length
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Capture {
    expected: Expected,
    coverage: [u64; grammar::MAX_PCE_BYTES.div_ceil(64)],
    fault: Option<Error>,
}
impl Capture {
    pub(crate) const fn new(expected: Expected) -> Self {
        Self {
            expected,
            coverage: [0; grammar::MAX_PCE_BYTES.div_ceil(64)],
            fault: None,
        }
    }
    pub(crate) fn check(&self) -> Result<(), Error> {
        self.fault.map_or(Ok(()), Err)
    }
    pub(crate) fn covered(&self) -> u16 {
        self.coverage
            .iter()
            .map(|word| word.count_ones() as u16)
            .sum()
    }
    pub(crate) fn complete(&self) -> bool {
        self.fault.is_none() && usize::from(self.covered()) == self.expected.pce.encoded().len()
    }
    /// After actual original-source completion, before ABI success. Repeated
    /// coverage still compares every intersecting byte, including after finish.
    pub(crate) fn observe(&mut self, physical_at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.check()?;
        let Some(end) = physical_at
            .checked_add(bytes.len() as u64)
            .filter(|end| *end <= self.expected.original_length)
        else {
            return self.fail(Error::PhysicalExtent);
        };
        let descriptor = self.expected.pce.encoded();
        let first = physical_at.max(self.expected.physical_start);
        let last = end.min(self.expected.physical_start + descriptor.len() as u64);
        // Prevalidate the complete callback intersection before changing its
        // coverage. Original unrelated I/O errors are handled before this call.
        for physical in first..last {
            let index = (physical - self.expected.physical_start) as usize;
            if bytes[(physical - physical_at) as usize] != descriptor[index] {
                return self.fail(Error::ConflictingRead {
                    physical_offset: physical,
                });
            }
        }
        for physical in first..last {
            let index = (physical - self.expected.physical_start) as usize;
            self.coverage[index / 64] |= 1u64 << (index % 64);
        }
        Ok(())
    }
    pub(crate) fn finish(&mut self) -> Result<Expected, Error> {
        self.check()?;
        if !self.complete() {
            return self.fail(Error::Incomplete {
                covered: self.covered(),
                required: self.expected.pce.encoded().len() as u16,
            });
        }
        Ok(self.expected)
    }
    /// A fresh native origin reconstruction must observe its own complete
    /// original descriptor. Earlier successful coverage is not a new receipt.
    #[cfg(any(test, feature="native-owner-hooks"))]
    pub(crate) fn begin_reconstruction(&mut self) -> Result<(), Error> {
        self.finish()?;
        self.coverage.fill(0);
        Ok(())
    }
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.fault.get_or_insert(error);
        Err(self.fault.unwrap())
    }
}

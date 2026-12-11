// SPDX-License-Identifier: GPL-3.0-only
//! Allocation-free original/ADTS logical-view and callback observation contract.
//! Codec/header acquisition and ADTS grammar remain with their current owners.
//! The native Io alone applies the logical-to-original offset translation.

#[path = "id3_acquisition.rs"]
mod id3_acquisition;
// Shared public contract; the native include does not construct pending values by type name.
#[allow(unused_imports)]
pub use id3_acquisition::PendingFooter;
pub use id3_acquisition::{
    Acquisition, Class, Error, Id3Envelope, SourceView, parse_header, verify_footer,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    RawAdts {
        original_length: u64,
        first_header: [u8; 7],
    },
    Id3Adts {
        envelope: Id3Envelope,
        first_header: [u8; 7],
    },
}

impl Observation {
    /// The existing ADTS parser must validate these seven bytes first. This
    /// owner binds exact original bytes; it does not duplicate AAC grammar.
    pub fn raw(first_header: &[u8], original_length: u64) -> Result<Self, Error> {
        let first_header = first_seven(first_header)?;
        if original_length < 7 {
            return Err(Error::PhysicalExtent);
        }
        Ok(Self::RawAdts {
            original_length,
            first_header,
        })
    }
    pub fn id3(envelope: Id3Envelope, first_header: &[u8]) -> Result<Self, Error> {
        let first_header = first_seven(first_header)?;
        envelope.view().physical_range(0, 7)?;
        Ok(Self::Id3Adts {
            envelope,
            first_header,
        })
    }
    pub const fn view(self) -> SourceView {
        match self {
            Self::RawAdts {
                original_length, ..
            } => SourceView::raw(original_length),
            Self::Id3Adts { envelope, .. } => envelope.view(),
        }
    }
    pub const fn first_header(self) -> [u8; 7] {
        match self {
            Self::RawAdts { first_header, .. } | Self::Id3Adts { first_header, .. } => first_header,
        }
    }
    const fn required(self) -> u32 {
        match self {
            Self::RawAdts { .. } => 0x7f,
            Self::Id3Adts { envelope, .. } => {
                if envelope.original_footer().is_some() {
                    0x7ffffff
                } else {
                    0x1ffff
                }
            }
        }
    }
    fn expected_byte(self, index: usize) -> Option<(u64, u8)> {
        match self {
            Self::RawAdts { first_header, .. } => {
                first_header.get(index).map(|byte| (index as u64, *byte))
            }
            Self::Id3Adts {
                envelope,
                first_header,
            } => {
                if index < 10 {
                    Some((index as u64, envelope.original_header()[index]))
                } else if let Some(footer) = envelope.original_footer() {
                    if index < 20 {
                        Some((
                            envelope.footer_offset().expect("verified footer")
                                + (index - 10) as u64,
                            footer[index - 10],
                        ))
                    } else {
                        first_header
                            .get(index - 20)
                            .map(|byte| (envelope.audio_start() + (index - 20) as u64, *byte))
                    }
                } else {
                    first_header
                        .get(index - 10)
                        .map(|byte| (envelope.audio_start() + (index - 10) as u64, *byte))
                }
            }
        }
    }
}

fn first_seven(header: &[u8]) -> Result<[u8; 7], Error> {
    header
        .get(..7)
        .ok_or(Error::ShortHeader {
            required: 7,
            actual: header.len(),
        })?
        .try_into()
        .map_err(|_| Error::ShortHeader {
            required: 7,
            actual: header.len(),
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    RawIncomplete {
        header_coverage: u8,
    },
    Id3Incomplete {
        envelope_coverage: u32,
        adts_coverage: u8,
    },
    Complete(Observation),
    Failed(Error),
}

/// Seed expected facts from the original host inspection, but begin with ZERO
/// native observation coverage. One fixed owner; no opaque body copy/hash.
#[derive(Clone, Copy, Debug)]
pub struct Capture {
    expected: Observation,
    seen: u32,
    fault: Option<Error>,
}

impl Capture {
    pub const fn new(expected: Observation) -> Self {
        Self {
            expected,
            seen: 0,
            fault: None,
        }
    }
    pub fn state(&self) -> State {
        if let Some(error) = self.fault {
            return State::Failed(error);
        }
        if self.seen == self.expected.required() {
            return State::Complete(self.expected);
        }
        match self.expected {
            Observation::RawAdts { .. } => State::RawIncomplete {
                header_coverage: self.seen as u8,
            },
            Observation::Id3Adts { envelope, .. } => {
                let width = if envelope.original_footer().is_some() {
                    20
                } else {
                    10
                };
                State::Id3Incomplete {
                    envelope_coverage: self.seen & ((1 << width) - 1),
                    adts_coverage: (self.seen >> width) as u8,
                }
            }
        }
    }
    /// Call AFTER physical acquisition but BEFORE reporting callback success.
    /// At most27 byte comparisons per callback, even for an opaque body span.
    pub fn observe(&mut self, physical_at: u64, bytes: &[u8]) -> Result<(), Error> {
        if let Some(error) = self.fault {
            return Err(error);
        }
        let end = physical_at.checked_add(bytes.len() as u64);
        if end.is_none_or(|end| end > self.expected.view().original_length()) {
            return self.fail(Error::PhysicalExtent);
        }
        let end = end.expect("checked read extent");
        for index in 0..27 {
            let Some((offset, expected)) = self.expected.expected_byte(index) else {
                break;
            };
            if (physical_at..end).contains(&offset) {
                if bytes[(offset - physical_at) as usize] != expected {
                    return self.fail(Error::ConflictingRead {
                        physical_offset: offset,
                    });
                }
                self.seen |= 1 << index;
            }
        }
        Ok(())
    }
    /// Final publication must fail sticky if acquisition left any required
    /// original/header byte unobserved. Merely querying state never poisons it.
    pub fn finish(&mut self) -> Result<Observation, Error> {
        match self.state() {
            State::Complete(observation) => Ok(observation),
            State::Failed(error) => Err(error),
            _ => self.fail(Error::IncompleteObservation {
                covered: self.seen,
                required: self.expected.required(),
            }),
        }
    }
    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.fault.get_or_insert(error);
        Err(self.fault.expect("first fault retained"))
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/support/decoder_id3_acquisition_20261102.rs"]
mod acquisition_tests;

#[cfg(test)]
#[path = "../../../dev/tests/decoder_id3_footer_capture_20261102.rs"]
mod footer_capture_tests;

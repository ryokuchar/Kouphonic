// SPDX-License-Identifier: GPL-3.0-only
//! Allocation-free ID3 prefix-envelope acquisition, independent of source I/O.
//!
//! A footer-bearing header grants only `PendingFooter`. Its checked footer
//! address is an acquisition request, not permission to publish an audio view.
//! Only `verify_footer` can complete that envelope. Neither function validates
//! the opaque metadata body, following codec, or appended-tag logical end.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    ShortHeader {
        required: usize,
        actual: usize,
    },
    BadMagic,
    UnsupportedVersion(u8),
    UnsupportedRevision(u8),
    UnsupportedSynchsafeSize,
    ReservedFlags,
    /// Retained for existing callers; the acquisition parser never emits it.
    UnsupportedFooter,
    ShortFooter {
        required: usize,
        actual: usize,
    },
    BadFooterMagic,
    FooterMismatch {
        byte_index: usize,
    },
    PhysicalExtent,
    ConflictingRead {
        physical_offset: u64,
    },
    IncompleteObservation {
        covered: u32,
        required: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Unsupported,
    Malformed,
    SourceChanged,
}

impl Error {
    /// Preserve the MP3 profile and source-observation error distinctions.
    pub const fn class(self) -> Class {
        match self {
            Self::UnsupportedVersion(_)
            | Self::UnsupportedRevision(_)
            | Self::UnsupportedSynchsafeSize
            | Self::UnsupportedFooter => Class::Unsupported,
            Self::ConflictingRead { .. } | Self::IncompleteObservation { .. } => {
                Class::SourceChanged
            }
            _ => Class::Malformed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acquisition {
    Verified(Id3Envelope),
    FooterRequired(PendingFooter),
}

/// Checked header facts awaiting a separately acquired footer. Private fields
/// prevent construction or conversion without the acquisition grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingFooter {
    original_header: [u8; 10],
    body_bytes: u32,
    footer_offset: u64,
    original_length: u64,
}

impl PendingFooter {
    pub const fn footer_offset(self) -> u64 {
        self.footer_offset
    }
    pub const fn required_bytes(self) -> usize {
        10
    }
    pub const fn original_header(self) -> [u8; 10] {
        self.original_header
    }
    pub const fn body_bytes(self) -> u32 {
        self.body_bytes
    }
    pub const fn original_length(self) -> u64 {
        self.original_length
    }
}

/// A verified envelope and coordinate mapping, not whole-body metadata proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id3Envelope {
    original_header: [u8; 10],
    original_footer: Option<[u8; 10]>,
    body_bytes: u32,
    audio_start: u64,
    original_length: u64,
}

impl Id3Envelope {
    pub const fn original_header(self) -> [u8; 10] {
        self.original_header
    }
    pub const fn original_footer(self) -> Option<[u8; 10]> {
        self.original_footer
    }
    pub const fn footer_offset(self) -> Option<u64> {
        match self.original_footer {
            Some(_) => self.audio_start.checked_sub(10),
            None => None,
        }
    }
    pub const fn body_bytes(self) -> u32 {
        self.body_bytes
    }
    pub const fn audio_start(self) -> u64 {
        self.audio_start
    }
    pub const fn original_length(self) -> u64 {
        self.original_length
    }
    pub const fn view(self) -> SourceView {
        SourceView {
            original_length: self.original_length,
            audio_start: self.audio_start,
        }
    }
}

/// Parse the first ten acquired bytes without reading or allocating. The caller
/// must classify short raw input before requesting ID3 acquisition. Extra slice
/// bytes are ignored; production readers should request the exact control span.
pub fn parse_header(header: &[u8], original_length: u64) -> Result<Acquisition, Error> {
    if header.len() < 10 {
        return Err(Error::ShortHeader {
            required: 10,
            actual: header.len(),
        });
    }
    if &header[..3] != b"ID3" {
        return Err(Error::BadMagic);
    }
    let allowed = match header[3] {
        2 => 0xc0,
        3 => 0xe0,
        4 => 0xf0,
        version => return Err(Error::UnsupportedVersion(version)),
    };
    // Each major's own section 3.1 promises backward-compatible revisions and
    // excludes FF: id3.org/id3v2-00, id3v2.3.0, id3v2.4.0-structure.
    if header[4] == 255 {
        return Err(Error::UnsupportedRevision(header[4]));
    }
    if header[6..10].iter().any(|byte| byte & 128 != 0) {
        return Err(Error::UnsupportedSynchsafeSize);
    }
    if header[5] & !allowed != 0 {
        return Err(Error::ReservedFlags);
    }
    // Four authenticated 7-bit groups fit exactly within u32 (28 bits).
    let body_bytes = header[6..10]
        .iter()
        .fold(0u32, |size, byte| (size << 7) | u32::from(*byte));
    let body_end = u64::from(body_bytes)
        .checked_add(10)
        .ok_or(Error::PhysicalExtent)?;
    let has_footer = header[3] == 4 && header[5] & 0x10 != 0;
    let envelope_end = body_end
        .checked_add(if has_footer { 10 } else { 0 })
        .ok_or(Error::PhysicalExtent)?;
    if envelope_end > original_length {
        return Err(Error::PhysicalExtent);
    }
    let mut original_header = [0; 10];
    original_header.copy_from_slice(&header[..10]);
    if has_footer {
        Ok(Acquisition::FooterRequired(PendingFooter {
            original_header,
            body_bytes,
            footer_offset: body_end,
            original_length,
        }))
    } else {
        Ok(Acquisition::Verified(Id3Envelope {
            original_header,
            original_footer: None,
            body_bytes,
            audio_start: envelope_end,
            original_length,
        }))
    }
}

/// Authenticate separately acquired footer bytes against the original header.
/// The caller owns their physical address/incarnation and real I/O result; a
/// failed read must retain its actual cause rather than become `ShortFooter`.
pub fn verify_footer(pending: PendingFooter, footer: &[u8]) -> Result<Id3Envelope, Error> {
    if footer.len() < 10 {
        return Err(Error::ShortFooter {
            required: 10,
            actual: footer.len(),
        });
    }
    if &footer[..3] != b"3DI" {
        return Err(Error::BadFooterMagic);
    }
    for (index, byte) in footer.iter().enumerate().take(10).skip(3) {
        if *byte != pending.original_header[index] {
            return Err(Error::FooterMismatch { byte_index: index });
        }
    }
    let audio_start = pending
        .footer_offset
        .checked_add(10)
        .filter(|end| *end <= pending.original_length)
        .ok_or(Error::PhysicalExtent)?;
    let mut original_footer = [0; 10];
    original_footer.copy_from_slice(&footer[..10]);
    Ok(Id3Envelope {
        original_header: pending.original_header,
        original_footer: Some(original_footer),
        body_bytes: pending.body_bytes,
        audio_start,
        original_length: pending.original_length,
    })
}

/// The single original/logical coordinate mapper re-exported by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceView {
    original_length: u64,
    audio_start: u64,
}

impl SourceView {
    pub const fn raw(original_length: u64) -> Self {
        Self {
            original_length,
            audio_start: 0,
        }
    }
    pub const fn original_length(self) -> u64 {
        self.original_length
    }
    pub const fn audio_start(self) -> u64 {
        self.audio_start
    }
    pub const fn logical_length(self) -> u64 {
        // Private constructors establish audio_start <= original_length.
        self.original_length - self.audio_start
    }
    /// Zero bytes at EOF is valid. A successful result uses original physical
    /// coordinates; no caller may apply audio_start for a second time.
    pub fn physical_range(self, logical: u64, count: usize) -> Result<u64, Error> {
        let count = u64::try_from(count).map_err(|_| Error::PhysicalExtent)?;
        if logical
            .checked_add(count)
            .is_none_or(|end| end > self.logical_length())
        {
            return Err(Error::PhysicalExtent);
        }
        self.audio_start
            .checked_add(logical)
            .ok_or(Error::PhysicalExtent)
    }
}

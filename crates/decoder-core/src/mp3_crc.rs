//! Bounded Layer III checksum arithmetic; physical framing remains caller-owned.
//!
//! A caller must acquire the complete physical frame and validate its grammar
//! before publication. This module checks only the CRC-covered prefix, does not
//! recognize metadata, and does not authenticate uncovered payload or frame loss.
// SPDX-License-Identifier: GPL-3.0-only
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MpegVersion {
    V1,
    V2,
    V25,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    Unprotected,
    Verified { checksum: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrcError {
    HeaderTooShort {
        actual: usize,
    },
    InvalidSync,
    InvalidVersionBits {
        bits: u8,
    },
    VersionMismatch {
        expected: MpegVersion,
        actual: MpegVersion,
    },
    NotLayerIII {
        bits: u8,
    },
    InvalidChannels {
        channels: u8,
    },
    ChannelsMismatch {
        expected: u8,
        actual: u8,
    },
    ProtectedRegionTooShort {
        required: usize,
        actual: usize,
    },
    MpegMismatch {
        transmitted: u16,
        computed: u16,
    },
    LameOffsetOutOfRange {
        offset: usize,
        maximum: usize,
    },
    LameRegionTooShort {
        required: usize,
        actual: usize,
    },
    LameMismatch {
        transmitted: u16,
        computed: u16,
    },
}

/// Maximum checksum-word offset for the bounded supported Xing/Info/LAME prefix.
/// The caller must locate and recognize the actual LAME extension independently.
pub const MAX_LAME_TAG_CRC_OFFSET: usize = 190;

/// Check this frame's MPEG error CRC, or report its unprotected header.
///
/// The caller's version and channel count must agree with the Layer III header,
/// even when protection is absent. Other framing/bitrate/rate rules are caller
/// responsibilities. For protected metadata the signature remains at `4 + S`;
/// the covered side information `[6, 6 + S)` includes its overlapping bytes.
/// A slice ending exactly at `6 + S` is sufficient here, not proof of a complete
/// physical frame. Matching transmitted zero words are valid.
pub fn validate_mpeg_crc(
    frame: &[u8],
    version: MpegVersion,
    channels: u8,
) -> Result<Protection, CrcError> {
    if frame.len() < 4 {
        return Err(CrcError::HeaderTooShort {
            actual: frame.len(),
        });
    }
    if frame[0] != 0xff || frame[1] & 0xe0 != 0xe0 {
        return Err(CrcError::InvalidSync);
    }
    let version_bits = (frame[1] >> 3) & 3;
    let actual_version = match version_bits {
        3 => MpegVersion::V1,
        2 => MpegVersion::V2,
        0 => MpegVersion::V25,
        bits => return Err(CrcError::InvalidVersionBits { bits }),
    };
    if actual_version != version {
        return Err(CrcError::VersionMismatch {
            expected: version,
            actual: actual_version,
        });
    }
    let layer_bits = (frame[1] >> 1) & 3;
    if layer_bits != 1 {
        return Err(CrcError::NotLayerIII { bits: layer_bits });
    }
    if channels != 1 && channels != 2 {
        return Err(CrcError::InvalidChannels { channels });
    }
    let actual_channels = if frame[3] >> 6 == 3 { 1 } else { 2 };
    if actual_channels != channels {
        return Err(CrcError::ChannelsMismatch {
            expected: channels,
            actual: actual_channels,
        });
    }
    if frame[1] & 1 != 0 {
        return Ok(Protection::Unprotected);
    }
    let side_bytes = match (version, channels) {
        (MpegVersion::V1, 1) => 17,
        (MpegVersion::V1, _) => 32,
        (_, 1) => 9,
        (_, _) => 17,
    };
    let required = 6 + side_bytes;
    if frame.len() < required {
        return Err(CrcError::ProtectedRegionTooShort {
            required,
            actual: frame.len(),
        });
    }
    let transmitted = u16::from_be_bytes([frame[4], frame[5]]);
    let mut computed = 0xffff;
    for &byte in frame[2..4].iter().chain(frame[6..required].iter()) {
        computed ^= u16::from(byte) << 8;
        for _ in 0..8 {
            computed = if computed & 0x8000 != 0 {
                (computed << 1) ^ 0x8005
            } else {
                computed << 1
            };
        }
    }
    if transmitted != computed {
        return Err(CrcError::MpegMismatch {
            transmitted,
            computed,
        });
    }
    Ok(Protection::Verified {
        checksum: transmitted,
    })
}

/// Check a separately located LAME tag CRC over the bounded frame prefix.
///
/// This reflected, initial-zero checksum is distinct from MPEG error protection.
/// The caller must recognize the tag and its optional fields before supplying the
/// actual word offset. This function does not infer metadata, trim or counts.
/// An empty prefix and matching zero word are arithmetically valid.
pub fn validate_lame_tag_crc(frame: &[u8], checksum_offset: usize) -> Result<u16, CrcError> {
    if checksum_offset > MAX_LAME_TAG_CRC_OFFSET {
        return Err(CrcError::LameOffsetOutOfRange {
            offset: checksum_offset,
            maximum: MAX_LAME_TAG_CRC_OFFSET,
        });
    }
    // The preceding fixed bound makes addition safe, including on 16-bit usize.
    let required = checksum_offset + 2;
    if frame.len() < required {
        return Err(CrcError::LameRegionTooShort {
            required,
            actual: frame.len(),
        });
    }
    let transmitted = u16::from_be_bytes([frame[checksum_offset], frame[checksum_offset + 1]]);
    let mut computed = 0u16;
    for &byte in &frame[..checksum_offset] {
        computed ^= u16::from(byte);
        for _ in 0..8 {
            computed = if computed & 1 != 0 {
                (computed >> 1) ^ 0xa001
            } else {
                computed >> 1
            };
        }
    }
    if transmitted != computed {
        return Err(CrcError::LameMismatch {
            transmitted,
            computed,
        });
    }
    Ok(transmitted)
}

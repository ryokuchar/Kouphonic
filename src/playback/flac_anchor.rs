//! Checked packet anchors, not a second audio decoder or a whole-track index.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Anchor {
    pub start: u64,
    pub samples: usize,
    pub variable: bool,
    pub header_bytes: usize,
}

pub(super) fn packet(
    bytes: &[u8],
    format: DecoderFormat,
    block: u16,
) -> Result<Anchor, DecoderError> {
    let anchor = header(bytes, format, block)?;
    unsafe {
        if sys::av_crc(
            sys::av_crc_get_table(sys::AVCRCId::AV_CRC_16_ANSI),
            0,
            bytes.as_ptr(),
            bytes.len(),
        ) != 0
        {
            return Err(DecoderError::Invalid("FLAC packet CRC16"));
        }
    }
    Ok(anchor)
}
pub(super) fn header(
    bytes: &[u8],
    format: DecoderFormat,
    block: u16,
) -> Result<Anchor, DecoderError> {
    let bad = || DecoderError::Invalid("FLAC packet source anchor");
    if bytes.len() < 8 || bytes[0] != 255 || bytes[1] & 254 != 248 || bytes[3] & 1 != 0 {
        return Err(bad());
    }
    let channel_code = bytes[3] >> 4;
    let channels = match channel_code {
        0..=7 => u16::from(channel_code) + 1,
        8..=10 => 2,
        _ => return Err(bad()),
    };
    let bits = match (bytes[3] >> 1) & 7 {
        0 => format.bits_per_sample,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return Err(bad()),
    };
    let mut cursor = 4;
    let first = bytes[cursor];
    cursor += 1;
    let count = first.leading_ones() as usize;
    let mut number = if count == 0 {
        u64::from(first)
    } else if (2..=7).contains(&count) {
        u64::from(first & (127 >> count))
    } else {
        return Err(bad());
    };
    if count != 0 {
        for _ in 1..count {
            let byte = *bytes.get(cursor).ok_or_else(bad)?;
            cursor += 1;
            if byte & 192 != 128 {
                return Err(bad());
            }
            number = (number << 6) | u64::from(byte & 63);
        }
        let minimum = [0, 0, 128, 2048, 65536, 2097152, 67108864, 2147483648][count];
        if number < minimum {
            return Err(bad());
        }
    }
    let mut take = |size: usize| -> Result<u32, DecoderError> {
        let data = bytes.get(cursor..cursor + size).ok_or_else(bad)?;
        cursor += size;
        Ok(data
            .iter()
            .fold(0, |value, byte| (value << 8) | u32::from(*byte)))
    };
    let samples = match bytes[2] >> 4 {
        0 => return Err(bad()),
        1 => 192,
        code @ 2..=5 => 576 << (code - 2),
        6 => take(1)? + 1,
        7 => take(2)? + 1,
        code => 256 << (code - 8),
    } as usize;
    let rate = match bytes[2] & 15 {
        0 => format.sample_rate,
        code @ 1..=11 => [
            0, 88200, 176400, 192000, 8000, 16000, 22050, 24000, 32000, 44100, 48000, 96000,
        ][code as usize],
        12 => take(1)? * 1000,
        13 => take(2)?,
        14 => take(2)? * 10,
        _ => return Err(bad()),
    };
    let variable = bytes[1] & 1 != 0;
    if number >= (1u64 << if variable { 36 } else { 31 })
        || channels != format.channels
        || bits != format.bits_per_sample
        || rate != format.sample_rate
        || samples > usize::from(block)
    {
        return Err(bad());
    }
    let start = if variable {
        number
    } else {
        number * u64::from(block)
    };
    let end = start.checked_add(samples as u64).ok_or_else(bad)?;
    if format.total_frames != 0
        && (end > format.total_frames
            || (!variable && end != format.total_frames && samples != usize::from(block)))
    {
        return Err(bad());
    }
    // Only a candidate until complete packet CRC16/native codec validation.
    unsafe {
        if cursor >= bytes.len()
            || sys::av_crc(
                sys::av_crc_get_table(sys::AVCRCId::AV_CRC_8_ATM),
                0,
                bytes.as_ptr(),
                cursor + 1,
            ) != 0
        {
            return Err(bad());
        }
    }
    Ok(Anchor {
        start,
        samples,
        variable,
        header_bytes: cursor + 1,
    })
}

// SPDX-License-Identifier: GPL-3.0-only
//! Generated-only carrier helpers agreed in ogg-continuation-leaf-r1/CONTRACT_ACK.md.
//! These finite witness limits do not change any production admission limit.
pub const MAX_WITNESS_BYTES: usize = 32 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WitnessError {
    Limit,
    Extent,
    Header,
    Crc,
    Sequence,
    Serial,
    Continuation,
    Eos,
}
pub fn crc(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    for byte in bytes {
        value ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            value = (value << 1)
                ^ if value & 0x8000_0000 != 0 {
                    0x04c1_1db7
                } else {
                    0
                };
        }
    }
    value
}
pub fn page(
    flags: u8,
    granule: u64,
    serial: u32,
    sequence: u32,
    laces: &[u8],
    payload: &[u8],
) -> Result<Vec<u8>, WitnessError> {
    if flags & !7 != 0 || laces.len() > 255 {
        return Err(WitnessError::Header);
    }
    let body = laces
        .iter()
        .try_fold(0usize, |n, v| n.checked_add(usize::from(*v)))
        .ok_or(WitnessError::Limit)?;
    if body != payload.len() {
        return Err(WitnessError::Extent);
    }
    let size = 27usize
        .checked_add(laces.len())
        .and_then(|n| n.checked_add(body))
        .ok_or(WitnessError::Limit)?;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"OggS\0");
    out.push(flags);
    out.extend_from_slice(&granule.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.push(laces.len() as u8);
    out.extend_from_slice(laces);
    out.extend_from_slice(payload);
    let value = crc(&out);
    out[22..26].copy_from_slice(&value.to_le_bytes());
    Ok(out)
}
pub fn reassemble(bytes: &[u8]) -> Result<Vec<Vec<u8>>, WitnessError> {
    if bytes.len() > MAX_WITNESS_BYTES {
        return Err(WitnessError::Limit);
    }
    let mut at = 0usize;
    let mut sequence = 0u32;
    let mut serial = None;
    let mut pending = Vec::new();
    let mut out = Vec::new();
    let mut eos = false;
    while at < bytes.len() {
        if eos {
            return Err(WitnessError::Eos);
        }
        let h = bytes
            .get(at..at.checked_add(27).ok_or(WitnessError::Limit)?)
            .ok_or(WitnessError::Extent)?;
        if &h[..5] != b"OggS\0" || h[5] & !7 != 0 {
            return Err(WitnessError::Header);
        }
        let lace_end = at
            .checked_add(27 + usize::from(h[26]))
            .ok_or(WitnessError::Limit)?;
        let laces = bytes.get(at + 27..lace_end).ok_or(WitnessError::Extent)?;
        let body = laces.iter().map(|v| usize::from(*v)).sum::<usize>();
        let end = lace_end.checked_add(body).ok_or(WitnessError::Limit)?;
        let p = bytes.get(at..end).ok_or(WitnessError::Extent)?;
        let mut check = p.to_vec();
        check[22..26].fill(0);
        if crc(&check) != u32::from_le_bytes(h[22..26].try_into().unwrap()) {
            return Err(WitnessError::Crc);
        }
        if u32::from_le_bytes(h[18..22].try_into().unwrap()) != sequence {
            return Err(WitnessError::Sequence);
        }
        sequence = sequence.checked_add(1).ok_or(WitnessError::Limit)?;
        let s = u32::from_le_bytes(h[14..18].try_into().unwrap());
        if serial.is_some_and(|v| v != s) {
            return Err(WitnessError::Serial);
        }
        if serial.is_none() {
            if h[5] != 2 {
                return Err(WitnessError::Header);
            }
            serial = Some(s)
        } else if h[5] & 2 != 0 {
            return Err(WitnessError::Header);
        }
        if !laces.is_empty() && (h[5] & 1 != 0) != !pending.is_empty() {
            return Err(WitnessError::Continuation);
        }
        let mut payload = lace_end;
        for len in laces {
            let next = payload
                .checked_add(usize::from(*len))
                .ok_or(WitnessError::Limit)?;
            pending.extend_from_slice(&bytes[payload..next]);
            payload = next;
            if *len < 255 {
                out.push(std::mem::take(&mut pending))
            }
        }
        eos = h[5] & 4 != 0;
        if eos && (!pending.is_empty() || end != bytes.len()) {
            return Err(WitnessError::Eos);
        }
        at = end;
    }
    if !eos || !pending.is_empty() {
        return Err(WitnessError::Eos);
    }
    Ok(out)
}

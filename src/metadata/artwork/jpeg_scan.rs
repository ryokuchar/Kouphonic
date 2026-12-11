//! Completeness gate for the already admitted baseline, single-scan JPEG subset.
//! Zune can return success after premature EOI. Require every DC/AC data unit,
//! declared MCU, restart boundary and final one-bit padding before pixel decode.
//! No IDCT, coefficient planes, generic JPEG/profile parser or heap allocation.
use super::*;

use super::jpeg_entropy::{Bits, Huffman};

fn consume_marker(bytes: &[u8], bits: &mut Bits<'_>, expected: u8) -> Result<(), LoadError> {
    let at = bits.boundary()?;
    if field(bytes, at, 1)? != [255] {
        return malformed();
    }
    loop {
        match field(bytes, at, 1)?[0] {
            255 => (),
            value if value == expected => return Ok(()),
            _ => return malformed(),
        }
    }
}

fn field<'a>(bytes: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], LoadError> {
    let end = at
        .checked_add(n)
        .filter(|v| *v <= bytes.len())
        .ok_or(LoadError::Terminal(Terminal::Malformed))?;
    let v = &bytes[*at..end];
    *at = end;
    Ok(v)
}
fn tables(bytes: &[u8], tables: &mut [Huffman; 8]) -> Result<(), LoadError> {
    let mut at = 0;
    while at < bytes.len() {
        let id = field(bytes, &mut at, 1)?[0];
        if id & 0xec != 0 {
            return malformed();
        }
        let counts: [u8; 16] = field(bytes, &mut at, 16)?.try_into().unwrap();
        let count: usize = counts.iter().map(|n| *n as usize).sum();
        if count == 0 || count > 256 {
            return malformed();
        }
        let values = field(bytes, &mut at, count)?;
        let mut first = 0u32;
        for (depth, count) in counts.iter().enumerate() {
            let limit = 1u32 << (depth + 1);
            // JPEG reserves the all-one code for entropy padding.
            if first + u32::from(*count) >= limit && *count != 0 {
                return malformed();
            }
            first = (first + u32::from(*count)) << 1;
        }
        if values.iter().any(|v| {
            if id < 16 {
                *v > 11
            } else {
                (v & 15) > 10 || (v & 15 == 0 && !matches!(*v, 0 | 0xf0))
            }
        }) {
            return malformed();
        }
        let t = &mut tables[(id & 3) as usize + if id & 16 != 0 { 4 } else { 0 }];
        t.set(counts, values);
    }
    Ok(())
}
fn block(bits: &mut Bits<'_>, dc: &Huffman, ac: &Huffman) -> Result<(), LoadError> {
    let size = dc.symbol(bits)?;
    bits.value(size)?;
    let mut coefficient = 1;
    while coefficient < 64 {
        let value = ac.symbol(bits)?;
        if value == 0 {
            return Ok(());
        }
        let run = (value >> 4) as usize;
        let size = value & 15;
        if size == 0 {
            if value != 0xf0 {
                return malformed();
            }
            coefficient += 16;
            if coefficient > 64 {
                return malformed();
            }
        } else {
            coefficient += run;
            if coefficient >= 64 {
                return malformed();
            }
            bits.value(size)?;
            coefficient += 1;
        }
    }
    Ok(())
}
pub(super) fn complete(bytes: &[u8], cancel: &AtomicBool) -> Result<(), LoadError> {
    let mut at = 2;
    let mut huffman: [Huffman; 8] = std::array::from_fn(|_| Huffman::default());
    let mut sampling = [0u8; 3];
    let mut selectors = [0u8; 3];
    let mut components = 0;
    let mut width = 0;
    let mut height = 0;
    let mut restart = 0;
    for _ in 0..4096 {
        canceled(cancel)?;
        let marker = field(bytes, &mut at, 2)?;
        if marker[0] != 255 {
            return malformed();
        }
        let n = u16::from_be_bytes(field(bytes, &mut at, 2)?.try_into().unwrap()) as usize;
        if n < 2 {
            return malformed();
        }
        let segment = field(bytes, &mut at, n - 2)?;
        match marker[1] {
            0xc4 => tables(segment, &mut huffman)?,
            0xc0 => {
                if segment.len() < 6 {
                    return malformed();
                }
                height = u16::from_be_bytes(segment[1..3].try_into().unwrap()) as usize;
                width = u16::from_be_bytes(segment[3..5].try_into().unwrap()) as usize;
                components = segment[5] as usize;
                if !matches!(components, 1 | 3) || segment.len() != 6 + 3 * components {
                    return malformed();
                }
                for (i, c) in segment[6..].as_chunks::<3>().0.iter().enumerate() {
                    sampling[i] = c[1];
                }
            }
            0xdd => {
                if segment.len() != 2 {
                    return malformed();
                }
                restart = u16::from_be_bytes(segment.try_into().unwrap()) as usize;
            }
            0xda => {
                if components == 0 || segment.len() != 4 + 2 * components {
                    return malformed();
                }
                for (i, c) in segment[1..1 + components * 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .enumerate()
                {
                    if c[1] & 0xcc != 0 {
                        return malformed();
                    }
                    selectors[i] = c[1];
                }
                let hmax = sampling[..components]
                    .iter()
                    .map(|v| usize::from(v >> 4))
                    .max()
                    .unwrap();
                let vmax = sampling[..components]
                    .iter()
                    .map(|v| usize::from(v & 15))
                    .max()
                    .unwrap();
                if hmax == 0 || vmax == 0 {
                    return malformed();
                }
                let mcus = if components == 1 {
                    width.div_ceil(8) * height.div_ceil(8)
                } else {
                    width.div_ceil(hmax * 8) * height.div_ceil(vmax * 8)
                };
                let entropy = &bytes[at..];
                let mut bits = Bits::new(entropy);
                let mut rst = 0;
                for mcu in 0..mcus {
                    if mcu & 255 == 0 {
                        canceled(cancel)?;
                    }
                    for c in 0..components {
                        let blocks = if components == 1 {
                            1
                        } else {
                            usize::from(sampling[c] >> 4) * usize::from(sampling[c] & 15)
                        };
                        for _ in 0..blocks {
                            block(
                                &mut bits,
                                &huffman[(selectors[c] >> 4) as usize],
                                &huffman[4 + (selectors[c] & 15) as usize],
                            )?;
                        }
                    }
                    if restart != 0 && (mcu + 1) % restart == 0 && mcu + 1 < mcus {
                        consume_marker(entropy, &mut bits, 0xd0 + rst)?;
                        rst = (rst + 1) & 7;
                    }
                }
                consume_marker(entropy, &mut bits, 0xd9)?;
                if *bits.boundary()? != entropy.len() {
                    return malformed();
                }
                return Ok(());
            }
            _ => (), // Other header kinds were checked by decode::jpeg.
        }
    }
    over()
}

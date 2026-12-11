//! Header-only integrity check on native-demuxed FLAC packets. This does not
//! locate frames, decode subframes, or replace native CRC/bitstream validation.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::INVALID;

#[derive(Default)]
pub struct Timeline {
    variable: Option<bool>,
    frames: u64,
    samples: u64,
    fixed_block: u32,
    short_final: bool,
}
impl Timeline {
    pub fn finish(&self, samples: u64) -> Result<(), Fault> {
        if self.frames == 0 || self.samples != samples {
            return Err(Fault::new(
                INVALID,
                "FLAC missing/incomplete frame timeline",
            ));
        }
        Ok(())
    }
    pub fn packet(&mut self, packet: &[u8]) -> Result<u32, Fault> {
        let (variable, number, block) = header(packet)?;
        if self.variable.is_some_and(|v| v != variable)
            || number != if variable { self.samples } else { self.frames }
            || self.short_final
        {
            return Err(Fault::new(INVALID, "FLAC frame numbering discontinuity"));
        }
        self.variable = Some(variable);
        if !variable {
            if self.frames == 0 {
                self.fixed_block = block;
            }
            if block > self.fixed_block {
                return Err(Fault::new(INVALID, "FLAC fixed block size changed"));
            }
            self.short_final = block < self.fixed_block;
        }
        self.samples = self
            .samples
            .checked_add(u64::from(block))
            .ok_or_else(|| Fault::new(INVALID, "FLAC sample number overflow"))?;
        self.frames += 1;
        Ok(block)
    }
}

fn header(p: &[u8]) -> Result<(bool, u64, u32), Fault> {
    let bad = || Fault::new(INVALID, "Invalid FLAC timeline header");
    if p.len() < 6 || p[0] != 255 || p[1] & 0xfe != 0xf8 || p[3] & 1 != 0 || p[3] >> 4 > 10 {
        return Err(bad());
    }
    let variable = p[1] & 1 != 0;
    let first = p[4];
    let count = if first < 128 {
        1
    } else {
        first.leading_ones() as usize
    };
    if count == 0 || count == 1 && first >= 128 || count > 7 || !variable && count > 6 {
        return Err(bad());
    }
    let mut number = if count == 1 {
        u64::from(first)
    } else {
        u64::from(first & (0x7f >> count))
    };
    let mut at = 5;
    for _ in 1..count {
        let byte = *p.get(at).ok_or_else(bad)?;
        if byte & 0xc0 != 0x80 {
            return Err(bad());
        }
        number = (number << 6) | u64::from(byte & 0x3f);
        at += 1;
    }
    let minimum = [0, 0, 128, 2048, 65536, 2097152, 67108864, 2147483648][count];
    if number < minimum || number >= (1u64 << if variable { 36 } else { 31 }) {
        return Err(bad());
    }
    let mut take = || -> Result<u32, Fault> {
        let b = *p.get(at).ok_or_else(bad)?;
        at += 1;
        Ok(u32::from(b))
    };
    let block = match p[2] >> 4 {
        0 => return Err(bad()),
        1 => 192,
        c @ 2..=5 => 576 << (c - 2),
        6 => take()? + 1,
        7 => (take()? << 8 | take()?) + 1,
        c => 256 << (c - 8),
    };
    match p[2] & 15 {
        12 => {
            take()?;
        }
        13 | 14 => {
            take()?;
            take()?;
        }
        15 => return Err(bad()),
        _ => {}
    }
    let mut crc = 0u8;
    for byte in &p[..at] {
        crc ^= byte;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 128 != 0 { 7 } else { 0 };
        }
    }
    if p.get(at) != Some(&crc) {
        return Err(bad());
    }
    Ok((variable, number, block))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(variable: bool, number: u64, block: u8) -> Vec<u8> {
        let mut p = vec![255, if variable { 249 } else { 248 }, 0x60, 8];
        if number < 128 {
            p.push(number as u8);
        } else {
            let count = (2..=7)
                .find(|c| number < 1u64 << if *c == 7 { 36 } else { 5 * c + 1 })
                .unwrap();
            let mut encoded = vec![0; count];
            let mut n = number;
            for i in (1..count).rev() {
                encoded[i] = 128 | (n & 63) as u8;
                n >>= 6;
            }
            encoded[0] = (255u8 << (8 - count)) | n as u8;
            p.extend(encoded);
        }
        p.push(block - 1);
        let mut crc = 0u8;
        for byte in &p {
            crc ^= byte;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc & 128 != 0 { 7 } else { 0 };
            }
        }
        p.push(crc);
        p
    }
    #[test]
    fn high_variable_sample_numbers_and_canonical_encoding() {
        for number in [
            127,
            128,
            2047,
            2048,
            65535,
            65536,
            2097151,
            2097152,
            67108863,
            67108864,
            2147483647,
            2147483648,
            (1u64 << 36) - 16,
        ] {
            let p = packet(true, number, 16);
            assert_eq!(header(&p).unwrap(), (true, number, 16));
            let mut timeline = Timeline {
                variable: Some(true),
                frames: 1,
                samples: number,
                ..Timeline::default()
            };
            assert_eq!(timeline.packet(&p).unwrap(), 16);
            assert!(Timeline::default().packet(&p).is_err());
        }
        let mut p = packet(true, 128, 16);
        p[5] = 0;
        assert!(header(&p).is_err());
        assert!(Timeline::default().finish(0).is_err());
    }
}

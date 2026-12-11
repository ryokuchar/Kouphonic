//! Bounded original LC ASC prefix, explicit known positions; no allocations.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::{INVALID, LIMIT, UNSUPPORTED};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub rate: u32,
    pub channels: u32,
    pub mask: u64,
    pub frame_samples: u32,
    pub configuration: u8,
    prefix: [u8; 8],
    prefix_bytes: u8,
}
/// Matched AVCodecInternal::skip_samples is signed int despite the wire u32.
/// Larger legal source coordinates require another positioning strategy.
pub fn initial_skip(frames: u64) -> Result<u32, Fault> {
    i32::try_from(frames)
        .map(|n| n as u32)
        .map_err(|_| Fault::new(LIMIT, "AAC native signed skip extent"))
}
pub fn parse(bytes: &[u8]) -> Result<Configuration, Fault> {
    let mut at = 0usize;
    let mut get = |count: usize| -> Result<u32, Fault> {
        if at
            .checked_add(count)
            .is_none_or(|end| end > bytes.len().saturating_mul(8))
        {
            return Err(Fault::new(INVALID, "AAC short original configuration"));
        }
        let mut v = 0;
        for _ in 0..count {
            v = (v << 1) | u32::from((bytes[at / 8] >> (7 - at % 8)) & 1);
            at += 1;
        }
        Ok(v)
    };
    if get(5)? != 2 {
        return Err(Fault::new(UNSUPPORTED, "AAC standalone LC object type"));
    }
    let index = get(4)?;
    let rate = match index {
        0..=12 => [
            96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
        ][index as usize],
        15 => get(24)?,
        _ => return Err(Fault::new(INVALID, "AAC reserved sampling index")),
    };
    if rate == 0 {
        return Err(Fault::new(INVALID, "AAC zero explicit rate"));
    }
    let configuration = get(4)? as u8;
    let (channels, mask) = match configuration {
        1 => (1, 4),
        2 => (2, 3),
        3 => (3, 7),
        4 => (4, 0x107),
        5 => (5, 0x37),
        6 => (6, 0x3f),
        // ISO cfg7 is wide-back. Selected decoder strict mode disables its
        // documented legacy7.1 heuristic; this is not a count-based layout.
        7 => (8, 0xff),
        11 => (7, 0x13f),
        12 => (8, 0x63f),
        14 => (8, 0x503f),
        0 => return Err(Fault::new(UNSUPPORTED, "AAC PCE original configuration")),
        13 => {
            return Err(Fault::new(
                UNSUPPORTED,
                "AAC24-role configuration outside source catalog",
            ));
        }
        _ => return Err(Fault::new(INVALID, "AAC reserved channel configuration")),
    };
    let frame_samples = if get(1)? != 0 { 960 } else { 1024 };
    if get(1)? != 0 {
        get(14)?;
    }
    let extension = get(1)?;
    if extension != 0 {
        get(1)?;
    } // LC extensionFlag3, interpreted by sole native codec.
    let used = at.div_ceil(8);
    let mut prefix = [0; 8];
    if used > prefix.len() {
        return Err(Fault::new(INVALID, "AAC configuration prefix extent"));
    }
    prefix[..used].copy_from_slice(&bytes[..used]);
    Ok(Configuration {
        rate,
        channels,
        mask,
        frame_samples,
        configuration,
        prefix,
        prefix_bytes: used as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn asc(aot: u16, index: u16, cfg: u16, flags: u16) -> [u8; 2] {
        ((aot << 11) | (index << 7) | (cfg << 3) | flags).to_be_bytes()
    }
    #[test]
    fn d77_asc_known_roles_rates_frame_grid_and_reserved_profiles() {
        let known = [
            (1, 1, 4),
            (2, 2, 3),
            (3, 3, 7),
            (4, 4, 0x107),
            (5, 5, 0x37),
            (6, 6, 0x3f),
            (7, 8, 0xff),
            (11, 7, 0x13f),
            (12, 8, 0x63f),
            (14, 8, 0x503f),
        ];
        for (cfg, ch, mask) in known {
            for index in 0..13 {
                for flags in [0, 4] {
                    let c = parse(&asc(2, index, cfg, flags)).unwrap();
                    assert_eq!(
                        (c.channels, c.mask, c.frame_samples),
                        (ch, mask, if flags == 0 { 1024 } else { 960 })
                    );
                    assert_eq!(c.mask.count_ones(), c.channels);
                }
            }
        }
        for cfg in [8, 9, 10, 15] {
            assert_eq!(parse(&asc(2, 3, cfg, 0)).unwrap_err().status, INVALID);
        }
        for cfg in [0, 13] {
            assert_eq!(parse(&asc(2, 3, cfg, 0)).unwrap_err().status, UNSUPPORTED);
        }
        for aot in [1, 3, 5, 29, 31] {
            assert_eq!(parse(&asc(aot, 3, 2, 0)).unwrap_err().status, UNSUPPORTED);
        }
        for index in [13, 14] {
            assert_eq!(parse(&asc(2, index, 2, 0)).unwrap_err().status, INVALID);
        }
        for n in 0..2 {
            assert_eq!(parse(&asc(2, 3, 2, 0)[..n]).unwrap_err().status, INVALID);
        }
        assert_eq!(parse(&asc(2, 3, 2, 2)).unwrap_err().status, INVALID); // absent core-delay14
        assert_eq!(parse(&asc(2, 3, 2, 1)).unwrap_err().status, INVALID); // absent extensionFlag3
        assert_eq!(initial_skip(i32::MAX as u64).unwrap(), i32::MAX as u32);
        assert_eq!(initial_skip(i32::MAX as u64 + 1).unwrap_err().status, LIMIT);
        assert_eq!(initial_skip(u64::MAX).unwrap_err().status, LIMIT);
        let mut bits = Vec::<u8>::new();
        for (value, n) in [(2u32, 5), (15, 4), (7350, 24), (2, 4), (0, 3)] {
            for i in (0..n).rev() {
                bits.push(((value >> i) & 1) as u8);
            }
        }
        let mut bytes = vec![0; bits.len().div_ceil(8)];
        for (i, b) in bits.iter().enumerate() {
            bytes[i / 8] |= b << (7 - i % 8);
        }
        assert_eq!(parse(&bytes).unwrap().rate, 7350);
        bytes[1..4].fill(0);
        bytes[4] &= 0x7f;
        assert_eq!(parse(&bytes).unwrap_err().status, INVALID);
    }
}

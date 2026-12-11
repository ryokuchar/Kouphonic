// SPDX-License-Identifier: GPL-3.0-only
//! Deterministic PCM carriers and their mathematical samples for decoder controls.

pub(super) fn chunk(kind: &[u8; 4], bytes: &[u8], little: bool) -> Vec<u8> {
    let mut out = kind.to_vec();
    let size = bytes.len() as u32;
    out.extend(if little {
        size.to_le_bytes()
    } else {
        size.to_be_bytes()
    });
    out.extend(bytes);
    if bytes.len() & 1 != 0 {
        out.push(0);
    }
    out
}

pub(super) fn aiff(
    payload: &[u8],
    bits: u16,
    channels: u16,
    frames: u32,
    tag: Option<&[u8; 4]>,
) -> Vec<u8> {
    let mut comm = channels.to_be_bytes().to_vec();
    comm.extend(frames.to_be_bytes());
    comm.extend(bits.to_be_bytes());
    comm.extend([0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]); // Exact 48000 in extended80.
    if let Some(tag) = tag {
        comm.extend(tag);
        comm.extend([0, 0]);
    }
    let mut body = if tag.is_some() {
        b"AIFC".to_vec()
    } else {
        b"AIFF".to_vec()
    };
    if tag.is_some() {
        body.extend(chunk(b"FVER", &[0xa2, 0x80, 0x51, 0x40], false));
    }
    body.extend(chunk(b"COMM", &comm, false));
    let mut sound = vec![0; 8];
    sound.extend(payload);
    body.extend(chunk(b"SSND", &sound, false));
    let mut out = b"FORM".to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

pub(super) fn integers(bits: u16, frames: usize, channels: usize) -> Vec<i32> {
    let midpoint = 1i64 << (bits - 1);
    (0..frames * channels)
        .map(|n| {
            let value = match n % 11 {
                0 => -midpoint,
                1 => midpoint - 1,
                2 => 0,
                3 => (midpoint - 1).min(1),
                4 => -1,
                _ => {
                    ((n as i64 * 636413 + (n % channels) as i64 * 19391) & (2 * midpoint - 1))
                        - midpoint
                }
            };
            (value * (1i64 << (32 - bits))) as i32
        })
        .collect()
}

pub(super) fn integer_bytes(
    original: &[i32],
    stored: u16,
    valid: u16,
    little: bool,
    unsigned: bool,
    padding: bool,
) -> Vec<u8> {
    original
        .iter()
        .flat_map(|&value| {
            let mut word = (value as u32) >> (32 - stored);
            if unsigned {
                word ^= 128;
            }
            if padding {
                word |= (1u32 << (stored - valid)) - 1;
            }
            let bytes = if little {
                word.to_le_bytes()
            } else {
                word.to_be_bytes()
            };
            if little {
                bytes[..usize::from(stored / 8)].to_vec()
            } else {
                bytes[4 - usize::from(stored / 8)..].to_vec()
            }
        })
        .collect()
}

pub(super) fn ieee(bits: u16, n: usize) -> f64 {
    if bits == 32 {
        let words = [
            0u32, 0x80000000, 1, 0x80000001, 0x3f800001, 0xbf800001, 0x40000001, 0x7f7fffff,
            0xff7fffff, 0x00800000, 0x3eaaaaab,
        ];
        f64::from(f32::from_bits(words[n % words.len()]))
    } else {
        let words = [
            0u64,
            0x8000000000000000,
            1,
            0x8000000000000001,
            0x3ff0000000000001,
            0xbff0000000000001,
            0x4000000000000001,
            0x7fefffffffffffff,
            0xffefffffffffffff,
            0x0010000000000000,
            0x3fd5555555555555,
        ];
        f64::from_bits(words[n % words.len()])
    }
}

pub(super) fn float_bytes(original: &[f64], bits: u16, little: bool) -> Vec<u8> {
    original
        .iter()
        .flat_map(|&v| {
            if bits == 32 {
                if little {
                    (v as f32).to_le_bytes().to_vec()
                } else {
                    (v as f32).to_be_bytes().to_vec()
                }
            } else if little {
                v.to_le_bytes().to_vec()
            } else {
                v.to_be_bytes().to_vec()
            }
        })
        .collect()
}

pub(super) const ALIAS_CASES: [(&[u8; 4], u16); 9] = [
    (b"NONE", 16),
    (b"sowt", 16),
    (b"sowt", 32),
    (b"twos", 20),
    (b"raw ", 8),
    (b"in24", 24),
    (b"in32", 32),
    (b"fl32", 32),
    (b"fl64", 64),
];

pub(super) enum ExpectedSamples {
    Integer(Vec<i32>),
    Float(Vec<f64>),
}

pub(super) fn alias_case(tag: &[u8; 4], bits: u16, channels: usize) -> (Vec<u8>, ExpectedSamples) {
    let frames = 531;
    let (payload, expected) = match tag {
        b"fl32" | b"fl64" => {
            let expected: Vec<_> = (0..frames * channels).map(|i| ieee(bits, i)).collect();
            (
                float_bytes(&expected, bits, false),
                ExpectedSamples::Float(expected),
            )
        }
        _ => {
            let expected = integers(bits, frames, channels);
            let payload = integer_bytes(
                &expected,
                bits.div_ceil(8) * 8,
                bits,
                tag == b"sowt",
                tag == b"raw ",
                false,
            );
            (payload, ExpectedSamples::Integer(expected))
        }
    };
    (
        aiff(&payload, bits, channels as u16, frames as u32, Some(tag)),
        expected,
    )
}

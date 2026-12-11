//! Incremental FLAC STREAMINFO MD5 at the original integer PCM boundary.
//! Library-owned opaque hash state and generation ticket; no new codec or rescan.
use crate::decode::Fault;
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::*;
pub struct Integrity {
    context: Option<crate::md5_root::Md5Root>,
    expected: [u8; 16],
    bits: u32,
    pub status: u32,
    samples: u64,
}
unsafe impl Send for Integrity {}
impl Integrity {
    pub(crate) fn matches_streaminfo(&self, expected: [u8; 16], bits: u32) -> bool {
        self.expected == expected && self.bits == bits
    }
    #[cfg(test)]
    pub fn new(expected: [u8; 16], bits: u32) -> Result<Self, Fault> {
        Self::with_owner(expected, bits, crate::backing::Owner::fresh_test())
    }
    pub fn with_owner(
        expected: [u8; 16],
        bits: u32,
        owner: crate::backing::Owner,
    ) -> Result<Self, Fault> {
        if !(4..=32).contains(&bits) {
            return Err(Fault::new(UNSUPPORTED, "FLAC valid-bit width"));
        }
        let mut result = Self {
            context: None,
            expected,
            bits,
            status: INTEGRITY_ABSENT,
            samples: 0,
        };
        if expected != [0; 16] {
            result.context = Some(crate::md5_root::Md5Root::new(owner)?);
            result.status = INTEGRITY_INCOMPLETE;
        }
        Ok(result)
    }
    pub fn abandon(&mut self) -> Result<(), Fault> {
        if self.status != INTEGRITY_ABSENT {
            self.status = INTEGRITY_INCOMPLETE;
        }
        if let Some(context) = self.context.take() {
            context.release()?;
        }
        Ok(())
    }
    /// Interleaved stream order, left-aligned signed I32 from native S16/S32.
    /// Right shift recovers valid signed width; ceil(bits/8) little-endian bytes
    /// retain sign extension in the top partial byte, including 4/12/20-bit PCM.
    pub fn update(&mut self, values: impl Iterator<Item = i32>) -> Result<(), Fault> {
        let Some(context) = self.context.as_ref().map(|c| c.as_ptr()) else {
            return Ok(());
        };
        let mut scratch = [0u8; 4096];
        let mut used = 0;
        let bytes = self.bits.div_ceil(8) as usize;
        for value in values {
            if self.bits < 32 && value & ((1u32 << (32 - self.bits)) - 1) as i32 != 0 {
                return Err(Fault::new(INVALID, "FLAC native valid-bit alignment"));
            }
            let canonical = (value >> (32 - self.bits)).to_le_bytes();
            if used + bytes > scratch.len() {
                unsafe {
                    sys::av_md5_update(context, scratch.as_ptr(), used);
                }
                used = 0;
            }
            scratch[used..used + bytes].copy_from_slice(&canonical[..bytes]);
            used += bytes;
            self.samples = self
                .samples
                .checked_add(1)
                .ok_or_else(|| Fault::new(LIMIT, "MD5 sample count"))?;
        }
        if used > 0 {
            unsafe {
                sys::av_md5_update(context, scratch.as_ptr(), used);
            }
        }
        Ok(())
    }
    pub fn finish(&mut self, frames: u64, channels: u32) -> Result<(), Fault> {
        let Some(context) = self.context.as_ref().map(|c| c.as_ptr()) else {
            return Ok(());
        };
        if frames.checked_mul(u64::from(channels)) != Some(self.samples) {
            return Err(Fault::new(INTERNAL, "MD5 contiguous sample count"));
        }
        let mut actual = [0u8; 16];
        unsafe {
            sys::av_md5_final(context, actual.as_mut_ptr());
        }
        let released = self.context.take().unwrap().release();
        if actual != self.expected {
            self.status = INTEGRITY_MISMATCH;
            return Err(Fault::new(INVALID, "FLAC STREAMINFO MD5 mismatch"));
        }
        released?;
        self.status = INTEGRITY_VERIFIED;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_widths_chunks_absence_mismatch_and_abandon() {
        // Digests computed independently with Python hashlib over signed,
        // right-justified little-endian ceil(width/8) PCM (retained evidence).
        for (bits, digest) in [
            (
                4,
                [
                    71, 89, 108, 42, 25, 11, 253, 23, 175, 131, 224, 252, 183, 169, 147, 89,
                ],
            ),
            (
                7,
                [
                    94, 23, 3, 61, 235, 241, 9, 138, 94, 22, 30, 223, 97, 143, 177, 71,
                ],
            ),
            (
                8,
                [
                    139, 221, 177, 80, 44, 115, 219, 109, 67, 100, 34, 21, 179, 223, 144, 166,
                ],
            ),
            (
                12,
                [
                    186, 5, 168, 129, 214, 144, 142, 167, 39, 164, 195, 56, 60, 142, 67, 253,
                ],
            ),
            (
                16,
                [
                    165, 5, 3, 84, 130, 94, 22, 161, 227, 106, 103, 200, 81, 133, 47, 156,
                ],
            ),
            (
                20,
                [
                    190, 95, 14, 224, 102, 111, 88, 59, 185, 25, 78, 201, 70, 84, 197, 220,
                ],
            ),
            (
                24,
                [
                    80, 190, 52, 80, 177, 241, 83, 208, 76, 125, 139, 128, 184, 69, 240, 177,
                ],
            ),
            (
                32,
                [
                    200, 2, 204, 89, 190, 176, 176, 27, 208, 213, 69, 122, 153, 208, 68, 217,
                ],
            ),
        ] {
            let expected: [u8; 16] = digest;
            let mut hash = Integrity::new(expected, bits).ok().unwrap();
            let values: Vec<i32> = (0..2053)
                .map(|n| {
                    let x = (n as u32).wrapping_mul(1664525).wrapping_add(0x9386a5d7) as i32;
                    (x >> (32 - bits)) << (32 - bits)
                })
                .collect();
            for chunk in values.chunks(73) {
                hash.update(chunk.iter().copied()).ok().unwrap();
            }
            hash.finish(2053, 1).ok().unwrap();
            assert_eq!(hash.status, INTEGRITY_VERIFIED);
            let mut bad = Integrity::new([1; 16], bits).ok().unwrap();
            bad.update(values.iter().copied()).ok().unwrap();
            assert_eq!(bad.finish(2053, 1).err().unwrap().status, INVALID);
            assert_eq!(bad.status, INTEGRITY_MISMATCH);
            let mut partial = Integrity::new(expected, bits).ok().unwrap();
            partial.update(values[..1].iter().copied()).ok().unwrap();
            partial.abandon().ok().unwrap();
            partial.finish(2053, 1).ok().unwrap();
            assert_eq!(partial.status, INTEGRITY_INCOMPLETE);
            let mut absent = Integrity::new([0; 16], bits).ok().unwrap();
            absent.update(values.iter().copied()).ok().unwrap();
            absent.finish(2053, 1).ok().unwrap();
            assert_eq!(absent.status, INTEGRITY_ABSENT);
        }
    }
}

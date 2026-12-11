//! Physical FLAC frame lengths, without sample reconstruction or sync search.
//!
//! The caller supplies a CRC8-checked header at a proven physical boundary.
//! Each subframe's grammar determines its exact bit length. Payload bytes are
//! never interpreted as frame headers. Predictor arithmetic and channel/sample
//! reconstruction remain in FFmpeg. All traversal is packet-byte bounded.
//! The caller hashes every consumed byte, including bulk payload traversal,
//! and checks CRC16 at the returned exact end. Prefix payload is fully read.
use super::*;

pub(super) trait EncodedRead {
    fn byte(&mut self) -> Result<u8, DecoderError>;
    /// Consume and checksum actual bytes; never seek over unread payload.
    fn skip_bytes(&mut self, count: usize) -> Result<(), DecoderError>;
    /// Bounded look-ahead in the existing byte window, without consumption.
    fn peek_word(&mut self) -> Result<(u64, u32), DecoderError>;
}

struct Bits<F> {
    next: F,
    bytes: usize,
    value: u8,
    left: u32,
}
impl<F: EncodedRead> Bits<F> {
    #[inline(always)]
    fn byte(&mut self) -> Result<u8, DecoderError> {
        if self.bytes == MAX_PACKET_BYTES {
            return Err(DecoderError::Limit("FLAC physical frame bytes"));
        }
        let value = self.next.byte()?;
        self.bytes += 1;
        Ok(value)
    }
    #[inline(always)]
    fn take(&mut self, mut count: u32) -> Result<u32, DecoderError> {
        let mut value = 0;
        while count != 0 {
            if self.left == 0 {
                self.value = self.byte()?;
                self.left = 8;
            }
            let amount = count.min(self.left);
            value = (value << amount) | u32::from(self.value >> (8 - amount));
            self.value = self.value.wrapping_shl(amount);
            self.left -= amount;
            count -= amount;
        }
        Ok(value)
    }
    #[inline(always)]
    fn skip(&mut self, mut count: usize) -> Result<(), DecoderError> {
        let amount = count.min(self.left as usize);
        self.value = self.value.wrapping_shl(amount as u32);
        self.left -= amount as u32;
        count -= amount;
        let whole = count / 8;
        if whole > MAX_PACKET_BYTES - self.bytes {
            return Err(DecoderError::Limit("FLAC physical frame bytes"));
        }
        self.next.skip_bytes(whole)?;
        self.bytes += whole;
        count %= 8;
        if count != 0 {
            self.value = self.byte()?.wrapping_shl(count as u32);
            self.left = 8 - count as u32;
        }
        Ok(())
    }
    #[inline(always)]
    fn unary(&mut self) -> Result<(), DecoderError> {
        loop {
            if self.left == 0 {
                self.value = self.byte()?;
                self.left = 8;
            }
            let amount = self.value.leading_zeros().min(self.left);
            if amount == self.left {
                self.left = 0;
            } else {
                self.value = self.value.wrapping_shl(amount + 1);
                self.left -= amount + 1;
                return Ok(());
            }
        }
    }
    #[inline(always)]
    fn four_residuals(&mut self, parameter: u32) -> Result<bool, DecoderError> {
        let (next, available) = self.next.peek_word()?;
        let held = if self.left == 0 {
            0
        } else {
            u64::from(self.value) << 56
        };
        let word = held | (next >> self.left);
        let available = (available + self.left).min(64);
        let zeros = word.leading_zeros();
        // This is only a grammar fast path: verify four identical unary
        // lengths and consume their uninterpreted remainder bits. No numeric
        // residual, predictor or sample/channel reconstruction is performed.
        if zeros > 7 {
            return Ok(false);
        }
        let width = zeros + 1;
        let stride = width + parameter;
        if stride > 16 || available < 4 * stride {
            return Ok(false);
        }
        let mask = u64::MAX << (64 - width);
        let delimiter = 1u64 << (64 - width);
        let mask = mask | (mask >> stride) | (mask >> (2 * stride)) | (mask >> (3 * stride));
        let delimiters = delimiter
            | (delimiter >> stride)
            | (delimiter >> (2 * stride))
            | (delimiter >> (3 * stride));
        if word & mask != delimiters {
            return Ok(false);
        }
        self.skip((4 * stride) as usize)?;
        Ok(true)
    }
    fn residual(&mut self, samples: usize, order: usize) -> Result<(), DecoderError> {
        let method = self.take(2)?;
        if method > 1 {
            return Err(DecoderError::Invalid("FLAC residual method"));
        }
        let partitions = 1usize << self.take(4)?;
        if !samples.is_multiple_of(partitions) || order > samples / partitions {
            return Err(DecoderError::Invalid("FLAC residual partition"));
        }
        let width = 4 + method;
        for partition in 0..partitions {
            let count = samples / partitions - if partition == 0 { order } else { 0 };
            let parameter = self.take(width)?;
            if parameter == (1 << width) - 1 {
                let raw = self.take(5)?;
                self.skip(count * raw as usize)?;
            } else {
                let mut remaining = count;
                while remaining != 0 {
                    if remaining >= 4 && self.four_residuals(parameter)? {
                        remaining -= 4;
                        continue;
                    }
                    // The unary portion is itself bounded by packet bytes.
                    // Numeric residual overflow remains a native decode error.
                    self.unary()?;
                    self.skip(parameter as usize)?;
                    remaining -= 1;
                }
            }
        }
        Ok(())
    }
    fn subframe(&mut self, samples: usize, mut bits: u32) -> Result<(), DecoderError> {
        if self.take(1)? != 0 {
            return Err(DecoderError::Invalid("FLAC subframe padding"));
        }
        let kind = self.take(6)?;
        if self.take(1)? != 0 {
            // At most bits-1 wasted bits can leave a nonempty signed sample.
            let mut wasted = 1;
            while self.take(1)? == 0 {
                wasted += 1;
                if wasted >= bits {
                    return Err(DecoderError::Invalid("FLAC wasted bits"));
                }
            }
            bits = bits
                .checked_sub(wasted)
                .filter(|bits| *bits != 0)
                .ok_or(DecoderError::Invalid("FLAC wasted bits"))?;
        }
        let order = match kind {
            0 => return self.skip(bits as usize),
            1 => return self.skip(samples * bits as usize),
            8..=12 => (kind - 8) as usize,
            32..=63 => (kind - 31) as usize,
            _ => return Err(DecoderError::Invalid("FLAC subframe type")),
        };
        if order > samples {
            return Err(DecoderError::Invalid("FLAC predictor order"));
        }
        self.skip(order * bits as usize)?;
        if kind >= 32 {
            let precision = self.take(4)? + 1;
            if precision == 16 {
                return Err(DecoderError::Invalid("FLAC LPC precision"));
            }
            // Match the adopted FFmpeg decoder's supported nonnegative shift.
            if self.take(5)? & 16 != 0 {
                return Err(DecoderError::Invalid("FLAC LPC negative shift"));
            }
            self.skip(order * precision as usize)?;
        }
        self.residual(samples, order)
    }
}

pub(super) fn length(
    next: impl EncodedRead,
    anchor: flac_anchor::Anchor,
    format: DecoderFormat,
) -> Result<usize, DecoderError> {
    let mut bits = Bits {
        next,
        bytes: 0,
        value: 0,
        left: 0,
    };
    let mut assignment = 0;
    for index in 0..anchor.header_bytes {
        let value = bits.byte()?;
        if index == 3 {
            assignment = value >> 4;
        }
    }
    for channel in 0..format.channels {
        let side = matches!((assignment, channel), (8 | 10, 1) | (9, 0));
        bits.subframe(
            anchor.samples,
            u32::from(format.bits_per_sample) + u32::from(side),
        )?;
    }
    if bits.take(bits.left)? != 0 {
        return Err(DecoderError::Invalid("FLAC frame alignment padding"));
    }
    bits.byte()?;
    bits.byte()?;
    Ok(bits.bytes)
}

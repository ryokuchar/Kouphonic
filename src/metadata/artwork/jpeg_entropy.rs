//! Shared entropy primitives for the baseline and progressive completeness gates.
use super::*;

const PREFIX_BITS: u8 = 8;

pub(super) struct Huffman {
    counts: [u8; 16],
    values: [u8; 256],
    prefixes: [u16; 256],
    pub(super) present: bool,
}

impl Default for Huffman {
    fn default() -> Self {
        Self {
            counts: [0; 16],
            values: [0; 256],
            prefixes: [0; 256],
            present: false,
        }
    }
}

impl Huffman {
    /// The caller has checked canonical code lengths and symbol restrictions.
    pub(super) fn set(&mut self, counts: [u8; 16], values: &[u8]) {
        self.counts = counts;
        self.values[..values.len()].copy_from_slice(values);
        self.prefixes.fill(0);
        let mut code = 0usize;
        let mut offset = 0;
        for (depth, count) in (1..=PREFIX_BITS).zip(counts) {
            let shift = PREFIX_BITS - depth;
            for _ in 0..count {
                let start = code << shift;
                let end = (code + 1) << shift;
                self.prefixes[start..end].fill(u16::from(depth) << 8 | u16::from(values[offset]));
                offset += 1;
                code += 1;
            }
            code <<= 1;
        }
        self.present = true;
    }

    pub(super) fn symbol(&self, bits: &mut Bits<'_>) -> Result<u8, LoadError> {
        if !self.present {
            return malformed();
        }
        if let Some(prefix) = bits.prefix() {
            let entry = self.prefixes[prefix as usize];
            let length = (entry >> 8) as u8;
            if length != 0 {
                bits.value(length)?;
                return Ok(entry as u8);
            }
        }
        // Long codes and symbols immediately before a boundary use the
        // canonical decoder without reading beyond the symbol.
        let (mut code, mut first, mut offset) = (0u32, 0u32, 0usize);
        for count in self.counts {
            code = (code << 1) | u32::from(bits.bit()?);
            if code >= first && code - first < u32::from(count) {
                return Ok(self.values[offset + (code - first) as usize]);
            }
            offset += count as usize;
            first = (first + u32::from(count)) << 1;
        }
        malformed()
    }
}

pub(super) struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    byte: u8,
    left: u8,
}

impl<'a> Bits<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            byte: 0,
            left: 0,
        }
    }

    fn data_byte(&self) -> Option<(u8, usize)> {
        let byte = *self.bytes.get(self.at)?;
        match byte {
            255 if self.bytes.get(self.at + 1) == Some(&0) => Some((255, 2)),
            255 => None,
            _ => Some((byte, 1)),
        }
    }

    fn prefix(&self) -> Option<u8> {
        // Looking ahead must not consume stuffed bytes, padding or markers.
        if self.left == PREFIX_BITS {
            return Some(self.byte);
        }
        let (next, _) = self.data_byte()?;
        let pair = (u16::from(self.byte) << 8) | u16::from(next);
        Some((pair >> self.left) as u8)
    }

    pub(super) fn bit(&mut self) -> Result<u8, LoadError> {
        self.value(1).map(|value| value as u8)
    }

    pub(super) fn value(&mut self, mut remaining: u8) -> Result<u32, LoadError> {
        let mut value = 0;
        while remaining != 0 {
            if self.left == 0 {
                let Some((byte, extent)) = self.data_byte() else {
                    return malformed();
                };
                self.byte = byte;
                self.at += extent;
                self.left = 8;
            }
            let width = remaining.min(self.left);
            self.left -= width;
            remaining -= width;
            let mask = (1u32 << width) - 1;
            value = (value << width) | (u32::from(self.byte >> self.left) & mask);
        }
        Ok(value)
    }

    /// Retire entropy padding before handing the unconsumed bytes to the
    /// caller's existing restart-marker or end-of-scan validator.
    pub(super) fn boundary(&mut self) -> Result<&mut usize, LoadError> {
        let mask = (1u16 << self.left) - 1;
        if u16::from(self.byte) & mask != mask {
            return malformed();
        }
        self.left = 0;
        Ok(&mut self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huffman_reads_short_and_long_codes_without_consuming_markers() {
        let mut table = Huffman::default();
        let mut counts = [0; 16];
        counts[1] = 1;
        counts[8] = 1;
        table.set(counts, &[10, 11]);

        let mut stuffed = Bits::new(&[0xff, 0, 0x3f, 0xff, 0xd0]);
        assert_eq!(stuffed.value(8).unwrap(), 255);
        assert_eq!(table.symbol(&mut stuffed).unwrap(), 10);
        assert_eq!(*stuffed.boundary().unwrap(), 3);

        let mut near_marker = Bits::new(&[0x0f, 0xff, 0xd9]);
        assert_eq!(near_marker.value(2).unwrap(), 0);
        assert_eq!(table.symbol(&mut near_marker).unwrap(), 10);
        assert_eq!(*near_marker.boundary().unwrap(), 1);

        let mut long_code = Bits::new(&[0x40, 0x7f]);
        assert_eq!(table.symbol(&mut long_code).unwrap(), 11);
        assert_eq!(*long_code.boundary().unwrap(), 2);
    }
}

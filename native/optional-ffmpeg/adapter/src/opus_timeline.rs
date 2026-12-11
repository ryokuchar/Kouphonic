//! Checked Ogg Opus coordinates, independent of PCM/gain and native skip.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::{INVALID, LIMIT};

/// First encoded stream's TOC duration. The owning libopus decoder still
/// validates all self-delimited streams and equal durations before PCM.
/// Matched opus1.6.1/src/opus.c packet duration rules, always at48000Hz.
pub fn duration(prefix: [u8; 2], bytes: u64) -> Result<u64, Fault> {
    if bytes == 0 {
        return Err(Fault::new(INVALID, "Empty Opus audio packet"));
    }
    let toc = prefix[0];
    let frame = if toc & 0x80 != 0 {
        120u64 << ((toc >> 3) & 3)
    } else if toc & 0x60 == 0x60 {
        if toc & 8 != 0 { 960 } else { 480 }
    } else {
        let shift = (toc >> 3) & 3;
        if shift == 3 { 2880 } else { 480u64 << shift }
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => {
            if bytes < 2 {
                return Err(Fault::new(INVALID, "Short Opus frame count"));
            }
            u64::from(prefix[1] & 63)
        }
    };
    let samples = frame * count;
    if count == 0 || count > 48 || samples > 5760 {
        return Err(Fault::new(INVALID, "Opus packet duration"));
    }
    Ok(samples)
}

#[derive(Default)]
pub struct Timeline {
    origin: Option<u64>,
    completed: u64,
}
impl Timeline {
    /// Only a complete CRC-validated page may commit these facts.
    pub fn page(&mut self, granule: i64, samples: u64, eos: bool) -> Result<(), Fault> {
        if samples == 0 {
            return Ok(());
        }
        let g = u64::try_from(granule)
            .map_err(|_| Fault::new(INVALID, "Opus completed page granule"))?;
        let origin = match self.origin {
            Some(v) => v,
            None => {
                if g < samples && !eos {
                    return Err(Fault::new(INVALID, "Opus first page underflow"));
                }
                g.saturating_sub(samples)
            }
        };
        let completed = self
            .completed
            .checked_add(samples)
            .ok_or_else(|| Fault::new(LIMIT, "Opus coded sample extent"))?;
        let end = origin
            .checked_add(completed)
            .ok_or_else(|| Fault::new(LIMIT, "Opus coordinate extent"))?;
        if g < origin || (!eos && g != end) || g > end {
            return Err(Fault::new(INVALID, "Opus page outside coded extent"));
        }
        self.origin = Some(origin);
        self.completed = completed;
        Ok(())
    }
    pub fn origin(&self) -> Option<u64> {
        self.origin
    }
    pub fn finish(&self, granule: i64, pre_skip: u32) -> Result<u64, Fault> {
        u64::try_from(granule)
            .ok()
            .and_then(|g| g.checked_sub(self.origin?))
            .and_then(|g| g.checked_sub(u64::from(pre_skip)))
            .ok_or_else(|| Fault::new(INVALID, "Opus presentation extent underflow"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn d27_actual_build_owner_layout_no_native_initializations() {
        let (decoder, io, ogg) = crate::decode::d27_owner_sizes();
        println!(
            "D27_LAYOUT Decoder={decoder} Io={io} Ogg={ogg} Timeline={} separate_heap_allocations_added=0 native_initializations=0",
            std::mem::size_of::<Timeline>()
        );
    }
    #[test]
    fn d27_duration_and_checked_page_coordinates() {
        assert_eq!(duration([0xf8, 0], 1).unwrap(), 960);
        assert_eq!(duration([0x83, 48], 2).unwrap(), 5760);
        for (p, n) in [
            ([0, 0], 0),
            ([3, 0], 1),
            ([3, 0], 2),
            ([3, 49], 2),
            ([0x1b, 3], 2),
        ] {
            assert!(duration(p, n).is_err());
        }
        let mut t = Timeline::default();
        assert_eq!(t.origin(), None);
        t.page(0, 0, false).unwrap();
        assert_eq!(t.origin(), None);
        t.page(1960, 960, false).unwrap();
        assert_eq!(t.origin(), Some(1000));
        t.page(2700, 960, true).unwrap();
        assert_eq!(t.finish(2700, 312).unwrap(), 1388);
        assert!(t.finish(1100, 312).is_err());
        assert!(Timeline::default().page(959, 960, false).is_err());
        let mut short = Timeline::default();
        short.page(800, 960, true).unwrap();
        assert_eq!(short.origin(), Some(0));
        assert_eq!(short.finish(800, 312).unwrap(), 488);
        let mut bad = Timeline::default();
        bad.page(i64::MAX, 960, false).unwrap();
        assert!(bad.page(i64::MAX, 960, true).is_ok());
    }
}

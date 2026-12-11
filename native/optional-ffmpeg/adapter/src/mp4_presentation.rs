//! Exact integral AAC presentation operators; no PCM, allocation or rounding.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::{INVALID, LIMIT, UNSUPPORTED};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aac {
    pub silence: u64,
    pub total: u64,
    pub media_start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlacFacts {
    pub rate: u32,
    pub channels: u32,
    pub valid_bits: u32,
    pub mask: u64,
}
#[derive(Clone, Copy)]
pub struct AlacPacket {
    pub start: u64,
    pub frames: u32,
}

/// Selected carrier's exact edit and native cookie/facts, not demux duration.
/// Keeping the raw descriptor and fixed codec prefix detects equal-total
/// descriptor/cookie mutations during reconstruction without a new allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alac {
    pub total: u64,
    duration: u64,
    movie_scale: u32,
    track_scale: u32,
    track_id: u32,
    cookie_len: u32,
    cookie: [u8; 36],
    pub facts: AlacFacts,
}
impl Alac {
    pub fn new(
        duration: u64,
        movie_scale: u32,
        track_scale: u32,
        track_id: u32,
        cookie: &[u8],
        facts: AlacFacts,
    ) -> Result<Self, Fault> {
        if movie_scale == 0 || track_scale == 0 || facts.rate == 0 || cookie.len() < 36 {
            return Err(Fault::new(INVALID, "ALAC edit/cookie descriptor"));
        }
        let frame_length = u32::from_be_bytes(cookie[12..16].try_into().unwrap());
        if frame_length == 0 || frame_length > 4096 * 4096 {
            return Err(Fault::new(INVALID, "ALAC cookie frame length"));
        }
        if u32::from(cookie[17]) != facts.valid_bits
            || (cookie[21] != 0 && u32::from(cookie[21]) != facts.channels)
            || u32::from_be_bytes(cookie[32..36].try_into().unwrap()) != facts.rate
            || facts.channels == 0
            || facts.mask.count_ones() != facts.channels
        {
            return Err(Fault::new(INVALID, "ALAC cookie/native facts disagree"));
        }
        let product = u128::from(duration) * u128::from(facts.rate);
        if !product.is_multiple_of(u128::from(movie_scale)) {
            return Err(Fault::new(UNSUPPORTED, "ALAC fractional edit sample grid"));
        }
        let total = product / u128::from(movie_scale);
        if total > i64::MAX as u128 {
            return Err(Fault::new(LIMIT, "ALAC edit extent overflow"));
        }
        Ok(Self {
            total: total as u64,
            duration,
            movie_scale,
            track_scale,
            track_id,
            cookie_len: u32::try_from(cookie.len())
                .map_err(|_| Fault::new(LIMIT, "ALAC cookie extent"))?,
            cookie: cookie[..36].try_into().unwrap(),
            facts,
        })
    }
    pub fn frame_length(self) -> usize {
        u32::from_be_bytes(self.cookie[12..16].try_into().unwrap()) as usize
    }
    pub fn matches_source(self, track_id: i32, cookie: &[u8]) -> bool {
        self.track_id == track_id as u32
            && cookie.len() == self.cookie_len as usize
            && cookie.get(..36) == Some(self.cookie.as_slice())
    }
}

pub fn aac(
    empty_duration: u64,
    media_duration: u64,
    media_time: u64,
    movie_scale: u32,
    track_scale: u32,
    rate: u32,
) -> Result<Aac, Fault> {
    if movie_scale == 0 || track_scale == 0 || rate == 0 {
        return Err(Fault::new(INVALID, "MP4 edit timescale"));
    }
    let grid = |duration: u64, scale: u32| {
        let product = u128::from(duration) * u128::from(rate);
        if !product.is_multiple_of(u128::from(scale)) {
            return Err(Fault::new(UNSUPPORTED, "AAC fractional edit sample grid"));
        }
        let frames = product / u128::from(scale);
        if frames > i64::MAX as u128 {
            return Err(Fault::new(LIMIT, "AAC edit extent overflow"));
        }
        Ok(frames as u64)
    };
    let silence = grid(empty_duration, movie_scale)?;
    let media = grid(media_duration, movie_scale)?;
    let media_start = grid(media_time, track_scale)?;
    // Native MOV/codec owns initial skipping. Origin is an exact integral
    // source coordinate, not a1024-sample profile whitelist. Existing source,
    // no-output, progress and EOF checks remain independently enforced.
    media_start
        .checked_add(media)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or_else(|| Fault::new(LIMIT, "AAC coded presentation interval overflow"))?;
    let total = silence
        .checked_add(media)
        .filter(|&n| n <= i64::MAX as u64)
        .ok_or_else(|| Fault::new(LIMIT, "AAC edit extent overflow"))?;
    Ok(Aac {
        silence,
        total,
        media_start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn d13_exact_grid_zero_fractional_and_resource_boundaries() {
        for rate in [8000, 44100, 48000] {
            for scale in [rate, rate * 2, rate * 100] {
                let factor = u64::from(scale / rate);
                for prefix in [0, 1, 1023, 1_000_000_003] {
                    let p = aac(
                        prefix * factor,
                        37 * factor,
                        1024 * factor,
                        scale,
                        scale,
                        rate,
                    )
                    .unwrap();
                    assert_eq!(
                        p,
                        Aac {
                            silence: prefix,
                            total: prefix + 37,
                            media_start: 1024
                        }
                    );
                }
            }
        }
        assert_eq!(aac(0, 0, 0, 48000, 48000, 48000).unwrap().total, 0);
        assert_eq!(
            aac(i64::MAX as u64, 0, 0, 1, 1, 1).unwrap().total,
            i64::MAX as u64
        );
        assert_eq!(
            aac(i64::MAX as u64, 1, 0, 1, 1, 1).unwrap_err().status,
            LIMIT
        );
        assert_eq!(aac(u64::MAX, 0, 0, 1, 1, 48000).unwrap_err().status, LIMIT);
        assert_eq!(
            aac(1, 37, 0, 44100, 48000, 48000).unwrap_err().status,
            UNSUPPORTED
        );
        assert_eq!(
            aac(0, 37, 1, 48000, 96000, 48000).unwrap_err().status,
            UNSUPPORTED
        );
        assert_eq!(
            aac(0, 1, 0, 96000, 48000, 48000).unwrap_err().status,
            UNSUPPORTED
        );
        assert_eq!(
            aac(0, 37, 1025, 48000, 48000, 48000).unwrap().media_start,
            1025
        );
        assert_eq!(aac(0, 37, 0, 0, 48000, 48000).unwrap_err().status, INVALID);
        assert_eq!(std::mem::size_of::<Aac>(), 24);
        assert_eq!(std::mem::size_of::<Option<Aac>>(), 32);
    }
}

//! Factual matched-ALAC constructor component quote, not an admission permit.
//! Byte offsets and allocations match FFmpeg8.0.3 alac_set_info/allocate_buffers.
//! No pointers, allocation, codec initialization or new playback refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alac {
    pub frame_length: u32,
    pub valid_bits: u8,
    pub channels: u8,
    pub rate: u32,
    pub allocation_count: u8,
    pub largest_allocation: u64,
    pub scratch_payload: u64,
    pub each_allocation_fits_existing_guard: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookieError {
    Short,
    FrameLength,
    SampleDepth,
    Channels,
}
pub const EXISTING_ALLOCATION_GUARD: u64 = 8 * 1024 * 1024;
pub const INPUT_PADDING: u64 = 64;

pub fn alac(cookie: &[u8], fallback_channels: u8) -> Result<Alac, CookieError> {
    if cookie.len() < 36 {
        return Err(CookieError::Short);
    }
    let frame_length = u32::from_be_bytes(cookie[12..16].try_into().unwrap());
    if frame_length == 0 || frame_length > 4096 * 4096 {
        return Err(CookieError::FrameLength);
    }
    let valid_bits = cookie[17];
    if !matches!(valid_bits, 16 | 20 | 24 | 32) {
        return Err(CookieError::SampleDepth);
    }
    let channels = if cookie[21] == 0 {
        fallback_channels
    } else {
        cookie[21]
    };
    if !(1..=8).contains(&channels) {
        return Err(CookieError::Channels);
    }
    let lanes = u64::from(channels.min(2));
    let plain = u64::from(frame_length) * 4;
    let padded = plain + INPUT_PADDING;
    let buffers_per_lane = if valid_bits == 16 { 3 } else { 2 };
    Ok(Alac {
        frame_length,
        valid_bits,
        channels,
        rate: u32::from_be_bytes(cookie[32..36].try_into().unwrap()),
        allocation_count: (lanes * buffers_per_lane) as u8,
        largest_allocation: padded,
        scratch_payload: lanes * (plain + padded + if valid_bits == 16 { padded } else { 0 }),
        each_allocation_fits_existing_guard: padded <= EXISTING_ALLOCATION_GUARD,
    })
}

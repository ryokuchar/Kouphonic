//! Selected-only MOV facts. No probing decoder, packet acquisition or allocation.
//! The original demux cookie/ASC is already owned by the same custom-IO input.
//! Only absent fields may be supplied; an independently present contradiction
//! fails before mutation. Actual selected codec/frame facts remain checked.
use crate::{aac_configuration, constructor_profile, decode::Fault};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{CANCELED, INVALID, LIMIT, UNSUPPORTED};
use std::sync::atomic::{AtomicBool, Ordering};

// Matched mpeg4audio.c scans from the specific-config start, stopping at the
// FIRST sync extension. Preserve legal LC sbrPresentFlag=0; an ASC declaring
// SBR/PS cannot initialize a selected context under an LC-only quote.
fn lc_sync_extension(bytes: &[u8], canceled: &AtomicBool) -> Result<(), Fault> {
    if bytes.len() > 256 * 1024 {
        return Err(Fault::new(LIMIT, "MOV ASC descriptor work"));
    }
    let bits = bytes.len() * 8;
    let get = |at: usize, count: usize| -> Result<u32, Fault> {
        if at + count > bits {
            return Err(Fault::new(INVALID, "AAC short sync extension"));
        }
        let mut value = 0;
        for bit in at..at + count {
            value = (value << 1) | u32::from((bytes[bit / 8] >> (7 - bit % 8)) & 1);
        }
        Ok(value)
    };
    let start = if get(5, 4)? == 15 { 37 } else { 13 };
    for at in start..bits.saturating_sub(15) {
        if (at - start) % 4096 == 0 && canceled.load(Ordering::Acquire) {
            return Err(Fault::new(CANCELED, "Canceled"));
        }
        if get(at, 11)? == 0x2b7 {
            let object = get(at + 11, 5)?;
            if object == 5 && get(at + 16, 1)? == 1 {
                return Err(Fault::new(
                    UNSUPPORTED,
                    "MOV HE-AAC sync extension outside LC profile",
                ));
            }
            break;
        }
    }
    Ok(())
}

pub struct Facts {
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    pub mask: u64,
    pub format: sys::AVSampleFormat,
    pub aac: Option<aac_configuration::Configuration>,
}

/// Caller has bounded the stream array and aggregate extradata before this
/// function and retains input ownership for all borrowed native descriptors.
pub unsafe fn hydrate(
    p: *mut sys::AVCodecParameters,
    media_scale: u32,
    timebase: sys::AVRational,
    canceled: &AtomicBool,
) -> Result<Facts, Fault> {
    unsafe {
        if p.is_null() || (*p).extradata_size < 0 || (*p).extradata.is_null() {
            return Err(Fault::new(INVALID, "MOV selected configuration extent"));
        }
        if media_scale == 0
            || timebase.num <= 0
            || timebase.den <= 0
            || u64::from(media_scale) * timebase.num as u64 != timebase.den as u64
        {
            return Err(Fault::new(INVALID, "MOV original selected media timebase"));
        }
        let cookie = std::slice::from_raw_parts((*p).extradata, (*p).extradata_size as usize);
        let facts = match (*p).codec_id {
            sys::AVCodecID::AV_CODEC_ID_AAC => {
                let config = aac_configuration::parse(cookie)?;
                lc_sync_extension(cookie, canceled)?;
                if (*p).profile >= 0 && (*p).profile != 1 {
                    return Err(Fault::new(
                        INVALID,
                        "AAC original ASC/demux profile conflict",
                    ));
                }
                Facts {
                    rate: config.rate,
                    channels: config.channels,
                    bits: 32,
                    mask: config.mask,
                    format: sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP,
                    aac: Some(config),
                }
            }
            sys::AVCodecID::AV_CODEC_ID_ALAC => {
                let fallback = u8::try_from((*p).ch_layout.nb_channels).unwrap_or(0);
                let q = constructor_profile::alac(cookie, fallback).map_err(|e| {
                    // Matched alac_decode_init requests a missing feature for
                    // other depths; do not relabel that codec limit as damage.
                    if e == constructor_profile::CookieError::SampleDepth {
                        Fault::new(UNSUPPORTED, "ALAC selected sample depth")
                    } else {
                        Fault::new(INVALID, "ALAC original codec cookie")
                    }
                })?;
                if !q.each_allocation_fits_existing_guard {
                    return Err(Fault::new(LIMIT, "ALAC original per-allocation bound"));
                }
                Facts {
                    rate: q.rate,
                    channels: u32::from(q.channels),
                    bits: u32::from(q.valid_bits),
                    mask: [4, 3, 7, 0x107, 0x37, 0x3f, 0x13f, 0xff][q.channels as usize - 1],
                    format: if q.valid_bits == 16 {
                        sys::AVSampleFormat::AV_SAMPLE_FMT_S16P
                    } else {
                        sys::AVSampleFormat::AV_SAMPLE_FMT_S32P
                    },
                    aac: None,
                }
            }
            _ => {
                return Err(Fault::new(
                    UNSUPPORTED,
                    "Selected MOV codec/profile unqualified",
                ));
            }
        };
        // Container sample-entry coded width is not ALAC's valid precision.
        // Do not replace that distinct field or infer precision from it.
        if ((*p).sample_rate != 0 && (*p).sample_rate != facts.rate as i32)
            || ((*p).ch_layout.nb_channels != 0
                && (*p).ch_layout.nb_channels != facts.channels as i32)
            || ((*p).bits_per_raw_sample != 0 && (*p).bits_per_raw_sample != facts.bits as i32)
            || ((*p).format != -1 && (*p).format != facts.format as i32)
        {
            return Err(Fault::new(
                INVALID,
                "MOV original cookie/ASC and demux tuple conflict",
            ));
        }
        match (*p).ch_layout.order {
            sys::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC => {}
            sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE if (*p).ch_layout.u.mask == facts.mask => {
            }
            _ => {
                return Err(Fault::new(
                    INVALID,
                    "MOV original cookie/ASC and demux roles conflict",
                ));
            }
        }
        // No fallible call follows the first mutation. UNSPEC/NATIVE layouts
        // own no custom map; no allocator is invoked by this hydration.
        (*p).sample_rate = facts.rate as i32;
        (*p).bits_per_raw_sample = facts.bits as i32;
        (*p).format = facts.format as i32;
        (*p).ch_layout.order = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE;
        (*p).ch_layout.nb_channels = facts.channels as i32;
        (*p).ch_layout.u.mask = facts.mask;
        if facts.aac.is_some() {
            (*p).profile = 1;
        }
        Ok(facts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn d84_lc_zero_sync_and_declared_he_are_distinct_bounded_cancellable() {
        let c = AtomicBool::new(false);
        for bytes in [&[0x11, 0x90][..], &[0x11, 0x90, 0x56, 0xe5, 0][..]] {
            assert_eq!(aac_configuration::parse(bytes).unwrap().rate, 48000);
            lc_sync_extension(bytes, &c).unwrap();
        }
        assert_eq!(
            lc_sync_extension(&[0x11, 0x90, 0x56, 0xe5, 0x98], &c)
                .unwrap_err()
                .status,
            UNSUPPORTED
        );
        let mut largest = vec![0; 256 * 1024];
        largest[..2].copy_from_slice(&[0x11, 0x90]);
        lc_sync_extension(&largest, &c).unwrap();
        largest.push(0);
        assert_eq!(lc_sync_extension(&largest, &c).unwrap_err().status, LIMIT);
        c.store(true, Ordering::Release);
        assert_eq!(
            lc_sync_extension(&largest[..256 * 1024], &c)
                .unwrap_err()
                .status,
            CANCELED
        );
    }
}

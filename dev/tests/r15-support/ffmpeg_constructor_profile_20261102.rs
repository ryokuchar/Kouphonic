// GPL-3.0-only. Observations do not alter native constructor/selection policy.
use super::*;
#[path = "../../../native/optional-ffmpeg/adapter/src/constructor_profile.rs"]
mod quote;
use std::{cell::RefCell, path::PathBuf};
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    chunk: usize,
    max_read: usize,
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let source = unsafe { &mut *context.cast::<Memory>() };
    source.calls += 1;
    source.max_read = source.max_read.max(cap as usize);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if at == source.bytes.len() as u64 {
        return EOF;
    }
    if at > source.bytes.len() as u64 {
        return IO;
    }
    let length = (cap as usize)
        .min(source.chunk)
        .min(source.bytes.len() - at as usize);
    unsafe {
        ptr::copy_nonoverlapping(source.bytes.as_ptr().add(at as usize), out, length);
        *actual = length as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            chunk: usize::MAX,
            max_read: 0,
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read_at),
            length: self.bytes.len() as u64,
        }
    }
}

fn native_origins() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let root = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let length =
                unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!((1..path.len()).contains(&(length as usize)));
            let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(root.join(name)).unwrap()
            );
            println!("D0405_EXACT_CODEC_ORIGIN {name} {}", actual.display());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stream {
    index: u32,
    id: i32,
    codec: i32,
    media_type: i32,
    profile: i32,
    bits: i32,
    rate: i32,
    channels: i32,
    order: i32,
    mask: u64,
    duration: i64,
    timebase: (i32, i32),
    extradata_size: i32,
    cookie: Vec<u8>,
}
std::thread_local! {
    static OBSERVATIONS: RefCell<Option<Vec<(u32, bool, Vec<Stream>)>>> = const { RefCell::new(None) };
}
pub(super) unsafe fn observe(context: *mut sys::AVFormatContext, kind: u32, after: bool) {
    OBSERVATIONS.with(|observations| {
        let mut observations = observations.borrow_mut();
        let Some(rows) = observations.as_mut() else {
            return;
        };
        let mut streams = Vec::new();
        let count = unsafe { (*context).nb_streams as usize };
        assert!(count <= 32);
        for index in 0..count {
            unsafe {
                let stream = *(*context).streams.add(index);
                let cp = (*stream).codecpar;
                assert!(!cp.is_null());
                let cookie = if (*cp).extradata_size > 0 && !(*cp).extradata.is_null() {
                    std::slice::from_raw_parts((*cp).extradata, (*cp).extradata_size as usize)
                        .to_vec()
                } else {
                    Vec::new()
                };
                streams.push(Stream {
                    index: index as u32,
                    id: (*stream).id,
                    codec: (*cp).codec_id as i32,
                    media_type: (*cp).codec_type as i32,
                    profile: (*cp).profile,
                    bits: (*cp).bits_per_raw_sample,
                    rate: (*cp).sample_rate,
                    channels: (*cp).ch_layout.nb_channels,
                    order: (*cp).ch_layout.order as i32,
                    mask: if (*cp).ch_layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE {
                        (*cp).ch_layout.u.mask
                    } else {
                        0
                    },
                    duration: (*stream).duration,
                    timebase: ((*stream).time_base.num, (*stream).time_base.den),
                    extradata_size: (*cp).extradata_size,
                    cookie,
                });
            }
        }
        rows.push((kind, after, streams));
    });
}
#[test]
fn d20_alac_cookie_exact_payload_boundary_and_invalid_facts() {
    for bits in [16, 20, 24, 32] {
        for channels in 1..=8 {
            for length in [1u32, 4096, 2_097_136, 2_097_137, 16_777_216] {
                let mut cookie = [0; 36];
                cookie[12..16].copy_from_slice(&length.to_be_bytes());
                cookie[17] = bits;
                cookie[21] = channels;
                cookie[32..36].copy_from_slice(&48000u32.to_be_bytes());
                let q = quote::alac(&cookie, 0).unwrap();
                assert_eq!(q.frame_length, length);
                assert_eq!(q.channels, channels);
                let lanes = u64::from(channels.min(2));
                let plain = u64::from(length) * 4;
                let expected = if bits == 16 {
                    lanes * (plain * 3 + 128)
                } else {
                    lanes * (plain * 2 + 64)
                };
                assert_eq!(q.scratch_payload, expected);
                assert_eq!(q.each_allocation_fits_existing_guard, length <= 2_097_136);
                if length == 2_097_136 && channels == 2 {
                    assert_eq!(
                        q.scratch_payload,
                        if bits == 16 { 50_331_520 } else { 33_554_304 }
                    );
                    assert_eq!(q.largest_allocation, 8_388_608);
                }
            }
        }
    }
    let mut c = [0; 36];
    assert_eq!(quote::alac(&c[..35], 2), Err(quote::CookieError::Short));
    assert_eq!(quote::alac(&c, 2), Err(quote::CookieError::FrameLength));
    c[12..16].copy_from_slice(&4096u32.to_be_bytes());
    assert_eq!(quote::alac(&c, 2), Err(quote::CookieError::SampleDepth));
    c[17] = 24;
    assert_eq!(quote::alac(&c, 0), Err(quote::CookieError::Channels));
    assert_eq!(quote::alac(&c, 2).unwrap().channels, 2);
    c[21] = 9;
    assert_eq!(quote::alac(&c, 2), Err(quote::CookieError::Channels));
    println!(
        "D20_PURE_ALAC 160 exact-cookie component cases; invalid/fallback facts separate; no native allocation total claim"
    );
}
#[test]
fn d20_actual_constructor_preprobe_selected_facts() {
    native_origins();
    let list = PathBuf::from(std::env::var_os("KOUPHONIC_D_CONSTRUCTOR_LIST").unwrap());
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let mut count = 0;
    let mut exact = 0;
    for rel in std::fs::read_to_string(list).unwrap().lines() {
        let mut memory = Memory::new(std::fs::read(root.join(rel)).unwrap());
        OBSERVATIONS.with(|o| *o.borrow_mut() = Some(Vec::new()));
        let decoder = Decoder::new(memory.source(), Arc::new(AtomicBool::new(false)), AUTO)
            .unwrap_or_else(|e| panic!("{rel}: {e:?}"));
        let rows = OBSERVATIONS.with(|o| o.borrow_mut().take().unwrap());
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].1 && rows[1].1);
        assert_eq!(rows[0].2.len(), rows[1].2.len());
        if rows[0].2 == rows[1].2 {
            exact += 1;
        }
        let selected = &rows[1].2[decoder.info.stream_index as usize];
        let q = if selected.codec == sys::AVCodecID::AV_CODEC_ID_ALAC as i32 {
            let q = quote::alac(&selected.cookie, selected.channels as u8).unwrap();
            assert_eq!(u32::from(q.valid_bits), decoder.spec.valid_bits);
            assert_eq!(u32::from(q.channels), decoder.spec.channels);
            assert_eq!(q.rate, decoder.spec.sample_rate);
            Some(q)
        } else {
            None
        };
        println!(
            "D20_ACTUAL path={rel:?} kind={} selected={} spec={:?} pre={:?} post={:?} alac={q:?}",
            rows[0].0,
            decoder.info.stream_index,
            (
                decoder.spec.sample_rate,
                decoder.spec.channels,
                decoder.spec.valid_bits,
                decoder.spec.representation,
                decoder.spec.speaker_mask
            ),
            rows[0].2,
            rows[1].2
        );
        drop(decoder);
        count += 1;
    }
    assert!(count >= 80);
    println!(
        "D20_ACTUAL_SUMMARY constructors={count} all_recorded_descriptor_fields_equal_before_after={exact} generic_probe_unchanged=true selected_only_probe_not_implemented=true"
    );
    println!(
        "D20_RUST_LAYOUT Decoder={} Io={} Mp4={} PacketWrapper={} FrameWrapper={} Observation={} Capture={}",
        size_of::<Decoder>(),
        size_of::<Io>(),
        size_of::<crate::admission::Mp4>(),
        size_of::<ffmpeg::Packet>(),
        size_of::<ffmpeg::frame::Audio>(),
        size_of::<crate::source_envelope::Observation>(),
        size_of::<crate::source_envelope::Capture>()
    );
}

#[path = "ffmpeg_known_layout_owners_20261102.rs"]
mod known_layout_owners;

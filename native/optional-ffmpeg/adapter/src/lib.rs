//! FFmpeg-only subgraph. No constructors call FFmpeg. The host admits and pins
//! the entire matched graph before invoking this C ABI. Per-profile capabilities
//! are conservative; ADTS has a bounded candidate subset; Opus mapping family 1 stays fenced.
mod ogg_controls;
#[cfg(test)]mod ogg_controls_tests;
mod ogg_assembly;
#[cfg(test)] mod ogg_assembly_tests;
mod packet_payload;
#[cfg(test)] mod packet_successor_tests;
#[cfg(test)] mod packet_payload_tests;
mod cow;
#[cfg(test)] mod cow_tests;
mod buffer_refs;
#[cfg(test)] mod buffer_refs_tests;
mod aac_configuration;
mod aac_tx;
#[cfg(test)] mod aac_tx_tests;
mod admission;
mod adts;
#[allow(dead_code)]
mod constructor_profile;
mod decode;
mod flac_timeline;
mod integrity;
mod mov_hydration;
mod mp4_presentation;
mod ogg;
mod opus_header;
mod opus_timeline;
mod wavpack;
// One exact allocation-free parser/view source shared with the Rust provider.
// Capture helpers are host-only, view/ID3 parsing is used here.
#[allow(dead_code)]
#[path = "../../../../crates/decoder-core-r15/src/source_envelope.rs"]
mod source_envelope;
use decode::{Decoder, Fault};
unsafe extern "C" {
    fn kp_ffmpeg_data_probe() -> u32;
}
use kouphonic_ffmpeg_abi::*;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::atomic::Ordering,
};
mod backing;
mod runtime_limits;
mod native_heap;
mod shared_c_budget;
#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
mod native_heap_abi;
mod frame_root;
mod md5_root;
mod avio_root;
mod avio_buffers;
mod format_root;
mod format_packets;
mod format_default;
mod format_url;
#[cfg(feature="backend-verification")]mod url_verification;
#[cfg(test)]mod format_url_tests;
#[cfg(feature="backend-verification")]mod format_default_verification;
#[cfg(test)]mod format_default_tests;
mod format_private;
mod mov_stream_private;
#[cfg(feature="backend-verification")]mod mov_stream_private_verification;
#[cfg(test)]mod mov_stream_private_tests;
#[cfg(feature="backend-verification")]mod format_private_verification;
#[cfg(test)]mod format_private_tests;
#[cfg(feature="backend-verification")]mod format_packets_verification;
#[cfg(test)]mod format_packets_tests;
mod codec_root;
mod common_root;
mod common_children;
mod opus_pool;
mod pool_controls;
mod frame_pool;
#[cfg(test)] mod frame_pool_tests;
#[cfg(test)] mod pool_controls_tests;
#[cfg(test)] mod opus_pool_tests;
#[cfg(test)] mod common_children_tests;
#[cfg(test)] mod common_root_tests;
mod opus_state;
#[cfg(test)] mod opus_state_tests;
#[cfg(test)] mod codec_root_tests;
#[cfg(test)]
mod format_root_tests;
#[cfg(test)]
mod avio_buffer_tests;
#[cfg(test)]
mod avio_root_tests;
#[cfg(test)]
mod md5_root_tests;
#[cfg(test)]
mod frame_root_tests;
mod slot;
pub mod resource_geometry;
pub mod source_preflight;
mod reqopt_authority;
pub mod source_publication;
mod reqopt_work;
mod reqopt_native;
mod reqopt_payload;
mod reqopt_api;
mod reqopt_cap;
mod reqopt_format;
mod reqopt_cost;
mod reqopt_open_native;

mod reqopt_lazy;
mod reqopt_c6;
pub mod source_final;
#[cfg(test)] mod reqopt_c6_tests;
#[cfg(test)] mod reqopt_exec_tests;
#[cfg(test)] mod reqopt_authority_tests;
#[cfg(test)] mod reqopt_runtime;
#[cfg(test)] mod reqopt_open;
#[cfg(test)] mod reqopt_controls;
#[cfg(test)] mod reqopt_bridge_controls;
struct State {
    source: Source,
    kind: u32,
    decoder: Option<Decoder>,
    error: Option<Fault>,
    preflight: Option<SourcePreflightV1>,
}
// Bind actual normal adapter layout to the policy82 geometry.
#[cfg(not(test))]
const _: () = {
    assert!(size_of::<slot::Slot>()==103992+8+size_of::<Option<SourcePreflightV1>>()+size_of::<format_packets::Family>()+size_of::<format_private::Private>()+size_of::<mov_stream_private::Private>()+size_of::<format_default::Family>()+size_of::<format_url::Family>()+size_of::<reqopt_authority::Family>()+size_of::<reqopt_native::Host>()+size_of::<reqopt_native::Storage>()+size_of::<reqopt_payload::Family>()+size_of::<reqopt_open_native::Family>());
    assert!(size_of::<State>()==1576+size_of::<Option<SourcePreflightV1>>());
    assert!(size_of::<decode::Io>()==944);
};
static OWNER: slot::Slot = slot::Slot::new();
fn boundary(f: impl FnOnce() -> u32) -> u32 {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(INTERNAL)
}
fn serial(id: u64, f: impl FnOnce(backing::Owner, &mut State) -> Result<u32, Fault>) -> u32 {
    OWNER.serial(id, f)
}
unsafe extern "C" fn capabilities(out: *mut Capabilities) -> u32 {
    boundary(|| {
        if out.is_null() || unsafe { (*out).size } as usize != size_of::<Capabilities>() {
            return INVALID;
        }
        let _wrapper_known_id = ffmpeg_next::codec::Id::PCM_S16LE;
        unsafe {
            *out = Capabilities {
                size: size_of::<Capabilities>() as u32,
                abi_version: ABI_VERSION,
                boundary_codecs: decode::PRODUCTION_CODECS,
                production_codecs: decode::PRODUCTION_CODECS,
                avutil_version: ffmpeg_sys_next::avutil_version(),
                avcodec_version: ffmpeg_sys_next::avcodec_version(),
                avformat_version: ffmpeg_sys_next::avformat_version(),
                av_sha_size: kp_ffmpeg_data_probe(),
            };
        }
        OK
    })
}
unsafe extern "C" fn open(source: *const Source, kind: u32, out: *mut u64) -> u32 {
    boundary(|| {
        if source.is_null() || out.is_null() {
            return INVALID;
        }
        unsafe {
            *out = 0;
        }
        let source = unsafe { *source };
        if source.size as usize != size_of::<Source>()
            || source.flags != 0
            || source.read_at.is_none()
            || source.length > i64::MAX as u64
        {
            return INVALID;
        }
        if !matches!(kind, AUTO | WAV | MP4 | ADTS | OGG | WAVPACK | FLAC) {
            return UNSUPPORTED;
        }
        let id = match OWNER.begin_with_payload(source, kind) {
            Ok(id) => id,
            Err(e) => return e,
        };
        unsafe {
            *out = id;
        }
        OK
    })
}
unsafe fn output_valid(p: *mut Pcm, s: *mut Spec) -> bool {
    !p.is_null()
        && !s.is_null()
        && unsafe {
            (*p).size as usize == size_of::<Pcm>()
                && (*s).size as usize == size_of::<Spec>()
                && matches!((*p).reserved, 0 | F32 | F64)
                && !(*p).data.is_null()
                && (*p).capacity_bytes >= 64
                && (*p).capacity_bytes <= 8 * 1024 * 1024
        }
}
unsafe extern "C" fn read(id: u64, p: *mut Pcm, spec: *mut Spec) -> u32 {
    boundary(|| {
        if !unsafe { output_valid(p, spec) } {
            return CAPACITY;
        }
        unsafe{(*p).frames=0;}
        serial(id, |s, state| {
            if s.cancel.load(Ordering::Acquire) {
                return Err(Fault::new(CANCELED, "Canceled"));
            }
            if state.decoder.is_none() {
                state.decoder = Some(Decoder::with_owner(state.source, s, state.kind)?);
            }
            unsafe { state.decoder.as_mut().unwrap().read(&mut *p, &mut *spec) }
        })
    })
}
unsafe extern "C" fn seek(id: u64, frame: u64) -> u32 {
    boundary(|| {
        serial(id, |s, state| {
            if state.decoder.is_none() {
                state.decoder = Some(Decoder::with_owner(state.source, s, state.kind)?);
            }
            state.decoder.as_mut().unwrap().seek(frame)
        })
    })
}
unsafe extern "C" fn stream_info(id: u64, info: *mut StreamInfo, spec: *mut Spec) -> u32 {
    boundary(|| {
        if info.is_null()
            || spec.is_null()
            || unsafe {
                (*info).size as usize != size_of::<StreamInfo>()
                    || (*spec).size as usize != size_of::<Spec>()
            }
        {
            return INVALID;
        }
        serial(id, |s, state| {
            if state.decoder.is_none() {
                state.decoder = Some(source_publication::initialize(s,state.source,state.kind)?);
            }
            source_publication::validate(s,state)?;
            let d = state.decoder.as_ref().unwrap();
            unsafe {
                *info = d.info;
                (*info).integrity_status = d.integrity_status();
                *spec = d.spec;
            }
            Ok(OK)
        })
    })
}
unsafe extern "C" fn drain(id: u64, p: *mut Pcm, spec: *mut Spec) -> u32 {
    boundary(|| {
        if !unsafe { output_valid(p, spec) } {
            return CAPACITY;
        }
        serial(id, |_, state| {
            let Some(d) = state.decoder.as_mut() else {
                return Ok(INVALID);
            };
            if !d.at_demux_eof() {
                return Ok(INVALID);
            }
            unsafe { d.read(&mut *p, &mut *spec) }
        })
    })
}
unsafe extern "C" fn cancel(id: u64) -> u32 {
    boundary(|| OWNER.cancel(id))
}
unsafe extern "C" fn close(id: u64) -> u32 {
    boundary(|| OWNER.close(id))
}
unsafe extern "C" fn last_error(id: u64, out: *mut ErrorInfo, text: *mut u8, cap: u32) -> u32 {
    boundary(|| {
        if out.is_null()
            || unsafe { (*out).size } as usize != size_of::<ErrorInfo>()
            || cap > 4096
            || (cap != 0 && text.is_null())
        {
            return INVALID;
        }
        let snapshot = match OWNER.diagnostic(id) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let presented = snapshot.fault.or(snapshot.cleanup);
        let e = presented.as_ref();
        let (status, cause, native, message) = e
            .map(|e| (e.status, e.cause, e.native, e.message))
            .unwrap_or((OK, 0, 0, ""));
        unsafe {
            *out = ErrorInfo {
                size: size_of::<ErrorInfo>() as u32,
                status,
                source_cause: cause,
                native_code: native,
                required_text_bytes: message.len() as u32,
                integrity_status: snapshot.integrity,
                reserved: 0,
            };
        }
        if cap < (message.len() as u32) {
            return CAPACITY;
        }
        if !message.is_empty() {
            unsafe { ptr::copy_nonoverlapping(message.as_ptr(), text, message.len()) };
        }
        OK
    })
}

/// # Safety
/// The caller supplies valid aligned output storage of at least `capacity` bytes
/// and has already admitted/pinned the exact adapter/header/runtime module set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kp_ffmpeg_get_api(version: u32, capacity: u32, out: *mut Api) -> u32 {
    boundary(|| {
        if version != ABI_VERSION {
            return UNSUPPORTED;
        }
        if capacity < size_of::<Api>() as u32 || out.is_null() {
            return CAPACITY;
        }
        if !crate::shared_c_budget::valid(){return UNSUPPORTED;}
        // Identity diagnostics supplement (never replace) the host's pre-load hashes.
        let versions = unsafe {
            (
                ffmpeg_sys_next::avutil_version(),
                ffmpeg_sys_next::avcodec_version(),
                ffmpeg_sys_next::avformat_version(),
            )
        };
        if versions
            != (
                60 << 16 | 8 << 8 | 103,
                62 << 16 | 11 << 8 | 103,
                62 << 16 | 3 << 8 | 103,
            )
        {
            return UNSUPPORTED;
        }
        unsafe {
            *out = Api {
                size: size_of::<Api>() as u32,
                version: ABI_VERSION,
                capabilities: Some(capabilities),
                open: Some(open),
                read: Some(read),
                seek: Some(seek),
                drain: Some(drain),
                cancel: Some(cancel),
                close: Some(close),
                last_error: Some(last_error),
                stream_info: Some(stream_info),
            };
        }
        OK
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn no_read(
        _: *mut std::ffi::c_void,
        _: u64,
        _: *mut u8,
        _: u32,
        _: *mut u32,
        _: *mut u64,
    ) -> u32 {
        panic!("must never read")
    }
    #[test]
    fn panic_poison_close_and_callback_lifetime() {
        let src = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: ptr::null_mut(),
            read_at: Some(no_read),
            length: 0,
        };
        let mut id = 0;
        assert_eq!(unsafe { open(&src, WAV, &mut id) }, OK);
        assert_eq!(
            serial(id, |_, _| panic!("injected adapter panic")),
            INTERNAL
        );
        assert_eq!(serial(id, |_, _| Ok(OK)), POISONED);
        let mut error = ErrorInfo {
            size: size_of::<ErrorInfo>() as u32,
            ..Default::default()
        };
        let mut text = [0u8; 128];
        assert_eq!(
            unsafe { last_error(id, &mut error, text.as_mut_ptr(), 128) },
            OK
        );
        assert_eq!(error.status, POISONED);
        assert_eq!(unsafe { close(id) }, OK);
        assert_eq!(unsafe { cancel(id) }, INVALID);
    }
    #[test]
    fn table_negotiation_has_no_partial_write() {
        let mut a = Api {
            version: 777,
            ..Default::default()
        };
        assert_eq!(
            unsafe { kp_ffmpeg_get_api(0, size_of::<Api>() as u32, &mut a) },
            UNSUPPORTED
        );
        assert_eq!(a.version, 777);
        assert_eq!(
            unsafe { kp_ffmpeg_get_api(ABI_VERSION, 1, &mut a) },
            CAPACITY
        );
        assert_eq!(a.version, 777);
    }
    #[test]
    fn rust_layout_matches_compiled_c_header() {
        assert_eq!(size_of::<Source>(), 32);
        assert_eq!(size_of::<Spec>(), 32);
        assert_eq!(size_of::<Pcm>(), 40);
        assert_eq!(size_of::<Capabilities>(), 40);
        assert_eq!(size_of::<ErrorInfo>(), 32);
        assert_eq!(size_of::<Api>(), 80);
        assert_eq!(size_of::<StreamInfo>(), 80);
    }
    #[test]
    fn frame_allocation_failure_is_sticky_and_retires() {
        use std::sync::atomic::AtomicU32;
        unsafe extern "C" fn source_read(
            context: *mut std::ffi::c_void,
            _: u64,
            _: *mut u8,
            _: u32,
            actual: *mut u32,
            cause: *mut u64,
        ) -> u32 {
            unsafe { &*context.cast::<AtomicU32>() }.fetch_add(1, Ordering::Relaxed);
            unsafe {
                *actual = 0;
                *cause = 0x12345678;
            }
            IO
        }
        let calls = AtomicU32::new(0);
        let src = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (&calls as *const AtomicU32).cast_mut().cast(),
            read_at: Some(source_read),
            length: 128,
        };
        let mut id = 0;
        assert_eq!(unsafe { open(&src, WAV, &mut id) }, OK);
        let mut bytes = [0xa5; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: 0,
            data: bytes.as_mut_ptr(),
            capacity_bytes: 128,
            frames: 77,
            representation: 0,
            start_frame: 0,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let before = decode::frame_allocation_attempts();
        decode::fail_next_frame_allocation();
        assert_eq!(unsafe { read(id, &mut pcm, &mut spec) }, LIMIT);
        assert_eq!(decode::frame_allocation_attempts(), before + 1);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert!(bytes.iter().all(|b| *b == 0xa5));
        assert_eq!(pcm.frames, 77);
        assert_eq!(OWNER.counts().bytes, 0);
        assert_eq!(unsafe { read(id, &mut pcm, &mut spec) }, LIMIT);
        assert_eq!(unsafe { drain(id, &mut pcm, &mut spec) }, LIMIT);
        assert_eq!(unsafe { seek(id, 0) }, LIMIT);
        assert_eq!(unsafe { cancel(id) }, OK);
        assert_eq!(unsafe { read(id, &mut pcm, &mut spec) }, LIMIT);
        let mut error = ErrorInfo {
            size: size_of::<ErrorInfo>() as u32,
            ..Default::default()
        };
        let mut text = [0; 64];
        assert_eq!(
            unsafe { last_error(id, &mut error, text.as_mut_ptr(), 64) },
            OK
        );
        assert_eq!(error.status, LIMIT);
        assert_eq!(error.source_cause, 0);
        assert_eq!(error.native_code, 0);
        assert_eq!(
            &text[..error.required_text_bytes as usize],
            b"Frame allocation"
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert_eq!(decode::frame_allocation_attempts(), before + 1);
        assert_eq!(unsafe { close(id) }, OK);
        assert_eq!(unsafe { cancel(id) }, INVALID);
        let mut next = 0;
        assert_eq!(unsafe { open(&src, WAV, &mut next) }, OK);
        assert_ne!(id, next);
        // A real frame allocation now succeeds and reaches the source callback;
        // its independent injected I/O cause proves the failed owner is retired.
        assert_eq!(unsafe { read(next, &mut pcm, &mut spec) }, IO);
        assert_eq!(decode::frame_allocation_attempts(), before + 2);
        assert!(calls.load(Ordering::Relaxed) > 0);
        assert_eq!(
            unsafe { last_error(next, &mut error, text.as_mut_ptr(), 64) },
            OK
        );
        assert_eq!(error.status, IO);
        assert_eq!(error.source_cause, 0x12345678);
        assert_eq!(unsafe { close(next) }, OK);
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use std::sync::mpsc;
    struct Held {
        entered: mpsc::SyncSender<()>,
        release: mpsc::Receiver<()>,
    }
    unsafe extern "C" fn held_read(
        context: *mut std::ffi::c_void,
        _: u64,
        _: *mut u8,
        _: u32,
        actual: *mut u32,
        cause: *mut u64,
    ) -> u32 {
        let h = unsafe { &*context.cast::<Held>() };
        unsafe {
            *actual = 0;
            *cause = 23;
        }
        h.entered.send(()).unwrap();
        h.release.recv().unwrap();
        CANCELED
    }
    #[test]
    fn admitted_callback_cancel_busy_close_and_original_worker_join() {
        let (entered, observe) = mpsc::sync_channel(0);
        let (release, resume) = mpsc::sync_channel(0);
        let mut held = Box::new(Held {
            entered,
            release: resume,
        });
        let source = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (&mut *held as *mut Held).cast(),
            read_at: Some(held_read),
            length: 128,
        };
        let mut id = 0;
        assert_eq!(unsafe { open(&source, AUTO, &mut id) }, OK);
        let worker = std::thread::spawn(move || {
            let mut data = [0xa5; 128];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: 0,
                data: data.as_mut_ptr(),
                capacity_bytes: 128,
                frames: 77,
                representation: 0,
                start_frame: 0,
            };
            let mut spec = Spec {
                size: size_of::<Spec>() as u32,
                ..Spec::default()
            };
            let status = unsafe { read(id, &mut pcm, &mut spec) };
            assert_eq!(pcm.frames, 77);
            assert!(data.iter().all(|b| *b == 0xa5));
            status
        });
        observe
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert_eq!(unsafe { cancel(id) }, OK);
        assert_eq!(unsafe { close(id) }, BUSY);
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), CANCELED);
        assert_eq!(unsafe { close(id) }, OK);
        drop(held);
        assert_eq!(unsafe { cancel(id) }, INVALID);
    }
}

#[cfg(test)]
mod s1a_tests;

#[cfg(test)]
mod s1a_closeout_tests;
#[cfg(feature = "backend-verification")]
mod s1a_verification;

#[cfg(test)]
mod ogg_readout_tests;

mod ogg_structures;
#[cfg(test)]
mod ogg_structures_tests;

#[cfg(test)]
mod ogg_extradata_tests;

mod codec_extradata;
#[cfg(test)]
mod codec_extradata_tests;

mod packet_properties;
#[cfg(test)]
mod packet_properties_tests;

mod packet_skip;
#[cfg(test)]
mod packet_skip_tests;

#[cfg(test)]
mod packet_copies_tests;

#[cfg(test)]
mod packet_ownerless_tests;

#[cfg(test)]mod packet_props_tests;

mod frame_descriptor;
#[cfg(test)]mod frame_descriptor_tests;

mod frame_array;
#[cfg(test)]mod frame_array_tests;

mod frame_backing;
#[cfg(test)]mod frame_backing_tests;

mod codec_private;
#[cfg(test)]mod codec_private_tests;

mod aac_elements;
#[cfg(test)]mod aac_elements_tests;

mod alac_scratch;
#[cfg(test)]mod alac_scratch_tests;

mod flac_scratch;
#[cfg(test)]mod flac_scratch_tests;

mod wavpack_blocks;
#[cfg(test)]mod wavpack_blocks_tests;

mod wavpack_table;
#[cfg(test)]mod wavpack_table_tests;

mod wavpack_pcm;
#[cfg(test)]mod wavpack_pcm_tests;

mod wavpack_controls;
#[cfg(test)]mod wavpack_controls_tests;

mod mov_index;
#[cfg(feature="backend-verification")]mod mov_index_verification;
#[cfg(test)]mod mov_index_tests;
mod demux_tables;
#[cfg(test)]mod demux_tables_tests;
mod stream_objects;
#[cfg(test)]mod stream_objects_tests;
mod mov_framepool;
mod mov_pcm;
mod mov_controls;
#[cfg(test)]mod mov_audio_tests;
mod flac_pcm;
mod flac_controls;
#[cfg(test)]mod flac_pcm_tests;
mod flac_framepool;
#[cfg(test)]mod flac_framepool_tests;
mod wavpack_framepool;
#[cfg(test)]mod wavpack_framepool_tests;

mod wavpack_arrays;
#[cfg(test)]mod wavpack_arrays_tests;

#[cfg(test)]mod mov_duration_tests;

#[cfg(test)]mod mov_duration_rejection_tests;

/// Fixed preparatory geometry only; no source/native operation or dispatch.
pub fn reqopt_source_authority_layout()->[usize;10]{[size_of::<reqopt_authority::Family>(),size_of::<reqopt_authority::Cap>(),size_of::<backing::Counts>(),size_of::<backing::Ledger>(),size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),size_of::<reqopt_authority::Borrow>(),size_of::<reqopt_native::Host>(),size_of::<reqopt_native::Storage>()]}

#[cfg(feature="backend-verification")]
pub mod worker_stack_diagnostic;

#[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
pub mod external_lifecycle;

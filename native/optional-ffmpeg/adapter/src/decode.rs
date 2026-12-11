//! Generic in-process decoding of admitted read-only sources. No path/URL opens.
//! Native auto-skip owns codec delay/padding; unqualified pairs stay fenced.
use ffmpeg_next as ffmpeg;
use ffmpeg_sys_next as sys;
#[cfg(test)]
use std::sync::{Arc, atomic::AtomicBool};
#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_adts_envelope_20261102.rs"]
mod adts_envelope_tests;
#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_aac_crc_adapter_20261102.rs"]
mod crc_adapter_controls;
#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_opus_preprobe_20261102.rs"]
mod opus_preprobe;
use kouphonic_ffmpeg_abi::*;
#[path = "original_profile.rs"]
mod original_profile;
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::atomic::Ordering,
};

// FLAC promoted after exact r3 Debug/optimized G1 acceptance and owner authority.
pub const PRODUCTION_CODECS: u64 = CAP_ALAC | CAP_AAC | CAP_OPUS | CAP_WAVPACK | CAP_FLAC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub status: u32,
    pub cause: u64,
    pub native: i32,
    pub message: &'static str,
}
impl Fault {
    pub fn new(status: u32, message: &'static str) -> Self {
        Self {
            status,
            cause: 0,
            native: 0,
            message,
        }
    }
}
type Result<T> = std::result::Result<T, Fault>;

pub(super) fn envelope_fault(e: crate::source_envelope::Error) -> Fault {
    Fault::new(
        if e.class() == crate::source_envelope::Class::Unsupported {
            UNSUPPORTED
        } else {
            INVALID
        },
        "ID3 source envelope",
    )
}

pub(super) fn opus_fault(e: crate::opus_header::Error) -> Fault {
    use crate::opus_header::Kind;
    Fault::new(
        match e.kind {
            Kind::Invalid => INVALID,
            Kind::Unsupported => UNSUPPORTED,
            Kind::Limit => LIMIT,
        },
        e.message,
    )
}

fn select_audio_packet(packet: &mut ffmpeg::Packet, stream_index: usize) -> Result<bool> {
    if packet.stream() != stream_index {
        // FLAC pictures are queued as attached video packets by the demuxer.
        // Discard nonselected packets before enforcing the selected-audio cap.
        // The caller still charges every iteration and checks source work/cancel.
        use ffmpeg::codec::packet::Mut;
        unsafe {
            sys::av_packet_unref(packet.as_mut_ptr());
        }
        return Ok(false);
    }
    if packet.size() > 4 * 1024 * 1024 {
        return Err(Fault::new(LIMIT, "Packet limit"));
    }
    Ok(true)
}

pub(crate) struct Io {
    source: Source,
    // Sole translation owner. Source callbacks always use original physical
    // offsets/length, while AVIO/framing/packet positions remain logical.
    view: crate::source_envelope::SourceView,
    position: u64,
    work: u64,
    requests: u32,
    ogg: Option<crate::ogg::Ogg>,
    adts: Option<crate::adts::Framing>,
    bootstrap: [u8; crate::adts::MAX_BOOTSTRAP],
    bootstrap_len: usize,
    bootstrap_sent: usize,
    physical_eof: bool,
    canceled: crate::backing::Owner,
    error: Option<Fault>,
}
// Original error observations stay separate; Copy projections never retain a guard.
fn packet_error_observation(l:&crate::backing::Ledger,include_cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.packet.primary.or(if include_cleanup{c.packet.retirement}else{None})}
fn pool_error_observation(l:&crate::backing::Ledger)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());crate::opus_pool::fault(&c)}
impl Io {
    fn check(&mut self) -> Result<()> {self.check_packet_cleanup(true)}
    fn check_native_failure(&mut self)->Result<()>{self.check_packet_cleanup(false)}
    fn check_packet_cleanup(&mut self,include_cleanup:bool)->Result<()> {
        #[cfg(feature="backend-verification")]crate::worker_stack_diagnostic::sample_boundary(2000);
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        if let Some(e) = self.canceled.ledger.buffer_fault() { return Err(e); }
        if let Some(e)=packet_error_observation(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=pool_error_observation(self.canceled.ledger){return Err(e);}
        if let Some(e)=crate::aac_tx::fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::aac_elements::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::alac_scratch::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::mov_index::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::demux_tables::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::format_url::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::format_default::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::format_packets::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::mov_stream_private::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::format_private::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::stream_objects::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::mov_framepool::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::mov_pcm::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::mov_controls::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::flac_pcm::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::flac_controls::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::flac_framepool::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e)=crate::wavpack_arrays::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::wavpack_framepool::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::wavpack_controls::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::wavpack_pcm::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::wavpack_table::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::wavpack_blocks::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if let Some(e) = crate::flac_scratch::ledger_fault(self.canceled.ledger,include_cleanup){return Err(e);}
        if self.canceled.load(Ordering::Acquire) {
            return Err(Fault::new(CANCELED, "Canceled"));
        }
        Ok(())
    }
}
pub(crate) unsafe extern "C" fn read_io(opaque: *mut c_void, out: *mut u8, n: i32) -> i32 {
    let io = unsafe { &mut *opaque.cast::<Io>() };
    match catch_unwind(AssertUnwindSafe(|| {
        if io.canceled.ledger.buffer_fault().is_some() { return -12; }
        if io.error.is_some() {
            return -5;
        }
        if io.canceled.load(Ordering::Acquire) {
            return sys::AVERROR_EXIT;
        }
        if n <= 0 {
            io.error = Some(Fault::new(INTERNAL, "Invalid AVIO request"));
            return -5;
        }
        if io.adts.is_some() && io.bootstrap_sent < io.bootstrap_len {
            let take = (io.bootstrap_len - io.bootstrap_sent).min(n as usize);
            unsafe {
                ptr::copy_nonoverlapping(io.bootstrap.as_ptr().add(io.bootstrap_sent), out, take);
            }
            io.bootstrap_sent += take;
            io.position += take as u64;
            return take as i32;
        }
        let cap = u64::from((n as u32).min(32768))
            .min(io.view.logical_length().saturating_sub(io.position)) as u32;
        if cap == 0 && io.adts.is_none() {
            return sys::AVERROR_EOF;
        }
        let eof_probe = cap == 0;
        if eof_probe && io.physical_eof {
            return sys::AVERROR_EOF;
        }
        let cap = if eof_probe { 1 } else { cap };
        if io.requests >= 65536 || io.work >= 64 * 1024 * 1024 {
            io.error = Some(Fault::new(LIMIT, "Operation read budget"));
            return -5;
        }
        io.requests += 1;
        let cap = cap.min((64 * 1024 * 1024 - io.work) as u32);
        let mut actual = 0;
        let mut cause = 0;
        let physical = match io.view.physical_range(io.position, 0) {
            Ok(offset) => offset,
            Err(error) => {
                io.error = Some(envelope_fault(error));
                return -5;
            }
        };
        let status = unsafe {
            (io.source.read_at.unwrap())(
                io.source.context,
                physical,
                out,
                cap,
                &mut actual,
                &mut cause,
            )
        };
        if actual > cap || (status == OK && actual == 0) || (status != OK && actual != 0) {
            io.error = Some(Fault::new(INTERNAL, "Invalid host read result"));
            return -5;
        }
        if eof_probe {
            if status != EOF || actual != 0 {
                io.error = Some(Fault {
                    status: if status == CANCELED { CANCELED } else { IO },
                    cause,
                    native: 0,
                    message: "ADTS physical EOF not confirmed",
                });
                return -5;
            }
            if let Err(e) = io.adts.as_mut().unwrap().finish_at_eof(io.position) {
                io.error = Some(adts_fault(e));
                return -5;
            }
            io.physical_eof = true;
            return sys::AVERROR_EOF;
        }
        if status == OK {
            if let Some(adts) = io.adts.as_mut()
                && let Err(e) = adts.update(io.position, unsafe {
                    std::slice::from_raw_parts(out, actual as usize)
                })
            {
                io.work += u64::from(actual); // Completed failing validation read is still work.
                io.error = Some(adts_fault(e));
                return -5;
            }
            if let Some(ogg) = io.ogg.as_mut()
                && let Err(fault) =
                    ogg.update(unsafe { std::slice::from_raw_parts(out, actual as usize) })
            {
                io.error = Some(fault);
                return -5;
            }
            io.work += u64::from(actual);
            io.position += u64::from(actual);
            actual as i32
        } else if status == EOF && io.position == io.view.logical_length() {
            sys::AVERROR_EOF
        } else {
            io.error = Some(Fault {
                status: if status == CANCELED { CANCELED } else { IO },
                cause,
                native: 0,
                message: "Host source read failed or premature EOF",
            });
            if status == CANCELED {
                sys::AVERROR_EXIT
            } else {
                -5
            }
        }
    })) {
        Ok(v) => v,
        Err(_) => {
            io.error = Some(Fault::new(POISONED, "Adapter AVIO callback panic"));
            -5
        }
    }
}
pub(crate) unsafe extern "C" fn seek_io(opaque: *mut c_void, offset: i64, whence: i32) -> i64 {
    let io = unsafe { &mut *opaque.cast::<Io>() };
    catch_unwind(AssertUnwindSafe(|| {
        if io.canceled.load(Ordering::Acquire) {
            return i64::from(sys::AVERROR_EXIT);
        }
        let w = whence & !sys::AVSEEK_FORCE;
        if io.ogg.is_some() {
            return -38;
        }
        if w == sys::AVSEEK_SIZE {
            return i64::try_from(io.view.logical_length()).unwrap_or(-22);
        }
        if io.adts.is_some() {
            // Size knowledge never grants random ADTS AVIO seeks. Public
            // presentation seeking reconstructs against the original source.
            return -38;
        }
        let base = match w {
            0 => 0,
            1 => io.position as i64,
            2 => io.view.logical_length() as i64,
            _ => return -22,
        };
        match base
            .checked_add(offset)
            .filter(|p| *p >= 0 && *p as u64 <= io.view.logical_length())
        {
            Some(p) => {
                io.position = p as u64;
                p
            }
            None => -22,
        }
    }))
    .unwrap_or_else(|_| {
        io.error = Some(Fault::new(POISONED, "Adapter seek callback panic"));
        -5
    })
}
unsafe extern "C" fn interrupt(opaque: *mut c_void) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        i32::from(
            unsafe { &*opaque.cast::<Io>() }
                .canceled
                .load(Ordering::Acquire),
        )
    }))
    .unwrap_or(1)
}
pub struct Decoder {
    codec: Option<crate::codec_root::CodecRoot<ffmpeg::decoder::Audio>>,
    input: Option<NativeInput>,
    avio: crate::avio_root::AvioRoot,
    io: crate::backing::Backing<Io>,
    packet: ffmpeg::Packet,
    frame: crate::frame_root::FrameRoot,
    pending: bool,
    eof: bool,
    drain: bool,
    ended: bool,
    offset: usize,
    position: u64,
    pub spec: Spec,
    pub info: StreamInfo,
    kind: u32,
    integrity: Option<crate::integrity::Integrity>,
    seek_anchor: Option<u64>,
    padding_discarded: usize,
    aac_presentation: Option<crate::mp4_presentation::Aac>,
    aac_configuration: Option<crate::aac_configuration::Configuration>,
    aac_initial_pending: bool,
    aac_raw_next: u64,
    alac_presentation: Option<crate::mp4_presentation::Alac>,
    alac_pending_frame: Option<crate::mp4_presentation::AlacPacket>,
    alac_frame_start: u64,
    opus_pre_skip: u32,
    flac_timeline: crate::flac_timeline::Timeline,
    flac_pending_samples: Option<u32>,
    wavpack_pending: Option<crate::admission::WavpackPacket>,
    wavpack_source: Option<crate::wavpack::SourceFacts>,
    wavpack_next_byte: Option<u64>,
    adts_timeline: crate::adts::Timeline,
    adts_packet_offset: u64,
    adts_packet_frames: u64,
    adts_packet_transports: u64,
    adts_pce: Option<crate::adts::Pce>,
    adts_origin: Option<crate::source_envelope::Observation>,
    opus_header: Option<crate::opus_header::Header>,
    opus_work: crate::opus_header::Work,
}
// All native pointers/boxed callbacks move only with their sole serial owner.
unsafe impl Send for Decoder {}
impl Drop for Decoder {
    fn drop(&mut self) {
        drop(self.codec.take());
        drop(self.input.take());
        let _ = self.avio.retire();
    }
}

// The pinned wrapper stores av_frame_alloc's result without checking NULL.
// Keep its owning destructor, but admit the pointer before any frame method or
// further decoder initialization. The test-only seam supplies the same NULL
// wrapper outcome without memory pressure or replacing a native allocator.
pub(crate) fn allocate_frame() -> ffmpeg::frame::Audio {
    #[cfg(test)]
    {
        FRAME_ALLOC_ATTEMPTS.with(|n| n.set(n.get() + 1));
        if FAIL_NEXT_FRAME_ALLOC.with(|fail| fail.replace(false)) {
            // Pinned Frame::drop unconditionally calls null-safe av_frame_free.
            return unsafe { ffmpeg::frame::Audio::wrap(ptr::null_mut()) };
        }
    }
    ffmpeg::frame::Audio::empty()
}
#[cfg(test)]
std::thread_local! {
    static FAIL_NEXT_FRAME_ALLOC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FRAME_ALLOC_ATTEMPTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static CANCEL_SEEK_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CANCEL_AAC_END_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CANCEL_ALAC_END_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
pub(super) fn fail_next_frame_allocation() {
    FAIL_NEXT_FRAME_ALLOC.with(|fail| assert!(!fail.replace(true)));
}
#[cfg(test)]
pub(super) fn frame_allocation_attempts() -> u32 {
    FRAME_ALLOC_ATTEMPTS.with(std::cell::Cell::get)
}
impl Decoder {
    #[cfg(test)]pub fn test_index_format_ptr(&mut self)->*mut sys::AVFormatContext{self.input.as_mut().unwrap().as_mut_ptr()}

    // Retire in the original codec-then-input order while preserving the exact
    // input failure; Drop alone cannot return that failure to a replacement path.
    fn retire_codec_and_input(&mut self) -> Result<()> {
        let codec_retired = match self.codec.take() {
            Some(mut codec) => codec.retire(),
            None => Ok(()),
        };
        let retired = match self.input.take() {
            Some(mut input) => input.0.retire(),
            None => Ok(()),
        };
        codec_retired?;
        retired?;
        if self.io.canceled.ledger.counts().faulted {
            return Err(Fault::new(POISONED,"Format retirement ledger"));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn test_avio_buffer_control(&mut self, action:u32, size:i32)->Result<()> {
        let code=unsafe{crate::avio_buffers::kp_avio_buffer_control(self.avio.as_ptr(),action,size)};
        self.io.check()?;
        if code<0{return Err(native(code));}Ok(())
    }

    #[cfg(any(test,feature="backend-verification"))]
    pub(crate) fn owned_packet_cow(&mut self)->Result<()> {
        use ffmpeg::codec::packet::{Mut,Ref};
        let mut hold=ffmpeg::Packet::empty();
        let code=unsafe{sys::av_packet_ref(hold.as_mut_ptr(),self.packet.as_ptr())};
        if code<0{return Err(native(code));}
        let code=unsafe{sys::av_packet_make_writable(self.packet.as_mut_ptr())};
        drop(hold);
        if code<0{if let Some(e)=self.io.canceled.ledger.counts().packet.primary{return Err(e);}return Err(native(code));}
        self.io.check()?;
        #[cfg(test)]crate::packet_payload::FORCE_SEEN.with(|v|v.set(v.get()+1));
        Ok(())
    }
    #[cfg(feature="backend-verification")]
    pub(crate) fn verification_packet_successor(&mut self)->Result<()> {
        use ffmpeg::codec::packet::{Mut,Ref};
        let mut original=ffmpeg::Packet::empty();
        self.input.as_mut().unwrap().read(&mut original).map_err(|e|native(e.into()))?;
        self.io.check()?;
        let mut copy=ffmpeg::Packet::empty();
        let code=unsafe{sys::av_packet_ref(copy.as_mut_ptr(),original.as_ptr())};
        if code<0{return Err(native(code));}
        let code=unsafe{sys::av_packet_make_writable(copy.as_mut_ptr())};
        drop(original);drop(copy);
        if code<0{if let Some(e)=self.io.canceled.ledger.counts().packet.primary{return Err(e);}return Err(native(code));}
        self.io.check()
    }
    #[cfg(any(test,feature="backend-verification"))]pub(crate) fn packet_property_fetch(&mut self)->Result<()>{match self.input.as_mut().unwrap().read(&mut self.packet){Ok(())=>self.io.check(),Err(e)=>{self.io.check_native_failure()?;Err(native(e.into()))}}}
    #[cfg(any(test,feature="backend-verification"))]pub(crate) unsafe fn packet_property_control(&mut self,ty:sys::AVPacketSideDataType,size:usize)->Result<()>{use ffmpeg::codec::packet::Mut;let p=unsafe{sys::av_packet_new_side_data(self.packet.as_mut_ptr(),ty,size)};if p.is_null(){self.io.check_native_failure()?;return Err(native(-12));}self.io.check()}
    #[cfg(any(test,feature="backend-verification"))]pub(crate) unsafe fn packet_ref_control(&mut self,dst:*mut sys::AVPacket)->Result<()>{use ffmpeg::codec::packet::Ref;let code=unsafe{sys::av_packet_ref(dst,self.packet.as_ptr())};if code<0{self.io.check_native_failure()?;return Err(native(code));}self.io.check()}
    #[cfg(any(test,feature="backend-verification"))]pub(crate) unsafe fn packet_props_control(&mut self,dst:*mut sys::AVPacket)->Result<()>{use ffmpeg::codec::packet::Ref;let code=unsafe{sys::av_packet_copy_props(dst,self.packet.as_ptr())};if code<0{self.io.check_native_failure()?;return Err(native(code));}self.io.check()}
    #[cfg(feature="backend-verification")]pub(crate) fn packet_props_replace_control(&mut self)->Result<()>{use ffmpeg::codec::packet::Mut;let mut q=ffmpeg::Packet::empty();unsafe{self.packet_props_control(q.as_mut_ptr())?;}self.packet=q;self.io.check()}
    #[cfg(feature="backend-verification")]pub(crate) fn packet_copy_replace_control(&mut self)->Result<()>{use ffmpeg::codec::packet::Mut;let mut q=ffmpeg::Packet::empty();unsafe{self.packet_ref_control(q.as_mut_ptr())?;}self.packet=q;self.io.check()}
    #[cfg(any(test,feature="backend-verification"))]pub(crate) fn ownerless_cleanup_control(&mut self,mode:u32)->Result<()>{use ffmpeg::codec::packet::Mut;unsafe extern "C"{fn kp_packet_properties_registry_cleanup_v1(p:*mut sys::AVPacket,mode:u32)->i32;}let code=unsafe{kp_packet_properties_registry_cleanup_v1(self.packet.as_mut_ptr(),mode)};if code<0{self.io.check_native_failure()?;return Err(native(code));}self.io.check()}
    #[cfg(test)]pub(crate) fn assembly_ptr(&mut self)->*mut sys::AVFormatContext{self.input.as_mut().unwrap().0.as_ptr()}
    #[cfg(any(test,feature="backend-verification"))]pub(crate) fn assembly_control(&mut self,action:u32,out:*mut u32)->Result<()> {
        let code=unsafe{crate::ogg_assembly::kp_ogg_assembly_control_v1(self.input.as_mut().unwrap().0.as_ptr(),action,out)};
        if code<0 {self.io.check_native_failure()?;return Err(native(code));}self.io.check()
    }
    #[cfg(any(test,feature="backend-verification"))]pub(crate) unsafe fn frame_array_control(&mut self,frame:*mut sys::AVFrame)->Result<()>{use ffmpeg::codec::packet::Ref;unsafe extern "C"{fn kp_packet_properties_frame_array_control_v1(f:*mut sys::AVFrame,p:*const sys::AVPacket)->i32;}let code=unsafe{kp_packet_properties_frame_array_control_v1(frame,self.packet.as_ptr())};if code<0{self.io.check_native_failure()?;return Err(native(code));}self.io.check()}
    #[cfg(feature="backend-verification")]pub(crate) fn frame_array_successor_attach_control(&mut self)->Result<()>{self.frame_array_attach_control()?;unsafe{for ty in [sys::AVFrameSideDataType::AV_FRAME_DATA_AFD,sys::AVFrameSideDataType::AV_FRAME_DATA_A53_CC]{if sys::av_frame_new_side_data(self.frame.as_mut_ptr(),ty,1).is_null(){self.io.check_native_failure()?;return Err(native(-12));}}}self.io.check()}
    #[cfg(feature="backend-verification")]pub(crate) fn frame_array_attach_control(&mut self)->Result<()>{let f=unsafe{self.frame.as_mut_ptr()};unsafe{self.frame_array_control(f)}}
    #[cfg(any(test,feature="backend-verification"))]
    pub(crate) unsafe fn frame_descriptor_control(&mut self,frame:*mut sys::AVFrame)->Result<()>{use ffmpeg::codec::packet::Ref;unsafe extern "C"{fn kp_packet_properties_frame_new_v1(f:*mut sys::AVFrame,p:*const sys::AVPacket,n:usize,data:*const u8)->*mut sys::AVFrameSideData;}let p=self.packet.as_ptr();let mut bytes=0;let data=unsafe{sys::av_packet_get_side_data(p,sys::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,&mut bytes)};if data.is_null(){return Err(Fault::new(INVALID,"Skip source absent"));}let sd=unsafe{kp_packet_properties_frame_new_v1(frame,p,bytes,data)};if sd.is_null(){self.io.check_native_failure()?;return Err(native(-12));}unsafe{ptr::copy_nonoverlapping(data,(*sd).data,bytes)};self.io.check()}
    #[cfg(feature="backend-verification")]
    pub(crate) fn frame_descriptor_attach_control(&mut self)->Result<()>{{let frame=unsafe{self.frame.as_mut_ptr()};unsafe{self.frame_descriptor_control(frame)}}}
    #[cfg(test)]pub(crate) unsafe fn test_packet_writable_priority(&mut self,native_code:&mut i32)->Result<()>{use ffmpeg::codec::packet::Mut;let code=unsafe{sys::av_packet_make_writable(self.packet.as_mut_ptr())};*native_code=code;if code<0{self.io.check_native_failure()?;return Err(native(code));}self.io.check()}
    #[cfg(test)]
    pub(crate) fn test_packet_read(&mut self)->Result<()>{self.input.as_mut().unwrap().read(&mut self.packet).map_err(|e|native(e.into()))?;self.io.check()}
    #[cfg(test)]
    pub(crate) unsafe fn test_packet_ptr(&mut self)->*mut sys::AVPacket{use ffmpeg::codec::packet::Mut;self.packet.as_mut_ptr()}
    #[cfg(test)]
    pub(crate) fn test_last_props(&mut self)->*const sys::AVPacket{unsafe extern "C"{fn kp_packet_properties_codec_last_v1(c:*const sys::AVCodecContext)->*const sys::AVPacket;}unsafe{kp_packet_properties_codec_last_v1(self.codec.as_mut().unwrap().as_mut_ptr())}}
    #[cfg(test)]
    pub(crate) fn test_codec_ptr(&mut self)->*mut sys::AVCodecContext{unsafe{self.codec.as_mut().unwrap().as_mut_ptr()}}
    #[cfg(test)]
    pub(crate) fn test_frame_pool_ref(&mut self)->*mut c_void{unsafe{crate::frame_pool::kp_libopus_frame_pool_ref_v1(self.codec.as_mut().unwrap().as_mut_ptr())}}
    #[cfg(test)]
    pub(crate) fn test_retire_parent(&mut self)->Result<()>{self.retire_codec_and_input()}
    #[cfg(test)]
    pub(crate) fn test_force_opus_pool_native_shape(&mut self){unsafe{(*self.codec.as_mut().unwrap().as_mut_ptr()).sample_fmt=sys::AVSampleFormat::AV_SAMPLE_FMT_S16;}}
    #[cfg(any(test,feature="backend-verification"))]
    pub(crate) fn owned_frame_cow(&mut self)->Result<()> {
        struct Held(*mut sys::AVBufferRef);
        impl Drop for Held{fn drop(&mut self){unsafe{sys::av_buffer_unref(&mut self.0)}}}
        unsafe {
            let f=self.frame.as_mut_ptr();let old=(*f).buf[0];
            if self.codec.is_none()||(*self.codec.as_mut().unwrap().as_mut_ptr()).codec_id!=sys::AVCodecID::AV_CODEC_ID_OPUS||old.is_null()||(*f).format!=sys::AVSampleFormat::AV_SAMPLE_FMT_FLT as i32||(*f).extended_data.is_null()||(&(*f).data)[1..].iter().any(|p|!p.is_null()) {return Err(Fault::new(POISONED,"COW frame shape"));}
            let offset=((*f).data[0] as usize).checked_sub((*old).data as usize).filter(|n|*n<(*old).size).ok_or(Fault::new(POISONED,"COW frame view"))?;
            let held=Held(sys::av_buffer_ref(old));
            if held.0.is_null(){return Err(crate::opus_pool::fault(&self.io.canceled.ledger.counts()).unwrap_or(Fault{status:LIMIT,cause:0,native:-12,message:"COW clone allocation"}));}
            let code=sys::av_buffer_make_writable(&mut (*f).buf[0]);
            if code>=0{let data=(*(*f).buf[0]).data.add(offset);(*f).data[0]=data;*(*f).extended_data=data;}
            drop(held);
            let c=self.io.canceled.ledger.counts();
            if let Some(e)=c.opus_pools.primary{return Err(e);}
            if code<0{return Err(Fault{status:LIMIT,cause:0,native:code,message:"COW native allocation"});}
            if let Some(e)=c.opus_pools.retirement{return Err(e);}
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) unsafe fn test_frame_ptr(&mut self)->*mut sys::AVFrame{unsafe{self.frame.as_mut_ptr()}}
    #[cfg(test)]
    pub(crate) fn test_publication(&self) -> (u64,u64) { (self.position,self.info.segment_revision) }
    #[cfg(test)]
    pub fn new(source: Source, canceled: std::sync::Arc<AtomicBool>, kind: u32) -> Result<Self> {
        Self::with_owner(source, crate::backing::Owner::testing(canceled), kind)
    }
    pub(crate) fn with_owner(
        source: Source,
        canceled: crate::backing::Owner,
        kind: u32,
    ) -> Result<Self> {
        Self::new_edit_mode(source, canceled, kind, None, (0, 0))
    }
    #[cfg(test)]
    pub(crate) fn reqopt_preparatory(source:Source,owner:crate::backing::Owner,kind:u32,guard:&mut crate::reqopt_open::OpenGuard)->Result<Self>{
        guard.check_source(source,owner)?;
        let result=Self::new_edit_mode_inner(source,owner,kind,None,(0,0),None,Some(guard));
        let final_result=guard.settle(result.is_ok());
        match result {Err(e)=>Err(e),Ok(d)=>{final_result?;Ok(d)}}
    }
    pub(crate) fn reqopt_source(source:Source,owner:crate::backing::Owner,kind:u32,r:crate::reqopt_lazy::Ref)->Result<Self>{Self::new_edit_mode_inner(source,owner,kind,None,(0,0),Some(r),#[cfg(test)] None)}
    pub(crate) fn reqopt_retire(mut self)->Result<()>{let result=self.retire_codec_and_input();drop(self);result}
    // Bounded late observation of this original selected decoder. No callback,
    // source reopen, Counts copy or native constructor is made by this check.
    pub(super) fn reqopt_c6_validate(&mut self,cap:&crate::reqopt_authority::Cap)->Result<usize>{
        use crate::reqopt_authority as a;
        self.io.check()?;
        let o=self.io.canceled;
        let selected={let c=o.ledger.0.lock().map_err(|_|Fault::new(POISONED,"C6 selected mutex"))?;
            if !a::matches(o.ledger,c.generation,c.reqopt,cap)||o.generation!=c.generation||
                c.reqopt.thread!=a::current_thread()||self.io.source.context as usize!=c.reqopt.key.context||
                self.io.source.length!=c.reqopt.key.length||self.io.source.flags!=c.reqopt.key.flags||
                self.io.source.size!=size_of::<Source>()as u32||
                self.io.source.read_at.map(|f|f as usize).unwrap_or(0)!=c.reqopt.key.read_at {
                return Err(Fault::new(POISONED,"C6 original source changed"));}
            c.reqopt.selected};
        let Some(selected)=selected else{return if self.info.codec==CODEC_OPUS {self.reqopt_c6_opus_validate()} else {self.reqopt_c6_single_validate()};};
        let (id,plan,configuration)=selected;
        if self.aac_presentation!=Some(plan)||self.aac_configuration!=Some(configuration)||
            self.info.container!=MP4||self.info.codec!=CODEC_AAC_LC||self.info.profile!=1||
            self.spec.sample_rate!=configuration.rate||self.spec.channels!=configuration.channels||
            self.spec.speaker_mask!=configuration.mask||self.spec.representation!=F32||self.spec.valid_bits!=32 {
            return Err(Fault::new(INVALID,"C6 original selected configuration changed"));}
        let format=self.input.as_mut().ok_or(Fault::new(POISONED,"C6 original input missing"))?.as_mut_ptr();
        let codec=unsafe{self.codec.as_ref().ok_or(Fault::new(POISONED,"C6 original codec missing"))?.as_ptr()};
        unsafe {
            if format.is_null()||codec.is_null()||(*format).pb!=self.avio.as_ptr()||
                (*format).nb_streams!=self.info.stream_count||self.info.stream_index>=(*format).nb_streams||
                (*format).streams.is_null(){return Err(Fault::new(POISONED,"C6 original Format changed"));}
            let stream=*(*format).streams.add(self.info.stream_index as usize);
            if stream.is_null()||(*stream).id!=id||(*stream).codecpar.is_null(){return Err(Fault::new(INVALID,"C6 selected stream changed"));}
            let p=(*stream).codecpar;
            if (*p).codec_id!=sys::AVCodecID::AV_CODEC_ID_AAC||(*p).profile!=1||
                (*p).extradata.is_null()||!(2..=256*1024).contains(&(*p).extradata_size)||
                crate::aac_configuration::parse(std::slice::from_raw_parts((*p).extradata,(*p).extradata_size as usize))?!=configuration||
                (*codec).codec_id!=sys::AVCodecID::AV_CODEC_ID_AAC||(*codec).profile!=1||
                (*codec).sample_rate!=configuration.rate as i32||
                (*codec).ch_layout.order!=sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE||
                (*codec).ch_layout.nb_channels!=configuration.channels as i32||(*codec).ch_layout.u.mask!=configuration.mask||
                (*codec).sample_fmt!=sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP {
                return Err(Fault::new(INVALID,"C6 actual selected native facts changed"));}
        }
        self.io.check()?;
        Ok(format as usize)
    }
    // Opus has one real constructor. Authenticate its original ID page,
    // demux descriptor, actual libopus codec and committed native state instead
    // of pretending it selected/reopened an AAC stream.
    fn reqopt_opus_anchor_supported(&self)->bool{
        self.info.container==OGG&&self.info.codec==CODEC_OPUS&&self.info.profile==0&&
        self.info.stream_count==1&&self.info.stream_index==0&&self.info.default_audio_count<=1&&
        self.opus_header.is_some_and(|h|h.version<16&&((h.family==0&&h.packet_bytes>=19&&matches!(h.channels,1|2))||
            (h.family==1&&h.packet_bytes>=21+u32::from(h.channels)&&(1..=8).contains(&h.channels))))&&
        self.spec.sample_rate==48000&&self.opus_header.is_some_and(|h|self.spec.channels==u32::from(h.channels)&&self.spec.speaker_mask==h.mask())&&
        self.spec.representation==F32&&self.spec.valid_bits==32
    }
    pub(super) fn reqopt_gate_initial_seek(&mut self){
        self.info.flags&=!(SEEK_ORIGIN_PREROLL|SEEK_INDEXED_PREROLL);
        if self.reqopt_opus_anchor_supported() || matches!((self.info.container,self.info.codec),
            (MP4,CODEC_AAC_LC|CODEC_ALAC)|(ADTS,CODEC_AAC_LC)|(FLAC,CODEC_FLAC)|(WAVPACK,CODEC_WAVPACK)) {
            self.info.flags|=SEEK_ORIGIN_PREROLL;
        }
    }
    fn reqopt_c6_opus_validate(&mut self)->Result<usize>{
        let header=self.opus_header.ok_or(Fault::new(UNSUPPORTED,"C6 constructor profile unqualified"))?;
        // The full original ID page remains the demux/source authority. Only
        // the codec-owned family0 copy drops opaque minor-version extensions
        // so libopus cannot mistake them for explicit stream/mapping fields.
        let codec_header=if header.family==0{crate::opus_header::Header{packet_bytes:19,..header}}else{header};
        if self.info.container!=OGG||self.info.codec!=CODEC_OPUS||self.info.profile!=0||
            !self.reqopt_opus_anchor_supported()||
            self.spec.sample_rate!=48000||self.spec.channels!=u32::from(header.channels)||
            self.spec.speaker_mask!=header.mask()||self.spec.representation!=F32||self.spec.valid_bits!=32||
            self.io.ogg.is_none()||self.opus_pre_skip!=u32::from(header.pre_skip)||
            self.aac_presentation.is_some()||self.aac_configuration.is_some(){
            return Err(Fault::new(UNSUPPORTED,"C6 Opus completion scope"));}
        let format=self.input.as_mut().ok_or(Fault::new(POISONED,"C6 Opus input absent"))?.as_mut_ptr();
        let codec=unsafe{self.codec.as_ref().ok_or(Fault::new(POISONED,"C6 Opus codec absent"))?.as_ptr()};
        unsafe{
            if format.is_null()||codec.is_null()||(*format).pb!=self.avio.as_ptr()||
                (*format).nb_streams!=self.info.stream_count||self.info.stream_index>=(*format).nb_streams||
                (*format).streams.is_null(){return Err(Fault::new(POISONED,"C6 Opus original Format changed"));}
            let stream=*(*format).streams.add(self.info.stream_index as usize);
            if stream.is_null()||(*stream).codecpar.is_null(){return Err(Fault::new(INVALID,"C6 Opus selected stream changed"));}
            let p=(*stream).codecpar;
            if (*p).codec_id!=sys::AVCodecID::AV_CODEC_ID_OPUS||(*p).extradata_size!=header.packet_bytes as i32||(*p).extradata.is_null()||
                crate::opus_header::parse(std::slice::from_raw_parts((*p).extradata,header.packet_bytes as usize),header.packet_bytes as usize).map_err(opus_fault)?!=header||
                (*codec).codec_id!=sys::AVCodecID::AV_CODEC_ID_OPUS||(*codec).codec.is_null()||
                std::ffi::CStr::from_ptr((*(*codec).codec).name).to_bytes()!=b"libopus"||
                (*codec).sample_rate!=48000||(*codec).sample_fmt!=sys::AVSampleFormat::AV_SAMPLE_FMT_FLT||
                (*codec).ch_layout.order!=sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE||
                (*codec).ch_layout.nb_channels!=i32::from(header.channels)||(*codec).ch_layout.u.mask!=header.mask()||
                (*codec).extradata_size!=codec_header.packet_bytes as i32||(*codec).extradata.is_null()||
                crate::opus_header::parse(std::slice::from_raw_parts((*codec).extradata,codec_header.packet_bytes as usize),codec_header.packet_bytes as usize).map_err(opus_fault)?!=codec_header{
                return Err(Fault::new(INVALID,"C6 Opus original header/native tuple changed"));}
        }
        let c=self.io.canceled.ledger.0.lock().map_err(|_|Fault::new(POISONED,"C6 Opus state mutex"))?;
        if c.opus.expected!=Some(header)||c.opus.status!=2||c.opus.pointer==0||
            c.opus.counts.bytes as u64!=header.state_bytes()||c.opus.counts.count!=1||c.opus.counts.pending!=0||
            c.opus.creates!=1||c.opus.frees!=0||c.opus.primary.or(c.opus.retirement).is_some()||
            c.opus_control.bytes!=56||c.opus_control.count!=1||c.opus_control.pending!=0{
            return Err(Fault::new(POISONED,"C6 Opus actual native state incomplete"));}
        drop(c);self.io.check()?;Ok(format as usize)
    }
    #[cfg(test)]pub(super) fn reqopt_c6_inject(&mut self,mode:u32){
        match mode{1=>self.spec.sample_rate+=1,2=>self.io.error=Some(Fault{status:IO,cause:606,native:0,message:"Original late source I/O"}),
            3=>unsafe{(*self.codec.as_ref().unwrap().as_ptr().cast_mut()).profile=0;},_=>unreachable!()}
    }

    fn new_edit_mode(source:Source,canceled:crate::backing::Owner,kind:u32,raw_aac:Option<(i32,crate::mp4_presentation::Aac,crate::aac_configuration::Configuration)>,operation_cost:(u64,u32))->Result<Self>{
        Self::new_edit_mode_inner(source,canceled,kind,raw_aac,operation_cost,None,#[cfg(test)] None)
    }
    fn new_edit_mode_inner(
        source: Source,
        canceled: crate::backing::Owner,
        kind: u32,
        raw_aac: Option<(
            i32,
            crate::mp4_presentation::Aac,
            crate::aac_configuration::Configuration,
        )>,
        operation_cost: (u64, u32),
        source_reqopt:Option<crate::reqopt_lazy::Ref>,
        #[cfg(test)] mut reqopt:Option<&mut crate::reqopt_open::OpenGuard>,
    ) -> Result<Self> {
        #[cfg(test)]
        let stack_anchor = 0u8;
        #[cfg(test)]
        let _stack_probe = crate::s1a_tests::StackProbe::enter(&stack_anchor);
        let frame = crate::frame_root::FrameRoot::new(canceled)?;
        let mut d = Self {
            codec: None,
            input: None,
            avio: crate::avio_root::AvioRoot::empty(canceled),
            io: crate::backing::Backing::new(
                Io {
                    source,
                    view: crate::source_envelope::SourceView::raw(source.length),
                    position: 0,
                    work: operation_cost.0,
                    requests: operation_cost.1,
                    ogg: None,
                    adts: None,
                    bootstrap: [0; crate::adts::MAX_BOOTSTRAP],
                    bootstrap_len: 0,
                    bootstrap_sent: 0,
                    physical_eof: false,
                    canceled,
                    error: None,
                },
                canceled,
                crate::backing::Site::Io,
            )?,
            packet: ffmpeg::Packet::empty(),
            frame,
            pending: false,
            eof: false,
            drain: false,
            ended: false,
            offset: 0,
            position: 0,
            spec: Spec::default(),
            info: StreamInfo::default(),
            kind,
            integrity: None,
            seek_anchor: None,
            padding_discarded: 0,
            aac_presentation: None,
            aac_configuration: None,
            aac_initial_pending: true,
            aac_raw_next: 0,
            alac_presentation: None,
            alac_pending_frame: None,
            alac_frame_start: 0,
            opus_pre_skip: 0,
            flac_timeline: crate::flac_timeline::Timeline::default(),
            flac_pending_samples: None,
            wavpack_pending: None,
            wavpack_source: None,
            wavpack_next_byte: Some(0),
            adts_timeline: crate::adts::Timeline::default(),
            adts_packet_offset: 0,
            adts_packet_frames: 0,
            adts_packet_transports: 0,
            adts_pce: None,
            adts_origin: None,
            opus_header: None,
            opus_work: Default::default(),
        };
        // Private matched avutil: finite ceiling for each native allocation.
        unsafe {
            sys::av_max_alloc(crate::runtime_limits::ALLOCATION_BYTES);
        }
        let (admitted, mp4, bootstrap) = if raw_aac.is_some() || operation_cost != (0, 0) {
            let io = &mut *d.io;
            crate::admission::inspect_with_operation(
                source,
                &io.canceled,
                &mut io.work,
                &mut io.requests,
            )?
        } else {
            crate::admission::inspect(source, &d.io.canceled)?
        };
        if raw_aac.is_some() && admitted != MP4 {
            return Err(Fault::new(
                INVALID,
                "AAC original container changed during reopen",
            ));
        }
        if admitted == MP4 {
            d.io.work = mp4.opus_recognition_cost.0;
            d.io.requests = mp4.opus_recognition_cost.1;
        }
        if let Some(bootstrap) = bootstrap {
            let view = bootstrap.observation.view();
            d.io.view = view;
            d.io.requests = bootstrap.requests;
            d.io.work = bootstrap.work;
            let (prefix, length, pce) = acquire_adts_bootstrap(&mut d.io, bootstrap.bytes)?;
            let mut framing = match pce {
                Some(pce) => {
                    crate::adts::Framing::with_pce(view.logical_length(), Some(pce.facts()))
                }
                None => crate::adts::Framing::new(view.logical_length()),
            };
            framing.update(0, &prefix[..length]).map_err(adts_fault)?;
            d.io.adts = Some(framing);
            d.io.bootstrap = prefix;
            d.io.bootstrap_len = length;
            d.adts_origin = Some(bootstrap.observation);
            d.adts_pce = pce;
        }
        if admitted == OGG {
            let (header, work, requests) = crate::admission::opus_header(source, d.io.canceled)?;
            d.io.work = work + mp4.opus_recognition_cost.0;
            d.io.requests = requests + mp4.opus_recognition_cost.1;
            // Isolated D22 candidate: shared original grammar and executable
            // state/work admission remain authoritative for family0/1.
            d.opus_header = Some(header);
            d.io.ogg = Some(crate::ogg::Ogg::new());
        }
        let flac = if admitted == FLAC {
            Some(crate::admission::flac_header(source, &d.io.canceled)?)
        } else {
            None
        };
        if admitted == WAVPACK {
            let (facts, bytes, requests) =
                crate::admission::wavpack_header(source, &d.io.canceled)?;
            d.wavpack_source = Some(facts);
            d.io.work = bytes
                .checked_add(mp4.opus_recognition_cost.0)
                .filter(|n| *n <= 64 * 1024 * 1024)
                .ok_or_else(|| Fault::new(LIMIT, "WV constructor byte work"))?;
            d.io.requests = requests
                .checked_add(mp4.opus_recognition_cost.1)
                .filter(|n| *n <= 65536)
                .ok_or_else(|| Fault::new(LIMIT, "WV constructor request work"))?;
            d.io.check()?;
        }
        let (metadata_bytes,metadata_requests)=crate::admission::metadata_budget(source,&d.io.canceled,admitted)?;
        d.io.work=d.io.work.checked_add(metadata_bytes).filter(|n|*n<=64*1024*1024).ok_or(Fault::new(LIMIT,"Metadata constructor byte work"))?;
        d.io.requests=d.io.requests.checked_add(metadata_requests).filter(|n|*n<=65536).ok_or(Fault::new(LIMIT,"Metadata constructor request work"))?;
        d.io.check()?;
        unsafe {
            let opaque = (&mut *d.io as *mut Io).cast();
            d.avio = crate::avio_root::AvioRoot::new(canceled, opaque)?;
            let avio = d.avio.as_ptr();
            if admitted == OGG || admitted == ADTS {
                (*avio).seekable = 0;
            }
            let mut format = crate::format_root::FormatRoot::new(canceled)?;
        if let Some(r)=source_reqopt{crate::reqopt_lazy::bind(r,source,raw_aac,format.as_ptr())?;}
        #[cfg(test)] if let Some(g)=reqopt.as_deref_mut(){g.bind(source,canceled,raw_aac,format.as_ptr())?;}
            if admitted==OGG{format.bind_packets()?;}
            let context = format.as_ptr();
            (*context).pb = avio;
            (*context).flags |= sys::AVFMT_FLAG_CUSTOM_IO;
            (*context).max_streams = 32;
            if admitted!=WAV{format.bind_streams(admitted)?;}
            (*context).error_recognition =
                sys::AV_EF_CRCCHECK | sys::AV_EF_BITSTREAM | sys::AV_EF_BUFFER | sys::AV_EF_EXPLODE;
            (*context).probesize = 32768;
            (*context).max_analyze_duration = 2_000_000;
            (*context).max_probe_packets = 64;
            (*context).max_index_size = 65536;
            (*context).interrupt_callback = sys::AVIOInterruptCB {
                callback: Some(interrupt),
                opaque,
            };
            // Admission reads only the existing host lease and never opens a path.
            if kind != AUTO && kind != admitted {
                return Err(Fault::new(UNSUPPORTED, "Content/container mismatch"));
            }
            let name = match admitted {
                WAV => c"wav",
                MP4 => c"mov",
                ADTS => c"aac",
                OGG => c"ogg",
                WAVPACK => c"wv",
                FLAC => c"flac",
                _ => unreachable!(),
            };
            let demux = sys::av_find_input_format(name.as_ptr());
            if demux.is_null() {
                return Err(Fault::new(UNSUPPORTED, "Matched demuxer unavailable"));
            }
            // Even a demuxer-requested secondary reference cannot open file/network IO.
            (*context).io_open = Some(deny_open);
            // Only the already authenticated selected large AAC edit is reopened
            // on the original coded timeline. MOV's one-second edit-index
            // reconstruction cannot supply its authoritative initial skip.
            let mut options = ptr::null_mut();
            let owned_native=raw_aac.is_some()&&source_reqopt.is_some_and(|r|r.mode==2);
            if raw_aac.is_some()&&!owned_native {
                let code =
                    sys::av_dict_set(&mut options, c"ignore_editlist".as_ptr(), c"1".as_ptr(), 0);
                if code < 0 {
                        return Err(native(code));
                }
            }
            let opened = if owned_native{format.open_owned(demux)}else{format.open(demux, &mut options)};
            let context = format.as_ptr();
            let option_left = sys::av_dict_count(options);
            sys::av_dict_free(&mut options);
            let code=match opened {
                Ok(code)=>code,
                Err(fault)=>{
                    let _=format.retire();
                    d.io.check_native_failure()?;
                    return Err(fault);
                }
            };
            if code >= 0 && option_left != 0 {
                return Err(Fault::new(
                    UNSUPPORTED,
                    "Matched MOV raw edit option unavailable",
                ));
            }
            if code < 0 {
                let _ = format.retire();
                d.io.check_native_failure()?;
                return Err(native(code));
            }
            d.input = Some(NativeInput(format));
            d.io.check()?;
            d.io.check()?;
            #[cfg(test)]
            constructor_profile_tests::observe(context, admitted, false);
            // Every admitted native container supplies its bounded source/header
            // facts without a generic probing decoder. Never open an unbound
            // libopus state through find_stream_info, including future kinds.
            if !matches!(admitted,FLAC|ADTS|OGG|WAVPACK|MP4) {
                return Err(Fault::new(UNSUPPORTED,"Unqualified generic decoder probe"));
            }
            #[cfg(test)]
            constructor_profile_tests::observe(context, admitted, true);
            let n = (*context).nb_streams as usize;
            if n == 0 || n > 32 {
                return Err(Fault::new(LIMIT, "Stream count"));
            }
            let mut selected = None;
            let mut defaults = 0;
            let mut descriptors = 0usize;
            for index in 0..n {
                let st = *(*context).streams.add(index);
                let cp = (*st).codecpar;
                if cp.is_null() || (*cp).extradata_size < 0 {
                    return Err(Fault::new(INVALID, "Stream descriptor"));
                }
                descriptors = descriptors
                    .checked_add((*cp).extradata_size as usize)
                    .ok_or_else(|| Fault::new(LIMIT, "Descriptor overflow"))?;
                if descriptors > 256 * 1024 {
                    return Err(Fault::new(LIMIT, "Descriptor budget"));
                }
                if (*cp).codec_type == sys::AVMediaType::AVMEDIA_TYPE_AUDIO {
                    let default = (*st).disposition & sys::AV_DISPOSITION_DEFAULT != 0;
                    if default {
                        defaults += 1;
                    }
                    if selected.is_none() || (default && defaults == 1) {
                        selected = Some(index);
                    }
                }
            }
            let index = selected.ok_or_else(|| Fault::new(UNSUPPORTED, "No audio stream"))?;
            let st = *(*context).streams.add(index);
            let p = (*st).codecpar;
            if admitted == MP4 {
                #[cfg(test)]
                mov_selected_tests::observe_selected(context, index, false);
                crate::mov_hydration::hydrate(
                    p,
                    mp4.media_scale((*st).id)?,
                    (*st).time_base,
                    &d.io.canceled,
                )?;
                // Selection is fixed for this owner. Prevent later read_frame
                // parsing/packet allocation for unused streams as well; their
                // original container structure/descriptors were still checked.
                for other in 0..n {
                    if other != index {
                        (*(*(*context).streams.add(other))).discard = sys::AVDiscard::AVDISCARD_ALL;
                    }
                }
                d.io.check()?;
                #[cfg(test)]
                mov_selected_tests::observe_selected(context, index, true);
            }
            if let Some(header) = d.opus_header {
                if n != 1
                    || index != 0
                    || (*p).codec_id != sys::AVCodecID::AV_CODEC_ID_OPUS
                    || (*p).extradata.is_null()
                    || (*p).extradata_size < 0
                    || (*p).ch_layout.nb_channels != i32::from(header.channels)
                    || (*p).sample_rate != 48000
                {
                    return Err(Fault::new(
                        INVALID,
                        "Opus original header/native stream join",
                    ));
                }
                let bytes =
                    std::slice::from_raw_parts((*p).extradata, (*p).extradata_size as usize);
                if crate::opus_header::parse(bytes, bytes.len()).map_err(opus_fault)? != header {
                    return Err(Fault::new(
                        INVALID,
                        "Opus original header changed before codec allocation",
                    ));
                }
                // Exact source-defined semantic roles, not a channel-count guess.
                (*p).ch_layout.order = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE;
                (*p).ch_layout.u.mask = header.mask();
            }
            if admitted == ADTS {
                if n != 1
                    || index != 0
                    || (*p).codec_id != sys::AVCodecID::AV_CODEC_ID_AAC
                    || (*st).time_base.num != 1
                    || (*st).time_base.den != crate::adts::CODED_TIMEBASE_DEN as i32
                {
                    return Err(Fault::new(UNSUPPORTED, "ADTS original stream/timebase"));
                }
                // Non-decoding seven-byte bootstrap; actual received frame and
                // decoder context facts are checked independently before PCM.
                let configuration = d.io.adts.as_ref().unwrap().configuration().unwrap();
                (*p).profile = 1;
                (*p).sample_rate = configuration.rate() as i32;
                (*p).ch_layout.order = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE;
                (*p).ch_layout.nb_channels = configuration.channels() as i32;
                (*p).ch_layout.u.mask = configuration.speaker_mask();
                (*p).format = sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP as i32;
            }
            use sys::AVCodecID::*;
            if raw_aac.is_some() && ((*p).codec_id != AV_CODEC_ID_AAC || (*p).profile != 1) {
                return Err(Fault::new(
                    INVALID,
                    "AAC original codec changed during reopen",
                ));
            }
            if let Some(f) = &flac {
                if (*p).extradata_size != 34
                    || (*p).extradata.is_null()
                    || std::slice::from_raw_parts((*p).extradata, 34) != f.streaminfo
                    || ((*p).sample_rate != 0 && (*p).sample_rate as u32 != f.rate)
                    || ((*p).ch_layout.nb_channels != 0
                        && (*p).ch_layout.nb_channels as u32 != f.channels)
                    || ((*p).bits_per_raw_sample != 0 && (*p).bits_per_raw_sample as u32 != f.bits)
                {
                    return Err(Fault::new(INVALID, "FLAC source/demux facts disagree"));
                }
                d.integrity = Some(crate::integrity::Integrity::with_owner(f.md5, f.bits, canceled)?);
            }
            if admitted == WAVPACK && (*p).codec_id == AV_CODEC_ID_WAVPACK {
                // Matched wv_read_header supplies rate, semantic mask, coded
                // depth, version and declared total without decoding. Do not
                // run an unrestricted probing decoder before group validation.
                if (*p).bits_per_raw_sample != 0
                    && (*p).bits_per_raw_sample != (*p).bits_per_coded_sample
                {
                    return Err(Fault::new(INVALID, "WV source/demux depth disagreement"));
                }
                (*p).bits_per_raw_sample = (*p).bits_per_coded_sample;
            }
            let (codec_tag, bits, repr) = match (admitted, (*p).codec_id) {
                (FLAC, AV_CODEC_ID_FLAC) => (CODEC_FLAC, flac.as_ref().unwrap().bits, I32),
                (MP4, AV_CODEC_ID_ALAC)
                    if matches!((*p).bits_per_raw_sample, 16 | 20 | 24 | 32) =>
                {
                    // The reviewed matched codec handles canonical multichannel
                    // 20/32 elements, including repaired32-bit escape pairs.
                    // Compressed residual33 remains refused by that codec.
                    mp4.alac((*st).id)?;
                    (CODEC_ALAC, (*p).bits_per_raw_sample as u32, I32)
                }
                (WAVPACK, AV_CODEC_ID_WAVPACK)
                    if matches!((*p).bits_per_raw_sample, 8 | 16 | 24 | 32) =>
                {
                    let original = d.wavpack_source.unwrap();
                    if original.bits != (*p).bits_per_raw_sample as u32 {
                        return Err(Fault::new(INVALID, "WV original stored precision"));
                    }
                    (
                        CODEC_WAVPACK,
                        original.bits,
                        if original.float { F32 } else { I32 },
                    )
                }
                (MP4 | ADTS, AV_CODEC_ID_AAC) if (*p).profile == 1 => {
                    if admitted == MP4 {
                        if (*p).extradata.is_null() || (*p).extradata_size < 2 {
                            return Err(Fault::new(INVALID, "AAC AudioSpecificConfig"));
                        }
                        d.aac_configuration = Some(crate::aac_configuration::parse(
                            std::slice::from_raw_parts(
                                (*p).extradata,
                                (*p).extradata_size as usize,
                            ),
                        )?);
                    }
                    (CODEC_AAC_LC, 32, F32)
                }
                (OGG, AV_CODEC_ID_OPUS) => {
                    let extra = (*p).extradata_size as usize;
                    if extra < 19 || (*p).extradata.is_null() {
                        return Err(Fault::new(INVALID, "OpusHead missing"));
                    }
                    let head = std::slice::from_raw_parts((*p).extradata, extra);
                    let header = crate::opus_header::parse(head, extra).map_err(opus_fault)?;
                    if Some(header) != d.opus_header {
                        return Err(Fault::new(
                            INVALID,
                            "Opus original/codec header disagreement",
                        ));
                    }
                    d.opus_pre_skip = u32::from(header.pre_skip);
                    (CODEC_OPUS, 32, F32)
                }
                (WAV, AV_CODEC_ID_PCM_U8) => (CODEC_PCM, 8, I32),
                (WAV, AV_CODEC_ID_PCM_S16LE) => (CODEC_PCM, 16, I32),
                (WAV, AV_CODEC_ID_PCM_S24LE) => (CODEC_PCM, 24, I32),
                (WAV, AV_CODEC_ID_PCM_S32LE) => (
                    CODEC_PCM,
                    if (*p).bits_per_raw_sample > 0 {
                        (*p).bits_per_raw_sample as u32
                    } else {
                        32
                    },
                    I32,
                ),
                (WAV, AV_CODEC_ID_PCM_F32LE) => (CODEC_PCM, 32, F32),
                (WAV, AV_CODEC_ID_PCM_F64LE) => (CODEC_PCM, 64, F64),
                _ => {
                    return Err(Fault::new(
                        UNSUPPORTED,
                        "Selected codec/profile unqualified",
                    ));
                }
            };
            // Raw FLAC demux open supplies STREAMINFO but intentionally leaves
            // these fields to its parser. Use the exact checked STREAMINFO and
            // validate again against the owning decoder after native open.
            let ch = flac
                .as_ref()
                .map_or((*p).ch_layout.nb_channels, |f| f.channels as i32);
            let rate = flac.as_ref().map_or((*p).sample_rate, |f| f.rate as i32);
            if !(1..=if codec_tag == CODEC_WAVPACK { 18 } else { 8 }).contains(&ch)
                || !((if admitted == ADTS
                    || admitted == WAVPACK
                    || admitted == FLAC
                    || codec_tag == CODEC_AAC_LC
                {
                    7350
                } else {
                    8000
                })..=384000)
                    .contains(&rate)
            {
                return Err(Fault::new(UNSUPPORTED, "Rate/channel bounds"));
            }
            // Native semantic masks only. Classic WAV's specified mono/stereo
            // convention is the sole count-based exception.
            let layout = &(*p).ch_layout;
            let mask = if let Some(config) = d.aac_configuration {
                if config.channels != ch as u32
                    || config.rate != rate as u32
                    || layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                    || (layout.u.mask != config.mask
                        && !(config.configuration == 7 && layout.u.mask == 0x63f))
                {
                    return Err(Fault::new(
                        INVALID,
                        "AAC original configuration/native facts disagree",
                    ));
                }
                config.mask
            } else if admitted == FLAC {
                // Exact matched FFmpeg FLAC convention (flac.c); preserve a
                // declared mask override instead of guessing a generic layout.
                if layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE {
                    layout.u.mask
                } else {
                    [4u64, 3, 7, 0x33, 0x607, 0x60f, 0x70f, 0x63f][ch as usize - 1]
                }
            } else if layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE {
                layout.u.mask
            } else if admitted == WAV
                && ch <= 2
                && layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC
            {
                if ch == 1 { 4 } else { 3 }
            } else {
                return Err(Fault::new(UNSUPPORTED, "Unknown channel identities"));
            };
            let known_mask = if matches!(codec_tag, CODEC_ALAC | CODEC_WAVPACK | CODEC_AAC_LC) {
                0x3ffff
            } else {
                0x73f
            };
            if mask == 0 || mask.count_ones() != ch as u32 || mask & !known_mask != 0 {
                return Err(Fault::new(UNSUPPORTED, "Unqualified speaker mask"));
            }
            // Matched ALAC canonical roles, never a generic count default.
            let alac_masks = [4u64, 3, 7, 0x107, 0x37, 0x3f, 0x13f, 0xff];
            if codec_tag == CODEC_ALAC && mask != alac_masks[ch as usize - 1] {
                return Err(Fault::new(UNSUPPORTED, "ALAC layout/precision combination"));
            }
            let tb = (*st).time_base;
            if tb.num <= 0 || tb.den <= 0 {
                return Err(Fault::new(INVALID, "Timebase"));
            }
            let duration = (*st).duration;
            if codec_tag == CODEC_AAC_LC && admitted == MP4 {
                d.aac_presentation = mp4.aac_presentation((*st).id, rate as u32)?;
                if let Some(expected) = raw_aac {
                    if expected
                        != (
                            (*st).id,
                            d.aac_presentation
                                .ok_or_else(|| Fault::new(INVALID, "AAC reopened edit missing"))?,
                            d.aac_configuration.unwrap(),
                        )
                    {
                        return Err(Fault::new(
                            INVALID,
                            "AAC original configuration/edit changed during reopen",
                        ));
                    }
                } else if let Some(plan) = d.aac_presentation
                    && plan.media_start > 1024
                {
                    // Matched codec stores its wire skip in signed int. Classify
                    // this actual representation limit before reopen/decoding.
                    crate::aac_configuration::initial_skip(plan.media_start)?;
                    let expected = ((*st).id, plan, d.aac_configuration.unwrap());
                    let cancel = d.io.canceled;
                    let prior_cost = (d.io.work, d.io.requests);
                    // Provisional probing owners are retired before rebuilding;
                    // no simultaneous codec/context pair is hidden here.
                    let retired = d.retire_codec_and_input();
                    drop(d);
                    drop(mp4); // Retire the first bounded track table as well.
                    retired?; // Original failure wins before replacement construction.
                    if let Some(r)=source_reqopt{crate::reqopt_lazy::first_retired(r,source,expected)?;}
                    #[cfg(test)] if let Some(g)=reqopt.as_deref_mut(){g.first_retired(source,cancel,expected)?;}
                    let mut replacement =
                        Self::new_edit_mode_inner(source, cancel, kind, Some(expected), prior_cost,source_reqopt, #[cfg(test)] reqopt)?;
                    replacement.io.check()?;
                    return Ok(replacement);
                }
            }
            if codec_tag == CODEC_ALAC {
                if (*p).extradata_size < 36 || (*p).extradata.is_null() {
                    return Err(Fault::new(INVALID, "ALAC codec cookie extent"));
                }
                d.alac_presentation = mp4.alac_presentation(
                    (*st).id,
                    std::slice::from_raw_parts((*p).extradata, (*p).extradata_size as usize),
                    crate::mp4_presentation::AlacFacts {
                        rate: rate as u32,
                        channels: ch as u32,
                        valid_bits: bits,
                        mask,
                    },
                )?;
            }
            let exact_total = if let Some(wv) = d.wavpack_source {
                if let Some(total) = wv.total
                    && (duration < 0
                        || (duration as u128) * (tb.num as u128) * (rate as u128)
                            != u128::from(total) * (tb.den as u128))
                {
                    return Err(Fault::new(INVALID, "WV original/demux total"));
                }
                wv.total
            } else if let Some(p) = d.alac_presentation {
                Some(p.total)
            } else if let Some(f) = &flac {
                if f.total == 0 { None } else { Some(f.total) }
            } else if codec_tag == CODEC_AAC_LC && admitted == MP4 {
                d.aac_presentation.map(|p| p.total)
            } else if matches!(codec_tag, CODEC_ALAC | CODEC_WAVPACK | CODEC_PCM) && duration >= 0 {
                let product = (duration as u128)
                    .checked_mul(tb.num as u128)
                    .and_then(|v| v.checked_mul(rate as u128))
                    .ok_or_else(|| Fault::new(LIMIT, "Duration overflow"))?;
                if product % tb.den as u128 != 0 {
                    return Err(Fault::new(UNSUPPORTED, "Nonintegral lossless duration"));
                }
                Some(
                    u64::try_from(product / tb.den as u128)
                        .map_err(|_| Fault::new(LIMIT, "Total overflow"))?,
                )
            } else {
                None
            };
            d.info = StreamInfo {
                size: size_of::<StreamInfo>() as u32,
                container: admitted,
                codec: codec_tag,
                profile: u32::from(codec_tag == CODEC_AAC_LC),
                stream_index: index as u32,
                stream_count: n as u32,
                flags: if matches!(codec_tag, CODEC_ALAC | CODEC_WAVPACK) {
                    if codec_tag == CODEC_WAVPACK && exact_total.is_none() {
                        SEEK_ORIGIN_PREROLL
                    } else {
                        SEEK_INDEXED_PREROLL
                    }
                } else {
                    SEEK_ORIGIN_PREROLL
                } | if exact_total.is_some() {
                    TOTAL_KNOWN | TRIM_KNOWN
                } else if codec_tag == CODEC_WAVPACK {
                    TRIM_KNOWN
                } else {
                    0
                },
                default_audio_count: defaults,
                total_frames: exact_total.unwrap_or(0),
                declared_duration: duration,
                timebase_num: tb.num as u32,
                timebase_den: tb.den as u32,
                raw_pts: i64::MIN,
                segment_revision: 1,
                integrity_status: INTEGRITY_NOT_APPLICABLE,
                reserved: 0,
            };
            let codec = sys::avcodec_find_decoder((*p).codec_id);
            if codec.is_null() {
                return Err(Fault::new(UNSUPPORTED, "Matched decoder unavailable"));
            }
            if (*p).codec_id == AV_CODEC_ID_OPUS
                && std::ffi::CStr::from_ptr((*codec).name).to_bytes() != b"libopus"
            {
                return Err(Fault::new(
                    UNSUPPORTED,
                    "Candidate requires libopus decoder",
                ));
            }
            let mut c = crate::codec_root::CodecRoot::new(canceled, codec)?;
            if codec_tag==CODEC_OPUS {c.copy_opus_parameters(p)?;} else {
                let code = sys::avcodec_parameters_to_context(c.as_mut_ptr(), p);
                if code < 0 {return Err(native(code));}
            }
            if let Some(config) = d.aac_configuration
                && config.configuration == 7
            {
                (*c.as_mut_ptr()).strict_std_compliance = sys::FF_COMPLIANCE_STRICT;
                sys::av_channel_layout_uninit(&mut (*c.as_mut_ptr()).ch_layout);
                if sys::av_channel_layout_from_mask(&mut (*c.as_mut_ptr()).ch_layout, config.mask)
                    < 0
                {
                    return Err(Fault::new(INVALID, "AAC standard wide layout"));
                }
            }
            // The full original header was authenticated/joined above. The
            // matched libopus wrapper otherwise mistakes a family0 extension
            // for N/M/mapping merely from its length. Canonicalize only this
            // codec-owned copy, retaining original bytes/fingerprint authority.
            if let Some(header) = d.opus_header
                && header.family == 0
            {
                let raw = c.as_mut_ptr();
                if (*raw).extradata.is_null() || (*raw).extradata_size < 19 {
                    return Err(Fault::new(INVALID, "Opus codec header copy"));
                }
                // parameters_to_context owns original_length+64 zero-padded
                // bytes. Maintain its padding invariant at the shortened end.
                ptr::write_bytes(
                    (*raw).extradata.add(19),
                    0,
                    sys::AV_INPUT_BUFFER_PADDING_SIZE as usize,
                );
                (*raw).extradata_size = 19;
            }
            // The libopus wrapper defaults to S16 unless FLT is requested.
            // Keep the admitted Opus source genuinely Float32, with headroom.
            if (*p).codec_id == AV_CODEC_ID_OPUS {
                (*c.as_mut_ptr()).request_sample_fmt = sys::AVSampleFormat::AV_SAMPLE_FMT_FLT;
            }
            // This aggregate is checked by FFmpeg BEFORE get_buffer2. The
            // exact native geometry must be reserved by the original caller.
            (*c.as_mut_ptr()).max_samples = (if codec_tag == CODEC_WAVPACK {
                crate::wavpack::MAX_NATIVE_FRAMES as i64
            } else {
                65536
            }) * ch as i64;
            (*c.as_mut_ptr()).thread_count = 1;
            (*c.as_mut_ptr()).pkt_timebase = (*st).time_base;
            (*c.as_mut_ptr()).err_recognition =
                sys::AV_EF_CRCCHECK | sys::AV_EF_BITSTREAM | sys::AV_EF_BUFFER | sys::AV_EF_EXPLODE;
            if let Some(header)=d.opus_header { c.bind_opus(header)?; }
            d.codec = Some(c.open_audio_selected(codec_tag==CODEC_AAC_LC)?);
            if admitted == MP4 {
                let actual = d.codec.as_ref().unwrap().as_ptr();
                if codec_tag == CODEC_AAC_LC && (*actual).profile != 1 {
                    return Err(Fault::new(
                        UNSUPPORTED,
                        "Selected MOV AAC profile outside LC",
                    ));
                }
                if (*actual).sample_rate != rate
                    || (*actual).ch_layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                    || (*actual).ch_layout.nb_channels != ch
                    || (*actual).ch_layout.u.mask != mask
                    || (codec_tag == CODEC_ALAC && (*actual).bits_per_raw_sample as u32 != bits)
                    || (codec_tag == CODEC_AAC_LC
                        && (*actual).sample_fmt != sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP)
                {
                    return Err(Fault::new(
                        INVALID,
                        "MOV selected codec/original facts conflict",
                    ));
                }
                #[cfg(test)]
                mov_selected_tests::observe_codec((*st).id, (*actual).codec_id as i32);
            }
            if (*p).codec_id == AV_CODEC_ID_OPUS {
                let actual = d.codec.as_ref().unwrap().as_ptr();
                if (*actual).sample_fmt != sys::AVSampleFormat::AV_SAMPLE_FMT_FLT
                    || (*actual).sample_rate != 48000
                    || (*actual).ch_layout.nb_channels != ch
                {
                    return Err(Fault::new(UNSUPPORTED, "Candidate libopus output tuple"));
                }
            }
            if admitted == FLAC {
                let actual = d.codec.as_ref().unwrap().as_ptr();
                if (*actual).sample_rate != rate
                    || (*actual).bits_per_raw_sample as u32 != bits
                    || (*actual).ch_layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                    || (*actual).ch_layout.u.mask != mask
                {
                    return Err(Fault::new(INVALID, "FLAC decoder/STREAMINFO disagreement"));
                }
            }
            d.spec = Spec {
                size: size_of::<Spec>() as u32,
                sample_rate: rate as u32,
                channels: ch as u32,
                representation: repr,
                valid_bits: bits,
                reserved: 0,
                speaker_mask: mask,
            };
        }
        d.io.check()?;
        Ok(d)
    }
    pub fn integrity_status(&self) -> u32 {
        self.integrity
            .as_ref()
            .map_or(INTEGRITY_NOT_APPLICABLE, |i| i.status)
    }
    pub fn at_demux_eof(&self) -> bool {
        self.eof
    }
    fn codec_failure(&self, code: i32) -> Fault {
        let c = self.io.canceled.ledger.counts();
        if let Some(e) = c.packet.primary.or(c.opus_pools.primary) { return e; }
        // A rejected PCM or array reservation records the retirement that caused this
        // native failure. A later cleanup error after a genuine allocation
        // failure has no such marker and must not replace the native error.
        if let Some(e) = c.first_codec_retirement
            && (c.wavpack_framepool.retirement == Some(e)||c.wavpack_arrays.retirement == Some(e))
            && (c.wavpack_pcm.primary == Some(e)
                || (c.wavpack_framepool.retirement == Some(e) && c.wavpack_arrays.primary == Some(e))) { return e; }
        if let Some(e)=c.first_codec_retirement
            && (c.flac_pcm.blocked_retirement==Some(e)||c.flac_controls.blocked_retirement==Some(e)) { return e; }
        if let Some(e)=c.first_codec_retirement
            && (c.mov_pcm.blocked_retirement==Some(e)||c.mov_controls.blocked_retirement==Some(e)) { return e; }
        if let Some(e)=c.mov_index.primary{return e;}
        native(code)
    }
    fn next(&mut self) -> Result<bool> {
        if self.ended {
            return Ok(false);
        }
        self.offset = 0;
        unsafe {
            sys::av_frame_unref(self.frame.as_mut_ptr());
        }
        for _ in 0..4096 {
            self.io.check()?;
            match self.codec.as_mut().unwrap().receive_frame(&mut self.frame) {
                Ok(()) => {self.io.check()?;
                    let raw = unsafe { self.frame.as_ptr() };
                    if self.info.container == MP4
                        && self.info.codec == CODEC_AAC_LC
                        && unsafe { (*self.codec.as_ref().unwrap().as_ptr()).profile } != 1
                    {
                        return Err(Fault::new(
                            UNSUPPORTED,
                            "Selected MOV AAC profile outside LC",
                        ));
                    }
                    // Reconstruction calls next directly, so enforce the same
                    // decoded-block bound before any discard/timeline renewal.
                    if self.frame.samples() == 0
                        || self.frame.samples()
                            > if self.info.codec == CODEC_WAVPACK {
                                crate::wavpack::MAX_NATIVE_FRAMES
                            } else {
                                65536
                            }
                    {
                        return Err(Fault::new(LIMIT, "Decoded frame limit"));
                    }
                    if unsafe {
                        (*raw).decode_error_flags != 0
                            || (*raw).flags & sys::AV_FRAME_FLAG_CORRUPT != 0
                    } {
                        return Err(Fault::new(INVALID, "Corrupt decoded frame"));
                    }
                    if matches!(self.info.codec, CODEC_ALAC | CODEC_WAVPACK | CODEC_AAC_LC) {
                        self.validate_native_frame()?;
                    }
                    if let Some(config) = self.aac_configuration
                        && self.frame.samples() > config.frame_samples as usize
                    {
                        return Err(Fault::new(INVALID, "AAC original frame length changed"));
                    }
                    if self.info.codec == CODEC_WAVPACK {
                        let expected = self.wavpack_pending.take().ok_or_else(|| {
                            Fault::new(INVALID, "WV frame without original packet")
                        })?;
                        if expected.start != self.position
                            || expected.frames as usize != self.frame.samples()
                        {
                            return Err(Fault::new(INVALID, "WV packet/decoded sample count"));
                        }
                    }
                    self.info.raw_pts = unsafe { (*raw).pts };
                    if let Some(plan) = self.alac_presentation {
                        let start = self.alac_pending_frame.take().ok_or_else(|| {
                            Fault::new(INVALID, "ALAC frame without selected packet")
                        })?;
                        self.validate_alac_frame(plan)?;
                        self.alac_frame_start = start.start;
                        if start.frames as usize != self.frame.samples() {
                            return Err(Fault::new(INVALID, "ALAC packet/decoded sample count"));
                        }
                        if start.start != self.position {
                            return Err(Fault::new(INVALID, "ALAC packet/presentation timestamp"));
                        }
                    }
                    if let Some(framing) = &self.io.adts {
                        let context = unsafe { self.codec.as_ref().unwrap().as_ptr() };
                        let no_skip = unsafe {
                            sys::av_frame_get_side_data(
                                raw,
                                sys::AVFrameSideDataType::AV_FRAME_DATA_SKIP_SAMPLES,
                            )
                            .is_null()
                        };
                        self.adts_timeline
                            .observe(
                                framing,
                                crate::adts::Decoded {
                                    samples: self.frame.samples() as u32,
                                    pts: self.info.raw_pts,
                                    timebase_num: self.info.timebase_num,
                                    timebase_den: self.info.timebase_den,
                                    rate: self.frame.rate(),
                                    channels: self.frame.channels() as u32,
                                    speaker_mask: unsafe {
                                        if (*raw).ch_layout.order
                                            == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                                        {
                                            (*raw).ch_layout.u.mask
                                        } else {
                                            0
                                        }
                                    },
                                    lc_profile: unsafe {
                                        (*context).profile == 1
                                            && (*context).sample_rate as u32
                                                == self.spec.sample_rate
                                    },
                                    native_f32: matches!(
                                        self.frame.format(),
                                        ffmpeg::format::Sample::F32(_)
                                    ),
                                    skip_side_data: !no_skip,
                                },
                            )
                            .map_err(adts_fault)?;
                    }
                    if self.info.codec == CODEC_FLAC
                        && self.flac_pending_samples.take() != Some(self.frame.samples() as u32)
                    {
                        return Err(Fault::new(INVALID, "FLAC header/decoded block mismatch"));
                    }
                    if (matches!(
                        self.info.codec,
                        CODEC_ALAC | CODEC_WAVPACK | CODEC_PCM | CODEC_OPUS
                    ) || (self.info.codec == CODEC_AAC_LC && self.info.container == MP4))
                        && self.info.raw_pts != i64::MIN
                    {
                        let pts = i128::from(self.info.raw_pts)
                            * i128::from(self.info.timebase_num)
                            * i128::from(self.spec.sample_rate);
                        let origin = if self.info.codec == CODEC_OPUS {
                            self.io
                                .ogg
                                .as_ref()
                                .and_then(crate::ogg::Ogg::origin)
                                .ok_or_else(|| {
                                    Fault::new(INVALID, "Opus first audio page incomplete")
                                })?
                        } else {
                            0
                        };
                        let mut coordinate = self
                            .position
                            .checked_add(origin)
                            .ok_or_else(|| Fault::new(LIMIT, "Opus timestamp coordinate"))?;
                        if let Some(plan) = self.aac_presentation
                            && plan.media_start > 1024
                        {
                            coordinate = coordinate
                                .checked_sub(plan.silence)
                                .and_then(|n| n.checked_add(plan.media_start))
                                .ok_or_else(|| {
                                    Fault::new(LIMIT, "AAC coded/presentation coordinate")
                                })?;
                        }
                        if pts != i128::from(coordinate) * i128::from(self.info.timebase_den) {
                            return Err(Fault::new(INVALID, "Discontinuous decoded timestamp"));
                        }
                    }
                    return Ok(true);
                }
                Err(ffmpeg::Error::Eof) if self.drain => {
                    if self.alac_pending_frame.is_some() {
                        return Err(Fault::new(
                            INVALID,
                            "ALAC selected packet produced no frame",
                        ));
                    }
                    let io = &mut *self.io;
                    if let Some(framing) = io.adts.as_mut() {
                        if !io.physical_eof
                            || !self.eof
                            || !self.drain
                            || self.adts_packet_offset != io.view.logical_length()
                            || io.view.physical_range(io.position, 0) != Ok(io.source.length)
                            || framing.completed_frames() != self.adts_timeline.decoded_frames()
                            || framing.completed_transports() != self.adts_packet_transports
                        {
                            return Err(Fault::new(
                                INVALID,
                                "ADTS source/demux/drain EOF disagreement",
                            ));
                        }
                        self.adts_timeline
                            .finish(framing, io.position, self.position)
                            .map_err(adts_fault)?;
                    }
                    if self.flac_pending_samples.is_some() {
                        return Err(Fault::new(INVALID, "Missing decoded FLAC block"));
                    }
                    if self.wavpack_pending.is_some() {
                        return Err(Fault::new(INVALID, "WV packet produced no frame"));
                    }
                    if self.wavpack_source.is_some() {
                        let (bytes, requests) = crate::admission::wavpack_end(
                            self.io.source,
                            &self.io.canceled,
                            self.wavpack_next_byte.ok_or_else(|| {
                                Fault::new(INVALID, "WV missing physical EOF anchor")
                            })?,
                        )?;
                        self.io.work = self
                            .io
                            .work
                            .checked_add(bytes)
                            .filter(|n| *n <= 64 * 1024 * 1024)
                            .ok_or_else(|| Fault::new(LIMIT, "WV EOF byte work"))?;
                        self.io.requests = self
                            .io
                            .requests
                            .checked_add(requests)
                            .filter(|n| *n <= 65536)
                            .ok_or_else(|| Fault::new(LIMIT, "WV EOF request work"))?;
                        self.io.check()?;
                    }
                    if self.info.flags & TOTAL_KNOWN != 0 && self.position != self.info.total_frames
                    {
                        return Err(Fault::new(
                            INVALID,
                            "Presentation count mismatch/truncation",
                        ));
                    }
                    if let Some(ogg) = &self.io.ogg {
                        let total = ogg.finish(self.opus_pre_skip)?;
                        if self.io.position != self.io.source.length || total != self.position {
                            return Err(Fault::new(
                                INVALID,
                                "Opus granule/presentation extent mismatch",
                            ));
                        }
                        self.info.flags |= TRIM_KNOWN;
                    }
                    if let Some(integrity) = self.integrity.as_mut() {
                        self.flac_timeline.finish(self.position)?;
                        integrity.finish(self.position, self.spec.channels)?;
                    }
                    self.info.total_frames = self.position;
                    self.info.flags |= TOTAL_KNOWN | TOTAL_OBSERVED;
                    self.ended = true;
                    return Ok(false);
                }
                Err(e) if again(e) => {}
                Err(e) => return Err(self.codec_failure(e.into())),
            }
            if self.pending {
                match self.codec.as_mut().unwrap().send_packet(&self.packet) {
                    Ok(()) => {
                        if self.io.adts.is_some() {
                            self.adts_timeline.accepted().map_err(adts_fault)?;
                        }
                    }
                    Err(e) if again(e) => continue, // Retain the same owning packet.
                    Err(e) => return Err(self.codec_failure(e.into())),
                }
                self.pending = false;
                unsafe {
                    use ffmpeg::codec::packet::Mut;
                    sys::av_packet_unref(self.packet.as_mut_ptr());
                }
            } else if self.eof {
                if self.drain {
                    return Err(Fault::new(INTERNAL, "Decoder drain made no progress"));
                }
                self.codec
                    .as_mut()
                    .unwrap()
                    .send_eof()
                    .map_err(|e| self.codec_failure(e.into()))?;
                self.drain = true;
            } else {
                match self.input.as_mut().unwrap().read(&mut self.packet) {
                    Ok(()) => {
                        self.io.check()?;
                        #[cfg(test)]if crate::packet_payload::FORCE_SUCCESSOR.with(|v|v.get()) && self.info.codec==CODEC_OPUS {self.owned_packet_cow()?;}
                        if !select_audio_packet(&mut self.packet, self.info.stream_index as usize)?
                        {
                            continue;
                        }
                        if let Some(header) = self.opus_header {
                            self.opus_work.reserve(header).map_err(opus_fault)?;
                        }
                        if unsafe {
                            (*{
                                use ffmpeg::codec::packet::Ref;
                                self.packet.as_ptr()
                            })
                            .flags
                                & sys::AV_PKT_FLAG_CORRUPT
                                != 0
                        } {
                            return Err(Fault::new(INVALID, "Corrupt packet"));
                        }
                        if self.info.codec == CODEC_WAVPACK
                            && crate::wavpack::control_packet(self.packet.data().ok_or_else(
                                || Fault::new(INVALID, "WV empty original control packet"),
                            )?)?
                        {
                            self.wavpack_physical_packet()?;
                            use ffmpeg::codec::packet::Mut;
                            unsafe {
                                sys::av_packet_unref(self.packet.as_mut_ptr());
                            }
                            // No native send, sample count or progress renewal.
                            continue;
                        }
                        if self.info.codec == CODEC_AAC_LC
                            && self.info.container == MP4
                            && self.aac_initial_pending
                        {
                            if let Some(plan) = self.aac_presentation
                                && plan.media_start > 1024
                            {
                                self.correct_aac_initial_skip(plan)?;
                            }
                            self.aac_initial_pending = false;
                        }
                        if let Some(plan) = self.aac_presentation
                            && plan.media_start > 1024
                        {
                            use ffmpeg::codec::packet::Mut;
                            let pts = self.packet.pts().ok_or_else(|| {
                                Fault::new(INVALID, "AAC raw packet coordinate missing")
                            })?;
                            let product = i128::from(pts)
                                * i128::from(self.info.timebase_num)
                                * i128::from(self.spec.sample_rate);
                            let den = i128::from(self.info.timebase_den);
                            if product < 0
                                || product % den != 0
                                || product / den != i128::from(self.aac_raw_next)
                            {
                                return Err(Fault::new(INVALID, "AAC original raw packet ordinal"));
                            }
                            let end = plan.media_start + (plan.total - plan.silence); // Checked original plan.
                            if self.aac_raw_next >= end {
                                // A whole packet outside the selected interval is
                                // not codec padding. Drain only the packets that
                                // intersect it, as MOV ordinarily does for edits.
                                // The packet timeline proves the single terminal
                                // frame bound; no whole-file silence/trim inference.
                                unsafe {
                                    sys::av_packet_unref(self.packet.as_mut_ptr());
                                }
                                self.eof = true;
                                continue;
                            }
                            self.aac_raw_next = self
                                .aac_raw_next
                                .checked_add(u64::from(
                                    self.aac_configuration.unwrap().frame_samples,
                                ))
                                .ok_or_else(|| {
                                    Fault::new(LIMIT, "AAC raw packet ordinal extent")
                                })?;
                        }
                        if let Some(plan) = self.alac_presentation {
                            use ffmpeg::codec::packet::Ref;
                            if self.alac_pending_frame.is_some() {
                                return Err(Fault::new(
                                    INVALID,
                                    "ALAC selected packet produced no frame",
                                ));
                            }
                            if plan.total == 0 {
                                if unsafe {
                                    (*self.packet.as_ptr()).flags & sys::AV_PKT_FLAG_DISCARD == 0
                                } {
                                    return Err(Fault::new(
                                        INVALID,
                                        "ALAC empty edit has selected packet",
                                    ));
                                }
                                // MOV marks this entry outside the empty interval.
                                // It is not an intersecting packet or decoded tail.
                                use ffmpeg::codec::packet::Mut;
                                unsafe {
                                    sys::av_packet_unref(self.packet.as_mut_ptr());
                                }
                                continue;
                            }
                        }
                        if let Some(target) = self.seek_anchor.take() {
                            use ffmpeg::codec::packet::Ref;
                            let pts = unsafe { (*self.packet.as_ptr()).pts };
                            if pts < 0 {
                                return Err(Fault::new(INVALID, "Seek anchor timestamp missing"));
                            }
                            let numerator = (pts as u128)
                                * u128::from(self.info.timebase_num)
                                * u128::from(self.spec.sample_rate);
                            if !numerator.is_multiple_of(u128::from(self.info.timebase_den)) {
                                return Err(Fault::new(INVALID, "Fractional seek anchor"));
                            }
                            let anchor =
                                u64::try_from(numerator / u128::from(self.info.timebase_den))
                                    .map_err(|_| Fault::new(LIMIT, "Seek anchor overflow"))?;
                            if anchor > target {
                                return Err(Fault::new(INVALID, "Seek point beyond target"));
                            }
                            self.position = anchor;
                        }
                        if let Some(plan) = self.alac_presentation {
                            use ffmpeg::codec::packet::Ref;
                            let pts = unsafe { (*self.packet.as_ptr()).pts };
                            if pts < 0 {
                                return Err(Fault::new(INVALID, "ALAC packet timestamp missing"));
                            }
                            let product = (pts as u128)
                                * u128::from(self.info.timebase_num)
                                * u128::from(self.spec.sample_rate);
                            if !product.is_multiple_of(u128::from(self.info.timebase_den)) {
                                return Err(Fault::new(
                                    INVALID,
                                    "ALAC fractional packet timestamp",
                                ));
                            }
                            let start = u64::try_from(product / u128::from(self.info.timebase_den))
                                .map_err(|_| Fault::new(LIMIT, "ALAC packet timestamp extent"))?;
                            if start >= plan.total || start != self.position {
                                return Err(Fault::new(
                                    INVALID,
                                    "Additional/inconsistent ALAC packet for selected edit",
                                ));
                            }
                            let duration = unsafe { (*self.packet.as_ptr()).duration };
                            if duration <= 0 {
                                return Err(Fault::new(INVALID, "ALAC packet duration missing"));
                            }
                            let product = (duration as u128)
                                * u128::from(self.info.timebase_num)
                                * u128::from(self.spec.sample_rate);
                            if !product.is_multiple_of(u128::from(self.info.timebase_den)) {
                                return Err(Fault::new(INVALID, "ALAC fractional packet duration"));
                            }
                            let frames =
                                u32::try_from(product / u128::from(self.info.timebase_den))
                                    .map_err(|_| Fault::new(LIMIT, "ALAC packet frame extent"))?;
                            if frames == 0 || frames as usize > plan.frame_length() {
                                return Err(Fault::new(INVALID, "ALAC packet/cookie time extent"));
                            }
                            self.alac_pending_frame =
                                Some(crate::mp4_presentation::AlacPacket { start, frames });
                        }
                        if let Some(framing) = self.io.adts.as_ref() {
                            use ffmpeg::codec::packet::Ref;
                            if self.packet.position() < 0
                                || self.packet.position() as u64 != self.adts_packet_offset
                            {
                                return Err(Fault::new(
                                    INVALID,
                                    "ADTS native packet byte position",
                                ));
                            }
                            let packet_header = framing
                                .packet(
                                    self.packet
                                        .data()
                                        .ok_or_else(|| Fault::new(INVALID, "Empty ADTS packet"))?,
                                )
                                .map_err(adts_fault)?;
                            if self.adts_packet_offset == 0
                                && self.packet.data().unwrap().get(..self.io.bootstrap_len)
                                    != Some(&self.io.bootstrap[..self.io.bootstrap_len])
                            {
                                return Err(Fault::new(
                                    INVALID,
                                    "ADTS original bootstrap bytes changed",
                                ));
                            }
                            self.adts_timeline
                                .stage(framing, packet_header, self.adts_packet_frames)
                                .map_err(adts_fault)?;
                            let length = packet_header.length();
                            self.adts_packet_offset = self
                                .adts_packet_offset
                                .checked_add(length as u64)
                                .ok_or_else(|| {
                                    Fault::new(LIMIT, "ADTS packet coverage overflow")
                                })?;
                            // Raw ADTS carries no PTS. Do not invoke a probing
                            // decoder to invent one: timestamp the authenticated
                            // original coded packet in the demuxer's rational
                            // timebase, then require the received frame to carry
                            // that exact untrimmed sample origin. Existing native
                            // timestamps, if any, must already agree.
                            // The checked configuration proves exact ticks at
                            // the already verified 1/28,224,000 native timebase.
                            // Received frames still prove the full rational
                            // source-frame equality independently in Timeline.
                            let ticks = framing.configuration().unwrap().frame_ticks();
                            let duration = ticks
                                .checked_mul(u64::from(packet_header.raw_blocks()))
                                .ok_or_else(|| {
                                    Fault::new(LIMIT, "ADTS transport duration overflow")
                                })?;
                            if self.packet.duration() < 0
                                || (self.packet.duration() != 0
                                    && self.packet.duration() as u64 != duration)
                            {
                                return Err(Fault::new(
                                    INVALID,
                                    "ADTS native/coded transport duration disagreement",
                                ));
                            }
                            let timestamp = u128::from(self.adts_packet_frames)
                                .checked_mul(u128::from(ticks))
                                .ok_or_else(|| {
                                    Fault::new(LIMIT, "ADTS packet timestamp overflow")
                                })?;
                            let pts = i64::try_from(timestamp)
                                .map_err(|_| Fault::new(LIMIT, "ADTS packet timestamp range"))?;
                            if self.packet.pts().is_some_and(|v| v != pts)
                                || self.packet.dts().is_some_and(|v| v != pts)
                            {
                                return Err(Fault::new(
                                    INVALID,
                                    "ADTS native/coded packet timestamp disagreement",
                                ));
                            }
                            self.packet.set_pts(Some(pts));
                            self.packet.set_dts(Some(pts));
                            self.adts_packet_frames = self
                                .adts_packet_frames
                                .checked_add(u64::from(packet_header.raw_blocks()))
                                .ok_or_else(|| Fault::new(LIMIT, "ADTS packet count overflow"))?;
                            self.adts_packet_transports =
                                self.adts_packet_transports.checked_add(1).ok_or_else(|| {
                                    Fault::new(LIMIT, "ADTS transport count overflow")
                                })?;
                            let mut side_size = 0usize;
                            let side = unsafe {
                                sys::av_packet_get_side_data(
                                    self.packet.as_ptr(),
                                    sys::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                                    &mut side_size,
                                )
                            };
                            if !side.is_null() || side_size != 0 {
                                return Err(Fault::new(
                                    UNSUPPORTED,
                                    "ADTS packet skip data unqualified",
                                ));
                            }
                        }
                        if self.info.codec == CODEC_WAVPACK {
                            if self.wavpack_pending.is_some() {
                                return Err(Fault::new(INVALID, "WV packet/frame ordering"));
                            }
                            let context = unsafe { self.codec.as_ref().unwrap().as_ptr() };
                            let version = unsafe {
                                if (*context).extradata.is_null() || (*context).extradata_size != 2
                                {
                                    return Err(Fault::new(INVALID, "WV original version extent"));
                                }
                                u16::from_le_bytes(
                                    std::slice::from_raw_parts((*context).extradata, 2)
                                        .try_into()
                                        .unwrap(),
                                )
                            };
                            crate::wavpack::allocation_facts(
                                self.packet
                                    .data()
                                    .ok_or_else(|| Fault::new(INVALID, "Empty WavPack packet"))?,
                                self.spec.channels,
                                self.spec.speaker_mask,
                                self.spec.sample_rate,
                            )?;
                            let original = self
                                .wavpack_source
                                .ok_or_else(|| Fault::new(INTERNAL, "WV missing original facts"))?;
                            if version != original.version {
                                return Err(Fault::new(INVALID, "WV version authority"));
                            }
                            self.wavpack_pending = Some(crate::wavpack::packet_for_source(
                                self.packet
                                    .data()
                                    .ok_or_else(|| Fault::new(INVALID, "Empty WavPack packet"))?,
                                original,
                                self.position,
                                self.spec.channels,
                                self.spec.sample_rate,
                            )?);
                            self.wavpack_physical_packet()?;
                        }
                        if self.info.codec == CODEC_FLAC {
                            if self.flac_pending_samples.is_some() {
                                return Err(Fault::new(INVALID, "FLAC packet/frame ordering"));
                            }
                            self.flac_pending_samples =
                                Some(
                                    self.flac_timeline.packet(self.packet.data().ok_or_else(
                                        || Fault::new(INVALID, "Empty FLAC packet"),
                                    )?)?,
                                );
                        }
                        self.pending = true;
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.io.check()?;
                        self.eof = true;
                    }
                    Err(e) => {
                        self.io.check_native_failure()?;
                        return Err(native(e.into()));
                    }
                }
            }
        }
        Err(Fault::new(LIMIT, "Decoder progress budget"))
    }
    /// Lossless promoted pairs use native coarse seek plus timestamp-checked
    /// preroll/discard. Other candidates use progress-sliced origin replay. All seek
    /// paths reuse the same pinned source and report no approximate success.
    pub fn seek(&mut self, target: u64) -> Result<u32> {
        if self.info.flags & TOTAL_KNOWN != 0 && target > self.info.total_frames {
            return Ok(INVALID);
        }
        let revision = self
            .info
            .segment_revision
            .checked_add(1)
            .ok_or_else(|| Fault::new(LIMIT, "Segment overflow"))?;
        let alac_end = self.alac_presentation.is_some() && target == self.info.total_frames;
        let wavpack_end = self.wavpack_source.is_some()
            && self.info.flags & TOTAL_KNOWN != 0
            && target == self.info.total_frames;
        if self.info.codec == CODEC_ALAC && target > 0 && !alac_end {
            self.prepare_indexed_seek(target)?;
        } else {
            // Codec-trim paths retain origin state across bounded progress slices. No
            // automatic-skip state is combined with a second manual trim.
            let source = self.io.source;
            let cancel = self.io.canceled;
            let kind = self.kind;
            self.retire_codec_and_input()?;
            self.avio.retire()?;
            let mut replacement = Self::with_owner(source, cancel, kind)?;
            if replacement.adts_origin != self.adts_origin || replacement.adts_pce != self.adts_pce
            {
                return Err(Fault::new(
                    INVALID,
                    "Original ADTS envelope changed during seek",
                ));
            }
            if replacement.aac_configuration != self.aac_configuration
                || self.aac_configuration.is_some()
                    && (replacement.spec.sample_rate != self.spec.sample_rate
                        || replacement.spec.channels != self.spec.channels
                        || replacement.spec.speaker_mask != self.spec.speaker_mask
                        || replacement.spec.representation != self.spec.representation
                        || replacement.spec.valid_bits != self.spec.valid_bits)
            {
                return Err(Fault::new(
                    INVALID,
                    "AAC original configuration changed during seek",
                ));
            }
            if replacement.aac_presentation != self.aac_presentation {
                return Err(Fault::new(INVALID, "AAC presentation changed during seek"));
            }
            // The previous public cursor/revision survives every constructor,
            // preroll, tail-drain and final source/cancel failure. The previous
            // codec has already retired; only its bounded residual frame,
            // packet and Io owners overlap this candidate.
            if replacement.alac_presentation != self.alac_presentation {
                return Err(Fault::new(
                    INVALID,
                    "Original ALAC edit/cookie changed during seek",
                ));
            }
            if replacement.wavpack_source != self.wavpack_source
                || self.wavpack_source.is_some()
                    && (replacement.spec.sample_rate != self.spec.sample_rate
                        || replacement.spec.channels != self.spec.channels
                        || replacement.spec.speaker_mask != self.spec.speaker_mask
                        || replacement.spec.representation != self.spec.representation
                        || replacement.spec.valid_bits != self.spec.valid_bits)
            {
                return Err(Fault::new(
                    INVALID,
                    "WV original descriptor changed during seek",
                ));
            }
            if self.wavpack_source.is_some() && self.info.flags & TOTAL_OBSERVED != 0 {
                // Original unknown-total authority remains separate from an
                // actual EOF count observed on this pinned source incarnation.
                replacement.info.total_frames = self.info.total_frames;
                replacement.info.flags |= TOTAL_KNOWN | TOTAL_OBSERVED;
            }
            if (alac_end || self.wavpack_source.is_some_and(|s| s.total.is_some())) && target > 0 {
                // Fast coarse positioning occurs only in the unpublished candidate.
                replacement.prepare_indexed_seek(target)?;
            }
            replacement.preroll(target)?;
            if wavpack_end && replacement.next()? {
                return Err(Fault::new(INVALID, "WV end seek has extra decoded frame"));
            }
            if let Some(origin) = self.io.ogg.as_ref().and_then(crate::ogg::Ogg::origin) {
                // target0 ordinarily needs no preroll; stage its first frame to
                // authenticate the replacement coordinate before committing it.
                if replacement
                    .io
                    .ogg
                    .as_ref()
                    .and_then(crate::ogg::Ogg::origin)
                    .is_none()
                {
                    replacement.next()?;
                }
                if replacement
                    .io
                    .ogg
                    .as_ref()
                    .and_then(crate::ogg::Ogg::origin)
                    != Some(origin)
                {
                    return Err(Fault::new(
                        INVALID,
                        "Original Opus coordinate changed during seek",
                    ));
                }
                replacement.io.check()?;
            }
            replacement.info.segment_revision = revision;
            if replacement.wavpack_source.is_some() {
                replacement.io.check()?;
            }
            // The old output can own a pool entry after its codec retired. Free
            // its native data before publication, so a refused credit cannot
            // publish the candidate cursor/revision. The Frame root stays owned.
            if self.opus_header.is_some() {
                unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()); }
                if let Some(e)=crate::opus_pool::fault(&self.io.canceled.ledger.counts()){return Err(e);}
                use ffmpeg::codec::packet::Mut;
                unsafe{sys::av_packet_unref(self.packet.as_mut_ptr());}
                if let Some(e)=crate::packet_payload::fault(&self.io.canceled.ledger.counts()){return Err(e);}
            }
            if self.wavpack_source.is_some() {
                unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()); }
                if let Some(e)=crate::mov_framepool::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::mov_pcm::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::mov_controls::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::flac_pcm::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::flac_controls::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::flac_framepool::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::wavpack_arrays::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::wavpack_controls::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::wavpack_pcm::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
            }
            if matches!(self.info.codec,CODEC_FLAC|CODEC_AAC_LC|CODEC_ALAC) {
                // A leased old PCM plane can outlive its codec/FramePool.
                // Retire it before publishing any replacement state.
                unsafe { sys::av_frame_unref(self.frame.as_mut_ptr()); }
                if let Some(e)=crate::mov_framepool::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::mov_pcm::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::mov_controls::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::flac_pcm::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                if let Some(e)=crate::flac_controls::ledger_fault(self.io.canceled.ledger,true){return Err(e);}
                replacement.io.check()?;
            }
            *self = replacement;
            return Ok(OK);
        }
        self.preroll(target)?;
        self.info.segment_revision = revision;
        Ok(OK)
    }
    fn wavpack_physical_packet(&mut self) -> Result<()> {
        let at = u64::try_from(self.packet.position())
            .map_err(|_| Fault::new(INVALID, "WV physical packet position"))?;
        if let Some(expected) = self.wavpack_next_byte
            && expected != at
        {
            let (bytes, requests) =
                crate::admission::wavpack_gap(self.io.source, &self.io.canceled, expected, at)?;
            self.io.work = self
                .io
                .work
                .checked_add(bytes)
                .filter(|n| *n <= 64 * 1024 * 1024)
                .ok_or_else(|| Fault::new(LIMIT, "WV gap byte work"))?;
            self.io.requests = self
                .io
                .requests
                .checked_add(requests)
                .filter(|n| *n <= 65536)
                .ok_or_else(|| Fault::new(LIMIT, "WV gap request work"))?;
            self.io.check()?;
        }
        self.wavpack_next_byte = Some(
            at.checked_add(self.packet.size() as u64)
                .filter(|n| *n <= self.io.source.length)
                .ok_or_else(|| Fault::new(INVALID, "WV original packet extent"))?,
        );
        Ok(())
    }
    fn prepare_indexed_seek(&mut self, target: u64) -> Result<()> {
        self.io.work = 0;
        self.io.requests = 0;
        self.opus_work.reset();
        self.io.check()?;
        let raw_target = (u128::from(target.saturating_sub(1))
            * u128::from(self.info.timebase_den))
            / (u128::from(self.info.timebase_num) * u128::from(self.spec.sample_rate));
        let timestamp =
            i64::try_from(raw_target).map_err(|_| Fault::new(LIMIT, "Seek timestamp"))?;
        let code = unsafe {
            sys::avformat_seek_file(
                self.input.as_mut().unwrap().as_mut_ptr(),
                self.info.stream_index as i32,
                i64::MIN,
                timestamp,
                timestamp,
                sys::AVSEEK_FLAG_BACKWARD,
            )
        };
        self.io.check()?;
        if code < 0 {
            return Err(native(code));
        }
        self.codec.as_mut().unwrap().flush();
        unsafe {
            use ffmpeg::codec::packet::Mut;
            sys::av_packet_unref(self.packet.as_mut_ptr());
            sys::av_frame_unref(self.frame.as_mut_ptr());
        }
        // Indexed seek may retire a cold Buffer/reference at this exact boundary.
        // Check actual credit before resetting or publishing the logical cursor.
        self.io.check()?;
        self.offset = 0;
        self.pending = false;
        self.eof = false;
        self.drain = false;
        self.ended = false;
        self.position = 0;
        self.seek_anchor = Some(target);
        self.alac_pending_frame = None;
        self.wavpack_pending = None;
        self.wavpack_next_byte = None;
        self.alac_frame_start = 0;
        Ok(())
    }
    fn preroll(&mut self, target: u64) -> Result<()> {
        if let Some(integrity) = self.integrity.as_mut() {
            integrity.abandon()?;
        }
        let silence = self.aac_presentation.map_or(0, |p| p.silence);
        if self.position < silence {
            // This is arithmetic presentation positioning, never codec/source
            // progress and never a budget-renewing reconstruction slice.
            self.position = target.min(silence);
        }
        let source_target = target.saturating_sub(silence);
        let mut slices = 0u128;
        let mut bytes = 0u128;
        let mut requests = 0u128;
        while self.position < target {
            self.io.check()?;
            if self.offset >= self.frame.samples() && !self.next()? {
                return Err(Fault::new(INVALID, "Seek beyond actual EOF"));
            }
            let n = (target - self.position).min((self.frame.samples() - self.offset) as u64);
            // A native anchor may equal target; otherwise zero output cannot
            // renew the read budget or keep reconstruction alive indefinitely.
            if n == 0 && self.position < target {
                return Err(Fault::new(LIMIT, "Seek made no source-frame progress"));
            }
            self.offset += n as usize;
            self.position += n;
            self.io.check()?;
            if n > 0 {
                slices += 1;
                bytes += u128::from(self.io.work);
                requests += u128::from(self.io.requests);
                // Keep cumulative accounting distinct from renewable allowances.
                // The first slice includes bounded open/index admission. A read
                // cannot exceed either the pinned extent or 32 KiB; repeated
                // native reads remain subject to both cumulative and slice bounds.
                let per_request = self.io.view.logical_length().min(32768);
                if slices > u128::from(source_target)
                    || bytes > slices * 64 * 1024 * 1024
                    || requests > slices * 65536
                    || bytes > requests * u128::from(per_request)
                {
                    return Err(Fault::new(LIMIT, "Cumulative seek work"));
                }
                // Only consumed decoded frames renew a slice: <=64 MiB,
                // <=65536 callbacks and next's <=4096 no-output steps. At least
                // one frame per slice bounds total slices by target (+ opening
                // admission); no history/index/second decoder grows with target.
                self.io.work = 0;
                self.io.requests = 0;
                self.opus_work.reset();
            }
        }
        if self.aac_presentation.is_some() && target == self.info.total_frames {
            self.finish_aac_edit()?;
        }
        if self.alac_presentation.is_some() && target == self.info.total_frames {
            self.finish_alac_edit()?;
        }
        #[cfg(test)]
        if CANCEL_SEEK_COMMIT.replace(false) {
            self.io.canceled.store(true, Ordering::Release);
        }
        self.io.check()?;
        Ok(())
    }
    fn validate_native_frame(&self) -> Result<()> {
        let raw = unsafe { self.frame.as_ptr() };
        let ch = self.spec.channels as usize;
        let fmt = self.frame.format();
        let frames = self.frame.samples();
        let width = fmt.bytes();
        let integer = match fmt {
            ffmpeg::format::Sample::U8(_) => self.spec.valid_bits <= 8,
            ffmpeg::format::Sample::I16(_) => self.spec.valid_bits <= 16,
            ffmpeg::format::Sample::I32(_) => self.spec.valid_bits <= 32,
            _ => false,
        };
        let scalar = if self.spec.representation == F32
            && matches!(self.info.codec, CODEC_WAVPACK | CODEC_AAC_LC)
        {
            matches!(fmt, ffmpeg::format::Sample::F32(_)) && self.spec.valid_bits == 32
        } else {
            integer && self.spec.representation == I32
        };
        if !scalar
            || self.frame.channels() as u32 != self.spec.channels
            || self.frame.rate() != self.spec.sample_rate
            || unsafe {
                (*raw).ch_layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                    || (*raw).ch_layout.u.mask != self.spec.speaker_mask
            }
        {
            return Err(Fault::new(
                INVALID,
                "Native decoded scalar/layout/rate changed",
            ));
        }
        let bytes = frames
            .checked_mul(if fmt.is_planar() { 1 } else { ch })
            .and_then(|n| n.checked_mul(width))
            .ok_or_else(|| Fault::new(LIMIT, "Lossless frame plane extent"))?;
        if bytes > i32::MAX as usize
            || unsafe { (*raw).extended_data.is_null() || (*raw).linesize[0] < bytes as i32 }
        {
            return Err(Fault::new(INTERNAL, "Lossless frame plane extent"));
        }
        for c in 0..if fmt.is_planar() { ch } else { 1 } {
            if unsafe { (*(*raw).extended_data.add(c)).is_null() } {
                return Err(Fault::new(INTERNAL, "Lossless frame plane pointer"));
            }
        }
        Ok(())
    }
    fn validate_alac_frame(&self, plan: crate::mp4_presentation::Alac) -> Result<()> {
        let frames = self.frame.samples();
        let facts = plan.facts;
        let fmt = self.frame.format();
        if frames == 0 || frames > plan.frame_length() || frames > 65536 {
            return Err(Fault::new(INVALID, "ALAC packet/cookie frame extent"));
        }
        if self.info.raw_pts == i64::MIN
            || self.frame.rate() != facts.rate
            || self.frame.channels() as u32 != facts.channels
            || !matches!(
                (facts.valid_bits, fmt),
                (16, ffmpeg::format::Sample::I16(_))
                    | (20 | 24 | 32, ffmpeg::format::Sample::I32(_))
            )
        {
            return Err(Fault::new(
                INVALID,
                "ALAC decoded facts disagree with edit plan",
            ));
        }
        let raw = unsafe { self.frame.as_ptr() };
        let width = fmt.bytes();
        let channels = facts.channels as usize;
        let bytes = frames
            .checked_mul(channels)
            .and_then(|n| n.checked_mul(width))
            .ok_or_else(|| Fault::new(LIMIT, "ALAC decoded plane extent"))?;
        if bytes > 8 * 1024 * 1024 {
            return Err(Fault::new(LIMIT, "Decoded frame limit"));
        }
        let plane_bytes = frames * if fmt.is_planar() { 1 } else { channels } * width;
        unsafe {
            let codec = self.codec.as_ref().unwrap().as_ptr();
            if (*codec).bits_per_raw_sample as u32 != facts.valid_bits
                || (*raw).ch_layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                || (*raw).ch_layout.u.mask != facts.mask
                || (*raw).extended_data.is_null()
                || (*raw).linesize[0] < plane_bytes as i32
            {
                return Err(Fault::new(INVALID, "ALAC native edit-plan/plane mismatch"));
            }
            for channel in 0..if fmt.is_planar() { channels } else { 1 } {
                if (*(*raw).extended_data.add(channel)).is_null() {
                    return Err(Fault::new(INTERNAL, "Frame plane pointer"));
                }
            }
        }
        Ok(())
    }
    fn finish_alac_edit(&mut self) -> Result<()> {
        self.io.check()?;
        if self.ended {
            return Ok(());
        }
        let plan = self
            .alac_presentation
            .ok_or_else(|| Fault::new(INTERNAL, "ALAC edit owner"))?;
        if self.position != plan.total {
            return Err(Fault::new(INVALID, "ALAC terminal presentation position"));
        }
        let frames = self.frame.samples();
        if plan.total > 0 {
            // Only the already validated, associated intersecting packet may
            // contribute residual samples. No following packet is discarded.
            self.validate_alac_frame(plan)?;
            let endpoint = self
                .alac_frame_start
                .checked_add(frames as u64)
                .ok_or_else(|| Fault::new(LIMIT, "ALAC terminal packet extent"))?;
            if self.alac_frame_start >= plan.total
                || endpoint < plan.total
                || self.alac_frame_start.checked_add(self.offset as u64) != Some(plan.total)
                || self.offset > frames
                || frames - self.offset >= plan.frame_length()
            {
                return Err(Fault::new(INVALID, "ALAC unproven terminal packet tail"));
            }
            self.offset = frames;
        } else if frames != 0 {
            return Err(Fault::new(INVALID, "ALAC empty edit decoded samples"));
        }
        if self.next()? {
            return Err(Fault::new(
                INVALID,
                "ALAC additional selected samples after edit",
            ));
        }
        #[cfg(test)]
        if CANCEL_ALAC_END_COMMIT.replace(false) {
            self.io.canceled.store(true, Ordering::Release);
        }
        self.io.check()?;
        Ok(())
    }
    /// The selected large edit uses an unedited coded timeline. Native AAC
    /// owns the one initial skip; application silence and terminal trim retain
    /// their authenticated presentation owners. No packet audio is rewritten.
    fn correct_aac_initial_skip(&mut self, plan: crate::mp4_presentation::Aac) -> Result<()> {
        use ffmpeg::codec::packet::{Mut, Ref};
        if self.packet.pts() != Some(0) {
            return Err(Fault::new(INVALID, "AAC raw initial packet coordinate"));
        }
        let needed = crate::aac_configuration::initial_skip(plan.media_start)?;
        let mut size = 0usize;
        let mut data = unsafe {
            sys::av_packet_get_side_data(
                self.packet.as_ptr(),
                sys::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                &mut size,
            )
        };
        if data.is_null() {
            data = unsafe {
                sys::av_packet_new_side_data(
                    self.packet.as_mut_ptr(),
                    sys::AVPacketSideDataType::AV_PKT_DATA_SKIP_SAMPLES,
                    10,
                )
            };
            if data.is_null() {
                return Err(Fault::new(LIMIT, "AAC initial skip allocation"));
            }
            size = 10;
            unsafe {
                ptr::write_bytes(data, 0, size);
            }
        }
        if size != 10 {
            return Err(Fault::new(INVALID, "AAC initial skip extent"));
        }
        let bytes = unsafe { std::slice::from_raw_parts_mut(data, size) };
        // Original terminal-discard metadata is preserved. The explicit selected
        // edit, rather than implicit priming metadata, owns initial positioning.
        bytes[..4].copy_from_slice(&needed.to_le_bytes());
        Ok(())
    }
    fn finish_aac_edit(&mut self) -> Result<()> {
        // Native MOV/codec is the sole initial-skip owner. Only the proven
        // missing AAC terminal discard is ours; leading silence is not padding.
        for _ in 0..4 {
            self.padding_discarded = self
                .padding_discarded
                .checked_add(self.frame.samples().saturating_sub(self.offset))
                .ok_or_else(|| Fault::new(LIMIT, "AAC tail overflow"))?;
            self.offset = self.frame.samples();
            if self.padding_discarded
                > self.aac_configuration.map_or(1024, |c| c.frame_samples) as usize - 1
            {
                return Err(Fault::new(INVALID, "AAC edit tail exceeds one codec frame"));
            }
            if !self.next()? {
                #[cfg(test)]
                if CANCEL_AAC_END_COMMIT.replace(false) {
                    self.io.canceled.store(true, Ordering::Release);
                }
                self.io.check()?;
                return Ok(());
            }
        }
        Err(Fault::new(LIMIT, "AAC tail progress"))
    }
    pub unsafe fn read(&mut self, p: &mut Pcm, spec: &mut Spec) -> Result<u32> {
        p.frames=0;
        self.io.work = 0;
        self.io.requests = 0;
        self.opus_work.reset();
        self.io.check()?;
        let representation = if p.reserved == 0 {
            self.spec.representation
        } else {
            p.reserved
        };
        // Never narrow native f64 or >24-bit integer through an app f32 bridge.
        if representation == F32
            && (self.spec.representation == F64
                || (self.spec.representation == I32 && self.spec.valid_bits > 24))
        {
            return Ok(UNSUPPORTED);
        }
        if let Some(presentation) = self.aac_presentation
            && self.position < presentation.silence
        {
            if !matches!(representation, F32 | F64) {
                return Err(Fault::new(INVALID, "Requested representation"));
            }
            let width = if representation == F64 { 8 } else { 4 };
            let stride = self.spec.channels as usize * width;
            let count = (p.capacity_bytes as usize / stride)
                .min((presentation.silence - self.position).min(usize::MAX as u64) as usize);
            if count == 0 {
                return Ok(CAPACITY);
            }
            let next_position = self.position + count as u64;
            self.io.check()?;
            // A silence operation never enters the media decoder. Every
            // fallible check precedes caller bytes or cursor publication.
            crate::source_publication::validate_decoder(self.io.canceled,self.io.source,self.kind,self)?;
            unsafe { ptr::write_bytes(p.data, 0, count * stride) };
            p.frames = count as u32;
            p.start_frame = self.position;
            p.representation = representation;
            *spec = self.spec;
            self.position = next_position;
            return Ok(OK);
        }
        let aac_edit_tail = self.info.codec == CODEC_AAC_LC
            && self.info.container == MP4
            && self.info.flags & TOTAL_KNOWN != 0;
        let mut exhausted = false;
        if aac_edit_tail && self.position == self.info.total_frames {
            // Automatic decoder skip owns initial delay. MOV does not propagate
            // the final short packet duration as discard side data in this tuple.
            // Consume only the at-most-one AAC-LC frame of proven edit tail here;
            // still receive/read/drain actual EOF and honor every native failure.
            self.finish_aac_edit()?;
            exhausted = true;
        }
        if self.alac_presentation.is_some() && self.position == self.info.total_frames {
            self.finish_alac_edit()?;
            exhausted = true;
        }
        if exhausted || (self.offset >= self.frame.samples() && !self.next()?) {
            self.io.check()?;
            crate::source_publication::validate_decoder(self.io.canceled,self.io.source,self.kind,self)?;
            p.frames = 0;
            p.start_frame = self.position;
            p.representation = representation;
            *spec = self.spec;
            return Ok(EOF);
        }
        let ch = self.spec.channels as usize;
        let frames = self.frame.samples();
        let fmt = self.frame.format();
        let width = fmt.bytes();
        if frames == 0
            || frames
                > if self.info.codec == CODEC_WAVPACK {
                    crate::wavpack::MAX_NATIVE_FRAMES
                } else {
                    65536
                }
            || width == 0
            || frames
                .checked_mul(ch)
                .and_then(|n| n.checked_mul(width))
                .is_none_or(|n| {
                    n > if self.info.codec == CODEC_WAVPACK {
                        18 * crate::wavpack::MAX_NATIVE_FRAMES * 4
                    } else {
                        8 * 1024 * 1024
                    }
                })
        {
            return Err(Fault::new(LIMIT, "Decoded frame limit"));
        }
        let raw = unsafe { self.frame.as_ptr() };
        if self.frame.rate() != self.spec.sample_rate
            || self.frame.channels() as u32 != self.spec.channels
        {
            return Err(Fault::new(UNSUPPORTED, "Stream configuration changed"));
        }
        if unsafe {
            (*raw).ch_layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                && (*raw).ch_layout.u.mask != self.spec.speaker_mask
        } {
            return Err(Fault::new(UNSUPPORTED, "Speaker identities changed"));
        }
        if !matches!(
            (self.spec.representation, fmt),
            (
                I32,
                ffmpeg::format::Sample::U8(_)
                    | ffmpeg::format::Sample::I16(_)
                    | ffmpeg::format::Sample::I32(_)
            ) | (F32, ffmpeg::format::Sample::F32(_))
                | (F64, ffmpeg::format::Sample::F64(_))
        ) {
            return Err(Fault::new(UNSUPPORTED, "Native representation changed"));
        }
        let planar = fmt.is_planar();
        let plane_bytes = frames * if planar { 1 } else { ch } * width;
        if unsafe { (*raw).extended_data.is_null() || (*raw).linesize[0] < plane_bytes as i32 } {
            return Err(Fault::new(INTERNAL, "Frame plane extent"));
        }
        for channel in 0..if planar { ch } else { 1 } {
            if unsafe { (*(*raw).extended_data.add(channel)).is_null() } {
                return Err(Fault::new(INTERNAL, "Frame plane pointer"));
            }
        }
        let out_width = if representation == F64 { 8 } else { 4 };
        let mut count = (frames - self.offset).min(p.capacity_bytes as usize / (ch * out_width));
        if self.info.codec == CODEC_WAVPACK {
            count = count.min(crate::wavpack::MAX_OUTPUT_FRAMES);
        }
        if aac_edit_tail || self.alac_presentation.is_some() {
            count = count.min(self.info.total_frames.saturating_sub(self.position) as usize);
        }
        if count == 0 {
            return Ok(CAPACITY);
        }
        if self.info.flags & TOTAL_KNOWN != 0
            && self
                .position
                .checked_add(count as u64)
                .is_none_or(|n| n > self.info.total_frames)
        {
            return Err(Fault::new(INVALID, "PCM exceeds declared lossless total"));
        }
        // Validate the entire source region before touching caller storage.
        self.io.check()?;
        for i in 0..count * ch {
            let value = unsafe { sample(raw, fmt, self.offset, ch, i) }?;
            if !value.1.is_finite() {
                return Err(Fault::new(INVALID, "Nonfinite PCM"));
            }
        }
        crate::source_publication::validate_decoder(self.io.canceled,self.io.source,self.kind,self)?;
        if let Some(integrity) = self.integrity.as_mut() {
            // sample was fully validated above; hash original integers exactly
            // once per published source sample, before requested float conversion.
            integrity.update(
                (0..count * ch).map(|i| unsafe { sample(raw, fmt, self.offset, ch, i).unwrap().0 }),
            )?;
        }
        for i in 0..count * ch {
            let (integer, float) = unsafe { sample(raw, fmt, self.offset, ch, i) }?;
            unsafe {
                match representation {
                    I32 => ptr::write_unaligned(p.data.add(i * 4).cast::<i32>(), integer),
                    F32 => ptr::write_unaligned(p.data.add(i * 4).cast::<f32>(), float as f32),
                    F64 => ptr::write_unaligned(p.data.add(i * 8).cast::<f64>(), float),
                    _ => return Err(Fault::new(INVALID, "Requested representation")),
                }
            }
        }
        p.frames = count as u32;
        p.start_frame = self.position;
        p.representation = representation;
        *spec = self.spec;
        self.position = self
            .position
            .checked_add(count as u64)
            .ok_or_else(|| Fault::new(LIMIT, "Presentation overflow"))?;
        self.offset += count;
        Ok(OK)
    }
}
unsafe fn sample(
    raw: *const sys::AVFrame,
    fmt: ffmpeg::format::Sample,
    offset: usize,
    ch: usize,
    i: usize,
) -> Result<(i32, f64)> {
    let (plane, index) = if fmt.is_planar() {
        (i % ch, offset + i / ch)
    } else {
        (0, offset * ch + i)
    };
    let data = unsafe { *(*raw).extended_data.add(plane) };
    let integer = unsafe {
        match fmt {
            ffmpeg::format::Sample::U8(_) => (i32::from(*data.add(index)) - 128) << 24,
            ffmpeg::format::Sample::I16(_) => {
                i32::from(ptr::read_unaligned(data.cast::<i16>().add(index))) << 16
            }
            ffmpeg::format::Sample::I32(_) => ptr::read_unaligned(data.cast::<i32>().add(index)),
            ffmpeg::format::Sample::F32(_) => {
                return Ok((
                    0,
                    f64::from(ptr::read_unaligned(data.cast::<f32>().add(index))),
                ));
            }
            ffmpeg::format::Sample::F64(_) => {
                return Ok((0, ptr::read_unaligned(data.cast::<f64>().add(index))));
            }
            _ => return Err(Fault::new(UNSUPPORTED, "Native representation")),
        }
    };
    Ok((integer, f64::from(integer) / 2147483648.0))
}
unsafe extern "C" fn deny_open(
    _: *mut sys::AVFormatContext,
    _: *mut *mut sys::AVIOContext,
    _: *const std::ffi::c_char,
    _: i32,
    _: *mut *mut sys::AVDictionary,
) -> i32 {
    -13
}
fn again(e: ffmpeg::Error) -> bool {
    matches!(e, ffmpeg::Error::Other { errno: 11 })
}
pub(crate) fn native(code: i32) -> Fault {
    Fault {
        status: if code == sys::AVERROR_INVALIDDATA {
            INVALID
        } else if code == -12 {
            LIMIT
        } else if code == sys::AVERROR_PATCHWELCOME {
            // The matched demuxer recognizes a feature/version it cannot
            // implement. Preserve capability refusal rather than inventing IO.
            UNSUPPORTED
        } else {
            IO
        },
        cause: 0,
        native: code,
        message: "FFmpeg operation failed",
    }
}
#[cfg(test)]
mod read_budget_tests {
    use super::*;
    #[test]
    fn selected_audio_packet_cap_and_nonselected_picture_discard() {
        let cap = 4 * 1024 * 1024;
        let mut audio = ffmpeg::Packet::new(cap);
        audio.set_stream(0);
        assert!(select_audio_packet(&mut audio, 0).unwrap());
        assert_eq!(audio.size(), cap);
        let mut oversized_audio = ffmpeg::Packet::new(cap + 1);
        oversized_audio.set_stream(0);
        let fault = select_audio_packet(&mut oversized_audio, 0).unwrap_err();
        assert_eq!((fault.status, fault.message), (LIMIT, "Packet limit"));
        assert_eq!(oversized_audio.size(), cap + 1);
        let mut picture = ffmpeg::Packet::new(cap + 54);
        picture.set_stream(1);
        assert!(!select_audio_packet(&mut picture, 0).unwrap());
        assert_eq!(picture.size(), 0); // Native packet reference is released now.
    }

    unsafe extern "C" fn one_byte(
        context: *mut c_void,
        _: u64,
        out: *mut u8,
        cap: u32,
        actual: *mut u32,
        cause: *mut u64,
    ) -> u32 {
        unsafe {
            *(context.cast::<u32>()) += 1;
            assert!(cap > 0);
            *out = 23;
            *actual = 1;
            *cause = 0;
        }
        OK
    }
    #[test]
    fn short_reads_charge_actual_bytes_and_stop_at_finite_budget() {
        let mut calls = 0u32;
        let mut io = Io {
            source: Source {
                size: size_of::<Source>() as u32,
                flags: 0,
                context: (&mut calls as *mut u32).cast(),
                read_at: Some(one_byte),
                length: 100,
            },
            view: crate::source_envelope::SourceView::raw(100),
            position: 0,
            work: 64 * 1024 * 1024 - 2,
            requests: 0,
            ogg: None,
            adts: None,
            bootstrap: [0; crate::adts::MAX_BOOTSTRAP],
            bootstrap_len: 0,
            bootstrap_sent: 0,
            physical_eof: false,
            canceled: crate::backing::Owner::fresh_test(),
            error: None,
        };
        let mut out = [0u8; 32];
        let context = (&mut io as *mut Io).cast();
        assert_eq!(unsafe { read_io(context, out.as_mut_ptr(), 32) }, 1);
        assert_eq!(unsafe { read_io(context, out.as_mut_ptr(), 32) }, 1);
        assert_eq!(io.work, 64 * 1024 * 1024);
        assert_eq!(calls, 2);
        assert!(unsafe { read_io(context, out.as_mut_ptr(), 32) } < 0);
        assert_eq!(calls, 2);
        assert_eq!(io.check().unwrap_err().status, LIMIT);
    }

    #[test]
    fn completed_adts_validation_failure_charges_actual_bytes_once() {
        let mut calls = 0u32;
        let mut io = Io {
            source: Source {
                size: size_of::<Source>() as u32,
                flags: 0,
                context: (&mut calls as *mut u32).cast(),
                read_at: Some(one_byte),
                length: 100,
            },
            view: crate::source_envelope::SourceView::raw(100),
            position: 0,
            work: 10,
            requests: 0,
            ogg: None,
            adts: Some(crate::adts::Framing::new(100)),
            bootstrap: [0; crate::adts::MAX_BOOTSTRAP],
            bootstrap_len: 0,
            bootstrap_sent: 7,
            physical_eof: false,
            canceled: crate::backing::Owner::fresh_test(),
            error: None,
        };
        let mut out = [0u8; 32];
        let context = (&mut io as *mut Io).cast();
        for _ in 0..6 {
            assert_eq!(unsafe { read_io(context, out.as_mut_ptr(), 32) }, 1);
        }
        assert!(unsafe { read_io(context, out.as_mut_ptr(), 32) } < 0);
        assert_eq!((io.work, io.requests, calls), (17, 7, 7));
        // A latched validation fault admits no further callback or work charge.
        assert!(unsafe { read_io(context, out.as_mut_ptr(), 32) } < 0);
        assert_eq!((io.work, io.requests, calls), (17, 7, 7));
        assert_eq!(io.check().unwrap_err().status, INVALID);
    }
}

fn adts_fault(e: crate::adts::Error) -> Fault {
    Fault::new(
        match e.kind {
            crate::adts::Kind::Invalid => INVALID,
            crate::adts::Kind::Unsupported => UNSUPPORTED,
            crate::adts::Kind::Limit => LIMIT,
        },
        e.message,
    )
}

#[cfg(test)]
#[path = "../../../../dev/tests/decoder_native_late_20261025.rs"]
mod late_position_tests;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_mono_adts_generalization_20261102.rs"]
mod mono_adts_generalization;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_width_generalization_20261102.rs"]
mod width_generalization;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_constructor_profile_20261102.rs"]
mod constructor_profile_tests;

#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_aac_presentation_20261102.rs"]
mod aac_presentation_tests;

#[cfg(test)]
#[cfg(any())] // Unavailable historical support; not selected for S1a.
#[path = "../../../../dev/tests/r15-support/ffmpeg_opus_candidate_20261102.rs"]
mod opus_candidate_tests;

#[cfg(test)]
pub(super) fn d27_owner_sizes() -> (usize, usize, usize) {
    (
        std::mem::size_of::<Decoder>(),
        std::mem::size_of::<Io>(),
        std::mem::size_of::<crate::ogg::Ogg>(),
    )
}

#[cfg(test)]
#[cfg(any())] // Unavailable historical support; not selected for S1a.
#[path = "../../../../dev/tests/r15-support/ffmpeg_alac_tail_20261102.rs"]
mod alac_tail_tests;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_known_layouts_20261102.rs"]
mod known_layout_tests;

/// Same original source callback and view as later AVIO. Acquire only the
/// leading PCE syntax required to establish known positions before any codec
/// constructor; opaque AAC remainder is left to the original native packet.
fn acquire_adts_bootstrap(
    io: &mut Io,
    first: [u8; 7],
) -> Result<(
    [u8; crate::adts::MAX_BOOTSTRAP],
    usize,
    Option<crate::adts::Pce>,
)> {
    if io.canceled.load(Ordering::Acquire) {
        return Err(Fault::new(CANCELED, "Canceled"));
    }
    let header = crate::adts::header(first).map_err(adts_fault)?;
    io.view
        .physical_range(0, header.length())
        .map_err(crate::decode::envelope_fault)?;
    if header.needs_pce() && !crate::adts::pce_candidate_enabled() {
        return Err(Fault::new(
            UNSUPPORTED,
            "ADTS PCE original/native owner join pending",
        ));
    }
    let mut prefix = [0; crate::adts::MAX_BOOTSTRAP];
    prefix[..7].copy_from_slice(&first);
    let mut used = 0usize;
    if !header.needs_pce() {
        return Ok((prefix, 7, None));
    }
    loop {
        if io.canceled.load(Ordering::Acquire) {
            return Err(Fault::new(CANCELED, "Canceled"));
        }
        match crate::adts::pce_prefix(header, &prefix[7..7 + used]).map_err(adts_fault)? {
            crate::adts::PceRead::Complete(pce) => {
                if used != pce.encoded().len() {
                    return Err(Fault::new(INTERNAL, "PCE bootstrap committed extent"));
                }
                return Ok((prefix, 7 + used, Some(pce)));
            }
            crate::adts::PceRead::Need(needed) => {
                if needed <= used || needed > crate::adts::MAX_PCE_BYTES {
                    return Err(Fault::new(LIMIT, "PCE bootstrap work/extent"));
                }
                while used < needed {
                    if io.canceled.load(Ordering::Acquire) {
                        return Err(Fault::new(CANCELED, "Canceled"));
                    }
                    if io.requests >= 65536 {
                        return Err(Fault::new(LIMIT, "PCE bootstrap request bound"));
                    }
                    io.requests += 1;
                    let cap = (needed - used) as u32;
                    let at = io
                        .view
                        .physical_range((7 + used) as u64, cap as usize)
                        .map_err(crate::decode::envelope_fault)?;
                    let (mut actual, mut cause) = (0, 0);
                    let status = unsafe {
                        (io.source.read_at.unwrap())(
                            io.source.context,
                            at,
                            prefix.as_mut_ptr().add(7 + used),
                            cap,
                            &mut actual,
                            &mut cause,
                        )
                    };
                    if actual > cap
                        || (status == OK && actual == 0)
                        || (status != OK && actual != 0)
                    {
                        return Err(Fault::new(
                            INTERNAL,
                            "Invalid PCE bootstrap callback result",
                        ));
                    }
                    if status != OK {
                        return Err(Fault {
                            status: if status == CANCELED { CANCELED } else { IO },
                            cause,
                            native: 0,
                            message: "PCE bootstrap source read",
                        });
                    }
                    io.work = io
                        .work
                        .checked_add(u64::from(actual))
                        .ok_or_else(|| Fault::new(LIMIT, "PCE bootstrap byte overflow"))?;
                    if io.work > 256 * 1024 {
                        return Err(Fault::new(LIMIT, "PCE bootstrap byte work"));
                    }
                    used += actual as usize;
                    if io.canceled.load(Ordering::Acquire) {
                        return Err(Fault::new(CANCELED, "Canceled"));
                    }
                }
            }
        }
    }
}
#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_adts_profiles_20261102.rs"]
mod adts_profiles_tests;

#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_wavpack_float_window_20261102.rs"]
mod wavpack_float_window_tests;

#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_remaining_alac_aac_20261102.rs"]
mod remaining_alac_aac_tests;

#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_aac_reopen_budget_20261102.rs"]
mod reopen_budget_tests;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_mov_selected_20261103.rs"]
mod mov_selected_tests;

#[cfg(test)]
#[cfg(any())] // Historical Arc/Session observer; use S1a ownership controls.
#[path = "../../../../dev/tests/r15-support/ffmpeg_flac_rate_20261103.rs"]
mod flac_rate_tests;

// Sole format pointer; pinned Input::wrap would allocate an Rc<Destructor>.
struct NativeInput(crate::format_root::FormatRoot);
impl NativeInput {
    #[cfg(test)]
    fn as_ptr(&self) -> *const sys::AVFormatContext {
        self.0.as_ptr()
    }
    fn as_mut_ptr(&mut self) -> *mut sys::AVFormatContext {
        self.0.as_ptr()
    }
    fn read(&mut self, packet: &mut ffmpeg::Packet) -> std::result::Result<(), ffmpeg::Error> {
        use ffmpeg::codec::packet::Mut;
        let code = unsafe { sys::av_read_frame(self.0.as_ptr(), packet.as_mut_ptr()) };
        if code == 0 {
            Ok(())
        } else {
            Err(ffmpeg::Error::from(code))
        }
    }
}
pub(crate) fn io_layout() -> std::alloc::Layout {
    std::alloc::Layout::new::<Io>()
}
#[cfg(test)]
pub(crate) fn allocate_test_io(
    owner: crate::backing::Owner,
) -> Result<crate::backing::Backing<Io>> {
    crate::backing::Backing::new(
        Io {
            source: Source {
                size: size_of::<Source>() as u32,
                flags: 0,
                context: ptr::null_mut(),
                read_at: None,
                length: 0,
            },
            view: crate::source_envelope::SourceView::raw(0),
            position: 0,
            work: 0,
            requests: 0,
            ogg: None,
            adts: None,
            bootstrap: [0; crate::adts::MAX_BOOTSTRAP],
            bootstrap_len: 0,
            bootstrap_sent: 0,
            physical_eof: false,
            canceled: owner,
            error: None,
        },
        owner,
        crate::backing::Site::Io,
    )
}

#[cfg(test)]mod io_error_projection_tests{use super::*;include!("io_error_projection_tests.rs");}

impl Decoder {
 /// One exact anchor on the original completed AAC/qualified Opus decoder before PCM. Later
 /// user seeks obtain a fresh original source through the existing host owner.
 /// Unsupported/out-of-range requests are nonmutating; an entered failure is
 /// sticky in Slot and cannot publish the advanced native state.
 pub(super) fn reqopt_initial_seek(&mut self,target:u64)->Result<u32>{
  let other=matches!((self.info.container,self.info.codec),
      (MP4,CODEC_AAC_LC|CODEC_ALAC)|(ADTS,CODEC_AAC_LC)|(FLAC,CODEC_FLAC)|(WAVPACK,CODEC_WAVPACK));
  let opus=self.reqopt_opus_anchor_supported();
  if !other&&!opus{return Ok(UNSUPPORTED);}
  if self.position!=0||self.info.segment_revision!=1||self.ended{return Ok(UNSUPPORTED);}
  if self.info.flags&TOTAL_KNOWN!=0&&target>self.info.total_frames{return Ok(INVALID);}
  crate::source_publication::validate_decoder(self.io.canceled,self.io.source,self.kind,self)?;
  let revision=self.info.segment_revision.checked_add(1).ok_or(Fault::new(LIMIT,"Initial seek revision overflow"))?;
  let old_position=self.position;
  if let Err(error)=self.preroll(target){self.position=old_position;return Err(error);}
  if let Err(error)=crate::source_publication::validate_decoder(self.io.canceled,self.io.source,self.kind,self){self.position=old_position;return Err(error);}
  self.info.segment_revision=revision;Ok(OK)
 }
}

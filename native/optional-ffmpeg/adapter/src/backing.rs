//! GPL-3.0-only. Component requests only; native C allocation coverage is open.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::{
    alloc::{Layout, alloc, dealloc},
    ops::{Deref, DerefMut},
    ptr::NonNull,
    sync::{Mutex, atomic::AtomicBool},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
    pub reqopt:crate::reqopt_authority::Family,
    pub reqopt_native:crate::reqopt_native::Host,
    pub reqopt_payload:crate::reqopt_payload::Family,
    pub reqopt_open:crate::reqopt_open_native::Family,
    pub frames: crate::frame_root::FrameCounts,
    pub opus: crate::opus_state::OpusState,
    pub opus_control: crate::codec_root::CodecCounts,
    pub codec: crate::codec_root::CodecCounts,
    pub common: crate::common_root::Common,
    pub opus_pools: crate::opus_pool::Pools,
    pub frame_pool: crate::frame_pool::FramePool,
    pub packet:crate::packet_payload::Packets,
    pub assembly:crate::ogg_assembly::Assembly,
    pub ogg_controls:crate::ogg_controls::Controls,
    pub codec_extradata:crate::codec_extradata::Copies,
    pub packet_properties:crate::packet_properties::Arrays,
    pub packet_skip:crate::packet_skip::Payloads,
    pub frame_descriptor:crate::frame_descriptor::Payloads,
    pub frame_array:crate::frame_array::Arrays,
    pub frame_backing:crate::frame_backing::Backings,
    pub codec_private:crate::codec_private::Private,
    pub aac_elements:crate::aac_elements::Elements,
    pub alac_scratch:crate::alac_scratch::Scratch,
    pub flac_scratch:crate::flac_scratch::Scratch,
    pub wavpack_blocks:crate::wavpack_blocks::Blocks,
    pub wavpack_table:crate::wavpack_table::Table,
    pub wavpack_pcm:crate::wavpack_pcm::PcmPools,
    pub wavpack_controls:crate::wavpack_controls::Controls,
    pub mov_index:crate::mov_index::Indexes,
    pub demux_tables:crate::demux_tables::Tables,
    pub stream_objects:crate::stream_objects::Streams,
    pub mov_framepool:crate::mov_framepool::FramePools,
    pub mov_pcm:crate::mov_pcm::PcmPools,
    pub mov_controls:crate::mov_controls::Controls,
    pub flac_pcm:crate::flac_pcm::PcmPools,
    pub flac_controls:crate::flac_controls::Controls,
    pub flac_framepool:crate::flac_framepool::FramePools,
    pub wavpack_framepool:crate::wavpack_framepool::FramePools,
    pub wavpack_arrays:crate::wavpack_arrays::Arrays,
    pub ogg_structures:crate::ogg_structures::Structures,
    pub first_codec_retirement: Option<Fault>,
    pub format: crate::format_root::FormatCounts,
    pub format_packets: crate::format_packets::Family,
    pub format_default: crate::format_default::Family,
    pub format_url: crate::format_url::Family,
    pub format_private:crate::format_private::Private,
    pub mov_stream_private:crate::mov_stream_private::Private,
    pub buffers: crate::avio_buffers::Buffers,
    pub avio: crate::avio_root::AvioCounts,
    pub md5: crate::md5_root::Md5Counts,
    pub generation: u64,
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
    pub faulted: bool,
    io: usize,
    scratch: usize,
}
pub(crate) struct Ledger(pub(super) Mutex<Counts>, pub(crate) crate::aac_tx::Family,pub(crate) crate::reqopt_native::Storage);
impl Ledger {
    pub const fn new() -> Self {
        Self(Mutex::new(Counts {
            generation: 0,
            reqopt:crate::reqopt_authority::Family::ZERO,
            reqopt_native:crate::reqopt_native::Host::ZERO,
            reqopt_payload:crate::reqopt_payload::Family::ZERO,
            reqopt_open:crate::reqopt_open_native::Family::ZERO,
            frames: crate::frame_root::FrameCounts::ZERO,
            md5: crate::md5_root::Md5Counts::ZERO,
            avio: crate::avio_root::AvioCounts::ZERO,
            buffers: crate::avio_buffers::Buffers::ZERO,
            format: crate::format_root::FormatCounts::ZERO,
            format_packets: crate::format_packets::Family::ZERO,
            format_default: crate::format_default::Family::ZERO,
            format_url: crate::format_url::Family::ZERO,
            format_private:crate::format_private::Private::ZERO,
            mov_stream_private:crate::mov_stream_private::Private::ZERO,
            codec: crate::codec_root::CodecCounts::ZERO,
            common: crate::common_root::Common::ZERO,
            opus_pools: crate::opus_pool::Pools::ZERO,
            frame_pool: crate::frame_pool::FramePool::ZERO,
            packet:crate::packet_payload::Packets::ZERO,
            assembly:crate::ogg_assembly::Assembly::ZERO,
            ogg_controls:crate::ogg_controls::Controls::ZERO,
            codec_extradata:crate::codec_extradata::Copies::ZERO,
            packet_properties:crate::packet_properties::Arrays::ZERO,
            packet_skip:crate::packet_skip::Payloads::ZERO,
            frame_descriptor:crate::frame_descriptor::Payloads::ZERO,
            frame_array:crate::frame_array::Arrays::ZERO,
            frame_backing:crate::frame_backing::Backings::ZERO,
            codec_private:crate::codec_private::Private::ZERO,
            aac_elements:crate::aac_elements::Elements::ZERO,
            alac_scratch:crate::alac_scratch::Scratch::ZERO,
            flac_scratch:crate::flac_scratch::Scratch::ZERO,
            wavpack_blocks:crate::wavpack_blocks::Blocks::ZERO,
            wavpack_table:crate::wavpack_table::Table::ZERO,
            wavpack_pcm:crate::wavpack_pcm::PcmPools::ZERO,
            wavpack_controls:crate::wavpack_controls::Controls::ZERO,
            mov_index:crate::mov_index::Indexes::ZERO,
            demux_tables:crate::demux_tables::Tables::ZERO,
            stream_objects:crate::stream_objects::Streams::ZERO,
            mov_framepool:crate::mov_framepool::FramePools::ZERO,
            mov_pcm:crate::mov_pcm::PcmPools::ZERO,
            mov_controls:crate::mov_controls::Controls::ZERO,
            flac_pcm:crate::flac_pcm::PcmPools::ZERO,
            flac_controls:crate::flac_controls::Controls::ZERO,
            flac_framepool:crate::flac_framepool::FramePools::ZERO,
            wavpack_framepool:crate::wavpack_framepool::FramePools::ZERO,
            wavpack_arrays:crate::wavpack_arrays::Arrays::ZERO,
            ogg_structures:crate::ogg_structures::Structures::ZERO,
            first_codec_retirement: None,
            opus: crate::opus_state::OpusState::ZERO,
            opus_control: crate::codec_root::CodecCounts::ZERO,
            bytes: 0,
            count: 0,
            pending: 0,
            peak_bytes: 0,
            peak_count: 0,
            faulted: false,
            io: 0,
            scratch: 0,
        }),crate::aac_tx::Family::new(),crate::reqopt_native::Storage::new())
    }
    pub fn begin(&self, generation: u64) -> Result<(), Fault> {
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Backing ledger poisoned"))?;
        if !self.1.retired() || c.bytes != 0 || c.count != 0 || c.pending != 0 || !c.frames.retired() || !c.md5.retired() || !c.avio.retired() || !c.buffers.retired() || !c.format.retired() || !c.mov_stream_private.retired() || !c.format_private.retired() || !c.format_url.retired() || !c.format_default.retired() || !c.format_packets.retired() || !c.codec.retired() || !c.opus.retired() || !c.opus_control.retired() || !c.common.retired() || !c.opus_pools.retired() || !c.frame_pool.retired() || !c.packet.retired() || !c.assembly.retired() || !c.ogg_controls.retired() || !c.codec_extradata.retired() || !c.packet_properties.retired() || !c.packet_skip.retired() || !c.frame_descriptor.retired() || !c.frame_array.retired() || !c.frame_backing.retired() || !c.codec_private.retired() || !c.aac_elements.retired()||!c.alac_scratch.retired()||!c.flac_scratch.retired()||!c.wavpack_blocks.retired()||!c.wavpack_table.retired()||!c.wavpack_pcm.retired()||!c.wavpack_controls.retired()||!c.wavpack_framepool.retired()||!c.wavpack_arrays.retired()||!c.flac_framepool.retired()||!c.flac_pcm.retired()||!c.mov_framepool.retired()||!c.stream_objects.retired()||!c.mov_index.retired()||!c.demux_tables.retired()||!c.mov_pcm.retired()||!c.mov_controls.retired()||!c.flac_controls.retired() || !c.ogg_structures.retired() || c.faulted {
            return Err(Fault::new(POISONED, "Backing not retired"));
        }
        if !c.reqopt_open.retired(){return Err(Fault::new(POISONED,"Original native open frame not retired"));}
        if !c.reqopt_payload.retired(){return Err(Fault::new(POISONED,"Original owned payload not retired"));}
        if !c.reqopt_native.retired(){return Err(Fault::new(POISONED,"Original native source not retired"));}
        let reqopt=c.reqopt.reused()?;
        unsafe{self.2.reset();}
        // Complete fixed grant: two actual Io layouts plus one 32768-byte scratch.
        // No payload allocation or source callback occurs here.
        component_grant().ok_or_else(|| Fault::new(LIMIT, "Backing layout overflow"))?;
        *c = Counts {
            generation,reqopt,
            ..Counts::default()
        };
        Ok(())
    }
    // Lazy source header work must have returned its original typed scratch
    // credit before facts can be cached or published. Inspect under the lock;
    // never copy the containing native ledger onto this call's stack.
    pub(crate) fn preflight_retired(&self,generation:u64)->Result<(),Fault>{
        let c=self.0.lock().map_err(|_|Fault::new(POISONED,"Preflight ledger poisoned"))?;
        if c.generation!=generation||c.faulted||c.bytes!=0||c.count!=0||c.pending!=0||c.io!=0||c.scratch!=0{
            return Err(Fault::new(POISONED,"Preflight scratch retirement incomplete"));
        }Ok(())
    }
    #[cfg(feature="backend-verification")]
    pub(crate) fn preflight_view(&self)->[usize;6]{let c=self.0.lock().unwrap_or_else(|e|e.into_inner());[c.bytes,c.count,c.pending,c.io,c.scratch,usize::from(c.faulted)]}
    pub fn counts(&self) -> Counts {
        match self.0.lock() {
            Ok(c) => *c,
            Err(c) => {
                let mut v = *c.into_inner();
                v.faulted = true;
                v
            }
        }
    }
    fn reserve(&self, generation: u64, site: Site, layout: Layout) -> Result<(), Fault> {
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Backing ledger poisoned"))?;
        let expected = match site {
            Site::Io => crate::decode::io_layout(),
            Site::Scratch => Layout::new::<[u8; 32768]>(),
        };
        let limit = match site {
            Site::Io => 2,
            Site::Scratch => 1,
        };
        let used = match site {
            Site::Io => c.io,
            Site::Scratch => c.scratch,
        };
        let bytes = c
            .bytes
            .checked_add(layout.size())
            .ok_or_else(|| Fault::new(LIMIT, "Backing layout overflow"))?;
        if c.generation != generation
            || c.faulted
            || layout != expected
            || used >= limit
            || bytes
                > component_grant().ok_or_else(|| Fault::new(LIMIT, "Backing layout overflow"))?
        {
            return Err(Fault::new(LIMIT, "Typed component backing grant"));
        }
        c.bytes = bytes;
        c.count += 1;
        c.pending += 1;
        match site {
            Site::Io => c.io += 1,
            Site::Scratch => c.scratch += 1,
        }
        c.peak_bytes = c.peak_bytes.max(bytes);
        c.peak_count = c.peak_count.max(c.count);
        Ok(())
    }
    fn allocated(&self) {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.pending -= 1;
    }
    fn credit(&self, generation: u64, site: Site, layout: Layout, pending: bool) {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation != generation
            || c.bytes < layout.size()
            || c.count == 0
            || (pending && c.pending == 0)
        {
            c.faulted = true;
            return;
        }
        let used = match site {
            Site::Io => &mut c.io,
            Site::Scratch => &mut c.scratch,
        };
        if *used == 0 {
            c.faulted = true;
            return;
        }
        *used -= 1;
        c.bytes -= layout.size();
        c.count -= 1;
        if pending {
            c.pending -= 1;
        }
    }
}
pub(crate) fn component_grant() -> Option<usize> {
    crate::decode::io_layout()
        .size()
        .checked_mul(2)?
        .checked_add(32768)
}
#[derive(Clone, Copy)]
pub(crate) enum Site {
    Io,
    Scratch,
}
#[derive(Clone, Copy)]
pub(crate) struct Owner {
    pub cancel: &'static AtomicBool,
    pub ledger: &'static Ledger,
    pub generation: u64,
}
impl Deref for Owner {
    type Target = AtomicBool;
    fn deref(&self) -> &AtomicBool {
        self.cancel
    }
}
impl Owner {
    #[cfg(test)]
    pub fn testing(cancel: std::sync::Arc<AtomicBool>) -> Self {
        let cancel = Box::leak(Box::new(cancel));
        let ledger = Box::leak(Box::new(Ledger::new()));
        ledger.begin(1).unwrap();
        Self {
            cancel: &**cancel,
            ledger,
            generation: 1,
        }
    }
    #[cfg(test)]
    pub fn fresh_test() -> Self {
        Self::testing(std::sync::Arc::new(AtomicBool::new(false)))
    }
}
// Permit metadata is inline, disjoint from the original allocation's Layout.
pub(crate) struct Backing<T> {
    pointer: NonNull<T>,
    owner: Owner,
    site: Site,
}
unsafe impl<T: Send> Send for Backing<T> {}
impl<T> Backing<T> {
    pub fn new(value: T, owner: Owner, site: Site) -> Result<Self, Fault> {
        let layout = Layout::new::<T>();
        owner.ledger.reserve(owner.generation, site, layout)?;
        #[cfg(test)]
        let refuse = FAIL_ALLOC.with(|v| v.replace(false))
            || FAIL_SITE.with(|v| {
                let expected = match site {
                    Site::Io => 1,
                    Site::Scratch => 2,
                };
                if v.get() == expected {
                    v.set(0);
                    FAILED_COUNTS.with(|r| *r.borrow_mut() = Some(owner.ledger.counts()));
                    true
                } else {
                    false
                }
            });
        #[cfg(not(test))]
        let refuse = false;
        let pointer = if refuse {
            std::ptr::null_mut()
        } else {
            #[cfg(feature="backend-verification")]
            let _scope=crate::resource_geometry::allocation_controls::enter(owner.generation,site,layout);
            unsafe { crate::native_heap::allocate(match site{Site::Io=>crate::native_heap::IO,Site::Scratch=>crate::native_heap::SCRATCH},owner.generation,layout) }.cast::<T>()
        };
        let Some(pointer) = NonNull::new(pointer) else {
            owner.ledger.credit(owner.generation, site, layout, true);
            return Err(Fault::new(LIMIT, "Typed component allocation"));
        };
        unsafe {
            pointer.as_ptr().write(value);
        }
        owner.ledger.allocated();
        Ok(Self {
            pointer,
            owner,
            site,
        })
    }
}
impl<T> Deref for Backing<T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { self.pointer.as_ref() }
    }
}
impl<T> DerefMut for Backing<T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { self.pointer.as_mut() }
    }
}
impl<T> Drop for Backing<T> {
    fn drop(&mut self) {
        // If destruction unwinds, this permit stays charged and prevents reuse.
        unsafe {
            std::ptr::drop_in_place(self.pointer.as_ptr());
            #[cfg(feature = "backend-verification")]
            if !crate::s1a_verification::before_dealloc(self.owner.generation, self.site) {
                return;
            }
            if !crate::native_heap::deallocate(match self.site{Site::Io=>crate::native_heap::IO,Site::Scratch=>crate::native_heap::SCRATCH},self.owner.generation,self.pointer.as_ptr().cast(),Layout::new::<T>()){return;}
        }
        #[cfg(feature = "backend-verification")]
        if crate::s1a_verification::after_dealloc(self.owner.generation, self.site) {
            return;
        }
        #[cfg(feature="backend-verification")]
        if crate::resource_geometry::allocation_controls::scratch_credit_fault(self.owner.generation,self.site){return;}
        #[cfg(test)]
        AFTER_DEALLOC.with(|hook| {
            if let Some(h) = hook.borrow_mut().take() {
                h(self.owner.ledger.counts());
            }
        });
        self.owner
            .ledger
            .credit(self.owner.generation, self.site, Layout::new::<T>(), false);
    }
}
#[cfg(test)]
std::thread_local! {
    pub static FAIL_SITE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub static FAILED_COUNTS: std::cell::RefCell<Option<Counts>> = const { std::cell::RefCell::new(None) };
    pub static FAIL_ALLOC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub static AFTER_DEALLOC: std::cell::RefCell<Option<Box<dyn FnOnce(Counts)>>> = const { std::cell::RefCell::new(None) };
}

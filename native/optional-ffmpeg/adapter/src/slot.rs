//! GPL-3.0-only. Persistent ABI2 component slot, adapted from reviewed S0.
use crate::{
    State,
    backing::{Ledger, Owner},
    decode::Fault,
};
use kouphonic_ffmpeg_abi::*;
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::MaybeUninit,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
    },
};
const CLOSED: u64 = 1 << 63;
const WORK: u64 = 1 << 62;
const COUNT: u64 = WORK - 1;
const EMPTY: u32 = 0;
const INITIALIZING: u32 = 1;
const LIVE: u32 = 2;
const CLOSING: u32 = 3;
const CLOSED_OK: u32 = 4;
const PINNED: u32 = 5;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn AcquireSRWLockExclusive(lock: *mut usize);
    fn ReleaseSRWLockExclusive(lock: *mut usize);
    fn WaitOnAddress(
        address: *const c_void,
        compare: *const c_void,
        size: usize,
        timeout: u32,
    ) -> i32;
    fn WakeByAddressAll(address: *const c_void);
}
struct Lifecycle(UnsafeCell<usize>);
unsafe impl Sync for Lifecycle {}
impl Lifecycle {
    const fn new() -> Self {
        Self(UnsafeCell::new(0))
    }
    fn lock(&self) -> Guard<'_> {
        unsafe {
            AcquireSRWLockExclusive(self.0.get());
        }
        Guard(self)
    }
}
struct Guard<'a>(&'a Lifecycle);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        unsafe {
            ReleaseSRWLockExclusive(self.0.0.get());
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Snapshot {
    pub fault: Option<Fault>,
    pub integrity: u32,
    pub cleanup: Option<Fault>,
}
impl Snapshot {
    const fn empty() -> Self {
        Self {
            fault: None,
            cleanup: None,
            integrity: INTEGRITY_NOT_APPLICABLE,
        }
    }
}
pub(crate) struct Slot {
    lifecycle: Lifecycle,
    generation: AtomicU64,
    gate: AtomicU64,
    mode: AtomicU32,
    cancel: AtomicBool,
    work_faulted: AtomicBool,
    open_thread: AtomicU32,
    ledger: Ledger,
    payload: UnsafeCell<MaybeUninit<State>>,
    // Every snapshot access is protected. No racing non-atomic seqlock reads.
    snapshot: Mutex<Snapshot>,
}
unsafe impl Sync for Slot {}
impl Slot {
    pub const fn new() -> Self {
        Self {
            lifecycle: Lifecycle::new(),
            generation: AtomicU64::new(0),
            gate: AtomicU64::new(CLOSED),
            mode: AtomicU32::new(EMPTY),
            cancel: AtomicBool::new(false),
            work_faulted: AtomicBool::new(false),
            open_thread: AtomicU32::new(0),
            ledger: Ledger::new(),
            payload: UnsafeCell::new(MaybeUninit::uninit()),
            snapshot: Mutex::new(Snapshot::empty()),
        }
    }
    pub(crate) fn resource_geometry(&self,id:u64,source:Source)->Result<NativeResourceGeometryV1,u32>{
        let _work=self.work(id)?;
        // WORK excludes mutation/close. No callbacks, payload work, accounting
        // debit or sticky failure is performed by this read-only projection.
        let state=unsafe{(*self.payload.get()).assume_init_ref()};
        let c=self.ledger.0.lock().map_err(|_|POISONED)?;let f=&c.reqopt;
        let same=source.size==std::mem::size_of::<Source>()as u32&&source.flags==state.source.flags&&source.context==state.source.context&&source.length==state.source.length&&matches!((source.read_at,state.source.read_at),(Some(a),Some(b))if std::ptr::fn_addr_eq(a,b));
        if !same||state.error.is_some()||state.decoder.is_none()||c.generation!=id||f.key.generation!=id||f.key.ledger!=&self.ledger as *const Ledger as usize||f.key.context!=source.context as usize||f.key.read_at!=source.read_at.map_or(0,|p|p as usize)||f.key.length!=source.length||f.key.flags!=source.flags||f.key.kind!=state.kind||f.thread!=crate::reqopt_authority::current_thread()||f.rust_thread!=Some(std::thread::current().id())||f.work!=crate::reqopt_authority::COMPLETE||f.rc_mask!=63||f.adapter_closed!=0||f.borrow_live!=0||f.primary.or(f.accounting).or(f.retirement).is_some(){return Err(POISONED);}
        Ok(NativeResourceGeometryV1{size:std::mem::size_of::<NativeResourceGeometryV1>()as u32,version:RESOURCE_GEOMETRY_VERSION,source_id:id,
            adapter_static_bytes:std::mem::size_of::<Self>()as u64,typed_grant_bytes:crate::backing::component_grant().ok_or(LIMIT)?as u64,
            io_request_bytes:crate::decode::io_layout().size()as u64,scratch_request_bytes:32768,typed_live_bytes:c.bytes as u64,typed_peak_bytes:c.peak_bytes as u64,
            io_limit:2,scratch_limit:1,flags:0,reserved:0,ledger_inline_bytes:std::mem::size_of::<Ledger>()as u64,source_family_inline_bytes:std::mem::size_of::<crate::reqopt_authority::Family>()as u64,state_inline_bytes:std::mem::size_of::<State>()as u64})
    }
    pub(crate) fn publication_ledger(&self)->usize{&self.ledger as *const Ledger as usize}
    pub fn begin_with_payload(&'static self, source: Source, kind: u32) -> Result<u64, u32> {
        #[cfg(any(feature="backend-verification",feature="source-lifecycle"))]if crate::external_lifecycle::blocks_reuse(){return Err(BUSY);}
        let _lock = self.lifecycle.lock();
        if !matches!(self.mode.load(Acquire), EMPTY | CLOSED_OK)
            || self.gate.load(Acquire) != CLOSED
        {
            return Err(BUSY);
        }
        if !self.ledger.counts().reqopt.retired(){return Err(BUSY);}
        let next = self.generation.load(Acquire).checked_add(1).ok_or(LIMIT)?;
        self.mode.store(INITIALIZING, Release);
        if let Err(e) = self.ledger.begin(next) {
            self.mode.store(PINNED, Release);
            return Err(e.status);
        }
        // Scalar/fixed initialization only while CLOSED and lifecycle locked.
        unsafe {
            (*self.payload.get()).write(State {
                source,
                kind,
                decoder: None,
                error: None,
                preflight: None,
            });
        }
        self.cancel.store(false, Relaxed);
        self.work_faulted.store(false, Relaxed);
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Snapshot::empty();
        self.generation.store(next, Release);
        self.open_thread.store(crate::reqopt_authority::current_thread(),Release);
        self.mode.store(LIVE, Release);
        self.gate.store(0, Release);
        Ok(next)
    }
    fn view(&self, id: u64) -> Result<View<'_>, u32> {
        if id == 0 || self.generation.load(Acquire) != id {
            return Err(INVALID);
        }
        let mut gate = self.gate.load(Acquire);
        loop {
            if gate & CLOSED != 0 {
                return Err(INVALID);
            }
            if gate & COUNT == COUNT {
                return Err(LIMIT);
            }
            match self
                .gate
                .compare_exchange_weak(gate, gate + 1, AcqRel, Acquire)
            {
                Ok(_) => break,
                Err(g) => gate = g,
            }
        }
        let view = View(self);
        if self.generation.load(Acquire) != id {
            return Err(INVALID);
        }
        Ok(view)
    }
    fn work(&self, id: u64) -> Result<Work<'_>, u32> {
        let view = self.view(id)?;
        if self.work_faulted.load(Acquire) {
            return Err(POISONED);
        }
        let mut gate = self.gate.load(Acquire);
        loop {
            if gate & (CLOSED | WORK) != 0 {
                return Err(BUSY);
            }
            match self
                .gate
                .compare_exchange_weak(gate, gate | WORK, AcqRel, Acquire)
            {
                Ok(_) => {
                    let work = Work(view);
                    if self.work_faulted.load(Acquire) {
                        return Err(POISONED);
                    }
                    return Ok(work);
                }
                Err(g) => gate = g,
            }
        }
    }
    pub fn serial(
        &'static self,
        id: u64,
        f: impl FnOnce(Owner, &mut State) -> Result<u32, Fault>,
    ) -> u32 {
        self.serial_checked(id,None,f)
    }
    fn serial_checked(&'static self,id:u64,expected:Option<Source>,f:impl FnOnce(Owner,&mut State)->Result<u32,Fault>)->u32{
        let work = match self.work(id) {
            Ok(w) => w,
            Err(e) => return e,
        };
        if let Some(source)=expected{
            let state=unsafe{(*self.payload.get()).assume_init_ref()};
            if self.open_thread.load(Acquire)!=crate::reqopt_authority::current_thread()||state.decoder.is_some()||source.size!=std::mem::size_of::<Source>()as u32||source.flags!=state.source.flags||source.context!=state.source.context||source.length!=state.source.length||!matches!((source.read_at,state.source.read_at),(Some(a),Some(b))if std::ptr::fn_addr_eq(a,b)){return POISONED;}
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Only WORK accesses the mutable payload; close excludes and drains it.
            let state = unsafe { (*self.payload.get()).assume_init_mut() };
            if let Some(e) = state.error {
                return e.status;
            }
            if let Some(e)=crate::reqopt_authority::publication_fault(&self.ledger){state.error=Some(e);return e.status;}
            match f(
                Owner {
                    cancel: &self.cancel,
                    ledger: &self.ledger,
                    generation: id,
                },
                state,
            ) {
                Ok(status) => status,
                Err(e) => {
                    state.error = Some(e);
                    e.status
                }
            }
        }));
        let status = match result {
            Ok(s) => s,
            Err(_) => {
                self.work_faulted.store(true, Release);
                INTERNAL
            }
        };
        let state = unsafe { (*self.payload.get()).assume_init_ref() };
        let fault = if self.work_faulted.load(Acquire) {
            Some(Fault::new(
                POISONED,
                "Adapter session panic; close and retire this owner",
            ))
        } else {
            state.error
        };
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Snapshot {
            fault,
            cleanup: None,
            integrity: state
                .decoder
                .as_ref()
                .map_or(INTEGRITY_NOT_APPLICABLE, |d| d.integrity_status()),
        };
        // All temporary/destructor work and snapshot publication precede release.
        drop(work);
        status
    }
    #[cfg(feature="backend-verification")]
    pub(crate) fn preflight_backing_view(&self)->[usize;6]{self.ledger.preflight_view()}
    pub(crate) fn preflight(&'static self,id:u64,source:Source,out:*mut SourcePreflightV1)->u32{
        self.serial_checked(id,Some(source),|owner,state|{
            if owner.cancel.load(Acquire){return Err(Fault::new(CANCELED,"Preflight canceled"));}
            let value=if let Some(value)=state.preflight{value}else{
                if state.kind!=AUTO&&state.kind!=OGG{return Err(Fault::new(UNSUPPORTED,"Preflight kind differs"));}
                let (container,_,_)=crate::admission::inspect(source,&owner.cancel)?;
                if container!=OGG{return Err(Fault::new(UNSUPPORTED,"Preflight requires Ogg Opus identification"));}
                let (header,bytes,requests,page)=crate::admission::opus_header_with_extent(source,owner)?;
                let value=SourcePreflightV1{size:std::mem::size_of::<SourcePreflightV1>()as u32,version:SOURCE_PREFLIGHT_VERSION,source_id:id,container:OGG,flags:PREFLIGHT_HEADER_ONLY,channels:header.channels as u32,mapping_family:header.family as u32,header_gain_q8:header.gain as i32,pre_skip:header.pre_skip as u32,header_read_bytes:bytes,id_page_bytes:page,header_requests:requests,reserved:0,scratch_request_bytes:32768};
                owner.ledger.preflight_retired(id)?;
                state.preflight=Some(value);value
            };
            owner.ledger.preflight_retired(id)?;
            if owner.cancel.load(Acquire){return Err(Fault::new(CANCELED,"Preflight canceled at publication"));}
            // Caller storage is checked by the C entry; publication occurs
            // under original WORK, after original reads and the final check.
            unsafe{out.write(value)};Ok(OK)
        })
    }
    // Explicit real lazy-Open preparation; no ordinary ABI entry selects it.
    pub(crate) fn reqopt_prepare_open(&'static self,id:u64)->u32{self.serial(id,|o,state|{
        if state.decoder.is_some(){return Err(Fault::new(POISONED,"Source decoder already published"));}
        let cap=crate::reqopt_authority::attach(o.ledger,o.generation,state.source,state.kind)?;
        Err(crate::reqopt_lazy::prepare(o,state.source,state.kind,cap))
    })}
    // Separate closed payload preparation; ordinary dispatch has no caller.
    pub(crate) fn reqopt_prepare_payload(&'static self,id:u64)->u32{self.serial(id,|o,state|{
        if state.decoder.is_some(){return Err(Fault::new(POISONED,"Source decoder already published"));}
        let cap=crate::reqopt_authority::attach(o.ledger,o.generation,state.source,state.kind)?;
        Err(crate::reqopt_lazy::prepare_owned(o,state.source,state.kind,cap))
    })}
    pub(crate) fn reqopt_prepare_native_open(&'static self,id:u64)->u32{self.serial(id,|o,state|{
        if state.decoder.is_some(){return Err(Fault::new(POISONED,"Source decoder already published"));}
        let cap=crate::reqopt_authority::attach(o.ledger,o.generation,state.source,state.kind)?;
        Err(crate::reqopt_lazy::prepare_native(o,state.source,state.kind,cap))
    })}
    // Explicit C6 candidate only. No ordinary ABI dispatch calls this entry.
    // State.decoder is assigned only after the original outer guard completes.
    pub(crate) fn reqopt_prepare_c6(&'static self,id:u64)->u32{self.serial(id,|o,state|{
        if state.decoder.is_some(){return Err(Fault::new(POISONED,"Source decoder already published"));}
        let cap=crate::reqopt_authority::attach(o.ledger,o.generation,state.source,state.kind)?;
        let decoder=crate::reqopt_c6::prepare(o,state.source,state.kind,cap)?;
        state.decoder=Some(decoder);
        Ok(OK)
    })}
    // Preparatory internal source attachment; no ordinary API calls this.
    pub(crate) fn reqopt_attach(&'static self,id:u64)->Result<crate::reqopt_authority::Cap,u32>{
        let _work=self.work(id)?;let state=unsafe{(*self.payload.get()).assume_init_ref()};
        if let Some(e)=state.error{return Err(e.status);}
        crate::reqopt_authority::attach(&self.ledger,id,state.source,state.kind).map_err(|e|e.status)
    }
    #[cfg(test)]pub fn reqopt_test_view(&'static self,id:u64)->Result<impl Drop,u32>{self.view(id)}
    pub fn cancel(&self, id: u64) -> u32 {
        match self.view(id) {
            Ok(_view) => {
                self.cancel.store(true, Release);
                OK
            }
            Err(e) => e,
        }
    }
    pub fn diagnostic(&self, id: u64) -> Result<Snapshot, u32> {
        // The terminal copy shares reuse's lock. Live snapshots use their own
        // protected immutable copy and never access State/Decoder.
        let _lock = self.lifecycle.lock();
        if id == 0 || self.generation.load(Acquire) != id {
            return Err(INVALID);
        }
        if self.mode.load(Acquire) == CLOSING || self.gate.load(Acquire) & WORK != 0 {
            return Err(BUSY);
        }
        let snapshot = self.snapshot.try_lock().map_err(|_| BUSY)?;
        if self.gate.load(Acquire) & WORK != 0 {
            return Err(BUSY);
        }
        Ok(*snapshot)
    }
    pub fn close(&self, id: u64) -> u32 {
        {
            let _lock = self.lifecycle.lock();
            if id == 0 || self.generation.load(Acquire) != id {
                return INVALID;
            }
            match self.mode.load(Acquire) {
                CLOSED_OK => return OK,
                PINNED => {
                    return self
                        .snapshot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .cleanup
                        .map_or(POISONED, |e| e.status);
                }
                LIVE => {}
                _ => return BUSY,
            }
            if !crate::reqopt_authority::can_retire(&self.ledger){return BUSY;}
            let mut gate = self.gate.load(Acquire);
            loop {
                if gate & (CLOSED | WORK) != 0 {
                    return BUSY;
                }
                match self
                    .gate
                    .compare_exchange_weak(gate, gate | CLOSED, AcqRel, Acquire)
                {
                    Ok(_) => break,
                    Err(g) => gate = g,
                }
            }
            self.mode.store(CLOSING, Release);
        }
        loop {
            let observed = self.gate.load(Acquire);
            if observed & COUNT == 0 {
                break;
            }
            #[cfg(test)]
            let refuse_wait = FAIL_WAIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse_wait = false;
            let ok = if refuse_wait {
                0
            } else {
                unsafe {
                    WaitOnAddress(
                        (&self.gate as *const AtomicU64).cast(),
                        (&observed as *const u64).cast(),
                        8,
                        u32::MAX,
                    )
                }
            };
            if ok == 0 {
                return self.pin(Fault::new(
                    POISONED,
                    "View drain wait failed; owner retained",
                ));
            }
        }
        let destroyed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let state = unsafe { (*self.payload.get()).assume_init_mut() };
            drop(state.decoder.take());
        }))
        .is_ok();
        let c = self.ledger.counts();
        if !self.ledger.1.retired() || !destroyed || c.faulted || c.bytes != 0 || c.count != 0 || c.pending != 0 || !c.frames.retired() || !c.md5.retired() || !c.avio.retired() || !c.buffers.retired() || !c.format.retired() || !c.mov_stream_private.retired() || !c.format_private.retired() || !c.format_url.retired() || !c.format_default.retired() || !c.format_packets.retired() || !c.codec.retired() || !c.opus.retired() || !c.opus_control.retired() || !c.common.retired() || !c.opus_pools.retired() || !c.frame_pool.retired() || !c.packet.retired() || !c.assembly.retired() || !c.ogg_controls.retired() || !c.codec_extradata.retired() || !c.packet_properties.retired() || !c.packet_skip.retired() || !c.frame_descriptor.retired() || !c.frame_array.retired() || !c.frame_backing.retired() || !c.codec_private.retired() || !c.aac_elements.retired()||!c.alac_scratch.retired()||!c.flac_scratch.retired()||!c.wavpack_blocks.retired()||!c.wavpack_table.retired()||!c.wavpack_pcm.retired()||!c.wavpack_controls.retired()||!c.wavpack_framepool.retired()||!c.wavpack_arrays.retired()||!c.flac_framepool.retired()||!c.flac_pcm.retired()||!c.mov_framepool.retired()||!c.stream_objects.retired()||!c.mov_index.retired()||!c.demux_tables.retired()||!c.mov_pcm.retired()||!c.mov_controls.retired()||!c.flac_controls.retired() || !c.ogg_structures.retired() {
            return self.pin(c.first_codec_retirement.or(c.format_url.retirement).or(c.format_url.primary).or(c.format_default.retirement).or(c.format_default.primary).or(c.packet.retirement).or(c.format_packets.retirement).or(c.format_packets.primary).or(c.mov_stream_private.retirement).or(c.mov_stream_private.primary).or(c.format_private.retirement).or(c.format_private.primary).or(c.stream_objects.retirement).or(c.stream_objects.primary).or(c.demux_tables.retirement).or(c.demux_tables.primary).or(c.mov_index.retirement).or(c.mov_index.primary).unwrap_or(Fault::new(
                POISONED,
                "Component cleanup incomplete; owner retained",
            )));
        }
        if let Err(e)=crate::reqopt_authority::adapter_retired(&self.ledger){return self.pin(e);}
        let _lock = self.lifecycle.lock();
        if let Some(e)=crate::reqopt_authority::primary(&self.ledger){let mut snapshot=self.snapshot.lock().unwrap_or_else(|v|v.into_inner());if snapshot.fault.is_none(){snapshot.fault=Some(e);}}
        self.mode.store(CLOSED_OK, Release);
        OK
    }
    pub(crate) fn closed_source_receipt(&'static self,id:u64,source:Source)->Result<crate::source_final::ClosedSource,u32>{
        let _life=self.lifecycle.lock();
        if self.generation.load(Acquire)!=id||self.mode.load(Acquire)!=CLOSED_OK||self.gate.load(Acquire)!=CLOSED{
            return Err(POISONED);}
        let mut c=self.ledger.0.lock().map_err(|_|POISONED)?;let f=c.reqopt;
        if !crate::reqopt_authority::final_components(&self.ledger,&c)||f.adapter_closed!=1||f.reserved!=0||
            f.worker_bound!=0||f.thread!=crate::reqopt_authority::current_thread()||f.rust_thread!=Some(std::thread::current().id())||f.rc_mask!=63||
            !(f.work==crate::reqopt_authority::COMPLETE&&f.primary.is_none()||f.work==crate::reqopt_authority::FAILED&&f.primary.is_some())||
            f.accounting.or(f.retirement).is_some()||source.size!=size_of::<Source>()as u32||
            (source.context as usize,source.length,source.flags,source.read_at.map(|p|p as usize).unwrap_or(0))!=
            (f.key.context,f.key.length,f.key.flags,f.key.read_at){return Err(POISONED);}
        c.reqopt.reserved=1;c.reqopt.worker_bound=1;
        Ok(crate::source_final::ClosedSource{slot:self,id,key:f.key,source,thread:f.rust_thread.unwrap()})
    }
    pub(crate) fn release_original_source(&self,id:u64,key:crate::reqopt_authority::Key,thread:std::thread::ThreadId)->u32{
        let _life=self.lifecycle.lock();
        if self.generation.load(Acquire)!=id||self.mode.load(Acquire)!=CLOSED_OK||self.gate.load(Acquire)!=CLOSED{return POISONED;}
        let Ok(snapshot)=self.snapshot.lock()else{return POISONED};if snapshot.cleanup.is_some(){return POISONED;}
        let Ok(mut c)=self.ledger.0.lock()else{return POISONED};let f=c.reqopt;
        if f.key!=key||f.rust_thread!=Some(thread)||f.key.generation!=id||f.adapter_closed!=1||f.reserved!=1||f.worker_bound!=1||f.worker_joined!=0||
            f.rc_mask!=63||f.borrow_live!=0||!(f.work==crate::reqopt_authority::COMPLETE&&f.primary.is_none()||f.work==crate::reqopt_authority::FAILED&&f.primary.is_some())||
            f.accounting.or(f.retirement).is_some()||!crate::reqopt_authority::final_components(&self.ledger,&c){return POISONED;}
        c.reqopt.worker_joined=1;c.reqopt.reserved=2;c.reqopt.rc_mask=0;c.reqopt.state=crate::reqopt_authority::RELEASED;OK
    }
    #[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
    pub(crate) fn external_closed_identity(&self,id:u64,source:Source)->bool{
        let _life=self.lifecycle.lock();if self.generation.load(Acquire)!=id||self.mode.load(Acquire)!=CLOSED_OK||self.gate.load(Acquire)!=CLOSED{return false;}
        let Ok(snapshot)=self.snapshot.lock()else{return false};if snapshot.cleanup.is_some(){return false;}
        let state=unsafe{(*self.payload.get()).assume_init_ref()};state.source.size==source.size&&state.source.flags==source.flags&&state.source.context==source.context&&state.source.length==source.length&&matches!((state.source.read_at,source.read_at),(Some(a),Some(b))if std::ptr::fn_addr_eq(a,b))
    }
    #[cfg(any(feature="backend-verification",feature="source-lifecycle"))]
    pub(crate) fn external_view(&self)->(u32,u32,u64){let c=self.ledger.0.lock().unwrap_or_else(|e|e.into_inner());(c.reqopt.Rc(),c.reqopt.work,c.generation)}
    #[cfg(feature="backend-verification")]
    pub(crate) fn test_final_open_debt(&self){self.ledger.0.lock().unwrap().reqopt_open.running=1;}
    #[cfg(feature="backend-verification")]
    pub(crate) fn completed_final_facts(&'static self,id:u64)->Result<(kouphonic_ffmpeg_abi::StreamInfo,kouphonic_ffmpeg_abi::Spec),u32>{
        let _work=self.work(id)?;
        {let c=self.ledger.0.lock().map_err(|_|POISONED)?;let f=c.reqopt;
            if c.generation!=id||f.work!=crate::reqopt_authority::COMPLETE||f.rc_mask!=63||f.adapter_closed!=0||
                f.thread!=crate::reqopt_authority::current_thread()||f.rust_thread!=Some(std::thread::current().id())||
                f.primary.or(f.accounting).or(f.retirement).is_some(){return Err(POISONED);}}
        let state=unsafe{(*self.payload.get()).assume_init_ref()};
        let decoder=state.decoder.as_ref().ok_or(POISONED)?;Ok((decoder.info,decoder.spec))
    }
    #[cfg(feature="backend-verification")]
    pub(crate) fn test_final_thread_debt(&self){
        let other=std::thread::spawn(||std::thread::current().id()).join().unwrap();
        self.ledger.0.lock().unwrap().reqopt.rust_thread=Some(other);
    }

    fn pin(&self, fault: Fault) -> u32 {
        let _lock = self.lifecycle.lock();
        self.mode.store(PINNED, Release);
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cleanup = Some(fault);
        fault.status
    }
    #[cfg(feature = "backend-verification")]
    pub fn verification_tx_count(&self,kind:u32)->usize{crate::aac_tx::count(&self.ledger,kind)}
    #[cfg(feature="backend-verification")]
    pub fn verification_counts(&self) -> crate::backing::Counts {
        self.ledger.counts()
    }
    #[cfg(test)]
    pub fn test_publication(&self, id: u64) -> Result<Option<(u64, u64)>, u32> {
        let _work = self.work(id)?;
        Ok(unsafe { (*self.payload.get()).assume_init_ref() }
            .decoder
            .as_ref()
            .map(|d| d.test_publication()))
    }
    #[cfg(test)]
    pub fn test_counts<T>(&self,f:impl FnOnce(&crate::backing::Counts)->T)->T{let c=self.ledger.0.lock().unwrap_or_else(|e|e.into_inner());f(&c)}
    #[cfg(test)]
    pub fn counts(&self) -> crate::backing::Counts {
        self.ledger.counts()
    }
    #[cfg(any(test,feature="backend-verification"))]
    pub fn owner(&'static self, id: u64) -> Owner {
        Owner {
            cancel: &self.cancel,
            ledger: &self.ledger,
            generation: id,
        }
    }
}
struct View<'a>(&'a Slot);
impl Drop for View<'_> {
    fn drop(&mut self) {
        let old = self.0.gate.fetch_sub(1, Release);
        if old & CLOSED != 0 && old & COUNT == 1 {
            unsafe {
                WakeByAddressAll((&self.0.gate as *const AtomicU64).cast());
            }
        }
    }
}
struct Work<'a>(View<'a>);
impl Drop for Work<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.0.work_faulted.store(true, Release);
        }
        self.0.0.gate.fetch_and(!WORK, Release);
    }
}

#[cfg(test)]
std::thread_local! { static FAIL_WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
#[test]
fn s1a_wait_failure_pins_original_payload_views_and_permits() {
    let slot = Box::leak(Box::new(Slot::new()));
    let source = Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: std::ptr::null_mut(),
        read_at: None,
        length: 0,
    };
    let id = slot.begin_with_payload(source, OGG).unwrap();
    let owner = slot.owner(id);
    let b = crate::decode::allocate_test_io(owner).unwrap();
    let view = slot.view(id).unwrap();
    FAIL_WAIT.with(|v| v.set(true));
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.counts().count, 1);
    assert_eq!(
        slot.diagnostic(id).unwrap().cleanup.unwrap().message,
        "View drain wait failed; owner retained"
    );
    assert_eq!(slot.close(id), POISONED);
    drop(view);
    drop(b);
    assert_eq!(slot.counts().count, 0);
    assert_eq!(slot.close(id), POISONED);
    assert_eq!(slot.begin_with_payload(source, OGG), Err(BUSY));
}

//! GPL-3.0-only. Original-generation ticket for the custom FFIOContext request.
//! Its resizable buffer, demux and codec children are separate unadmitted families.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
};
unsafe extern "C" {
    fn kp_avio_root_size() -> u32;
}
pub(crate) fn root_bytes() -> usize {
    unsafe { kp_avio_root_size() as usize }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct AvioCounts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl AvioCounts {
    pub const ZERO: Self = Self {
        bytes: 0,
        count: 0,
        pending: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
    pub fn retired(self) -> bool {
        self.bytes == 0 && self.count == 0 && self.pending == 0
    }
}
impl Ledger {
    fn reserve_avio(&self, generation: u64) -> Result<(), Fault> {
        if root_bytes() != 296 {
            return Err(Fault::new(POISONED, "AVIO request layout mismatch"));
        }
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Backing ledger poisoned"))?;
        if c.generation != generation
            || c.faulted
            || c.avio.count != 0
            || c.avio.bytes != 0
            || c.avio.pending != 0
        {
            return Err(Fault::new(LIMIT, "AVIO context grant"));
        }
        c.avio.bytes = 296;
        c.avio.count = 1;
        c.avio.pending = 1;
        c.avio.peak_bytes = 296;
        c.avio.peak_count = 1;
        Ok(())
    }
    fn commit_avio(&self, generation: u64) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || c.generation != generation
            || c.faulted
            || c.avio.bytes != 296
            || c.avio.count != 1
            || c.avio.pending != 1
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "AVIO context commit invariant"));
        }
        c.avio.pending = 0;
        Ok(())
    }
    fn credit_avio(&self, generation: u64, pending: bool, refuse: bool) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if refuse
            || c.generation != generation
            || c.avio.bytes != 296
            || c.avio.count != 1
            || c.avio.pending != usize::from(pending)
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "AVIO context credit invariant"));
        }
        c.avio.bytes = 0;
        c.avio.count = 0;
        c.avio.pending = 0;
        Ok(())
    }
}
pub(crate) struct AvioRoot {
    pointer: Option<NonNull<sys::AVIOContext>>,
    owner: Owner,
}
unsafe impl Send for AvioRoot {}
impl AvioRoot {
    pub fn empty(owner: Owner) -> Self {
        Self {
            pointer: None,
            owner,
        }
    }
    pub fn retire(&mut self) -> Result<(), Fault> {
        self.free()
    }
    pub fn new(owner: Owner, opaque: *mut c_void) -> Result<Self, Fault> {
        owner.ledger.reserve_avio(owner.generation)?;
        #[cfg(test)]
        BEFORE_ALLOC.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        // The initial buffer is owned here for cleanup, but its request and all
        // native buffer replacement paths remain outside this context-only ticket.
        #[cfg(test)]
        let refuse_buffer = FAIL_BUFFER.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse_buffer = false;
        let buffer = if refuse_buffer {
            ptr::null_mut()
        } else {
            unsafe {
                crate::avio_buffers::kp_avio_buffer_initial(
                    32768,
                    crate::avio_buffers::event,
                    crate::avio_buffers::opaque(owner),
                    owner.generation,
                )
            }
        };
        if buffer.is_null() {
            owner.ledger.credit_avio(owner.generation, true, false)?;
            return Err(owner
                .ledger
                .buffer_fault()
                .unwrap_or_else(|| Fault::new(LIMIT, "AVIO allocation")));
        }
        #[cfg(test)]
        let refuse = FAIL_ALLOC.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        let pointer = if refuse {
            ptr::null_mut()
        } else {
            unsafe {
                sys::avio_alloc_context(
                    buffer,
                    32768,
                    0,
                    opaque,
                    Some(crate::decode::read_io),
                    None,
                    Some(crate::decode::seek_io),
                )
            }
        };
        let Some(pointer) = NonNull::new(pointer) else {
            unsafe {
                crate::avio_buffers::kp_avio_buffer_initial_free(
                    buffer,
                    crate::avio_buffers::event,
                    crate::avio_buffers::opaque(owner),
                    owner.generation,
                );
            }
            #[cfg(test)]
            BUFFER_FREES.with(|v| v.set(v.get() + 1));
            owner.ledger.credit_avio(owner.generation, true, false)?;
            return Err(Fault::new(LIMIT, "AVIO context"));
        };
        unsafe {
            crate::avio_buffers::kp_avio_buffer_bind(
                pointer.as_ptr(),
                crate::avio_buffers::event,
                crate::avio_buffers::opaque(owner),
                owner.generation,
            );
        }
        let mut root = Self {
            pointer: Some(pointer),
            owner,
        };
        if let Err(e) = owner.ledger.commit_avio(owner.generation) {
            root.destroy_native(); // No credit after refused commit; retain pending.
            return Err(e);
        }
        Ok(root)
    }
    pub fn as_ptr(&self) -> *mut sys::AVIOContext {
        self.pointer.unwrap().as_ptr()
    }
    #[cfg(test)]
    pub fn release(mut self) -> Result<(), Fault> {
        self.free()
    }
    fn destroy_native(&mut self) -> bool {
        let Some(p) = self.pointer.take() else {
            return false;
        };
        let mut p = p.as_ptr();
        // Native demux may replace the buffer. Always free the current owner,
        // never a saved initial address. Context does not free that buffer.
        unsafe {
            crate::avio_buffers::kp_avio_buffer_release(p);
            sys::avio_context_free(&mut p);
        }
        #[cfg(test)]
        {
            FREES.with(|v| v.set(v.get() + 1));
            BUFFER_FREES.with(|v| v.set(v.get() + 1));
        }
        true
    }
    fn free(&mut self) -> Result<(), Fault> {
        if !self.destroy_native() {
            return Ok(());
        }
        #[cfg(test)]
        AFTER_FREE.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        #[cfg(feature = "backend-verification")]
        let refuse = crate::s1a_verification::after_avio_free(self.owner.generation);
        #[cfg(not(feature = "backend-verification"))]
        let refuse = false;
        #[cfg(test)]
        let refuse = refuse | REFUSE_CREDIT.with(|v| v.replace(false));
        self.owner
            .ledger
            .credit_avio(self.owner.generation, false, refuse)?;
        if let Some(f) = self.owner.ledger.buffer_fault() {
            return Err(f);
        }
        Ok(())
    }
}
impl Drop for AvioRoot {
    fn drop(&mut self) {
        let _ = self.free();
    }
}
#[cfg(test)]
std::thread_local! {
 pub static FAIL_ALLOC:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static FAIL_BUFFER:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static FREES:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BUFFER_FREES:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}

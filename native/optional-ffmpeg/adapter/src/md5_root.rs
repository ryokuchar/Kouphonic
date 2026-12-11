//! GPL-3.0-only. Original-generation ticket for the adapter FLAC MD5 state only.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ptr::NonNull;
unsafe extern "C" {
    fn kp_md5_root_size() -> u32;
}
pub(crate) fn root_bytes() -> usize {
    unsafe { kp_md5_root_size() as usize }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Md5Counts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl Md5Counts {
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
    fn reserve_md5(&self, generation: u64) -> Result<(), Fault> {
        if root_bytes() != 88 {
            return Err(Fault::new(POISONED, "MD5 root size mismatch"));
        }
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Backing ledger poisoned"))?;
        if c.generation != generation || c.faulted || c.md5.count >= 2 {
            return Err(Fault::new(LIMIT, "MD5 root grant"));
        }
        c.md5.bytes += 88;
        c.md5.count += 1;
        c.md5.pending += 1;
        c.md5.peak_bytes = c.md5.peak_bytes.max(c.md5.bytes);
        c.md5.peak_count = c.md5.peak_count.max(c.md5.count);
        Ok(())
    }
    fn commit_md5(&self, generation: u64) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse || c.generation != generation || c.faulted || c.md5.pending == 0 {
            c.faulted = true;
            return Err(Fault::new(POISONED, "MD5 root commit invariant"));
        }
        c.md5.pending -= 1;
        Ok(())
    }
    fn credit_md5(&self, generation: u64, pending: bool, refuse: bool) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if refuse
            || c.generation != generation
            || c.md5.bytes < 88
            || c.md5.count == 0
            || (pending && c.md5.pending == 0)
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "MD5 root credit invariant"));
        }
        c.md5.bytes -= 88;
        c.md5.count -= 1;
        if pending {
            c.md5.pending -= 1;
        }
        Ok(())
    }
}
pub(crate) struct Md5Root {
    pointer: Option<NonNull<sys::AVMD5>>,
    owner: Owner,
}
unsafe impl Send for Md5Root {}
impl Md5Root {
    pub fn new(owner: Owner) -> Result<Self, Fault> {
        owner.ledger.reserve_md5(owner.generation)?;
        #[cfg(test)]
        BEFORE_ALLOC.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        #[cfg(test)]
        let refuse = FAIL_ALLOC.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        let pointer = if refuse {
            std::ptr::null_mut()
        } else {
            unsafe { sys::av_md5_alloc() }
        };
        let Some(pointer) = NonNull::new(pointer) else {
            owner.ledger.credit_md5(owner.generation, true, false)?;
            return Err(Fault::new(LIMIT, "MD5 allocation"));
        };
        if let Err(error) = owner.ledger.commit_md5(owner.generation) {
            unsafe {
                sys::av_free(pointer.as_ptr().cast());
            }
            #[cfg(test)]
            FREES.with(|v| v.set(v.get() + 1));
            return Err(error); // Refused commit: actual free, conservatively retained pending ticket.
        }
        unsafe {
            sys::av_md5_init(pointer.as_ptr());
        }
        Ok(Self {
            pointer: Some(pointer),
            owner,
        })
    }
    pub fn as_ptr(&self) -> *mut sys::AVMD5 {
        self.pointer.unwrap().as_ptr()
    }
    pub fn release(mut self) -> Result<(), Fault> {
        self.free()
    }
    fn free(&mut self) -> Result<(), Fault> {
        let Some(pointer) = self.pointer.take() else {
            return Ok(());
        };
        unsafe {
            sys::av_free(pointer.as_ptr().cast());
        }
        #[cfg(test)]
        FREES.with(|v| v.set(v.get() + 1));
        #[cfg(test)]
        AFTER_FREE.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        #[cfg(feature = "backend-verification")]
        let refuse = crate::s1a_verification::after_md5_free(self.owner.generation);
        #[cfg(not(feature = "backend-verification"))]
        let refuse = false;
        #[cfg(test)]
        let refuse = refuse | REFUSE_CREDIT.with(|v| v.replace(false));
        self.owner
            .ledger
            .credit_md5(self.owner.generation, false, refuse)
    }
}
impl Drop for Md5Root {
    fn drop(&mut self) {
        let _ = self.free();
    }
}
#[cfg(test)]
std::thread_local! {
 pub static FAIL_ALLOC:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static FREES:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}

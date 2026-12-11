//! GPL-3.0-only. Direct ticket for the adapter's AVFrame containing root only.
//! No native header or replacement allocator: charge the matched request once.
//! Plane buffers, properties, pool refs and other native Frames are outside this row.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::{
    mem::ManuallyDrop,
    ops::{Deref, DerefMut},
};

unsafe extern "C" {
    fn kp_frame_root_size() -> u32;
}
pub(crate) fn root_bytes() -> usize {
    unsafe { kp_frame_root_size() as usize }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct FrameCounts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl FrameCounts {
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
    fn reserve_frame(&self, generation: u64) -> Result<(), Fault> {
        // Original av_frame_alloc: one av_malloc(sizeof(AVFrame)); defaults allocate nothing.
        // One per Decoder; public reconstruction can retain the old root plus candidate.
        let bytes = root_bytes();
        if bytes == 0 || bytes != size_of::<ffmpeg_sys_next::AVFrame>() {
            return Err(Fault::new(POISONED, "Frame root layout mismatch"));
        }
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Backing ledger poisoned"))?;
        if c.generation != generation || c.faulted || c.frames.count >= 2 {
            return Err(Fault::new(LIMIT, "Frame root grant"));
        }
        c.frames.bytes += bytes; // count <= 2; sizeof is a matched fixed u32 witness.
        c.frames.count += 1;
        c.frames.pending += 1;
        c.frames.peak_bytes = c.frames.peak_bytes.max(c.frames.bytes);
        c.frames.peak_count = c.frames.peak_count.max(c.frames.count);
        Ok(())
    }
    fn commit_frame(&self, generation: u64) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse || c.generation != generation || c.faulted || c.frames.pending == 0 {
            c.faulted = true;
            return Err(Fault::new(POISONED, "Frame root commit invariant"));
        }
        c.frames.pending -= 1;
        Ok(())
    }
    fn credit_frame(&self, generation: u64, pending: bool) {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = root_bytes();
        if c.generation != generation
            || c.frames.count == 0
            || c.frames.bytes < bytes
            || (pending && c.frames.pending == 0)
        {
            c.faulted = true;
            return;
        }
        c.frames.bytes -= bytes;
        c.frames.count -= 1;
        if pending {
            c.frames.pending -= 1;
        }
    }
}
// Inline original-generation ticket; never wrap this external pointer in Rust Box.
pub(crate) struct FrameRoot {
    frame: ManuallyDrop<ffmpeg_next::frame::Audio>,
    owner: Owner,
}
impl FrameRoot {
    pub fn new(owner: Owner) -> Result<Self, Fault> {
        owner.ledger.reserve_frame(owner.generation)?;
        #[cfg(test)]
        BEFORE_ALLOC.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        let frame = crate::decode::allocate_frame();
        if unsafe { frame.as_ptr() }.is_null() {
            drop(frame); // original null-safe native destructor returns before rollback.
            owner.ledger.credit_frame(owner.generation, true);
            return Err(Fault::new(LIMIT, "Frame allocation"));
        }
        if let Err(error) = owner.ledger.commit_frame(owner.generation) {
            drop(frame); // Conservatively leave the refused ticket charged and pin retirement.
            #[cfg(test)]
            UNCOMMITTED_FREES.with(|v| v.set(v.get() + 1));
            #[cfg(test)]
            AFTER_UNCOMMITTED_FREE.with(|h| {
                if let Some(h) = h.borrow_mut().take() {
                    h();
                }
            });
            return Err(error);
        }
        Ok(Self {
            frame: ManuallyDrop::new(frame),
            owner,
        })
    }
}
impl Deref for FrameRoot {
    type Target = ffmpeg_next::frame::Audio;
    fn deref(&self) -> &Self::Target {
        &self.frame
    }
}
impl DerefMut for FrameRoot {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.frame
    }
}
impl Drop for FrameRoot {
    fn drop(&mut self) {
        // The pinned wrapper calls av_frame_free -> av_frame_unref -> av_freep.
        // Credit only after that original destructor returns; unwind keeps charge.
        unsafe {
            ManuallyDrop::drop(&mut self.frame);
        }
        #[cfg(feature = "backend-verification")]
        if crate::s1a_verification::after_frame_free(self.owner.generation) {
            return;
        }
        #[cfg(test)]
        FREES.with(|v| v.set(v.get() + 1));
        #[cfg(test)]
        {
            AFTER_FREE.with(|h| {
                if let Some(h) = h.borrow_mut().take() {
                    h();
                }
            });
            if REFUSE_CREDIT.with(|v| v.replace(false)) {
                self.owner
                    .ledger
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .faulted = true;
                return;
            }
        }
        self.owner.ledger.credit_frame(self.owner.generation, false);
    }
}
#[cfg(test)]
std::thread_local! {
    pub static REFUSE_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub static UNCOMMITTED_FREES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub static AFTER_UNCOMMITTED_FREE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub static BEFORE_ALLOC: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub static AFTER_FREE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub static FREES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub static REFUSE_CREDIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

//! GPL-3.0-only. Selected Opus FramePool/refstruct containing allocation.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const REQUEST: usize = 208;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct FramePool {
    pub ticket: Ticket,
    pub nonce: u64,
    pub parent: usize,
    pub creates: u64,
    pub frees: u64,
}
impl FramePool {
    pub const ZERO: Self = Self {
        ticket: Ticket::ZERO,
        nonce: 0,
        parent: 0,
        creates: 0,
        frees: 0,
    };
    pub fn retired(self) -> bool {
        self.ticket.counts.retired()
    }
}
unsafe extern "C" {
    fn kp_libopus_frame_pool_size_v1() -> u32;
    fn kp_av_refstruct_sizes_v1(size: usize, out: *mut [u32; 8]) -> i32;
    #[cfg(test)]
    pub fn kp_libopus_frame_pool_ref_v1(ctx: *mut ffmpeg_sys_next::AVCodecContext) -> *mut c_void;
    #[cfg(test)]
    pub fn av_refstruct_unref(ptr: *mut *mut c_void);
    #[cfg(test)]
    pub fn av_refstruct_exclusive(ptr: *const c_void) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_libopus_frame_pool_size_v1() } != 104
        || unsafe { kp_av_refstruct_sizes_v1(104, &mut v) } != 0
        || v != [32, 1, 40, 64, 40, 8, 208, 104]
    {
        return Err(Fault::new(POISONED, "FramePool native layout v1"));
    }
    Ok(())
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize, action: u32) -> bool {
    if c.generation != g {
        return false;
    }
    let current = crate::common_root::matches(c, g, n, parent) && c.common.phase == 3;
    let retained =
        c.frame_pool.nonce == n && c.frame_pool.parent == parent && !c.frame_pool.retired();
    match action {
        2 => current,
        3 => current && retained,
        4 | 5 | 6 => retained,
        _ => current && retained,
    }
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    g: u64,
    n: u64,
    parent: usize,
    action: u32,
    pointer: usize,
    bytes: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, action, pointer, bytes)
    })) {
        Ok(s) => s,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent, action) {
                return POISONED;
            }
            crate::opus_pool::fail(&mut c, "FramePool callback panic", action >= 4)
        }
    }
}
fn process(
    l: &Ledger,
    g: u64,
    n: u64,
    parent: usize,
    action: u32,
    pointer: usize,
    bytes: usize,
) -> u32 {
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, action) {
            return POISONED;
        }
        if bytes != REQUEST {
            return crate::opus_pool::fail(&mut c, "FramePool request invariant", action >= 4);
        }
        let t = c.frame_pool.ticket;
        if matches!(action, 4 | 5 | 6)
            && !(match action {
                4 => t.status == 1,
                5 => t.status == 1 && t.pointer == pointer,
                6 => t.status == 2 && t.pointer == pointer,
                _ => false,
            })
        {
            return crate::opus_pool::fail(&mut c, "FramePool original cleanup ticket", true);
        }
    }
    #[cfg(test)]
    if action == 4 {
        hook(&AFTER_NULL);
    }
    #[cfg(test)]
    if action == 5 {
        hook(&AFTER_PENDING_FREE);
    }
    #[cfg(test)]
    if action == 6 {
        hook(&AFTER_FREE);
    }
    #[cfg(feature = "backend-verification")]
    let refuse_native = action == 6 && crate::s1a_verification::after_frame_pool_free(g);
    #[cfg(not(feature = "backend-verification"))]
    let refuse_native = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, action) {
        return POISONED;
    }
    match action {
        2 => {
            if c.faulted {
                return POISONED;
            }
            #[cfg(test)]
            let refuse = REFUSE_RESERVE.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || !c.frame_pool.retired() {
                c.opus_pools
                    .primary
                    .get_or_insert(Fault::new(LIMIT, "FramePool grant"));
                return LIMIT;
            }
            c.frame_pool.nonce = n;
            c.frame_pool.parent = parent;
            c.frame_pool.ticket = Ticket::reserve(REQUEST);
            drop(c);
            #[cfg(test)]
            hook(&BEFORE_ALLOC);
            return 0;
        }
        3 => {
            if c.frame_pool.ticket.status != 1 || pointer == 0 {
                return crate::opus_pool::fail(&mut c, "FramePool commit ticket", false);
            }
            c.frame_pool.ticket.pointer = pointer;
            #[cfg(test)]
            let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return crate::opus_pool::fail(&mut c, "FramePool commit invariant", false);
            }
            c.frame_pool.ticket.status = 2;
            c.frame_pool.ticket.counts.pending = 0;
            c.frame_pool.creates += 1;
        }
        4 => {
            if c.frame_pool.ticket.status != 1 {
                return crate::opus_pool::fail(&mut c, "FramePool NULL ticket", true);
            }
            #[cfg(test)]
            let refuse = REFUSE_ROLLBACK.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.frame_pool.ticket.status = 3;
                return crate::opus_pool::fail(&mut c, "FramePool rollback invariant", true);
            }
            c.frame_pool.ticket = Ticket::ZERO;
        }
        5 => {
            if c.frame_pool.ticket.status != 1 || c.frame_pool.ticket.pointer != pointer {
                return crate::opus_pool::fail(&mut c, "FramePool pending free ticket", true);
            }
            c.frame_pool.ticket.status = 3;
            c.opus_pools.pending_frees += 1;
        }
        6 => {
            if c.frame_pool.ticket.status != 2 || c.frame_pool.ticket.pointer != pointer {
                return crate::opus_pool::fail(&mut c, "FramePool free ticket", true);
            }
            c.frame_pool.frees += 1;
            #[cfg(test)]
            let refuse = REFUSE_CREDIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refuse_native {
                c.frame_pool.ticket.status = 3;
                return crate::opus_pool::fail(&mut c, "FramePool credit invariant", true);
            }
            c.frame_pool.ticket = Ticket::ZERO;
        }
        _ => return crate::opus_pool::fail(&mut c, "FramePool action", action >= 4),
    }
    drop(c);
    #[cfg(test)]
    if action == 3 {
        hook(&AFTER_COMMIT);
    }
    0
}
#[cfg(test)]
type Hook = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]
fn hook(h: &'static std::thread::LocalKey<Hook>) {
    let f = h.with(|h| h.borrow_mut().take());
    if let Some(f) = f {
        f();
    }
}
#[cfg(test)]
std::thread_local! {
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
}

//! GPL-3.0-only. COW payloads derived from original selected Opus Buffer ancestry.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::{Ticket, fail},
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const MAX_REQUEST: usize = 5760 * 8 * 4;
pub const GRANT: usize = 2 * 5 * MAX_REQUEST;
unsafe extern "C" {
    fn kp_av_buffer_cow_sizes_v1(out: *mut [u32; 8]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_av_buffer_cow_sizes_v1(&mut v) } != 0 || v != [32, 1, 88, 64, 184320, 5, 5, 4] {
        return Err(Fault::new(POISONED, "COW native layout v1"));
    }
    Ok(())
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize, action: u32, pointer: usize) -> bool {
    if c.generation != g {
        return false;
    }
    let Some(p) = c
        .opus_pools
        .pools
        .iter()
        .find(|p| p.nonce == n && p.parent == parent && !p.retired())
    else {
        return false;
    };
    match action {
        2 => {
            p.buffers
                .iter()
                .any(|t| t.status == 2 && t.pointer == pointer)
                || p.entries
                    .iter()
                    .any(|t| t.status == 2 && t.pointer.checked_add(40) == Some(pointer))
        }
        3 | 4 | 5 | 6 => true,
        _ => crate::common_root::matches(c, g, n, parent) && c.common.phase == 3,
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
            if !bound(&c, g, n, parent, action, pointer) {
                return POISONED;
            }
            fail(&mut c, "COW callback panic", action >= 4)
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
        if !bound(&c, g, n, parent, action, pointer) {
            return POISONED;
        }
        if action != 2 && (bytes == 0 || bytes > MAX_REQUEST) {
            return fail(&mut c, "COW request invariant", action >= 4);
        }
        if matches!(action, 4 | 5 | 6) {
            let valid = c
                .opus_pools
                .pools
                .iter()
                .find(|p| p.nonce == n && p.parent == parent && !p.retired())
                .is_some_and(|p| {
                    p.cow.iter().any(|t| {
                        t.counts.bytes == bytes
                            && match action {
                                4 => t.status == 1,
                                5 => t.status == 1 && t.pointer == pointer,
                                6 => t.status == 2 && t.pointer == pointer,
                                _ => false,
                            }
                    })
                });
            if !valid {
                return fail(&mut c, "COW original cleanup ticket", true);
            }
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
    let refused = action == 6 && crate::s1a_verification::after_cow_free(g);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, action, pointer) {
        return POISONED;
    }
    let Some(i) = c
        .opus_pools
        .pools
        .iter()
        .position(|p| p.nonce == n && p.parent == parent && !p.retired())
    else {
        return POISONED;
    };
    let j = (if action == 2 {
        c.opus_pools.pools[i]
            .cow
            .iter()
            .position(|t| t.counts.retired())
    } else if action == 3 || action == 4 {
        c.opus_pools.pools[i]
            .cow
            .iter()
            .position(|t| t.status == 1 && t.counts.bytes == bytes)
    } else {
        c.opus_pools.pools[i]
            .cow
            .iter()
            .position(|t| t.pointer == pointer && t.counts.bytes == bytes && t.status != 0)
    })
    .unwrap_or(5);
    if action == 2 {
        if c.faulted {
            return POISONED;
        }
        #[cfg(test)]
        let refuse = REFUSE_RESERVE.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || bytes == 0
            || bytes > MAX_REQUEST
            || j >= 5
            || c.opus_pools
                .cow_counts()
                .0
                .checked_add(bytes)
                .is_none_or(|b| b > GRANT)
        {
            c.opus_pools
                .primary
                .get_or_insert(Fault::new(LIMIT, "COW payload grant"));
            return LIMIT;
        }
        c.opus_pools.pools[i].cow[j] = Ticket::reserve(bytes);
        c.opus_pools.cow_peak_bytes = c
            .opus_pools
            .cow_peak_bytes
            .max(c.opus_pools.cow_counts().0 as u64);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC);
        return 0;
    }
    if j >= 5 {
        return fail(&mut c, "COW original ticket", action >= 4);
    }
    match action {
        3 => {
            if c.opus_pools.pools[i].cow[j].status != 1 || pointer == 0 {
                return fail(&mut c, "COW commit ticket", false);
            }
            c.opus_pools.pools[i].cow[j].pointer = pointer;
            #[cfg(test)]
            let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "COW commit invariant", false);
            }
            let t = &mut c.opus_pools.pools[i].cow[j];
            t.status = 2;
            t.counts.pending = 0;
            c.opus_pools.cow_creates += 1;
        }
        4 => {
            #[cfg(test)]
            let refuse = REFUSE_ROLLBACK.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.opus_pools.pools[i].cow[j].status = 3;
                return fail(&mut c, "COW rollback invariant", true);
            }
            c.opus_pools.pools[i].cow[j] = Ticket::ZERO;
        }
        5 => {
            c.opus_pools.pools[i].cow[j].status = 3;
            c.opus_pools.cow_pending_frees += 1;
        }
        6 => {
            c.opus_pools.cow_frees += 1;
            #[cfg(test)]
            let refuse = REFUSE_CREDIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refused {
                c.opus_pools.pools[i].cow[j].status = 3;
                return fail(&mut c, "COW credit invariant", true);
            }
            c.opus_pools.pools[i].cow[j] = Ticket::ZERO;
        }
        _ => return fail(&mut c, "COW action", action >= 4),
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

//! GPL-3.0-only. Selected Opus cold Buffer and reference/clone containing requests.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::{Ticket, fail},
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const BUFFER: usize = 88;
pub const REFERENCE: usize = 64;
pub const GRANT: usize = 2 * (5 * BUFFER + 5 * REFERENCE);
const _: () = assert!(GRANT == 1520);
unsafe extern "C" {
    fn kp_av_buffer_reference_sizes_v1(out: *mut [u32; 8]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_av_buffer_reference_sizes_v1(&mut v) } != 0
        || v != [32, 1, 48, 24, 88, 64, 40, 40]
    {
        return Err(Fault::new(POISONED, "Buffer/ref native layout v1"));
    }
    Ok(())
}
fn is_buffer(site: u32) -> bool {
    site == 11 || site == 14
}
fn bound(
    c: &Counts,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    pointer: usize,
) -> bool {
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
    let current = crate::common_root::matches(c, g, n, parent) && c.common.phase == 3;
    match action {
        2 if site == 11 => current,
        2 if site == 14 => p.cow.iter().any(|t| t.status == 2 && t.pointer == pointer),
        2 if site == 15 => p
            .buffers
            .iter()
            .any(|t| t.status == 2 && t.pointer == pointer),
        // Exact still-live Buffer ancestry authorizes late clones after parent retirement.
        2 if site == 12 => {
            p.buffers
                .iter()
                .any(|t| t.status == 2 && t.pointer == pointer)
                || p.entries
                    .iter()
                    .any(|t| t.status == 2 && t.pointer.checked_add(40) == Some(pointer))
        }
        3 | 4 | 5 | 6 => true,
        _ => current,
    }
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    pointer: usize,
    bytes: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, site, action, pointer, bytes)
    })) {
        Ok(s) => s,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent, site, action, pointer) {
                return POISONED;
            }
            fail(&mut c, "Buffer/ref callback panic", action >= 4)
        }
    }
}
pub fn process(
    l: &Ledger,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    pointer: usize,
    bytes: usize,
) -> u32 {
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, site, action, pointer) {
            return POISONED;
        }
        if bytes != if is_buffer(site) { BUFFER } else { REFERENCE } {
            return fail(&mut c, "Buffer/ref request", action >= 4);
        }
        if matches!(action, 4 | 5 | 6) {
            let valid = c
                .opus_pools
                .pools
                .iter()
                .find(|p| p.nonce == n && p.parent == parent && !p.retired())
                .is_some_and(|p| {
                    let ok = |t: &Ticket| match action {
                        4 => t.status == 1,
                        5 => t.status == 1 && t.pointer == pointer,
                        6 => t.status == 2 && t.pointer == pointer,
                        _ => false,
                    };
                    if is_buffer(site) {
                        p.buffers.iter().any(ok)
                    } else {
                        p.refs.iter().any(ok)
                    }
                });
            if !valid {
                return fail(&mut c, "Buffer/ref original cleanup ticket", true);
            }
        }
    }
    #[cfg(test)]
    if action == 4 {
        hook(&AFTER_NULL, site);
    }
    #[cfg(test)]
    if action == 5 {
        hook(&AFTER_PENDING_FREE, site);
    }
    #[cfg(test)]
    if action == 6 {
        hook(&AFTER_FREE, site);
    }
    #[cfg(feature = "backend-verification")]
    let refuse_native =
        action == 6 && crate::s1a_verification::after_buffer_reference_free(g, site);
    #[cfg(not(feature = "backend-verification"))]
    let refuse_native = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, action, pointer) {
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
    let p = c.opus_pools.pools[i];
    let limit = 5;
    let rows = if is_buffer(site) {
        &p.buffers[..]
    } else {
        &p.refs[..]
    };
    let j = (if action == 2 {
        rows.iter().position(|t| t.counts.retired())
    } else if action == 3 || action == 4 {
        rows.iter().position(|t| t.status == 1)
    } else {
        rows.iter()
            .position(|t| t.pointer == pointer && t.status != 0)
    })
    .unwrap_or(limit);
    if action == 2 {
        if c.faulted {
            return POISONED;
        }
        if site == 11 && !p.data.iter().any(|t| t.status == 2 && t.pointer == pointer) {
            return fail(&mut c, "Buffer original data binding", false);
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || (site == 12 && p.refs.iter().filter(|t| !t.counts.retired()).count() >= 4)
            || j >= limit
            || c.opus_pools
                .reference_counts()
                .0
                .checked_add(bytes)
                .is_none_or(|b| b > GRANT)
        {
            c.opus_pools.primary.get_or_insert(Fault::new(
                LIMIT,
                if is_buffer(site) {
                    "Buffer grant"
                } else {
                    "Reference grant"
                },
            ));
            return LIMIT;
        }
        let t = if is_buffer(site) {
            &mut c.opus_pools.pools[i].buffers[j]
        } else {
            &mut c.opus_pools.pools[i].refs[j]
        };
        *t = Ticket::reserve(bytes);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    if j >= limit {
        return fail(&mut c, "Buffer/ref original ticket", action >= 4);
    }
    let t = if is_buffer(site) {
        &mut c.opus_pools.pools[i].buffers[j]
    } else {
        &mut c.opus_pools.pools[i].refs[j]
    };
    match action {
        3 => {
            if t.status != 1 || pointer == 0 {
                return fail(&mut c, "Buffer/ref commit ticket", false);
            }
            t.pointer = pointer;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "Buffer/ref commit invariant", false);
            }
            let t = if is_buffer(site) {
                &mut c.opus_pools.pools[i].buffers[j]
            } else {
                &mut c.opus_pools.pools[i].refs[j]
            };
            t.status = 2;
            t.counts.pending = 0;
            if is_buffer(site) {
                c.opus_pools.buffer_creates += 1;
            } else {
                c.opus_pools.ref_creates += 1;
            }
        }
        4 => {
            if t.status != 1 {
                return fail(&mut c, "Buffer/ref NULL ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                t.status = 3;
                return fail(&mut c, "Buffer/ref rollback invariant", true);
            }
            *t = Ticket::ZERO;
        }
        5 => {
            if t.status != 1 || t.pointer != pointer {
                return fail(&mut c, "Buffer/ref pending free ticket", true);
            }
            t.status = 3;
            c.opus_pools.pending_frees += 1;
        }
        6 => {
            if t.status != 2 || t.pointer != pointer {
                return fail(&mut c, "Buffer/ref free ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_CREDIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refuse_native {
                t.status = 3;
                if is_buffer(site) {
                    c.opus_pools.buffer_frees += 1;
                } else {
                    c.opus_pools.ref_frees += 1;
                }
                return fail(&mut c, "Buffer/ref credit invariant", true);
            }
            *t = Ticket::ZERO;
            if is_buffer(site) {
                c.opus_pools.buffer_frees += 1;
            } else {
                c.opus_pools.ref_frees += 1;
            }
        }
        _ => return fail(&mut c, "Buffer/ref action", action >= 4),
    }
    drop(c);
    #[cfg(test)]
    if action == 3 {
        hook(&AFTER_COMMIT, site);
    }
    0
}
#[cfg(test)]
type Hook = std::cell::RefCell<Option<(u32, Box<dyn FnOnce()>)>>;
#[cfg(test)]
fn hook(h: &'static std::thread::LocalKey<Hook>, site: u32) {
    let f = h.with(|h| {
        let mut h = h.borrow_mut();
        if h.as_ref().is_some_and(|(s, _)| *s == site) {
            h.take().map(|(_, f)| f)
        } else {
            None
        }
    });
    if let Some(f) = f {
        f();
    }
}
#[cfg(test)]
fn take(h: &'static std::thread::LocalKey<std::cell::Cell<u32>>, site: u32) -> bool {
    h.with(|v| {
        if v.get() == site {
            v.set(0);
            true
        } else {
            false
        }
    })
}
#[cfg(test)]
std::thread_local! {
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
}

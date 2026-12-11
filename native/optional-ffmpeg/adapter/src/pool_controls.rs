//! GPL-3.0-only. Selected generic pool containing root and persistent cache entries.
//! AVBuffer/ref clones and FramePool/refstruct/property owners remain separate.
use crate::{
    backing::Ledger,
    decode::Fault,
    opus_pool::{Ticket, bound, fail},
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
pub const ROOT: usize = 112;
pub const ENTRY: usize = 88;
pub const GRANT: usize = 2 * (ROOT + 2 * ENTRY);
pub const TOTAL: usize = crate::opus_pool::GRANT + GRANT;
const _: () = assert!(TOTAL == 737_952);
unsafe extern "C" {
    fn kp_av_buffer_pool_sizes_v1(out: *mut [u32; 8]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_av_buffer_pool_sizes_v1(&mut v) } != 0 || v != [32, 1, 72, 112, 88, 40, 48, 0] {
        return Err(Fault::new(POISONED, "Pool controls native layout v1"));
    }
    Ok(())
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
        if !bound(&c, g, n, parent, site, action) {
            return POISONED;
        }
        if bytes != if site == 8 { ROOT } else { ENTRY } {
            return fail(&mut c, "Pool control request", action >= 4);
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
                    if site == 8 {
                        ok(&p.root)
                    } else {
                        p.entries.iter().any(ok)
                    }
                });
            if !valid {
                return fail(&mut c, "Pool control original cleanup ticket", true);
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
    let refuse_native = action == 6 && crate::s1a_verification::after_pool_control_free(g, site);
    #[cfg(not(feature = "backend-verification"))]
    let refuse_native = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, action) {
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
    let j = if site == 8 {
        0
    } else {
        if action == 2 {
            p.entries.iter().position(|t| t.counts.retired())
        } else if action == 3 || action == 4 {
            p.entries.iter().position(|t| t.status == 1)
        } else {
            p.entries
                .iter()
                .position(|t| t.pointer == pointer && t.status != 0)
        }
        .unwrap_or(2)
    };
    if action == 2 {
        if c.faulted {
            return POISONED;
        }
        if !crate::common_root::matches(&c, g, n, parent)
            || c.common.phase != 3
            || p.owner.status != 2
        {
            return fail(&mut c, "Pool control allocation binding", false);
        }
        if site == 9
            && (p.root.status != 2 || !p.data.iter().any(|t| t.status == 2 && t.pointer == pointer))
        {
            return fail(&mut c, "Pool entry original data binding", false);
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || j >= 2
            || (site == 8 && !p.root.counts.retired())
            || c.opus_pools
                .controls_counts()
                .0
                .checked_add(bytes)
                .is_none_or(|b| b > GRANT)
        {
            c.opus_pools.primary.get_or_insert(Fault::new(
                LIMIT,
                if site == 8 {
                    "Pool root grant"
                } else {
                    "Pool entry grant"
                },
            ));
            return LIMIT;
        }
        let t = if site == 8 {
            &mut c.opus_pools.pools[i].root
        } else {
            &mut c.opus_pools.pools[i].entries[j]
        };
        *t = Ticket::reserve(bytes);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    if j >= 2 {
        return fail(&mut c, "Pool control original ticket", action >= 4);
    }
    let t = if site == 8 {
        &mut c.opus_pools.pools[i].root
    } else {
        &mut c.opus_pools.pools[i].entries[j]
    };
    match action {
        3 => {
            if t.status != 1 || pointer == 0 {
                return fail(&mut c, "Pool control commit ticket", false);
            }
            t.pointer = pointer;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "Pool control commit invariant", false);
            }
            let t = if site == 8 {
                &mut c.opus_pools.pools[i].root
            } else {
                &mut c.opus_pools.pools[i].entries[j]
            };
            t.status = 2;
            t.counts.pending = 0;
            if site == 8 {
                c.opus_pools.root_creates += 1;
            } else {
                c.opus_pools.entry_creates += 1;
            }
        }
        4 => {
            if t.status != 1 {
                return fail(&mut c, "Pool control NULL ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                t.status = 3;
                return fail(&mut c, "Pool control rollback invariant", true);
            }
            *t = Ticket::ZERO;
        }
        5 => {
            if t.status != 1 || t.pointer != pointer {
                return fail(&mut c, "Pool control pending free ticket", true);
            }
            t.status = 3;
            c.opus_pools.pending_frees += 1;
        }
        6 => {
            if t.status != 2 || t.pointer != pointer {
                return fail(&mut c, "Pool control free ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_CREDIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refuse_native {
                t.status = 3;
                if site == 8 {
                    c.opus_pools.root_frees += 1;
                } else {
                    c.opus_pools.entry_frees += 1;
                }
                return fail(&mut c, "Pool control credit invariant", true);
            }
            *t = Ticket::ZERO;
            if site == 8 {
                c.opus_pools.root_frees += 1;
            } else {
                c.opus_pools.entry_frees += 1;
            }
        }
        _ => return fail(&mut c, "Pool control action", action >= 4),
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

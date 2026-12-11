//! GPL-3.0-only. Measured single-stream Ogg array and containing saved-state roots.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const ARRAY: usize = 448;
pub const STATE: usize = 480;
pub const GRANT: usize = 2 * ARRAY + 3 * STATE;
pub const CLEANUP: u32 = 256;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub ticket: Ticket,
    pub nonce: u64,
    pub parent: usize,
    pub context: u64,
}
impl Row {
    pub const ZERO: Self = Self {
        ticket: Ticket::ZERO,
        nonce: 0,
        parent: 0,
        context: 0,
    };
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
    pub consumes: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl Counters {
    pub const ZERO: Self = Self {
        creates: 0,
        frees: 0,
        pending_frees: 0,
        consumes: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Structures {
    pub rows: [Row; 5],
    pub counters: [Counters; 2],
}
fn range(site: u32) -> std::ops::Range<usize> {
    if site == 26 { 0..2 } else { 2..5 }
}
impl Structures {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; 5],
        counters: [Counters::ZERO; 2],
    };
    pub fn retired(self) -> bool {
        self.rows.iter().all(|r| r.ticket.counts.retired())
    }
    pub fn counts(self, site: u32) -> (usize, usize, usize) {
        self.rows[range(site)]
            .iter()
            .fold((0, 0, 0), |(b, c, p), r| {
                (
                    b + r.ticket.counts.bytes,
                    c + r.ticket.counts.count,
                    p + r.ticket.counts.pending,
                )
            })
    }
}
unsafe extern "C" {
    fn kp_ogg_structures_sizes_v1(out: *mut [u32; 10]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [40, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_ogg_structures_sizes_v1(&mut v) } != 0
        || v != [40, 1, 448, 480, 2, 3, 32, 40, 48, 2336]
    {
        return Err(Fault::new(POISONED, "Ogg structures layout v1"));
    }
    Ok(())
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize, site: u32, raw: u32) -> bool {
    let a = raw & 255;
    let ctx = raw & CLEANUP;
    if raw & !511 != 0
        || !matches!(site, 26 | 27)
        || !matches!(a, 2 | 3 | 4 | 5 | 6 | 7 | 8 | 10)
        || a == 7 && site != 26
        || a == 10 && site != 27
        || ctx != 0 && (site != 26 || !matches!(a, 2 | 3 | 4 | 5 | 7))
    {
        return false;
    }
    // These roots never outlive their containing format. Its native free callbacks
    // complete before packet_payload::parent_freed clears the original binding.
    c.generation == g
        && c.packet.current_nonce == n
        && c.packet
            .rows
            .iter()
            .any(|r| r.nonce == n && r.parent == parent && r.phase == 1)
}
fn cleanup(a: u32, ctx: bool) -> bool {
    ctx || matches!(a, 4 | 5 | 6)
}
fn fail(c: &mut Counts, site: u32, what: &'static str, cleanup: bool) -> u32 {
    c.faulted = true;
    let message = match (site, what) {
        (26, "panic") => "Ogg stream array callback panic",
        (27, "panic") => "Ogg saved state callback panic",
        (26, "commit") => "Ogg stream array commit invariant",
        (27, "commit") => "Ogg saved state commit invariant",
        (26, "rollback") => "Ogg stream array rollback invariant",
        (27, "rollback") => "Ogg saved state rollback invariant",
        (26, "credit") => "Ogg stream array credit invariant",
        (27, "credit") => "Ogg saved state credit invariant",
        (26, "consume") => "Ogg stream array consumption invariant",
        (26, "reserve") => "Ogg stream array cleanup reserve",
        _ => "Ogg structures original ticket",
    };
    let e = Fault::new(POISONED, message);
    if cleanup || matches!(what, "credit" | "consume") {
        c.packet.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    }
    if !cleanup {
        c.packet.primary.get_or_insert(e);
    }
    POISONED
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    p: usize,
    bytes: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, site, action, p, bytes)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent, site, action) {
                return POISONED;
            }
            fail(
                &mut c,
                site,
                "panic",
                action & CLEANUP != 0 || matches!(action & 255, 4 | 5 | 6 | 7 | 10),
            )
        }
    }
}
fn ticket(
    c: &Counts,
    n: u64,
    parent: usize,
    site: u32,
    a: u32,
    ctx: u64,
    p: usize,
    bytes: usize,
) -> Option<usize> {
    range(site).find(|&i| {
        let r = c.ogg_structures.rows[i];
        r.nonce == n
            && r.parent == parent
            && r.ticket.counts.bytes == bytes
            && match a {
                3 | 4 => r.ticket.status == 1 && r.context == ctx,
                5 => {
                    (r.ticket.status == 1 || r.ticket.status == 2 && c.faulted)
                        && r.context == ctx
                        && r.ticket.pointer == p
                }
                6 | 8 | 10 => r.ticket.status == 2 && r.ticket.pointer == p,
                // Phase4 uniquely marks the consumed original, even when realloc returns the
                // same address and its successor occupies the earlier row in the array.
                7 => r.ticket.status == 4 && r.ticket.pointer == p,
                _ => false,
            }
    })
}
fn process(
    l: &Ledger,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    raw: u32,
    p: usize,
    bytes: usize,
) -> u32 {
    let a = raw & 255;
    let ctx = u64::from(raw & CLEANUP);
    let prior = ctx != 0;
    let size = if site == 26 { ARRAY } else { STATE };
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, site, raw) {
            return POISONED;
        }
        if a == 8 {
            return if bytes == size && ticket(&c, n, parent, site, a, ctx, p, bytes).is_some() {
                0
            } else {
                LIMIT
            };
        }
        if a != 2 && (bytes != size || ticket(&c, n, parent, site, a, ctx, p, bytes).is_none()) {
            return fail(&mut c, site, "ticket", cleanup(a, prior));
        }
    }
    #[cfg(test)]
    match a {
        4 => hook(&AFTER_NULL, site),
        5 => hook(&AFTER_PENDING_FREE, site),
        6 | 10 => hook(&AFTER_FREE, site),
        7 => hook(&AFTER_CONSUME, site),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = matches!(a, 6 | 10) && crate::s1a_verification::after_ogg_structure_free(g, site);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, raw) {
        return POISONED;
    }
    let k = (site - 26) as usize;
    if a == 2 {
        if c.faulted && !prior {
            // This work request is refused because an earlier retirement failed.
            // Preserve that exact cause before the native caller maps refusal to
            // ENOMEM. Explicit prior-error cleanup must not promote retirement.
            if let Some(error) = c.packet.retirement {
                c.packet.primary.get_or_insert(error);
            }
            return POISONED;
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        let free = range(site).find(|&i| c.ogg_structures.rows[i].ticket.counts.retired());
        let old = if site == 26 && p != 0 {
            range(site).find(|&i| {
                let r = c.ogg_structures.rows[i];
                r.nonce == n && r.parent == parent && r.ticket.status == 2 && r.ticket.pointer == p
            })
        } else {
            None
        };
        if refuse
            || bytes != size
            || free.is_none()
            || site == 26
                && (p != 0 && old.is_none()
                    || range(site).any(|i| matches!(c.ogg_structures.rows[i].ticket.status, 1 | 4)))
        {
            if prior {
                return fail(&mut c, site, "reserve", true);
            }
            c.packet.primary.get_or_insert(Fault::new(
                LIMIT,
                if site == 26 {
                    "Ogg stream array grant"
                } else {
                    "Ogg saved state grant"
                },
            ));
            return LIMIT;
        }
        if let Some(i) = old {
            c.ogg_structures.rows[i].ticket.status = 4;
        }
        c.ogg_structures.rows[free.unwrap()] = Row {
            ticket: Ticket::reserve(bytes),
            nonce: n,
            parent,
            context: ctx,
        };
        let v = c.ogg_structures.counts(site);
        let ctr = &mut c.ogg_structures.counters[k];
        ctr.peak_bytes = ctr.peak_bytes.max(v.0);
        ctr.peak_count = ctr.peak_count.max(v.1);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    let Some(i) = ticket(&c, n, parent, site, a, ctx, p, bytes) else {
        return fail(&mut c, site, "ticket", cleanup(a, prior));
    };
    match a {
        3 => {
            if p == 0 {
                return fail(&mut c, site, "ticket", prior);
            }
            c.ogg_structures.rows[i].ticket.pointer = p;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted && !prior || refuse {
                return fail(&mut c, site, "commit", prior);
            }
            c.ogg_structures.rows[i].ticket.status = 2;
            c.ogg_structures.rows[i].ticket.counts.pending = 0;
            c.ogg_structures.counters[k].creates += 1;
        }
        4 => {
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.ogg_structures.rows[i].ticket.status = 3;
                return fail(&mut c, site, "rollback", true);
            }
            c.ogg_structures.rows[i] = Row::ZERO;
        }
        5 => {
            c.ogg_structures.rows[i].ticket.status = 3;
            c.ogg_structures.counters[k].pending_frees += 1;
        }
        6 | 7 | 10 => {
            #[cfg(test)]
            let refuse = if a == 7 {
                take(&REFUSE_CONSUME, site)
            } else {
                take(&REFUSE_CREDIT, site)
            };
            #[cfg(not(test))]
            let refuse = false;
            if a == 7 {
                c.ogg_structures.counters[k].consumes += 1;
            } else {
                c.ogg_structures.counters[k].frees += 1;
            }
            if refuse || refused {
                c.ogg_structures.rows[i].ticket.status = 3;
                return fail(
                    &mut c,
                    site,
                    if a == 7 { "consume" } else { "credit" },
                    cleanup(a, prior),
                );
            }
            c.ogg_structures.rows[i] = Row::ZERO;
        }
        _ => return fail(&mut c, site, "ticket", cleanup(a, prior)),
    }
    drop(c);
    #[cfg(test)]
    if a == 3 {
        hook(&AFTER_COMMIT, site);
    }
    0
}
#[cfg(test)]
type Hook = std::cell::RefCell<Option<(u32, Box<dyn FnOnce()>)>>;
#[cfg(test)]
fn hook(h: &'static std::thread::LocalKey<Hook>, site: u32) {
    let f = h.with(|h| {
        if h.borrow().as_ref().is_some_and(|(s, _)| *s == site) {
            h.borrow_mut().take().map(|(_, f)| f)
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
 pub static REFUSE_CONSUME:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_CONSUME:Hook=const{std::cell::RefCell::new(None)};
}

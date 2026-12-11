//! GPL-3.0-only. Exact original Frame pointer-array ancestry through request16.
//! Larger generic realloc successors retire the original ticket and remain unadmitted.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const ENTRY: usize = 8;
pub const TYPES: usize = 2;
pub const REQUEST_MAX: usize = ENTRY * TYPES;
pub const STABLE: usize = 2;
pub const PER_LINEAGE: usize = STABLE + 1;
pub const ROWS: usize = 2 * PER_LINEAGE;
pub const GRANT: usize = ROWS * REQUEST_MAX;
const PRIOR: u32 = 256;
pub const FOREIGN: u32 = u32::MAX;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub ticket: Ticket,
    pub nonce: u64,
    pub parent: usize,
}
impl Row {
    pub const ZERO: Self = Self {
        ticket: Ticket::ZERO,
        nonce: 0,
        parent: 0,
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrays {
    pub rows: [Row; ROWS],
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
    pub consumes: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
    pub retirement_failed: bool,
    pub copy_reserves: u64,
}
impl Default for Arrays {
    fn default() -> Self {
        Self::ZERO
    }
}
impl Arrays {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; ROWS],
        creates: 0,
        frees: 0,
        pending_frees: 0,
        consumes: 0,
        peak_bytes: 0,
        peak_count: 0,
        retirement_failed: false,
        copy_reserves: 0,
    };
    pub fn retired(self) -> bool {
        self.rows.iter().all(|r| r.ticket.counts.retired())
    }
    pub fn nonce_retired(&self, n: u64) -> bool {
        self.rows
            .iter()
            .filter(|r| r.nonce == n)
            .all(|r| r.ticket.counts.retired())
    }
    pub fn counts(self) -> (usize, usize, usize) {
        self.rows.iter().fold((0, 0, 0), |(b, c, p), r| {
            (
                b + r.ticket.counts.bytes,
                c + r.ticket.counts.count,
                p + r.ticket.counts.pending,
            )
        })
    }
}
unsafe extern "C" {pub(crate) fn kp_frame_array_sizes_v1(out:*mut [u32;10])->i32;pub(crate) fn kp_frame_array_view_v1(out:*mut [u64;8])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[40,1,0,0,0,0,0,0,0,0];if unsafe{kp_frame_array_sizes_v1(&mut v)}!=0||v!=[40,1,16,6,72,16,448,2,3,96]{return Err(Fault::new(POISONED,"Frame array layout v1"));}Ok(())}
fn shape(b: usize) -> bool {
    b >= ENTRY && b <= REQUEST_MAX && b % ENTRY == 0
}
fn bound(c:&Counts,g:u64,n:u64,parent:usize)->bool{crate::packet_properties::bound(c,g,n,parent)}
fn fail(c: &mut Counts, what: &'static str, cleanup: bool) -> u32 {
    let e = Fault::new(
        POISONED,
        match what {
            "shape" => "Frame array shape invariant",
            "commit" => "Frame array commit invariant",
            "rollback" => "Frame array rollback invariant",
            "credit" => "Frame array credit invariant",
            "consume" => "Frame array consumed credit invariant",
            "panic" => "Frame array callback panic",
            _ => "Frame array original ticket invariant",
        },
    );
    c.faulted = true;
    if cleanup {
        c.frame_array.retirement_failed = true;
        c.packet.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.packet.primary.get_or_insert(e);
    }
    POISONED
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    g: u64,
    n: u64,
    parent: usize,
    action: u32,
    p: usize,
    bytes: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, action, p, bytes)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent) {
                return POISONED;
            }
            fail(
                &mut c,
                "panic",
                (!matches!(action & 255, 12 | 13) && action & 255 >= 4) || action & PRIOR != 0,
            )
        }
    }
}
fn row(c: &Counts, n: u64, parent: usize, a: u32, p: usize, bytes: usize) -> Option<usize> {
    c.frame_array.rows.iter().position(|r| {
        r.nonce == n
            && r.parent == parent
            && r.ticket.counts.bytes == bytes
            && match a {
                3 | 4 => r.ticket.status == 1,
                5 => {
                    (r.ticket.status == 1 || r.ticket.status == 2 && c.faulted)
                        && r.ticket.pointer == p
                }
                6 => r.ticket.status == 2 && r.ticket.pointer == p,
                7 => r.ticket.status == 4 && r.ticket.pointer == p,
                _ => false,
            }
    })
}
fn process(l: &Ledger, g: u64, n: u64, parent: usize, raw: u32, p: usize, bytes: usize) -> u32 {
    let copy = false;
    let transfer=(raw&255)==12;
    let cancel=(raw&255)==14;
    let a=if transfer{7}else if cancel{4}else{raw&255};
    let prior = raw & PRIOR != 0;
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent) {
            return POISONED;
        }
        if a==15{if let Some(r)=c.frame_array.rows.iter_mut().find(|r|r.nonce==n&&r.parent==parent&&r.ticket.pointer==p&&matches!(r.ticket.status,2|4)){r.ticket.status=2;return 0;}return POISONED;}
        if a==10{if c.faulted{if let Some(e)=c.packet.retirement{c.packet.primary.get_or_insert(e);}return POISONED;}return 0;}
        if transfer{if !shape(bytes){return fail(&mut c,"shape",false);}let Some(i)=c.frame_array.rows.iter().position(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2&&r.ticket.pointer==p)else{return fail(&mut c,"ticket",false);};c.frame_array.rows[i].ticket.status=4;}
        if a == 13 {
            if !c.faulted {
                c.packet
                    .primary
                    .get_or_insert(Fault::new(LIMIT, "Frame array registry grant"));
            }
            return LIMIT;
        }
        if a == 9 {
            return fail(&mut c, "shape", false);
        } // Rejection must not depend on a pre-existing array row.
        if a == 8 {
            return c
                .frame_array
                .rows
                .iter()
                .find(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 2
                        && r.ticket.pointer == p
                })
                .map_or(FOREIGN, |r| r.ticket.counts.bytes as u32);
        }
        if raw & !(PRIOR | 255) != 0
            || !matches!(a, 2 | 3 | 4 | 5 | 6 | 7)
            || (prior && a != 7)
            || !shape(bytes)
        {
            return fail(&mut c, "shape", a >= 4 || prior);
        }
        if a != 2 && row(&c, n, parent, a, p, bytes).is_none() {
            return fail(&mut c, "ticket", a >= 4 || prior);
        }
    }
    #[cfg(test)]
    match a {
        4 if !cancel => hook(&AFTER_NULL),
        5 => hook(&AFTER_PENDING_FREE),
        6 => hook(&AFTER_FREE),
        7 => hook(&AFTER_CONSUME),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = a == 6 && crate::s1a_verification::after_frame_array_free(g);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent) {
        return POISONED;
    }
    if a == 2 {
        if c.faulted {
            if let Some(e) = c.packet.retirement {
                c.packet.primary.get_or_insert(e);
            }
            return POISONED;
        }
        let allowed=if p==0{c.packet_properties.rows.iter().any(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2)}else{c.frame_array.rows.iter().any(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2&&r.ticket.pointer==p)};
        if !allowed{return fail(&mut c,"ticket",false);}
        #[cfg(test)]
        let refuse = REFUSE_RESERVE.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        let existing = c
            .frame_array
            .rows
            .iter()
            .filter(|r| r.nonce == n && r.parent == parent && !r.ticket.counts.retired())
            .count();
        if refuse
            || existing >= PER_LINEAGE
            || (p == 0 && existing >= STABLE + usize::from(copy))
            || c.frame_array
                .rows
                .iter()
                .any(|r| r.nonce == n && r.parent == parent && matches!(r.ticket.status, 1 | 4))
        {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Frame array array grant"));
            return LIMIT;
        }
        let old = if p == 0 {
            None
        } else {
            match c.frame_array.rows.iter().position(|r| {
                r.nonce == n && r.parent == parent && r.ticket.status == 2 && r.ticket.pointer == p
            }) {
                Some(i) => Some(i),
                None => return fail(&mut c, "ticket", false),
            }
        };
        let Some(i) = c
            .frame_array
            .rows
            .iter()
            .position(|r| r.ticket.counts.retired())
        else {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Frame array array grant"));
            return LIMIT;
        };
        if let Some(j) = old {
            c.frame_array.rows[j].ticket.status = 4;
        }
        c.frame_array.rows[i] = Row {
            ticket: Ticket::reserve(bytes),
            nonce: n,
            parent,
        };
        if copy {
            c.frame_array.copy_reserves += 1;
        }
        let (b, count, _) = c.frame_array.counts();
        c.frame_array.peak_bytes = c.frame_array.peak_bytes.max(b);
        c.frame_array.peak_count = c.frame_array.peak_count.max(count);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC);
        let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        return if bound(&c, g, n, parent) { 0 } else { POISONED };
    }
    let Some(i) = row(&c, n, parent, a, p, bytes) else {
        return fail(&mut c, "ticket", a >= 4 || prior);
    };
    match a {
        3 => {
            c.frame_array.rows[i].ticket.pointer = p;
            #[cfg(test)]
            let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse || c.faulted {
                return fail(&mut c, "commit", false);
            }
            c.frame_array.rows[i].ticket.status = 2;
            c.frame_array.rows[i].ticket.counts.pending = 0;
            c.frame_array.creates += 1;
        }
        4 => {
            // av_realloc NULL leaves the original allocation alive, including when rollback credit refuses.
            if p != 0 {
                let Some(j) = c.frame_array.rows.iter().position(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 4
                        && r.ticket.pointer == p
                }) else {
                    return fail(&mut c, "ticket", true);
                };
                c.frame_array.rows[j].ticket.status = 2;
            }
            #[cfg(test)]
            let refuse = REFUSE_ROLLBACK.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.frame_array.rows[i].ticket.status = 3;
                return fail(&mut c, "rollback", true);
            }
            c.frame_array.rows[i] = Row::ZERO;
        }
        5 => {
            c.frame_array.rows[i].ticket.status = 3;
            c.frame_array.pending_frees += 1;
        }
        6 | 7 => {
            #[cfg(test)]
            let refuse = if a == 6 {
                REFUSE_CREDIT.with(|v| v.replace(false))
                    || REFUSE_CREDIT_NONCE.with(|v| {
                        if v.get() == n {
                            v.set(0);
                            true
                        } else {
                            false
                        }
                    })
            } else {
                REFUSE_CONSUME.with(|v| v.replace(false))
            };
            #[cfg(not(test))]
            let refuse = false;
            if a == 6 {
                c.frame_array.frees += 1;
            } else {
                c.frame_array.consumes += 1;
            }
            if refuse || refused {
                c.frame_array.rows[i].ticket.status = 3;
                if a == 7 && !prior {
                    c.packet.primary.get_or_insert(Fault::new(
                        POISONED,
                        "Frame array consumed credit invariant",
                    ));
                }
                return fail(&mut c, if a == 6 { "credit" } else { "consume" }, true);
            }
            c.frame_array.rows[i] = Row::ZERO;
            // Identity and the exact ticket were revalidated under this lock.
            // Crediting the final retired-parent ticket removes bound authority;
            // acknowledge that completed credit without requiring a surviving row.
            return 0;
        }
        _ => unreachable!(),
    }
    drop(c);
    #[cfg(test)]
    if a == 3 {
        hook(&AFTER_COMMIT);
    }
    let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent) {
        return POISONED;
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
 pub static REFUSE_CREDIT_NONCE:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CONSUME:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_CONSUME:Hook=const{std::cell::RefCell::new(None)};
}

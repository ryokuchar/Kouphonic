//! GPL-3.0-only. Selected Packet-origin FrameSideData descriptor40 only.
//! Pointer tables, backing buffers and dictionaries remain separate admission gates.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const REQUEST: usize = 40;
pub const MIN_REQUEST: usize = 40;
pub const STABLE: usize = 2;
pub const PER_LINEAGE: usize = 2;
pub const ROWS: usize = 4;
pub const GRANT: usize = ROWS * REQUEST;
pub use crate::packet_properties::Row;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Payloads {
    pub rows: [Row; ROWS],
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
    pub replacement_reserves: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
    pub retirement_failed: bool,
    pub copy_reserves: u64,
}
impl Default for Payloads {
    fn default() -> Self {
        Self::ZERO
    }
}
impl Payloads {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; ROWS],
        creates: 0,
        frees: 0,
        pending_frees: 0,
        replacement_reserves: 0,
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
unsafe extern "C" {pub(crate) fn kp_frame_property_sizes_v1(out:*mut [u32;10])->i32;pub(crate) fn kp_frame_property_view_v1(out:*mut [u64;8])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[40,1,0,0,0,0,0,0,0,0];if unsafe{kp_frame_property_sizes_v1(&mut v)}!=0||v!=[40,1,40,64,4,16,272,2,2,160]{return Err(Fault::new(POISONED,"Frame descriptor layout v1"));}Ok(())}
fn bound(c: &Counts, g: u64, n: u64, parent: usize) -> bool {
    crate::packet_properties::bound(c, g, n, parent)
}
fn fail(c: &mut Counts, what: &'static str, cleanup: bool) -> u32 {
    let e = Fault::new(
        POISONED,
        match what {
            "shape" => "Frame descriptor shape invariant",
            "commit" => "Frame descriptor commit invariant",
            "rollback" => "Frame descriptor rollback invariant",
            "credit" => "Frame descriptor credit invariant",
            "panic" => "Frame descriptor callback panic",
            _ => "Frame descriptor original ticket invariant",
        },
    );
    c.faulted = true;
    if cleanup {
        c.frame_descriptor.retirement_failed = true;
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
    a: u32,
    p: usize,
    bytes: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, a, p, bytes)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent) {
                return POISONED;
            }
            fail(&mut c, "panic", matches!(a, 4 | 5 | 6 | 7))
        }
    }
}
fn row(c: &Counts, n: u64, parent: usize, a: u32, p: usize, bytes: usize) -> Option<usize> {
    c.frame_descriptor.rows.iter().position(|r| {
        r.nonce == n
            && r.parent == parent
            && r.ticket.counts.bytes == bytes
            && match a {
                3 | 4 | 7 => r.ticket.status == 1,
                5 => matches!(r.ticket.status, 1 | 2) && r.ticket.pointer == p,
                6 => r.ticket.status == 2 && r.ticket.pointer == p,
                _ => false,
            }
    })
}
fn process(l: &Ledger, g: u64, n: u64, parent: usize, raw: u32, p: usize, bytes: usize) -> u32 {
    let copy = false;
    let a = raw;
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent) {
            return POISONED;
        }
        if a==13{c.frame_descriptor.copy_reserves+=1;c.packet.primary.get_or_insert(Fault::new(LIMIT,"Frame descriptor registry grant"));return LIMIT;}
        if a == 8 {
            return c
                .frame_descriptor
                .rows
                .iter()
                .find(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 2
                        && r.ticket.pointer == p
                })
                .map_or(u32::MAX, |r| r.ticket.counts.bytes as u32);
        }
        if a == 10 {
            if c.faulted {
                if let Some(e) = c.packet.retirement {
                    c.packet.primary.get_or_insert(e);
                }
                return POISONED;
            }
            return 0;
        }
        if !matches!(a, 2 | 3 | 4 | 5 | 6 | 7)
            || !(MIN_REQUEST..=REQUEST).contains(&bytes)
            || (a == 2 && !copy && bytes != REQUEST)
        {
            return fail(&mut c, "shape", a >= 4);
        }
        if a != 2 && row(&c, n, parent, a, p, bytes).is_none() {
            return fail(&mut c, "ticket", a >= 4);
        }
    }
    #[cfg(test)]
    match a {
        4 => hook(&AFTER_NULL),
        5 => hook(&AFTER_PENDING_FREE),
        6 => hook(&AFTER_FREE),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = a == 6 && crate::s1a_verification::after_frame_descriptor_free(g);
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
        if !c.packet_properties.rows.iter().any(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2){return fail(&mut c,"ticket",false);}
        if p != 0
            && !c.frame_descriptor.rows.iter().any(|r| {
                r.nonce == n && r.parent == parent && r.ticket.status == 2 && r.ticket.pointer == p
            })
        {
            return fail(&mut c, "ticket", false);
        }
        #[cfg(test)]
        let refuse = REFUSE_RESERVE.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        let existing = c
            .frame_descriptor
            .rows
            .iter()
            .filter(|r| r.nonce == n && r.parent == parent && !r.ticket.counts.retired())
            .count();
        if refuse
            || existing >= PER_LINEAGE
            || (p == 0 && existing >= STABLE + usize::from(copy))
            || c.frame_descriptor
                .rows
                .iter()
                .any(|r| r.nonce == n && r.parent == parent && r.ticket.status == 1)
        {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Frame descriptor payload grant"));
            return LIMIT;
        }
        let Some(i) = c
            .frame_descriptor
            .rows
            .iter()
            .position(|r| r.ticket.counts.retired())
        else {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Frame descriptor payload grant"));
            return LIMIT;
        };
        c.frame_descriptor.rows[i] = Row {
            ticket: Ticket::reserve(bytes),
            nonce: n,
            parent,
        };
        if p != 0 {
            c.frame_descriptor.replacement_reserves += 1;
        }
        if copy {
            c.frame_descriptor.copy_reserves += 1;
        }
        let (b, count, _) = c.frame_descriptor.counts();
        c.frame_descriptor.peak_bytes = c.frame_descriptor.peak_bytes.max(b);
        c.frame_descriptor.peak_count = c.frame_descriptor.peak_count.max(count);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC);
        let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        return if bound(&c, g, n, parent) { 0 } else { POISONED };
    }
    let Some(i) = row(&c, n, parent, a, p, bytes) else {
        return fail(&mut c, "ticket", a >= 4);
    };
    match a {
        3 => {
            c.frame_descriptor.rows[i].ticket.pointer = p;
            #[cfg(test)]
            let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if p == 0 || refuse || c.faulted {
                return fail(&mut c, "commit", false);
            }
            c.frame_descriptor.rows[i].ticket.status = 2;
            c.frame_descriptor.rows[i].ticket.counts.pending = 0;
            c.frame_descriptor.creates += 1;
        }
        4 | 7 => {
            if a==7{c.frame_descriptor.replacement_reserves+=1;}
            #[cfg(test)]
            let refuse = REFUSE_ROLLBACK.with(|v| v.replace(false));
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.frame_descriptor.rows[i].ticket.status = 3;
                return fail(&mut c, "rollback", true);
            }
            c.frame_descriptor.rows[i] = Row::ZERO;
        }
        5 => {
            c.frame_descriptor.rows[i].ticket.status = 3;
            c.frame_descriptor.pending_frees += 1;
        }
        6 => {
            #[cfg(test)]
            let refuse = REFUSE_CREDIT.with(|v| v.replace(false))
                || REFUSE_CREDIT_NONCE.with(|v| {
                    if v.get() == n {
                        v.set(0);
                        true
                    } else {
                        false
                    }
                });
            #[cfg(not(test))]
            let refuse = false;
            c.frame_descriptor.frees += 1;
            if refuse || refused {
                c.frame_descriptor.rows[i].ticket.status = 3;
                return fail(&mut c, "credit", true);
            }
            c.frame_descriptor.rows[i] = Row::ZERO;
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
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT_NONCE:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}

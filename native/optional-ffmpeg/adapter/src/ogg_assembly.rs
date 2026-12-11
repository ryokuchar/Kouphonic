//! GPL-3.0-only. Original stream0 Ogg active/saved assembly buffers, not temporary readout or stream/state roots.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const MAX_REQUEST: usize = 8 * 1024 * 1024;
pub const COUNT: usize = 3;
pub const GRANT: usize = COUNT * MAX_REQUEST;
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Assembly {
    pub rows: [Row; COUNT],
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl Assembly {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; COUNT],
        creates: 0,
        frees: 0,
        pending_frees: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
    pub fn counts(self) -> (usize, usize, usize) {
        self.rows.iter().fold((0, 0, 0), |(b, c, p), r| {
            (
                b + r.ticket.counts.bytes,
                c + r.ticket.counts.count,
                p + r.ticket.counts.pending,
            )
        })
    }
    pub fn retired(self) -> bool {
        self.rows.iter().all(|r| r.ticket.counts.retired())
    }
}
unsafe extern "C" {
    fn kp_ogg_assembly_sizes_v1(out: *mut [u32; 8]) -> i32;
    #[cfg(any(test, feature = "backend-verification"))]
    pub fn kp_ogg_assembly_control_v1(
        f: *mut ffmpeg_sys_next::AVFormatContext,
        action: u32,
        out: *mut u32,
    ) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_ogg_assembly_sizes_v1(&mut v) } != 0
        || v != [32, 1, 65307, 64, MAX_REQUEST as u32, COUNT as u32, 40, 48]
    {
        return Err(Fault::new(POISONED, "Ogg assembly layout v1"));
    }
    Ok(())
}
fn current(c: &Counts, g: u64, n: u64, parent: usize) -> bool {
    c.generation == g
        && c.packet.current_nonce == n
        && c.packet
            .rows
            .iter()
            .any(|r| r.nonce == n && r.parent == parent && r.phase == 1)
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize, action: u32, p: usize, size: usize) -> bool {
    if c.generation != g {
        return false;
    }
    let active = current(c, g, n, parent);
    match action {
        2 => {
            active
                && (p == 0
                    || c.assembly.rows.iter().any(|r| {
                        r.nonce == n
                            && r.parent == parent
                            && r.ticket.status == 2
                            && r.ticket.pointer == p
                    }))
        }
        3 | 4 => {
            active
                || c.assembly.rows.iter().any(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 1
                        && r.ticket.counts.bytes == size
                })
        }
        5 => {
            active
                || c.assembly.rows.iter().any(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 1
                        && r.ticket.pointer == p
                        && r.ticket.counts.bytes == size
                })
        }
        6 | 7 => {
            active
                || c.assembly.rows.iter().any(|r| {
                    r.nonce == n
                        && r.parent == parent
                        && r.ticket.status == 2
                        && r.ticket.pointer == p
                        && r.ticket.counts.bytes == size
                })
        }
        _ => active,
    }
}
fn fail(c: &mut Counts, message: &'static str, cleanup: bool) -> u32 {
    c.faulted = true;
    let e = Fault::new(POISONED, message);
    if cleanup {
        c.packet.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.packet.primary.get_or_insert(e);
    }
    POISONED
}
fn cleanup(action: u32) -> bool {
    action >= 4 && action != 7
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    g: u64,
    n: u64,
    parent: usize,
    _site: u32,
    action: u32,
    p: usize,
    size: usize,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, action, p, size)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent, action, p, size) {
                return POISONED;
            }
            fail(&mut c, "Ogg assembly callback panic", cleanup(action))
        }
    }
}
fn process(l: &Ledger, g: u64, n: u64, parent: usize, action: u32, p: usize, size: usize) -> u32 {
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, action, p, size) {
            return POISONED;
        }
        if action != 2 && !(size >= 64 && size <= MAX_REQUEST) {
            return fail(&mut c, "Ogg assembly request invariant", cleanup(action));
        }
        if matches!(action, 4 | 5 | 6 | 7)
            && !c.assembly.rows.iter().any(|r| {
                r.nonce == n
                    && r.parent == parent
                    && r.ticket.counts.bytes == size
                    && match action {
                        4 => r.ticket.status == 1,
                        5 => r.ticket.status == 1 && r.ticket.pointer == p,
                        _ => r.ticket.status == 2 && r.ticket.pointer == p,
                    }
            })
        {
            return fail(&mut c, "Ogg assembly original ticket", cleanup(action));
        }
    }
    #[cfg(test)]
    match action {
        3 => hook(&BEFORE_COMMIT),
        4 => hook(&AFTER_NULL),
        5 => hook(&AFTER_PENDING_FREE),
        6 => hook(&AFTER_FREE),
        7 => hook(&AFTER_OLD_FREE),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = action == 6 && crate::s1a_verification::after_ogg_assembly_free(g);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, action, p, size) {
        return POISONED;
    }
    if action == 2 {
        if c.faulted {
            return POISONED;
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE);
        #[cfg(not(test))]
        let refuse = false;
        let Some(i) = c
            .assembly
            .rows
            .iter()
            .position(|r| r.ticket.counts.retired())
        else {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Ogg assembly grant"));
            return LIMIT;
        };
        if refuse
            || size < 64
            || size > MAX_REQUEST
            || c.assembly
                .counts()
                .0
                .checked_add(size)
                .is_none_or(|v| v > GRANT)
        {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Ogg assembly grant"));
            return LIMIT;
        }
        c.assembly.rows[i] = Row {
            ticket: Ticket::reserve(size),
            nonce: n,
            parent,
        };
        let a = c.assembly.counts();
        c.assembly.peak_bytes = c.assembly.peak_bytes.max(a.0);
        c.assembly.peak_count = c.assembly.peak_count.max(a.1);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC);
        return 0;
    }
    let Some(i) = c.assembly.rows.iter().position(|r| {
        r.nonce == n
            && r.parent == parent
            && r.ticket.counts.bytes == size
            && if matches!(action, 3 | 4) {
                r.ticket.status == 1
            } else {
                r.ticket.pointer == p && r.ticket.status != 0
            }
    }) else {
        return fail(&mut c, "Ogg assembly original ticket", cleanup(action));
    };
    match action {
        3 => {
            if p == 0 {
                return fail(&mut c, "Ogg assembly commit pointer", false);
            }
            c.assembly.rows[i].ticket.pointer = p;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "Ogg assembly commit invariant", false);
            }
            c.assembly.rows[i].ticket.status = 2;
            c.assembly.rows[i].ticket.counts.pending = 0;
            c.assembly.creates += 1;
        }
        4 => {
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.assembly.rows[i].ticket.status = 3;
                return fail(&mut c, "Ogg assembly rollback invariant", true);
            }
            c.assembly.rows[i] = Row::ZERO;
        }
        5 => {
            c.assembly.rows[i].ticket.status = 3;
            c.assembly.pending_frees += 1;
        }
        6 | 7 => {
            #[cfg(test)]
            let refuse = if action == 7 {
                take(&REFUSE_OLD_CREDIT)
            } else {
                take(&REFUSE_CREDIT)
            };
            #[cfg(not(test))]
            let refuse = false;
            c.assembly.frees += 1;
            if refuse || refused {
                c.assembly.rows[i].ticket.status = 3;
                return fail(&mut c, "Ogg assembly credit invariant", cleanup(action));
            }
            c.assembly.rows[i] = Row::ZERO;
        }
        _ => return fail(&mut c, "Ogg assembly action", cleanup(action)),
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
fn take(h: &'static std::thread::LocalKey<std::cell::Cell<bool>>) -> bool {
    h.with(|v| v.replace(false))
}
#[cfg(test)]
std::thread_local! {
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_OLD_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static BEFORE_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_OLD_FREE:Hook=const{std::cell::RefCell::new(None)};
}

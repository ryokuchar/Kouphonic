//! GPL-3.0-only. Original Ogg root, stream0 Opus parser state and serial temporary page readout and original OpusHead backing.
use crate::{
    backing::{Counts, Ledger},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const ROOT: usize = 40;
pub const PRIVATE: usize = 16;
pub const READOUT:usize=255*255;
pub const EXTRADATA:usize=255*255+64;
pub const GRANT: usize = ROOT + PRIVATE + READOUT + EXTRADATA;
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
pub struct Counters {
    pub creates: u64,
    pub frees: u64,
    pub pending_frees: u64,
}
impl Counters {
    pub const ZERO: Self = Self {
        creates: 0,
        frees: 0,
        pending_frees: 0,
    };
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    pub rows: [Row; 4],
    pub counters: [Counters; 4],
}
impl Controls {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; 4],
        counters: [Counters::ZERO; 4],
    };
    pub fn retired(self) -> bool {
        self.rows.iter().all(|r| r.ticket.counts.retired())
    }
    pub fn counts(self, site: u32) -> (usize, usize, usize) {
        let t = self.rows[index(site)].ticket;
        (t.counts.bytes, t.counts.count, t.counts.pending)
    }
}
fn index(site:u32)->usize{if site==28{3}else{(site-23)as usize}}
fn shape(site:u32,bytes:usize)->bool{if site==28{(64..=EXTRADATA).contains(&bytes)}else if site==25{bytes<=READOUT}else{bytes==if site==23{ROOT}else{PRIVATE}}}
unsafe extern "C" {
    fn kp_ogg_extradata_sizes_v1(out:*mut [u32;8])->i32;
    fn kp_ogg_controls_sizes_v1(out: *mut [u32; 8]) -> i32;
    fn kp_ogg_readout_sizes_v1(out: *mut [u32; 8]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_ogg_controls_sizes_v1(&mut v) } != 0 || v != [32, 1, 40, 16, 1, 1, 40, 48] {
        return Err(Fault::new(POISONED, "Ogg controls layout v1"));
    }
    let mut v=[32,1,0,0,0,0,0,0];
    if unsafe{kp_ogg_readout_sizes_v1(&mut v)}!=0 || v!=[32,1,65025,1,0,0,40,48]{return Err(Fault::new(POISONED,"Ogg readout layout v1"));}
    let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_ogg_extradata_sizes_v1(&mut v)}!=0||v!=[32,1,65025,64,65089,1,40,48]{return Err(Fault::new(POISONED,"Ogg original extradata layout v1"));}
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
fn bound(
    c: &Counts,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    p: usize,
    bytes: usize,
) -> bool {
    if c.generation != g || !matches!(site, 23 | 24 | 25 | 28) || (action==7 && site!=25) || (action==9 && site!=28) || (site==28 && !current(c,g,n,parent)) {
        return false;
    }
    let t = c.ogg_controls.rows[index(site)];
    let active = current(c, g, n, parent);
    match action {
        2 => active,
        3 | 4 => {
            active
                || (t.nonce == n
                    && t.parent == parent
                    && t.ticket.status == 1
                    && t.ticket.counts.bytes == bytes)
        }
        5 => {
            active
                || (t.nonce == n
                    && t.parent == parent
                    && t.ticket.status == 1
                    && t.ticket.pointer == p
                    && t.ticket.counts.bytes == bytes)
        }
        6 | 7 | 8 | 9 => {
            active
                || (t.nonce == n
                    && t.parent == parent
                    && t.ticket.status == 2
                    && t.ticket.pointer == p
                    && t.ticket.counts.bytes == bytes)
        }
        _ => active,
    }
}
fn fail(c: &mut Counts, site: u32, what: &'static str, cleanup: bool) -> u32 {
    c.faulted = true;
    let message = match (site, what) {
        (28,"panic")=>"Ogg original extradata callback panic",
        (28,"commit")=>"Ogg original extradata commit invariant",
        (28,"rollback")=>"Ogg original extradata rollback invariant",
        (28,"credit")=>"Ogg original extradata credit invariant",
        (23, "panic") => "Ogg root callback panic",
        (25,"panic")=>"Ogg readout callback panic",
        (25,"commit")=>"Ogg readout commit invariant",
        (25,"rollback")=>"Ogg readout rollback invariant",
        (25,"credit")=>"Ogg readout credit invariant",
        (24, "panic") => "Ogg private callback panic",
        (23, "commit") => "Ogg root commit invariant",
        (24, "commit") => "Ogg private commit invariant",
        (23, "rollback") => "Ogg root rollback invariant",
        (24, "rollback") => "Ogg private rollback invariant",
        (23, "credit") => "Ogg root credit invariant",
        (24, "credit") => "Ogg private credit invariant",
        _ => "Ogg control original ticket",
    };
    let e = Fault::new(POISONED, message);
    if cleanup {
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
            if !bound(&c, g, n, parent, site, action, p, bytes) {
                return POISONED;
            }
            fail(&mut c, site, "panic", action >= 4)
        }
    }
}
fn process(
    l: &Ledger,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    p: usize,
    bytes: usize,
) -> u32 {
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, site, action, p, bytes) {
            return POISONED;
        }
        let r = c.ogg_controls.rows[index(site)];
        let shape = shape(site,bytes);
        // Membership query is read-only for unbound/native foreign private allocations.
        if action == 8 {
            return if r.nonce == n
                && r.parent == parent
                && r.ticket.status == 2
                && r.ticket.pointer == p
                && r.ticket.counts.bytes == bytes
                && shape
            {
                0
            } else {
                LIMIT
            };
        }
        if action != 2 && !shape {
            return fail(&mut c, site, "ticket", action >= 4);
        }
        if matches!(action, 4 | 5 | 6 | 7 | 9)
            && !(r.nonce == n
                && r.parent == parent
                && r.ticket.counts.bytes == bytes
                && match action {
                    4 => r.ticket.status == 1,
                    5 => (r.ticket.status == 1 || r.ticket.status==2 && c.faulted) && r.ticket.pointer == p,
                    _ => r.ticket.status == 2 && r.ticket.pointer == p,
                })
        {
            return fail(&mut c, site, "ticket", true);
        }
    }
    #[cfg(test)]
    match action {
        4 => hook(&AFTER_NULL, site),
        5 => hook(&AFTER_PENDING_FREE, site),
        6 | 7 | 9 => hook(&AFTER_FREE, site),
        _ => {}
    }
    #[cfg(feature = "backend-verification")]
    let refused = matches!(action,6|7|9) && crate::s1a_verification::after_ogg_control_free(g, site);
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, action, p, bytes) {
        return POISONED;
    }
    let i = index(site);
    if action == 2 {
        if c.faulted {
            return POISONED;
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || !shape(site,bytes)
            || !c.ogg_controls.rows[i].ticket.counts.retired()
        {
            c.packet
                .primary
                .get_or_insert(Fault::new(LIMIT, "Ogg controls grant"));
            return LIMIT;
        }
        c.ogg_controls.rows[i] = Row {
            ticket: Ticket::reserve(bytes),
            nonce: n,
            parent,
        };
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    let r = c.ogg_controls.rows[i];
    if r.nonce != n || r.parent != parent || r.ticket.counts.bytes != bytes {
        return fail(&mut c, site, "ticket", action >= 4);
    }
    match action {
        3 => {
            if r.ticket.status != 1 || p == 0 {
                return fail(&mut c, site, "ticket", false);
            }
            c.ogg_controls.rows[i].ticket.pointer = p;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, site, "commit", false);
            }
            c.ogg_controls.rows[i].ticket.status = 2;
            c.ogg_controls.rows[i].ticket.counts.pending = 0;
            c.ogg_controls.counters[i].creates += 1;
        }
        4 => {
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                c.ogg_controls.rows[i].ticket.status = 3;
                return fail(&mut c, site, "rollback", true);
            }
            c.ogg_controls.rows[i] = Row::ZERO;
        }
        5 => {
            c.ogg_controls.rows[i].ticket.status = 3;
            c.ogg_controls.counters[i].pending_frees += 1;
        }
        6 | 7 | 9 => {
            #[cfg(test)]
            let refuse = take(&REFUSE_CREDIT, site);
            #[cfg(not(test))]
            let refuse = false;
            c.ogg_controls.counters[i].frees += 1;
            if refuse || refused {
                c.ogg_controls.rows[i].ticket.status = 3;
                // Action7 retires after a prior propagated native work error.
                // Only action6 can originate this primary open-work refusal.
                if site==28 && action==9 {c.packet.primary.get_or_insert(Fault::new(POISONED,"Ogg original extradata credit invariant"));}
                if site==25 && action==6 {c.packet.primary.get_or_insert(Fault::new(POISONED,"Ogg readout credit invariant"));}
                return fail(&mut c, site, "credit", true);
            }
            c.ogg_controls.rows[i] = Row::ZERO;
        }
        _ => return fail(&mut c, site, "ticket", action >= 4),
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
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
}

//! GPL-3.0-only. Original format-instance Ogg Opus Packet payload/Buffer/Ref ownership.
use crate::{
    backing::{Counts, Ledger, Owner},
    decode::Fault,
    opus_pool::Ticket,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const MAX_PAYLOAD: usize = 4 * 1024 * 1024;
pub const MAX_REQUEST: usize = MAX_PAYLOAD + 64;
pub const MAX_SUCCESSOR: usize = MAX_REQUEST + MAX_REQUEST / 16;
pub const ROWS: usize = 9;
pub const GRANT: usize = 2 * ROWS * (MAX_SUCCESSOR + 88 + 64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub nonce: u64,
    pub parent: usize,
    pub phase: u32,
    pub data: [Ticket; ROWS],
    pub data_sites: [u32; ROWS],
    pub buffers: [Ticket; ROWS],
    pub refs: [Ticket; ROWS],
}
impl Row {
    fn tickets(&self, site: u32) -> &[Ticket] {
        match site {
            16 | 19 => &self.data,
            17 => &self.buffers,
            _ => &self.refs,
        }
    }
    fn kind(&self, site: u32, j: usize) -> bool {
        !matches!(site, 16 | 19) || self.data_sites[j] == site
    }

    pub const ZERO: Self = Self {
        nonce: 0,
        parent: 0,
        phase: 0,
        data: [Ticket::ZERO; ROWS],
        data_sites: [0; ROWS],
        buffers: [Ticket::ZERO; ROWS],
        refs: [Ticket::ZERO; ROWS],
    };
    pub fn retired(self) -> bool {
        self.phase == 0
            && self
                .data
                .iter()
                .chain(self.buffers.iter())
                .chain(self.refs.iter())
                .all(|t| t.counts.retired())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packets {
    pub rows: [Row; 2],
    pub next_nonce: u64,
    pub current_nonce: u64,
    pub primary: Option<Fault>,
    pub retirement: Option<Fault>,
    pub data_creates: u64,
    pub data_frees: u64,
    pub buffer_creates: u64,
    pub buffer_frees: u64,
    pub ref_creates: u64,
    pub ref_frees: u64,
    pub pending_frees: u64,
    pub bindings: u64,
    pub parents: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl Default for Packets {
    fn default() -> Self {
        Self::ZERO
    }
}
impl Packets {
    pub const ZERO: Self = Self {
        rows: [Row::ZERO; 2],
        next_nonce: 0,
        current_nonce: 0,
        primary: None,
        retirement: None,
        data_creates: 0,
        data_frees: 0,
        buffer_creates: 0,
        buffer_frees: 0,
        ref_creates: 0,
        ref_frees: 0,
        pending_frees: 0,
        bindings: 0,
        parents: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
    pub fn retired(self) -> bool {
        self.current_nonce == 0 && self.rows.iter().all(|r| r.retired())
    }
    pub fn counts(self, site: u32) -> (usize, usize, usize) {
        self.rows
            .iter()
            .flat_map(|r| {
                r.tickets(site)
                    .iter()
                    .enumerate()
                    .filter(move |(j, _)| r.kind(site, *j))
                    .map(|(_, t)| t)
            })
            .fold((0, 0, 0), |(b, c, p), t| {
                (b + t.counts.bytes, c + t.counts.count, p + t.counts.pending)
            })
    }
    pub fn data_counts(self) -> (usize, usize, usize) {
        let a = self.counts(16);
        let b = self.counts(19);
        (a.0 + b.0, a.1 + b.1, a.2 + b.2)
    }
    pub fn all_counts(self) -> (usize, usize, usize) {
        let a = self.data_counts();
        let b = self.counts(17);
        let c = self.counts(18);
        (a.0 + b.0 + c.0, a.1 + b.1 + c.1, a.2 + b.2 + c.2)
    }
}
#[repr(C)]
pub struct Input {
    pub size: u32,
    pub version: u32,
    pub event: Option<crate::common_root::Event>,
    pub ledger: *mut c_void,
    pub generation: u64,
    pub nonce: u64,
    pub parent: usize,
}
unsafe extern "C" {
    fn kp_avformat_bind_packet_owner_v1(
        f: *mut ffmpeg_sys_next::AVFormatContext,
        input: *const Input,
    ) -> i32;
    fn kp_avformat_packet_sizes_v1(out: *mut [u32; 8]) -> i32;
    fn kp_av_buffer_packet_successor_sizes_v1(out: *mut [u32; 8]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_avformat_packet_sizes_v1(&mut v) } != 0
        || v != [32, 1, 632, 584, 40, 544, 48, 64]
        || size_of::<Input>() != 48
    {
        return Err(Fault::new(POISONED, "Packet native format layout v1"));
    }
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_av_buffer_packet_successor_sizes_v1(&mut v) } != 0
        || v != [
            32,
            1,
            88,
            64,
            MAX_REQUEST as u32,
            MAX_SUCCESSOR as u32,
            ROWS as u32,
            8,
        ]
    {
        return Err(Fault::new(POISONED, "Packet successor layout v1"));
    }
    Ok(())
}
fn fail(c: &mut Counts, msg: &'static str, cleanup: bool) -> u32 {
    let e = Fault::new(POISONED, msg);
    c.faulted = true;
    if cleanup {
        c.packet.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.packet.primary.get_or_insert(e);
    }
    POISONED
}
pub fn fault(c: &Counts) -> Option<Fault> {
    c.packet.primary.or(c.packet.retirement)
}
pub fn bind(o: Owner, parent: *mut ffmpeg_sys_next::AVFormatContext) -> Result<u64, Fault> {
    sizes()?;
    let n = {
        let mut c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation != o.generation {
            return Err(Fault::new(POISONED, "Packet bind generation"));
        }
        if c.faulted
            || c.packet.current_nonce != 0
            || c.format.bytes != 632
            || c.format.pending != 0
            || parent.is_null()
        {
            return Err(Fault::new(POISONED, "Packet format binding"));
        }
        let Some(i) = c.packet.rows.iter().position(|r| r.retired() && c.packet_properties.nonce_retired(r.nonce) && c.packet_skip.nonce_retired(r.nonce) && c.frame_descriptor.nonce_retired(r.nonce) && c.frame_array.nonce_retired(r.nonce) && c.frame_backing.nonce_retired(r.nonce)) else {
            return Err(Fault::new(LIMIT, "Packet format overlap grant"));
        };
        let n = c
            .packet
            .next_nonce
            .checked_add(1)
            .filter(|n| *n != 0)
            .ok_or(Fault::new(POISONED, "Packet nonce exhausted"))?;
        c.packet.next_nonce = n;
        c.packet.current_nonce = n;
        c.packet.rows[i] = Row {
            nonce: n,
            parent: parent as usize,
            phase: 1,
            ..Row::ZERO
        };
        c.packet.bindings += 1;
        n
    };
    let input = Input {
        size: 48,
        version: 1,
        event: Some(event),
        ledger: (o.ledger as *const Ledger).cast_mut().cast(),
        generation: o.generation,
        nonce: n,
        parent: parent as usize,
    };
    if unsafe { kp_avformat_bind_packet_owner_v1(parent, &input) } < 0 {
        let mut c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation == o.generation && c.packet.current_nonce == n {
            if let Some(r) = c.packet.rows.iter_mut().find(|r| r.nonce == n) {
                r.phase = 0;
            }
            c.packet.current_nonce = 0;
            fail(&mut c, "Packet native format binding", false);
        }
        return Err(Fault::new(POISONED, "Packet native format binding"));
    }
    Ok(n)
}
pub fn parent_freed(o: Owner, n: u64) -> Result<(), Fault> {
    if n == 0 {
        return Ok(());
    }
    let mut c = o.ledger.0.lock().unwrap_or_else(|e| e.into_inner());
    if c.generation != o.generation || c.packet.current_nonce != n {
        return Err(Fault::new(POISONED, "Packet parent identity"));
    }
    let Some(r) = c
        .packet
        .rows
        .iter_mut()
        .find(|r| r.nonce == n && r.phase == 1)
    else {
        return Err(Fault::new(POISONED, "Packet parent binding"));
    };
    r.phase = 0;
    c.packet.current_nonce = 0;
    c.packet.parents += 1;
    if let Some(e) = c.packet.retirement {
        return Err(e);
    }
    Ok(())
}
fn bound(
    c: &Counts,
    g: u64,
    n: u64,
    parent: usize,
    site: u32,
    action: u32,
    pointer: usize,
    bytes: usize,
) -> bool {
    if c.generation != g {
        return false;
    }
    let Some(r) = c
        .packet
        .rows
        .iter()
        .find(|r| r.nonce == n && r.parent == parent && !r.retired())
    else {
        return false;
    };
    let current = r.phase == 1 && c.packet.current_nonce == n;
    if !matches!(site, 16 | 17 | 18 | 19 | 21) {
        return current;
    }
    let rows = r.tickets(site);
    match action {
        2 => match site {
            16 => current,
            17 => r.data.iter().any(|t| t.status == 2 && t.pointer == pointer),
            18 | 19 | 21 => r
                .buffers
                .iter()
                .any(|t| t.status == 2 && t.pointer == pointer),
            _ => false,
        },
        3 | 4 => {
            current
                || rows
                    .iter()
                    .enumerate()
                    .any(|(j, t)| r.kind(site, j) && t.status == 1 && t.counts.bytes == bytes)
        }
        5 => {
            current
                || rows.iter().enumerate().any(|(j, t)| {
                    r.kind(site, j)
                        && t.status == 1
                        && t.pointer == pointer
                        && t.counts.bytes == bytes
                })
        }
        6 => {
            current
                || rows.iter().enumerate().any(|(j, t)| {
                    r.kind(site, j)
                        && t.status == 2
                        && t.pointer == pointer
                        && t.counts.bytes == bytes
                })
        }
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
    if matches!(site,33|34|35){return unsafe{crate::frame_backing::event(raw,g,n,parent,site,action,pointer,bytes)};}
    if site==32{return unsafe{crate::frame_array::event(raw,g,n,parent,action,pointer,bytes)};}
    if site==31{return unsafe{crate::frame_descriptor::event(raw,g,n,parent,action,pointer,bytes)};}
    if site==30{return unsafe{crate::packet_skip::event(raw,g,n,parent,action,pointer,bytes)};}
    if site==29{return unsafe{crate::packet_properties::event(raw,g,n,parent,action,pointer,bytes)};}
    if matches!(site,26|27){return unsafe{crate::ogg_structures::event(raw,g,n,parent,site,action,pointer,bytes)};}
    if matches!(site,23|24|25|28){return unsafe{crate::ogg_controls::event(raw,g,n,parent,site,action,pointer,bytes)};}
    if site==22{return unsafe{crate::ogg_assembly::event(raw,g,n,parent,site,action,pointer,bytes)};}
    if raw.is_null() {
        return POISONED;
    }
    let l = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(l, g, n, parent, site, action, pointer, bytes)
    })) {
        Ok(v) => v,
        Err(_) => {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if !bound(&c, g, n, parent, site, action, pointer, bytes) {
                return POISONED;
            }
            fail(&mut c, "Packet callback panic", action >= 4)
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
    pointer: usize,
    bytes: usize,
) -> u32 {
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, site, action, pointer, bytes) {
            return POISONED;
        }
        if !matches!(site, 16 | 17 | 18 | 19 | 21) {
            return fail(&mut c, "Packet site", action >= 4);
        }
        if action != 2
            && !(match site {
                16 => bytes >= 64 && bytes <= MAX_REQUEST,
                19 => bytes >= 64 && bytes <= MAX_SUCCESSOR,
                17 => bytes == 88,
                _ => bytes == 64,
            })
        {
            return fail(&mut c, "Packet request invariant", action >= 4);
        }
        if matches!(action, 4 | 5 | 6) {
            let r = c
                .packet
                .rows
                .iter()
                .find(|r| r.nonce == n && r.parent == parent && !r.retired())
                .unwrap();
            let ts = match site {
                16 | 19 => &r.data[..],
                17 => &r.buffers[..],
                _ => &r.refs[..],
            };
            let valid = ts.iter().enumerate().any(|(j, t)| {
                r.kind(site, j)
                    && t.counts.bytes == bytes
                    && match action {
                        4 => t.status == 1,
                        5 => t.status == 1 && t.pointer == pointer,
                        6 => t.status == 2 && t.pointer == pointer,
                        _ => false,
                    }
            });
            if !valid {
                return fail(&mut c, "Packet original cleanup ticket", true);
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
    let refused = action == 6
        && ((site == 16 && crate::s1a_verification::after_packet_free(g))
            || (site == 19 && crate::s1a_verification::after_packet_successor_free(g)));
    #[cfg(not(feature = "backend-verification"))]
    let refused = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, action, pointer, bytes) {
        return POISONED;
    }
    let Some(i) = c
        .packet
        .rows
        .iter()
        .position(|r| r.nonce == n && r.parent == parent && !r.retired())
    else {
        return POISONED;
    };
    let r = c.packet.rows[i];
    let rows = match site {
        16 | 19 => &r.data[..],
        17 => &r.buffers[..],
        _ => &r.refs[..],
    };
    let limit = rows.len();
    let j = (if action == 2 {
        rows.iter().position(|t| t.counts.retired())
    } else if action == 3 || action == 4 {
        rows.iter()
            .enumerate()
            .position(|(j, t)| r.kind(site, j) && t.status == 1 && t.counts.bytes == bytes)
    } else {
        rows.iter().enumerate().position(|(j, t)| {
            r.kind(site, j) && t.pointer == pointer && t.counts.bytes == bytes && t.status != 0
        })
    })
    .unwrap_or(limit);
    if action == 2 {
        if c.faulted {
            if c.packet_properties.retirement_failed || c.packet_skip.retirement_failed || c.frame_descriptor.retirement_failed || c.frame_array.retirement_failed || c.frame_backing.retirement_failed {if let Some(e)=c.packet.retirement{c.packet.primary.get_or_insert(e);}}
            return POISONED;
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        let valid = match site {
            16 => bytes >= 64 && bytes <= MAX_REQUEST,
            19 => bytes >= 64 && bytes <= MAX_SUCCESSOR,
            17 => bytes == 88,
            _ => bytes == 64,
        };
        if refuse
            || !valid
            || (site == 16
                && r.data
                    .iter()
                    .enumerate()
                    .filter(|(j, t)| r.kind(16, *j) && !t.counts.retired())
                    .count()
                    >= 2)
            || (site == 18 && r.refs.iter().filter(|t| !t.counts.retired()).count() >= 8)
            || j >= limit
            || c.packet
                .all_counts()
                .0
                .checked_add(bytes)
                .is_none_or(|b| b > GRANT)
        {
            c.packet.primary.get_or_insert(Fault::new(
                LIMIT,
                if (site == 16 && bytes > MAX_REQUEST) || (site == 19 && bytes > MAX_SUCCESSOR) {
                    "Packet limit"
                } else {
                    "Packet allocation grant"
                },
            ));
            return LIMIT;
        }
        let ts = match site {
            16 | 19 => &mut c.packet.rows[i].data[..],
            17 => &mut c.packet.rows[i].buffers[..],
            _ => &mut c.packet.rows[i].refs[..],
        };
        ts[j] = Ticket::reserve(bytes);
        if matches!(site, 16 | 19) {
            c.packet.rows[i].data_sites[j] = site;
        }
        c.packet.peak_bytes = c.packet.peak_bytes.max(c.packet.data_counts().0);
        c.packet.peak_count = c.packet.peak_count.max(c.packet.data_counts().1);
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    if j >= limit {
        return fail(&mut c, "Packet original ticket", action >= 4);
    }
    let t = match site {
        16 | 19 => &mut c.packet.rows[i].data[j],
        17 => &mut c.packet.rows[i].buffers[j],
        _ => &mut c.packet.rows[i].refs[j],
    };
    match action {
        3 => {
            if t.status != 1 || pointer == 0 {
                return fail(&mut c, "Packet commit ticket", false);
            }
            t.pointer = pointer;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "Packet commit invariant", false);
            }
            let t = match site {
                16 | 19 => &mut c.packet.rows[i].data[j],
                17 => &mut c.packet.rows[i].buffers[j],
                _ => &mut c.packet.rows[i].refs[j],
            };
            t.status = 2;
            t.counts.pending = 0;
            match site {
                16 | 19 => c.packet.data_creates += 1,
                17 => c.packet.buffer_creates += 1,
                _ => c.packet.ref_creates += 1,
            }
        }
        4 => {
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                t.status = 3;
                return fail(&mut c, "Packet rollback invariant", true);
            }
            *t = Ticket::ZERO;
        }
        5 => {
            t.status = 3;
            c.packet.pending_frees += 1;
        }
        6 => {
            #[cfg(test)]
            let refuse = REFUSE_CREDIT.with(|h| {
                if h.get() == site && REFUSE_CREDIT_NONCE.with(|n0| n0.get() == 0 || n0.get() == n)
                {
                    h.set(0);
                    REFUSE_CREDIT_NONCE.with(|n0| n0.set(0));
                    true
                } else {
                    false
                }
            });
            #[cfg(not(test))]
            let refuse = false;
            match site {
                16 | 19 => c.packet.data_frees += 1,
                17 => c.packet.buffer_frees += 1,
                _ => c.packet.ref_frees += 1,
            }
            let t = match site {
                16 | 19 => &mut c.packet.rows[i].data[j],
                17 => &mut c.packet.rows[i].buffers[j],
                _ => &mut c.packet.rows[i].refs[j],
            };
            if refuse || refused {
                t.status = 3;
                return fail(&mut c, "Packet credit invariant", true);
            }
            *t = Ticket::ZERO;
        }
        _ => return fail(&mut c, "Packet action", action >= 4),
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
    h.with(|h| {
        if h.get() == site {
            h.set(0);
            true
        } else {
            false
        }
    })
}
#[cfg(test)]
std::thread_local! {
    pub static FORCE_SUCCESSOR:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    pub static FORCE_SEEN:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_CREDIT_NONCE:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
}

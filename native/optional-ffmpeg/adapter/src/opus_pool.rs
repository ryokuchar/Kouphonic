//! GPL-3.0-only. Selected libopus packed Float32 pool data and private owner.
//! Generic pool roots/entries use pool_controls; FramePool/ref/property owners remain separate.
use crate::{
    backing::{Counts, Ledger},
    codec_root::CodecCounts,
    decode::Fault,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const OWNER_BYTES: usize = 48;
pub const MAX_DATA: usize = 5760 * 8 * 4;
pub const GRANT: usize = 2 * (OWNER_BYTES + 2 * MAX_DATA);
unsafe extern "C" {
    fn kp_libopus_pool_sizes_v1(out: *mut [u32; 4]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    crate::cow::sizes()?;
    crate::buffer_refs::sizes()?;
    crate::frame_pool::sizes()?;
    crate::pool_controls::sizes()?;
    let mut out = [16, 1, 0, 0];
    if unsafe { kp_libopus_pool_sizes_v1(&mut out) } != 0 || out != [16, 1, 48, 184320] {
        return Err(Fault::new(POISONED, "Opus pool native layout v1"));
    }
    Ok(())
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub counts: CodecCounts,
    pub pointer: usize,
    pub status: u32,
}
impl Ticket {
    pub(super) const ZERO: Self = Self {
        counts: CodecCounts::ZERO,
        pointer: 0,
        status: 0,
    };
    pub(super) fn reserve(bytes: usize) -> Self {
        Self {
            counts: CodecCounts {
                bytes,
                count: 1,
                pending: 1,
                peak_bytes: bytes,
                peak_count: 1,
            },
            pointer: 0,
            status: 1,
        }
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Pool {
    pub nonce: u64,
    pub parent: usize,
    pub shape: usize,
    pub owner: Ticket,
    pub data: [Ticket; 2],
    pub root: Ticket,
    pub entries: [Ticket; 2],
    pub buffers:[Ticket;5],pub refs:[Ticket;5],pub cow:[Ticket;5],
}
impl Pool {
    const ZERO: Self = Self {
        nonce: 0,
        parent: 0,
        shape: 0,
        owner: Ticket::ZERO,
        data: [Ticket::ZERO; 2],
        root: Ticket::ZERO,entries:[Ticket::ZERO;2],buffers:[Ticket::ZERO;5],refs:[Ticket::ZERO;5],cow:[Ticket::ZERO;5],
    };
    pub(super) fn retired(self) -> bool {
        self.owner.counts.retired() && self.data.iter().all(|t| t.counts.retired()) && self.root.counts.retired() && self.entries.iter().all(|t|t.counts.retired()) && self.buffers.iter().chain(self.refs.iter()).chain(self.cow.iter()).all(|t|t.counts.retired())
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Pools {
    pub pools: [Pool; 2],
    pub primary: Option<Fault>,
    pub retirement: Option<Fault>,
    pub creates: u64,
    pub frees: u64,
    pub owner_creates: u64,
    pub owner_frees: u64,
    pub pending_frees: u64,
    pub root_creates:u64,pub root_frees:u64,pub entry_creates:u64,pub entry_frees:u64,
    pub buffer_creates:u64,pub buffer_frees:u64,pub ref_creates:u64,pub ref_frees:u64,
    pub cow_creates:u64,pub cow_frees:u64,pub cow_pending_frees:u64,pub cow_peak_bytes:u64,
    pub peak_bytes: usize,
    pub peak_data_count: usize,
    pub peak_owner_count: usize,
}
impl Pools {
    pub const ZERO: Self = Self {
        pools: [Pool::ZERO; 2],
        primary: None,
        retirement: None,
        creates: 0,
        frees: 0,
        owner_creates: 0,
        owner_frees: 0,
        pending_frees: 0,
        root_creates:0,root_frees:0,entry_creates:0,entry_frees:0,buffer_creates:0,buffer_frees:0,ref_creates:0,ref_frees:0,cow_creates:0,cow_frees:0,cow_pending_frees:0,cow_peak_bytes:0,
        peak_bytes: 0,
        peak_data_count: 0,
        peak_owner_count: 0,
    };
    pub fn retired(self) -> bool {
        self.all_counts() == (0, 0, 0) && self.reference_counts()==(0,0,0) && self.cow_counts()==(0,0,0)
    }
    // Preserved data/opaque-owner view; controls_counts/all_counts are disjoint joined views.
    pub fn counts(self) -> (usize, usize, usize) {
        self.pools
            .iter()
            .flat_map(|p| std::iter::once(&p.owner).chain(p.data.iter()))
            .fold((0, 0, 0), |(b, c, p), t| {
                (b + t.counts.bytes, c + t.counts.count, p + t.counts.pending)
            })
    }
    pub fn cow_counts(self)->(usize,usize,usize){self.pools.iter().flat_map(|p|p.cow.iter()).fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}
    pub fn reference_counts(self)->(usize,usize,usize){self.pools.iter().flat_map(|p|p.buffers.iter().chain(p.refs.iter())).fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}
    // Preserve pre-reference scalar-prefix views; retirement also joins reference_counts.
    pub fn controls_counts(self)->(usize,usize,usize){self.pools.iter().flat_map(|p|std::iter::once(&p.root).chain(p.entries.iter())).fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}
    pub fn all_counts(self)->(usize,usize,usize){let a=self.counts();let b=self.controls_counts();(a.0+b.0,a.1+b.1,a.2+b.2)}
    pub fn data_count(self) -> usize {
        self.pools
            .iter()
            .flat_map(|p| p.data.iter())
            .map(|t| t.counts.count)
            .sum()
    }
    fn peak(&mut self) {
        self.peak_bytes = self.peak_bytes.max(self.counts().0);
        self.peak_data_count = self.peak_data_count.max(self.data_count());
        self.peak_owner_count = self
            .peak_owner_count
            .max(self.pools.iter().map(|p| p.owner.counts.count).sum());
    }
}
pub fn fault(c: &Counts) -> Option<Fault> {
    c.opus_pools.primary.or(c.opus_pools.retirement)
}
pub(super) fn fail(c: &mut Counts, message: &'static str, cleanup: bool) -> u32 {
    let e = Fault::new(POISONED, message);
    c.faulted = true;
    if cleanup {
        c.opus_pools.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.opus_pools.primary.get_or_insert(e);
    }
    POISONED
}
// Old nonce credits remain valid only while their exact pool is retained. New
// allocations additionally require the current selected parent binding.
pub(super) fn bound(c: &Counts, g: u64, n: u64, parent: usize, site: u32, action: u32) -> bool {
    if c.generation != g {
        return false;
    }
    let current = crate::common_root::matches(c, g, n, parent);
    let retained = c
        .opus_pools
        .pools
        .iter()
        .any(|p| p.nonce == n && p.parent == parent && !p.retired());
    if action == 2 || action == 3 || action == 8 {
        current && (retained || (site == 6 && action != 3))
    } else {
        retained && (current || matches!(action, 4 | 5 | 6))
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
            if !bound(&c, g, n, parent, site, action) {
                return POISONED;
            }
            fail(
                &mut c,
                "Opus pool callback panic",
                action >= 4 && action != 8,
            )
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
    if site==8||site==9{return crate::pool_controls::process(l,g,n,parent,site,action,pointer,bytes);}
    {
        let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if !bound(&c, g, n, parent, site, action) {
            return POISONED;
        }
        if action == 4 || action == 5 || action == 6 {
            let valid = c
                .opus_pools
                .pools
                .iter()
                .find(|p| p.nonce == n && p.parent == parent && !p.retired())
                .is_some_and(|p| {
                    let ticket_ok = |t: &Ticket| {
                        t.counts.bytes == bytes
                            && match action {
                                4 => t.status == 1,
                                5 => t.status == 1 && t.pointer == pointer,
                                6 => t.status == 2 && t.pointer == pointer,
                                _ => false,
                            }
                    };
                    if site == 6 {
                        ticket_ok(&p.owner)
                    } else if site == 7 {
                        p.data.iter().any(ticket_ok)
                    } else {
                        false
                    }
                });
            if !valid {
                return fail(&mut c, "Opus pool original cleanup ticket", true);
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
        site == 7 && action == 6 && crate::s1a_verification::after_opus_pool_data_free(g);
    #[cfg(not(feature = "backend-verification"))]
    let refuse_native = false;
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if !bound(&c, g, n, parent, site, action) {
        return POISONED;
    }
    if !(site == 6 || site == 7) {
        return fail(&mut c, "Opus pool site", action >= 4);
    }
    // Native shape rejection precedes pool creation. Validate the current
    // binding under this guard and retain its primary cause without a row.
    if site == 6 && action == 8 {
        if !crate::common_root::matches(&c, g, n, parent) || c.common.phase != 3 {
            return POISONED;
        }
        return fail(&mut c, "Opus pool native shape", false);
    }
    if action == 2 && site == 6 {
        let shape = c.opus.expected.map(|h| 5760 * 4 * usize::from(h.channels));
        if bytes != OWNER_BYTES || pointer == 0 || pointer > MAX_DATA || Some(pointer) != shape {
            return fail(&mut c, "Opus pool source shape", false);
        }
        if !crate::common_root::matches(&c, g, n, parent) || c.common.phase != 3 {
            return fail(&mut c, "Opus pool selected parent", false);
        }
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        if c.faulted {
            return POISONED;
        }
        let duplicate = c
            .opus_pools
            .pools
            .iter()
            .any(|p| p.nonce == n && p.parent == parent && !p.retired());
        let available = c.opus_pools.pools.iter().position(|p| p.retired());
        if duplicate
            || available.is_none()
            || refuse
            || c.opus_pools
                .counts()
                .0
                .checked_add(bytes)
                .is_none_or(|b| b > GRANT)
        {
            c.opus_pools
                .primary
                .get_or_insert(Fault::new(LIMIT, "Opus pool owner grant"));
            return LIMIT;
        }
        c.opus_pools.pools[available.unwrap()] = Pool {
            nonce: n,
            parent,
            shape: pointer,
            owner: Ticket::reserve(OWNER_BYTES),
            data: [Ticket::ZERO; 2],root:Ticket::ZERO,entries:[Ticket::ZERO;2],buffers:[Ticket::ZERO;5],refs:[Ticket::ZERO;5],cow:[Ticket::ZERO;5],
        };
        c.opus_pools.peak();
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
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
    if bytes != if site == 6 { OWNER_BYTES } else { p.shape } {
        return fail(&mut c, "Opus pool original request", action >= 4);
    }
    if action == 2 {
        #[cfg(test)]
        let refuse = take(&REFUSE_RESERVE, site);
        #[cfg(not(test))]
        let refuse = false;
        if c.faulted {
            return POISONED;
        }
        if !crate::common_root::matches(&c, g, n, parent)
            || c.common.phase != 3
            || p.owner.status != 2
        {
            return fail(&mut c, "Opus pool allocation binding", false);
        }
        let Some(j) = p.data.iter().position(|t| t.counts.retired()).filter(|_| {
            !refuse
                && c.opus_pools
                    .counts()
                    .0
                    .checked_add(bytes)
                    .is_some_and(|b| b <= GRANT)
        }) else {
            c.opus_pools
                .primary
                .get_or_insert(Fault::new(LIMIT, "Opus pool data grant"));
            return LIMIT;
        };
        c.opus_pools.pools[i].data[j] = Ticket::reserve(bytes);
        c.opus_pools.peak();
        drop(c);
        #[cfg(test)]
        hook(&BEFORE_ALLOC, site);
        return 0;
    }
    let j = if site == 6 {
        0
    } else {
        match action {
            3 | 4 => p.data.iter().position(|t| t.status == 1),
            _ => p
                .data
                .iter()
                .position(|t| t.pointer == pointer && t.status != 0),
        }
        .unwrap_or(2)
    };
    if j >= 2 {
        return fail(&mut c, "Opus pool original data ticket", action >= 4);
    }
    let t = if site == 6 {
        &mut c.opus_pools.pools[i].owner
    } else {
        &mut c.opus_pools.pools[i].data[j]
    };
    match action {
        3 => {
            if t.status != 1 || pointer == 0 {
                return fail(&mut c, "Opus pool commit ticket", false);
            }
            t.pointer = pointer;
            #[cfg(test)]
            let refuse = take(&REFUSE_COMMIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if c.faulted || refuse {
                return fail(&mut c, "Opus pool commit invariant", false);
            }
            let t = if site == 6 {
                &mut c.opus_pools.pools[i].owner
            } else {
                &mut c.opus_pools.pools[i].data[j]
            };
            t.status = 2;
            t.counts.pending = 0;
            if site == 6 {
                c.opus_pools.owner_creates += 1;
            } else {
                c.opus_pools.creates += 1;
            }
        }
        4 => {
            if t.status != 1 {
                return fail(&mut c, "Opus pool NULL ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_ROLLBACK, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse {
                t.status = 3;
                return fail(&mut c, "Opus pool NULL rollback invariant", true);
            }
            *t = Ticket::ZERO;
        }
        5 => {
            if t.status != 1 || t.pointer != pointer {
                return fail(&mut c, "Opus pool pending free ticket", true);
            }
            t.status = 3;
            c.opus_pools.pending_frees += 1;
        }
        6 => {
            if t.status != 2 || t.pointer != pointer {
                return fail(&mut c, "Opus pool free ticket", true);
            }
            #[cfg(test)]
            let refuse = take(&REFUSE_CREDIT, site);
            #[cfg(not(test))]
            let refuse = false;
            if refuse || refuse_native {
                t.status = 3;
                if site == 6 {
                    c.opus_pools.owner_frees += 1;
                } else {
                    c.opus_pools.frees += 1;
                }
                return fail(&mut c, "Opus pool credit invariant", true);
            }
            *t = Ticket::ZERO;
            if site == 6 {
                c.opus_pools.owner_frees += 1;
            } else {
                c.opus_pools.frees += 1;
            }
        }
        _ => return fail(&mut c, "Opus pool action", action >= 4),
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
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}

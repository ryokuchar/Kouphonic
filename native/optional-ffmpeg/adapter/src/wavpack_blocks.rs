//! GPL-3.0-only. Original selected WavPack PCM block contexts, not their pointer table.
use crate::{backing::{Counts, Ledger}, decode::Fault, opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;

pub const REQUEST: usize = 68_464;
pub const ROWS: usize = 18;
pub const GRANT: usize = REQUEST * ROWS;
unsafe extern "C" { fn kp_wavpack_block_sizes_v1(out: *mut [u32; 8]) -> i32; }
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_wavpack_block_sizes_v1(&mut v) } != 0
        || v != [32, 1, 68464, 18, 1232352, 80, 1, 0]
    { return Err(Fault::new(POISONED, "WavPack block layout v1")); }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocks {
    pub rows: [Ticket; ROWS],
    pub nonce: u64,
    pub parent: usize,
    // A lane is constructed at most once per original codec incarnation.
    // Preserve consumed membership after credit, rejecting same-parent reuse.
    pub used: u32,
    pub creates: u64,
    pub frees: u64,
    pub rollbacks: u64,
    pub pending_frees: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
    pub primary: Option<Fault>,
    pub retirement: Option<Fault>,
    pub retirement_failed: bool,
}
impl Blocks {
    pub const ZERO: Self = Self { rows: [Ticket::ZERO; ROWS], nonce: 0, parent: 0,
        used: 0, creates: 0, frees: 0, rollbacks: 0, pending_frees: 0,
        peak_bytes: 0, peak_count: 0, primary: None, retirement: None, retirement_failed: false };
    pub fn retired(&self) -> bool { self.rows.iter().all(|t| t.counts.retired()) }
    pub fn counts(&self) -> (usize, usize, usize) {
        self.rows.iter().fold((0,0,0), |(b,c,p),t| (b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))
    }
}
impl Default for Blocks { fn default() -> Self { Self::ZERO } }
pub fn ledger_fault(l: &Ledger, cleanup: bool) -> Option<Fault> {
    let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    c.wavpack_blocks.primary.or(if cleanup { c.wavpack_blocks.retirement } else { None })
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize) -> bool { crate::common_root::matches(c,g,n,parent) }
fn family(c: &Counts, n: u64, parent: usize) -> bool { c.wavpack_blocks.nonce == n && c.wavpack_blocks.parent == parent }
fn valid(c: &Counts, i: usize, a: u32, p: usize) -> bool {
    let t = c.wavpack_blocks.rows[i];
    t.counts.bytes == REQUEST && match a {
        3|4 => t.status == 1 && (a != 4 || p == 0),
        5 => c.faulted && matches!(t.status,1|2) && t.pointer == p && p != 0,
        6 => t.status == 2 && t.pointer == p && p != 0,
        _ => false,
    }
}
fn fail(c: &mut Counts, a: u32, cleanup: bool) -> u32 {
    let e = Fault::new(POISONED, match a {
        3 => "WavPack block commit invariant", 4 => "WavPack block rollback invariant",
        6 => "WavPack block credit invariant", 99 => "WavPack block callback panic",
        _ => "WavPack block original ticket invariant",
    });
    c.faulted = true;
    if cleanup {
        c.wavpack_blocks.retirement_failed = true;
        c.wavpack_blocks.retirement.get_or_insert(e);
        c.common.retirement.get_or_insert(e);
        c.first_codec_retirement.get_or_insert(e);
    } else {
        c.wavpack_blocks.primary.get_or_insert(e);
        c.common.primary.get_or_insert(e);
    }
    POISONED
}
// Entire membership is stamped across holds. Panic recovery shares these guards.
type Stamp = ([Ticket; ROWS], u32, u64, usize);
fn stamp(c: &Counts) -> Stamp { let b=&c.wavpack_blocks; (b.rows,b.used,b.nonce,b.parent) }
pub unsafe extern "C" fn event(raw: *mut c_void, g: u64, n: u64, parent: usize,
    site: u32, a: u32, p: usize, bytes: usize) -> u32
{
    if raw.is_null() || !(45..=62).contains(&site) { return POISONED; }
    let l = unsafe { &*raw.cast::<Ledger>() };
    let i = (site-45) as usize;
    let active = std::cell::Cell::new(None);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(l,g,n,parent,i,a,p,bytes,&active))) {
        Ok(v) => v,
        Err(_) => {
            let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            if !bound(&c,g,n,parent) || !family(&c,n,parent) || active.get()!=Some(stamp(&c)) { return POISONED; }
            if matches!(a,4|5|6) {
                if !valid(&c,i,a,p) { return POISONED; }
                c.wavpack_blocks.rows[i].status=3;
                if a==6 { c.wavpack_blocks.frees+=1; }
                if a==5 { c.wavpack_blocks.pending_frees+=1; }
            }
            fail(&mut c,99,a>=4)
        }
    }
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,i:usize,a:u32,p:usize,bytes:usize,active:&std::cell::Cell<Option<Stamp>>) -> u32 {
    let expected={
        let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        if !bound(&c,g,n,parent) || bytes!=REQUEST || !matches!(a,2..=6) { return POISONED; }
        if a!=2 && (!family(&c,n,parent) || !valid(&c,i,a,p)) { return POISONED; }
        let s=stamp(&c); active.set(Some(s)); s
    };
    #[cfg(test)] match a { 4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{} }
    #[cfg(feature="backend-verification")]
    let refused=a==6 && crate::s1a_verification::after_wavpack_block_free(g,i as u32);
    #[cfg(not(feature="backend-verification"))] let refused=false;
    let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
    if !bound(&c,g,n,parent) || stamp(&c)!=expected || (a!=2 && !family(&c,n,parent)) { return POISONED; }
    if a==2 {
        if c.faulted {
            if let Some(e)=c.wavpack_blocks.retirement { c.wavpack_blocks.primary.get_or_insert(e); c.common.primary.get_or_insert(e); }
            return POISONED;
        }
        if p!=0 || !matches!(c.common.phase,2|3) { return fail(&mut c,a,false); }
        if !family(&c,n,parent) {
            if !c.wavpack_blocks.retired() { return fail(&mut c,a,false); }
            c.wavpack_blocks.nonce=n; c.wavpack_blocks.parent=parent; c.wavpack_blocks.used=0;
        }
        #[cfg(test)] let refuse=REFUSE_RESERVE.with(|v|v.replace(false));
        #[cfg(not(test))] let refuse=false;
        if refuse || c.wavpack_blocks.used&(1<<i)!=0 || c.wavpack_blocks.rows.iter().any(|t|t.status==1) {
            let e=Fault::new(LIMIT,"WavPack block allocation grant");
            c.wavpack_blocks.primary.get_or_insert(e); c.common.primary.get_or_insert(e); return LIMIT;
        }
        c.wavpack_blocks.used|=1<<i; c.wavpack_blocks.rows[i]=Ticket::reserve(REQUEST);
        let (b,count,_)=c.wavpack_blocks.counts();
        c.wavpack_blocks.peak_bytes=c.wavpack_blocks.peak_bytes.max(b);
        c.wavpack_blocks.peak_count=c.wavpack_blocks.peak_count.max(count);
        let s=stamp(&c); active.set(Some(s)); drop(c);
        #[cfg(test)] hook(&BEFORE_ALLOC);
        let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==s {0} else {POISONED};
    }
    if !valid(&c,i,a,p) { return POISONED; }
    match a {
        3 => {
            c.wavpack_blocks.rows[i].pointer=p;
            #[cfg(test)] let refuse=REFUSE_COMMIT.with(|v|v.replace(false));
            #[cfg(not(test))] let refuse=false;
            if p==0 || c.faulted || refuse { return fail(&mut c,a,false); }
            c.wavpack_blocks.rows[i].status=2; c.wavpack_blocks.rows[i].counts.pending=0; c.wavpack_blocks.creates+=1;
            let s=stamp(&c); active.set(Some(s)); drop(c);
            #[cfg(test)] hook(&AFTER_COMMIT);
            let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==s {0} else {POISONED};
        },
        4 => {
            #[cfg(test)] let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));
            #[cfg(not(test))] let refuse=false;
            if refuse { c.wavpack_blocks.rows[i].status=3; return fail(&mut c,a,true); }
            c.wavpack_blocks.rows[i]=Ticket::ZERO; c.wavpack_blocks.rollbacks+=1;
        },
        5 => { c.wavpack_blocks.rows[i].status=3; c.wavpack_blocks.pending_frees+=1; },
        6 => {
            c.wavpack_blocks.frees+=1;
            #[cfg(test)] let refuse=REFUSE_CREDIT.with(|v|v.replace(false));
            #[cfg(not(test))] let refuse=false;
            if refuse||refused { c.wavpack_blocks.rows[i].status=3; return fail(&mut c,a,true); }
            c.wavpack_blocks.rows[i]=Ticket::ZERO;
        },
        _=>unreachable!(),
    }
    // Terminal acknowledgment completes under this guard. Used-lane history
    // remains until a distinct common nonce, preventing same-parent ABA reuse.
    0
}
#[cfg(test)] type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)] fn hook(h:&'static std::thread::LocalKey<Hook>) { let f=h.with(|v|v.borrow_mut().take()); if let Some(f)=f {f();} }
#[cfg(test)] std::thread_local! {
    pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}

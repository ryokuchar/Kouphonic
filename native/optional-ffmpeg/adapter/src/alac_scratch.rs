//! GPL-3.0-only. Original selected ALAC scratch, one exact ticket per channel/role.
use crate::{backing::{Counts, Ledger}, decode::Fault, opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;

pub const ROWS: usize = 6;
pub const REQUEST_LIMIT: usize = 8 * 1024 * 1024;
pub const GRANT: usize = 2 * (3 * REQUEST_LIMIT - 64);
unsafe extern "C" { fn kp_alac_scratch_sizes_v1(out: *mut [u32; 8]) -> i32; }
pub fn sizes() -> Result<(), Fault> {
    let mut v = [32, 1, 0, 0, 0, 0, 0, 0];
    if unsafe { kp_alac_scratch_sizes_v1(&mut v) } != 0
        || v != [32, 1, 4, 64, 2, 3, 8388608, 50331520]
        || size_of::<Scratch>() != 480 {
        return Err(Fault::new(POISONED, "ALAC scratch layout v1"));
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scratch {
    pub rows: [Ticket; ROWS], pub nonce: u64, pub parent: usize, pub base_bytes: usize,
    pub creates: u64, pub frees: u64, pub rollbacks: u64, pub pending_frees: u64,
    pub peak_bytes: usize, pub peak_count: usize,
    pub primary: Option<Fault>, pub retirement: Option<Fault>, pub retirement_failed: bool,
}
impl Scratch {
    pub const ZERO: Self = Self { rows: [Ticket::ZERO; ROWS], nonce: 0, parent: 0,
        base_bytes: 0, creates: 0, frees: 0, rollbacks: 0, pending_frees: 0,
        peak_bytes: 0, peak_count: 0, primary: None, retirement: None, retirement_failed: false };
    pub fn retired(&self) -> bool { self.rows.iter().all(|t| t.counts.retired()) }
    pub fn counts(&self) -> (usize, usize, usize) {
        self.rows.iter().fold((0,0,0), |(b,c,p),t| (b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))
    }
}
impl Default for Scratch { fn default() -> Self { Self::ZERO } }
pub fn ledger_fault(l: &Ledger, cleanup: bool) -> Option<Fault> {
    match l.0.lock() { Ok(c) => c.alac_scratch.primary.or(if cleanup {c.alac_scratch.retirement} else {None}),
        Err(_) => Some(Fault::new(POISONED, "ALAC scratch ledger poisoned")) }
}
fn bound(c: &Counts, g: u64, n: u64, parent: usize, a: u32) -> bool {
    crate::common_root::matches(c,g,n,parent) && (a==2 ||
        (c.alac_scratch.nonce==n && c.alac_scratch.parent==parent && !c.alac_scratch.retired()))
}
fn fail(c: &mut Counts, a: u32, cleanup: bool) -> u32 {
    let e=Fault::new(POISONED,match a {3=>"ALAC scratch commit invariant",4=>"ALAC scratch rollback invariant",
        6=>"ALAC scratch credit invariant",99=>"ALAC scratch callback panic",_=>"ALAC scratch original ticket invariant"});
    c.faulted=true;
    if cleanup { c.alac_scratch.retirement_failed=true; c.alac_scratch.retirement.get_or_insert(e);
        c.common.retirement.get_or_insert(e); c.first_codec_retirement.get_or_insert(e); }
    else { c.alac_scratch.primary.get_or_insert(e); c.common.primary.get_or_insert(e); }
    POISONED
}
fn original(c: &Counts, i: usize, a: u32, p: usize, bytes: usize) -> bool {
    let t=c.alac_scratch.rows[i];
    t.counts.bytes==bytes && bytes!=0 && match a {
        3|4 => t.status==1,
        5 => c.faulted && matches!(t.status,1|2) && t.pointer==p,
        6 => t.status==2 && t.pointer==p,
        _ => false,
    }
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,a:u32,p:usize,bytes:usize)->u32 {
    if raw.is_null() || !(37..=42).contains(&site) { return POISONED; }
    let l=unsafe { &*raw.cast::<Ledger>() }; let i=(site-37)as usize;
    let active=std::cell::Cell::new(None);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,i,a,p,bytes,&active))) {
        Ok(v)=>v, Err(_)=>{
            let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            if !bound(&c,g,n,parent,a) {return POISONED;}
            if !active.get().is_some_and(|(ticket,base)|c.alac_scratch.rows[i]==ticket
                && c.alac_scratch.base_bytes==base && c.alac_scratch.nonce==n && c.alac_scratch.parent==parent) {return POISONED;}
            if a!=2 && !original(&c,i,if a==3{6}else{a},p,bytes) {return POISONED;}
            if a>=4 { c.alac_scratch.rows[i].status=3;
                if a==6 {c.alac_scratch.frees+=1;} if a==5 {c.alac_scratch.pending_frees+=1;} }
            fail(&mut c,99,a>=4)
        }
    }
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,i:usize,a:u32,p:usize,bytes:usize,active:&std::cell::Cell<Option<(Ticket,usize)>>)->u32 {
    let (expected,base_before)={
        let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        if !bound(&c,g,n,parent,a) {return POISONED;}
        if !matches!(a,2..=6) {return fail(&mut c,a,a>=4);}
        if a!=2 && !original(&c,i,a,p,bytes) {return POISONED;}
        if a!=2 {active.set(Some((c.alac_scratch.rows[i],c.alac_scratch.base_bytes)));}
        (c.alac_scratch.rows[i],c.alac_scratch.base_bytes)
    };
    #[cfg(test)] match a {4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{}}
    #[cfg(feature="backend-verification")] let refused=a==6 && crate::s1a_verification::after_alac_scratch_free(g,(i+37)as u32);
    #[cfg(not(feature="backend-verification"))] let refused=false;
    let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
    if !bound(&c,g,n,parent,a) || c.alac_scratch.rows[i]!=expected || c.alac_scratch.base_bytes!=base_before {return POISONED;}
    if a==2 {
        if c.faulted {
            if let Some(e)=c.alac_scratch.retirement {c.alac_scratch.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}
            return POISONED;
        }
        #[cfg(test)] let refuse=REFUSE_RESERVE.with(|v|v.replace(false)); #[cfg(not(test))] let refuse=false;
        let first=c.alac_scratch.retired();
        let base=if first {bytes} else {c.alac_scratch.base_bytes};
        let size_ok=base>=4 && base<=REQUEST_LIMIT && base%4==0 && bytes==base+if i%3==0{0}else{64};
        let geometry_ok=(!first || i==0) && (first || (c.alac_scratch.nonce==n && c.alac_scratch.parent==parent));
        if p!=0 || c.common.phase!=2 {return fail(&mut c,a,false);}
        if refuse || !size_ok || !geometry_ok || !expected.counts.retired()
            || c.alac_scratch.rows.iter().any(|t|t.status==1)
            || c.alac_scratch.counts().0.checked_add(bytes).is_none_or(|v|v>GRANT) {
            let e=Fault::new(LIMIT,"ALAC scratch allocation grant");c.alac_scratch.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;
        }
        c.alac_scratch.nonce=n;c.alac_scratch.parent=parent;c.alac_scratch.base_bytes=base;
        c.alac_scratch.rows[i]=Ticket::reserve(bytes);
        let(b,count,_)=c.alac_scratch.counts();c.alac_scratch.peak_bytes=c.alac_scratch.peak_bytes.max(b);c.alac_scratch.peak_count=c.alac_scratch.peak_count.max(count);
        let ticket=c.alac_scratch.rows[i];active.set(Some((ticket,base)));drop(c);
        #[cfg(test)] hook(&BEFORE_ALLOC);
        let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        return if bound(&c,g,n,parent,a)&&!c.faulted&&c.alac_scratch.nonce==n&&c.alac_scratch.parent==parent
            &&c.alac_scratch.base_bytes==base&&c.alac_scratch.rows[i]==ticket{0}else{POISONED};
    }
    match a {
        3=>{
            c.alac_scratch.rows[i].pointer=p;
            #[cfg(test)] let refuse=REFUSE_COMMIT.with(|v|v.replace(false)); #[cfg(not(test))] let refuse=false;
            if p==0 || bytes>REQUEST_LIMIT || c.faulted || refuse {return fail(&mut c,a,false);}
            c.alac_scratch.rows[i].status=2;c.alac_scratch.rows[i].counts.pending=0;c.alac_scratch.creates+=1;
            let ticket=c.alac_scratch.rows[i];let base=c.alac_scratch.base_bytes;active.set(Some((ticket,base)));drop(c);
            #[cfg(test)] hook(&AFTER_COMMIT);
            let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            return if bound(&c,g,n,parent,a)&&!c.faulted&&c.alac_scratch.base_bytes==base&&c.alac_scratch.rows[i]==ticket{0}else{POISONED};
        }
        4=>{
            #[cfg(test)] let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false)); #[cfg(not(test))] let refuse=false;
            if refuse {c.alac_scratch.rows[i].status=3;return fail(&mut c,a,true);}
            c.alac_scratch.rows[i]=Ticket::ZERO;c.alac_scratch.rollbacks+=1;
        }
        5=>{c.alac_scratch.rows[i].status=3;c.alac_scratch.pending_frees+=1;}
        6=>{
            c.alac_scratch.frees+=1;
            #[cfg(test)] let refuse=REFUSE_CREDIT.with(|v|v.replace(false)); #[cfg(not(test))] let refuse=false;
            if refuse||refused {c.alac_scratch.rows[i].status=3;return fail(&mut c,a,true);}
            c.alac_scratch.rows[i]=Ticket::ZERO;
        }
        _=>unreachable!(),
    }
    if c.alac_scratch.retired(){c.alac_scratch.nonce=0;c.alac_scratch.parent=0;c.alac_scratch.base_bytes=0;}
    // Final retirement intentionally removes the last family witness under this lock.
    0
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{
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

//! GPL-3.0-only. Two original format-owned AVPacket objects, not their contents.
use crate::{backing::{Counts, Ledger, Owner}, codec_root::CodecCounts, decode::Fault};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::{cell::Cell, ffi::c_void};
pub const REQUEST: usize = 104;
pub const GRANT: usize = 2 * REQUEST;
pub const NATIVE_REGISTRY: usize = 152;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row { pub counts: CodecCounts, pub pointer: usize, pub key: u32, pub status: u32 }
impl Row { pub const ZERO: Self = Self { counts: CodecCounts::ZERO, pointer: 0, key: 0, status: 0 }; }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Family {
    pub rows: [Row; 2], pub nonce: u64, pub next_nonce: u64, pub parent: usize,
    pub next_serial: u32, pub phase: u32, pub creates: [u64; 2], pub frees: [u64; 2],
    pub rollbacks: u64, pub pending_frees: u64, pub parents: u64,
    pub primary: Option<Fault>, pub retirement: Option<Fault>,
}
impl Family {
    pub const ZERO: Self = Self { rows: [Row::ZERO; 2], nonce: 0, next_nonce: 0, parent: 0,
        next_serial: 0, phase: 0, creates: [0;2], frees: [0;2], rollbacks: 0,
        pending_frees: 0, parents: 0, primary: None, retirement: None };
    pub fn counts(self) -> (usize, usize, usize) { self.rows.iter().fold((0,0,0), |(b,c,p),r| (b+r.counts.bytes,c+r.counts.count,p+r.counts.pending)) }
    pub fn retired(self) -> bool { self.phase == 0 && self.counts() == (0,0,0) }
}
impl Default for Family { fn default() -> Self { Self::ZERO } }
unsafe extern "C" {
    pub fn kp_avformat_alloc_context_owned_v1(input: *const crate::packet_payload::Input, out: *mut *mut ffmpeg_sys_next::AVFormatContext) -> i32;
    fn kp_avformat_packet_roots_sizes_v1(out: *mut [u32;16]) -> i32;
}
pub fn sizes() -> Result<(), Fault> {
    let mut v=[0;16];v[0]=64;v[1]=1;
    if unsafe { kp_avformat_packet_roots_sizes_v1(&mut v) } != 0 || v != [64,1,104,632,40,48,NATIVE_REGISTRY as u32,2,2,208,0,0,0,0,0,0] {
        return Err(Fault::new(POISONED,"Format Packet native layout v1"));
    }
    Ok(())
}
fn fail(c: &mut Counts, message: &'static str, cleanup: bool) -> u32 {
    let fault=Fault::new(POISONED,message);c.faulted=true;
    if cleanup {c.format_packets.retirement.get_or_insert(fault);} else {c.format_packets.primary.get_or_insert(fault);}
    POISONED
}
pub fn ledger_fault(l: &Ledger, cleanup: bool) -> Option<Fault> {
    let c=l.0.lock().unwrap_or_else(|e| e.into_inner());
    c.format_packets.primary.or(if cleanup {c.format_packets.retirement} else {None})
}
pub fn issue(o: Owner) -> Result<crate::packet_payload::Input, Fault> {
    sizes()?;
    let mut c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
    if c.generation!=o.generation || c.faulted || !c.format_packets.retired() || c.format.bytes!=632 || c.format.count!=1 || c.format.pending!=1 {
        return Err(Fault::new(POISONED,"Format Packet constructor ownership"));
    }
    let nonce=c.format_packets.next_nonce.checked_add(1).ok_or(Fault::new(LIMIT,"Format Packet nonce exhausted"))?;
    c.format_packets.next_nonce=nonce;c.format_packets.nonce=nonce;c.format_packets.parent=0;
    c.format_packets.phase=1;c.format_packets.primary=None;c.format_packets.retirement=None;
    Ok(crate::packet_payload::Input {size:48,version:1,event:Some(event),ledger:(o.ledger as *const Ledger).cast_mut().cast(),generation:o.generation,nonce,parent:0})
}
pub fn returned(o: Owner, nonce: u64, code: i32, pointer: usize) -> Result<(),Fault> {
    let mut c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
    if c.generation!=o.generation || c.format_packets.nonce!=nonce {return Err(Fault::new(POISONED,"Format Packet constructor return identity"));}
    if code>=0 {
        if pointer==0 || c.format_packets.parent!=pointer || c.format_packets.phase!=2 || c.faulted || c.format_packets.rows.iter().any(|r| r.status!=2) {
            fail(&mut c,"Format Packet constructor return invariant",false);
            return Err(c.format_packets.primary.unwrap());
        }
        c.format_packets.phase=3;return Ok(());
    }
    if c.format_packets.phase==1 && c.format_packets.parent==0 && c.format_packets.counts()==(0,0,0) {c.format_packets.phase=0;}
    // A genuine allocation NULL remains the earlier work cause even if its rollback
    // or a subsequent constructor leg failed. Cleanup retains a distinct fault.
    if code == -12 {return Err(Fault {status:LIMIT,cause:0,native:-12,message:"Format allocation"});}
    Err(c.format_packets.primary.unwrap_or_else(||Fault::new(POISONED,"Format Packet owned constructor")))
}
type Stamp=(Family,crate::format_root::FormatCounts,u64,bool);
fn stamp(c:&Counts)->Stamp{(c.format_packets,c.format,c.generation,c.faulted)}
fn current(c:&Counts,g:u64,n:u64,parent:usize)->bool {
    c.generation==g && n!=0 && c.format.bytes==632 && c.format.count==1 && c.format_packets.nonce==n && c.format_packets.parent==parent && matches!(c.format_packets.phase,2|3)
}
fn valid(c:&Counts,g:u64,n:u64,parent:usize,site:u32,action:u32,key:u32,p:usize,b:usize)->bool {
    if action==1 {return c.generation==g && n!=0 && c.format_packets.nonce==n && c.format_packets.phase==1 && c.format_packets.parent==0 && parent!=0 && site==0 && key==0 && p==0 && b==632 && c.format.bytes==632 && c.format.count==1 && c.format.pending==1 && !c.faulted;}
    if !current(c,g,n,parent){return false;}
    if action==7{return site==0 && key==0 && p==0 && b==0;}
    if !(1..=2).contains(&site) || b!=REQUEST {return false;}
    let r=c.format_packets.rows[(site-1)as usize];
    match action {
        2=>key==0 && p==0 && c.format_packets.phase==2 && r.status==0 && c.format_packets.counts().2==0,
        3=>key!=0 && r.key==key && r.status==1 && p!=0 && (r.pointer==0 || r.pointer==p),
        4=>key!=0 && r.key==key && r.status==1 && p==0 && r.pointer==0,
        5=>c.faulted && key!=0 && r.key==key && matches!(r.status,1|2) && r.pointer==p && p!=0,
        6|8=>key!=0 && r.key==key && r.status==2 && r.pointer==p && p!=0,
        _=>false,
    }
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32 {
    if raw.is_null(){return POISONED;}
    let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=Cell::new(None);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,key,p,b,&active))) {
        Ok(s)=>s,
        Err(_)=>{
            let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            if active.get()!=Some(stamp(&c)) {return POISONED;}
            if a>=4 && (1..=2).contains(&site) {c.format_packets.rows[(site-1)as usize].status=3;}
            fail(&mut c,"Format Packet callback panic",a>=4)
        }
    }
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,key:u32,p:usize,b:usize,active:&Cell<Option<Stamp>>)->u32 {
    let expected={
        let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        if !valid(&c,g,n,parent,site,a,key,p,b){return POISONED;}
        if a==8{return 0;}
        if a==3 {c.format_packets.rows[(site-1)as usize].pointer=p;}
        let expected=stamp(&c);active.set(Some(expected));expected
    };
    #[cfg(test)] match a {4=>hook(site,&AFTER_NULL),5=>hook(site,&AFTER_PENDING_FREE),6=>hook(site,&AFTER_FREE),7=>hook(site,&AFTER_PARENT_FREE),_=>{}}
    #[cfg(feature="backend-verification")] let refused_native=a==6 && crate::s1a_verification::after_format_packets_free(g,site);
    let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
    if stamp(&c)!=expected || !valid(&c,g,n,parent,site,a,key,p,b){return POISONED;}
    if a==1 {c.format_packets.parent=parent;c.format_packets.phase=2;return 0;}
    if a==7 {
        c.format_packets.parents+=1;
        c.format_packets.phase=if c.format_packets.counts()==(0,0,0){0}else{4};
        if c.format_packets.phase==4 {return fail(&mut c,"Format Packet parent retirement incomplete",true);}
        return 0;
    }
    let index=(site-1)as usize;
    if a==2 {
        if c.faulted {return POISONED;}
        #[cfg(test)] let refuse=take(&REFUSE_RESERVE,site);#[cfg(not(test))]let refuse=false;
        let Some(serial)=c.format_packets.next_serial.checked_add(1).filter(|v|*v<=0x00ff_ffff) else {c.format_packets.primary.get_or_insert(Fault::new(LIMIT,"Format Packet serial exhausted"));return LIMIT;};
        if refuse || c.format_packets.counts().0.checked_add(REQUEST).is_none_or(|bytes|bytes>GRANT) {c.format_packets.primary.get_or_insert(Fault::new(LIMIT,"Format Packet allocation grant"));return LIMIT;}
        let key=serial<<8;c.format_packets.next_serial=serial;
        c.format_packets.rows[index]=Row {counts:CodecCounts{bytes:REQUEST,count:1,pending:1,peak_bytes:REQUEST,peak_count:1},pointer:0,key,status:1};
        let expected=stamp(&c);active.set(Some(expected));drop(c);
        #[cfg(test)]hook(site,&BEFORE_ALLOC);
        let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        return if stamp(&c)==expected && !c.faulted {key}else{POISONED};
    }
    match a {
        3=>{
            #[cfg(test)]let refuse=take(&REFUSE_COMMIT,site);#[cfg(not(test))]let refuse=false;
            if refuse || c.faulted {return fail(&mut c,"Format Packet commit invariant",false);}
            let r=&mut c.format_packets.rows[index];r.status=2;r.counts.pending=0;
            c.format_packets.creates[index]+=1;
            let expected=stamp(&c);active.set(Some(expected));drop(c);
            #[cfg(test)]hook(site,&AFTER_COMMIT);
            let c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            return if stamp(&c)==expected && !c.faulted {0}else{POISONED};
        },
        4=>{
            #[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,site);#[cfg(not(test))]let refuse=false;
            if refuse {c.format_packets.rows[index].status=3;return fail(&mut c,"Format Packet rollback invariant",true);}
            c.format_packets.rows[index]=Row::ZERO;c.format_packets.rollbacks+=1;
        },
        5=>{c.format_packets.rows[index].status=3;c.format_packets.pending_frees+=1;},
        6=>{
            c.format_packets.frees[index]+=1;
            #[cfg(test)]let refuse=take(&REFUSE_CREDIT,site);#[cfg(not(test))]let refuse=false;
            #[cfg(feature="backend-verification")] if refused_native {c.format_packets.rows[index].status=3;return fail(&mut c,"Format Packet credit invariant",true);}
            if refuse {c.format_packets.rows[index].status=3;return fail(&mut c,"Format Packet credit invariant",true);}
            c.format_packets.rows[index]=Row::ZERO;
        },
        _=>unreachable!(),
    }
    0
}
#[cfg(test)] pub type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)] fn hook(site:u32,h:&'static std::thread::LocalKey<Hook>) {
    let f=h.with(|v|if v.borrow().as_ref().is_some_and(|(s,_)|*s==site){v.borrow_mut().take()}else{None});
    if let Some((_,f))=f{f();}
}
#[cfg(test)] fn take(h:&'static std::thread::LocalKey<Cell<u32>>,site:u32)->bool{h.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)] std::thread_local! {
    pub static REFUSE_RESERVE:Cell<u32>=const{Cell::new(0)};
    pub static REFUSE_COMMIT:Cell<u32>=const{Cell::new(0)};
    pub static REFUSE_ROLLBACK:Cell<u32>=const{Cell::new(0)};
    pub static REFUSE_CREDIT:Cell<u32>=const{Cell::new(0)};
    pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
    pub static AFTER_PARENT_FREE:Hook=const{std::cell::RefCell::new(None)};
}

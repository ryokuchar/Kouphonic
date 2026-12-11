//! GPL-3.0-only. Selected original skip Frame payload/Buffer/reference ownership.
use crate::{backing::{Counts, Ledger}, decode::Fault, opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const DATA: usize = 10;
pub const BUFFER: usize = 88;
pub const REFERENCE: usize = 64;
pub const STABLE: usize = 2;
pub const PER_LINEAGE: usize = STABLE + 1;
pub const REFS: usize = 2;
pub const ROWS: usize = 2 * PER_LINEAGE;
pub const GRANT: usize = ROWS * (DATA + BUFFER + REFS * REFERENCE);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub nonce: u64,
    pub parent: usize,
    pub data: Ticket,
    pub buffer: Ticket,
    pub refs: [Ticket; REFS],
}
impl Row {
    pub const ZERO: Self = Self { nonce: 0, parent: 0, data: Ticket::ZERO, buffer: Ticket::ZERO, refs: [Ticket::ZERO; REFS] };
    pub fn retired(&self) -> bool { self.data.counts.retired() && self.buffer.counts.retired() && self.refs.iter().all(|t| t.counts.retired()) }
    fn ticket(&self, k: usize, j: usize) -> &Ticket { match k { 0 => &self.data, 1 => &self.buffer, _ => &self.refs[j] } }
    fn ticket_mut(&mut self, k: usize, j: usize) -> &mut Ticket { match k { 0 => &mut self.data, 1 => &mut self.buffer, _ => &mut self.refs[j] } }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counter {
    pub creates: u64, pub frees: u64, pub pending_frees: u64,
    pub peak_bytes: usize, pub peak_count: usize,
}
impl Counter { const ZERO: Self = Self { creates: 0, frees: 0, pending_frees: 0, peak_bytes: 0, peak_count: 0 }; }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backings { pub rows: [Row; ROWS], pub counters: [Counter; 3], pub retirement_failed: bool }
impl Default for Backings { fn default() -> Self { Self::ZERO } }
impl Backings {
    pub const ZERO: Self = Self { rows: [Row::ZERO; ROWS], counters: [Counter::ZERO; 3], retirement_failed: false };
    pub fn retired(&self) -> bool { self.rows.iter().all(Row::retired) }
    pub fn nonce_retired(&self, n: u64) -> bool { self.rows.iter().filter(|r| r.nonce == n).all(Row::retired) }
    pub fn counts(&self, site: u32) -> (usize, usize, usize) {
        let Some(k) = index(site) else { return (0,0,0); };
        self.rows.iter().flat_map(|r| (0..if k==2 {REFS}else{1}).map(move |j| r.ticket(k,j)))
            .fold((0,0,0), |(b,c,p),t| (b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))
    }
}
fn index(site: u32) -> Option<usize> { match site { 33 => Some(0), 34 => Some(1), 35 => Some(2), _ => None } }
unsafe extern "C" { fn kp_av_buffer_frame_property_sizes_v1(out: *mut [u32;10]) -> i32; }
pub fn sizes() -> Result<(),Fault> {
    let mut v=[40,1,0,0,0,0,0,0,0,0];
    if unsafe { kp_av_buffer_frame_property_sizes_v1(&mut v) } != 0 || v != [40,1,10,88,64,2,3,2,6,1356]
        || size_of::<Backings>() != 1568 { return Err(Fault::new(POISONED,"Frame backing layout v1")); }
    Ok(())
}
fn bound(c:&Counts,g:u64,n:u64,parent:usize)->bool { crate::packet_properties::bound(c,g,n,parent) }
fn promote(c:&mut Counts) { if let Some(e)=c.packet.retirement { c.packet.primary.get_or_insert(e); } }
fn fail(c:&mut Counts, site:u32, action:u32, cleanup:bool)->u32 {
    let msg=match (site,action) {
        (33,3)=>"Frame backing data commit invariant", (34,3)=>"Frame backing Buffer commit invariant", (35,3)=>"Frame backing reference commit invariant",
        (33,4)=>"Frame backing data rollback invariant", (34,4)=>"Frame backing Buffer rollback invariant", (35,4)=>"Frame backing reference rollback invariant",
        (33,6)=>"Frame backing data credit invariant", (34,6)=>"Frame backing Buffer credit invariant", (35,6)=>"Frame backing reference credit invariant",
        (_,99)=>"Frame backing callback panic", _=>"Frame backing original ticket invariant",
    };
    let e=Fault::new(POISONED,msg);c.faulted=true;
    if cleanup { c.frame_backing.retirement_failed=true;c.packet.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e); }
    else { c.packet.primary.get_or_insert(e); }
    POISONED
}
fn find(c:&Counts,n:u64,parent:usize,k:usize,a:u32,p:usize,bytes:usize)->Option<(usize,usize)> {
    c.frame_backing.rows.iter().enumerate().filter(|(_,r)|r.nonce==n&&r.parent==parent)
        .find_map(|(i,r)|(0..if k==2{REFS}else{1}).find_map(|j|{
            let t=r.ticket(k,j);
            let valid=match a {3|4=>t.status==1,5=>c.faulted&&matches!(t.status,1|2)&&t.pointer==p,6=>t.status==2&&t.pointer==p,_=>false};
            (valid&&t.counts.bytes==bytes).then_some((i,j))
        }))
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,a:u32,p:usize,bytes:usize)->u32 {
    if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,p,bytes))) {
        Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent){return POISONED;}fail(&mut c,site,99,matches!(a,4|5|6))}
    }
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,p:usize,bytes:usize)->u32 {
    let Some(k)=index(site) else{return POISONED;};
    {
        let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        if !bound(&c,g,n,parent){return POISONED;}
        if !matches!(a,2|3|4|5|6)||bytes!=[DATA,BUFFER,REFERENCE][k] {return fail(&mut c,site,a,a>=4);}
        if a!=2&&find(&c,n,parent,k,a,p,bytes).is_none(){return fail(&mut c,site,a,a>=4);}
    }
    #[cfg(test)]
    match a {4=>hook(site,&AFTER_NULL),5=>hook(site,&AFTER_PENDING_FREE),6=>hook(site,&AFTER_FREE),_=>{}}
    #[cfg(feature="backend-verification")]
    let refused=a==6&&crate::s1a_verification::after_frame_backing_free(g,site);
    #[cfg(not(feature="backend-verification"))]
    let refused=false;
    let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
    if !bound(&c,g,n,parent){return POISONED;}
    if a==2 {
        if c.faulted{promote(&mut c);return POISONED;}
        #[cfg(test)]let refuse=take(&REFUSE_RESERVE,site);
        #[cfg(not(test))]let refuse=false;
        let at=match k {
            0=>{
                let properties=c.packet_properties.rows.iter().any(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2);
                let skip=c.packet_skip.rows.iter().any(|r|r.nonce==n&&r.parent==parent&&r.ticket.status==2&&r.ticket.counts.bytes>=74);
                if p!=0||!properties||!skip{return fail(&mut c,site,a,false);}
                if c.frame_backing.rows.iter().filter(|r|r.nonce==n&&r.parent==parent&&!r.retired()).count()>=PER_LINEAGE {None}
                else{c.frame_backing.rows.iter().position(Row::retired).map(|i|(i,0))}
            },
            1=>c.frame_backing.rows.iter().enumerate().find(|(_,r)|r.nonce==n&&r.parent==parent&&r.data.status==2&&r.data.pointer==p&&r.buffer.counts.retired()).map(|(i,_)|(i,0)),
            _=>c.frame_backing.rows.iter().enumerate().find_map(|(i,r)|{
                if r.nonce!=n||r.parent!=parent||r.buffer.status!=2||r.buffer.pointer!=p{return None;}
                r.refs.iter().position(|t|t.counts.retired()).map(|j|(i,j))
            }),
        };
        let Some((i,j))=at.filter(|_|!refuse) else {
            c.packet.primary.get_or_insert(Fault::new(LIMIT,"Frame backing allocation grant"));return LIMIT;
        };
        if k==0{c.frame_backing.rows[i]=Row{nonce:n,parent,..Row::ZERO};}
        *c.frame_backing.rows[i].ticket_mut(k,j)=Ticket::reserve(bytes);
        let (b,count,_)=c.frame_backing.counts(site);let counter=&mut c.frame_backing.counters[k];counter.peak_bytes=counter.peak_bytes.max(b);counter.peak_count=counter.peak_count.max(count);
        drop(c);
        #[cfg(test)]hook(site,&BEFORE_ALLOC);
        let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
        if !bound(&c,g,n,parent){return POISONED;}
        if c.faulted{promote(&mut c);return POISONED;}
        if c.frame_backing.rows[i].nonce!=n||c.frame_backing.rows[i].parent!=parent||c.frame_backing.rows[i].ticket(k,j).status!=1{return POISONED;}
        return 0;
    }
    let Some((i,j))=find(&c,n,parent,k,a,p,bytes) else{return fail(&mut c,site,a,a>=4);};
    match a {
        3=>{
            c.frame_backing.rows[i].ticket_mut(k,j).pointer=p;
            #[cfg(test)]let refuse=take(&REFUSE_COMMIT,site);
            #[cfg(not(test))]let refuse=false;
            if c.faulted{promote(&mut c);}
            if p==0||refuse||c.faulted{return fail(&mut c,site,a,false);}
            let t=c.frame_backing.rows[i].ticket_mut(k,j);t.status=2;t.counts.pending=0;c.frame_backing.counters[k].creates+=1;
            drop(c);
            #[cfg(test)]hook(site,&AFTER_COMMIT);
            let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
            if !bound(&c,g,n,parent)||find(&c,n,parent,k,6,p,bytes).is_none(){return POISONED;}
            if c.faulted{promote(&mut c);return POISONED;}
            return 0;
        },
        4=>{
            #[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,site);
            #[cfg(not(test))]let refuse=false;
            if refuse{c.frame_backing.rows[i].ticket_mut(k,j).status=3;return fail(&mut c,site,a,true);}
            *c.frame_backing.rows[i].ticket_mut(k,j)=Ticket::ZERO;
        },
        5=>{c.frame_backing.rows[i].ticket_mut(k,j).status=3;c.frame_backing.counters[k].pending_frees+=1;},
        6=>{
            c.frame_backing.counters[k].frees+=1;
            #[cfg(test)]let refuse=take(&REFUSE_CREDIT,site);
            #[cfg(not(test))]let refuse=false;
            if refuse||refused{c.frame_backing.rows[i].ticket_mut(k,j).status=3;return fail(&mut c,site,a,true);}
            *c.frame_backing.rows[i].ticket_mut(k,j)=Ticket::ZERO;
        },_=>unreachable!(),
    }
    if c.frame_backing.rows[i].retired(){c.frame_backing.rows[i]=Row::ZERO;}
    // A terminal credit may intentionally remove the final retired-parent authority.
    0
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(site:u32,h:&'static std::thread::LocalKey<Hook>){let f=h.with(|h|{let mut h=h.borrow_mut();if h.as_ref().is_some_and(|(s,_)|*s==site){h.take()}else{None}});if let Some((_,f))=f{f();}}
#[cfg(test)]fn take(h:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{h.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)]std::thread_local!{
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

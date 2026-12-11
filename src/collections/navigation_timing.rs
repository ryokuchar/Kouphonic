//! GPL-3.0-only. Opt-in scalar observations; never an authority or reply owner.
use std::{io::{self, Write}, sync::{Mutex, OnceLock, TryLockError, atomic::{AtomicBool, AtomicU64, Ordering}}, time::Instant};
pub const CAPACITY: usize = 512;
const EXPORT_BYTES: u64 = 72 * 1024;
const SESSION_BYTES: u64 = 32 * EXPORT_BYTES;
#[repr(u64)]
#[derive(Clone, Copy)]
pub enum Kind {
    Initialized=1, Input, ScopeIntent, Enqueue, Admission, Dispatch,
    WorkerStart, WorkerEnd, MailboxReady, Pickup, Published,
    WakePost, WakeDelivery, WakeArm, WakeFire, WakeReject, WakeService,
    Consumed, PrepareComplete, ModelCoverage, RowReady, FooterReady,
    GroupPublished, ActionProbe, AfterRenderingObservedAfterPublication, SpanEnd,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Record { pub sequence:u64, pub at_us:u64, pub kind:u64, pub request:u64, pub values:[u64;4] }
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Marker { pub visit:u64, pub publication:u64, pub scope:u64, pub display:u64 }
struct Ring { rows:[Record;CAPACITY], start:usize, len:usize, sequence:u64, marker:Option<Marker>, row_ready:bool, footer_ready:bool }
impl Default for Ring { fn default()->Self { Self { rows:[Record::default();CAPACITY],start:0,len:0,sequence:0,marker:None,row_ready:false,footer_ready:false } } }
// Contention, poison, overwrite, sequence/time overflow, export busy/cap,
// output failure, duplicate initialization and counter overflow are distinct.
struct Trace { origin:Instant, ring:Mutex<Ring>, lost:[AtomicU64;10], frozen:AtomicBool, exporting:AtomicBool, attempts:AtomicU64, charged:AtomicU64 }
struct Checkpoint { rows:[Record;CAPACITY], format:[u8;4096], scratch:[u8;3072], len:usize, watermark:u64, losses:[u64;10] }
impl Default for Checkpoint { fn default()->Self { Self { rows:[Record::default();CAPACITY],format:[0;4096],scratch:[0;3072],len:0,watermark:0,losses:[0;10] } } }
static TRACE:OnceLock<Option<Trace>>=OnceLock::new();
const _:()=assert!(std::mem::size_of::<Record>()==64);
const _:()=assert!(std::mem::size_of::<OnceLock<Option<Trace>>>()<=40*1024);
const _:()=assert!(std::mem::size_of::<Checkpoint>()<=40*1024);
impl Trace {
    fn new(origin:Instant)->Self { Self { origin,ring:Mutex::new(Ring::default()),lost:std::array::from_fn(|_|AtomicU64::new(0)),frozen:AtomicBool::new(false),exporting:AtomicBool::new(false),attempts:AtomicU64::new(0),charged:AtomicU64::new(0) } }
    fn lose(&self,slot:usize) {
        if self.lost[slot].fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1)).is_err() {
            self.frozen.store(true,Ordering::Release);
            self.lost[9].store(u64::MAX,Ordering::Release);
        }
    }
    fn losses(&self)->[u64;10] { std::array::from_fn(|i|self.lost[i].load(Ordering::Acquire)) }
    fn observe(&self, f:impl FnOnce(&mut Ring,&Self)) {
        if self.frozen.load(Ordering::Acquire) { return; }
        match self.ring.try_lock() {
            Ok(mut ring)=>f(&mut ring,self),
            Err(TryLockError::WouldBlock)=>self.lose(0),
            Err(TryLockError::Poisoned(_))=>{self.lose(1);self.frozen.store(true,Ordering::Release);}
        }
    }
    fn append(&self,ring:&mut Ring,kind:Kind,request:u64,values:[u64;4]) {
        // Timestamp and sequence are allocated only under the successful lock.
        let Ok(at_us)=u64::try_from(self.origin.elapsed().as_micros()) else { self.lose(4);self.frozen.store(true,Ordering::Release);return; };
        let Some(sequence)=ring.sequence.checked_add(1) else { self.lose(3);self.frozen.store(true,Ordering::Release);return; };
        ring.sequence=sequence;
        let index=(ring.start+ring.len)%CAPACITY;
        ring.rows[index]=Record{sequence,at_us,kind:kind as u64,request,values};
        if ring.len==CAPACITY { ring.start=(ring.start+1)%CAPACITY;self.lose(2); } else { ring.len+=1; }
    }
    fn record(&self,kind:Kind,request:u64,values:[u64;4]) { self.observe(|r,t|t.append(r,kind,request,values)); }
    fn marker(&self,marker:Option<Marker>) { self.observe(|r,t| {
        if r.marker!=marker { r.marker=marker;r.row_ready=false;r.footer_ready=false;
            if let Some(m)=marker { t.append(r,Kind::ModelCoverage,0,[m.visit,m.publication,m.scope,m.display]); }
        }
    }); }
    fn after_rendering(&self) { self.observe(|r,t| { if let Some(m)=r.marker { t.append(r,Kind::AfterRenderingObservedAfterPublication,0,[m.visit,m.publication,m.scope,m.display]); } }); }
    fn readiness(&self,row:bool,footer:bool) { self.observe(|r,t| {
        if let Some(m)=r.marker {
            if row && !r.row_ready { r.row_ready=true;t.append(r,Kind::RowReady,0,[m.visit,m.publication,m.scope,m.display]); }
            if footer && !r.footer_ready { r.footer_ready=true;t.append(r,Kind::FooterReady,0,[m.visit,m.publication,m.scope,m.display]); }
        }
    }); }
    fn export(&self,out:&mut impl Write)->io::Result<()> {
        if self.exporting.swap(true,Ordering::AcqRel) { self.lose(5);return Err(io::Error::other("Navigation checkpoint busy")); }
        struct Guard<'a>(&'a AtomicBool); impl Drop for Guard<'_>{fn drop(&mut self){self.0.store(false,Ordering::Release);}}
        let _guard=Guard(&self.exporting);
        if self.attempts.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<32).then_some(n+1)).is_err() { self.lose(6);return Err(io::Error::other("Navigation export cap")); }
        let mut copy=Checkpoint::default();
        { let ring=self.ring.lock().map_err(|_|{self.lose(1);io::Error::other("Navigation ring poisoned")})?;
            copy.len=ring.len;
            for n in 0..copy.len { copy.rows[n]=ring.rows[(ring.start+n)%CAPACITY]; }
            copy.watermark=copy.rows[..copy.len].last().map_or(0,|r|r.sequence);
            copy.losses=self.losses();
        }
        let result=(|| {
            let mut charged=0;
            let mut line=Slice{bytes:&mut copy.scratch[..256],len:0};
            writeln!(line,"KNAV2 H {:016x} {:016x}",copy.len,copy.watermark)?;
            self.output(out,&line.bytes[..line.len],&mut charged)?;
            for r in &copy.rows[..copy.len] {
                let mut line=Slice{bytes:&mut copy.format,len:0};
                writeln!(line,"{:016x} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x} {:016x}",r.sequence,r.at_us,r.kind,r.request,r.values[0],r.values[1],r.values[2],r.values[3])?;
                self.output(out,&line.bytes[..line.len],&mut charged)?;
            }
            // Both snapshots are emitted so loss during serialization is visible.
            for (tag,values) in [("B",copy.losses),("F",self.losses())] {
                let mut line=Slice{bytes:&mut copy.scratch[..256],len:0};
                write!(line,"KNAV2 {tag}")?;
                for n in values { write!(line," {n:016x}")?; }
                writeln!(line)?;
                self.output(out,&line.bytes[..line.len],&mut charged)?;
            }
            Ok(())
        })();
        if let Err(error)=result { self.lose(7);return Err(error); }
        // Retire only the copied watermark. Serialization may have appended work.
        let mut ring=self.ring.lock().map_err(|_|{self.lose(1);io::Error::other("Navigation ring poisoned")})?;
        while ring.len>0 && ring.rows[ring.start].sequence<=copy.watermark { ring.start=(ring.start+1)%CAPACITY;ring.len-=1; }
        Ok(())
    }
    fn output(&self,out:&mut impl Write,mut bytes:&[u8],charged:&mut u64)->io::Result<()> {
        while !bytes.is_empty() {
            let amount=bytes.len() as u64;
            *charged=charged.checked_add(amount).filter(|n|*n<=EXPORT_BYTES).ok_or_else(||io::Error::other("Navigation checkpoint byte cap"))?;
            // Charge the full offered slice BEFORE a possibly partial/failed write.
            if self.charged.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(amount).filter(|v|*v<=SESSION_BYTES)).is_err() {self.lose(6);return Err(io::Error::other("Navigation session byte cap"));}
            match out.write(bytes) { Ok(0)=>return Err(io::ErrorKind::WriteZero.into()),Ok(n)=>bytes=&bytes[n..],Err(e)=>return Err(e) }
        }
        Ok(())
    }
}
struct Slice<'a>{bytes:&'a mut[u8],len:usize}
impl Write for Slice<'_> {
    fn write(&mut self,bytes:&[u8])->io::Result<usize>{let end=self.len.checked_add(bytes.len()).filter(|n|*n<=self.bytes.len()).ok_or_else(||io::Error::other("Navigation framing cap"))?;self.bytes[self.len..end].copy_from_slice(bytes);self.len=end;Ok(bytes.len())}
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
pub fn initialize()->bool {
    if let Some(Some(t))=TRACE.get() {t.lose(8);t.frozen.store(true,Ordering::Release);return false;}
    let enabled=std::env::var_os("KOUPHONIC_NAVIGATION_TRACE").as_deref()==Some(std::ffi::OsStr::new("1"));
    if TRACE.set(enabled.then(||Trace::new(Instant::now()))).is_err(){return false;}
    record(Kind::Initialized,0,[std::process::id() as u64,1,0,0]);enabled
}
pub fn enabled()->bool { TRACE.get().is_some_and(Option::is_some) }
pub fn record(kind:Kind,request:u64,values:[u64;4]) {if let Some(Some(t))=TRACE.get(){t.record(kind,request,values);}}
pub fn marker(marker:Option<Marker>) {if let Some(Some(t))=TRACE.get(){t.marker(marker);}}
pub fn readiness(row:bool,footer:bool) {if let Some(Some(t))=TRACE.get(){t.readiness(row,footer);}}
pub fn after_rendering_observed_after_publication(){if let Some(Some(t))=TRACE.get(){t.after_rendering();}}
pub fn checkpoint(out:&mut impl Write)->io::Result<()>{match TRACE.get(){Some(Some(t))=>t.export(out),_=>Err(io::Error::other("Navigation trace disabled"))}}
pub fn losses()->[u64;10]{TRACE.get().and_then(Option::as_ref).map_or([0;10],Trace::losses)}
pub fn request_kind(r:&crate::worker::collections::Request)->u64 {
    use crate::worker::collections::{Request as R,selection::Request as S};
    match r {R::Selection(S::OpenScope{..})=>1,R::Selection(S::Summary(_))=>2,R::Selection(S::BuildScope(_))=>3,R::Selection(S::FieldPage{..})=>4,R::FieldGroups{..}=>5,R::GroupsSelection(_)=>6,R::Selection(S::InspectPoint{..})=>7,_=>0}
}
#[cfg(test)]
#[path="../../dev/tests/navigation_timing.rs"]
mod tests;

//! GPL-3.0-only. Selected WavPack PCM data and immutable pool/physical-allocation identity.
//! Generic pool roots/entries, Buffer/Ref controls and COW successors remain separate.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const OWNER:usize=56;
pub const FOOTER:usize=56;
pub const LOGICAL_MAX:usize=600064;
pub const DATA_MAX:usize=LOGICAL_MAX+FOOTER;
pub const POOLS:usize=3;
pub const DATA:usize=36;
pub const GRANT:usize=DATA*DATA_MAX+POOLS*OWNER;
unsafe extern "C"{
 fn kp_wavpack_pcm_sizes_v1(out:*mut[u32;12])->i32;
 #[cfg(test)]pub fn kp_wavpack_pcm_frame_v1(ctx:*mut ffmpeg_sys_next::AVCodecContext,frame:*mut ffmpeg_sys_next::AVFrame,samples:u32,channels:u32,width:u32)->i32;
}
pub fn sizes()->Result<(),Fault>{let mut v=[48,1,0,0,0,0,0,0,0,0,0,0];if unsafe{kp_wavpack_pcm_sizes_v1(&mut v)}!=0||v!=[48,1,56,56,600064,600120,3,36,21604488,24,150000,18]{return Err(Fault::new(POISONED,"WavPack PCM native layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Pool{pub ticket:Ticket,pub nonce:u64,pub parent:usize,pub logical:usize,pub serial:u32}
impl Pool{pub const ZERO:Self=Self{ticket:Ticket::ZERO,nonce:0,parent:0,logical:0,serial:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Block{pub ticket:Ticket,pub pool:u32,pub serial:u32}
impl Block{pub const ZERO:Self=Self{ticket:Ticket::ZERO,pool:0,serial:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct PcmPools{
 pub pools:[Pool;POOLS],pub data:[Block;DATA],pub next_serial:u32,
 pub pool_creates:u64,pub pool_frees:u64,pub data_creates:u64,pub data_frees:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub peak_bytes:usize,pub peak_data:usize,pub peak_pools:usize,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl PcmPools{
 pub const ZERO:Self=Self{pools:[Pool::ZERO;POOLS],data:[Block::ZERO;DATA],next_serial:0,pool_creates:0,pool_frees:0,data_creates:0,data_frees:0,rollbacks:0,pending_frees:0,peak_bytes:0,peak_data:0,peak_pools:0,primary:None,retirement:None,retirement_failed:false};
 pub fn owner_counts(&self)->(usize,usize,usize){self.pools.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn data_counts(&self)->(usize,usize,usize){self.data.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn counts(&self)->(usize,usize,usize){let a=self.owner_counts();let b=self.data_counts();(a.0+b.0,a.1+b.1,a.2+b.2)}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)}
}
impl Default for PcmPools{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.wavpack_pcm.primary.or(if cleanup{c.wavpack_pcm.retirement}else{None})}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"WavPack PCM commit invariant",4=>"WavPack PCM rollback invariant",6=>"WavPack PCM credit invariant",99=>"WavPack PCM callback panic",_=>"WavPack PCM original ticket invariant"});c.faulted=true;if cleanup{c.wavpack_pcm.retirement_failed=true;c.wavpack_pcm.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.wavpack_pcm.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,parent:usize)->bool{crate::common_root::matches(c,g,n,parent)&&c.common.phase==3}
fn pool(c:&Counts,n:u64,parent:usize,key:u32)->Option<usize>{c.wavpack_pcm.pools.iter().position(|p|key!=0&&p.serial==key&&p.nonce==n&&p.parent==parent)}
fn index(c:&Counts,n:u64,parent:usize,site:u32,key:u32)->Option<usize>{if site==64{pool(c,n,parent,key)}else{c.wavpack_pcm.data.iter().position(|d|key!=0&&d.serial==key&&pool(c,n,parent,d.pool).is_some())}}
fn get(c:&Counts,site:u32,i:usize)->Ticket{if site==64{c.wavpack_pcm.pools[i].ticket}else{c.wavpack_pcm.data[i].ticket}}
fn put(c:&mut Counts,site:u32,i:usize,t:Ticket){if site==64{c.wavpack_pcm.pools[i].ticket=t}else{c.wavpack_pcm.data[i].ticket=t}}
fn valid(t:Ticket,a:u32,p:usize,b:usize,faulted:bool)->bool{t.counts.bytes==b&&b>0&&match a{3=>t.status==1&&p!=0,4=>t.status==1&&p==0,5=>faulted&&matches!(t.status,1|2)&&t.pointer==p&&p!=0,6=>t.status==2&&t.pointer==p&&p!=0,_=>false}}
type Stamp=([Pool;POOLS],[Block;DATA],u32);
fn stamp(c:&Counts)->Stamp{(c.wavpack_pcm.pools,c.wavpack_pcm.data,c.wavpack_pcm.next_serial)}
fn trim(c:&mut Counts){for i in 0..POOLS{let p=c.wavpack_pcm.pools[i];if p.ticket.counts.retired()&&!c.wavpack_pcm.data.iter().any(|d|d.pool==p.serial&&!d.ticket.counts.retired()){c.wavpack_pcm.pools[i]=Pool::ZERO;}}}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null()||!matches!(site,64|65){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||active.get()!=Some(stamp(&c)){return POISONED;}if a!=2{let Some(i)=index(&c,n,parent,site,key)else{return POISONED;};let mut t=get(&c,site,i);if !(valid(t,a,p,b,c.faulted)||(a==3&&t.status==2&&t.pointer==p&&t.counts.bytes==b)){return POISONED;}if matches!(a,4|5|6){t.status=3;put(&mut c,site,i,t);if a==5{c.wavpack_pcm.pending_frees+=1;}if a==6{if site==64{c.wavpack_pcm.pool_frees+=1;}else{c.wavpack_pcm.data_frees+=1;}}}}else if !current(&c,g,n,parent){return POISONED;}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||!matches!(a,2..=6){return POISONED;}
  if a==2{if !current(&c,g,n,parent){return POISONED;}if site==64{if key!=0||b!=OWNER||p==0||p>LOGICAL_MAX||p%64!=0{return POISONED;}}else{let Some(i)=pool(&c,n,parent,key)else{return POISONED;};let o=c.wavpack_pcm.pools[i];if o.ticket.status!=2||o.ticket.pointer!=p||b!=o.logical+FOOTER{return POISONED;}}}
  else{let Some(i)=index(&c,n,parent,site,key)else{return POISONED;};if !valid(get(&c,site,i),a,p,b,c.faulted){return POISONED;}}
  let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL,site),5=>hook(&AFTER_PENDING_FREE,site),6=>hook(&AFTER_FREE,site),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&site==65&&crate::s1a_verification::after_wavpack_pcm_free(g);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if !current(&c,g,n,parent){return POISONED;}if c.faulted{
   // This reservation failed because an earlier retirement poisoned the owner.
   // Capture that cause before a native ENOMEM translation can hide it. Genuine
   // malloc NULL/rollback paths do not enter this blocked-reservation branch.
   if let Some(e)=c.first_codec_retirement.or(c.wavpack_pcm.retirement){c.wavpack_pcm.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;
  }
  #[cfg(test)]let refuse=take(&REFUSE_RESERVE,site);#[cfg(not(test))]let refuse=false;
  let pending=c.wavpack_pcm.counts().2!=0;
  let at=if site==64{c.wavpack_pcm.pools.iter().position(|r|r.serial==0)}else{c.wavpack_pcm.data.iter().position(|r|r.ticket.counts.retired())};
  if refuse||pending||at.is_none()||c.wavpack_pcm.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"WavPack PCM allocation grant");c.wavpack_pcm.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.wavpack_pcm.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{let e=Fault::new(LIMIT,"WavPack PCM serial exhausted");c.wavpack_pcm.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;};let new_key=serial<<8;let i=at.unwrap();c.wavpack_pcm.next_serial=serial;
  if site==64{c.wavpack_pcm.pools[i]=Pool{ticket:Ticket::reserve(b),nonce:n,parent,logical:p,serial:new_key};}else{c.wavpack_pcm.data[i]=Block{ticket:Ticket::reserve(b),pool:key,serial:new_key};}
  c.wavpack_pcm.peak_bytes=c.wavpack_pcm.peak_bytes.max(c.wavpack_pcm.counts().0);c.wavpack_pcm.peak_data=c.wavpack_pcm.peak_data.max(c.wavpack_pcm.data_counts().1);c.wavpack_pcm.peak_pools=c.wavpack_pcm.peak_pools.max(c.wavpack_pcm.owner_counts().1);
  let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&BEFORE_ALLOC,site);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{new_key}else{POISONED};
 }
 let Some(i)=index(&c,n,parent,site,key)else{return POISONED;};let mut t=get(&c,site,i);if !valid(t,a,p,b,c.faulted){return POISONED;}
 match a{
  3=>{t.pointer=p;put(&mut c,site,i,t);#[cfg(test)]let refuse=take(&REFUSE_COMMIT,site);#[cfg(not(test))]let refuse=false;if c.faulted||refuse{return fail(&mut c,a,false);}t.status=2;t.counts.pending=0;put(&mut c,site,i,t);if site==64{c.wavpack_pcm.pool_creates+=1;}else{c.wavpack_pcm.data_creates+=1;}let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&AFTER_COMMIT,site);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if c.generation==g&&index(&c,n,parent,site,key)==Some(i)&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,site);#[cfg(not(test))]let refuse=false;if refuse{t.status=3;put(&mut c,site,i,t);return fail(&mut c,a,true);}put(&mut c,site,i,Ticket::ZERO);if site==65{c.wavpack_pcm.data[i]=Block::ZERO;}c.wavpack_pcm.rollbacks+=1;},
  5=>{t.status=3;put(&mut c,site,i,t);c.wavpack_pcm.pending_frees+=1;c.wavpack_pcm.retirement_failed=true;},
  6=>{if site==64{c.wavpack_pcm.pool_frees+=1;}else{c.wavpack_pcm.data_frees+=1;}#[cfg(test)]let refuse=take(&REFUSE_CREDIT,site);#[cfg(not(test))]let refuse=false;if refuse||refused{t.status=3;put(&mut c,site,i,t);return fail(&mut c,a,true);}put(&mut c,site,i,Ticket::ZERO);if site==65{c.wavpack_pcm.data[i]=Block::ZERO;}},_=>unreachable!()
 }
 trim(&mut c);0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>,site:u32){let f=h.with(|v|{let mut v=v.borrow_mut();if v.as_ref().is_some_and(|x|x.0==site){v.take().map(|x|x.1)}else{None}});if let Some(f)=f{f();}}
#[cfg(test)]fn take(v:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{v.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}

//! GPL-3.0-only. Original FormatContextInternal containing-root ticket only.
//! Packet104 roots/options/streams/metadata/codec/demux children are not included.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ptr;
unsafe extern "C" {
    fn kp_format_root_size() -> u32;
}
pub fn root_bytes() -> usize {
    unsafe { kp_format_root_size() as usize }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct FormatCounts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl FormatCounts {
    pub const ZERO: Self = Self {
        bytes: 0,
        count: 0,
        pending: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
    pub fn retired(self) -> bool {
        self.bytes == 0 && self.count == 0 && self.pending == 0
    }
}
impl Ledger {
    fn reserve_format(&self, g: u64) -> Result<(), Fault> {
        if root_bytes() != 632 {
            return Err(Fault::new(POISONED, "Format root layout mismatch"));
        }
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Format ledger poisoned"))?;
        if c.generation != g || c.faulted || !c.format.retired() {
            return Err(Fault::new(LIMIT, "Format root grant"));
        }
        c.format.bytes = 632;
        c.format.count = 1;
        c.format.pending = 1;
        c.format.peak_bytes = 632;
        c.format.peak_count = 1;
        Ok(())
    }
    fn commit_format(&self, g: u64) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || c.generation != g
            || c.faulted
            || c.format.bytes != 632
            || c.format.count != 1
            || c.format.pending != 1
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "Format root commit invariant"));
        }
        c.format.pending = 0;
        Ok(())
    }
    fn credit_format(&self, g: u64, pending: bool, refuse: bool) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if refuse
            || c.generation != g
            || c.format.bytes != 632
            || c.format.count != 1
            || c.format.pending != usize::from(pending)
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "Format root credit invariant"));
        }
        c.format.bytes = 0;
        c.format.count = 0;
        c.format.pending = 0;
        Ok(())
    }
}
// Preserve the post-native observation and recover its underlying field on poison.
fn owned_open_entered(l:&Ledger)->bool{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.reqopt_open.entered!=0}
pub(crate) struct FormatRoot {
    pointer: *mut sys::AVFormatContext,
    owner: Owner,
    charged: bool,
    opened: bool,
    packet_nonce:u64,
}
unsafe impl Send for FormatRoot {}
impl FormatRoot {
    pub fn new(owner: Owner) -> Result<Self, Fault> {
        owner.ledger.reserve_format(owner.generation)?;
        #[cfg(test)]
        BEFORE_ALLOC.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        let input = match crate::format_packets::issue(owner) {
            Ok(input) => input,
            Err(error) => { let _=owner.ledger.credit_format(owner.generation,true,false);return Err(error); }
        };
        let defaults=match crate::format_default::issue(owner) {
            Ok(v)=>v,
            Err(e)=>{let _=crate::format_packets::returned(owner,input.nonce,-22,0);let _=owner.ledger.credit_format(owner.generation,true,false);return Err(e);}
        };
        let mut pointer=ptr::null_mut();
        let code=unsafe { crate::format_default::kp_avformat_alloc_context_default_owned_v1(&input,&defaults,&mut pointer) };
        let child=crate::format_default::returned(owner,defaults,code,pointer as usize);
        let packets=crate::format_packets::returned(owner,input.nonce,code,pointer as usize);
        // A genuine earlier parent/Packet NULL remains primary over later child retirement.
        let constructed=if code == -12 && crate::format_default::ledger_fault(owner.ledger,false).is_none(){packets.and(child)}else{child.and(packets)};
        #[cfg(test)]
        AFTER_ALLOC.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        if pointer.is_null() {
            let credited=owner.ledger.credit_format(owner.generation, true, false);
            return constructed.and(credited).and(Err(Fault::new(LIMIT,"Format allocation")));
        }
        if let Err(error)=constructed {
            unsafe {sys::avformat_free_context(pointer);}
            #[cfg(test)] NATIVE_FREE_CALLS.with(|v|v.set(v.get()+1));
            let _=owner.ledger.credit_format(owner.generation,true,false);
            return Err(error);
        }
        if let Err(e) = owner.ledger.commit_format(owner.generation) {
            unsafe {
                sys::avformat_free_context(pointer);
            }
            #[cfg(test)]
            NATIVE_FREE_CALLS.with(|v| v.set(v.get() + 1));
            return Err(e); // allocated then refused: actual original free; pending charge pinned.
        }
        Ok(Self {
            pointer,
            owner,
            charged: true,
            opened: false,
            packet_nonce:0,
        })
    }
    pub fn bind_streams(&mut self,kind:u32)->Result<(),Fault>{crate::stream_objects::bind(self.owner,self.pointer,kind)}
    pub fn bind_packets(&mut self)->Result<(),Fault>{if self.packet_nonce!=0{return Err(Fault::new(POISONED,"Packet format already bound"));}crate::ogg_assembly::sizes()?;crate::ogg_controls::sizes()?;crate::ogg_structures::sizes()?;crate::packet_properties::sizes()?;crate::packet_skip::sizes()?;crate::frame_descriptor::sizes()?;crate::frame_array::sizes()?;crate::frame_backing::sizes()?;self.packet_nonce=crate::packet_payload::bind(self.owner,self.pointer)?;Ok(())}
    #[cfg(test)] pub fn test_opened(&self)->bool{self.opened}
    pub fn as_ptr(&self) -> *mut sys::AVFormatContext {
        self.pointer
    }
    pub unsafe fn open(
        &mut self,
        format: *const sys::AVInputFormat,
        options: *mut *mut sys::AVDictionary,
    ) -> Result<i32,Fault> {
        // The matched API can consume/free this original context and return NULL.
        // Charge remains until its call returns and this original owner retires.
        #[cfg(test)] BEFORE_URL_ISSUE.with(|h|{if let Some(f)=h.borrow_mut().take(){f(self.pointer)}});
        #[allow(unused_mut)]
        let mut input=crate::format_url::issue(self.owner,self.pointer as usize)?;
        let mut entered=0;
        let code=unsafe{crate::format_url::kp_avformat_open_input_empty_url_owned_v1(&input,&mut self.pointer,format,options,&mut entered)};
        self.opened=entered!=0;
        #[cfg(test)] BEFORE_URL_RETURN.with(|h|{if let Some(f)=h.borrow_mut().take(){f(&mut input,code)}});
        #[cfg(feature="backend-verification")]crate::url_verification::before_return(&mut input,code);
        let completed=crate::format_url::returned(self.owner,input,code,self.pointer as usize);
        // Native failure keeps its operational cause; primary ledger/source checks
        // and independent retirement faults remain with the caller/original owner.
        #[cfg(test)]
        if self.pointer.is_null() {
            CONSUMED_OPEN_NULL.with(|v| v.set(v.get() + 1));
        }
        if code>=0{completed?;}
        Ok(code)
    }
    pub unsafe fn open_owned(&mut self,format:*const sys::AVInputFormat)->Result<i32,Fault>{
        let result=unsafe{crate::reqopt_open_native::open(self.owner,&mut self.pointer,format)};
        self.opened=owned_open_entered(self.owner.ledger);
        #[cfg(test)]if self.pointer.is_null(){CONSUMED_OPEN_NULL.with(|v|v.set(v.get()+1));}
        result.map(|v|v.0)
    }
    pub fn retire(&mut self) -> Result<(), Fault> {
        if !self.charged {
            return Ok(());
        }
        self.charged = false;
        let mut pointer = std::mem::replace(&mut self.pointer, ptr::null_mut());
        if !pointer.is_null() {
            unsafe {
                if self.opened {
                    sys::avformat_close_input(&mut pointer);
                } else {
                    sys::avformat_free_context(pointer);
                }
            }
            #[cfg(test)]
            NATIVE_FREE_CALLS.with(|v| v.set(v.get() + 1));
        }
        #[cfg(test)]
        AFTER_FREE.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        #[cfg(feature = "backend-verification")]
        let refuse = crate::s1a_verification::after_format_free(self.owner.generation);
        #[cfg(not(feature = "backend-verification"))]
        let refuse = false;
        #[cfg(test)]
        let refuse = refuse | REFUSE_CREDIT.with(|v| v.replace(false));
        let indexes=crate::mov_index::parent_freed(self.owner.ledger);
        let tables=crate::demux_tables::parent_freed(self.owner.ledger);
        let mov_private=crate::mov_stream_private::parent_freed(self.owner.ledger);
        let private=crate::format_private::parent_freed(self.owner.ledger);
        let streams=crate::stream_objects::parent_freed(self.owner);
        let packet=crate::packet_payload::parent_freed(self.owner,self.packet_nonce);
        let packet_roots=crate::format_packets::ledger_fault(self.owner.ledger,true);
        let default=crate::format_default::ledger_fault(self.owner.ledger,true);
        let url=crate::format_url::ledger_fault(self.owner.ledger,true);
        let format=self.owner.ledger.credit_format(self.owner.generation,false,refuse);
        tables?;mov_private?;private?;streams?;indexes?;packet?;if let Some(error)=packet_roots.or(default).or(url){return Err(error);}format
    }
}
impl Drop for FormatRoot {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}
#[cfg(test)]
std::thread_local! {
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static CONSUMED_OPEN_NULL:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static NATIVE_FREE_CALLS:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}

#[cfg(test)]std::thread_local!{
 pub static BEFORE_URL_ISSUE:std::cell::RefCell<Option<Box<dyn FnOnce(*mut sys::AVFormatContext)>>>=const{std::cell::RefCell::new(None)};
 pub static BEFORE_URL_RETURN:std::cell::RefCell<Option<Box<dyn FnOnce(&mut crate::format_url::Input,i32)>>>=const{std::cell::RefCell::new(None)};
}

#[cfg(test)]mod format_open_projection_tests{use super::*;include!("format_open_projection_tests.rs");}

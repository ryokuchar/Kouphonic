//! Owned, same-Rust-link source finalization. These types are NOT a C/DLL ABI.
//! OriginalJoin can only follow the actual supplied JoinHandle::join. The unsafe
//! source constructor is the audited host ownership boundary, not an admission.
use kouphonic_ffmpeg_abi::Source;
use std::{mem::ManuallyDrop,thread::{JoinHandle,ThreadId}};

pub struct OriginalJoin {thread:ThreadId,clean:bool}
impl OriginalJoin {
    pub fn join(handle:JoinHandle<bool>)->Self {
        let thread=handle.thread().id();let clean=matches!(handle.join(),Ok(true));Self{thread,clean}
    }
    pub fn clean(&self)->bool{self.clean}
    pub fn owns_original<T>(&self,source:&ClosedOriginal<T>)->bool{self.clean&&self.thread==source.thread}
    /// Consume and actually destroy the original closed host bundle after its
    /// original worker has joined. Failure preserves the entire original owner.
    pub fn retire<T>(&self,mut source:ClosedOriginal<T>)->Result<RetiredSource,ClosedOriginal<T>>{
        if !self.owns_original(&source){return Err(source);}
        let source_record=source.source;let native_id=source.native_id;let thread=source.thread;
        // SAFETY: this value was initialized once and is taken exactly once.
        let original=unsafe{ManuallyDrop::take(&mut source.payload)};drop(original);
        Ok(RetiredSource{source:source_record,native_id,thread})
    }
}
/// Drop deliberately retains the original bundle. Only retire after actual join
/// destroys it. Failed close, panic, foreign join or abandoned handle cannot free
/// a callback that might still be used by native state.
pub struct ClosedOriginal<T>{payload:ManuallyDrop<T>,source:Source,native_id:u64,thread:ThreadId}
impl<T> ClosedOriginal<T>{
    /// # Safety
    /// The supplied payload must own the SAME original stable Source.context and
    /// its original File/event/cancellation/reservation/module fences. The exact
    /// original native close must already have succeeded. Before retire, the host
    /// must prove all source-affecting strong/Weak aliases are gone and preserve
    /// module references through destruction/release. This constructor supplies
    /// no native authority and must never be used as a scalar receipt setter.
    pub unsafe fn from_closed_original(payload:T,source:Source,native_id:u64)->Self{
        Self{payload:ManuallyDrop::new(payload),source,native_id,thread:std::thread::current().id()}
    }
    /// # Safety
    /// Inspect only the original closed bundle's retirement conditions. Do not
    /// replace/move its context or original resources, or manufacture aliases
    /// that outlive retirement. The audited producer retains this obligation.
    pub unsafe fn original_mut_unchecked(&mut self)->&mut T{&mut self.payload}
}
impl<T> Drop for ClosedOriginal<T>{fn drop(&mut self){/* Fail closed: ManuallyDrop retains T. */}}
/// Non-Clone, field-private result of actual joined-thread ownership destruction.
pub struct RetiredSource{source:Source,native_id:u64,thread:ThreadId}
impl RetiredSource{
    pub fn matches(&self,source:Source,native_id:u64,thread:ThreadId)->bool{
        self.native_id==native_id&&self.thread==thread&&self.source.size==source.size&&
        self.source.flags==source.flags&&self.source.context==source.context&&self.source.length==source.length&&
        matches!((self.source.read_at,source.read_at),(Some(a),Some(b))if std::ptr::fn_addr_eq(a,b))
    }
}

mod split;
pub use split::{ClosedCallback,RetiredCallback,RetiredBeforeJoin};

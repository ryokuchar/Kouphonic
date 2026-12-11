//! Original callback and Entry File retirement precede, but never replace, join.
use super::*;
use std::{fs::File,sync::{Arc,Weak}};

/// Native close has succeeded; only the original worker may destroy this actual
/// callback bundle. An owned Weak pins the original File allocation against ABA
/// while allowing the registered Entry to become its sole strong owner.
pub struct ClosedCallback<T>{payload:ManuallyDrop<T>,source:Source,native_id:u64,thread:ThreadId,file:Weak<File>}
impl<T> ClosedCallback<T>{
    /// # Safety
    /// The payload owns the SAME original stable Source.context, File/event,
    /// cancellation and reservation whose native close and synchronous I/O have
    /// actually completed. `file` must be that callback's original File Arc.
    /// Prove all non-File source-affecting strong/Weak aliases have retired
    /// before retire_on_original; only the registered File may remain shared.
    /// Preserve module references through final join/release. This same-link
    /// ownership boundary grants no registration, publication or C ABI permit.
    pub unsafe fn from_closed_original(payload:T,source:Source,native_id:u64,file:&Arc<File>)->Self{
        Self{payload:ManuallyDrop::new(payload),source,native_id,thread:std::thread::current().id(),file:Arc::downgrade(file)}
    }
    pub fn matches_original(&self,source:Source,native_id:u64,thread:ThreadId)->bool{
        same(self.source,source)&&self.native_id==native_id&&self.thread==thread
    }
    pub fn matches_file(&self,file:&Arc<File>)->bool{self.file.as_ptr()==Arc::as_ptr(file)}
    pub fn retire_on_original(mut self)->Result<RetiredCallback,Self>{
        if self.thread!=std::thread::current().id(){return Err(self);}
        // SAFETY: initialized once; take once. Destructor must actually return.
        drop(unsafe{ManuallyDrop::take(&mut self.payload)});
        Ok(RetiredCallback{source:self.source,native_id:self.native_id,thread:self.thread,file:Some(self.file.clone())})
    }
}
impl<T> Drop for ClosedCallback<T>{fn drop(&mut self){/* uncertain callback destruction retains T */}}
/// Non-Clone physical callback-destruction receipt, still holding original File
/// backing through Weak. This receipt cannot release Rc6 or certify a join.
pub struct RetiredCallback{source:Source,native_id:u64,thread:ThreadId,file:Option<Weak<File>>}
impl RetiredCallback{
    pub fn matches_original(&self,source:Source,native_id:u64,thread:ThreadId)->bool{
        same(self.source,source)&&self.native_id==native_id&&self.thread==thread
    }
    /// Consume the exact original Entry File. Wrong thread/file or any remaining
    /// strong/Weak alias returns BOTH original owners, permitting safe retry.
    pub fn retire_file(mut self,mut file:Arc<File>)->Result<RetiredBeforeJoin,(Self,Arc<File>)>{
        if self.thread!=std::thread::current().id()||self.file.as_ref().is_none_or(|w|w.as_ptr()!=Arc::as_ptr(&file)){
            return Err((self,file));}
        drop(self.file.take());
        if Arc::get_mut(&mut file).is_none(){
            self.file=Some(Arc::downgrade(&file));return Err((self,file));}
        // Atomic uniqueness proves no other strong OR Weak can revive this File.
        // Its original handle/backing is destroyed here, before any join proof.
        drop(file);
        Ok(RetiredBeforeJoin{source:self.source,native_id:self.native_id,thread:self.thread})
    }
}
/// Callback, File/event/cancellation/token are gone. Metadata alone survives to
/// the actual matching original worker join; it owns no source strong/Weak root.
pub struct RetiredBeforeJoin{source:Source,native_id:u64,thread:ThreadId}
impl OriginalJoin{
    pub fn finish_pre_retired(&self,retired:RetiredBeforeJoin)->Result<RetiredSource,RetiredBeforeJoin>{
        if !self.clean||self.thread!=retired.thread{return Err(retired);}
        Ok(RetiredSource{source:retired.source,native_id:retired.native_id,thread:retired.thread})
    }
}
fn same(a:Source,b:Source)->bool{
    a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&
    matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))
}

impl RetiredBeforeJoin {
    /// # Safety
    /// `permit` must be the SAME original non-Clone task retirement permit,
    /// authenticated against this source's captured task allocation/full stamp.
    /// Its original decoder has returned, original output actually joined and
    /// finalizer returned all source-affecting owners; this exact callback/File
    /// have already been destroyed. Remaining Port/control roots must be signal
    /// only and unable to access source I/O. Preserve modules through release.
    /// This audited same-Rust-link boundary is not an external ABI/admission.
    pub unsafe fn finish_original_task<T>(self,permit:T)->Result<RetiredSource,(Self,T)>{
        if self.thread!=std::thread::current().id(){return Err((self,permit));}
        drop(permit);
        Ok(RetiredSource{source:self.source,native_id:self.native_id,thread:self.thread})
    }
}

impl RetiredBeforeJoin {
    /// # Safety
    /// `inspection` is the owned original synchronous inspection completion.
    /// Native close and every callback/I/O owner have returned; its original
    /// callback/File are physically destroyed. No output/decoder borrow of that
    /// inspection File exists. A separately verified registration File may pin
    /// the same object but cannot revive this native callback allocation.
    /// Preserve original modules through native receipt release. Same-link only.
    pub unsafe fn finish_original_inspection<T>(self,inspection:T)->Result<RetiredSource,(Self,T)>{
        if self.thread!=std::thread::current().id(){return Err((self,inspection));}
        drop(inspection);Ok(RetiredSource{source:self.source,native_id:self.native_id,thread:self.thread})
    }
}

impl RetiredBeforeJoin{
 /// # Safety
 /// The owned permit authenticates destruction of the same original decoder
 /// Box on its task/source thread, after known native close and actual I/O
 /// return. Its callback and separate native File/event/token are physically
 /// destroyed. Remaining Entry/output leases use an independently verified
 /// File allocation and cannot revive that callback. Keep original modules
 /// pinned. This is private same-link source retirement, not task completion,
 /// output consumption, startup/resource admission or an external lifecycle ABI.
 pub unsafe fn finish_original_decoder<T>(self,permit:T)->Result<RetiredSource,(Self,T)>{
  if self.thread!=std::thread::current().id(){return Err((self,permit));}
  drop(permit);Ok(RetiredSource{source:self.source,native_id:self.native_id,thread:self.thread})
 }
}

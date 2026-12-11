//! Same original registered Entry, callback and File. No source/PCM admission.
use super::*;
use kouphonic_ffmpeg_host::source_final::{ClosedCallback,RetiredCallback,RetiredBeforeJoin};
use kouphonic_ffmpeg_abi::Source;
use std::{fs::File,sync::Weak,thread::ThreadId};

/// The existing unique diagnostic Arc is the Entry's allocation-bound marker.
/// Its owned clone makes ordinary unregister refuse while this token is live.
/// No Entry layout, new marker allocation, or scalar identity setter is needed.
#[cfg(feature="native-owner-hooks")]
pub(crate) struct EntryCallbackToken{
    identity:pcm::Identity,decode_generation:u64,marker:Option<Arc<Mutex<Option<Diagnostic>>>>,
    file:Option<Weak<File>>,source:Source,native_id:u64,thread:ThreadId,
}
/// Reserved before SourceGuard/lease activation. Owns only cleanup, never work.
pub(crate) struct EntryCleanupReservation {
    // The original marker remains pinned for detached retirement as well.
    #[cfg_attr(not(feature="native-owner-hooks"), allow(dead_code))]
    identity:pcm::Identity,
    #[cfg_attr(not(feature="native-owner-hooks"), allow(dead_code))]
    decode_generation:u64,
    #[cfg_attr(not(feature="native-owner-hooks"), allow(dead_code))]
    marker:Arc<Mutex<Option<Diagnostic>>>,
    file:Weak<File>,length:u64,thread:ThreadId,
}
impl EntryCleanupReservation {
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn bind_original(self,source:Source,native_id:u64,file:&Arc<File>)
        ->std::result::Result<EntryCallbackToken,Refused<Self>> {
        if self.thread!=std::thread::current().id()||native_id==0||source.size!=size_of::<Source>()as u32||
            source.flags!=0||source.context.is_null()||source.read_at.is_none()||source.length!=self.length||
            self.file.as_ptr()!=Arc::as_ptr(file){return Err(Refused{error:stale(),original:self});}
        Ok(EntryCallbackToken{identity:self.identity,decode_generation:self.decode_generation,marker:Some(self.marker),
            file:Some(self.file),source,native_id,thread:self.thread})
    }
}
#[cfg(feature="native-owner-hooks")]
pub(crate) struct RegisteredClosedCallback<T>{token:EntryCallbackToken,callback:ClosedCallback<T>}
#[cfg(feature="native-owner-hooks")]
pub(crate) struct RegisteredRetiredCallback{token:EntryCallbackToken,callback:RetiredCallback}
pub(crate) struct Refused<T>{pub error:Error,pub original:T}
#[cfg(feature="native-owner-hooks")]
impl EntryCallbackToken{
    pub(crate) fn bind_closed<T>(mut self,callback:ClosedCallback<T>)->std::result::Result<RegisteredClosedCallback<T>,Refused<(Self,ClosedCallback<T>)>>{
        let matches=self.thread==std::thread::current().id()&&callback.matches_original(self.source,self.native_id,self.thread)&&
            self.file.as_ref().is_some_and(|w|w.upgrade().is_some_and(|f|callback.matches_file(&f)));
        if !matches{return Err(Refused{error:stale(),original:(self,callback)});}
        // ClosedCallback now holds the same allocation-pinning Weak.
        drop(self.file.take());Ok(RegisteredClosedCallback{token:self,callback})
    }
}
#[cfg(feature="native-owner-hooks")]
impl<T> RegisteredClosedCallback<T>{
    pub(crate) fn retire_on_original(self)->std::result::Result<RegisteredRetiredCallback,Self>{
        let Self{token,callback}=self;
        match callback.retire_on_original(){Ok(callback)=>Ok(RegisteredRetiredCallback{token,callback}),
            Err(callback)=>Err(Self{token,callback})}
    }
}
impl<A:Authority> DecoderProvider<A>{
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn unregister_original_entry(&mut self,identity:pcm::Identity)->Result<()>{
        let slot=self.entries.iter().position(|e|e.as_ref().is_some_and(|e|e.segment.identity==identity)).ok_or_else(stale)?;
        let e=self.entries[slot].as_mut().unwrap();
        if Arc::get_mut(&mut e.inspected.file).is_none()||Arc::get_mut(&mut e.diagnostic).is_none()||Arc::get_mut(&mut e.completion).is_none()||
            Arc::get_mut(&mut e.optional_completion).is_none()||Arc::get_mut(&mut e.header_gain).is_none(){return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original Entry strong/Weak roots retained"));}
        drop(self.entries[slot].take());Ok(())
    }

    /// Bind while current authority is valid. Later authority revocation blocks
    /// new work but does not revoke this exact original owned cleanup right.
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn bind_entry_callback(&mut self,s:&worker::Segment,source:Source,native_id:u64,
        file:&Arc<File>)->Result<EntryCallbackToken>{
        let reservation=self.reserve_entry_cleanup(s)?;
        reservation.bind_original(source,native_id,file).map_err(|r|r.error)
    }
    pub(crate) fn reserve_entry_cleanup(&mut self,s:&worker::Segment)->Result<EntryCleanupReservation>{
        let entry=self.entry(s)?;
        validate_authority(&self.authority,s)?;check_pinned(&entry.inspected.file,&entry.inspected.observation)?;
        if self.active.load(Ordering::Acquire){return Err(stale());}
        let entry=self.entries.iter_mut().flatten().find(|e|e.segment.identity==s.identity).ok_or_else(stale)?;
        if Arc::get_mut(&mut entry.diagnostic).is_none(){return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Entry cleanup marker remains owned"));}
        Ok(EntryCleanupReservation{identity:s.identity,decode_generation:s.decode_generation,marker:entry.diagnostic.clone(),
            file:Arc::downgrade(&entry.inspected.file),length:entry.inspected.observation.size,thread:std::thread::current().id()})
    }
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn unregister_retired_callback(&mut self,identity:pcm::Identity,mut original:RegisteredRetiredCallback)
        ->std::result::Result<RetiredBeforeJoin,Refused<RegisteredRetiredCallback>>{
        let fail=|error,original|Err(Refused{error,original});
        if original.token.thread!=std::thread::current().id()||original.token.identity!=identity||
            !original.callback.matches_original(original.token.source,original.token.native_id,original.token.thread){return fail(stale(),original);}
        let Some(slot)=self.entries.iter().position(|e|e.as_ref().is_some_and(|e|e.segment.identity==identity))else{return fail(stale(),original)};
        let entry=self.entries[slot].as_mut().unwrap();
        if entry.segment.decode_generation!=original.token.decode_generation||original.token.marker.as_ref().is_none_or(|m|!Arc::ptr_eq(m,&entry.diagnostic)){
            return fail(stale(),original);}
        // Cleanup authenticates the saved original token, not a fresh membership
        // grant. No callback/join/native destructor runs while authority is held.
        drop(original.token.marker.take());
        if Arc::get_mut(&mut entry.diagnostic).is_none()||Arc::get_mut(&mut entry.completion).is_none()||
            Arc::get_mut(&mut entry.optional_completion).is_none()||Arc::get_mut(&mut entry.header_gain).is_none(){
            original.token.marker=Some(entry.diagnostic.clone());
            return fail(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original Entry roots remain owned"),original);}
        let mut entry=self.entries[slot].take().unwrap();
        let file=entry.inspected.file;
        let RegisteredRetiredCallback{token,callback}=original;
        match callback.retire_file(file){
            Ok(retired)=>{drop(token);Ok(retired)} // remaining original Entry fields drop before return
            Err((callback,file))=>{
                entry.inspected.file=file;let mut token=token;token.marker=Some(entry.diagnostic.clone());self.entries[slot]=Some(entry);
                fail(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original Entry File strong/Weak owner retained"),RegisteredRetiredCallback{token,callback})
            }
        }
    }
}

/// Distinct native File lifetime. Entry/output File remains independently pinned.
pub(crate) struct DetachedCallbackToken{entry:EntryCleanupReservation,file:Option<Weak<File>>,source:Source,id:u64,thread:ThreadId}
pub(crate) struct DetachedClosed<T>{token:DetachedCallbackToken,callback:ClosedCallback<T>}
impl EntryCleanupReservation{
 pub(crate) fn bind_detached(self,source:Source,id:u64,file:&Arc<File>,observation:&import_source::IdentifiedSource)->std::result::Result<DetachedCallbackToken,Refused<Self>>{
  let valid=self.thread==std::thread::current().id()&&id!=0&&source.size==size_of::<Source>()as u32&&source.flags==0&&source.read_at.is_some()&&!source.context.is_null()&&source.length==self.length&&observation.size==self.length&&
   self.file.upgrade().is_some_and(|original|!Arc::ptr_eq(&original,file)&&crate::platform::import_source::same_open_object(&original,file).unwrap_or(false)&&check_pinned(&original,observation).is_ok())&&check_pinned(file,observation).is_ok();
  if !valid{return Err(Refused{error:stale(),original:self});}
  let thread=self.thread;Ok(DetachedCallbackToken{entry:self,file:Some(Arc::downgrade(file)),source,id,thread})
 }
}
impl DetachedCallbackToken{
 pub(crate) fn bind_closed<T>(mut self,callback:ClosedCallback<T>)->std::result::Result<DetachedClosed<T>,Refused<(Self,ClosedCallback<T>)>>{
  if self.thread!=std::thread::current().id()||!callback.matches_original(self.source,self.id,self.thread)||self.file.as_ref().is_none_or(|w|w.upgrade().is_none_or(|f|!callback.matches_file(&f))){return Err(Refused{error:stale(),original:(self,callback)});}
  drop(self.file.take());Ok(DetachedClosed{token:self,callback})
 }
}
impl<T> DetachedClosed<T>{
 #[cfg(feature="native-owner-hooks")]
 pub(crate) fn entry_file_strong(&self)->usize{self.token.entry.file.strong_count()}
 pub(crate) fn retire_native(self,file:Arc<File>)->std::result::Result<(RetiredBeforeJoin,EntryCleanupReservation),Refused<(DetachedCallbackToken,RetiredCallback,Arc<File>)>>{
  let Self{token,callback}=self;
  // Caller has authenticated actual owned decoder destruction on this thread.
  let retired=match callback.retire_on_original(){Ok(r)=>r,Err(r)=>{std::mem::forget((token,r,file));panic!("Original decoder callback left its thread")}};
  match retired.retire_file(file){Ok(before)=>Ok((before,token.entry)),Err((retired,file))=>Err(Refused{error:failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original native File strong/Weak owner retained"),original:(token,retired,file)})}
 }
}

#[cfg(feature="native-owner-hooks")]
impl DetachedCallbackToken{
 pub(crate) fn resume_native(self,retired:RetiredCallback,file:Arc<File>)->std::result::Result<(RetiredBeforeJoin,EntryCleanupReservation),Refused<(Self,RetiredCallback,Arc<File>)>>{
  match retired.retire_file(file){Ok(before)=>Ok((before,self.entry)),Err((retired,file))=>Err(Refused{error:failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Original native File strong/Weak owner retained"),original:(self,retired,file)})}
 }
}

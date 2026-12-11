//! Fallible exact callback storage after the original provisional native charge.
//! No context exists until initialize returns the original stable Box.
use super::*;
use std::mem::MaybeUninit;
#[cfg(feature="native-owner-hooks")]
use std::mem::{align_of, size_of};
pub(super) struct CallbackStorage(Box<MaybeUninit<Callback>>);
impl CallbackStorage {
    pub(super) fn reserve()->Result<Self> {
        #[cfg(feature="native-owner-hooks")]
        native_final::continuation::callback_stage("request");
        let mut storage=Vec::<MaybeUninit<Callback>>::new();
        let reserved={
            #[cfg(feature="native-owner-hooks")]
            let _request=crate::native_owner_allocation::callback_request(std::alloc::Layout::new::<Callback>(),native_final::continuation::callback_null());
            storage.try_reserve_exact(1)
        };
        if reserved.is_err() {
            #[cfg(feature="native-owner-hooks")]
            native_final::continuation::callback_stage("refused");
            return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Callback storage reservation refused"));
        }
        if storage.capacity()!=1 {return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Callback storage capacity differs from one"));}
        storage.push(MaybeUninit::uninit());
        // SAFETY: length/capacity exactly one; scalar/one-element slice share
        // the allocation layout. No excess-capacity shrink or second request.
        Ok(Self(unsafe{Box::from_raw(Box::into_raw(storage.into_boxed_slice())as *mut MaybeUninit<Callback>)}))
    }
    pub(super) fn initialize(self,value:Callback)->Box<Callback> {
        let Self(mut storage)=self;storage.write(value);
        // SAFETY: fully initialized original Callback, identical unique layout
        // and allocator. Its address stays pinned through exact native close.
        unsafe{Box::from_raw(Box::into_raw(storage).cast::<Callback>())}
    }
}
#[cfg(feature="native-owner-hooks")]
pub(super) fn quote()->serde_json::Value {
    serde_json::json!({"callback_requested_bytes":size_of::<Callback>(),"callback_align":align_of::<Callback>(),"reservation_inline_bytes":size_of::<CallbackStorage>(),
        "already_in_host_callback_and_path_bytes":true,"scope":"Exact callback request only; do not add again to the native HostLayout group. Allocator/OS/Arc/capture/diagnostic/stack/native/process overhead remains separate."})
}

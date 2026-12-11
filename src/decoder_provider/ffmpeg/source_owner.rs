//! Shared ordinary/private native source Box plus PCM preparation.
//! Memory ownership is not source, native or task admission authority.
use super::*;
use std::mem::{MaybeUninit, size_of};
#[cfg(feature="native-owner-hooks")]
use std::mem::align_of;

pub(crate) struct SourceReservation<A:Authority> {
    storage: Box<MaybeUninit<FfmpegSource<A>>>,
    pcm: Storage,
    plan: StoragePlan,
}
impl<A:Authority+'static> SourceReservation<A> {
    pub(crate) fn reserve(segment:&worker::Segment,_fail:bool)->Result<Self> {
        assert_eq!(size_of::<FfmpegSource<A>>(),SOURCE_BOX_BYTES);
        let mut storage=Vec::<MaybeUninit<FfmpegSource<A>>>::new();
        let reserved={
            #[cfg(feature="native-owner-hooks")]
            let _request=crate::native_owner_allocation::inner_request(std::alloc::Layout::new::<FfmpegSource<A>>(),_fail);
            storage.try_reserve_exact(1)
        };
        // Error formatting is a separate diagnostic allocation, never charged
        // or injected as the exact inner storage request.
        reserved.map_err(|_|failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Inner source storage reservation refused"))?;
        if storage.capacity()!=1 {return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Inner source storage capacity differs from one"));}
        storage.push(MaybeUninit::uninit());
        // SAFETY: exactly one element/capacity; identical scalar/slice layout.
        // This does not shrink or request a second allocation.
        let storage=unsafe{Box::from_raw(Box::into_raw(storage.into_boxed_slice())as *mut MaybeUninit<FfmpegSource<A>>)};
        let plan=StoragePlan::new(segment)?;
        let pcm=plan.allocate(segment)?;
        #[cfg(feature="native-owner-hooks")]
        native_final::continuation::preparation_observed(segment,&plan);
        Ok(Self{storage,pcm,plan})
    }
    pub(crate) fn open(self,source:io::FileSource,binding:SourceBinding<A>,expected_pce:Option<adts_pce_capture::Expected>)->Result<Box<dyn worker::Source>> {
        if !self.plan.matches(&binding.segment){return Err(stale());}
        let Self{mut storage,pcm,plan:_}=self;
        let value=construct_source_with_pce(source,binding,expected_pce,pcm)?;
        storage.write(value);
        // SAFETY: initialized original FfmpegSource, same unique allocation,
        // layout and allocator. Trait unsizing allocates no storage.
        Ok(unsafe{Box::from_raw(Box::into_raw(storage).cast::<FfmpegSource<A>>())})
    }
}
#[cfg(feature="native-owner-hooks")]
pub(super) fn quote()->serde_json::Value {
    type A=super::super::symphonia::LayoutAuthority;
    serde_json::json!({"inner_requested_bytes":size_of::<FfmpegSource<A>>(),"inner_align":align_of::<FfmpegSource<A>>(),
        "inner_reservation_inline_bytes":size_of::<SourceReservation<A>>(),"outer_plus_inner_requested_bytes":SOURCE_BOX_BYTES+crate::playback::session::serial::native_decoder_owner_bytes(),
        "scope":"Shared native source Box and selected PCM reservation before source construction; provider frontdoor reserves before playback File/event/active permit. Other owners and complete quotas/process bounds remain separate."})
}

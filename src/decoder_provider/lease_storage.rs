//! Fallible storage for the original read-only output lease. No admission grant.
use super::*;
use std::mem::{MaybeUninit,size_of};

pub(super) const LEASE_BYTES:usize=size_of::<Pin<symphonia::LayoutAuthority>>();
pub(super) struct Reservation<A:Authority>{storage:Box<MaybeUninit<Pin<A>>>}
impl<A:Authority+'static> Reservation<A>{
    pub(super) fn reserve(_segment:&worker::Segment)->Result<Self>{
        assert_eq!(size_of::<Pin<A>>(),LEASE_BYTES);
        let mut values=Vec::<MaybeUninit<Pin<A>>>::new();
        let reserved={
            #[cfg(feature="native-owner-hooks")]
            let _request=crate::native_owner_allocation::lease_request(std::alloc::Layout::new::<Pin<A>>(),ffmpeg::native_final::continuation::lease_null(_segment));
            values.try_reserve_exact(1)
        };
        reserved.map_err(|_|failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Output lease storage reservation refused"))?;
        if values.capacity()!=1{return Err(failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Output lease storage capacity differs from one"));}
        values.push(MaybeUninit::uninit());
        // SAFETY: scalar and exact one-element slice have identical layouts.
        let storage=unsafe{Box::from_raw(Box::into_raw(values.into_boxed_slice())as *mut MaybeUninit<Pin<A>>)};
        Ok(Self{storage})
    }
    pub(super) fn install(mut self,value:Pin<A>)->Box<dyn worker::Lease>{
        self.storage.write(value);
        // SAFETY: initialized once, unique original allocation and allocator.
        unsafe{Box::from_raw(Box::into_raw(self.storage).cast::<Pin<A>>())}
    }
}

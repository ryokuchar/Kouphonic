//! One exact fallible continuation wrapper allocation, before File/SourceGuard.
//! This is requested storage ownership, not a native/process/stack memory bound.
use super::*;
use std::mem::MaybeUninit;
#[cfg(feature="native-owner-hooks")]
use std::mem::{align_of, size_of};

pub(crate) struct NativeDecoderReservation {
    storage: Box<MaybeUninit<OriginalNativeDecoder>>,
    binding: TaskBinding,
    segment: t::worker::Segment,
}
struct OriginalNativeDecoder {
    inner: Option<Box<dyn t::worker::Source>>,
    binding: Option<TaskBinding>,
    segment: Option<t::worker::Segment>,
}
impl TaskBinding {
    pub(crate) fn reserve_native_decoder(&self,segment:t::worker::Segment)->Result<NativeDecoderReservation> {
        if self.thread!=std::thread::current().id()||!self.source_bound(&segment) {return Err(t::Error::Stale.into());}
        #[cfg(feature="native-owner-hooks")]
        let fail=crate::decoder_provider::ffmpeg::native_final::continuation::owner_null(&segment);
        #[cfg(feature="native-owner-hooks")]
        let _request=crate::native_owner_allocation::request(std::alloc::Layout::new::<OriginalNativeDecoder>(),fail);
        let mut storage=Vec::<MaybeUninit<OriginalNativeDecoder>>::new();
        storage.try_reserve_exact(1).map_err(|_|t::Error::Capacity)?;
        if storage.capacity()!=1 {return Err(t::Error::Capacity.into());}
        storage.push(MaybeUninit::uninit());
        // SAFETY: length/capacity are exactly one. Scalar and one-element slice
        // have identical allocation layout; no shrink or second Box allocation.
        let storage=unsafe{Box::from_raw(Box::into_raw(storage.into_boxed_slice())as *mut MaybeUninit<OriginalNativeDecoder>)};
        Ok(NativeDecoderReservation{storage,binding:TaskBinding{cancel:self.cancel.clone(),stamp:self.stamp,thread:self.thread},segment})
    }
}
impl NativeDecoderReservation {
    pub(crate) fn install(self,inner:Box<dyn t::worker::Source>)->Result<Box<dyn t::worker::Source>> {
        if self.binding.thread!=std::thread::current().id()||!self.binding.source_bound(&self.segment)||inner.decode_generation()!=self.segment.decode_generation {return Err(t::Error::Stale.into());}
        let Self{mut storage,binding,segment}=self;
        storage.write(OriginalNativeDecoder{inner:Some(inner),binding:Some(binding),segment:Some(segment)});
        // SAFETY: the original unique reservation is fully initialized above;
        // same layout/allocator. Trait unsizing allocates nothing. Box remains
        // the sole actual owner through its original destruction/deallocation.
        Ok(unsafe{Box::from_raw(Box::into_raw(storage).cast::<OriginalNativeDecoder>())})
    }
}
impl Drop for OriginalNativeDecoder {
    fn drop(&mut self) {
        drop(self.inner.take());
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::continuation::before_decoder_receipt();
        let permit=NativeDecoderRetirementPermit{binding:self.binding.take().unwrap(),segment:self.segment.take().unwrap()};
        #[cfg(feature="native-owner-hooks")]
        crate::decoder_provider::ffmpeg::native_final::continuation::decoder_destroyed(permit);
        #[cfg(not(feature="native-owner-hooks"))]
        crate::decoder_provider::ffmpeg::lifecycle::decoder_destroyed(permit);
    }
}
impl t::worker::Source for OriginalNativeDecoder {
    fn decode_generation(&self)->u64{self.inner.as_ref().unwrap().decode_generation()}
    fn consume(&mut self,f:t::worker::SourceFence,s:&mut dyn t::worker::ChunkConsumer)->std::result::Result<t::worker::ReadStatus,t::worker::ReadFailure>{self.inner.as_mut().unwrap().consume(f,s)}
    fn seek(&mut self,f:t::worker::SourceFence,a:u64)->std::result::Result<(),t::SourceFault>{self.inner.as_mut().unwrap().seek(f,a)}
    fn retire(&mut self)->std::result::Result<(),t::SourceFault>{self.inner.as_mut().unwrap().retire()}
}
#[cfg(feature="native-owner-hooks")]
pub(crate) fn native_decoder_owner_bytes()->usize{size_of::<OriginalNativeDecoder>()}
#[cfg(feature="native-owner-hooks")]
pub(crate) fn native_decoder_owner_quote()->serde_json::Value {
    serde_json::json!({"wrapper_requested_bytes":size_of::<OriginalNativeDecoder>(),"wrapper_align":align_of::<OriginalNativeDecoder>(),
        "reservation_inline_bytes":size_of::<NativeDecoderReservation>(),"maximum_simultaneous_wrapper_requests":1,
        "accounting":"One exact off-render request. Reserved before separate File/SourceGuard, moved without allocation into the original Box. Serial source replacement begins after original Box Drop/deallocation returns. Inner source2032/native Slot111096/File/Arc/plan/TLS/stack/native/OS overhead stay separate; no total-process or allocator-overhead claim."})
}

//! Checked, fallible, zero-initialized source materialization storage.
//! Selected precision/frame capacity stay owned by the original Storage policy.
use super::*;
fn limit(detail:&str)->Error{failure(transport::SourceFault::ResourceLimit,Cause::Limit,detail)}
fn zeroed<T:Copy>(elements:usize,zero:T,_fail:bool)->Result<Box<[T]>> {
    if elements==0 {return Ok(Vec::new().into_boxed_slice());}
    let _layout=std::alloc::Layout::array::<T>(elements).map_err(|_|limit("PCM storage extent overflow"))?;
    let mut values=Vec::new();
    let reserved={
        #[cfg(feature="native-owner-hooks")]
        let _request=crate::native_owner_allocation::pcm_request(_layout,_fail);
        values.try_reserve_exact(elements)
    };
    reserved.map_err(|_|limit("PCM storage allocation refused"))?;
    if values.capacity()!=elements {return Err(limit("PCM storage capacity differs from requested extent"));}
    // Copy scalars, exact existing capacity: initialization cannot grow storage.
    values.resize(elements,zero);
    Ok(values.into_boxed_slice())
}
pub(super) fn selected<T:Copy>(_segment:&worker::Segment,elements:usize,zero:T,_representation:u32)->Result<Box<[T]>> {
    #[cfg(feature="native-owner-hooks")]
    native_final::continuation::pcm_stage(_segment,"request",elements,std::mem::size_of::<T>(),_representation);
    #[cfg(feature="native-owner-hooks")]
    let fail=native_final::continuation::pcm_null(_segment);
    #[cfg(not(feature="native-owner-hooks"))]
    let fail=false;
    let result=zeroed(elements,zero,fail);
    #[cfg(feature="native-owner-hooks")]
    if result.is_err(){native_final::continuation::pcm_stage(_segment,"refused",elements,std::mem::size_of::<T>(),_representation);}
    result
}
#[cfg(feature="native-owner-hooks")]
pub(super) fn primitive_controls()->serde_json::Value {
    assert!(native_reservation::snapshot().is_none());assert_eq!(kouphonic_ffmpeg_adapter::source_final::diagnostic::view().0,0);
    let before=crate::native_owner_allocation::pcm_report();assert_eq!(before.requests,0);
    let n=MAX_CHUNK_FRAMES.checked_mul(pcm::MAX_CHANNELS).unwrap();let mut rows=Vec::new();
    macro_rules! check {($ty:ty,$zero:expr,$variant:ident,$repr:expr,$request:expr)=>{{
        let mut storage=Storage::$variant(zeroed::<$ty>(n,$zero,false).unwrap());
        let (pointer,bytes,requested,representation)=storage.descriptor();
        assert!(!pointer.is_null());assert_eq!(bytes,n*std::mem::size_of::<$ty>());assert_eq!(requested,$request);assert_eq!(representation,$repr);
        let Storage::$variant(ref samples)=storage else{unreachable!()};assert!(samples.iter().all(|v|*v==$zero));
        let error=zeroed::<$ty>(n,$zero,true).err().unwrap();assert_eq!(error.fault,transport::SourceFault::ResourceLimit);
        drop(storage);rows.push(serde_json::json!({"representation":$repr,"elements":n,"bytes":bytes,"zero_initialized":true,"descriptor_checked":true,"real_NULL":true}));
    }}}
    check!(i32,0,I32,abi::I32,0);check!(f32,0.0,F32,abi::F32,0);check!(f64,0.0,F64,abi::F64,abi::F64);
    let count=crate::native_owner_allocation::pcm_report().requests;
    assert!(zeroed::<f64>(usize::MAX,0.0,false).is_err());assert!(MAX_CHUNK_FRAMES.checked_mul(usize::MAX).is_none());
    assert!(zeroed::<i32>(0,0,false).unwrap().is_empty());assert_eq!(crate::native_owner_allocation::pcm_report().requests,count);
    let report=crate::native_owner_allocation::pcm_report();assert_eq!(report.requests,6);assert_eq!(report.refused,3);assert_eq!(report.allocations,3);assert_eq!(report.frees,3);assert_eq!(report.live_bytes,0);assert!(!report.invalid);
    assert!(native_reservation::snapshot().is_none());assert_eq!(kouphonic_ffmpeg_adapter::source_final::diagnostic::view().0,0);
    serde_json::json!({"scope":"Memory/descriptor primitives only, no fake decoder tuple or source admission", "rows":rows,"overflow_before_request":true,"zero_extent_no_request":true,"native_ledger_empty":true,"report":report})
}

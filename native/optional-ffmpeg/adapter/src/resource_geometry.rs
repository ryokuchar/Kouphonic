//! Read-only source-bound C geometry. No lifecycle/publication/resource permit.
use kouphonic_ffmpeg_abi::*;
use std::mem::{size_of,align_of};
fn range(p:usize,n:usize)->Option<(usize,usize)>{Some((p,p.checked_add(n)?))}
fn overlap(a:(usize,usize),b:(usize,usize))->bool{a.0<b.1&&b.0<a.1}
/// # Safety
/// Valid caller-owned aligned input/output storage; no concurrent source work.
/// Failed calls leave output untouched. Fixed scalar/guard work invokes no
/// source callback and grants no read/seek/close/release ability. Cold thread,
/// TLS and OS substrate remain outside complete resource/OOM accounting.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kp_ffmpeg_resource_geometry_v1(version:u32,id:u64,source:*const Source,bytes:u32,out:*mut NativeResourceGeometryV1)->u32{
    crate::boundary(||{
        if version!=RESOURCE_GEOMETRY_VERSION||bytes as usize!=size_of::<NativeResourceGeometryV1>()||source.is_null()||out.is_null()||source as usize%align_of::<Source>()!=0||out as usize%align_of::<NativeResourceGeometryV1>()!=0{return INVALID;}
        let Some(dst)=range(out as usize,size_of::<NativeResourceGeometryV1>())else{return INVALID};
        let Some(src)=range(source as usize,size_of::<Source>())else{return INVALID};
        let owner=range(&crate::OWNER as *const _ as usize,size_of::<crate::slot::Slot>()).unwrap();
        if overlap(dst,src)||overlap(dst,owner){return INVALID;}
        let source=unsafe{source.read()};
        let result=crate::OWNER.resource_geometry(id,source);
        match result{Ok(value)=>{unsafe{out.write(value)};OK},Err(code)=>code}
    })
}

#[cfg(feature="backend-verification")]
pub mod allocation_controls{
    use std::{cell::Cell,alloc::Layout};
    thread_local!{static SCOPE:Cell<Option<(u64,u32,usize,usize)>>=const{Cell::new(None)};}
    use std::sync::atomic::{AtomicU64,AtomicU32,Ordering};
    static CREDIT_ID:AtomicU64=AtomicU64::new(0);
    static CREDIT_HIT:AtomicU32=AtomicU32::new(0);
    // Diagnostic fault only: called after original physical deallocation.
    // It withholds the existing credit, never invents a release or owner.
    pub fn arm_scratch_credit_fault(id:u64){assert_ne!(id,0);assert_eq!(CREDIT_ID.swap(id,Ordering::AcqRel),0);}
    pub(crate) fn scratch_credit_fault(id:u64,site:crate::backing::Site)->bool{
        if matches!(site,crate::backing::Site::Scratch)&&CREDIT_ID.compare_exchange(id,0,Ordering::AcqRel,Ordering::Acquire).is_ok(){CREDIT_HIT.fetch_add(1,Ordering::Release);true}else{false}
    }
    pub fn scratch_credit_hits()->u32{CREDIT_HIT.load(Ordering::Acquire)}
    pub fn preflight_backing_view()->[usize;6]{crate::OWNER.preflight_backing_view()}
    pub struct Scope;
    pub(crate) fn enter(generation:u64,site:crate::backing::Site,layout:Layout)->Scope{
        SCOPE.with(|v|{assert!(v.get().is_none());v.set(Some((generation,match site{crate::backing::Site::Io=>1,crate::backing::Site::Scratch=>2},layout.size(),layout.align())))});Scope
    }
    impl Drop for Scope{fn drop(&mut self){SCOPE.with(|v|v.set(None));}}
    /// Observation only; no native allocation/release authority or failure flag.
    pub fn request()->Option<(u64,u32,usize,usize)>{SCOPE.try_with(Cell::get).ok().flatten()}
}

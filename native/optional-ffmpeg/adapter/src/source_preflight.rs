//! Source/preparation extension only. No decoder publication or final receipt.
use kouphonic_ffmpeg_abi::*;
use std::mem::{size_of,align_of};
/// # Safety
/// Valid aligned caller buffers and still-pinned Source, serial on the actual
/// open thread. Failed calls do not write output. Structural facts are not
/// codec/processing/transport/startup or final-retirement admission.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kp_ffmpeg_source_preflight_v1(version:u32,id:u64,source:*const Source,bytes:u32,out:*mut SourcePreflightV1)->u32{
    crate::boundary(||{
        if version!=SOURCE_PREFLIGHT_VERSION||bytes as usize!=size_of::<SourcePreflightV1>()||source.is_null()||out.is_null()||source as usize%align_of::<Source>()!=0||out as usize%align_of::<SourcePreflightV1>()!=0{return INVALID;}
        let Some(end)=(out as usize).checked_add(size_of::<SourcePreflightV1>())else{return INVALID};
        let Some(src_end)=(source as usize).checked_add(size_of::<Source>())else{return INVALID};
        let start=out as usize;let owner=&crate::OWNER as *const _ as usize;let owner_end=owner+size_of::<crate::slot::Slot>();
        if start<src_end&&(source as usize)<end||start<owner_end&&owner<end{return INVALID;}
        let source=unsafe{source.read()};
        crate::OWNER.preflight(id,source,out)
    })
}

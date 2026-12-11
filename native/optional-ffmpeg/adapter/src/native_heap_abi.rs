//! Deny-only metadata budgets and read-only aggregate requested-storage facts.
use kouphonic_ffmpeg_abi::*;
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kp_ffmpeg_native_heap_v1(version:u32,bytes:u32,out:*mut NativeHeapV1)->u32{crate::boundary(||{
 if version!=1||bytes as usize!=size_of::<NativeHeapV1>()||out.is_null()||out as usize%align_of::<NativeHeapV1>()!=0{return INVALID;}
 if (out as usize).checked_add(size_of::<NativeHeapV1>()).is_none()||crate::native_heap::overlaps(out as usize,size_of::<NativeHeapV1>()){return INVALID;}
 let h=crate::native_heap::snapshot();
 let value=NativeHeapV1{size:136,version:1,limit_bytes:crate::native_heap::LIMIT as u64,metadata_bytes:crate::native_heap::METADATA_BYTES as u64,
 live_bytes:h.live as u64,pending_bytes:h.pending as u64,peak_reserved_bytes:h.peak as u64,allocations:h.allocations,frees:h.frees,refusals:h.refused,static_bytes:h.static_bytes as u64,
 last_refused_source:h.source,active_task_source:h.task,task_opens:h.opens,task_closes:h.closes,live_count:h.count,pending_count:h.pending_count,row_limit:crate::native_heap::ROWS as u32,flags:u32::from(h.poisoned),fault_thread:h.fault_thread,last_task_thread:h.last_thread};
 unsafe{out.write(value)};OK
})}
/// Trusted idle caller only. A budget may only narrow the existing metadata
/// grant for the next actual task, optionally after one successful task open.
/// Inspections cannot consume it; no read/PCM/lifecycle authority is created.
#[unsafe(no_mangle)]
pub extern "C" fn kp_ffmpeg_metadata_budget_v1(version:u32,bytes:u64,skip:u32)->u32{crate::boundary(||{
 if version!=1||bytes>crate::native_heap::METADATA_BYTES as u64||skip>1{return INVALID;}
 if crate::external_lifecycle::blocks_reuse(){return BUSY;}
 match crate::native_heap::configure_metadata(bytes as usize,skip){Ok(())=>OK,Err(1)=>INVALID,Err(_)=>BUSY}
})}

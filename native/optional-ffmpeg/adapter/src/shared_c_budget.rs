//! Requested storage shared by av_malloc (including configured libopus wrapper
//! allocations) and the typed Rust native owners. CRT overhead and stacks
//! are outside this accounting; this is not a whole-process memory limit.
use kouphonic_ffmpeg_abi::{SharedHeapV1,OK,INVALID,BUSY};
use std::sync::Mutex;
pub const C_LIMIT:u64=255_856_598;
pub const LIMIT:u64=C_LIMIT+929_784+4_710_632;
unsafe extern "C" {
 fn kp_heap_stats_v1(v:u32,n:u32,out:*mut SharedHeapV1)->u32;
 fn kp_heap_external_reserve_v1(group:u32,source:u64,bytes:u64,token:*mut u64)->u32;
 fn kp_heap_external_commit_v1(token:u64,source:u64,pointer:usize)->u32;
 fn kp_heap_external_cancel_v1(token:u64,source:u64)->u32;
 fn kp_heap_external_credit_v1(token:u64,source:u64,pointer:usize)->u32;
 fn kp_heap_task_begin_v1(source:u64,bytes:u64)->u32;
 fn kp_heap_task_end_v1(source:u64)->u32;
 fn kp_libopus_allocator_v1()->u32;
}
pub fn snapshot()->Result<SharedHeapV1,u32>{let mut s=SharedHeapV1::default();let status=unsafe{kp_heap_stats_v1(1,144,&mut s)};if status==0{s.static_bytes+=(std::mem::size_of_val(&PLAN)+std::mem::size_of_val(&OPUS))as u64;Ok(s)}else{Err(status)}}
pub(crate) fn opus_allocator_policy()->u32{unsafe{kp_libopus_allocator_v1()}}
pub fn valid()->bool{opus_allocator_policy()==1&&snapshot().is_ok_and(|s|s.size==144&&s.version==1&&s.limit_bytes==LIMIT&&s.row_limit==32768&&s.flags==0)}
pub fn reserve(group:u32,source:u64,bytes:usize)->Option<u64>{let mut token=0;(unsafe{kp_heap_external_reserve_v1(group,source,bytes as u64,&mut token)}==0).then_some(token)}
pub fn commit(token:u64,source:u64,pointer:usize)->bool{unsafe{kp_heap_external_commit_v1(token,source,pointer)==0}}
pub fn cancel(token:u64,source:u64)->bool{unsafe{kp_heap_external_cancel_v1(token,source)==0}}
pub fn credit(token:u64,source:u64,pointer:usize)->bool{unsafe{kp_heap_external_credit_v1(token,source,pointer)==0}}
struct Plan{limit:u64,skip:u32,armed:bool}
static PLAN:Mutex<Plan>=Mutex::new(Plan{limit:C_LIMIT,skip:0,armed:false});
pub fn configure(bytes:u64,skip:u32)->u32{if bytes>C_LIMIT||skip>1{return INVALID;}if crate::external_lifecycle::blocks_reuse()||!crate::native_heap::healthy(){return BUSY;}
 let Ok(s)=snapshot()else{return BUSY;};if s.active_task!=0||s.pending_count!=0||s.flags!=0{return BUSY;}
 let Ok(mut p)=PLAN.lock()else{return BUSY;};*p=Plan{limit:bytes,skip,armed:bytes!=C_LIMIT};OK
}
pub fn task_open(source:u64)->bool{let Ok(mut p)=PLAN.lock()else{return false;};let mut limit=C_LIMIT;if p.armed{if p.skip!=0{p.skip-=1;}else{limit=p.limit;p.armed=false;}}unsafe{kp_heap_task_begin_v1(source,limit)==0}}
pub fn task_close(source:u64)->bool{unsafe{kp_heap_task_end_v1(source)==0}}
// One original callback binding at a time: (source, expected bytes, pointer).
// The native callback ledger still owns its component quota and original free.
// The actual Opus allocation/free is now charged/credited by av_malloc/av_free;
// never reserve a second shared charge or credit from this callback projection.
static OPUS:Mutex<(u64,u64,usize)>=Mutex::new((0,0,0));
pub fn opus_event(source:u64,op:u32,pointer:usize,bytes:usize)->bool{let Ok(mut state)=OPUS.lock()else{return false;};match op{
 1=>{if state.0!=0||bytes==0||!valid(){return false;}*state=(source,bytes as u64,0);true},
 2=>{if state.0!=source||state.1==0||state.2!=0||pointer==0||!valid(){return false;}state.2=pointer;true},
 3=>{if state.0!=source||state.1==0||state.2!=pointer||!valid(){return false;}*state=(0,0,0);true},
 4=>{if state.0!=source||state.1==0||state.2!=0||!valid(){return false;}*state=(0,0,0);true},
 // Original callback ownership stays unresolved after refused commit. Actual
 // av_free already retired its C row; no replacement shared receipt is created.
 8=>true,_=>false,
}}
#[unsafe(no_mangle)]pub unsafe extern "C" fn kp_ffmpeg_shared_heap_v1(v:u32,n:u32,out:*mut SharedHeapV1)->u32{crate::boundary(||{
 if v!=1||n!=144||out.is_null()||out as usize%align_of::<SharedHeapV1>()!=0||(out as usize).checked_add(144).is_none(){return INVALID;}
 match snapshot(){Ok(s)=>{unsafe{out.write(s)};OK},Err(_)=>BUSY}
})}
#[unsafe(no_mangle)]pub extern "C" fn kp_ffmpeg_c_budget_v1(v:u32,bytes:u64,skip:u32)->u32{crate::boundary(||{if v!=1{INVALID}else{configure(bytes,skip)}})}

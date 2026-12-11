#[path="diagnostic_free_witness.rs"]pub mod diagnostic_free_witness;
// Exact scoped outer/inner NULL controls and actual requested storage frees.
// Fixed TLS observations never mint source/native/task release authority.
use std::{alloc::Layout,cell::RefCell};
#[derive(Clone,Copy,Default,serde::Serialize)]
pub struct Report{pub requests:usize,pub refused:usize,pub allocations:usize,pub frees:usize,pub live_bytes:usize,pub peak_bytes:usize,pub request_bytes:usize,pub request_align:usize,pub invalid:bool}
#[derive(Clone,Copy,Default,serde::Serialize)]
pub struct Combined{pub live_bytes:usize,pub peak_bytes:usize,pub invalid:bool}
#[derive(Clone,Copy,Default)]struct Row{pointer:usize,bytes:usize,kind:usize}
#[derive(Default)]struct State{inside:bool,fail:bool,kind:usize,native:bool,reports:[Report;10],combined:Combined,rows:[Row;32]}
thread_local!{static STATE:RefCell<State>=RefCell::new(State::default());}
pub struct Request;
fn begin(layout:Layout,fail:bool,kind:usize)->Request{
 STATE.with(|s|{let mut s=s.borrow_mut();assert!(!s.inside);s.inside=true;s.fail=fail;s.kind=kind;let r=&mut s.reports[kind];r.requests+=1;r.request_bytes=layout.size();r.request_align=layout.align();});Request
}
pub fn request(layout:Layout,fail:bool)->Request{begin(layout,fail,0)}
pub fn inner_request(layout:Layout,fail:bool)->Request{begin(layout,fail,1)}
pub fn callback_request(layout:Layout,fail:bool)->Request{begin(layout,fail,2)}
pub fn pcm_request(layout:Layout,fail:bool)->Request{begin(layout,fail,3)}
pub fn lease_request(layout:Layout,fail:bool)->Request{begin(layout,fail,4)}
pub fn diagnostic_request(layout:Layout,fail:bool)->Request{begin(layout,fail,5)}
pub fn authority_request(layout:Layout,fail:bool)->Request{begin(layout,fail,9)}
pub fn copy_request(layout:Layout,fail:bool)->Request{begin(layout,fail,6)}
impl Drop for Request{fn drop(&mut self){STATE.with(|s|{let mut s=s.borrow_mut();s.inside=false;s.fail=false;});}}
pub fn refuse(layout:Layout)->bool{STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut()else{return false};
 if !s.inside{if let Some((generation,site,bytes,align))=kouphonic_ffmpeg_adapter::resource_geometry::allocation_controls::request(){
  if bytes==layout.size()&&align==layout.align(){let k=if site==1{7}else{8};s.kind=k;s.inside=true;s.native=true;s.fail=crate::decoder_provider::ffmpeg::native_final::continuation::native_null(generation,site)||crate::decoder_provider::ffmpeg::native_final::preflight::native_null(generation,site);let r=&mut s.reports[k];r.requests+=1;r.request_bytes=bytes;r.request_align=align;}
 }}
 let k=s.kind;if s.inside&&s.fail&&layout.size()==s.reports[k].request_bytes&&layout.align()==s.reports[k].request_align{s.fail=false;s.reports[k].refused+=1;if s.native{s.inside=false;s.native=false;}true}else{false}}).unwrap_or(false)}
pub fn allocated(pointer:*mut u8,layout:Layout){let _=STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut()else{return};if !s.inside{return;}let k=s.kind;
 if layout.size()!=s.reports[k].request_bytes||layout.align()!=s.reports[k].request_align||pointer.is_null(){s.reports[k].invalid=true;s.combined.invalid=true;return;}
 let Some(i)=s.rows.iter().position(|r|r.pointer==0)else{s.reports[k].invalid=true;s.combined.invalid=true;return;};s.rows[i]=Row{pointer:pointer as usize,bytes:layout.size(),kind:k};
 let r=&mut s.reports[k];r.allocations+=1;r.live_bytes+=layout.size();r.peak_bytes=r.peak_bytes.max(r.live_bytes);s.combined.live_bytes+=layout.size();s.combined.peak_bytes=s.combined.peak_bytes.max(s.combined.live_bytes);if k==5{diagnostic_free_witness::allocated(pointer,layout.size());}if s.native{s.native=false;s.inside=false;}});}
pub fn freed(pointer:*mut u8){let _=STATE.try_with(|s|{let Ok(mut s)=s.try_borrow_mut()else{return};
 if let Some(i)=s.rows.iter().position(|r|r.pointer!=0&&r.pointer==pointer as usize){let row=s.rows[i];s.rows[i]=Row::default();s.reports[row.kind].frees+=1;s.reports[row.kind].live_bytes-=row.bytes;s.combined.live_bytes-=row.bytes;}});}
pub fn report()->Report{STATE.with(|s|s.borrow().reports[0])}
pub fn inner_report()->Report{STATE.with(|s|s.borrow().reports[1])}
pub fn callback_report()->Report{STATE.with(|s|s.borrow().reports[2])}
pub fn pcm_report()->Report{STATE.with(|s|s.borrow().reports[3])}
pub fn lease_report()->Report{STATE.with(|s|s.borrow().reports[4])}
pub fn diagnostic_report()->Report{STATE.with(|s|s.borrow().reports[5])}
pub fn copy_report()->Report{STATE.with(|s|s.borrow().reports[6])}
pub fn native_io_report()->Report{STATE.with(|s|s.borrow().reports[7])}
pub fn native_scratch_report()->Report{STATE.with(|s|s.borrow().reports[8])}
pub fn combined_report()->Combined{STATE.with(|s|s.borrow().combined)}

pub fn authority_report()->Report{STATE.with(|s|s.borrow().reports[9])}

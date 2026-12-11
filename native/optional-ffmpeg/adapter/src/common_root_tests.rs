// GPL-3.0-only. Actual owned-open containing request; synthetic replay legs identified explicitly.
use super::*;
use common_root as c;
fn pcm(o:backing::Owner)->codec_root::CodecRoot<ffmpeg_next::codec::context::Context>{
 let codec=unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_PCM_S16LE)};
 let mut p=unsafe{codec_root::CodecRoot::new(o,codec)}.unwrap();
 unsafe{(*p.as_mut_ptr()).thread_count=1;(*p.as_mut_ptr()).sample_rate=7350;ffmpeg_sys_next::av_channel_layout_default(&mut (*p.as_mut_ptr()).ch_layout,1);}p
}
#[test] fn common_stage1_sizes_entry_copy_single_open_and_raw_rejections(){
 assert_eq!(c::sizes().unwrap(),[32,1,248,152,416,104,40,32]);
 let o=backing::Owner::fresh_test();let mut root=pcm(o);let p=unsafe{root.as_mut_ptr()};let mut cap=c::issue(o,p as usize).unwrap();
 assert!(c::issue(o,p as usize).is_err());
 for (size,version) in [(39,1),(40,2)]{let bad=c::Input{size,version,..cap};let before=o.ledger.counts();assert!(unsafe{c::kp_avcodec_open2_owned_v1(p,(*p).codec,ptr::null_mut(),&bad)}<0);assert_eq!(o.ledger.counts(),before);assert!(unsafe{(*p).internal}.is_null());}
 let other=pcm(backing::Owner::fresh_test());let before=o.ledger.counts();let otherp=unsafe{other.as_ptr().cast_mut()};assert!(unsafe{c::kp_avcodec_open2_owned_v1(otherp,(*otherp).codec,ptr::null_mut(),&cap)}<0);assert_eq!(o.ledger.counts(),before);drop(other);
 assert_eq!(unsafe{c::kp_avcodec_open2_owned_v1(p,(*p).codec,ptr::null_mut(),&cap)},0);assert!(c::open_return(o,cap.nonce,true).is_none());
 let before=o.ledger.counts();assert_eq!(before.common.opens,1);assert_eq!(before.common.creates,1);assert!(unsafe{c::kp_avcodec_open2_owned_v1(p,(*p).codec,ptr::null_mut(),&cap)}<0);assert_eq!(o.ledger.counts(),before);
 // Caller input bytes expire/change; native close must use its immutable copied payload.
 cap.generation+=1;cap.nonce+=1;cap.event=None;std::hint::black_box(cap);
 root.retire().unwrap();assert!(o.ledger.counts().common.retired());assert_eq!(o.ledger.counts().common.frees,1);
 let o=backing::Owner::fresh_test();let mut root=pcm(o);unsafe{(*root.as_mut_ptr()).thread_count=2;}
 assert_eq!(root.open_audio().err().unwrap().message,"Common owned entry not validated");assert!(o.ledger.counts().faulted);assert!(o.ledger.counts().codec.retired());
 let o=backing::Owner::fresh_test();codec_root::REFUSE_AUDIO_CONVERSION.with(|v|v.set(true));let frees=codec_root::NATIVE_FREE_CALLS.with(|v|v.get());assert!(pcm(o).open_audio().is_err());assert_eq!(codec_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);assert_eq!((o.ledger.counts().common.opens,o.ledger.counts().common.frees),(1,1));assert!(o.ledger.counts().common.retired()&&o.ledger.counts().codec.retired());
 println!("COMMON_LAYOUT native_v1_D248_internal152_frame416_packet104_input40_payload32=true Slot={} State={} Io={} Common={}; raw_header_context_duplicate_refused=true input_snapshot_survives=true single_open=true",size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),size_of::<c::Common>());
}
struct ResetLimit;impl Drop for ResetLimit{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
#[test] fn common_stage1_actual_reserve_null_partial_failure_and_commit_refusal(){
 for mode in 0..6 {
  let o=backing::Owner::fresh_test();let root=pcm(o);let limit=ResetLimit;
  if mode==0{c::REFUSE_RESERVE.with(|v|v.set(true));}
  if mode==1||mode==2||mode==3||mode==4{c::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{let row=o.ledger.counts().common.counts;assert_eq!((row.bytes,row.count,row.pending),(248,1,1));unsafe{ffmpeg_sys_next::av_max_alloc(if mode<=2{1}else{300})};})));}
  if mode==2{c::REFUSE_ROLLBACK.with(|v|v.set(true));}
  if mode==4{c::REFUSE_CREDIT.with(|v|v.set(true));}
  if mode==5{c::REFUSE_COMMIT.with(|v|v.set(true));c::AFTER_PENDING_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let x=o.ledger.counts();assert_eq!((x.common.counts.bytes,x.common.counts.pending),(248,1));assert_eq!(x.common.refused_commit_frees,0);assert_eq!(x.codec.bytes,864);})))}
  let e=root.open_audio().err().unwrap();drop(limit);let x=o.ledger.counts();assert!(x.codec.retired());
  if mode==0{assert_eq!(e.status,LIMIT);assert!(x.common.counts.retired());assert_eq!(x.common.creates,0);}
  if mode==1||mode==2{assert_eq!(e.native,-12);assert_eq!(x.common.creates,0);}
  if mode==3||mode==4{assert_eq!(e.native,-12);assert_eq!((x.common.creates,x.common.frees),(1,1));}
  if mode==5{assert_eq!(e.message,"Common commit invariant");assert_eq!((x.common.creates,x.common.refused_commit_frees),(0,1));}
  if mode==2||mode==4||mode==5{assert_eq!((x.common.counts.bytes,x.common.counts.count,x.common.counts.pending),(248,1,usize::from(mode!=4)));assert!(x.faulted);}else{assert!(x.common.retired());}
 }
 println!("COMMON_FAILURE actual_native_NULL_and_downstream_Frame_NULL=true original_ENOMEM_primary=true rollback_credit_commit_pins248=true no_publication_or_second_free=true");
}
#[test] fn common_stage1_actual_post_free_retention_and_first_codec_error(){
 for refuse in [false,true]{let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
 c::REFUSE_CREDIT.with(|v|v.set(refuse));c::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let x=s.counts();assert_eq!((x.common.counts.bytes,x.common.counts.pending),(248,0));assert_eq!(x.codec.bytes,864);assert_eq!(x.common.phase,5);assert!(x.frames.count>0&&x.bytes>0);})));
 assert_eq!(s.close(id),if refuse{POISONED}else{OK});assert_eq!(s.close(id),if refuse{POISONED}else{OK});let x=s.counts();assert_eq!(x.common.frees,1);assert!(x.codec.retired()&&x.frames.retired()&&x.md5.retired()&&x.avio.retired()&&x.buffers.retired()&&x.format.retired());assert_eq!((x.bytes,x.count,x.pending),(0,0,0));assert_eq!(x.common.counts.bytes,if refuse{248}else{0});}
 let mut m=md5_root_tests::Memory::original();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());m.bytes=std::fs::read(root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap();
 let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);opus_state::REFUSE_CREDIT.with(|v|v.set(true));c::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.close(id),POISONED);let x=s.counts();assert_eq!((x.opus.counts.bytes,x.common.counts.bytes),(27512,248));assert_eq!(x.first_codec_retirement.unwrap().message,"Opus state credit invariant");assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().message,"Opus state credit invariant");
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let publication=s.test_publication(id).unwrap();codec_root::BEFORE_OPEN.with(|h|*h.borrow_mut()=Some(Box::new(|ctx|{unsafe{(*ctx.as_mut_ptr()).sample_rate=-1;}c::REFUSE_CREDIT.with(|v|v.set(true));})));assert_eq!(md5_root_tests::construct(s,id),IO);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-22);assert_eq!(s.close(id),POISONED);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-22);assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().message,"Common credit invariant");assert_eq!(s.counts().common.counts.bytes,248);
 println!("COMMON_RETIRE actual_original_free_before_credit=true containing248_sole_after_refusal=true Opus_first_error_preserved_with_two_pins=true");
}
#[test] fn common_stage1_reconstruction_nonce_peak_publication_and_pcm(){
 let raw=md5_root_tests::oracle();let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);let first=s.counts().common;
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);let next=s.counts().common;assert_ne!(first.nonce,next.nonce);assert_eq!((next.opens,next.creates,next.frees,next.counts.peak_count),(2,2,1,1));assert_eq!(md5_root_tests::decode_suffix(s,id,4097,&raw),Ok(8197));assert_eq!(s.close(id),OK);
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);let publication=s.test_publication(id).unwrap();c::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),POISONED);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!(s.counts().common.opens,1);let calls=m.calls;assert_eq!(s.serial(id,|_,_|Ok(OK)),POISONED);assert_eq!(calls,m.calls);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().common.counts.bytes,248);
 println!("COMMON_RECONSTRUCT source_generation_retained_nonce_changed=true peak1=true suffix4100_exact=true refused_original_credit_no_replacement=true");
}
#[test] fn common_stage1_stale_generation_nonce_and_panic_preserve_successor(){
 let o=backing::Owner::fresh_test();let mut first=pcm(o).open_audio().unwrap();let old=o.ledger.counts().common;first.retire().unwrap();let mut next=pcm(o).open_audio().unwrap();let before=o.ledger.counts();let current=before.common;let raw=(o.ledger as *const backing::Ledger).cast_mut().cast();
 for (g,n) in [(o.generation,old.nonce),(o.generation+1,current.nonce)]{for action in [1,2,3,4,5,6,99]{assert_eq!(unsafe{c::event(raw,g,n,current.parent,1,action,current.pointer,248)},POISONED);assert_eq!(o.ledger.counts(),before);}}
 next.retire().unwrap();assert!(o.ledger.counts().common.retired());
 for panic in [false,true]{let o=backing::Owner::fresh_test();
  // Callback-only committed metadata, no native backing/free or Slot race claimed.
  {let mut x=o.ledger.0.lock().unwrap();x.common.phase=3;x.common.nonce=1;x.common.parent=0x2000;x.common.pointer=0x1000;x.common.status=2;x.common.counts=codec_root::CodecCounts{bytes:248,count:1,pending:0,peak_bytes:248,peak_count:1};}
  let expected=std::sync::Arc::new(std::sync::Mutex::new(None));let snapshot=expected.clone();
  c::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let mut x=o.ledger.0.lock().unwrap();x.common.nonce=2;*snapshot.lock().unwrap()=Some(*x);drop(x);if panic{panic!("synthetic stale nonce panic");}})));
  c::REFUSE_CREDIT.with(|v|v.set(!panic));let raw=(o.ledger as *const backing::Ledger).cast_mut().cast();
  assert_eq!(unsafe{c::event(raw,o.generation,1,0x2000,1,6,0x1000,248)},POISONED);assert_eq!(o.ledger.counts(),expected.lock().unwrap().unwrap());assert!(!o.ledger.0.is_poisoned());c::REFUSE_CREDIT.with(|v|v.set(false));
 }
 // Matching identity panic still records cleanup failure and retains the live row.
 let o=backing::Owner::fresh_test();let mut root=pcm(o).open_audio().unwrap();c::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("matching common panic"))));assert_eq!(root.retire().err().unwrap().message,"Common callback panic");assert_eq!(o.ledger.counts().common.counts.bytes,248);assert!(o.ledger.counts().faulted);

 println!("COMMON_STALE all_actions_generation_nonce_readonly=true post_hook_and_panic_readonly=true successor_native_open_close_OK=true synthetic_nonce_handoff_scope=true");
}
#[test] fn common_stage1_two_bound_ledgers_and_unbound_open_concurrently(){
 let observed=std::sync::Arc::new(ConcurrentObserved::default());let ledgers=run_concurrent(false,observed.clone());assert_eq!(ledgers.len(),2);assert_ne!(ledgers[0],ledgers[1]);assert_eq!(observed.joins.load(std::sync::atomic::Ordering::Acquire),2);assert_eq!(observed.exits.load(std::sync::atomic::Ordering::Acquire),2);
 println!("COMMON_CONCURRENT two_separately_bound_ledgers=true overlapping_native_lifetimes=true concurrent_unbound_opaque_preserved=true no_cross_ledger_mutation=true original_workers_joined=true");
}

// A peer failure aborts either phase. The owning fixture releases before joining,
// joins every original worker, and only then propagates the first panic.
#[derive(Default)] struct ConcurrentObserved {exits:std::sync::atomic::AtomicUsize,joins:std::sync::atomic::AtomicUsize,peer_wait:std::sync::atomic::AtomicBool}
#[derive(Default)] struct Rendezvous {state:std::sync::Mutex<([usize;2],bool)>,changed:std::sync::Condvar}
impl Rendezvous {
 fn abort(&self){let mut s=self.state.lock().unwrap_or_else(|e|e.into_inner());s.1=true;self.changed.notify_all();}
 fn wait(&self,phase:usize)->bool{
  let mut s=self.state.lock().unwrap_or_else(|e|e.into_inner());if s.1{return false;}s.0[phase]+=1;self.changed.notify_all();
  while s.0[phase]<2&&!s.1{s=self.changed.wait(s).unwrap_or_else(|e|e.into_inner());}s.0[phase]==2
 }
 fn observe_waiting_peer(&self)->bool{
  let mut s=self.state.lock().unwrap_or_else(|e|e.into_inner());while s.0[1]==0&&!s.1{s=self.changed.wait(s).unwrap_or_else(|e|e.into_inner());}s.0[1]>0
 }
}
struct AbortPeer(std::sync::Arc<Rendezvous>);impl Drop for AbortPeer{fn drop(&mut self){self.0.abort();}}
struct WorkerExit(std::sync::Arc<ConcurrentObserved>);impl Drop for WorkerExit{fn drop(&mut self){self.0.exits.fetch_add(1,std::sync::atomic::Ordering::Release);}}
struct ConcurrentWorkers {release:std::sync::Arc<Rendezvous>,observed:std::sync::Arc<ConcurrentObserved>,workers:Vec<std::thread::JoinHandle<usize>>}
impl ConcurrentWorkers {
 fn join_all(&mut self)->Vec<std::thread::Result<usize>>{
  let mut results=Vec::new();for worker in self.workers.drain(..){let result=worker.join();self.observed.joins.fetch_add(1,std::sync::atomic::Ordering::Release);results.push(result);}results
 }
}
impl Drop for ConcurrentWorkers {fn drop(&mut self){self.release.abort();for worker in self.workers.drain(..){let _=worker.join();self.observed.joins.fetch_add(1,std::sync::atomic::Ordering::Release);}}}
fn run_concurrent(inject:bool,observed:std::sync::Arc<ConcurrentObserved>)->Vec<usize>{
 let release=std::sync::Arc::new(Rendezvous::default());let mut fixture=ConcurrentWorkers{release:release.clone(),observed:observed.clone(),workers:Vec::new()};
 for index in 0..2{let release=release.clone();let observed=observed.clone();fixture.workers.push(std::thread::spawn(move||{
  let _exit=WorkerExit(observed.clone());let _abort=AbortPeer(release.clone());let o=backing::Owner::fresh_test();let mut bound=pcm(o).open_audio().unwrap();let before=o.ledger.counts();
  if release.wait(0){
   if inject&&index==0{assert!(release.observe_waiting_peer());observed.peer_wait.store(true,std::sync::atomic::Ordering::Release);assert!(!inject,"injected peer assertion");}
   let codec=unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_PCM_S16LE)};let p=unsafe{ffmpeg_sys_next::avcodec_alloc_context3(codec)};assert!(!p.is_null());let public=unsafe{ffmpeg_next::codec::context::Context::wrap(p,None)};
   unsafe{(*p).sample_rate=7350;ffmpeg_sys_next::av_channel_layout_default(&mut (*p).ch_layout,1);(*p).opaque=0x1234usize as *mut _;assert_eq!(ffmpeg_sys_next::avcodec_open2(p,codec,ptr::null_mut()),0);assert_eq!((*p).opaque as usize,0x1234);}drop(public);assert_eq!(o.ledger.counts(),before);
   let _=release.wait(1); // Aborted peers still retire their original native owner.
  }
  bound.retire().unwrap();assert!(o.ledger.counts().common.retired());o.ledger as *const _ as usize
 }));}
 let results=fixture.join_all();let mut first_panic=None;let mut ledgers=Vec::new();
 for result in results{match result{Ok(ledger)=>ledgers.push(ledger),Err(panic)=>{if first_panic.is_none(){first_panic=Some(panic);}}}}
 assert_eq!(observed.joins.load(std::sync::atomic::Ordering::Acquire),2);assert_eq!(observed.exits.load(std::sync::atomic::Ordering::Acquire),2);
 if let Some(panic)=first_panic{std::panic::resume_unwind(panic);}ledgers
}
#[test] fn common_repair_concurrency_peer_assertion_releases_and_joins(){
 let observed=std::sync::Arc::new(ConcurrentObserved::default());let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||run_concurrent(true,observed.clone())));
 let panic=result.expect_err("injected peer assertion must propagate after every join");let text=panic.downcast_ref::<String>().map(String::as_str).or_else(||panic.downcast_ref::<&str>().copied()).unwrap_or("");assert!(text.contains("injected peer assertion"));
 assert!(observed.peer_wait.load(std::sync::atomic::Ordering::Acquire));assert_eq!(observed.exits.load(std::sync::atomic::Ordering::Acquire),2);assert_eq!(observed.joins.load(std::sync::atomic::Ordering::Acquire),2);
 println!("COMMON_CONCURRENT_REPAIR actual_peer_wait_observed=true injected_assertion_releases_peer=true every_original_worker_exits_and_joins_before_failure_propagation=true");
}

#[test] fn common_repair_owned_open_panics_preserve_primary_and_pending_charge(){
 for action in [1,2,3]{
  let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let publication=s.test_publication(id).unwrap();
  if action==2{c::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("injected reserve callback panic"))));}else{c::PANIC_ACTION.with(|v|v.set(action));}
  assert_eq!(md5_root_tests::construct(s,id),POISONED,"owned-open action {action} panic is primary POISONED");
  let fault=s.diagnostic(id).unwrap().fault.unwrap();assert_eq!((fault.status,fault.native,fault.message),(POISONED,0,"Common callback panic"));assert_eq!(s.test_publication(id).unwrap(),publication);
  let row=s.counts();assert!(row.common.primary.is_some());assert!(row.common.retirement.is_none());assert_eq!((row.common.counts.bytes,row.common.counts.count,row.common.counts.pending),(if action==1{0}else{248},usize::from(action!=1),usize::from(action!=1)));
  assert_eq!(row.common.creates,0);assert_eq!(row.common.refused_commit_frees,u64::from(action==3));assert!(row.codec.retired()&&row.frames.retired()&&row.md5.retired()&&row.avio.retired()&&row.buffers.retired()&&row.format.retired());assert_eq!((row.bytes,row.count,row.pending),(0,0,0));
  assert_eq!(s.close(id),POISONED);assert_eq!(s.close(id),POISONED);let end=s.counts();assert_eq!(end.common.counts,row.common.counts);assert_eq!(end.common.refused_commit_frees,row.common.refused_commit_frees);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap(),fault);
 }
 // After actual allocator NULL, a callback panic belongs to cleanup. Preserve ENOMEM work.
 let o=backing::Owner::fresh_test();let root=pcm(o);let limit=ResetLimit;
 c::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(1)})));
 c::AFTER_NULL.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("injected post-NULL cleanup panic"))));
 let e=root.open_audio().err().unwrap();drop(limit);assert_eq!(e.native,-12);let x=o.ledger.counts();assert!(x.common.primary.is_none());assert_eq!(x.common.retirement.unwrap().message,"Common callback panic");assert_eq!((x.common.counts.bytes,x.common.counts.count,x.common.counts.pending),(248,1,1));assert!(x.codec.retired());
 println!("COMMON_PANIC_REPAIR validate_reserve_commit_primary_POISONED_exact_message=true no_publication=true reserve_commit_pending248_retained=true commit_native_free_once=true post_NULL_native_ENOMEM_primary_cleanup_panic_separate=true");
}

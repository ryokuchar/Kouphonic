//! Actual GlobalAlloc NULL at production AAC metadata, startup scratch and
//! setup-copy constructors. No native source, callback or admission is fabricated.
#![allow(dead_code)]
#[allow(unpredictable_function_pointer_comparisons, reason = "The retained ABI is compiled as-is and this control compares only scalar source identity")]
#[path="../../native/optional-ffmpeg/adapter/src/aac_tx/abi.rs"] mod abi;
#[path="../../native/optional-ffmpeg/adapter/src/aac_tx/model.rs"] mod model;
#[allow(unexpected_cfgs, reason = "The included adapter also has private backend-verification branches in its own crate")]
#[path="../../native/optional-ffmpeg/adapter/src/aac_tx/protocol.rs"] mod protocol;
#[path="../../native/optional-ffmpeg/host/src/startup_scratch.rs"] mod startup_scratch;
#[path="../../native/optional-ffmpeg/adapter/src/native_heap.rs"] mod native_heap;
#[path="../../src/fallible_storage.rs"] mod fallible_storage;
use std::{alloc::{GlobalAlloc,Layout,System},cell::RefCell};

#[derive(Clone,Copy,Default,Debug)]struct Row{pointer:usize,bytes:usize}
#[derive(Clone,Copy,Default,Debug)]struct Audit{
 active:bool,fail_at:usize,requests:usize,refused:usize,allocations:usize,frees:usize,
 live_bytes:usize,peak_bytes:usize,invalid:bool,rows:[Row;4],
}
thread_local!{static AUDIT:RefCell<Audit>=const{RefCell::new(Audit{active:false,fail_at:0,requests:0,refused:0,allocations:0,frees:0,live_bytes:0,peak_bytes:0,invalid:false,rows:[Row{pointer:0,bytes:0};4]})};}
struct Allocator;
#[global_allocator]static ALLOCATOR:Allocator=Allocator;
unsafe impl GlobalAlloc for Allocator{
 unsafe fn alloc(&self,layout:Layout)->*mut u8{
  let refuse=AUDIT.try_with(|a|{let Ok(mut a)=a.try_borrow_mut()else{return false};
   if !a.active{return false;}a.requests+=1;
   if a.fail_at==a.requests{a.refused+=1;true}else{false}
  }).unwrap_or(false);
  if refuse{return std::ptr::null_mut();}
  let pointer=unsafe{System.alloc(layout)};
  let _=AUDIT.try_with(|a|{let Ok(mut a)=a.try_borrow_mut()else{return};if !a.active{return;}
   if pointer.is_null(){a.invalid=true;return;}
   if let Some(i)=a.rows.iter().position(|r|r.pointer==0){a.rows[i]=Row{pointer:pointer as usize,bytes:layout.size()};a.allocations+=1;a.live_bytes+=layout.size();a.peak_bytes=a.peak_bytes.max(a.live_bytes);}else{a.invalid=true;}
  });pointer
 }
 unsafe fn dealloc(&self,pointer:*mut u8,layout:Layout){
  unsafe{System.dealloc(pointer,layout)};
  let _=AUDIT.try_with(|a|{let Ok(mut a)=a.try_borrow_mut()else{return};if !a.active{return;}
   if let Some(i)=a.rows.iter().position(|r|r.pointer==pointer as usize){let row=a.rows[i];a.rows[i]=Row::default();a.live_bytes-=row.bytes;a.frees+=1;if row.bytes!=layout.size(){a.invalid=true;}}else{a.invalid=true;}
  });
 }
 unsafe fn realloc(&self,pointer:*mut u8,layout:Layout,size:usize)->*mut u8{
  let _=AUDIT.try_with(|a|{if let Ok(mut a)=a.try_borrow_mut(){if a.active{a.invalid=true;}}});
  unsafe{System.realloc(pointer,layout,size)}
 }
}
fn run<T>(fail_at:usize,f:impl FnOnce()->T)->(T,Audit){
 AUDIT.with(|a|{assert!(!a.borrow().active);*a.borrow_mut()=Audit{active:true,fail_at,..Audit::default()};});
 let result=f();
 let audit=AUDIT.with(|a|{let mut a=a.borrow_mut();a.active=false;*a});
 assert!(!audit.invalid,"{audit:?}");assert_eq!(audit.live_bytes,0,"{audit:?}");assert_eq!(audit.allocations,audit.frees,"{audit:?}");
 (result,audit)
}
fn source()->abi::Source{abi::Source{size:48,version:2,generation:17,nonce:29,parent:41,..Default::default()}}
fn recovered(){
 let ((),audit)=run(0,||{
  let expected=source();
  let ledger=protocol::Ledger::try_new(2,expected).unwrap();
  assert!(ledger.clean());
  let actual=ledger.source();
  assert_eq!(
   (actual.size,actual.version,actual.ledger,actual.generation,actual.nonce,actual.parent),
   (expected.size,expected.version,expected.ledger,expected.generation,expected.nonce,expected.parent),
  );
  assert!(actual.callback.is_none());
  drop(ledger);
 });
 assert_eq!(audit.requests,2);assert_eq!(audit.peak_bytes,protocol::METADATA_BYTES);
}
#[test]fn setup_copy_allocator_null_rolls_back_each_unpublished_prefix(){
 use fallible_storage as s;
 let prepare=||->Result<(),s::Error>{
  let path=s::path(std::path::Path::new("D:\\Unicode-曲\\é.wav"))?;
  let bytes=s::bytes(&[0u8,255,3,0,127])?;
  let key=s::bytes(&[0u8,255,4])?;
  let endpoint=s::text("endpoint-曲-🦀")?;
  assert_eq!(path,std::path::Path::new("D:\\Unicode-曲\\é.wav"));
  assert_eq!(bytes,[0,255,3,0,127]);assert_eq!(key,[0,255,4]);assert_eq!(endpoint,"endpoint-曲-🦀");
  Ok(())
 };
 for fail_at in 1..=4{
  let(result,audit)=run(fail_at,prepare);assert_eq!(result,Err(s::Error::Capacity));
  assert_eq!((audit.requests,audit.refused,audit.allocations,audit.frees),(fail_at,1,fail_at-1,fail_at-1));
 }
 let(result,audit)=run(0,prepare);assert_eq!(result,Ok(()));assert_eq!(audit.requests,4);
}
#[test]fn native_diagnostic_lossy_utf8_exact_request_null_and_unicode(){
 use fallible_storage as s;
 let invalid=[255u8;2048];
 for input in [b"plain".as_slice(),"曲🦀".as_bytes(),b"\xf0\x90\x80",b"\xed\xa0\x80",b"a\xff\xc2b",invalid.as_slice()]{
  let expected=String::from_utf8_lossy(input);
  let(result,audit)=run(1,||s::lossy_utf8(input).err());assert_eq!(result,Some(s::Error::Capacity));assert_eq!((audit.requests,audit.refused),(1,1));
  let((),audit)=run(0,||{let actual=s::lossy_utf8(input).unwrap();assert_eq!(actual,expected);assert_eq!(actual.capacity(),expected.len());});
  assert_eq!(audit.requests,1);assert_eq!(audit.peak_bytes,expected.len());
 }
 let((),audit)=run(0,||assert_eq!(s::lossy_utf8(&[]).unwrap(),""));assert_eq!(audit.requests,0);
}
#[test]fn endpoint_utf16_exact_copies_invalid_input_and_allocator_null(){
 use fallible_storage as s;
 let input:Vec<u16>="endpoint-曲-🦀".encode_utf16().collect();
 let((),audit)=run(0,||{let text=s::utf16(&input).unwrap();assert_eq!(text,"endpoint-曲-🦀");});assert_eq!(audit.requests,1);assert_eq!(audit.peak_bytes,"endpoint-曲-🦀".len());
 let(result,audit)=run(1,||s::utf16(&input).err());assert_eq!(result,Some(s::Error::Capacity));assert_eq!(audit.refused,1);
 for invalid in [&[0xd800u16][..],&[0xdc00u16][..],&[0xd800u16,65][..]]{
  let(result,audit)=run(1,||s::utf16(invalid).err());assert_eq!(result,Some(s::Error::InvalidUtf16));assert_eq!(audit.requests,0);
 }
 let(result,audit)=run(1,||s::terminated_utf16("endpoint-曲-🦀").err());assert_eq!(result,Some(s::Error::Capacity));assert_eq!(audit.refused,1);
 let((),audit)=run(0,||{let boxed=s::terminated_utf16("endpoint-曲-🦀").unwrap().into_boxed_slice();assert_eq!(&boxed[..input.len()],input);assert_eq!(boxed[input.len()],0);});assert_eq!(audit.requests,1);assert_eq!(audit.peak_bytes,(input.len()+1)*2);
 // Compare requested temporary backing only, not total memory or CPU.
 let ascii=[65u16;40];
 let((),old)=run(0,||{let mut units=Vec::with_capacity(256);units.extend_from_slice(&ascii);let text=String::from_utf16(&units).unwrap();assert_eq!(text.len(),40);});
 let((),new)=run(0,||{let text=s::utf16(&ascii).unwrap();assert_eq!(text.len(),40);});
 assert_eq!((old.requests,old.peak_bytes),(2,552));assert_eq!((new.requests,new.peak_bytes),(1,40));
}
#[test]fn aac_state_allocator_null_returns_without_publish_and_recovers(){
 let (result,audit)=run(1,||protocol::Ledger::try_new(2,source()).err());
 assert_eq!(result,Some(protocol::MetadataAllocationError::State));assert_eq!((audit.requests,audit.refused,audit.allocations),(1,1,0));recovered();
}
#[test]fn aac_controller_allocator_null_frees_original_state_and_recovers(){
 let (result,audit)=run(2,||protocol::Ledger::try_new(2,source()).err());
 assert_eq!(result,Some(protocol::MetadataAllocationError::Controller));assert_eq!((audit.requests,audit.refused,audit.allocations,audit.frees),(2,1,1,1));assert_eq!(audit.peak_bytes,891776);recovered();
}
#[test]fn startup_module_scratch_allocator_null_and_exact_caps(){
 for path in [true,false]{
  let (refused,audit)=run(1,||if path{startup_scratch::module_path().is_err()}else{startup_scratch::module_handles().is_err()});
  assert!(refused);assert_eq!((audit.requests,audit.refused),(1,1));
  let ((),audit)=run(0,||if path{let v=startup_scratch::module_path().unwrap();assert_eq!(v.len(),32768);assert!(v.iter().all(|x|*x==0));drop(v);}else{let v=startup_scratch::module_handles().unwrap();assert_eq!(v.len(),4096);assert!(v.iter().all(|x|x.is_null()));drop(v);});
  assert_eq!(audit.requests,1);assert_eq!(audit.peak_bytes,if path{65536}else{32768});
 }
}
#[test]fn startup_hash_text_allocator_null_and_exact_uppercase(){
 let digest=std::array::from_fn(|i|i as u8);
 let (refused,audit)=run(1,||startup_scratch::digest_hex(&digest).is_err());
 assert!(refused);assert_eq!((audit.requests,audit.refused),(1,1));
 let mut output=String::new();
 // Copy to pre-reserved caller storage to keep the audited lifetime complete.
 output.try_reserve_exact(64).unwrap();
 let ((),audit)=run(0,||{let actual=startup_scratch::digest_hex(&digest).unwrap();output.push_str(&actual);drop(actual);});
 assert_eq!(output,"000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F");
 assert_eq!(audit.requests,1);assert_eq!(audit.peak_bytes,64);
}
#[test]fn aggregate_native_requests_null_rollback_original_free_and_fail_closed(){
 use native_heap as h;
 let allocation=protocol::Allocation{allocate:h::allocate,deallocate:h::deallocate};
 assert_eq!(h::configure_metadata(0,0),Ok(()));h::task_open(300,17);
 let io=unsafe{h::allocate(h::IO,300,Layout::from_size_align(944,8).unwrap())};assert!(!io.is_null());
 let state=unsafe{h::allocate(h::STATE,300,Layout::from_size_align(891776,8).unwrap())};assert!(state.is_null());assert_eq!(h::snapshot().live,944);
 assert!(unsafe{h::deallocate(h::IO,300,io,Layout::from_size_align(944,8).unwrap())});assert!(h::task_close(300));
 assert_eq!(h::configure_metadata(h::METADATA_BYTES,0),Ok(()));h::task_open(301,17);
 let layouts=[(h::IO,944,8),(h::IO,944,8),(h::SCRATCH,32768,1),(h::STATE,891776,8),(h::CONTROLLER,3352,8)];
 let mut pointers=[std::ptr::null_mut();5];
 for(i,(site,bytes,align))in layouts.iter().copied().enumerate(){pointers[i]=unsafe{h::allocate(site,301,Layout::from_size_align(bytes,align).unwrap())};assert!(!pointers[i].is_null());}
 assert_eq!((h::snapshot().live,h::snapshot().count),(h::LIMIT,5));assert!(unsafe{h::allocate(h::IO,301,Layout::from_size_align(944,8).unwrap())}.is_null());
 for(i,(site,bytes,align))in layouts.iter().copied().enumerate(){assert!(unsafe{h::deallocate(site,301,pointers[i],Layout::from_size_align(bytes,align).unwrap())});}
 assert!(h::task_close(301));assert_eq!(h::snapshot().live,0);
 let (refused,audit)=run(1,||unsafe{protocol::Ledger::try_new_in(2,abi::Source{generation:302,..source()},allocation)}.err());assert_eq!(refused,Some(protocol::MetadataAllocationError::State));assert_eq!(audit.refused,1);assert!(h::source_retired(302));
 let (refused,audit)=run(2,||unsafe{protocol::Ledger::try_new_in(2,abi::Source{generation:303,..source()},allocation)}.err());assert_eq!(refused,Some(protocol::MetadataAllocationError::Controller));assert_eq!((audit.refused,audit.allocations,audit.frees),(1,1,1));assert!(h::source_retired(303));
 let owner=unsafe{protocol::Ledger::try_new_in(2,abi::Source{generation:304,..source()},allocation)}.unwrap();assert!(unsafe{protocol::dispose_allocated(owner,allocation)});assert!(h::source_retired(304));
 let pointer=unsafe{h::allocate(h::IO,400,Layout::from_size_align(944,8).unwrap())};assert!(!pointer.is_null());
 assert!(!unsafe{h::deallocate(h::IO,401,pointer,Layout::from_size_align(944,8).unwrap())});assert!(h::snapshot().poisoned);assert_eq!(h::snapshot().live,944);
 assert!(unsafe{h::deallocate(h::IO,400,pointer,Layout::from_size_align(944,8).unwrap())});assert!(!unsafe{h::deallocate(h::IO,400,pointer,Layout::from_size_align(944,8).unwrap())});
 assert_eq!((h::snapshot().live,h::snapshot().pending),(0,0));assert!(!h::healthy());
}

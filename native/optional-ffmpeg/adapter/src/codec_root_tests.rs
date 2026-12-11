// GPL-3.0-only. Actual selected context root lifecycle; children excluded.
use super::*;
use codec_root::CodecRoot;
fn decoder()->*const ffmpeg_sys_next::AVCodec {unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_FLAC)}}
#[test] fn codec_root_actual_null_singleton_stale_and_allocated_commit_refusal() {
 let o=backing::Owner::fresh_test();assert_eq!(codec_root::root_bytes(),864);
 codec_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{
 assert_eq!((o.ledger.counts().codec.bytes,o.ledger.counts().codec.pending),(864,1));
 unsafe{ffmpeg_sys_next::av_max_alloc(1)};
 })));
 struct Reset;impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
 let reset=Reset;assert_eq!(unsafe{CodecRoot::new(o,decoder())}.err().unwrap().status,LIMIT);drop(reset);
 assert!(o.ledger.counts().codec.retired());
 let mut c=unsafe{CodecRoot::new(o,decoder())}.unwrap();
 assert_eq!(unsafe{CodecRoot::new(o,decoder())}.err().unwrap().status,LIMIT);
 let stale=backing::Owner{generation:o.generation+1,..o};
 assert_eq!(unsafe{CodecRoot::new(stale,decoder())}.err().unwrap().status,LIMIT);
 codec_root::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||assert_eq!(o.ledger.counts().codec.bytes,864))));
 c.retire().unwrap();drop(c);assert!(o.ledger.counts().codec.retired());
 let frees=codec_root::NATIVE_FREE_CALLS.with(|v|v.get());codec_root::REFUSE_COMMIT.with(|v|v.set(true));
 assert_eq!(unsafe{CodecRoot::new(o,decoder())}.err().unwrap().status,POISONED);
 assert_eq!(codec_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);
 let c=o.ledger.counts().codec;assert_eq!((c.bytes,c.count,c.pending),(864,1,1));
}
#[test] fn codec_root_native_open_failure_preserves_primary_and_post_free_credit() {
 for refuse in [false,true] {
 let o=backing::Owner::fresh_test();let mut c=unsafe{CodecRoot::new(o,decoder())}.unwrap();
 unsafe{(*c.as_mut_ptr()).thread_count=1;(*c.as_mut_ptr()).sample_rate=-1;}
 let frees=codec_root::NATIVE_FREE_CALLS.with(|v|v.get());
 codec_root::REFUSE_CREDIT.with(|v|v.set(refuse));
 codec_root::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||assert_eq!((o.ledger.counts().codec.bytes,o.ledger.counts().codec.pending),(864,0)))));
 let e=c.open_audio().err().unwrap();assert_eq!((e.status,e.native,e.message),(IO,-22,"FFmpeg operation failed"));
 assert_eq!(codec_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);
 let c=o.ledger.counts();assert_eq!((c.codec.bytes,c.codec.count,c.codec.pending),(if refuse{864}else{0},usize::from(refuse),0));assert_eq!(c.faulted,refuse);
 }
}
#[test] fn codec_root_real_reconstruction_preserves_pcm_and_refuses_before_replacement() {
 std::thread::spawn(||{
 let raw=md5_root_tests::oracle();let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();
 assert_eq!(md5_root_tests::construct(s,id),OK);assert_eq!(s.counts().codec.count,1);
 codec_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=s.counts();assert_eq!((c.codec.count,c.codec.pending,c.count,c.frames.count),(1,1,2,2));})));
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);
 assert_eq!(md5_root_tests::decode_suffix(s,id,4097,&raw),Ok(8197));assert_eq!(s.counts().codec.peak_count,1);assert_eq!(s.close(id),OK);assert!(s.counts().codec.retired());
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
 let publication=s.test_publication(id).unwrap();let frees=codec_root::NATIVE_FREE_CALLS.with(|v|v.get());
 codec_root::REFUSE_CREDIT.with(|v|v.set(true));
 codec_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("no replacement codec allocation after failed original credit"))));
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),POISONED);
 assert_eq!(s.test_publication(id).unwrap(),publication);codec_root::BEFORE_ALLOC.with(|h|{h.borrow_mut().take();});
 let reads=m.calls;assert_eq!(s.serial(id,|_,_|Ok(OK)),POISONED);assert_eq!(m.calls,reads);
 assert_eq!(s.close(id),POISONED);assert_eq!(s.close(id),POISONED);
 let c=s.counts();assert_eq!((c.codec.bytes,c.codec.count,c.codec.pending),(864,1,0));assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
 assert!(c.frames.retired()&&c.md5.retired()&&c.avio.retired()&&c.buffers.retired()&&c.format.retired());
 assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().message,"Codec root credit invariant");
 assert_eq!(codec_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);assert!(s.begin_with_payload(m.source(),FLAC).is_err());
 println!("CODEC_ROOT reconstruction_suffix4100_exact=true peak_count1=true failed_credit_POISONED_original_message=true unchanged_publication=true no_replacement=true sole864_after_close=true");
 }).join().unwrap();
}
#[test] fn codec_root_normal_layout_witness() {println!("CODEC_LAYOUT Slot={} State={} Io={} Codec={}",size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),codec_root::root_bytes());}

#[test] fn codec_root_actual_constructor_open_failure_keeps_primary_and_original_publication() {
 for refuse in [false,true] {
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let publication=s.test_publication(id).unwrap();
 codec_root::BEFORE_OPEN.with(|h|*h.borrow_mut()=Some(Box::new(move|c|{unsafe{(*c.as_mut_ptr()).thread_count=1;(*c.as_mut_ptr()).sample_rate=-1;}codec_root::REFUSE_CREDIT.with(|v|v.set(refuse));})));
 let frees=codec_root::NATIVE_FREE_CALLS.with(|v|v.get());assert_eq!(md5_root_tests::construct(s,id),IO);
 assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!(codec_root::NATIVE_FREE_CALLS.with(|v|v.get()),frees+1);
 let e=s.diagnostic(id).unwrap().fault.unwrap();assert_eq!((e.status,e.native),(IO,-22));
 let c=s.counts();assert_eq!((c.bytes,c.count,c.pending),(0,0,0));assert!(c.format.retired()&&c.frames.retired()&&c.avio.retired()&&c.buffers.retired()&&c.md5.retired());
 assert_eq!((c.codec.bytes,c.codec.count,c.codec.pending),(if refuse{864}else{0},usize::from(refuse),0));
 assert_eq!(s.close(id),if refuse{POISONED}else{OK});assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-22);
 if refuse{assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status,POISONED);assert_eq!(s.close(id),POISONED);}
 }
}

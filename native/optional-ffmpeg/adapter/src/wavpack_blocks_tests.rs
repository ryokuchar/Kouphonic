// GPL-3.0-only. Actual WavPack child lifetimes, failure priority and immutable lane membership.
use super::*;
use crate::wavpack_blocks as wb;
pub(super) struct Close(pub(super) &'static slot::Slot,pub(super) u64);
impl Drop for Close {fn drop(&mut self){let _=self.0.close(self.1);}}
struct Reset;
impl Drop for Reset {fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
pub(super) fn memory(bits:u32)->md5_root_tests::Memory {
 let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 md5_root_tests::Memory{bytes:std::fs::read(root.join(format!("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/wavpack{bits}.wv"))).unwrap(),calls:0}
}
pub(super) fn open(m:&mut md5_root_tests::Memory)->(&'static slot::Slot,u64,Close){let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),WAVPACK).unwrap();let close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);assert_eq!(first(s,id),OK);(s,id,close)}
pub(super) fn first(s:&'static slot::Slot,id:u64)->u32 {let mut data=[0i32;2];let mut pcm=Pcm{size:size_of::<Pcm>()as u32,reserved:0,data:data.as_mut_ptr().cast(),capacity_bytes:8,frames:0,representation:0,start_frame:0};let mut spec=Spec{size:size_of::<Spec>()as u32,..Default::default()};let code=s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().read(&mut pcm,&mut spec)});if code==OK{assert_eq!((pcm.frames,pcm.start_frame,pcm.representation),(1,0,I32));assert_eq!(data,[-29863*65536,-28866*65536]);}code}
pub(super) fn suffix(s:&'static slot::Slot,id:u64,mut at:u64,bits:u32) {
 let mut data=[0i32;2048];let mut pcm=Pcm{size:size_of::<Pcm>()as u32,reserved:0,data:data.as_mut_ptr().cast(),capacity_bytes:8192,frames:0,representation:0,start_frame:0};let mut spec=Spec{size:size_of::<Spec>()as u32,..Default::default()};
 for _ in 0..64 {
  let status=s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().read(&mut pcm,&mut spec)});
  if status==EOF{assert_eq!((pcm.frames,pcm.start_frame,at),(0,32768,32768));return;}
  assert_eq!(status,OK);assert!(pcm.frames>0);assert_eq!((pcm.start_frame,pcm.representation,spec.channels,spec.valid_bits),(at,I32,2,bits));
  for n in 0..pcm.frames as usize {for ch in 0..2 {let x=(((at as usize+n)*193+ch*997+137)%60001)as i32-30000;assert_eq!(data[2*n+ch],x*65536,"frame={} ch={ch} bits={bits}",at+n as u64);}}
  at+=pcm.frames as u64;
 }panic!("WavPack explicit EOF absent");
}
#[test]fn wavpack_blocks_ordinary_exact_formula_full_seek_and_original_close(){
 println!("WAVPACK_BLOCK_LAYOUT blocks={} slot={} state={} io={}",size_of::<wb::Blocks>(),size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>());wb::sizes().unwrap();
 for bits in [16,24,32] {let mut m=memory(bits);let(s,id,_close)=open(&mut m);assert_eq!(s.counts().wavpack_blocks.counts(),(68464,1,0));suffix(s,id,1,bits);assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(4097)),OK);suffix(s,id,4097,bits);let c=s.counts().wavpack_blocks;assert_eq!((c.creates,c.frees),(2,1));assert_eq!(s.close(id),OK);let c=s.counts().wavpack_blocks;assert!(c.retired());assert_eq!((c.creates,c.frees),(2,2));println!("WAVPACK_BLOCK_PRODUCTION bits={bits} full32768 seek4097_suffix28671 exact_independent_formula=true original_close2=true");}
}
#[test]fn wavpack_blocks_actual_allocation_failures_and_panics(){
 for mode in 0..6 {let _reset=Reset;let mut m=memory(16);let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),WAVPACK).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);let before=s.test_publication(id).unwrap();
 match mode{0=>wb::REFUSE_RESERVE.with(|v|v.set(true)),1|2=>wb::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{unsafe{ffmpeg_sys_next::av_max_alloc(68463);}if mode==2{wb::REFUSE_ROLLBACK.with(|v|v.set(true));}}))),3=>wb::REFUSE_COMMIT.with(|v|v.set(true)),4=>wb::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("WavPack reserve panic")))),_=>wb::AFTER_COMMIT.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("WavPack commit panic"))))};
 let status=first(s,id);println!("WV_BLOCK_FAILURE mode={mode} status={status} diagnostic={:?}",s.diagnostic(id).unwrap().fault);assert_ne!(status,OK);assert_eq!(s.test_publication(id).unwrap(),before);
 if matches!(mode,1|2){assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-1094995529);}
 let c=s.counts();assert_eq!(c.wavpack_blocks.counts(),if mode<2{(0,0,0)}else{(68464,1,usize::from(mode!=5))},"mode={mode}");
 let code=if mode<2{OK}else{POISONED};assert_eq!(s.close(id),code);let c=s.counts();assert!(c.codec.retired()&&c.codec_private.retired()&&c.frames.retired()&&c.format.retired());assert_eq!(s.close(id),code);assert_eq!(s.counts(),c);
 }
}
#[test]fn wavpack_blocks_actual_close_credit_refusal_and_replay_pin_only_original(){
 for panic_credit in [false,true] {let mut m=memory(16);let(s,id,_close)=open(&mut m);let original=s.counts();
 wb::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{assert_eq!(s.counts().wavpack_blocks.counts(),(68464,1,0));if panic_credit{panic!("WavPack physical free panic");}})));
 if !panic_credit {wb::REFUSE_CREDIT.with(|v|v.set(true));}
 assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.wavpack_blocks.counts(),(68464,1,0));assert_eq!((c.wavpack_blocks.creates,c.wavpack_blocks.frees),(1,1));assert_eq!(c.wavpack_blocks.rows[0].status,3);assert!(c.codec.retired()&&c.codec_private.retired()&&c.frames.retired()&&c.format.retired());
 let raw=(s.owner(id).ledger as *const backing::Ledger).cast_mut().cast();assert_eq!(unsafe{wb::event(raw,id,original.common.nonce,original.common.parent,45,6,original.wavpack_blocks.rows[0].pointer,68464)},POISONED);assert_eq!(s.counts(),c);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);assert!(s.begin_with_payload(m.source(),WAVPACK).is_err());}
}
#[test]fn wavpack_blocks_actual_seek_failed_credit_fences_replacement_publication(){let mut m=memory(16);let(s,id,_close)=open(&mut m);let before=s.test_publication(id).unwrap();wb::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(4097)),POISONED);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.wavpack_blocks.counts(),(68464,1,0));assert_eq!((c.wavpack_blocks.creates,c.wavpack_blocks.frees),(1,1));assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);}
fn fake()->backing::Owner{let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.common.nonce=1;c.common.parent=0x1000;c.common.phase=3;}o}
fn call(o:backing::Owner,i:usize,a:u32,p:usize)->u32{unsafe{wb::event((o.ledger as *const backing::Ledger).cast_mut().cast(),o.generation,1,0x1000,45+i as u32,a,p,68464)}}
#[test]fn wavpack_blocks_logical_18_lane_grant_single_pending_and_no_same_parent_reuse(){
 let o=fake();for i in 0..18 {assert_eq!(call(o,i,2,0),0);if i==0{let rows=o.ledger.counts().wavpack_blocks.rows;assert_eq!(call(o,1,2,0),LIMIT);assert_eq!(o.ledger.counts().wavpack_blocks.rows,rows);}assert_eq!(call(o,i,3,0x10000+i*0x20000),0);}
 assert_eq!(o.ledger.counts().wavpack_blocks.counts(),(1232352,18,0));let rows=o.ledger.counts().wavpack_blocks.rows;assert_eq!(call(o,18,2,0),POISONED);assert_eq!(o.ledger.counts().wavpack_blocks.rows,rows);
 for i in 0..18{assert_eq!(call(o,i,6,0x10000+i*0x20000),0);}assert!(o.ledger.counts().wavpack_blocks.retired());assert_eq!(call(o,0,2,0),LIMIT);assert!(o.ledger.counts().wavpack_blocks.retired());println!("WAVPACK_BLOCK_LOGICAL max1232352_18=true single_pending=true callback_only_not_physical_pressure=true");
}
#[test]fn wavpack_blocks_incoming_and_post_hold_stale_or_changed_ticket_are_read_only(){
 let mut m=memory(16);let(s,id,_close)=open(&mut m);let original=s.counts();let n=original.common.nonce;let parent=original.common.parent;let pointer=original.wavpack_blocks.rows[0].pointer;
 for change in 0..6 {let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();*c=original;c.generation=o.generation;}let raw=(o.ledger as *const backing::Ledger).cast_mut().cast();let before=o.ledger.counts();
 for(g,nn,pp,site,p)in[(o.generation+1,n,parent,45,pointer),(o.generation,n+1,parent,45,pointer),(o.generation,n,parent^8,45,pointer),(o.generation,n,parent,46,pointer),(o.generation,n,parent,45,pointer^8)]{assert_eq!(unsafe{wb::event(raw,g,nn,pp,site,6,p,68464)},POISONED);assert_eq!(o.ledger.counts(),before);}
 wb::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let mut c=o.ledger.0.lock().unwrap();match change{0=>c.generation+=1,1=>c.common.nonce+=1,2=>c.common.parent^=8,3=>c.wavpack_blocks.rows[0].pointer^=8,4=>c.wavpack_blocks.used^=2,_=>c.wavpack_blocks.rows[0].status=3}})));
 assert_eq!(unsafe{wb::event(raw,o.generation,n,parent,45,6,pointer,68464)},POISONED);let mut expected=before;match change{0=>expected.generation+=1,1=>expected.common.nonce+=1,2=>expected.common.parent^=8,3=>expected.wavpack_blocks.rows[0].pointer^=8,4=>expected.wavpack_blocks.used^=2,_=>expected.wavpack_blocks.rows[0].status=3};assert_eq!(o.ledger.counts(),expected);}
 assert_eq!(s.close(id),OK);
}
#[test]fn wavpack_blocks_post_hold_panic_cannot_poison_changed_successor(){let o=fake();assert_eq!(call(o,0,2,0),0);assert_eq!(call(o,0,3,0x10000),0);let before=o.ledger.counts();wb::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{o.ledger.0.lock().unwrap().wavpack_blocks.rows[0].pointer=0x20000;panic!("changed successor");})));assert_eq!(call(o,0,6,0x10000),POISONED);let mut expected=before;expected.wavpack_blocks.rows[0].pointer=0x20000;assert_eq!(o.ledger.counts(),expected);}
#[test]fn wavpack_blocks_actual_null_and_allocated_cleanup_panics_keep_original_native_priority(){
 for allocated in [false,true] {let _reset=Reset;let mut m=memory(16);let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),WAVPACK).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);
  if allocated {wb::REFUSE_COMMIT.with(|v|v.set(true));wb::AFTER_PENDING_FREE.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("WavPack allocated cleanup panic"))));}
  else {wb::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(68463)})));wb::AFTER_NULL.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("WavPack NULL rollback panic"))));}
  assert_ne!(first(s,id),OK);let c=s.counts();assert_eq!(c.wavpack_blocks.counts(),(68464,1,1));assert_eq!(c.wavpack_blocks.rows[0].status,3);assert_eq!(c.wavpack_blocks.pending_frees,u64::from(allocated));
  if !allocated {assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().native,-1094995529);}
  assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);
 }
}

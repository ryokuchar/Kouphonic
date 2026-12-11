// GPL-3.0-only. Original extended arrays, real native copies/realloc/free.
use super::*;
use crate::{wavpack_arrays as ar,wavpack_blocks_tests as wb,wavpack_pcm as pcm};
struct Reset;impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
fn set(site:u32,h:&'static std::thread::LocalKey<ar::Hook>,f:impl FnOnce()+'static){h.with(|v|*v.borrow_mut()=Some((site,Box::new(f))));}
fn context(s:&'static slot::Slot,id:u64)->*mut ffmpeg_sys_next::AVCodecContext{let mut p=ptr::null_mut();assert_eq!(s.serial(id,|_,st|{p=st.decoder.as_mut().unwrap().test_codec_ptr();Ok(OK)}),OK);p}
struct Frame(*mut ffmpeg_sys_next::AVFrame);
impl Frame{
 fn new()->Self{let p=unsafe{ffmpeg_sys_next::av_frame_alloc()};assert!(!p.is_null());Self(p)}
 fn get(&mut self,ctx:*mut ffmpeg_sys_next::AVCodecContext,channels:u32)->i32{unsafe{pcm::kp_wavpack_pcm_frame_v1(ctx,self.0,17,channels,2)}}
 fn clone_frame(&self)->Option<Self>{let p=unsafe{ffmpeg_sys_next::av_frame_clone(self.0)};(!p.is_null()).then_some(Self(p))}
}
impl Drop for Frame{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_frame_free(&mut self.0)}}}
fn view()->[u64;8]{let mut v=[64,1,0,0,0,0,0,0];assert_eq!(unsafe{ar::kp_wv_array_view_v1(&mut v)},0);v}
fn memory(ch:u32)->md5_root_tests::Memory{let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());md5_root_tests::Memory{bytes:std::fs::read(root.join(format!("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-wavpack-arrays-r1/fixtures-r1/marker-c{ch}.wv"))).unwrap(),calls:0}}
fn begin(m:&mut md5_root_tests::Memory)->(&'static slot::Slot,u64,wb::Close){let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),WAVPACK).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);(s,id,wb::Close(s,id))}
fn read(s:&'static slot::Slot,id:u64,ch:usize,capacity:usize)->(u32,u32){let mut data=vec![0i32;capacity*ch];let mut out=Pcm{size:size_of::<Pcm>()as u32,reserved:0,data:data.as_mut_ptr().cast(),capacity_bytes:(data.len()*4)as u64,frames:0,representation:0,start_frame:0};let mut spec=Spec{size:size_of::<Spec>()as u32,..Default::default()};let code=s.serial(id,|_,st|unsafe{st.decoder.as_mut().unwrap().read(&mut out,&mut spec)});if code==OK{assert_eq!((out.representation,spec.channels,spec.valid_bits),(I32,ch as u32,16));for i in 0..out.frames as usize{for c in 0..ch{let x=(((out.start_frame as usize+i)*193+c*997+137)%60001)as i32-30000;assert_eq!(data[i*ch+c],x*65536,"frame={} channel={c}",out.start_frame as usize+i);}}}else{assert_eq!(out.frames,0);} (code,out.frames)}
fn suffix(s:&'static slot::Slot,id:u64,ch:usize,mut at:u64){for _ in 0..128{let(code,frames)=read(s,id,ch,257);if code==EOF{assert_eq!((frames,at),(0,8197));return;}assert_eq!(code,OK);assert!(frames>0);at+=frames as u64;}panic!("Wide WavPack explicit EOF absent")}
#[test]fn wavpack_arrays_layout_and_same_library_registry_witness(){ar::sizes().unwrap();assert_eq!(view()[2],0);println!("WAVPACK_ARRAY_LAYOUT row={} ledger={} slot={} state={} io={} native_static={}",size_of::<ar::Root>(),size_of::<ar::Arrays>(),size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),ar::NATIVE_STATIC);}
#[test]fn wavpack_arrays_selected_wide_full_seek_and_independent_formula(){for ch in[9,18]{let mut m=memory(ch);let(s,id,_close)=begin(&mut m);suffix(s,id,ch as usize,0);assert!(s.counts().wavpack_arrays.creates>=2);assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(4097)),OK);suffix(s,id,ch as usize,4097);assert_eq!(s.close(id),OK);assert!(s.counts().wavpack_arrays.retired());assert_eq!(view()[2],0);println!("WAVPACK_ARRAY_PRODUCTION channels={ch} full8197 seek4097_suffix4100 independent_formula=true explicit_EOF=true");}}
#[test]fn wavpack_arrays_actual_move_clone_and_late_parent_retirement(){let mut m=wb::memory(16);let(s,id,_close)=wb::open(&mut m);let mut a=Frame::new();assert_eq!(a.get(context(s,id),18),0);assert_eq!(s.counts().wavpack_arrays.counts(),(224,2,0));let before=s.counts().wavpack_arrays;let moved=Frame::new();unsafe{ffmpeg_sys_next::av_frame_move_ref(moved.0,a.0)};assert_eq!(s.counts().wavpack_arrays,before);assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().test_retire_parent().map(|_|OK)),OK);assert_eq!(s.counts().common.phase,0);let clone=moved.clone_frame().expect("retained array ancestry permits late copy");assert_eq!(s.counts().wavpack_arrays.counts(),(448,4,0));drop((moved,clone,a));assert!(s.counts().wavpack_arrays.retired());assert_eq!(view()[2],0);assert_eq!(s.close(id),OK);}
#[test]fn wavpack_arrays_actual_three_per_kind_and_fourth_refused_before_malloc(){let mut m=wb::memory(16);let(s,id,_close)=wb::open(&mut m);assert_eq!(s.serial(id,|_,st|{unsafe{ffmpeg_sys_next::av_frame_unref(st.decoder.as_mut().unwrap().test_frame_ptr())};Ok(OK)}),OK);let mut a=Frame::new();assert_eq!(a.get(context(s,id),18),0);let b=a.clone_frame().unwrap();let c=a.clone_frame().unwrap();assert_eq!(s.counts().wavpack_arrays.counts(),(672,6,0));let before=s.counts().wavpack_arrays.creates;assert!(a.clone_frame().is_none());assert_eq!(s.counts().wavpack_arrays.primary,Some(decode::Fault::new(LIMIT,"WavPack extended array allocation grant")));assert_eq!(s.counts().wavpack_arrays.creates,before);assert_eq!(view()[2],6);drop((a,b,c));assert!(s.counts().wavpack_arrays.retired());assert_eq!(view()[2],0);assert_eq!(s.close(id),OK);println!("WAVPACK_ARRAY_NATIVE actual_six_original_requests672=true fourth_pair_refused_before_malloc=true");}
#[test]fn wavpack_arrays_actual_null_rollback_and_native_error_priority(){for site in[71,72]{for refuse in[false,true]{let _reset=Reset;let mut m=memory(18);let(s,id,_close)=begin(&mut m);let before=s.test_publication(id).unwrap();set(site,&ar::BEFORE_ALLOC,move||{unsafe{ffmpeg_sys_next::av_max_alloc(if site==71{143}else{79})};if refuse{ar::REFUSE_ROLLBACK.with(|v|v.set(site));}});let(code,frames)=read(s,id,18,1);assert_ne!(code,OK);assert_eq!(frames,0);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.close(id),if refuse{POISONED}else{OK});assert_eq!(s.counts().wavpack_arrays.counts(),if refuse{(if site==71{144}else{80},1,1)}else{(0,0,0)});assert_eq!(view()[2],0);}}}
#[test]fn wavpack_arrays_actual_commit_reserve_and_cleanup_panics_keep_failed_charge(){for site in[71,72]{for mode in 0..5{let mut m=memory(18);let(s,id,_close)=begin(&mut m);let before=s.test_publication(id).unwrap();match mode{0=>ar::REFUSE_COMMIT.with(|v|v.set(site)),1=>set(site,&ar::BEFORE_ALLOC,||panic!("array reserve panic")),2=>set(site,&ar::AFTER_COMMIT,||panic!("array commit panic")),3=>{ar::REFUSE_COMMIT.with(|v|v.set(site));set(site,&ar::AFTER_PENDING_FREE,||panic!("array failed-work physical cleanup panic"));},_=>{let _reset=Reset;set(site,&ar::BEFORE_ALLOC,move||unsafe{ffmpeg_sys_next::av_max_alloc(if site==71{143}else{79})});set(site,&ar::AFTER_NULL,||panic!("array NULL rollback panic"));}}
 let _reset=Reset;let(code,frames)=read(s,id,18,1);assert_ne!(code,OK);assert_eq!(frames,0);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.wavpack_arrays.counts(),(if site==71{144}else{80},1,usize::from(mode!=2)));assert!(c.wavpack_pcm.retired()&&c.wavpack_controls.retired()&&c.wavpack_framepool.retired());assert_eq!(view()[2],0);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);}}}
#[test]fn wavpack_arrays_actual_final_free_refusal_or_panic_pins_only_original(){for site in[71,72]{for panic in[false,true]{let mut m=memory(9);let(s,id,_close)=begin(&mut m);assert_eq!(read(s,id,9,1),(OK,1));let bytes=if site==71{72}else{8};set(site,&ar::AFTER_FREE,move||{assert!(s.counts().wavpack_arrays.counts().0>=bytes);if panic{panic!("array post physical free panic");}});if !panic{ar::REFUSE_CREDIT.with(|v|v.set(site));}assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!(c.wavpack_arrays.counts(),(bytes,1,0));assert_eq!(c.wavpack_arrays.retirement,Some(decode::Fault::new(POISONED,if panic{"WavPack extended array callback panic"}else{"WavPack extended array credit invariant"})));assert!(c.wavpack_pcm.retired()&&c.wavpack_controls.retired()&&c.wavpack_framepool.retired());assert_eq!(view()[2],0);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);assert!(s.begin_with_payload(m.source(),WAVPACK).is_err());}}}
#[test]fn wavpack_arrays_actual_failed_seek_retirement_keeps_publication(){let mut m=memory(9);let(s,id,_close)=begin(&mut m);assert_eq!(read(s,id,9,1),(OK,1));let before=s.test_publication(id).unwrap();ar::REFUSE_CREDIT.with(|v|v.set(71));assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(4097)),POISONED);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::Fault::new(POISONED,"WavPack extended array credit invariant")));assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().wavpack_arrays.counts(),(72,1,0));assert_eq!(view()[2],0);}
#[test]fn wavpack_arrays_actual_realloc_consumption_preserves_successor_and_children(){let mut m=wb::memory(16);let(s,id,_close)=wb::open(&mut m);let ctx=context(s,id);let mut a=Frame::new();let mut b=Frame::new();assert_eq!(a.get(ctx,9),0);assert_eq!(b.get(ctx,18),0);assert_eq!(s.counts().wavpack_arrays.counts(),(304,4,0));assert_eq!(unsafe{ffmpeg_sys_next::av_frame_replace(a.0,b.0)},0);assert_eq!(s.counts().wavpack_arrays.counts(),(448,4,0));assert_eq!(s.counts().wavpack_arrays.consumes,1);for ch in 0..18{assert!(!unsafe{ffmpeg_sys_next::av_frame_get_plane_buffer(a.0,ch)}.is_null());}drop((a,b));assert_eq!(view()[2],0);assert!(s.counts().wavpack_arrays.retired());assert_eq!(s.close(id),OK);}
#[test]fn wavpack_arrays_actual_realloc_null_commit_and_consumed_credit_failures(){for mode in 0..3{let _reset=Reset;let mut m=wb::memory(16);let(s,id,_close)=wb::open(&mut m);let ctx=context(s,id);let mut a=Frame::new();let mut b=Frame::new();assert_eq!(a.get(ctx,9),0);assert_eq!(b.get(ctx,18),0);match mode{0=>set(72,&ar::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(79)}),1=>ar::REFUSE_COMMIT.with(|v|v.set(72)),_=>ar::REFUSE_CONSUME.with(|v|v.set(72))};assert_eq!(unsafe{ffmpeg_sys_next::av_frame_replace(a.0,b.0)},-12);drop((a,b));assert_eq!(view()[2],0);assert_eq!(s.close(id),if mode==0{OK}else{POISONED});let c=s.counts();assert_eq!(c.wavpack_arrays.counts(),match mode{0=>(0,0,0),1=>(80,1,1),_=>(8,1,0)});assert!(c.wavpack_pcm.retired()&&c.wavpack_controls.retired());assert_eq!(s.close(id),if mode==0{OK}else{POISONED});assert_eq!(s.counts(),c);}}
fn fake()->backing::Owner{let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.common.nonce=1;c.common.parent=0x1000;c.common.phase=3;}o}
fn call(o:backing::Owner,site:u32,a:u32,p:usize,b:usize)->u32{unsafe{ar::event((o.ledger as *const backing::Ledger).cast_mut().cast(),o.generation,1,0x1000,site,a,p,b)}}
#[test]fn wavpack_arrays_logical_single_pending_serial_exhaustion_and_stale_replay(){let o=fake();let k=call(o,71,2,0,144);assert_eq!(k&255,0);let rows=o.ledger.counts().wavpack_arrays.roots;assert_eq!(call(o,72,2,0,80),LIMIT);assert_eq!(o.ledger.counts().wavpack_arrays.roots,rows);assert_eq!(call(o,71,k|3,0x2000,144),0);let before=o.ledger.counts();for(site,a,p,b)in[(72,k|6,0x2000,144),(71,k|6,0x2008,144),(71,(k+256)|6,0x2000,144),(71,k|6,0x2000,136)]{assert_eq!(call(o,site,a,p,b),POISONED);assert_eq!(o.ledger.counts(),before);}assert_eq!(call(o,71,k|6,0x2000,144),0);let after=o.ledger.counts();assert_eq!(call(o,71,k|6,0x2000,144),POISONED);assert_eq!(o.ledger.counts(),after);{o.ledger.0.lock().unwrap().wavpack_arrays.next_serial=0x00ff_ffff;}assert_eq!(call(o,71,2,0,144),LIMIT);assert!(o.ledger.counts().wavpack_arrays.retired());}
#[test]fn wavpack_arrays_post_hold_changed_or_retired_ticket_is_read_only(){let o=fake();let k=call(o,71,2,0,144);assert_eq!(call(o,71,k|3,0x2000,144),0);set(71,&ar::AFTER_FREE,move||{let mut c=o.ledger.0.lock().unwrap();c.wavpack_arrays.roots[0].serial+=256;});assert_eq!(call(o,71,k|6,0x2000,144),POISONED);let c=o.ledger.counts();assert!(!c.faulted);assert_eq!(c.wavpack_arrays.counts(),(144,1,0));assert_eq!(c.wavpack_arrays.frees,0);}

#[test]fn wavpack_arrays_actual_failed_read_retirement_keeps_exact_fault_zero_frames_and_publication(){for panic in[false,true]{let mut m=memory(9);let(s,id,_close)=begin(&mut m);assert_eq!(read(s,id,9,8197),(OK,8197));let before=s.test_publication(id).unwrap();if panic{set(71,&ar::AFTER_FREE,||panic!("array read retirement panic"));}else{ar::REFUSE_CREDIT.with(|v|v.set(71));}assert_eq!(read(s,id,9,1),(POISONED,0));assert_eq!(s.test_publication(id).unwrap(),before);let expected=decode::Fault::new(POISONED,if panic{"WavPack extended array callback panic"}else{"WavPack extended array credit invariant"});assert_eq!(s.diagnostic(id).unwrap().fault,Some(expected));assert_eq!(s.close(id),POISONED);assert_eq!(s.diagnostic(id).unwrap().fault,Some(expected));assert_eq!(s.counts().wavpack_arrays.counts(),(72,1,0));}}
#[test]fn wavpack_arrays_genuine_second_malloc_null_keeps_priority_over_later_first_array_cleanup(){for panic in[false,true]{let _reset=Reset;let mut m=memory(18);let(s,id,_close)=begin(&mut m);let before=s.test_publication(id).unwrap();set(72,&ar::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(79)});if panic{set(71,&ar::AFTER_FREE,||panic!("array cleanup after genuine second-array malloc NULL"));}else{ar::REFUSE_CREDIT.with(|v|v.set(71));}assert_eq!(read(s,id,18,1),(LIMIT,0));assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.close(id),POISONED);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.counts().wavpack_arrays.counts(),(144,1,0));assert_eq!(view()[2],0);}}

#[test]
fn wavpack_arrays_wide_shape_retirement_keeps_exact_fault_zero_frames_and_publication() {
    for ch in [9, 18] {
        for panic in [false, true] {
            let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
            let mut m = md5_root_tests::Memory {
                bytes: std::fs::read(root.join(format!("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-wavpack-arrays-r2/fixtures-r1/shape-c{ch}.wv"))).unwrap(),
                calls: 0,
            };
            let (s, id, _close) = begin(&mut m);
            let boundary = if ch == 9 {24000} else {30000};
            let mut at = 0;
            while at < boundary {
                let want = (boundary - at).min(1024);
                let (code, frames) = read(s, id, ch, want);
                assert_eq!(code, OK);
                assert!(frames > 0 && frames as usize <= want);
                at += frames as usize;
            }
            let before = s.test_publication(id).unwrap();
            assert_eq!(before.unwrap().0, boundary as u64);
            let arrays_before = s.counts().wavpack_arrays;
            let pcm_before = s.counts().wavpack_pcm;
            let expected = decode::Fault::new(POISONED, if panic {
                "WavPack FramePool callback panic"
            } else {
                "WavPack FramePool credit invariant"
            });
            if panic {
                crate::wavpack_framepool::AFTER_FREE.with(|v| *v.borrow_mut() = Some(Box::new(|| panic!("wide shape FramePool retirement panic"))));
            } else {
                crate::wavpack_framepool::REFUSE_CREDIT.with(|v| v.set(true));
            }
            let result = read(s, id, ch, 64);
            let observed = s.diagnostic(id).unwrap().fault;
            println!("WIDE_SHAPE channels={ch} panic={panic} result={result:?} observed={observed:?} expected={expected:?}");
            assert_eq!(observed, Some(expected));
            assert_eq!(result, (POISONED, 0));
            assert_eq!(s.test_publication(id).unwrap(), before);
            let c = s.counts();
            assert_eq!(c.first_codec_retirement, Some(expected));
            assert_eq!(c.wavpack_framepool.retirement, Some(expected));
            assert_eq!(c.wavpack_arrays.primary, Some(expected));
            assert_eq!(c.wavpack_pcm.primary, None);
            assert_eq!(c.wavpack_arrays.creates, arrays_before.creates);
            assert_eq!(c.wavpack_arrays.next_serial, arrays_before.next_serial);
            assert_eq!(c.wavpack_pcm.pool_creates, pcm_before.pool_creates + 1);
            assert_eq!(c.wavpack_pcm.data_creates, pcm_before.data_creates);
            assert_eq!(s.close(id), POISONED);
            assert_eq!(s.diagnostic(id).unwrap().fault, Some(expected));
            let c = s.counts();
            assert_eq!(c.wavpack_framepool.counts(), (216, 1, 0));
            assert!(c.wavpack_arrays.retired() && c.wavpack_pcm.retired() && c.wavpack_controls.retired());
            assert_eq!(view()[2], 0);
            assert_eq!(s.close(id), POISONED);
            assert_eq!(s.counts(), c);
        }
    }
}

#[test]
fn wavpack_arrays_genuine_work_cleanup_same_fault_keeps_native_priority() {
    for site in [71, 72] {
        let mut m = memory(18);
        let (s, id, _close) = begin(&mut m);
        let before = s.test_publication(id).unwrap();
        set(site, &ar::AFTER_COMMIT, || panic!("genuine array allocated-work panic"));
        set(site, &ar::AFTER_PENDING_FREE, || panic!("later array cleanup with identical Fault"));
        assert_eq!(read(s, id, 18, 1), (LIMIT, 0));
        assert_eq!(s.test_publication(id).unwrap(), before);
        let c = s.counts();
        assert!(c.wavpack_arrays.primary.is_some());
        assert_eq!(c.wavpack_arrays.primary, c.first_codec_retirement);
        assert_eq!(c.wavpack_framepool.retirement, None);
        assert_eq!(s.diagnostic(id).unwrap().fault, Some(decode::native(-12)));
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.diagnostic(id).unwrap().fault, Some(decode::native(-12)));
        assert_eq!(s.counts().wavpack_arrays.counts(), (if site == 71 {144} else {80}, 1, 0));
        assert_eq!(view()[2], 0);
        println!("ARRAY_PRIORITY site={site} identical_work_cleanup_fault_keeps_native_minus12=true");
    }
}

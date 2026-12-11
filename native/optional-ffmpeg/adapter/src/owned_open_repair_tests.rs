
#[test]fn review_owned_open_native_failure_precedes_URL_credit_retirement(){
 let _reset=open_reset();source_exec_actual_native_module_origins();let(s,id,o,m)=setup(true);
 let memory=m as*mut Memory as usize;
 after_stage(3,Box::new(move|_,_|{crate::format_url::REFUSE_CREDIT.with(|v|v.set(true));unsafe{(&mut*(memory as*mut Memory)).bytes.fill(0)}}));
 let code=s.reqopt_prepare_native_open(id);let c=o.ledger.counts();let primary=c.reqopt.primary.unwrap();
 println!("url_retirement_precedence={{\"status\":{code},\"primary_status\":{},\"primary_native\":{},\"actual_native\":{},\"entered\":{},\"URL_retirement\":{},\"URL_dead\":{},\"URL_debt\":{},\"payload_allocations\":{},\"payload_frees\":{},\"page_retired\":{}}}",primary.status,primary.native,c.reqopt_open.native_code,c.reqopt_open.entered,c.format_url.retirement.is_some(),c.format_url.dead,c.format_url.counts.bytes,c.reqopt_payload.allocations,c.reqopt_payload.frees,c.reqopt_native.retired());
 assert!(c.reqopt_open.native_code<0,"The actual header must fail before URL free/credit");
 assert!(c.format_url.retirement.is_some()&&c.format_url.dead&&c.format_url.counts.bytes==1);
 assert_eq!(code,INVALID,"Earlier actual native failure must precede later URL retirement failure");
 assert_eq!(primary.native,c.reqopt_open.native_code,"Preserve the actual original native error");
}

// GPL-3.0-only. F1 crossings use original native flow; direct return models are logical.
struct UrlRepairReset{_open:OpenReset}
impl Drop for UrlRepairReset{fn drop(&mut self){crate::format_url::REFUSE_COMMIT.with(|v|v.set(false));crate::format_url::REFUSE_CREDIT.with(|v|v.set(false));}}
fn url_repair_reset()->UrlRepairReset{UrlRepairReset{_open:open_reset()}}
fn url_repair_debt(c:&crate::backing::Counts){assert!(c.format_url.dead&&c.format_url.retirement.is_some());assert_eq!((c.format_url.counts.bytes,c.format_url.counts.count),(1,1));assert_eq!((c.reqopt_payload.allocations,c.reqopt_payload.frees),(12,12));assert!(c.reqopt_native.retired());}
fn url_repair_logical()->(Owner,crate::format_url::Input,crate::decode::Fault){
 let o=Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format=crate::format_root::FormatCounts{bytes:632,count:1,pending:0,peak_bytes:632,peak_count:1};c.format_default.parent=0x1000;c.format_default.phase=3;c.format_default.work_done=true;}
 let input=crate::format_url::issue(o,0x1000).unwrap();let debt=crate::decode::Fault::new(POISONED,"Logical retained URL retirement");
 {let mut c=o.ledger.0.lock().unwrap();let f=&mut c.format_url;f.phase=4;f.dead=true;f.status=3;f.counts.bytes=1;f.counts.count=1;f.retirement=Some(debt);}
 (o,input,debt)
}
#[test]fn url_repair_operational_return_authentication_cannot_be_bypassed_by_retirement(){
 let(o,input,_)=url_repair_logical();let before=o.ledger.counts();
 for mode in 0..9{let mut bad=input;match mode{0=>bad.size=0,1=>bad.version=2,2=>bad.event=None,3=>bad.ledger=std::ptr::null_mut(),4=>bad.generation+=1,5=>bad.constructor+=1,6=>bad.work+=1,7=>bad.parent+=8,_=>bad.constructor=0};assert!(crate::format_url::returned_operation(o,bad,-1094995529,0).is_err());assert_eq!(o.ledger.counts(),before);}
 crate::format_url::returned_operation(o,input,-1094995529,0).unwrap();let completed=o.ledger.counts();assert!(completed.format_url.work_done);assert_eq!(completed.format_url.retirement,before.format_url.retirement);assert_eq!(completed.format_url.counts,before.format_url.counts);
 assert!(crate::format_url::returned_operation(o,input,-1094995529,0).is_err());assert_eq!(o.ledger.counts(),completed);
}
#[test]fn url_repair_ordinary_return_and_success_invariant_still_report_faults(){
 let(o,input,debt)=url_repair_logical();assert_eq!(crate::format_url::returned(o,input,-1094995529,0),Err(debt));let c=o.ledger.counts();assert!(c.format_url.work_done&&c.format_url.dead);assert_eq!(c.format_url.counts.bytes,1);
 let(o,input,debt)=url_repair_logical();let primary=crate::decode::Fault::new(LIMIT,"Logical earlier URL operational failure");o.ledger.0.lock().unwrap().format_url.primary=Some(primary);assert_eq!(crate::format_url::returned_operation(o,input,-1094995529,0),Err(primary));assert_eq!(o.ledger.counts().format_url.retirement,Some(debt));
 let(o,input,debt)=url_repair_logical();let error=crate::format_url::returned_operation(o,input,0,0).unwrap_err();assert_eq!(error.message,"Format URL return invariant");assert_eq!(o.ledger.counts().format_url.retirement,Some(debt));assert_eq!(o.ledger.counts().format_url.counts.bytes,1);
}
#[test]fn url_repair_actual_URL_primary_precedes_native_propagation_and_credit_debt(){
 let _reset=url_repair_reset();let(s,id,o,_)=setup(true);after_stage(2,Box::new(|_,_|{crate::format_url::REFUSE_COMMIT.with(|v|v.set(true));crate::format_url::REFUSE_CREDIT.with(|v|v.set(true));}));
 assert_eq!(s.reqopt_prepare_native_open(id),POISONED);let c=o.ledger.counts();assert_eq!(c.reqopt.primary,c.format_url.primary);assert_eq!(c.reqopt.primary.unwrap().message,"Format URL commit invariant");assert_eq!(c.reqopt.primary.unwrap().native,0);assert!(c.reqopt_open.native_code<0);url_repair_debt(&c);let before=c.format_url;assert_eq!(s.close(id),POISONED);assert_eq!(o.ledger.counts().format_url,before);
}
#[test]fn url_repair_actual_typed_refusal_keeps_native0_before_URL_credit_debt(){
 let _reset=url_repair_reset();let(s,id,o,_)=setup(true);on::FAIL_STAGE.with(|v|v.set(4));at_stage(3,Box::new(|_,_|crate::format_url::REFUSE_CREDIT.with(|v|v.set(true))));assert_eq!(s.reqopt_prepare_native_open(id),LIMIT);let c=o.ledger.counts();assert_eq!((c.reqopt.primary.unwrap().status,c.reqopt.primary.unwrap().native),(LIMIT,0));assert!(c.reqopt_open.native_code<0);url_repair_debt(&c);let before=c.format_url;assert_eq!(s.close(id),POISONED);assert_eq!(o.ledger.counts().format_url,before);
}
#[test]fn url_repair_actual_source_IO_cause_precedes_native_and_URL_credit_debt(){
 let _reset=url_repair_reset();let root=PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let data=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/origin-fixtures-r1/origin-c1-r8000-s10203-z0.m4a")).unwrap();let m=Box::leak(Box::new(FailingOpenSource{data,fail:false}));let address=m as*mut FailingOpenSource as usize;let source=Source{size:size_of::<Source>()as u32,flags:0,context:(m as*mut FailingOpenSource).cast(),length:m.data.len()as u64,read_at:Some(failing_open_read)};let s=Box::leak(Box::new(Slot::new()));let id=s.begin_with_payload(source,MP4).unwrap();let o=s.owner(id);
 after_stage(3,Box::new(move|_,_|{crate::format_url::REFUSE_CREDIT.with(|v|v.set(true));unsafe{(*(address as*mut FailingOpenSource)).fail=true}}));assert_eq!(s.reqopt_prepare_native_open(id),IO);let c=o.ledger.counts();assert_eq!((c.reqopt.primary.unwrap().status,c.reqopt.primary.unwrap().cause,c.reqopt.primary.unwrap().native),(IO,718,0));assert!(c.reqopt_open.native_code<0);url_repair_debt(&c);assert_eq!(s.close(id),POISONED);
}
#[test]fn url_repair_actual_retirement_without_earlier_error_still_blocks_success(){
 let _reset=url_repair_reset();let(s,id,o,_)=setup(true);after_stage(4,Box::new(|_,_|crate::format_url::REFUSE_CREDIT.with(|v|v.set(true))));assert_eq!(s.reqopt_prepare_native_open(id),POISONED);let c=o.ledger.counts();assert_eq!((c.reqopt_open.native_code,c.reqopt_open.header),(0,1));assert_eq!(c.reqopt.primary,c.format_url.retirement);assert_eq!(c.reqopt.completed,127);url_repair_debt(&c);assert_eq!(s.test_publication(id).unwrap(),None);assert_eq!(s.close(id),POISONED);
}

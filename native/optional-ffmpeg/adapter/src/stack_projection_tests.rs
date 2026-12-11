// GPL-3.0-only. Read projections preserve original fields and poison semantics.
#[test]fn stack_projection_fields_poison_and_invalid_slot_are_readonly(){
 let l=Box::new(crate::backing::Ledger::new());
 {let mut c=l.0.lock().unwrap();for slot in 0..3{let d=&mut c.reqopt_payload.dictionaries[slot];d.serial=700+slot as u64;d.slot=slot as u32;d.role=slot as u32;d.state=3;}}
 let before=l.counts();
 for slot in 0..3{let(state,input)=p::read_reference(&l,slot);let d=before.reqopt_payload.dictionaries[slot];assert_eq!((state,input.dictionary_serial,input.slot,input.role),(d.state,d.serial,slot as u32,d.role));}
 assert_eq!(l.counts(),before);
 let invalid=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||p::read_reference(&l,3)));assert!(invalid.is_err());assert!(!l.0.is_poisoned());assert_eq!(l.counts(),before);
 let poison=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let _guard=l.0.lock().unwrap();panic!("Projection poison control")}));assert!(poison.is_err()&&l.0.is_poisoned());
 for slot in 0..3{let(state,input)=p::read_reference(&l,slot);let old=l.counts();let d=old.reqopt_payload.dictionaries[slot];assert!(old.faulted);assert_eq!((state,input.dictionary_serial,input.slot,input.role),(d.state,d.serial,slot as u32,d.role));}
 assert!(!l.0.lock().unwrap_err().into_inner().faulted,"Projection must not mutate the source fault bit");
 let mut recovered=l.counts();recovered.faulted=before.faulted;assert_eq!(recovered,before);
 assert_eq!(size_of::<(u32,a::wire::Ref)>(),24);
 println!("stack_projection Counts={} dictionary_read={} open_return_read={} optional_fault={} state_read={} no_mutation=true",size_of::<crate::backing::Counts>(),size_of::<(u32,a::wire::Ref)>(),size_of::<(bool,Option<crate::decode::Fault>)>(),size_of::<Option<crate::decode::Fault>>(),size_of::<u32>());
}

// GPL-3.0-only. Original source-bound C6 completion before metadata/PCM publication.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger,Owner},decode::{Decoder,Fault},reqopt_authority as a,
    reqopt_lazy as lazy,reqopt_native as n,reqopt_payload as p,reqopt_work as w};
use kouphonic_ffmpeg_abi::{Source,OK,POISONED};
fn err(s:&'static str)->Fault{Fault::new(POISONED,s)}

// Persistent Format/codec/AVIO owners remain alive for the provisional decoder.
// Only corridor-specific physical/semantic debts must be zero at this boundary.
// Final source close still uses final_components, which requires ALL owners dead.
fn corridor(l:&Ledger,c:&Counts)->bool{
    let f=c.reqopt;let h=c.reqopt_native;let x=c.reqopt_open;let p=&c.reqopt_payload;
    !c.faulted&&c.pending==0&&c.first_codec_retirement.is_none()&&
    f.primary.or(f.accounting).or(f.retirement).is_none()&&f.rc_mask==63&&f.adapter_closed==0&&
    f.constructors==2&&f.positive_serial==2&&f.selected.is_some()&&
    f.control.reserved==1&&f.control.exhausted==0&&f.control.callback_live==0&&
    f.control.callback_snapshot==0&&f.control.callback_page==0&&f.control.callback_owned==0&&
    f.control.open_live==0&&f.control.open_left==0&&f.borrow_live==0&&
    f.prepaid_ops==2672&&f.prepaid_bytes==804608&&f.actual_ops<=f.prepaid_ops&&f.actual_bytes<=f.prepaid_bytes&&
    h.initialized==1&&h.retired()&&h.current.phase==n::RETIRED&&h.page_Rc==0&&
    a::base_matches(l,c.generation,f,&h.current.cap)&&h.current.cap.constructor_serial==2&&
    h.current.work.epoch==f.key.epoch&&h.current.work.actual_ops==f.actual_ops&&h.current.work.actual_bytes==f.actual_bytes&&
    h.current.page.root.pointer==0&&h.current.page.root.request==0&&h.current.page.registry_attached==0&&
    h.current.borrow_active==0&&h.current.pinned==0&&h.current.retirement_fault==0&&
    // Successful owned open returns after stage4 (header/Caller retirement).
    // Stage5 is its failure cleanup tail; Working/Residual are independently
    // retired by the original Rust cleanup and proved below.
    x.retired()&&x.phase==3&&x.next==5&&x.seen==31&&x.credits==3&&x.entered==3&&x.boolean==1&&x.header==1&&x.native_code>=0&&x.consumed==0&&
    x.parent==f.parent&&x.generation==c.generation&&x.primary.or(x.retirement).is_none()&&
    p.enabled==1&&p.fault==0&&p.created==7&&p.retired()&&p.allocations==p.frees&&
    a::base_matches(l,c.generation,f,&p.cap)&&p.cap.constructor_serial==2&&
    p.dictionaries.iter().all(|d|d.state==7&&d.header==0&&d.root_mask==0)&&
    p.roots.iter().all(|r|r.request==0&&r.pointer==0&&r.state==7&&r.temporary==0)&&
    c.format.bytes==632&&c.format.count==1&&c.format.pending==0&&
    c.format_default.parent==f.parent&&c.format_default.nonce==f.default_nonce&&
    c.format_default.phase==3&&c.format_default.work_done&&!c.format_default.dead&&
    c.format_default.primary.or(c.format_default.retirement).is_none()&&
    c.format_url.parent==f.parent&&c.format_url.phase==3&&c.format_url.work_done&&
    c.format_url.attempts==1&&c.format_url.status==2&&!c.format_url.dead&&
    c.format_url.primary.or(c.format_url.retirement).is_none()
}

// This consumes the actual second Decoder observation, not a callback's claim.
// Positive CONSTRUCTOR_END2 is permitted with its actual Format alive; no
// lifetime/accounting credit is returned here and Rc6 stays attached.
fn constructor_end(o:Owner,cap:&a::Cap,d:&mut Decoder)->Result<(),Fault>{
    w::charge(o.ledger,w::TERMINAL)?;
    let parent=d.reqopt_c6_validate(cap)?;
    let mut c=o.ledger.0.lock().map_err(|_|err("C6 constructor mutex"))?;
    let f=c.reqopt;
    if !a::matches(o.ledger,c.generation,f,cap)||f.thread!=a::current_thread()||
        parent!=f.parent||f.work!=a::ACTIVE||f.block!=8||f.completed!=127||
        f.positive_active!=1||f.positive_ended!=1||!corridor(o.ledger,&c){
        return Err(err("C6 original constructor/page/group return incomplete"));}
    c.reqopt.positive_active=0;c.reqopt.positive_ended=3;Ok(())
}

// Canonical constructor0 WORK_COMPLETE. Wire action16 remains refused: only
// this outer guard can validate the actual selected decoder and commit success.
// The sequence is checked before any mutation; COMPLETE cannot be replayed.
fn complete(o:Owner,cap:&a::Cap,d:&mut Decoder)->Result<(),Fault>{
    w::charge(o.ledger,w::TERMINAL)?;
    let parent=d.reqopt_c6_validate(cap)?;
    let mut c=o.ledger.0.lock().map_err(|_|err("C6 complete mutex"))?;let f=c.reqopt;
    if !a::matches(o.ledger,c.generation,f,cap)||cap.constructor_serial!=0||
        f.thread!=a::current_thread()||parent!=f.parent||f.work!=a::PREPAID||f.block!=0||
        f.completed!=255||f.positive_active!=0||f.positive_ended!=3||!corridor(o.ledger,&c){
        return Err(err("C6 original Work is not complete"));}
    let sequence=f.sequence.checked_add(1).ok_or(err("C6 complete sequence exhausted"))?;
    c.reqopt.sequence=sequence;c.reqopt.work=a::COMPLETE;Ok(())
}

// One-constructor completion. Only the actually entered first block ends;
// AAC's seven later blocks/second constructor/page/payload are never credited.
fn complete_single(o:Owner,cap:&a::Cap,d:&mut Decoder)->Result<(),Fault>{
    w::charge(o.ledger,w::TERMINAL)?;
    let parent=d.reqopt_c6_validate(cap)?;
    let mut c=o.ledger.0.lock().map_err(|_|err("C6 single-constructor completion mutex"))?;
    let f=c.reqopt;let h=c.reqopt_native;let p=c.reqopt_payload;let x=c.reqopt_open;
    if !a::matches(o.ledger,c.generation,f,cap)||cap.constructor_serial!=0||
        f.thread!=a::current_thread()||c.faulted||c.pending!=0||c.first_codec_retirement.is_some()||
        f.primary.or(f.accounting).or(f.retirement).is_some()||f.rc_mask!=63||f.adapter_closed!=0||
        parent!=f.parent||f.constructors!=1||f.positive_serial!=1||f.selected.is_some()||
        f.positive_active!=1||f.positive_ended!=0||f.work!=a::ACTIVE||f.block!=1||f.completed!=0||
        f.prepaid_ops!=2672||f.prepaid_bytes!=804608||f.actual_ops>160||f.actual_bytes>81920||
        f.borrow_live!=0||f.control.reserved!=1||f.control.exhausted!=0||
        f.control.callback_live!=0||f.control.callback_snapshot!=0||f.control.callback_page!=0||f.control.callback_owned!=0||
        f.control.open_live!=0||f.control.open_left!=0||h.initialized!=0||!h.retired()||h.page_Rc!=0||
        p.enabled!=0||p.created!=0||!p.retired()||x.phase!=0||!x.retired()||
        c.codec.bytes!=864||c.codec.count!=1||c.codec.pending!=0||
        c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||
        c.format_default.parent!=parent||c.format_default.nonce!=f.default_nonce||
        c.format_default.phase!=3||!c.format_default.work_done||c.format_default.dead||
        c.format_default.primary.or(c.format_default.retirement).is_some()||
        c.format_url.parent!=parent||c.format_url.phase!=3||!c.format_url.work_done||
        c.format_url.attempts!=1||c.format_url.status!=2||c.format_url.dead||
        c.format_url.primary.or(c.format_url.retirement).is_some(){return Err(err("C6 original single constructor return incomplete"));}
    let sequence=f.sequence.checked_add(1).ok_or(err("C6 single-constructor completion sequence exhausted"))?;
    c.reqopt.sequence=sequence;c.reqopt.positive_active=0;c.reqopt.positive_ended=1;
    c.reqopt.block=0;c.reqopt.completed=1;c.reqopt.work=a::COMPLETE;Ok(())
}

// The guard holds the original Owner/canonical source identity across both
// actual constructors. No wire/native callback can manufacture this decoder.
pub(super) fn prepare(o:Owner,s:Source,kind:u32,cap:a::Cap)->Result<Decoder,Fault>{
    let l=o.ledger;let r=lazy::Ref{owner:o,canonical:cap,mode:2};
    let result=(||->Result<Decoder,Fault>{
        l.0.lock().map_err(|_|err("C6 reserve mutex"))?.reqopt.control.reserve()?;
        w::charge(l,w::TERMINAL)?;
        if a::request(&cap,15,0,0,2672,804608,1).0!=OK||a::request(&cap,18,1,1,160,81920,2).0!=OK{
            return Err(err("C6 original Work prepayment/begin"));}
        lazy::charge(r)?;
        let mut d=Decoder::reqopt_source(s,o,kind,r)?;
        let end=(||->Result<(),Fault>{
            if l.0.lock().map_err(|_|err("C6 constructor count mutex"))?.reqopt.constructors==1{
                d.reqopt_gate_initial_seek();
                return complete_single(o,&cap,&mut d);
            }
            // Preserve native return before physical cleanup; no success escapes.
            p::cleanup(l)?;n::finish(l)?;
            #[cfg(test)]BEFORE_VALIDATE.with(|h|{if let Some(h)=h.borrow_mut().take(){h(&mut d,l);}});
            constructor_end(o,&cap,&mut d)?;
            let sequence={let c=l.0.lock().map_err(|_|err("C6 block8 mutex"))?;
                c.reqopt.sequence.checked_add(1).ok_or(err("C6 block8 sequence exhausted"))?};
            if a::request(&cap,18,8,2,0,0,sequence).0!=OK{return Err(err("C6 original block8 END"));}
            #[cfg(test)]BEFORE_COMPLETE.with(|h|{if let Some(h)=h.borrow_mut().take(){h(&mut d,l);}});
            complete(o,&cap,&mut d)
        })();
        if let Err(primary)=end{
            if let Err(e)=d.reqopt_retire(){l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt.retirement.get_or_insert(e);}
            return Err(primary);
        }
        Ok(d)
    })();
    match result{
        Ok(d)=>Ok(d),
        Err(primary)=>{
            // Independent cleanup never fabricates COMPLETE or spends normal
            // callback credits. The original failure wins over later cleanup.
            for result in [p::cleanup(l),n::finish(l),lazy::end_current(r)]{
                if let Err(e)=result{l.0.lock().unwrap_or_else(|v|v.into_inner()).reqopt.retirement.get_or_insert(e);}
            }
            let _=a::fail(l,&cap,primary);Err(primary)
        }
    }
}
#[cfg(test)]type Hook=Box<dyn FnOnce(&mut Decoder,&Ledger)>;
#[cfg(test)]std::thread_local!{
    pub(super) static BEFORE_VALIDATE:std::cell::RefCell<Option<Hook>>=const{std::cell::RefCell::new(None)};
    pub(super) static BEFORE_COMPLETE:std::cell::RefCell<Option<Hook>>=const{std::cell::RefCell::new(None)};
}

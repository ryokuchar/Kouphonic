//! GPL-3.0-only. Selected AVCodecContext containing-root ticket only.
//! Codec-owned contexts and selected codec children/properties/pools are excluded.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use ffmpeg_sys_next as sys;
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
unsafe extern "C" {
    fn kp_codec_root_size() -> u32;
}
pub fn root_bytes() -> usize {
    unsafe { kp_codec_root_size() as usize }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CodecCounts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
}
impl CodecCounts {
    pub const ZERO: Self = Self {
        bytes: 0,
        count: 0,
        pending: 0,
        peak_bytes: 0,
        peak_count: 0,
    };
    pub fn retired(self) -> bool {
        self.bytes == 0 && self.count == 0 && self.pending == 0
    }
}
impl Ledger {
    fn reserve_codec(&self, g: u64) -> Result<(), Fault> {
        if root_bytes() != 864 {
            return Err(Fault::new(POISONED, "Codec root layout mismatch"));
        }
        let mut c = self
            .0
            .lock()
            .map_err(|_| Fault::new(POISONED, "Codec ledger poisoned"))?;
        if c.generation != g || c.faulted || !c.codec.retired() {
            return Err(Fault::new(LIMIT, "Codec root grant"));
        }
        c.codec.bytes = 864;
        c.codec.count = 1;
        c.codec.pending = 1;
        c.codec.peak_bytes = 864;
        c.codec.peak_count = 1;
        Ok(())
    }
    fn commit_codec(&self, g: u64) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse
            || c.generation != g
            || c.faulted
            || c.codec.bytes != 864
            || c.codec.count != 1
            || c.codec.pending != 1
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "Codec root commit invariant"));
        }
        c.codec.pending = 0;
        Ok(())
    }
    fn credit_codec(&self, g: u64, pending: bool, refuse: bool) -> Result<(), Fault> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if refuse
            || c.generation != g
            || c.codec.bytes != 864
            || c.codec.count != 1
            || c.codec.pending != usize::from(pending)
        {
            c.faulted = true;
            return Err(Fault::new(POISONED, "Codec root credit invariant"));
        }
        c.codec.bytes = 0;
        c.codec.count = 0;
        c.codec.pending = 0;
        Ok(())
    }
}
pub(crate) struct CodecRoot<T> {
    value: Option<T>,
    owner: Owner,
    charged: bool,
    opus_control: Option<crate::opus_state::Control>,
    private_control:Option<crate::codec_private::Control>,
}
impl CodecRoot<ffmpeg_next::codec::context::Context> {
    pub unsafe fn new(owner: Owner, codec: *const sys::AVCodec) -> Result<Self, Fault> {
        let opus_control=if unsafe{(*codec).id}==sys::AVCodecID::AV_CODEC_ID_OPUS {
            Some(crate::opus_state::Control::reserve(owner)?)
        }else{None};
        owner.ledger.reserve_codec(owner.generation)?;
        let mut private_control=match unsafe{crate::codec_private::Control::reserve(owner,codec)}{Ok(c)=>c,Err(e)=>{owner.ledger.credit_codec(owner.generation,true,false)?;return Err(e);}};
        #[cfg(test)] BEFORE_ALLOC.with(|h| { if let Some(h)=h.borrow_mut().take(){h();} });
        let pointer = unsafe { sys::avcodec_alloc_context3(codec) };
        if pointer.is_null() {
            let cleanup=private_control.take().map(|c|c.rollback());
            owner.ledger.credit_codec(owner.generation, true, false)?;
            let _=cleanup;
            return Err(Fault{status:LIMIT,cause:0,native:-12,message:"Codec allocation"});
        }
        let value = unsafe { ffmpeg_next::codec::context::Context::wrap(pointer,None) };
        if let Some(control)=private_control.as_mut(){if let Err(e)=unsafe{control.commit(pointer)}{drop(value);#[cfg(test)] NATIVE_FREE_CALLS.with(|v|v.set(v.get()+1));let _=private_control.take().unwrap().parent_freed();let _=owner.ledger.credit_codec(owner.generation,true,false);return Err(e);}}
        if let Err(e)=owner.ledger.commit_codec(owner.generation) {
            drop(value);
            if let Some(control)=private_control.take(){let _=control.parent_freed();}
            #[cfg(test)] NATIVE_FREE_CALLS.with(|v|v.set(v.get()+1));
            return Err(e); // Native free completed; refused pending charge stays pinned.
        }
        let mut root=Self{value:Some(value),owner,charged:true,opus_control,private_control};
        if let Some(control)=root.opus_control.as_mut(){control.commit()?;}
        Ok(root)
    }
    pub unsafe fn copy_opus_parameters(&mut self,p:*const sys::AVCodecParameters)->Result<(),Fault>{unsafe{crate::codec_extradata::copy_parameters(self.owner,self.as_mut_ptr(),p)}}
    pub fn bind_opus(&mut self,header:crate::opus_header::Header)->Result<(),Fault>{unsafe{crate::opus_state::bind(self.owner,self.as_mut_ptr(),header)}}
    pub fn open_audio(self) -> Result<CodecRoot<ffmpeg_next::decoder::Audio>,Fault> {self.open_audio_selected(false)}
    pub fn open_audio_selected(mut self,selected_aac_lc:bool) -> Result<CodecRoot<ffmpeg_next::decoder::Audio>,Fault> {
        #[cfg(test)] BEFORE_OPEN.with(|h| {let h=h.borrow_mut().take();if let Some(h)=h{h(self.value.as_mut().unwrap());}});
        let parent=unsafe{self.value.as_mut().unwrap().as_mut_ptr()};
        if unsafe{(*parent).codec_id}==sys::AVCodecID::AV_CODEC_ID_OPUS {
            let c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
            if c.generation!=self.owner.generation||c.faulted||!c.opus.retired(){
                return Err(Fault::new(POISONED,"Opus constructor original ownership"));
            }
            if c.opus.expected.is_none(){return Err(Fault::new(kouphonic_ffmpeg_abi::UNSUPPORTED,"Unbound Opus constructor refused"));}
        }
        let capability=crate::common_root::issue(self.owner,parent as usize)?;
        let code=if selected_aac_lc {
            if unsafe{(*parent).codec_id}!=sys::AVCodecID::AV_CODEC_ID_AAC||unsafe{(*parent).profile}!=1{return Err(Fault::new(POISONED,"AAC TX selected profile"));}
            let tx=crate::aac_tx::issue(self.owner,capability)?;
            unsafe{crate::aac_tx::kp_avcodec_open2_owned_v2(parent,(*parent).codec,std::ptr::null_mut(),&tx)}
        }else{unsafe{crate::common_root::kp_avcodec_open2_owned_v1(parent,(*parent).codec,std::ptr::null_mut(),&capability)}};
        let common_primary=crate::common_root::open_return(self.owner,capability.nonce,code>=0);
        if code<0 || common_primary.is_some() || unsafe{(*parent).active_thread_type}!=0 {
            let primary=self.owner.ledger.opus_primary().or(common_primary).unwrap_or_else(||if code<0{crate::decode::native(code)}else{Fault::new(POISONED,"Common selected active threads")});
            let _=self.retire();return Err(primary);
        }
        #[cfg(test)] if REFUSE_AUDIO_CONVERSION.with(|v|v.replace(false)){unsafe{(*parent).codec_type=sys::AVMediaType::AVMEDIA_TYPE_VIDEO;}}
        // The owned entry already opened it. This public consuming conversion only checks media.
        crate::codec_extradata::before_parent_free(self.owner); // The consuming type-error branch destroys this context.
        match ffmpeg_next::decoder::Opened(self.value.take().unwrap().decoder()).audio() {
            Ok(audio)=>{self.charged=false;Ok(CodecRoot{value:Some(audio),owner:self.owner,charged:true,opus_control:self.opus_control.take(),private_control:self.private_control.take()})},
            Err(error)=>{
                // Opened.audio consumed and destroyed the original Context on this exact branch.
                #[cfg(test)] NATIVE_FREE_CALLS.with(|v|v.set(v.get()+1));
                let primary=crate::decode::native(error.into());let _=self.after_parent_free();Err(primary)
            }
        }
    }
}
impl<T> CodecRoot<T> {
    fn credit_after_free(&mut self) -> Result<(),Fault> {
        if !self.charged{return Ok(());}
        self.charged=false;
        #[cfg(test)] AFTER_FREE.with(|h| { if let Some(h)=h.borrow_mut().take(){h();} });
        #[cfg(feature="backend-verification")] let refuse=crate::s1a_verification::after_codec_free(self.owner.generation);
        #[cfg(not(feature="backend-verification"))] let refuse=false;
        #[cfg(test)] let refuse=refuse | REFUSE_CREDIT.with(|v|v.replace(false));
        self.owner.ledger.credit_codec(self.owner.generation,false,refuse)
    }
    fn after_parent_free(&mut self)->Result<(),Fault> {
        let private=self.private_control.take().map_or(Ok(()),|c|c.parent_freed());
        let copied=crate::codec_extradata::parent_freed(self.owner);
        let control=match self.opus_control.take(){Some(mut c)=>c.retire(),None=>Ok(())};
        let credited=self.credit_after_free();
        {let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
         if c.generation==self.owner.generation {for result in [private,copied,control,credited]{if let Err(e)=result{crate::common_root::record_retirement(&mut c,e);}}}}
        let common=crate::common_root::parent_freed(self.owner);
        let first=self.owner.ledger.counts().first_codec_retirement;
        if let Some(e)=first{return Err(e);}private?;copied?;control?;credited?;common
    }
    pub fn retire(&mut self)->Result<(),Fault> {
        if !self.charged{return Ok(());}
        crate::common_root::closing(self.owner);
        crate::codec_extradata::before_parent_free(self.owner);
        drop(self.value.take()); // Original Context/Audio destructor completes before parent credit/revocation.
        #[cfg(test)] NATIVE_FREE_CALLS.with(|v|v.set(v.get()+1));
        self.after_parent_free()
    }
}
impl<T> std::ops::Deref for CodecRoot<T> {
    type Target=T;
    fn deref(&self)->&T{self.value.as_ref().unwrap()}
}
impl<T> std::ops::DerefMut for CodecRoot<T> {
    fn deref_mut(&mut self)->&mut T{self.value.as_mut().unwrap()}
}
impl<T> Drop for CodecRoot<T> { fn drop(&mut self){let _=self.retire();} }
#[cfg(test)] std::thread_local! {
 pub static REFUSE_AUDIO_CONVERSION:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static NATIVE_FREE_CALLS:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static BEFORE_OPEN:std::cell::RefCell<Option<Box<dyn FnOnce(&mut ffmpeg_next::codec::context::Context)>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}

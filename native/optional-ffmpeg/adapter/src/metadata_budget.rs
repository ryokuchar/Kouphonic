//! Pre-constructor encoded metadata/work limits. No heap allocation, no tag copy.
//! These limits bound admitted carrier metadata, not total native process memory.
use super::*;
const BYTES: u64 = crate::runtime_limits::METADATA_BYTES;
const ITEMS: u32 = crate::runtime_limits::METADATA_ITEMS;
pub(crate) fn inspect(source: Source, cancel: &AtomicBool, kind: u32) -> Result<(u64,u32)> {
    let mut r=Reader { source,cancel,work:0,requests:0,atoms:0,mp4:Mp4::default() };
    match kind {
        FLAC => flac(&mut r)?, MP4 => atoms(&mut r,0,source.length,0,false,&mut 0,false)?,
        WAVPACK => ape(&mut r)?, OGG => opus(&mut r)?, _ => {},
    }
    Ok((r.work as u64,r.requests))
}
fn charge(total:&mut u64,n:u64)->Result<()> {
    *total=total.checked_add(n).filter(|x|*x<=BYTES).ok_or(Fault::new(LIMIT,"Encoded metadata byte limit"))?;Ok(())
}
fn le(r:&mut Reader<'_>,p:u64)->Result<u32>{let mut b=[0;4];r.read(p,&mut b)?;Ok(u32::from_le_bytes(b))}
fn extent(p:u64,n:u64,end:u64)->Result<u64>{p.checked_add(n).filter(|x|*x<=end).ok_or(Fault::new(INVALID,"Metadata extent"))}
fn comments(r:&mut Reader<'_>,mut p:u64,end:u64,items:&mut u32)->Result<()> {
    extent(p,4,end)?;let vendor=le(r,p)? as u64;p=extent(p+4,vendor,end)?;
    extent(p,4,end)?;let count=le(r,p)?;p+=4;*items=items.checked_add(count).filter(|n|*n<=ITEMS).ok_or(Fault::new(LIMIT,"Metadata item limit"))?;
    for _ in 0..count {extent(p,4,end)?;let n=le(r,p)? as u64;p=extent(p+4,n,end)?;}Ok(())
}
fn flac(r:&mut Reader<'_>)->Result<()> {
    let(mut p,mut total,mut items)=(4,0,0);for _ in 0..ITEMS {
        let mut h=[0;4];r.read(p,&mut h)?;let n=u32::from_be_bytes([0,h[1],h[2],h[3]]) as u64;
        let body=p+4;let end=extent(body,n,r.source.length)?;
        if h[0]&127!=1{charge(&mut total,n)?;}
        if h[0]&127==4{comments(r,body,end,&mut items)?;}
        if h[0]&128!=0{return Ok(());}p=end;
    }Err(Fault::new(LIMIT,"FLAC metadata block limit"))
}
fn atoms(r:&mut Reader<'_>,mut p:u64,end:u64,depth:u32,inside:bool,total:&mut u64,item_container:bool)->Result<()> {
    if depth>crate::runtime_limits::METADATA_DEPTH{return Err(Fault::new(LIMIT,"Metadata atom depth"));}
    while p<end {
        r.atoms+=1;if r.atoms>ITEMS as usize{return Err(Fault::new(LIMIT,"Metadata atom count"));}
        let mut h=[0;16];r.read(p,&mut h[..8])?;let mut n=u32::from_be_bytes(h[..4].try_into().unwrap())as u64;
        let head=if n==1{r.read(p+8,&mut h[8..])?;n=u64::from_be_bytes(h[8..].try_into().unwrap());16}else{8};
        if n==0{n=end-p;}if n<head{return Err(Fault::new(INVALID,"Metadata atom size"));}
        let next=extent(p,n,end)?;let body=p+head;
        let metadata=matches!(&h[4..8],b"udta"|b"meta"|b"ilst"|b"uuid");
        if metadata&&!inside{charge(total,n-head)?;}
        match &h[4..8] {
            b"moov"|b"trak"|b"mdia"|b"minf"|b"stbl"|b"udta"=>atoms(r,body,next,depth+1,inside||metadata,total,false)?,
            b"ilst"=>atoms(r,body,next,depth+1,true,total,true)?,
            b"meta"=>atoms(r,extent(body,4,next)?,next,depth+1,true,total,false)?,
            _ if item_container=>atoms(r,body,next,depth+1,true,total,false)?,
            _=>{},
        }p=next;
    }Ok(())
}
fn ape(r:&mut Reader<'_>)->Result<()> {
    let mut end=r.source.length;if end<32{return Ok(());}
    if end>=128{let mut id=[0;3];r.read(end-128,&mut id)?;if &id==b"TAG"{end-=128;}}
    if end<32{return Ok(());}let mut footer=[0;32];r.read(end-32,&mut footer)?;
    if &footer[..8]!=b"APETAGEX"{return Ok(());}
    let size=u32::from_le_bytes(footer[12..16].try_into().unwrap())as u64;
    let count=u32::from_le_bytes(footer[16..20].try_into().unwrap());
    if size<32||size>end{return Err(Fault::new(INVALID,"APE metadata extent"));}
    if size>BYTES||count>ITEMS{return Err(Fault::new(LIMIT,"APE metadata limit"));}
    let mut p=end-size;let stop=end-32;
    for _ in 0..count {
        let n=le(r,p)? as u64;p=extent(p,8,stop)?;
        // APE keys are 2..255 bytes. Read one bounded key, never the value.
        let mut terminated=false;for _ in 0..256{let mut b=[0];r.read(p,&mut b)?;p=extent(p,1,stop)?;if b[0]==0{terminated=true;break;}}
        if !terminated{return Err(Fault::new(LIMIT,"APE metadata key limit"));}
        p=extent(p,n,stop)?;
    }if p!=stop{return Err(Fault::new(INVALID,"APE metadata entries extent"));}Ok(())
}
struct Ogg { next:u64,body:u64,laces:[u8;255],len:usize,index:usize,remaining:u32,end:bool,serial:Option<u32>,pages:u32,bytes:u64 }
impl Ogg {
    fn page(&mut self,r:&mut Reader<'_>)->Result<()> {
        self.pages+=1;if self.pages>ITEMS{return Err(Fault::new(LIMIT,"Opus metadata page limit"));}
        let mut h=[0;27];r.read(self.next,&mut h)?;
        if &h[..4]!=b"OggS"||h[4]!=0{return Err(Fault::new(INVALID,"Opus metadata page"));}
        let serial=u32::from_le_bytes(h[14..18].try_into().unwrap());if self.serial.is_some_and(|s|s!=serial){return Err(Fault::new(UNSUPPORTED,"Opus metadata serial"));}self.serial=Some(serial);
        self.len=h[26]as usize;self.index=0;r.read(self.next+27,&mut self.laces[..self.len])?;
        self.body=self.next+27+self.len as u64;self.next=extent(self.body,self.laces[..self.len].iter().map(|x|*x as u64).sum(),r.source.length)?;Ok(())
    }
    fn take(&mut self,r:&mut Reader<'_>,mut n:u64,mut out:Option<&mut [u8]>)->Result<()> {
        let mut written=0;while n>0 {
            if self.remaining==0 {
                if self.end{return Err(Fault::new(INVALID,"Truncated Opus metadata packet"));}
                if self.index==self.len{self.page(r)?;if self.len==0{continue;}}
                let lace=self.laces[self.index];self.index+=1;self.remaining=lace as u32;self.end=lace<255;
                if lace==0{continue;}
            }
            let count=n.min(self.remaining as u64);charge(&mut self.bytes,count)?;
            if let Some(b)=out.as_deref_mut(){r.read(self.body,&mut b[written..written+count as usize])?;written+=count as usize;}
            self.body+=count;self.remaining-=count as u32;n-=count;
        }Ok(())
    }
    fn u32(&mut self,r:&mut Reader<'_>)->Result<u32>{let mut b=[0;4];self.take(r,4,Some(&mut b))?;Ok(u32::from_le_bytes(b))}
    fn drain(&mut self,r:&mut Reader<'_>)->Result<()> {
        loop {
            if self.remaining>0{self.take(r,self.remaining as u64,None)?;}
            if self.end{return Ok(());}
            if self.index==self.len{self.page(r)?;if self.len==0{continue;}}
            let lace=self.laces[self.index];self.index+=1;self.remaining=lace as u32;self.end=lace<255;
        }
    }
}
fn opus(r:&mut Reader<'_>)->Result<()> {
    let mut c=Ogg{next:0,body:0,laces:[0;255],len:0,index:0,remaining:0,end:false,serial:None,pages:0,bytes:0};
    c.drain(r)?;c.end=false;c.bytes=0;
    let mut magic=[0;8];c.take(r,8,Some(&mut magic))?;if &magic!=b"OpusTags"{return Err(Fault::new(INVALID,"Opus metadata signature"));}
    let n=c.u32(r)? as u64;c.take(r,n,None)?;let count=c.u32(r)?;if count>ITEMS{return Err(Fault::new(LIMIT,"Opus metadata item limit"));}
    for _ in 0..count{let n=c.u32(r)? as u64;c.take(r,n,None)?;}c.drain(r)
}

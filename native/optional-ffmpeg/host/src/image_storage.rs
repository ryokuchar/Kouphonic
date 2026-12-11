//! Original locked-file image storage: exact fallible request before reading.
use std::{fs::File,io::Read};
pub(crate) fn read(file:&mut File,bytes:u64)->Result<Vec<u8>,String>{
 let bytes=usize::try_from(bytes).map_err(|_|"Native image size")?;
 if bytes>64*1024*1024{return Err("Native image limit".into());}
 let mut out=Vec::new();
 let reserved={
  #[cfg(feature="candidate-verification")]let _scope=controls::Scope::enter(bytes);
  out.try_reserve_exact(bytes)
 };
 reserved.map_err(|_|"Native image storage refused")?;
 out.resize(bytes,0);file.read_exact(&mut out).map_err(|_|"Native image read failed")?;Ok(out)
}
#[cfg(feature="candidate-verification")]
pub mod controls{
 use std::cell::Cell;
 thread_local!{static BYTES:Cell<usize>=const{Cell::new(0)};}
 pub(crate) struct Scope;
 impl Scope{pub(crate) fn enter(bytes:usize)->Self{BYTES.with(|v|{assert_eq!(v.replace(bytes),0)});Self}}
 impl Drop for Scope{fn drop(&mut self){BYTES.with(|v|v.set(0));}}
 pub fn request()->usize{BYTES.try_with(Cell::get).unwrap_or(0)}
}

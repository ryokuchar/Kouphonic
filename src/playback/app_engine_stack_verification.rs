// GPL-3.0-only. Explicit diagnostic startup/observation; absent from ordinary builds.
use std::{sync::Mutex,ffi::c_void};
static STARTUP:Mutex<Option<Box<dyn FnOnce()+Send>>>=Mutex::new(None);
static OBSERVER:Mutex<Option<(unsafe extern "C" fn(*mut c_void,u32),usize)>>=Mutex::new(None);
pub fn install_startup(hook:Box<dyn FnOnce()+Send>){let mut value=STARTUP.lock().unwrap();assert!(value.is_none());*value=Some(hook);}
pub(super) fn run_startup(){let hook=STARTUP.lock().unwrap().take();if let Some(h)=hook{h();}observe(1);}
/// The caller owns valid context storage through all original Engine joins and serializes observed Engines.
/// The synchronous observer must not reenter the Engine or hook registry.
pub unsafe fn install_observer(f:unsafe extern "C" fn(*mut c_void,u32),context:*mut c_void){let mut v=OBSERVER.lock().unwrap();assert!(v.is_none());*v=Some((f,context as usize));}
pub fn clear_observer(){OBSERVER.lock().unwrap().take();}
pub(crate) fn observe(tag:u32){let value=*OBSERVER.lock().unwrap();if let Some((f,p))=value{unsafe{f(p as*mut c_void,tag)}}}

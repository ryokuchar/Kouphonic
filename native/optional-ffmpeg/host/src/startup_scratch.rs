//! Fixed startup scratch and hash requests. OS/canonical paths, maps and loader roots
//! remain separate; failure does not establish a complete startup OOM bound.
pub(crate) const MODULE_HANDLES:usize=4096;
pub(crate) const MODULE_PATH_UNITS:usize=32768;

fn filled<T:Copy>(count:usize,value:T)->Result<Vec<T>,&'static str>{
    let mut storage=Vec::new();
    storage.try_reserve_exact(count).map_err(|_|"Native startup scratch allocation refused")?;
    // Initialization cannot grow the successfully reserved vector.
    storage.resize(count,value);
    Ok(storage)
}
pub(crate) fn module_path()->Result<Vec<u16>,&'static str>{filled(MODULE_PATH_UNITS,0)}
pub(crate) fn module_handles()->Result<Vec<*mut std::ffi::c_void>,&'static str>{filled(MODULE_HANDLES,std::ptr::null_mut())}
pub(crate) fn digest_hex(digest:&[u8;32])->Result<String,&'static str>{
    let mut text=String::new();
    text.try_reserve_exact(64).map_err(|_|"Native hash text allocation refused")?;
    const HEX:&[u8;16]=b"0123456789ABCDEF";
    for byte in digest{text.push(HEX[usize::from(byte>>4)]as char);text.push(HEX[usize::from(byte&15)]as char);}
    Ok(text)
}

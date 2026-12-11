//! Explicit SQLite VFS. The native file is separate from our header, so every I/O
//! callback receives the address originally initialized by the base VFS.
use crate::storage::AppPaths;
use rusqlite::ffi;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io,
    path::Path,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

static REGISTRY: Mutex<()> = Mutex::new(());
static NEXT_VFS: AtomicU64 = AtomicU64::new(1);
const MAX_OPEN_FILES: usize = 64;

#[derive(Default)]
pub(crate) struct VfsMetrics {
    pub open_files: AtomicUsize,
    pub factory_names: AtomicUsize,
    pub temp_attempts: AtomicUsize,
    pub denied_paths: AtomicUsize,
}

struct State {
    base: *mut ffi::sqlite3_vfs,
    paths: AppPaths,
    metrics: Arc<VfsMetrics>,
    sequence: AtomicU64,
    nonce: u64,
    admitted: AtomicBool,
    startup: Option<Arc<crate::database::startup::StartupControl>>,
}

pub(crate) struct LocalVfs {
    vfs: Box<ffi::sqlite3_vfs>,
    state: Box<State>,
    name: CString,
}

impl LocalVfs {
    pub fn register(paths: AppPaths) -> io::Result<Self> {
        Self::register_inner(paths, None, true)
    }
    pub(crate) fn register_startup(
        paths: AppPaths,
        startup: Arc<crate::database::startup::StartupControl>,
    ) -> io::Result<Self> {
        Self::register_inner(paths, Some(startup), false)
    }
    fn register_inner(
        paths: AppPaths,
        startup: Option<Arc<crate::database::startup::StartupControl>>,
        admitted: bool,
    ) -> io::Result<Self> {
        let _lock = REGISTRY
            .lock()
            .map_err(|_| io::Error::other("VFS registry poisoned"))?;
        // SQLite initializes its registry before returning a platform VFS.
        let base = unsafe { ffi::sqlite3_vfs_find(ptr::null()) };
        if base.is_null() {
            return Err(io::Error::other("SQLite platform VFS unavailable"));
        }
        let nonce = NEXT_VFS.fetch_add(1, Ordering::Relaxed);
        let name = CString::new(format!("kouphonic-{}-{nonce}", std::process::id())).unwrap();
        let mut state = Box::new(State {
            base,
            paths,
            metrics: Arc::default(),
            sequence: AtomicU64::new(0),
            nonce,
            admitted: AtomicBool::new(admitted),
            startup,
        });
        // The pinned VFS structure is Copy; inherited callbacks are replaced when
        // they consume pAppData or must enforce pathname policy.
        let mut vfs = Box::new(unsafe { *base });
        if vfs.szOsFile <= 0 || vfs.xOpen.is_none() {
            return Err(io::Error::other("Invalid SQLite VFS"));
        }
        vfs.szOsFile = std::mem::size_of::<File>() as c_int;
        vfs.pNext = ptr::null_mut();
        vfs.zName = name.as_ptr();
        vfs.pAppData = (&mut *state as *mut State).cast();
        vfs.xOpen = Some(open);
        vfs.xDelete = Some(delete);
        vfs.xAccess = Some(access);
        vfs.xFullPathname = Some(full_path);
        vfs.xRandomness = Some(randomness);
        vfs.xSleep = Some(sleep);
        vfs.xCurrentTime = Some(current_time);
        vfs.xCurrentTimeInt64 = Some(current_time_int64);
        vfs.xGetLastError = Some(last_error);
        // Extension loading is deliberately unavailable on this connection.
        vfs.xDlOpen = Some(no_dlopen);
        vfs.xSetSystemCall = None;
        vfs.xGetSystemCall = None;
        vfs.xNextSystemCall = None;
        let rc = unsafe { ffi::sqlite3_vfs_register(&mut *vfs, 0) };
        if rc != ffi::SQLITE_OK {
            return Err(io::Error::other(format!("VFS registration failed ({rc})")));
        }
        Ok(Self { vfs, state, name })
    }
    pub fn name(&self) -> &str {
        self.name.to_str().unwrap()
    }
    pub fn metrics(&self) -> Arc<VfsMetrics> {
        Arc::clone(&self.state.metrics)
    }
    pub(crate) fn admit(&self) {
        self.state.admitted.store(true, Ordering::Release);
    }
    pub(crate) fn finish_startup(&mut self) {
        self.state.startup = None;
    }
}

impl Drop for LocalVfs {
    fn drop(&mut self) {
        // Database closes explicitly before this guard. The guard is never shared
        // with callers, statements, or another thread.
        assert_eq!(self.state.metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(self.state.metrics.factory_names.load(Ordering::Relaxed), 0);
        let _lock = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            ffi::sqlite3_vfs_unregister(&mut *self.vfs);
        }
    }
}

#[repr(C)]
struct File {
    header: ffi::sqlite3_file,
    native: *mut ffi::sqlite3_file,
    filename: ffi::sqlite3_filename,
    state: *const State,
    max_bytes: u64,
    persistent: bool,
}

unsafe fn state<'a>(vfs: *mut ffi::sqlite3_vfs) -> &'a State {
    // All registered callbacks run while LocalVfs owns this pinned allocation.
    unsafe { &*((*vfs).pAppData.cast::<State>()) }
}
unsafe fn file<'a>(f: *mut ffi::sqlite3_file) -> &'a mut File {
    unsafe { &mut *f.cast::<File>() }
}
unsafe fn methods(f: *mut ffi::sqlite3_file) -> &'static ffi::sqlite3_io_methods {
    unsafe { &*((*file(f).native).pMethods) }
}

fn allowed(s: &State, name: &CStr) -> bool {
    let Ok(text) = name.to_str() else {
        return false;
    };
    let path = Path::new(text);
    if s.paths.validate_data_path(path).is_err() {
        return false;
    }
    // SQLite's named artifacts must belong to this one database; no ATTACH,
    // arbitrary VACUUM INTO or additional persistent databases are permitted.
    let db = s.paths.database_path();
    if path == db {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|x| x.to_str()) {
        if path.parent() == db.parent()
            && matches!(
                name,
                "library.db-journal" | "library.db-wal" | "library.db-shm"
            )
        {
            return true;
        }
        if path.parent() == Some(s.paths.sqlite_temp_dir())
            && name.starts_with("kp-")
            && name.ends_with(".tmp")
        {
            return true;
        }
    }
    false
}

fn temporary_name(s: &State) -> Result<CString, c_int> {
    let seq = s.sequence.fetch_add(1, Ordering::Relaxed);
    let path =
        s.paths
            .sqlite_temp_dir()
            .join(format!("kp-{}-{}-{seq}.tmp", std::process::id(), s.nonce));
    let text = path.to_str().ok_or(ffi::SQLITE_CANTOPEN)?;
    let name = CString::new(text).map_err(|_| ffi::SQLITE_CANTOPEN)?;
    if !allowed(s, &name) {
        return Err(ffi::SQLITE_CANTOPEN);
    }
    Ok(name)
}

unsafe extern "C" fn open(
    v: *mut ffi::sqlite3_vfs,
    name: ffi::sqlite3_filename,
    out: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    let s = unsafe { state(v) };
    unsafe {
        (*out).pMethods = ptr::null();
    }
    if s.metrics.open_files.load(Ordering::Relaxed) >= MAX_OPEN_FILES {
        return ffi::SQLITE_CANTOPEN;
    }
    // Main-image opens retain one native handle. Before admission, named
    // persistent side files cannot be created/opened for write at all.
    let persistent = !name.is_null()
        && unsafe { CStr::from_ptr(name) }
            .to_str()
            .ok()
            .is_some_and(|text| Path::new(text).parent() == s.paths.database_path().parent());
    if persistent && flags & ffi::SQLITE_OPEN_MAIN_DB == 0 && !s.admitted.load(Ordering::Acquire) {
        return ffi::SQLITE_READONLY;
    }
    if persistent && s.paths.validate_sqlite_artifacts().is_err() {
        s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
        return ffi::SQLITE_CANTOPEN;
    }
    let mut owned = ptr::null();
    let actual = if name.is_null() {
        s.metrics.temp_attempts.fetch_add(1, Ordering::Relaxed);
        // Unnamed temporary files MUST keep their original delete-on-close flag.
        if flags & ffi::SQLITE_OPEN_DELETEONCLOSE == 0 || flags & ffi::SQLITE_OPEN_EXCLUSIVE == 0 {
            return ffi::SQLITE_CANTOPEN;
        }
        let generated = match temporary_name(s) {
            Ok(x) => x,
            Err(rc) => return rc,
        };
        owned = unsafe {
            ffi::sqlite3_create_filename(
                generated.as_ptr(),
                c"".as_ptr(),
                c"".as_ptr(),
                0,
                ptr::null_mut(),
            )
        };
        if owned.is_null() {
            return ffi::SQLITE_NOMEM;
        }
        s.metrics.factory_names.fetch_add(1, Ordering::Relaxed);
        owned
    } else {
        if !allowed(s, unsafe { CStr::from_ptr(name) }) {
            s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
            return ffi::SQLITE_CANTOPEN;
        }
        name
    };
    let native =
        unsafe { ffi::sqlite3_malloc64((*s.base).szOsFile as u64) }.cast::<ffi::sqlite3_file>();
    if native.is_null() {
        if !owned.is_null() {
            unsafe {
                ffi::sqlite3_free_filename(owned);
            }
            s.metrics.factory_names.fetch_sub(1, Ordering::Relaxed);
        }
        return ffi::SQLITE_NOMEM;
    }
    unsafe {
        ptr::write_bytes(native.cast::<u8>(), 0, (*s.base).szOsFile as usize);
    }
    let mut rc = unsafe { ((*s.base).xOpen.unwrap())(s.base, actual, native, flags, out_flags) };
    if rc == ffi::SQLITE_OK
        && persistent
        && unsafe { crate::platform::validate_sqlite_native(native) }.is_err()
    {
        rc = ffi::SQLITE_CANTOPEN;
    }
    // On error SQLite invokes xClose whenever pMethods was installed. Mirror that
    // rule before freeing native storage or its retained factory filename.
    if rc != ffi::SQLITE_OK {
        if unsafe { !(*native).pMethods.is_null() } {
            unsafe {
                ((*(*native).pMethods).xClose.unwrap())(native);
            }
        }
        unsafe {
            ffi::sqlite3_free(native.cast());
        }
        if !owned.is_null() {
            unsafe {
                ffi::sqlite3_free_filename(owned);
            }
            s.metrics.factory_names.fetch_sub(1, Ordering::Relaxed);
        }
        return rc;
    }
    s.metrics.open_files.fetch_add(1, Ordering::Relaxed);
    unsafe {
        ptr::write(
            out.cast::<File>(),
            File {
                header: ffi::sqlite3_file { pMethods: &IO },
                native,
                filename: owned,
                state: s,
                max_bytes: if flags & ffi::SQLITE_OPEN_MAIN_DB != 0 {
                    crate::database::MAX_STARTUP_DATABASE_BYTES
                } else {
                    crate::database::MAX_WAL_BYTES
                },
                persistent,
            },
        );
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn close(f: *mut ffi::sqlite3_file) -> c_int {
    let f = unsafe { file(f) };
    let rc = unsafe { ((*(*f.native).pMethods).xClose.unwrap())(f.native) };
    unsafe {
        ffi::sqlite3_free(f.native.cast());
    }
    let s = unsafe { &*f.state };
    if !f.filename.is_null() {
        unsafe {
            ffi::sqlite3_free_filename(f.filename);
        }
        s.metrics.factory_names.fetch_sub(1, Ordering::Relaxed);
    }
    s.metrics.open_files.fetch_sub(1, Ordering::Relaxed);
    f.header.pMethods = ptr::null();
    rc
}

macro_rules! forward {
    ($name:ident, $field:ident, ($($arg:ident : $ty:ty),*) -> $ret:ty) => {
        unsafe extern "C" fn $name(f: *mut ffi::sqlite3_file, $($arg:$ty),*) -> $ret {
            unsafe { (methods(f).$field.unwrap())(file(f).native, $($arg),*) }
        }
    };
}
unsafe extern "C" fn read(
    f: *mut ffi::sqlite3_file,
    buf: *mut c_void,
    amount: c_int,
    offset: i64,
) -> c_int {
    let state = unsafe { &*file(f).state };
    // SQLite's native structural checker has work inside one VM opcode. Check
    // each cache-miss read too; an already entered kernel call is not abandoned.
    if state
        .startup
        .as_ref()
        .is_some_and(|cancel| cancel.phase("startup-read").is_err())
    {
        return ffi::SQLITE_INTERRUPT;
    }
    unsafe { (methods(f).xRead.unwrap())(file(f).native, buf, amount, offset) }
}
unsafe extern "C" fn write(
    f: *mut ffi::sqlite3_file,
    buf: *const c_void,
    amount: c_int,
    offset: i64,
) -> c_int {
    if unsafe { file(f).persistent } && !unsafe { &*file(f).state }.admitted.load(Ordering::Acquire)
    {
        return ffi::SQLITE_READONLY;
    }
    let Some(end) = offset.checked_add(i64::from(amount)) else {
        return ffi::SQLITE_FULL;
    };
    if offset < 0 || amount < 0 || end as u64 > unsafe { file(f).max_bytes } {
        return ffi::SQLITE_FULL;
    }
    let rc = unsafe { (methods(f).xWrite.unwrap())(file(f).native, buf, amount, offset) };
    #[cfg(test)]
    if rc == ffi::SQLITE_OK
        && unsafe { file(f).max_bytes } == crate::database::MAX_STARTUP_DATABASE_BYTES
        && unsafe { &*file(f).state }
            .paths
            .database_path()
            .parent()
            .unwrap()
            == unsafe { &*file(f).state }.paths.data_dir()
        && std::env::var("KOUPHONIC_RECOVERY_TEST_ORIGINAL_WRITE").as_deref() == Ok("1")
    {
        std::process::exit(82);
    }
    rc
}
unsafe extern "C" fn truncate(f: *mut ffi::sqlite3_file, size: i64) -> c_int {
    if unsafe { file(f).persistent } && !unsafe { &*file(f).state }.admitted.load(Ordering::Acquire)
    {
        return ffi::SQLITE_READONLY;
    }
    if size < 0 || size as u64 > unsafe { file(f).max_bytes } {
        return ffi::SQLITE_FULL;
    }
    unsafe { (methods(f).xTruncate.unwrap())(file(f).native, size) }
}
forward!(sync, xSync, (flags:c_int) -> c_int);
forward!(size, xFileSize, (out:*mut i64) -> c_int);
forward!(lock, xLock, (flags:c_int) -> c_int);
forward!(unlock, xUnlock, (flags:c_int) -> c_int);
forward!(reserved, xCheckReservedLock, (out:*mut c_int) -> c_int);
forward!(sector, xSectorSize, () -> c_int);
forward!(characteristics, xDeviceCharacteristics, () -> c_int);

unsafe extern "C" fn control(f: *mut ffi::sqlite3_file, op: c_int, arg: *mut c_void) -> c_int {
    // Native SIZE_HINT can extend a file without invoking xWrite/xTruncate.
    // Chunk preallocation would also break exact physical-page admission.
    if op == ffi::SQLITE_FCNTL_SIZE_HINT {
        if unsafe { file(f).persistent }
            && !unsafe { &*file(f).state }.admitted.load(Ordering::Acquire)
        {
            return ffi::SQLITE_READONLY;
        }
        let size = unsafe { *arg.cast::<i64>() };
        if size < 0 || size as u64 > unsafe { file(f).max_bytes } {
            return ffi::SQLITE_FULL;
        }
    }
    if op == ffi::SQLITE_FCNTL_CHUNK_SIZE {
        unsafe {
            *arg.cast::<c_int>() = 0;
        }
    }
    // TEMPFILENAME otherwise bypasses xOpen and calls the platform global-temp
    // generator. Its result uses sqlite3_malloc, as required by file-control.
    if op == ffi::SQLITE_FCNTL_TEMPFILENAME {
        let s = unsafe { &*file(f).state };
        let name = match temporary_name(s) {
            Ok(x) => x,
            Err(rc) => return rc,
        };
        let bytes = name.as_bytes_with_nul();
        let out = unsafe { ffi::sqlite3_malloc64(bytes.len() as u64) }.cast::<u8>();
        if out.is_null() {
            return ffi::SQLITE_NOMEM;
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
            *arg.cast::<*mut u8>() = out;
        }
        return ffi::SQLITE_OK;
    }
    // Returning our header is important: public SQLite helpers must not expose a
    // native file pointer whose callbacks bypass this shim.
    if op == ffi::SQLITE_FCNTL_FILE_POINTER {
        unsafe {
            *arg.cast::<*mut ffi::sqlite3_file>() = f;
        }
        return ffi::SQLITE_OK;
    }
    unsafe { (methods(f).xFileControl.unwrap())(file(f).native, op, arg) }
}

unsafe extern "C" fn shm_map(
    f: *mut ffi::sqlite3_file,
    page: c_int,
    size: c_int,
    extend: c_int,
    out: *mut *mut c_void,
) -> c_int {
    if !unsafe { &*file(f).state }.admitted.load(Ordering::Acquire) {
        return ffi::SQLITE_READONLY;
    }
    if unsafe { &*file(f).state }
        .paths
        .validate_sqlite_artifacts()
        .is_err()
    {
        return ffi::SQLITE_IOERR_SHMMAP;
    }
    match unsafe { methods(f).xShmMap } {
        Some(call) => unsafe { call(file(f).native, page, size, extend, out) },
        None => ffi::SQLITE_IOERR_SHMMAP,
    }
}
unsafe extern "C" fn shm_lock(
    f: *mut ffi::sqlite3_file,
    offset: c_int,
    n: c_int,
    flags: c_int,
) -> c_int {
    match unsafe { methods(f).xShmLock } {
        Some(call) => unsafe { call(file(f).native, offset, n, flags) },
        None => ffi::SQLITE_IOERR_SHMLOCK,
    }
}
unsafe extern "C" fn shm_barrier(f: *mut ffi::sqlite3_file) {
    if let Some(call) = unsafe { methods(f).xShmBarrier } {
        unsafe {
            call(file(f).native);
        }
    }
}
unsafe extern "C" fn shm_unmap(f: *mut ffi::sqlite3_file, delete: c_int) -> c_int {
    let delete = if unsafe { &*file(f).state }.admitted.load(Ordering::Acquire) {
        delete
    } else {
        0
    };
    let denied = delete != 0
        && unsafe { &*file(f).state }
            .paths
            .validate_sqlite_artifacts()
            .is_err();
    // Always release native SHM resources, while vetoing an unsafe unlink.
    let code = match unsafe { methods(f).xShmUnmap } {
        Some(call) => unsafe { call(file(f).native, if denied { 0 } else { delete }) },
        None => ffi::SQLITE_OK,
    };
    if denied && code == ffi::SQLITE_OK {
        ffi::SQLITE_IOERR_DELETE
    } else {
        code
    }
}
unsafe extern "C" fn fetch(
    f: *mut ffi::sqlite3_file,
    offset: i64,
    amount: c_int,
    out: *mut *mut c_void,
) -> c_int {
    match unsafe { methods(f).xFetch } {
        Some(call) => unsafe { call(file(f).native, offset, amount, out) },
        None => {
            unsafe {
                *out = ptr::null_mut();
            }
            ffi::SQLITE_OK
        }
    }
}
unsafe extern "C" fn unfetch(f: *mut ffi::sqlite3_file, offset: i64, p: *mut c_void) -> c_int {
    match unsafe { methods(f).xUnfetch } {
        Some(call) => unsafe { call(file(f).native, offset, p) },
        None => ffi::SQLITE_OK,
    }
}
static IO: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 3,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(size),
    xLock: Some(lock),
    xUnlock: Some(unlock),
    xCheckReservedLock: Some(reserved),
    xFileControl: Some(control),
    xSectorSize: Some(sector),
    xDeviceCharacteristics: Some(characteristics),
    xShmMap: Some(shm_map),
    xShmLock: Some(shm_lock),
    xShmBarrier: Some(shm_barrier),
    xShmUnmap: Some(shm_unmap),
    xFetch: Some(fetch),
    xUnfetch: Some(unfetch),
};

unsafe extern "C" fn delete(v: *mut ffi::sqlite3_vfs, name: *const c_char, sync: c_int) -> c_int {
    let s = unsafe { state(v) };
    if name.is_null() || !allowed(s, unsafe { CStr::from_ptr(name) }) {
        s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
        return ffi::SQLITE_IOERR_DELETE;
    }
    if unsafe { CStr::from_ptr(name) }
        .to_str()
        .ok()
        .is_some_and(|text| Path::new(text).parent() == s.paths.database_path().parent())
        && !s.admitted.load(Ordering::Acquire)
    {
        return ffi::SQLITE_READONLY;
    }
    if s.paths.validate_sqlite_artifacts().is_err() {
        s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
        return ffi::SQLITE_IOERR_DELETE;
    }
    unsafe { ((*s.base).xDelete.unwrap())(s.base, name, sync) }
}
unsafe extern "C" fn access(
    v: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    let s = unsafe { state(v) };
    unsafe {
        *out = 0;
    }
    if name.is_null() || !allowed(s, unsafe { CStr::from_ptr(name) }) {
        s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
        return ffi::SQLITE_CANTOPEN;
    }
    unsafe { ((*s.base).xAccess.unwrap())(s.base, name, flags, out) }
}
unsafe extern "C" fn full_path(
    v: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    n: c_int,
    out: *mut c_char,
) -> c_int {
    let s = unsafe { state(v) };
    let rc = unsafe { ((*s.base).xFullPathname.unwrap())(s.base, name, n, out) };
    if rc == ffi::SQLITE_OK && !allowed(s, unsafe { CStr::from_ptr(out) }) {
        s.metrics.denied_paths.fetch_add(1, Ordering::Relaxed);
        return ffi::SQLITE_CANTOPEN;
    }
    rc
}
unsafe extern "C" fn randomness(v: *mut ffi::sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int {
    let s = unsafe { state(v) };
    unsafe { ((*s.base).xRandomness.unwrap())(s.base, n, out) }
}
unsafe extern "C" fn sleep(v: *mut ffi::sqlite3_vfs, us: c_int) -> c_int {
    let s = unsafe { state(v) };
    unsafe { ((*s.base).xSleep.unwrap())(s.base, us) }
}
unsafe extern "C" fn current_time(v: *mut ffi::sqlite3_vfs, out: *mut f64) -> c_int {
    let s = unsafe { state(v) };
    unsafe { ((*s.base).xCurrentTime.unwrap())(s.base, out) }
}
unsafe extern "C" fn current_time_int64(v: *mut ffi::sqlite3_vfs, out: *mut i64) -> c_int {
    let s = unsafe { state(v) };
    unsafe { ((*s.base).xCurrentTimeInt64.unwrap())(s.base, out) }
}
unsafe extern "C" fn last_error(v: *mut ffi::sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int {
    let s = unsafe { state(v) };
    unsafe { ((*s.base).xGetLastError.unwrap())(s.base, n, out) }
}
unsafe extern "C" fn no_dlopen(_v: *mut ffi::sqlite3_vfs, _name: *const c_char) -> *mut c_void {
    ptr::null_mut()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;

    #[test]
    fn every_generated_name_retires_at_its_file_close() {
        let sandbox = Sandbox::new("vfs-close");
        let mut vfs = LocalVfs::register(sandbox.paths.clone()).unwrap();
        let metrics = vfs.metrics();
        for _ in 0..100 {
            let mut file = std::mem::MaybeUninit::<File>::zeroed();
            let f = file.as_mut_ptr().cast::<ffi::sqlite3_file>();
            let mut flags = 0;
            let rc = unsafe {
                open(
                    &mut *vfs.vfs,
                    ptr::null(),
                    f,
                    ffi::SQLITE_OPEN_READWRITE
                        | ffi::SQLITE_OPEN_CREATE
                        | ffi::SQLITE_OPEN_EXCLUSIVE
                        | ffi::SQLITE_OPEN_DELETEONCLOSE
                        | ffi::SQLITE_OPEN_TEMP_DB,
                    &mut flags,
                )
            };
            assert_eq!(rc, ffi::SQLITE_OK);
            assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 1);
            let name = unsafe { (*file.as_ptr()).filename };
            // These helpers require a structured factory filename, not CString.
            assert_eq!(
                unsafe { ffi::sqlite3_uri_boolean(name, c"exclusive".as_ptr(), 0) },
                0
            );
            assert!(!unsafe { ffi::sqlite3_filename_database(name) }.is_null());
            assert_eq!(unsafe { close(f) }, ffi::SQLITE_OK);
            assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
            assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
            assert_eq!(
                std::fs::read_dir(sandbox.paths.sqlite_temp_dir())
                    .unwrap()
                    .count(),
                0
            );
        }
    }
}

#[cfg(all(test, windows))]
#[path = "../dev/tests/database_single_link_vfs.rs"]
mod single_link_tests;

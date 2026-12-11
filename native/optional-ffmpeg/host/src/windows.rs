use crate::{Manifest, approved, graph, pe};
use kouphonic_ffmpeg_abi::{ABI_VERSION, Api, GetApi};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString, c_void},
    fs::{self, File, OpenOptions},
    marker::PhantomData,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    Security::Cryptography::*,
    System::{LibraryLoader::*, ProcessStatus::*, Threading::GetCurrentProcess},
};
static STARTED: AtomicBool = AtomicBool::new(false);
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn io_text(error: std::io::Error) -> String {
    format!(
        "{:?} (Windows error {})",
        error.kind(),
        error.raw_os_error().unwrap_or(0)
    )
}
fn os(e: &str) -> String {
    format!("{e}: {}", io_text(std::io::Error::last_os_error()))
}

/// Windows CNG SHA-256. No subprocess, DLL search path or extra native runtime.
pub fn hash(bytes: &[u8]) -> Result<String, String> {
    let length = u32::try_from(bytes.len()).map_err(|_| "Hash input size")?;
    unsafe {
        let mut alg = std::ptr::null_mut();
        let code =
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, std::ptr::null(), 0);
        if code < 0 {
            return Err(format!("CNG SHA256 open {code}"));
        }
        let mut digest = [0u8; 32];
        let code = BCryptHash(
            alg,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            length,
            digest.as_mut_ptr(),
            32,
        );
        let closed = BCryptCloseAlgorithmProvider(alg, 0);
        if code < 0 || closed < 0 {
            return Err(format!("CNG SHA256 {code}/{closed}"));
        }
        crate::startup_scratch::digest_hex(&digest).map_err(str::to_owned)
    }
}
fn plain(path: &Path, dir: bool) -> Result<PathBuf, String> {
    let m = fs::symlink_metadata(path).map_err(|e| {
        format!(
            "Missing/unreadable native path {}: {}",
            path.display(),
            io_text(e)
        )
    })?;
    if m.file_attributes() & 0x400 != 0 || if dir { !m.is_dir() } else { !m.is_file() } {
        return Err("Native path must be plain and without reparse redirection".into());
    }
    fs::canonicalize(path).map_err(|e| format!("Native canonical path: {}", io_text(e)))
}
fn module_path(module: *mut c_void) -> Result<PathBuf, String> {
    let mut name = crate::startup_scratch::module_path()?;
    let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    if n == 0 || n >= name.len() {
        return Err(os("Module origin unavailable"));
    }
    fs::canonicalize(PathBuf::from(OsString::from_wide(&name[..n])))
        .map_err(|e| format!("Module canonical origin: {}", io_text(e)))
}
fn modules() -> Result<BTreeMap<String, (usize, PathBuf)>, String> {
    let mut handles = crate::startup_scratch::module_handles()?;
    let mut needed = 0;
    if unsafe {
        EnumProcessModulesEx(
            GetCurrentProcess(),
            handles.as_mut_ptr(),
            (handles.len() * size_of::<*mut c_void>()) as u32,
            &mut needed,
            LIST_MODULES_ALL,
        )
    } == 0
    {
        return Err(os("Module enumeration"));
    }
    let n = needed as usize / size_of::<*mut c_void>();
    if n > handles.len() || !(needed as usize).is_multiple_of(size_of::<*mut c_void>()) {
        return Err("Module enumeration limit".into());
    }
    let mut out = BTreeMap::new();
    for &h in &handles[..n] {
        let p = module_path(h)?;
        let name = p
            .file_name()
            .ok_or("Module basename")?
            .to_string_lossy()
            .to_ascii_lowercase();
        if out.insert(name, (h as usize, p)).is_some() {
            return Err("Duplicate loaded module basename".into());
        }
    }
    Ok(out)
}
fn reconcile(m: &Manifest, owned: &BTreeMap<String, (usize, PathBuf)>) -> Result<(), String> {
    let actual = modules()?;
    for n in &m.nodes {
        match (actual.get(&n.name), owned.get(&n.name)) {
            (None, None) => {}
            (Some(a), Some(b)) if a == b => {}
            _ => {
                return Err(format!(
                    "Preloaded/conflicting private module {}; restart required",
                    n.name
                ));
            }
        }
    }
    Ok(())
}

/// No unloading Drop. Acquired OS references and locked native files are leaked
/// deliberately to process teardown even when an installation/ABI check fails.
pub struct Installation {
    pub api: Api,
    pub set_id: String,
    pub origins: Vec<PathBuf>,
    pub(crate) source_boundary:Option<crate::source_boundary::SourceBoundary>,
}
pub struct StartupGate {
    _main_thread: PhantomData<Rc<()>>,
}
impl StartupGate {
    /// # Safety
    /// Call exactly once on the original startup owner before UI/COM/third-party
    /// workers. No other app native loader may run concurrently. The gate cannot
    /// prove these application-level preconditions; failure to arrange them means
    /// the integrator must record unavailable rather than invoke it late.
    pub unsafe fn begin() -> Result<Self, String> {
        if STARTED.swap(true, Ordering::AcqRel) {
            return Err("Optional native admission already attempted; restart required".into());
        }
        if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
            return Err(os("Restricted DLL search"));
        }
        Ok(Self {
            _main_thread: PhantomData,
        })
    }
    pub fn load(self) -> Result<Installation, String> {
        let manifest = approved()?;
        let set_id = manifest.set_id.clone();
        self.load_set(manifest, "native/ffmpeg",false).map_err(|e| {
            format!(
                "{e}. Optional FFmpeg set {set_id}: restore the complete compatible set and restart"
            )
        })
    }
    #[cfg(feature = "verification")]
    pub fn load_fixture(self) -> Result<Installation, String> {
        let manifest = crate::fixture_approved()?;
        let set_id = manifest.set_id.clone();
        self.load_set(manifest, "native/fixture",false).map_err(|e| {
            format!(
                "{e}. Optional FFmpeg set {set_id}: restore the complete compatible set and restart"
            )
        })
    }
    #[cfg(feature="candidate-verification")]
    pub(crate) fn load_candidate(self,m:Manifest)->Result<Installation,String>{self.load_set(m,"native/ffmpeg",true)}
    #[cfg(feature="application-lifecycle")]
    pub(crate) fn load_source(self,m:Manifest)->Result<Installation,String>{self.load_set(m,"native/ffmpeg",true)}
    fn load_set(self, m: Manifest, relative: &str, source_boundary:bool) -> Result<Installation, String> {
        if source_boundary{crate::source_boundary::graph(&m)?;}
        let order = graph(&m)?;
        let exe = fs::canonicalize(std::env::current_exe().map_err(io_text)?).map_err(io_text)?;
        let root = exe.parent().ok_or("Executable installation root")?;
        let native = plain(&root.join("native"), true)?;
        if native.parent() != Some(root) {
            return Err("Native parent origin".into());
        }
        let set = plain(&root.join(relative), true)?;
        if set.parent() != Some(native.as_path()) {
            return Err("Native set origin".into());
        }
        let baseline = modules()?;
        // This environment-derived string is NOT used to load anything. The
        // loader uses the Windows SYSTEM32 flag. Resolve the actual system root
        // from the already-loaded KnownDLL kernel32 instead for origin checking.
        let system_dir = baseline
            .get("kernel32.dll")
            .ok_or("KnownDLL kernel32 absent")?
            .1
            .parent()
            .ok_or("System32 origin")?
            .to_path_buf();
        for p in fs::read_dir(&set).map_err(io_text)? {
            let p = p.map_err(io_text)?;
            let name = p.file_name().to_string_lossy().to_ascii_lowercase();
            if !m.nodes.iter().any(|n| n.name == name) {
                return Err(format!("Unaccounted native set entry {name}"));
            }
        }
        let mut files: Vec<File> = Vec::new();
        let mut paths = Vec::new();
        for n in &m.nodes {
            let p = plain(&set.join(&n.name), false)?;
            if p.parent() != Some(set.as_path()) {
                return Err("Private module outside native set".into());
            }
            let mut f = OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&p)
                .map_err(|e| format!("Lock {}: {}", n.name, io_text(e)))?;
            if f.metadata().map_err(io_text)?.len() != n.bytes {
                return Err(format!("Size mismatch {}", n.name));
            }
            let b = crate::image_storage::read(&mut f,n.bytes)?;
            if hash(&b)? != n.sha256.to_ascii_uppercase() {
                return Err(format!("Hash/set mismatch {}", n.name));
            }
            if pe::inspect(&b)? != n.image {
                return Err(format!("PE graph/export mismatch {}", n.name));
            }
            files.push(f);
            paths.push(p);
        }
        let mut owned = BTreeMap::new();
        reconcile(&m, &owned)?; // ALL basenames, before ANY member's initializer.
        let _pins = Box::leak(files.into_boxed_slice());
        let mut origins = Vec::new();
        let mut adapter = std::ptr::null_mut();
        for i in order {
            reconcile(&m, &owned)?;
            let n = &m.nodes[i];
            let p = &paths[i];
            let h = unsafe {
                LoadLibraryExW(
                    wide(p.as_os_str()).as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            if h.is_null() {
                return Err(os(&format!(
                    "Load {}; acquired references retained until process exit",
                    n.name
                )));
            }
            // The returned ref is retained even if the following check fails.
            let origin = module_path(h)?;
            if origin != *p {
                return Err(format!("Loaded origin mismatch {}", n.name));
            }
            owned.insert(n.name.clone(), (h as usize, origin.clone()));
            reconcile(&m, &owned)?;
            let actual = modules()?;
            for (name, (_, path)) in &actual {
                if !baseline.contains_key(name)
                    && !owned.contains_key(name)
                    && path.parent() != Some(system_dir.as_path())
                {
                    return Err(format!("Unaccounted loaded module {name}"));
                }
            }
            if n.name == m.adapter {
                adapter = h;
            }
            origins.push(origin);
        }
        reconcile(&m, &owned)?;
        if owned.len() != m.nodes.len() {
            return Err("Incomplete loaded graph".into());
        }
        let entry = unsafe { GetProcAddress(adapter, kouphonic_ffmpeg_abi::ENTRY.as_ptr()) }
            .ok_or("Adapter entry unavailable")?;
        if source_boundary{unsafe{crate::source_boundary::code(adapter,entry as usize)}?;}
        let get: GetApi = unsafe { std::mem::transmute(entry) };
        let mut api = Api::default();
        let status = unsafe { get(ABI_VERSION, size_of::<Api>() as u32, &mut api) };
        if status != 0 || !api.complete() {
            return Err(format!(
                "Adapter ABI table incompatible ({status}); restart required"
            ));
        }
        let source_boundary=if source_boundary{Some(unsafe{crate::source_boundary::bind(adapter,api)}?)}else{None};
        Ok(Installation {
            api,
            set_id: m.set_id,
            origins,
            source_boundary,
        })
    }
}

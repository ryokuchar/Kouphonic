//! Local activation only. Storage ownership remains the installation file lock.
//! No UI, codec initialization, media paths, storage writes or transport commands.
use std::{
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_OBJECT_0,
    },
    Security::{GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser},
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
            GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_MESSAGE, PIPE_WAIT, SetNamedPipeHandleState,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, GetCurrentProcessId, INFINITE, OpenProcess,
            OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            SetEvent, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

const REQUEST: [u8; 4] = *b"KAC1";
const IO_WAIT_MS: u32 = 1000;
const DISCOVERY_LIMIT: Duration = Duration::from_secs(4);

// This existing kernel32 API needs no new crate feature or runtime dependency.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn ProcessIdToSessionId(process: u32, session: *mut u32) -> i32;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Starting = 1,
    Ready = 2,
    Closing = 3,
}

struct Shared {
    phase: AtomicU8,
    pending: AtomicBool,
    failed: AtomicBool,
}

/// A single finite pending activation, not a queue of launch argument payloads.
pub struct Server {
    shared: Arc<Shared>,
    stop: OwnedHandle,
    thread: Option<JoinHandle<io::Result<()>>>,
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}
fn event() -> io::Result<OwnedHandle> {
    owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
}
fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}
fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}
fn session(pid: u32) -> io::Result<u32> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(pid, &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(session)
}
fn user(process: HANDLE) -> io::Result<Vec<u8>> {
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    // TokenUser consists of a fixed record and one bounded Windows SID. usize
    // backing provides the record's alignment; no pointer escapes this buffer.
    let mut buffer = [0usize; 128];
    let mut needed = 0;
    if unsafe {
        GetTokenInformation(
            raw(&token),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let record = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let length = unsafe { windows_sys::Win32::Security::GetLengthSid(record.User.Sid) } as usize;
    if !(8..=68).contains(&length) {
        return Err(io::Error::other("Invalid activation peer SID."));
    }
    Ok(unsafe { std::slice::from_raw_parts(record.User.Sid.cast::<u8>(), length) }.to_vec())
}

#[derive(Clone)]
struct Identity {
    executable: PathBuf,
    user: Vec<u8>,
    session: u32,
}
impl Identity {
    fn current(executable: &Path) -> io::Result<Self> {
        Ok(Self {
            executable: std::fs::canonicalize(executable)?,
            user: user(unsafe { GetCurrentProcess() })?,
            session: session(unsafe { GetCurrentProcessId() })?,
        })
    }
    fn pipe_name(&self) -> Vec<u16> {
        // Deterministic name is discovery only, never proof of ownership or peer
        // identity. Both ends separately authenticate OS-provided process IDs.
        let mut hash = 0xcbf29ce484222325u64;
        for byte in self
            .executable
            .parent()
            .unwrap()
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .chain(self.user.iter().copied())
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        wide(std::ffi::OsStr::new(&format!(
            r"\\.\pipe\Kouphonic-activation-v1-{}-{hash:016x}",
            self.session
        )))
    }
    fn security(&self) -> io::Result<Security> {
        let sid = &self.user;
        let mut authority = 0u64;
        for byte in &sid[2..8] {
            authority = (authority << 8) | u64::from(*byte);
        }
        let mut text = format!("D:P(A;;GA;;;S-{}-{authority}", sid[0]);
        for subauthority in sid[8..].as_chunks::<4>().0 {
            text.push_str(&format!(
                "-{}",
                u32::from_le_bytes(*subauthority)
            ));
        }
        text.push(')');
        let text = wide(std::ffi::OsStr::new(&text));
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Security(descriptor))
    }
    fn authenticate(&self, pid: u32) -> io::Result<OwnedHandle> {
        let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(raw(&process), 0, path.as_mut_ptr(), &mut length) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        path.truncate(length as usize);
        let executable =
            std::fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&path)))?;
        if executable != self.executable
            || session(pid)? != self.session
            || user(raw(&process))? != self.user
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Activation peer identity does not match this installation, user and session.",
            ));
        }
        // Keep the actual process handle alive throughout the request. A later
        // process reusing a numeric PID is never an authenticated substitute.
        Ok(process)
    }
}
struct Security(*mut std::ffi::c_void);
impl Drop for Security {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Complete or cancel and reap the original overlapped operation before its
/// buffer, event or OVERLAPPED storage is released. Cancellation is not an ACK.
fn complete(
    handle: HANDLE,
    stop: Option<HANDLE>,
    overlapped: &mut OVERLAPPED,
    immediate: bool,
    timeout: u32,
) -> io::Result<u32> {
    if !immediate {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        let handles = [overlapped.hEvent, stop.unwrap_or(overlapped.hEvent)];
        let count = if stop.is_some() { 2 } else { 1 };
        let waited = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout) };
        if waited != WAIT_OBJECT_0 {
            unsafe {
                CancelIoEx(handle, overlapped);
                WaitForSingleObject(overlapped.hEvent, INFINITE);
                let mut transferred = 0;
                GetOverlappedResult(handle, overlapped, &mut transferred, 0);
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Activation I/O cancelled and retired.",
            ));
        }
    }
    let mut transferred = 0;
    if unsafe { GetOverlappedResult(handle, overlapped, &mut transferred, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(transferred)
}
fn transfer(
    handle: HANDLE,
    stop: Option<HANDLE>,
    bytes: &mut [u8; 4],
    writing: bool,
) -> io::Result<()> {
    let done = event()?;
    let mut overlapped = OVERLAPPED {
        hEvent: raw(&done),
        ..Default::default()
    };
    let immediate = unsafe {
        if writing {
            WriteFile(
                handle,
                bytes.as_ptr(),
                4,
                std::ptr::null_mut(),
                &mut overlapped,
            )
        } else {
            ReadFile(
                handle,
                bytes.as_mut_ptr(),
                4,
                std::ptr::null_mut(),
                &mut overlapped,
            )
        }
    } != 0;
    if complete(handle, stop, &mut overlapped, immediate, IO_WAIT_MS)? != 4 {
        return Err(io::Error::other("Invalid activation protocol length."));
    }
    Ok(())
}
impl Server {
    /// Call only AFTER original-main runtime admission and while retaining the
    /// real installation guard. This server does not acquire storage ownership.
    pub fn start(executable: &Path) -> io::Result<Self> {
        let identity = Identity::current(executable)?;
        let name = identity.pipe_name();
        let security = identity.security()?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: security.0,
            bInheritHandle: 0,
        };
        let pipe = owned(unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                64,
                0,
                &attributes,
            )
        })?;
        let stop = event()?;
        let thread_stop = stop.try_clone()?;
        let shared = Arc::new(Shared {
            phase: AtomicU8::new(Phase::Starting as u8),
            pending: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        let thread_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("Kouphonic activation".into())
            .spawn(move || {
                let result = serve(pipe, thread_stop, identity, &thread_shared);
                if result.is_err() {
                    thread_shared.failed.store(true, Ordering::Release);
                }
                result
            })?;
        Ok(Self {
            shared,
            stop,
            thread: Some(thread),
        })
    }
    pub fn set_phase(&self, phase: Phase) {
        self.shared.phase.store(phase as u8, Ordering::Release);
    }
    pub fn take_activation(&self) -> bool {
        self.shared.pending.swap(false, Ordering::AcqRel)
    }
    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }
    pub fn close(&mut self) -> io::Result<()> {
        self.set_phase(Phase::Closing);
        unsafe {
            SetEvent(raw(&self.stop));
        }
        self.thread.take().map_or(Ok(()), |thread| {
            thread
                .join()
                .map_err(|_| io::Error::other("Activation owner panicked."))?
        })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn serve(
    pipe: OwnedHandle,
    stop: OwnedHandle,
    identity: Identity,
    shared: &Shared,
) -> io::Result<()> {
    while unsafe { WaitForSingleObject(raw(&stop), 0) } != WAIT_OBJECT_0 {
        let done = event()?;
        let mut overlapped = OVERLAPPED {
            hEvent: raw(&done),
            ..Default::default()
        };
        let immediate = unsafe { ConnectNamedPipe(raw(&pipe), &mut overlapped) } != 0;
        let connected = if !immediate
            && io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32)
        {
            true
        } else {
            match complete(
                raw(&pipe),
                Some(raw(&stop)),
                &mut overlapped,
                immediate,
                INFINITE,
            ) {
                Ok(_) => true,
                Err(_) if unsafe { WaitForSingleObject(raw(&stop), 0) } == WAIT_OBJECT_0 => {
                    return Ok(());
                }
                Err(error) if error.raw_os_error() == Some(ERROR_NO_DATA as i32) => {
                    // A client can open and close this instance before Connect.
                    // Retire that connection, then reuse the original listener.
                    // The stop check above retains priority over recovery.
                    if unsafe { DisconnectNamedPipe(raw(&pipe)) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    continue;
                }
                Err(error) => return Err(error),
            }
        };
        if connected {
            let _ = (|| -> io::Result<()> {
                let mut pid = 0;
                if unsafe { GetNamedPipeClientProcessId(raw(&pipe), &mut pid) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                let _peer = identity.authenticate(pid)?;
                let mut request = [0; 4];
                transfer(raw(&pipe), Some(raw(&stop)), &mut request, false)?;
                if request != REQUEST {
                    return Err(io::Error::other("Unknown activation request."));
                }
                // Acknowledge only admission of this bounded pending request.
                // The UI still owns restore, focus and warning publication.
                shared.pending.store(true, Ordering::Release);
                let mut response = [b'K', b'A', b'1', shared.phase.load(Ordering::Acquire)];
                transfer(raw(&pipe), Some(raw(&stop)), &mut response, true)?;
                // DisconnectNamedPipe discards unread buffered data. Reap the
                // client's receipt before disconnecting this original pipe.
                let mut receipt = [0; 4];
                transfer(raw(&pipe), Some(raw(&stop)), &mut receipt, false)?;
                if receipt != *b"KOK1" {
                    return Err(io::Error::other("Invalid activation receipt."));
                }
                Ok(())
            })();
        }
        unsafe {
            DisconnectNamedPipe(raw(&pipe));
        }
    }
    Ok(())
}

/// Competing interactive launch only. Never opens a window or writes state.
/// Discovery has a fixed budget; a missing broker never authorizes ownership.
pub fn request(executable: &Path) -> io::Result<Phase> {
    let identity = Identity::current(executable)?;
    let name = identity.pipe_name();
    let deadline = Instant::now() + DISCOVERY_LIMIT;
    let pipe = loop {
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                0x80000000 | 0x40000000,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            break owned(handle)?;
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(2 | 231)) || Instant::now() >= deadline {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "Kouphonic already owns this installation, but its activation service did not respond (OS error {}). No second window was opened.",
                    error.raw_os_error().unwrap_or(0)
                ),
            ));
        }
        thread::sleep(Duration::from_millis(40));
    };
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(raw(&pipe), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _peer = identity.authenticate(pid)?;
    // Client handles default to byte-read mode even for a message-type pipe.
    // Require one exact response message; a valid prefix of an oversized reply
    // must not acknowledge admission.
    let mode = PIPE_READMODE_MESSAGE;
    if unsafe {
        SetNamedPipeHandleState(raw(&pipe), &mode, std::ptr::null(), std::ptr::null())
    } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Grant only this verified process, never ASFW_ANY. Windows may still deny.
    unsafe {
        AllowSetForegroundWindow(pid);
    }
    let mut request = REQUEST;
    transfer(raw(&pipe), None, &mut request, true)?;
    let mut response = [0; 4];
    transfer(raw(&pipe), None, &mut response, false)?;
    let phase = match response {
        [b'K', b'A', b'1', 1] => Ok(Phase::Starting),
        [b'K', b'A', b'1', 2] => Ok(Phase::Ready),
        [b'K', b'A', b'1', 3] => Ok(Phase::Closing),
        _ => Err(io::Error::other("Invalid activation response.")),
    }?;
    let mut receipt = *b"KOK1";
    transfer(raw(&pipe), None, &mut receipt, true)?;
    Ok(phase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};
    static SERVER_CONTROL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    #[test]
    fn activation_server_recovers_a_client_disconnected_before_connect_and_still_stops() {
        let _serial = SERVER_CONTROL.lock().unwrap();
        let executable = std::env::current_exe().unwrap();
        let identity = Identity::current(&executable).unwrap();
        let name = identity.pipe_name();
        let security = identity.security().unwrap();
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: security.0,
            bInheritHandle: 0,
        };
        let pipe = owned(unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                64,
                0,
                &attributes,
            )
        })
        .unwrap();
        // No server thread runs yet: the original client certainly closes
        // before the first production ConnectNamedPipe, without a timing race.
        let client = owned(unsafe {
            CreateFileW(
                name.as_ptr(),
                0x80000000 | 0x40000000,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        })
        .unwrap();
        drop(client);
        let done = event().unwrap();
        let mut overlapped = OVERLAPPED {
            hEvent: raw(&done),
            ..Default::default()
        };
        let immediate = unsafe { ConnectNamedPipe(raw(&pipe), &mut overlapped) } != 0;
        let error = io::Error::last_os_error();
        if immediate || error.raw_os_error() != Some(ERROR_NO_DATA as i32) {
            // Even an unexpected fixture result must retire any pending I/O
            // before its OVERLAPPED and event leave scope during panic.
            let retired = complete(raw(&pipe), None, &mut overlapped, immediate, IO_WAIT_MS);
            panic!("Expected ERROR_NO_DATA; observed {error:?}, retired {retired:?}");
        }
        // ERROR_NO_DATA leaves the disconnected pipe needing a disconnect;
        // production must recover that state rather than terminate its owner.
        let stop = event().unwrap();
        let thread_stop = stop.try_clone().unwrap();
        let shared = Arc::new(Shared {
            phase: AtomicU8::new(Phase::Ready as u8),
            pending: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        let thread_shared = shared.clone();
        let thread = thread::spawn(move || {
            let result = serve(pipe, thread_stop, identity, &thread_shared);
            thread_shared.failed.store(result.is_err(), Ordering::Release);
            result
        });
        let mut server = Server {
            shared,
            stop,
            thread: Some(thread),
        };
        assert_eq!(request(&executable).unwrap(), Phase::Ready);
        assert!(server.take_activation());
        assert!(!server.failed());
        let closing = Instant::now();
        server.close().unwrap();
        assert!(closing.elapsed() < Duration::from_secs(2));
        let mut replacement = Server::start(&executable).unwrap();
        replacement.close().unwrap();
    }
    #[test]
    fn activation_client_rejects_an_oversized_response_from_an_authenticated_server() {
        let _serial = SERVER_CONTROL.lock().unwrap();
        let executable = std::env::current_exe().unwrap();
        let identity = Identity::current(&executable).unwrap();
        let name = identity.pipe_name();
        let security = identity.security().unwrap();
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: security.0,
            bInheritHandle: 0,
        };
        let pipe = owned(unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                64,
                0,
                &attributes,
            )
        })
        .unwrap();
        let client = thread::spawn(move || request(&executable));
        let done = event().unwrap();
        let mut overlapped = OVERLAPPED {
            hEvent: raw(&done),
            ..Default::default()
        };
        let immediate = unsafe { ConnectNamedPipe(raw(&pipe), &mut overlapped) } != 0;
        if immediate
            || io::Error::last_os_error().raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
        {
            complete(raw(&pipe), None, &mut overlapped, immediate, IO_WAIT_MS).unwrap();
        }
        let mut request = [0; 4];
        transfer(raw(&pipe), None, &mut request, false).unwrap();
        assert_eq!(request, REQUEST);
        let reply = *b"KA1\x02extra";
        let done = event().unwrap();
        let mut overlapped = OVERLAPPED {
            hEvent: raw(&done),
            ..Default::default()
        };
        let immediate = unsafe {
            WriteFile(
                raw(&pipe),
                reply.as_ptr(),
                reply.len() as u32,
                std::ptr::null_mut(),
                &mut overlapped,
            )
        } != 0;
        complete(raw(&pipe), None, &mut overlapped, immediate, IO_WAIT_MS).unwrap();
        // Retain the authenticated server until the original client finishes:
        // disconnecting now would discard the reply and manufacture a refusal.
        assert!(
            client.join().unwrap().is_err(),
            "an exact reply is required, not a valid prefix"
        );
    }
    #[test]
    #[ignore = "Invoked only by the activation process control"]
    fn activation_child() {
        let Some(executable) = std::env::var_os("KOUPHONIC_ACTIVATION_CONTROL") else {
            return;
        };
        let outcome = request(Path::new(&executable));
        if std::env::var_os("KOUPHONIC_ACTIVATION_REFUSE").is_some() {
            assert!(outcome.is_err());
        } else {
            assert_eq!(
                outcome.unwrap() as u8,
                std::env::var("KOUPHONIC_ACTIVATION_PHASE")
                    .unwrap()
                    .parse::<u8>()
                    .unwrap()
            );
        }
    }
    #[test]
    fn original_server_authenticates_processes_coalesces_and_joins_without_gui() {
        let _serial = SERVER_CONTROL.lock().unwrap();
        let executable = std::env::current_exe().unwrap();
        let evidence = executable.parent().unwrap().join(format!(
            "activation-controls-{}-{} 日本語",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&evidence).unwrap();
        let helper = format!(
            "{}::activation_child",
            module_path!().split_once("::").unwrap().1
        );
        let check_child = |output: &std::process::Output, name: &str| {
            std::fs::write(evidence.join(format!("{name}.stdout.txt")), &output.stdout).unwrap();
            std::fs::write(evidence.join(format!("{name}.stderr.txt")), &output.stderr).unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "the exact child helper must execute one real test"
            );
        };
        let mut server = Server::start(&executable).unwrap();
        assert!(
            Server::start(&executable).is_err(),
            "a second endpoint cannot replace the original owner"
        );
        for phase in [Phase::Starting, Phase::Ready, Phase::Closing] {
            server.set_phase(phase);
            for attempt in 0..2 {
                let output = Command::new(&executable)
                    .args(["--exact", helper.as_str(), "--ignored", "--nocapture"])
                    .env("KOUPHONIC_ACTIVATION_CONTROL", &executable)
                    .env("KOUPHONIC_ACTIVATION_PHASE", (phase as u8).to_string())
                    .creation_flags(0x08000000)
                    .output()
                    .unwrap();
                check_child(&output, &format!("phase-{}-attempt-{attempt}", phase as u8));
            }
            assert!(server.take_activation());
            assert!(
                !server.take_activation(),
                "repeated launch requests use one fixed pending slot"
            );
        }
        // The copied test process knows the endpoint name but has a different
        // actual executable. The original server must refuse its protocol.
        let root = evidence.join("foreign executable");
        std::fs::create_dir(&root).unwrap();
        let copied = root.join("peer.exe");
        std::fs::copy(&executable, &copied).unwrap();
        let output = Command::new(copied)
            .args(["--exact", helper.as_str(), "--ignored", "--nocapture"])
            .env("KOUPHONIC_ACTIVATION_CONTROL", &executable)
            .env("KOUPHONIC_ACTIVATION_REFUSE", "1")
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        check_child(&output, "foreign-refusal");
        assert!(!server.take_activation());
        assert!(!server.failed());
        let name = Identity::current(&executable).unwrap().pipe_name();
        let deadline = Instant::now() + DISCOVERY_LIMIT;
        let stalled = loop {
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    0x80000000 | 0x40000000,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                break owned(handle).unwrap();
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        };
        // A connected peer that never sends its request must not retain the
        // service owner after close. The original pending I/O is cancelled/reaped.
        let closing = Instant::now();
        server.close().unwrap();
        assert!(closing.elapsed() < Duration::from_secs(2));
        drop(stalled);
        let mut replacement = Server::start(&executable).unwrap();
        replacement.close().unwrap();
    }
}

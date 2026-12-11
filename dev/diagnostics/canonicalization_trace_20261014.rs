// GPL-3.0-only. One std-aligned Windows name query per task-owned path; no fallback.
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::IntoRawHandle;
use std::path::{Path, PathBuf};

type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(path: *const u16, access: u32, share: u32, security: *const c_void,
                   creation: u32, flags: u32, template: Handle) -> Handle;
    fn GetFinalPathNameByHandleW(handle: Handle, buffer: *mut u16, size: u32, flags: u32) -> u32;
    fn GetFileInformationByHandle(handle: Handle, info: *mut FileInfo) -> i32;
    fn GetLastError() -> u32;
    fn SetLastError(value: u32);
    fn CloseHandle(handle: Handle) -> i32;
}

fn json(text: &str) -> String {
    let mut result = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            ch if ch < ' ' => result.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => result.push(ch),
        }
    }
    result.push('"');
    result
}

fn event(path: &Path, operation: &str, fields: &str) {
    println!("{{\"path\":{},\"operation\":{},{fields}}}", json(&path.display().to_string()), json(operation));
}

fn close(path: &Path, handle: Handle, owner: &str) -> bool {
    // Ownership was transferred from File or the one successful native CreateFileW.
    unsafe { SetLastError(0); }
    let returned = unsafe { CloseHandle(handle) };
    let error = unsafe { GetLastError() };
    event(path, "CloseHandle", &format!("\"owner\":{},\"handle\":{},\"returned\":{},\"last_error\":{}",json(owner),handle as usize,returned,error));
    returned != 0
}

fn trace(path: &Path) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    event(path, "std::fs::symlink_metadata", &format!("\"passed\":true,\"bytes\":{},\"is_file\":{},\"readonly\":{}",metadata.len(),metadata.is_file(),metadata.permissions().readonly()));
    let mut file = File::open(path)?;
    let mut prefix = [0u8; 64];
    let count = file.read(&mut prefix)?;
    let handle = file.into_raw_handle();
    event(path, "std::fs::File::open read-only", &format!("\"passed\":true,\"handle\":{},\"requested_access\":2147483648,\"share\":7,\"creation\":3,\"flags\":0,\"inherit\":false,\"bytes_read\":{},\"content_emitted\":false",handle as usize,count));
    let mut info = FileInfo::default();
    unsafe { SetLastError(0); }
    let info_result = unsafe { GetFileInformationByHandle(handle, &mut info) };
    let info_error = unsafe { GetLastError() };
    event(path, "GetFileInformationByHandle on read handle", &format!("\"returned\":{},\"last_error\":{},\"volume_serial\":{},\"file_index\":{},\"file_size\":{}",info_result,info_error,info.volume,((info.index_high as u64)<<32)|info.index_low as u64,((info.size_high as u64)<<32)|info.size_low as u64));
    if !close(path, handle, "std read handle") {
        return Err(io::Error::other("Read handle close failed; do not continue."));
    }
    if info_result == 0 {
        return Err(io::Error::from_raw_os_error(info_error as i32));
    }

    let native: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Installed std 1.99 get_long_path returns these short absolute drive paths unchanged.
    if native.len() >= 248 || native.len() < 4 || native[1] != b':' as u16 || native[2] != b'\\' as u16 {
        return Err(io::Error::other("Probe path outside inspected short-drive-path conversion branch."));
    }
    event(path, "std-aligned native path conversion", &format!("\"utf16_units_including_nul\":{},\"unchanged_short_absolute_drive_path\":true,\"GetFullPathNameW_called\":false",native.len()));
    unsafe { SetLastError(0); }
    let canonical = unsafe { CreateFileW(native.as_ptr(), 0, 7, std::ptr::null(), 3, 0x02000000, std::ptr::null_mut()) };
    let open_error = unsafe { GetLastError() };
    event(path, "CreateFileW std-canonicalize request", &format!("\"requested_access\":0,\"share\":7,\"creation\":3,\"flags\":33554432,\"inherit\":false,\"template\":0,\"handle\":{},\"invalid_handle\":{},\"last_error\":{}",canonical as usize,canonical as isize == -1,open_error));
    if canonical as isize == -1 {
        event(path, "canonicalization stopped", "\"query_dispatched\":false,\"alternate_open_or_flags\":false");
        return Ok(false);
    }
    let mut buffer = [0u16; 512];
    unsafe { SetLastError(0); }
    let length = unsafe { GetFinalPathNameByHandleW(canonical, buffer.as_mut_ptr(), 512, 0) };
    let name_error = unsafe { GetLastError() };
    let final_name = if length > 0 && length < 512 { String::from_utf16_lossy(&buffer[..length as usize]) } else { String::new() };
    let passed = complete_name(length, 512);
    event(path, "GetFinalPathNameByHandleW std-canonicalize normalized DOS name", &format!("\"handle\":{},\"flags\":0,\"buffer_units\":512,\"returned\":{},\"last_error\":{},\"passed\":{},\"final_name\":{},\"error_message\":{},\"calls\":1,\"resize_or_alternate_name_retry\":false",canonical as usize,length,name_error,passed,json(&final_name),json(&if length==0 && name_error!=0 {io::Error::from_raw_os_error(name_error as i32).to_string()} else {String::new()})));
    if !close(path, canonical, "std-aligned canonicalize handle") {
        return Err(io::Error::other("Canonicalization handle close failed."));
    }
    Ok(passed)
}

fn complete_name(length: u32, capacity: u32) -> bool {
    length > 0 && length < capacity
}

#[cfg(test)]
mod admission_tests {
    use super::complete_name;
    #[test]
    fn zero_and_required_capacity_are_not_complete_names() {
        assert!(!complete_name(0, 512));
        assert!(complete_name(511, 512));
        assert!(!complete_name(512, 512));
        assert!(!complete_name(600, 512));
    }
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    if arguments.len()!=2 || arguments.iter().any(|p|!p.is_absolute() || !p.starts_with(root)) {
        eprintln!("Exactly two absolute project/task-owned paths required.");
        std::process::exit(2);
    }
    for path in arguments {
        match trace(&path) {
            Ok(passed) => event(&path,"trace-complete",&format!("\"std_aligned_canonicalization_succeeded\":{passed},\"denial_retries\":0,\"production_result_substituted\":false")),
            Err(error) => {
                event(&path,"trace-boundary",&format!("\"error\":{},\"raw_os_code\":{}",json(&error.to_string()),error.raw_os_error().map_or("null".to_string(),|n|n.to_string())));
                std::process::exit(1);
            }
        }
    }
}

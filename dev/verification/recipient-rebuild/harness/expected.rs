//! Validation expectations only. This module grants no runtime authority.
use std::path::{Path, PathBuf};

fn expectation() -> serde_json::Value {
    let path = std::env::var_os("KOUPHONIC_PROFILE_EXPECTATION")
        .expect("Set an explicitly reviewed successor expectation; no default credential");
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(value["schema"], 1);
    assert!(value["policy_revision"].as_u64().unwrap() > 1009, "A successor identity is required");
    assert_eq!(value["production_mask"], 31);
    value
}
pub fn revision() -> u32 {
    u32::try_from(expectation()["policy_revision"].as_u64().unwrap()).unwrap()
}
pub fn set_id() -> String {
    expectation()["set_id"].as_str().unwrap().to_owned()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
pub fn manifest() -> kouphonic_ffmpeg_host::Manifest {
    serde_json::from_slice(include_bytes!("source-set.json")).unwrap()
}
pub fn check(runtime: &kouphonic::decoder_provider::OptionalRuntime) {
    let expected = expectation();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    assert_eq!(runtime.production_mask(), 31);
    assert_eq!(runtime.set_id(), expected["set_id"].as_str().unwrap());
    let policy = runtime.header_gain_policy().expect("Ordinary successor header policy required");
    assert_eq!(u64::from(policy.policy_revision.get()), expected["policy_revision"].as_u64().unwrap());
    let graph_hash = kouphonic_ffmpeg_host::hash(include_bytes!("source-set.json")).unwrap();
    assert_eq!(graph_hash, expected["runtime_set_sha256"].as_str().unwrap());
    assert_eq!(hex(&policy.runtime_set_sha256), graph_hash);
    assert_eq!(hex(&policy.decoder_policy_sha256), expected["decoder_policy_sha256"].as_str().unwrap());
    assert_eq!(manifest().set_id, runtime.set_id());
    eprintln!("RECIPIENT_VERSION {}", version());
    let _ = licenses();
}
pub fn loaded(root: &Path) -> serde_json::Value {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let approval = manifest();
    assert_eq!(approval.nodes.len(), 4);
    let mut rows = Vec::new();
    for node in approval.nodes {
        let wide = node.name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!module.is_null());
        let mut buffer = vec![0u16; 32768];
        let count = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        assert!(count > 0 && count < buffer.len());
        let actual = std::fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..count]))).unwrap();
        assert_eq!(actual, std::fs::canonicalize(root.join("native/ffmpeg").join(&node.name)).unwrap());
        let bytes = std::fs::read(&actual).unwrap();
        let hash = kouphonic_ffmpeg_host::hash(&bytes).unwrap();
        assert_eq!(bytes.len() as u64, node.bytes);
        assert!(hash.eq_ignore_ascii_case(&node.sha256));
        rows.push(serde_json::json!({"name":node.name,"path":actual,"bytes":bytes.len(),"sha256":hash}));
    }
    serde_json::json!(rows)
}

/// Observation after the ordinary application gate has admitted and pinned avutil.
pub fn version()->String {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW,GetProcAddress};
    let name="avutil-60.dll".encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let module=unsafe{GetModuleHandleW(name.as_ptr())};assert!(!module.is_null());
    let entry=unsafe{GetProcAddress(module,b"av_version_info\0".as_ptr())}.expect("Version export");
    let get:unsafe extern "C" fn()->*const std::ffi::c_char=unsafe{std::mem::transmute(entry)};
    let value=unsafe{std::ffi::CStr::from_ptr(get())}.to_str().unwrap().to_owned();
    let suffix=std::env::var("KOUPHONIC_RECIPIENT_VERSION_SUFFIX").expect("Explicit observable modification expectation");
    assert!(!suffix.is_empty()&&value.ends_with(&suffix),"Expected recipient library modification, observed {value}");value
}

pub fn licenses()->serde_json::Value {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW,GetProcAddress};
    let mut values=serde_json::Map::new();
    for (dll,name) in [("avutil-60.dll",b"avutil_license\0".as_slice()),("avcodec-62.dll",b"avcodec_license\0".as_slice()),("avformat-62.dll",b"avformat_license\0".as_slice())] {
        let wide=dll.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let module=unsafe{GetModuleHandleW(wide.as_ptr())};assert!(!module.is_null());
        let entry=unsafe{GetProcAddress(module,name.as_ptr())}.expect("Native license export");
        let get:unsafe extern "C" fn()->*const std::ffi::c_char=unsafe{std::mem::transmute(entry)};
        let value=unsafe{std::ffi::CStr::from_ptr(get())}.to_str().unwrap().to_owned();
        assert!(value.starts_with("GPL version 3 only (Kouphonic patched combined work;")&&value.contains("upstream FFmpeg LGPL version 2.1 or later"));
        values.insert(dll.to_owned(),serde_json::Value::String(value));
    }
    serde_json::Value::Object(values)
}

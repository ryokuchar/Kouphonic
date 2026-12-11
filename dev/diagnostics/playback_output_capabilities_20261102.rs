//! GPL-3.0-only. Bounded read-only output queries; never initialize a stream.
mod playback {
    pub use kouphonic::playback::*;
}
#[allow(dead_code, reason = "The diagnostic compiles only the read-only endpoint queries")]
#[path = "../../src/fallible_storage.rs"]
mod fallible_storage;
#[allow(dead_code, reason = "Read-only queries never reach stream initialization")]
#[path = "../../src/platform/output_query.rs"]
mod output_query;
use kouphonic::{
    pcm,
    playback::output_policy::{FormatQuery, HeaderForm, Tuple},
};
use output_query::QueryEndpoint;
fn active_sessions(id: &str) -> Result<u32, String> {
    use windows::{
        Win32::{Media::Audio::*, System::Com::*},
        core::PCWSTR,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| e.to_string())?;
    let _apartment = Apartment;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| e.to_string())?;
    let wide: Vec<_> = id.encode_utf16().chain(Some(0)).collect();
    let device =
        unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.map_err(|e| e.to_string())?;
    let manager: IAudioSessionManager2 =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| e.to_string())?;
    let sessions = unsafe { manager.GetSessionEnumerator() }.map_err(|e| e.to_string())?;
    let count = unsafe { sessions.GetCount() }.map_err(|e| e.to_string())?;
    if !(0..=256).contains(&count) {
        return Err("Session enumeration bound".into());
    }
    let mut active = 0;
    for i in 0..count {
        let session = unsafe { sessions.GetSession(i) }.map_err(|e| e.to_string())?;
        if unsafe { session.GetState() }.map_err(|e| e.to_string())? == AudioSessionStateActive {
            active += 1;
        }
    }
    Ok(active)
}
fn describe(tuple: Tuple) -> serde_json::Value {
    serde_json::json!({"rate":tuple.rate(),"mask":tuple.layout().mask(),"channels":tuple.layout().channels(),"encoding":format!("{:?}",tuple.encoding()),"wire":tuple.wire().as_bytes()})
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 || args[0] != "--query-output-capabilities" {
        return Err(
            "Expected --query-output-capabilities <fresh project-artifact JSON path>".into(),
        );
    }
    let output = std::path::PathBuf::from(&args[1]);
    let artifacts = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join("dev/artifacts")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if output.exists()
        || !output
            .parent()
            .ok_or("Output parent")?
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(artifacts)
    {
        return Err("Fresh existing project-artifact parent required".into());
    }
    let default = QueryEndpoint::open(None, 1)
        .map(|q| q.key().id.clone())
        .map_err(|e| format!("{e:?}"));
    let ids = QueryEndpoint::active_render_endpoints().map_err(|e| format!("{e:?}"))?;
    let found = ids.len();
    let mut endpoints = Vec::new();
    let began = std::time::Instant::now();
    let mut probes = 0usize;
    for id in ids.into_iter().take(8) {
        let active_sessions = active_sessions(&id);
        let mut endpoint = match QueryEndpoint::open(Some(&id), 1) {
            Ok(q) => q,
            Err(error) => {
                endpoints
                    .push(serde_json::json!({"id":id,"query_open_error":format!("{error:?}")}));
                continue;
            }
        };
        let mix = endpoint
            .mix_format()
            .map(|wire| describe(wire.tuple()))
            .map_err(|e| format!("{e:?}"));
        let mut queries = Vec::new();
        let mut complete = true;
        'probe: for rate in [44100, 48000, 96000, 192000] {
            for mask in [4, 3, 0x60f, 0x63f] {
                for encoding in [
                    pcm::Encoding::Pcm16,
                    pcm::Encoding::Pcm24In32,
                    pcm::Encoding::Float32,
                ] {
                    if probes >= 256 || began.elapsed() >= std::time::Duration::from_secs(15) {
                        complete = false;
                        break 'probe;
                    }
                    let tuple = Tuple::new(rate, mask, encoding, HeaderForm::Extensible)
                        .map_err(|e| format!("{e:?}"))?;
                    let support = endpoint
                        .exclusive_support(&tuple.wire())
                        .map(|s| format!("{s:?}"))
                        .map_err(|e| format!("{e:?}"));
                    probes += 1;
                    queries.push(serde_json::json!({"tuple":describe(tuple),"form":"Extensible","result":support}));
                }
            }
        }
        endpoints.push(serde_json::json!({"id":id,"is_default_multimedia":default.as_ref().is_ok_and(|v|v==&id),"shared_mix":mix,"active_sessions":active_sessions,"exclusive_queries":queries,"query_grid_completed":complete,"query_grid_scope":"Extensible only;4 rates x4 layouts x3 encodings. Unsupported applies only to exact queried wire; basic/extensible alternatives and other rates remain unqueried.","exclusive_stream_acquired":false}));
    }
    let report = serde_json::json!({"default_multimedia":default,"active_render_count":found,"endpoint_bound":8,"global_probe_bound":256,"elapsed_budget_seconds":15,"actual_probes":probes,"elapsed_ms":began.elapsed().as_millis(),"endpoints":endpoints,"scope":"Read-only active enumeration, multimedia default observation, GetMixFormat, IsFormatSupported and active session count. No Initialize/Start, stream acquisition, media, endpoint volume/default/policy/driver/service/security change. Query support is provisional; actual acquisition is unverified.","not_exhaustive":true});
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    println!(
        "Read-only output query complete; {found} active render endpoints, {probes} exact support queries; no stream initialized."
    );
    Ok(())
}

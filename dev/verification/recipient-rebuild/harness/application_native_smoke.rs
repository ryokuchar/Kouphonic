//! Selected original Engine/Worker/Facade controls with deterministic output.
//! No physical endpoint or diagnostic numerical authority is present.
pub use kouphonic::{pcm, playback, settings};
use std::{path::Path, sync::{Arc, atomic::Ordering}, time::{Duration, Instant}};
mod expected;
#[path = "support/application_native_output.rs"] mod output;
#[path = "support/application_codecs.rs"] mod codecs;
fn until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "Application owner did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn import(library: &kouphonic::worker::LibraryWorker, path: &Path, track: i64) -> kouphonic::worker::LibrarySource {
    let id = library.try_import_source(kouphonic::worker::SourceKind::File, path).unwrap();
    until(|| {let p = library.import_progress(); p.request_id == id && p.retired});
    assert_eq!(library.import_progress().committed, 1);
    assert_eq!(library.import_progress().errors, 0);
    library.try_source(kouphonic::query::TrackId::new(track).unwrap(), 31).unwrap();
    let mut source = None;
    until(|| {if let Some(kouphonic::worker::LibraryResult::Source{source: s, ..}) = library.try_result() {source = s;} source.is_some()});
    source.unwrap()
}
fn output_close_error() -> Option<playback::typed_transport::Error> { None }
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.as_slice() == ["source-drift-negative"] {
        unsafe { playback::runtime::initialize() };
        let runtime = playback::runtime::get();
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(runtime.production_mask(), 2, "Only the pre-existing AAC fallback survives source drift");
        assert!(runtime.header_gain_policy().is_none());
        let loaded = expected::loaded(std::env::current_exe().unwrap().parent().unwrap());
        println!("{}", serde_json::json!({"source_drift_refused":true,"production_mask":2,"header_policy":null,"loaded_modules":loaded,"audio_endpoint_opened":false}));
        return;
    }
    if args.as_slice()==["admission-negative"] {
        unsafe { playback::runtime::initialize() };
        let runtime=playback::runtime::get();
        assert!(!runtime.available(), "Changed unbound image must be refused");
        assert!(runtime.unavailable_reason().contains("Hash/set mismatch"), "{}", runtime.unavailable_reason());
        println!("{}",serde_json::json!({"tampering_refused_before_decoder":true,"reason":runtime.unavailable_reason(),"physical_output":false}));
        return;
    }
    assert_eq!(args.len(), 2, "Expected codecs <selected-application-manifest>");
    assert_eq!(args[0], "codecs", "No probe-only or alternate mode in this successor");
    let bytes = std::fs::read(&args[1]).unwrap();
    assert_eq!(kouphonic_ffmpeg_host::hash(&bytes).unwrap(), kouphonic_ffmpeg_host::hash(include_bytes!("matrices/RECIPIENT.json")).unwrap());
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap().as_array().unwrap().len(), 1);
    codecs::run();
}

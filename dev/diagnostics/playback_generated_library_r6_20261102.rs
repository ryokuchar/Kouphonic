//! Generated-only native validation preparation through the production importer.
//! No direct SQL, optional-native initialization, UI input or output stream.
use kouphonic::{storage::AppPaths, worker::LibraryWorker};
use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn main() {
    let root = std::env::current_dir().unwrap();
    let stage = root.join(
        "dev/target/playback-generalization-20261102-r1/release-r6-stage-r1/smoke-unlaunched",
    );
    let packet=root.join("dev/artifacts/playback-generalization-20261102-r1/native-acceptance-r1/library-api-preparation-r307");
    assert!(!packet.exists(), "Fresh result required");
    let manifest:serde_json::Value=serde_json::from_slice(&fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/native-acceptance-r1/generated-clips-r306/GENERATED_SOURCES.json")).unwrap()).unwrap();
    let source_root = stage.join("data/validation-generated");
    assert!(source_root.starts_with(stage.join("data/validation-generated")));
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(stage.join("data/settings.json")).unwrap()).unwrap();
    assert_eq!(settings["volume_percent"], 2);
    assert_eq!(settings["eq"]["processing_bypassed"], false);
    let selected: Vec<PathBuf> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["channels"].as_u64().unwrap() <= 8)
        .map(|row| {
            let path = source_root.join(row["name"].as_str().unwrap());
            assert_eq!(
                fs::metadata(&path).unwrap().len(),
                row["bytes"].as_u64().unwrap()
            );
            assert_eq!(
                kouphonic_ffmpeg_host::hash(&fs::read(&path).unwrap()).unwrap(),
                row["sha256"].as_str().unwrap()
            );
            path
        })
        .collect();
    assert_eq!(selected.len(), 5);
    let paths = AppPaths::from_executable(&stage.join("Kouphonic.exe")).unwrap();
    let worker = LibraryWorker::start(paths).unwrap();
    let mut engine = kouphonic::playback::app_engine::start(
        worker.playback_authority(),
        kouphonic::decoder_provider::OptionalRuntime::unavailable(
            "Generated core PCM preparation; optional native codec not used",
        ),
    )
    .unwrap();
    worker
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    fs::create_dir(&packet).unwrap();
    let mut outcomes = Vec::new();
    for path in selected {
        let request = worker.try_import(&path).unwrap();
        let start = Instant::now();
        let outcome = loop {
            let progress = worker.import_progress();
            if progress.request_id == request && progress.finished() {
                break progress;
            }
            if start.elapsed() > Duration::from_secs(30) {
                worker.cancel_import();
                panic!(
                    "Generated import did not reach its original completion; worker Drop retains normal join"
                );
            }
            thread::sleep(Duration::from_millis(10));
        };
        outcomes.push(serde_json::json!({"name":path.file_name().unwrap().to_str().unwrap(),"request":request,
            "status":format!("{:?}",outcome.status),"committed":outcome.committed,"errors":outcome.errors,
            "last_issue":format!("{:?}",outcome.last_issue),"completion_fence":outcome.completion_fence}));
        fs::write(
            packet.join("ROWS.json"),
            serde_json::to_vec_pretty(&outcomes).unwrap(),
        )
        .unwrap();
        assert_eq!(outcome.errors, 0, "Generated source import {path:?}");
        assert_eq!(outcome.committed, 1);
        // Finished progress can precede original scan retirement. Let the next
        // explicit admission distinguish ImportBusy instead of inventing an ACK.
        while !worker.import_progress().retired {
            assert!(start.elapsed() < Duration::from_secs(30));
            thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(engine.join(), "Original serial probe worker must join");
    worker.shutdown().unwrap();
    fs::write(packet.join("RESULT.json"),serde_json::to_vec_pretty(&serde_json::json!({
        "rows":outcomes,"selected_generated_sources":5,"eighteen_role_excluded_from_this_stereo_device_cohort":true,
        "production_LibraryWorker_API":true,"original_app_engine_probe_installed":true,"direct_SQL":false,"original_worker_joined":true,"serial_probe_worker_joined":true,
        "volume_percent":2,"app_or_endpoint_started":false,
        "scope":"Generated-only library fixture setup; actual ordinary Release decode/output is a separate UI/device result"
    })).unwrap()).unwrap();
    println!(
        "Prepared five generated sources through original importer and joined worker; no stream/UI action."
    );
}

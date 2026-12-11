//! Generated-only real Application/import/decoder path, simulated output.
//! This tests empty-source adoption without opening any physical endpoint.
use super::*;

fn empty_float_aifc(path: &std::path::Path) {
    fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
        bytes.extend(id);
        bytes.extend((body.len() as u32).to_be_bytes());
        bytes.extend(body);
        if body.len() % 2 != 0 {
            bytes.push(0);
        }
    }
    let mut bytes = b"FORM\0\0\0\0AIFC".to_vec();
    chunk(&mut bytes, b"FVER", &0xa2805140u32.to_be_bytes());
    let mut comm = 1u16.to_be_bytes().to_vec();
    comm.extend(0u32.to_be_bytes());
    comm.extend(64u16.to_be_bytes());
    comm.extend([0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
    comm.extend(b"fl64");
    comm.extend([0, 0]);
    chunk(&mut bytes, b"COMM", &comm);
    chunk(&mut bytes, b"SSND", &[0; 8]);
    let length = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&length.to_be_bytes());
    fs::write(path, bytes).unwrap();
}

#[test]
fn empty_source_inspection_reports_original_backend_result() {
    for float in [false, true] {
        let sandbox = Sandbox::new(if float {
            "empty-inspect-aifc"
        } else {
            "empty-inspect-wave"
        });
        let file = sandbox
            .paths
            .root()
            .join(if float { "empty.aifc" } else { "empty.wav" });
        if float {
            empty_float_aifc(&file);
        } else {
            wave(&file, "generated empty", 44100, 1, 0);
        }
        let observation = crate::import_source::identify(&file).unwrap();
        match crate::decoder_provider::inspect(observation.clone(), Default::default()) {
            Ok(inspection) => {
                println!(
                    "float={float}: availability={:?}, spec={:?}, technical={:?}",
                    inspection.availability(),
                    inspection.spec(),
                    inspection.technical()
                );
                println!(
                    "float={float}: facts={:?}",
                    inspection.technical().map(|p| {
                        crate::metadata::technical::Facts::from_symphonia(&observation, p)
                    })
                );
            }
            Err(error) => panic!("float={float}: original inspection error: {error:?}"),
        }
        let library = crate::worker::LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let mut engine = crate::playback::app_engine::start(
            library.playback_authority(),
            crate::decoder_provider::OptionalRuntime::unavailable(
                "Generated empty probe; no optional codec",
            ),
        )
        .unwrap();
        let result = engine
            .handle()
            .probe()
            .probe(&observation, &AtomicBool::new(false));
        println!("float={float}: original serial engine probe={result:?}");
        assert!(engine.join(), "Original probe owner must join");
        library.shutdown().unwrap();
        assert!(
            result.is_ok(),
            "float={float}: original serial engine probe={result:?}"
        );
    }
}

#[test]
fn empty_source_application_default_processing_adopts_zero_end_and_joins_original_owners() {
    for float in [false, true] {
        let sandbox = Sandbox::new(if float {
            "empty-f64-aifc"
        } else {
            "empty-i16-wave"
        });
        // Keep actual default ReplayGain/bypass desires. The output service is
        // injected and silent; application() explicitly sets master gain0.
        let file = sandbox
            .paths
            .root()
            .join(if float { "empty.aifc" } else { "empty.wav" });
        if float {
            empty_float_aifc(&file);
        } else {
            wave(&file, "generated empty", 44100, 1, 0);
        }
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &file, 1);
        let id = select(&app, &page, 0);
        drop(page);
        command(&app, || Command::Play);
        let deadline = Instant::now() + Duration::from_secs(10);
        let result = loop {
            if let Some(view) = app.snapshot() {
                let ended = view.playing == Some(id)
                    && view.duration_frames == Some(0)
                    && view.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Ended
                            && p.position_frames == 0
                            && p.played_position_frames == 0
                            && p.worker_completed
                            && p.output_stop_acknowledged
                    });
                if ended || view.state == ApplicationState::Error || Instant::now() >= deadline {
                    break (ended, view);
                }
            }
            if Instant::now() >= deadline {
                break (false, current_view(&app));
            }
            thread::sleep(Duration::from_millis(1));
        };
        // Even a failed diagnostic must retire/join the same original owners.
        finish(app);
        assert!(
            result.0,
            "float={float}: empty source did not settle at its own zero end: {:?}",
            result.1
        );
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
    }
}

//! GPL-3.0-only. Bounded read-only media import into a fresh executable-local DB.
//! No UI, COM, endpoint, playback, system-volume operation or private tag output.
use kouphonic::{
    decoder_provider as provider, import_source,
    playback::{session, typed_transport as transport},
    storage::AppPaths,
    worker::LibraryWorker,
};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

struct Authority;
impl provider::Authority for Authority {
    fn validate(&mut self, _: &transport::worker::Segment) -> provider::Result<()> {
        Ok(()) // Probe-only; the provider still validates its verified source lease.
    }
}
struct Wake {
    tx: mpsc::SyncSender<()>,
    rx: Mutex<mpsc::Receiver<()>>,
}
impl transport::Wake for Wake {
    fn wake(&self) -> transport::Result<()> {
        let _ = self.tx.try_send(());
        Ok(())
    }
}
impl session::Signal for Wake {
    fn wait(&self, ms: u32) -> transport::Result<bool> {
        Ok(self
            .rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(u64::from(ms)))
            .is_ok())
    }
}
fn execute(runtime: Arc<provider::OptionalRuntime>) -> Result<serde_json::Value, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 || args[0] != "--sample-root" {
        return Err(
            "Expected --sample-root with one source directory; selects at most three files".into(),
        );
    }
    let root = PathBuf::from(&args[1]);
    let cancel = AtomicBool::new(false);
    let mut enumeration =
        import_source::Enumerator::new(&root, import_source::EnumerationLimits::default())
            .map_err(|_| "Sample enumeration could not start")?;
    let mut samples = Vec::new();
    while samples.len() < 3 {
        match enumeration.next_supported_with_cancel(&cancel) {
            Some(Ok(source)) => samples.push(source),
            Some(Err(_)) => return Err("Sample enumeration failed".into()),
            None => break,
        }
    }
    drop(enumeration);
    if samples.is_empty() {
        return Err("No representative audio files found".into());
    }
    let paths = AppPaths::from_current_exe().map_err(|_| "Executable paths unavailable")?;
    if paths.data_dir().exists() {
        return Err("Fresh isolated installation required; data already exists".into());
    }
    let library = LibraryWorker::start(paths).map_err(|e| format!("Library startup: {e}"))?;
    let (tx, rx) = mpsc::sync_channel(1);
    let wake = Arc::new(Wake {
        tx,
        rx: Mutex::new(rx),
    });
    let (client, mut server) = session::probe::channel(wake.clone());
    library
        .install_technical_probe(client)
        .map_err(|e| format!("Install probe: {e:?}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_owner = stop.clone();
    let owner_wake = wake.clone();
    let owner = thread::spawn(move || {
        use session::Signal as _;
        let owner = session::source::Owner::new(Authority, runtime);
        while !stop_owner.load(Ordering::Acquire) {
            while server.service(&owner) {}
            let _ = owner_wake.wait(1000);
        }
        server.close();
        assert!(owner.retire_bindings());
    });
    let result = (|| {
        let mut observations = Vec::new();
        for (index, source) in samples.iter().enumerate() {
            let id = loop {
                match library.try_import(&source.path) {
                    Ok(id) => break id,
                    Err(kouphonic::worker::Admission::ImportBusy) => {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => return Err(format!("Import admission: {e:?}")),
                }
            };
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut deadline_exceeded = false;
            let progress = loop {
                while library.try_result().is_some() {}
                let p = library.import_progress();
                if p.request_id == id && p.finished() {
                    break p;
                }
                if Instant::now() >= deadline {
                    library.cancel_import();
                    deadline_exceeded = true;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let after = import_source::identify(&source.path)
                .map_err(|_| "Sample unavailable after import")?;
            observations.push(serde_json::json!({"sample":index+1,"bytes":source.size,
                "identity_size_mtime_unchanged":after==*source,"status":format!("{:?}",progress.status),
                "issue":format!("{:?}",progress.last_issue),"discovered":progress.discovered,
                "parsed":progress.parsed,"committed":progress.committed,"errors":progress.errors,
                "completion_fence":progress.completion_fence,"reconciliation_complete":progress.reconciliation_complete,
                "deadline_exceeded":deadline_exceeded}));
        }
        Ok(serde_json::json!({"samples":observations}))
    })();
    let shutdown = library
        .shutdown()
        .map_err(|e| format!("Library shutdown: {e}"));
    stop.store(true, Ordering::Release);
    let _ = transport::Wake::wake(wake.as_ref());
    owner
        .join()
        .map_err(|_| "Original provider owner panicked")?;
    shutdown?;
    result
}
fn main() {
    // Original serial main, before worker/UI/COM/third-party initialization.
    let runtime = unsafe { provider::OptionalRuntime::initialize_startup() };
    let availability = serde_json::json!({"runtime_available":runtime.available(),
        "production_mask":runtime.production_mask(),"reason":runtime.unavailable_reason()});
    match execute(runtime) {
        Ok(result) => println!(
            "{}",
            serde_json::json!({"runtime":availability,"result":result,
            "original_library_and_provider_joined":true})
        ),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}

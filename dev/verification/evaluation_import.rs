//! Headless verification on a fresh disposable evaluation installation.
use kouphonic::{
    import::ImportStatus,
    ownership::InstallationGuard,
    playback::{app_engine, runtime},
    storage::AppPaths,
    worker::LibraryWorker,
};
use std::{
    error::Error,
    io::{self, Write},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let runtime = runtime::get();
    runtime.check_evaluation_profiles()?;
    let paths = AppPaths::from_current_exe()?;
    let fixture_dir = paths.root().join("evaluation-import-fixtures");
    for name in ["single.wav", "folder/native.flac", "folder/other.wav"] {
        if !fixture_dir.join(name).is_file() {
            return Err(format!("Missing synthetic evaluation fixture: {name}").into());
        }
    }
    let guard = Arc::new(InstallationGuard::acquire(&paths)?);
    match std::fs::symlink_metadata(paths.data_dir()) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => return Err("Evaluation import requires a fresh data directory".into()),
    }
    let library = LibraryWorker::start_owned(paths, guard)?;
    let mut engine = app_engine::start(library.playback_authority(), runtime)?;
    let result = (|| -> Result<(), Box<dyn Error>> {
        library.install_technical_probe(engine.handle().probe())
            .map_err(|error| format!("Could not attach the technical probe: {error:?}"))?;
        for (selection, expected) in [("single.wav", 1), ("folder", 2)] {
            let request = library.try_import(&fixture_dir.join(selection))
                .map_err(|error| format!("Could not queue {selection}: {error:?}"))?;
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let progress = library.import_progress();
                if progress.request_id == request && progress.finished() && progress.completion_fence {
                    if progress.status != ImportStatus::Completed
                        || progress.discovered != expected
                        || progress.committed != expected
                        || progress.errors != 0
                    {
                        return Err(format!("Import of {selection} failed: {progress:?}").into());
                    }
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(format!("Import of {selection} timed out: {progress:?}").into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(())
    })();
    library.request_shutdown();
    let engine_joined = engine.join();
    let library_joined = library.shutdown();
    result?;
    library_joined?;
    if !engine_joined {
        return Err("Original evaluation decoder owner did not retire safely".into());
    }
    writeln!(io::stdout().lock(), "EVALUATION_IMPORT_OK file=1 folder=2")?;
    Ok(())
}

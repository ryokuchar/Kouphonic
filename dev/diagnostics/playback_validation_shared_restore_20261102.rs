//! GPL-3.0-only. Exact owned validation settings restoration; no DB/endpoint.
use kouphonic::{
    ownership::InstallationGuard,
    settings::{self, ConfirmedSave, audio::AudioMode},
    storage::AppPaths,
};
use std::{fs, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().skip(1).collect::<Vec<_>>() != ["--restore-r275-shared"] {
        return Err("Exact validation restoration argument required".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stage = root.join("dev/target/playback-generalization-20261102-r1/release-r5-stage-r1/smoke-unlaunched");
    let expected = root.join("dev/artifacts/playback-generalization-20261102-r1/native-acceptance-r1/physical-r5-restore-r275/preserved-storage/settings.json");
    let paths = AppPaths::from_executable(&stage.join("Kouphonic.exe"))?;
    let installation = InstallationGuard::acquire(&paths)?;
    let witness = fs::read(expected)?;
    if witness.len() != 13_172 || fs::read(paths.settings_path())? != witness {
        return Err("Exact preserved validation settings bytes required; no write attempted".into());
    }
    // Settings admission is independent of library recovery. This operation
    // neither opens SQLite nor alters its refused DB/journal companions.
    let original = settings::load_settings_owned(&paths, &installation)?;
    if original.audio.revision != 3
        || original.audio.config.mode != AudioMode::Exclusive
        || !original.audio.config.force_f64
        || original.volume_percent != 2
    {
        return Err("Exact original validation audio basis required".into());
    }
    let mut candidate = original.clone();
    candidate.audio.config.mode = AudioMode::Shared;
    candidate.audio.config.force_f64 = false;
    candidate.audio = candidate.audio.saved_after(original.audio)?;
    let db = fs::read(paths.database_path())?;
    let journal_path = paths.data_dir().join("library.db-journal");
    let journal = fs::read(&journal_path)?;
    match settings::save_settings_confirmed(&paths, &candidate, &installation) {
        ConfirmedSave::Durable => (),
        ConfirmedSave::Rejected(error) => return Err(format!("Settings restoration rejected: {error}").into()),
        ConfirmedSave::Uncertain(error) => return Err(format!("Settings restoration uncertain; inspect before retry: {error}").into()),
    }
    let actual = settings::load_settings_owned(&paths, &installation)?;
    if actual != candidate
        || fs::read(paths.database_path())? != db
        || fs::read(journal_path)? != journal
    {
        return Err("Restoration readback mismatch; preserve and inspect before retry".into());
    }
    println!("{}", serde_json::json!({
        "status": "durable_readback",
        "audio_revision": actual.audio.revision,
        "mode": actual.audio.config.mode,
        "force_f64": actual.audio.config.force_f64,
        "volume_percent": actual.volume_percent,
        "other_settings_preserved": true,
        "database_and_journal_bytes_unchanged": true,
        "sqlite_opened": false,
        "source_or_endpoint_opened": false,
        "scope": "Exact R275 generated validation installation only; original settings admission/basis/durable save/readback"
    }));
    Ok(())
}

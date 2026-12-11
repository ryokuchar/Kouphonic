use kouphonic::settings::{MAX_SETTINGS_BYTES, Settings, load_settings, save_settings};
use kouphonic::storage::AppPaths;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[test]
fn field_icon_choices_roundtrip_current_settings_and_preserve_unknown_bytes() {
    use kouphonic::library_fields::{FieldIcon, FieldRegistry};
    use kouphonic::settings::MetadataSettings;
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    for (icon, token) in [
        (FieldIcon::Default, "default"),
        (FieldIcon::ArtistSong, "artist_song"),
        (FieldIcon::Album, "album"),
        (FieldIcon::Date, "date"),
        (FieldIcon::ArtistAlbum, "artist_album"),
        (FieldIcon::TrackNumber, "track_number"),
        (FieldIcon::DiscNumber, "disc_number"),
        (FieldIcon::Genre, "genre"),
        (FieldIcon::Composer, "composer"),
        (FieldIcon::CustomTag, "custom_tag"),
        (FieldIcon::AddToPlaylist, "add_to_playlist"),
        (FieldIcon::AllPlaylists, "all_playlists"),
        (FieldIcon::AllSongs, "all_songs"),
        (FieldIcon::CustomPlaylist, "custom_playlist"),
        (FieldIcon::Equalizer, "equalizer"),
    ] {
        assert_eq!(serde_json::to_value(icon).unwrap(), token);
        let mut registry = FieldRegistry::default();
        registry.fields[0].icon = icon;
        settings.metadata = MetadataSettings::from_registry(registry).unwrap();
        save_settings(&fixture.paths, &settings).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), settings);
        let bytes = fs::read(fixture.paths.settings_path()).unwrap();
        save_settings(&fixture.paths, &settings).unwrap();
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    }
    let mut unknown = serde_json::to_value(&settings).unwrap();
    unknown["metadata"]["fields"][0]["icon"] = "future_icon".into();
    let bytes = serde_json::to_vec(&unknown).unwrap();
    fs::write(fixture.paths.settings_path(), &bytes).unwrap();
    assert!(load_settings(&fixture.paths).is_err());
    assert!(save_settings(&fixture.paths, &settings).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn artwork_resolution_strict_admission_preserves_incompatible_bytes_and_roundtrips() {
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let mut settings = Settings::default();
    assert_eq!(settings.presentation.artwork.maximum_edge, 1024);
    let canonical = serde_json::to_value(&settings).unwrap();
    let mut rejected = Vec::new();
    for value in [serde_json::Value::Null, serde_json::json!({}),
        serde_json::json!({"maximum_edge":127}), serde_json::json!({"maximum_edge":1025}),
        serde_json::json!({"maximum_edge":512,"foreign":true})] {
        let mut document = canonical.clone();
        document["presentation"]["artwork"] = value;
        rejected.push(serde_json::to_vec(&document).unwrap());
    }
    let mut missing = canonical.clone();
    missing["presentation"].as_object_mut().unwrap().remove("artwork");
    rejected.push(serde_json::to_vec(&missing).unwrap());
    let mut older = canonical.clone();
    older["schema_version"] = 12.into();
    rejected.push(serde_json::to_vec(&older).unwrap());
    let text = serde_json::to_string(&canonical).unwrap();
    rejected.push(text.replace("\"maximum_edge\":1024", "\"maximum_edge\":1024,\"maximum_edge\":512").into_bytes());
    for bytes in rejected {
        fs::write(fixture.paths.settings_path(), &bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());
        assert!(save_settings(&fixture.paths, &settings).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    }
    fs::remove_file(fixture.paths.settings_path()).unwrap();
    for edge in [128, 512, 1024] {
        settings.presentation.artwork.maximum_edge = edge;
        save_settings(&fixture.paths, &settings).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), settings);
    }
}

#[test]
fn thumbnail_settings_current_schema_requires_explicit_valid_cache_policy_and_preserves_old_bytes() {
    let fixture=Fixture::new();fixture.paths.ensure_directories().unwrap();
    let defaults=Settings::default();assert_eq!(defaults.schema_version,kouphonic::settings::SETTINGS_SCHEMA_VERSION);
    let canonical=serde_json::to_value(&defaults).unwrap();
    let mut older=canonical.clone();older["schema_version"]=11.into();
    let mut missing=canonical.clone();missing["presentation"].as_object_mut().unwrap().remove("thumbnails");
    let mut null=canonical.clone();null["presentation"]["thumbnails"]=serde_json::Value::Null;
    let mut invalid=canonical.clone();invalid["presentation"]["thumbnails"]["maximum_edge"]=257.into();
    for rejected in [older,missing,null,invalid] {
        let bytes=serde_json::to_vec(&rejected).unwrap();fs::write(fixture.paths.settings_path(),&bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());assert!(save_settings(&fixture.paths,&defaults).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(),bytes);
    }
    fs::remove_file(fixture.paths.settings_path()).unwrap();
    let mut configured=defaults;configured.presentation.thumbnails.enabled=false;configured.presentation.thumbnails.maximum_edge=32;
    save_settings(&fixture.paths,&configured).unwrap();assert_eq!(load_settings(&fixture.paths).unwrap(),configured);
}

#[test]
fn semantic_startup_reader_matches_retained_admission_and_preserves_rejected_registry_bytes() {
    use kouphonic::ownership::InstallationGuard;
    use kouphonic::settings::{
        RawSettingsBasis, SettingsCompatibility, load_settings_owned, read_admitted_settings_owned,
    };

    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let installation = InstallationGuard::acquire(&fixture.paths).unwrap();
    let expected = Settings::default();
    let canonical = serde_json::to_value(&expected).unwrap();
    let mut aliases = canonical.clone();
    aliases["metadata"]["fields"][1]["selectors"][0][0]["key"] = "artist".into();
    let mut missing_bypass = canonical.clone();
    missing_bypass["eq"].as_object_mut().unwrap().remove("processing_bypassed");
    for (value, compatibility) in [
        (canonical.clone(), SettingsCompatibility::Canonical),
        (aliases, SettingsCompatibility::Canonical),
        (missing_bypass, SettingsCompatibility::MissingBypassFalse),
    ] {
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(fixture.paths.settings_path(), &bytes).unwrap();
        assert_eq!(load_settings_owned(&fixture.paths, &installation).unwrap(), expected);
        let retained = read_admitted_settings_owned(&fixture.paths, &installation).unwrap();
        assert_eq!(retained.semantic.as_ref(), Some(&expected));
        assert_eq!(retained.compatibility, compatibility);
        match retained.raw_basis {
            RawSettingsBasis::Present(raw) => assert_eq!(raw.as_slice(), bytes),
            RawSettingsBasis::Absent => panic!("existing document must retain its exact bytes"),
        }
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    }

    // These errors require metadata semantic validation, beyond typed JSON shape.
    let mut family = canonical.clone();
    family["metadata"]["family_order"][1] = family["metadata"]["family_order"][0].clone();
    let mut selector = canonical.clone();
    selector["metadata"]["fields"][1]["selectors"][0][0]["key"] = "".into();
    let mut name = canonical.clone();
    name["metadata"]["fields"][1]["name"] = name["metadata"]["fields"][0]["name"].clone();
    let mut role = canonical.clone();
    role["metadata"]["roles"]["artist"] = 999.into();
    let mut revision = canonical.clone();
    revision["metadata"]["extraction_revision"] = 0.into();
    let mut future = canonical;
    future["schema_version"] = (kouphonic::settings::SETTINGS_SCHEMA_VERSION + 1).into();
    for value in [family, selector, name, role, revision, future] {
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(fixture.paths.settings_path(), &bytes).unwrap();
        assert_eq!(load_settings_owned(&fixture.paths, &installation).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(read_admitted_settings_owned(&fixture.paths, &installation).is_err());
        assert!(kouphonic::settings::save_settings_owned(&fixture.paths, &expected, &installation).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    }
}

#[test]
fn information_settings_current_format_refuses_older_or_incomplete_documents_without_rewriting() {
    let fixture=Fixture::new();fixture.paths.ensure_directories().unwrap();
    let current=Settings::default();let canonical=serde_json::to_value(&current).unwrap();
    let mut older=canonical.clone();older["schema_version"]=8.into();
    let mut missing=canonical.clone();missing["metadata"]["roles"].as_object_mut().unwrap().remove("information");
    let mut null=canonical.clone();null["metadata"]["roles"]["information"]=serde_json::Value::Null;
    let mut short=canonical;short["metadata"]["roles"]["information"]["fields"]=serde_json::json!([3]);
    for invalid in [older,missing,null,short] {
        let bytes=serde_json::to_vec(&invalid).unwrap();fs::write(fixture.paths.settings_path(),&bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());assert!(save_settings(&fixture.paths,&current).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(),bytes);
    }
}

#[test]
fn audio_settings_schema_four_roundtrip_invalid_and_incompatible_bytes_preserved() {
    use kouphonic::settings::audio::{AudioMode, ExclusiveRatePolicy, OutputEncoding};
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let mut settings = load_settings(&fixture.paths).unwrap();
    assert_eq!(
        settings.schema_version,
        kouphonic::settings::SETTINGS_SCHEMA_VERSION
    );
    settings.audio.config.mode = AudioMode::Exclusive;
    settings.audio.config.exclusive_rate = ExclusiveRatePolicy::Fixed;
    settings.audio.config.fixed_rate_hz = 88200;
    settings.audio.config.exclusive_encoding = OutputEncoding::Pcm24In32;
    settings.audio.config.force_f64 = true;
    settings.audio.config.include_lfe_in_downmix = true;
    save_settings(&fixture.paths, &settings).unwrap();
    assert_eq!(load_settings(&fixture.paths).unwrap(), settings);
    let mut supported_low_rate = settings.clone();
    supported_low_rate.audio.config.fixed_rate_hz = 7999;
    save_settings(&fixture.paths, &supported_low_rate).unwrap();
    assert_eq!(load_settings(&fixture.paths).unwrap(), supported_low_rate);
    save_settings(&fixture.paths, &settings).unwrap();
    let original = fs::read(fixture.paths.settings_path()).unwrap();
    let mut invalid = settings.clone();
    invalid.audio.config.fixed_rate_hz = 7349;
    assert!(save_settings(&fixture.paths, &invalid).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), original);
    let current: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let mut cases = Vec::new();
    for version in [0, 1, 2, 3, 4, 5, 6, 99] {
        let mut value = current.clone();
        value["schema_version"] = version.into();
        cases.push(value);
    }
    let mut missing = current.clone();
    missing.as_object_mut().unwrap().remove("audio");
    cases.push(missing);
    let mut field = current.clone();
    field["audio"]["config"]
        .as_object_mut()
        .unwrap()
        .remove("force_f64");
    cases.push(field);
    for rate in [
        serde_json::json!(7349),
        serde_json::json!(384001),
        serde_json::json!(48000.5),
        serde_json::json!("48000"),
    ] {
        let mut value = current.clone();
        value["audio"]["config"]["fixed_rate_hz"] = rate;
        cases.push(value);
    }
    let mut zero = current.clone();
    zero["audio"]["revision"] = 0.into();
    cases.push(zero);
    let mut unknown = current.clone();
    unknown["audio"]["config"]["exclusive_encoding"] = "fallback".into();
    cases.push(unknown);
    let mut extra = current.clone();
    extra["audio"]["config"]["extra"] = true.into();
    cases.push(extra);
    for value in cases {
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(fixture.paths.settings_path(), &bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());
        assert!(save_settings(&fixture.paths, &settings).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    }
}

#[test]
fn metadata_settings_current_only_roundtrip_and_rejected_original_preservation() {
    use kouphonic::settings::metadata::{ArtistSelector, NativeFamily};
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let mut settings = Settings {
        volume_percent: 37,
        ..Settings::default()
    };
    settings.presentation.fonts.regular = 40;
    settings.presentation.sidebar_expanded = true;
    settings.metadata.artist = vec![
        ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TP1".into(),
            description: None,
        },
        ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TXXX".into(),
            description: Some("Artist: 演奏者".into()),
        },
    ];
    save_settings(&fixture.paths, &settings).unwrap();
    let loaded = load_settings(&fixture.paths).unwrap();
    assert_eq!(loaded.metadata.artist[0].key, "TPE1");
    assert_eq!(
        loaded.metadata.artist[1].description.as_deref(),
        Some("Artist: 演奏者")
    );
    assert_eq!(loaded.volume_percent, 37);
    assert_eq!(loaded.presentation, settings.presentation);
    let original = fs::read(fixture.paths.settings_path()).unwrap();
    let mut invalid = loaded.clone();
    invalid.metadata.artist.push(ArtistSelector {
        family: NativeFamily::Id3v2,
        key: "TP1".into(),
        description: None,
    });
    assert!(save_settings(&fixture.paths, &invalid).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), original);
    let mut old: serde_json::Value = serde_json::from_slice(&original).unwrap();
    old["schema_version"] = 2.into();
    old.as_object_mut().unwrap().remove("metadata");
    let old = serde_json::to_vec(&old).unwrap();
    fs::write(fixture.paths.settings_path(), &old).unwrap();
    assert!(load_settings(&fixture.paths).is_err());
    assert!(save_settings(&fixture.paths, &loaded).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), old);
}

#[test]
fn motion_choice_defaults_round_trips_and_rejects_invalid_without_replacing() {
    use kouphonic::settings::MotionSpeed;
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    save_settings(&fixture.paths, &Settings::default()).unwrap();
    assert_eq!(
        load_settings(&fixture.paths).unwrap().motion_speed,
        MotionSpeed::Normal
    );
    for speed in [
        MotionSpeed::Normal,
        MotionSpeed::Fast,
        MotionSpeed::VeryFast,
        MotionSpeed::Disabled,
    ] {
        let value = Settings {
            motion_speed: speed,
            ..Settings::default()
        };
        save_settings(&fixture.paths, &value).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), value);
    }
    let invalid = br#"{"schema_version":1,"volume_percent":0,"motion_speed":"unbounded"}"#;
    fs::write(fixture.paths.settings_path(), invalid).unwrap();
    assert!(load_settings(&fixture.paths).is_err());
    assert!(save_settings(&fixture.paths, &Settings::default()).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), invalid);
}

struct Fixture {
    root: PathBuf,
    paths: AppPaths,
}
impl Fixture {
    fn new() -> Self {
        // Fixtures are beneath the test executable, never global/system temp.
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "storage-test-{}-{} 音楽",
                std::process::id(),
                TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let executable = root.join("Kouphonic.exe");
        fs::write(&executable, b"fixture").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        Self { root, paths }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = fs::canonicalize(&self.root).unwrap();
        let parent = fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
        assert!(root.starts_with(&parent) && root != parent);
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn executable_root_and_unicode_relocation_are_cwd_independent() {
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    assert_eq!(
        fixture.paths.root(),
        fs::canonicalize(&fixture.root).unwrap()
    );
    assert!(fixture.paths.root() != std::env::current_dir().unwrap());
    assert_eq!(
        fixture.paths.settings_path(),
        fixture.paths.root().join("data/settings.json")
    );
    assert_eq!(
        fixture.paths.database_path(),
        fixture.paths.root().join("data/library.db")
    );
    for path in [
        fixture.paths.cache_dir(),
        fixture.paths.logs_dir(),
        fixture.paths.temp_dir(),
        fixture.paths.sqlite_temp_dir(),
    ] {
        assert!(path.is_dir());
        assert!(path.starts_with(fixture.paths.root()));
    }
    let settings = Settings {
        schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
        volume_percent: 37,
        ..Settings::default()
    };
    save_settings(&fixture.paths, &settings).unwrap();
    let relocated = fixture.root.join("移動した portable folder");
    fs::create_dir(&relocated).unwrap();
    fs::copy(
        fixture.root.join("Kouphonic.exe"),
        relocated.join("Kouphonic.exe"),
    )
    .unwrap();
    fs::create_dir(relocated.join("data")).unwrap();
    fs::copy(
        fixture.paths.settings_path(),
        relocated.join("data/settings.json"),
    )
    .unwrap();
    let moved_paths = AppPaths::from_executable(&relocated.join("Kouphonic.exe")).unwrap();
    assert_eq!(load_settings(&moved_paths).unwrap(), settings);
    assert_eq!(moved_paths.root(), fs::canonicalize(relocated).unwrap());
    assert_eq!(
        AppPaths::from_executable(Path::new("Kouphonic.exe"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn storage_rejects_escape_and_occupied_directories_without_fallback() {
    let fixture = Fixture::new();
    assert!(
        fixture
            .paths
            .validate_data_path(&fixture.root.join("outside.db"))
            .is_err()
    );
    assert!(
        fixture
            .paths
            .validate_data_path(&fixture.paths.data_dir().join("../outside.db"))
            .is_err()
    );
    fs::write(
        fixture.paths.data_dir(),
        b"preserve this occupied directory",
    )
    .unwrap();
    assert!(fixture.paths.ensure_directories().is_err());
    assert_eq!(
        fs::read(fixture.paths.data_dir()).unwrap(),
        b"preserve this occupied directory"
    );
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 2);
}

#[test]
fn absent_settings_defaults_without_writing_and_atomic_roundtrip_succeeds() {
    let fixture = Fixture::new();
    assert_eq!(load_settings(&fixture.paths).unwrap(), Settings::default());
    assert!(!fixture.paths.data_dir().exists());
    save_settings(&fixture.paths, &Settings::default()).unwrap();
    assert!(fixture.paths.settings_path().is_file());
    for volume_percent in [0, 100, 45] {
        let settings = Settings {
            schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
            volume_percent,
            ..Settings::default()
        };
        save_settings(&fixture.paths, &settings).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), settings);
    }
    assert_eq!(
        fs::read_dir(fixture.paths.data_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count(),
        0
    );
}

#[test]
fn unchanged_current_settings_preserve_bytes_and_every_persisted_field_is_compared() {
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let legacy = serde_json::to_vec_pretty(&Settings::default()).unwrap();
    fs::write(fixture.paths.settings_path(), &legacy).unwrap();
    save_settings(&fixture.paths, &Settings::default()).unwrap();
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), legacy);
    let base = Settings::default();
    let mut changes = Vec::new();
    let mut changed = base.clone();
    changed.volume_percent += 1;
    changes.push(changed);
    for field in 0..3 {
        let mut changed = base.clone();
        match field {
            0 => changed.window.width += 1,
            1 => changed.window.height += 1,
            _ => changed.window.maximized = true,
        }
        changes.push(changed);
    }
    for column in 0..4 {
        let mut changed = base.clone();
        changed.columns[column] += 1;
        changes.push(changed);
    }
    let mut changed = base;
    changed.motion_speed = kouphonic::settings::MotionSpeed::Fast;
    changes.push(changed);
    for value in changes {
        fs::write(fixture.paths.settings_path(), &legacy).unwrap();
        save_settings(&fixture.paths, &value).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), value);
        assert_ne!(fs::read(fixture.paths.settings_path()).unwrap(), legacy);
    }
}

#[test]
fn unchanged_settings_still_reject_occupied_app_directories() {
    for directory in ["cache", "logs", "tmp/sqlite"] {
        let fixture = Fixture::new();
        save_settings(&fixture.paths, &Settings::default()).unwrap();
        let old = fs::read(fixture.paths.settings_path()).unwrap();
        let occupied = fixture.paths.data_dir().join(directory);
        fs::remove_dir(&occupied).unwrap();
        fs::write(&occupied, b"occupied app directory").unwrap();
        assert!(save_settings(&fixture.paths, &Settings::default()).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), old);
        assert_eq!(fs::read(&occupied).unwrap(), b"occupied app directory");
    }
}

#[cfg(windows)]
#[test]
fn unreadable_settings_are_not_treated_as_absent_or_unchanged() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    save_settings(&fixture.paths, &Settings::default()).unwrap();
    let old = fs::read(fixture.paths.settings_path()).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.paths.settings_path())
        .unwrap();
    let result = save_settings(&fixture.paths, &Settings::default());
    drop(held);
    assert_eq!(
        result.unwrap_err().raw_os_error(),
        Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32)
    );
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), old);
}

#[test]
fn invalid_settings_are_bounded_visible_and_preserved() {
    let fixture = Fixture::new();
    fixture.paths.ensure_directories().unwrap();
    let cases: &[&[u8]] = &[
        b"not JSON",
        b"{\"schema_version\":2,\"volume_percent\":50}",
        b"{\"schema_version\":1,\"volume_percent\":101}",
        b"{\"schema_version\":1,\"volume_percent\":-1}",
        b"{\"schema_version\":1,\"volume_percent\":50,\"unexpected\":true}",
        b"{\"volume_percent\":50}",
    ];
    for bytes in cases {
        fs::write(fixture.paths.settings_path(), bytes).unwrap();
        assert_eq!(
            load_settings(&fixture.paths).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), *bytes);
        assert!(save_settings(&fixture.paths, &Settings::default()).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), *bytes);
    }
    let oversized = vec![b' '; MAX_SETTINGS_BYTES + 1];
    fs::write(fixture.paths.settings_path(), &oversized).unwrap();
    assert!(
        load_settings(&fixture.paths)
            .unwrap_err()
            .to_string()
            .contains("byte limit")
    );
    for settings in [
        Settings {
            schema_version: 99,
            volume_percent: 50,
            ..Settings::default()
        },
        Settings {
            schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
            volume_percent: 101,
            ..Settings::default()
        },
    ] {
        assert!(save_settings(&fixture.paths, &settings).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), oversized);
    }
}

#[test]
fn independent_process_with_other_cwd_uses_executable_root() {
    let fixture = Fixture::new();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "cwd_child", "--ignored"])
        .env(
            "KOUPHONIC_STORAGE_TEST_EXE",
            fixture.root.join("Kouphonic.exe"),
        )
        .current_dir(fixture.paths.root())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
}

#[test]
#[ignore = "Invoked by independent_process_with_other_cwd_uses_executable_root"]
fn cwd_child() {
    let executable = PathBuf::from(std::env::var_os("KOUPHONIC_STORAGE_TEST_EXE").unwrap());
    let paths = AppPaths::from_executable(&executable).unwrap();
    paths.ensure_directories().unwrap();
    save_settings(
        &paths,
        &Settings {
            schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
            volume_percent: 19,
            ..Settings::default()
        },
    )
    .unwrap();
    assert_eq!(
        paths.root(),
        fs::canonicalize(executable.parent().unwrap()).unwrap()
    );
    let actual = AppPaths::from_current_exe().unwrap();
    assert_eq!(
        actual.root(),
        fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap()
    );
    assert_ne!(actual.root(), paths.root());
}

#[cfg(windows)]
#[test]
fn preexisting_junction_cannot_redirect_app_storage() {
    let fixture = Fixture::new();
    let external = fixture.root.join("outside-data");
    fs::create_dir(&external).unwrap();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:KOUPHONIC_TEST_LINK -Target $env:KOUPHONIC_TEST_TARGET -ErrorAction Stop | Out-Null"])
        .env("KOUPHONIC_TEST_LINK", fixture.paths.data_dir())
        .env("KOUPHONIC_TEST_TARGET", &external)
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let directory_result = fixture.paths.ensure_directories();
    let settings_result = save_settings(&fixture.paths, &Settings::default());
    let external_count = fs::read_dir(&external).unwrap().count();
    // Remove the junction itself before fixture cleanup, never recurse through it.
    fs::remove_dir(fixture.paths.data_dir()).unwrap();
    assert_eq!(
        directory_result.unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        settings_result.unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(external_count, 0);
    fixture.paths.ensure_directories().unwrap();
    save_settings(&fixture.paths, &Settings::default()).unwrap();
    let settings_before = fs::read(fixture.paths.settings_path()).unwrap();
    fs::remove_dir(fixture.paths.sqlite_temp_dir()).unwrap();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:KOUPHONIC_TEST_LINK -Target $env:KOUPHONIC_TEST_TARGET -ErrorAction Stop | Out-Null"])
        .env("KOUPHONIC_TEST_LINK", fixture.paths.sqlite_temp_dir())
        .env("KOUPHONIC_TEST_TARGET", &external)
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result = fixture.paths.ensure_directories();
    let unchanged = save_settings(&fixture.paths, &Settings::default());
    fs::remove_dir(fixture.paths.sqlite_temp_dir()).unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        unchanged.unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        fs::read(fixture.paths.settings_path()).unwrap(),
        settings_before
    );
    assert_eq!(fs::read_dir(&external).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn readonly_settings_file_rejects_replace_preserving_original() {
    let fixture = Fixture::new();
    let original = Settings {
        schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
        volume_percent: 33,
        ..Settings::default()
    };
    save_settings(&fixture.paths, &original).unwrap();
    let old_bytes = fs::read(fixture.paths.settings_path()).unwrap();
    let original_permissions = fs::metadata(fixture.paths.settings_path())
        .unwrap()
        .permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(fixture.paths.settings_path(), permissions).unwrap();
    let unchanged = save_settings(&fixture.paths, &original);
    let result = save_settings(
        &fixture.paths,
        &Settings {
            schema_version: kouphonic::settings::SETTINGS_SCHEMA_VERSION,
            volume_percent: 88,
            ..Settings::default()
        },
    );
    let observed = fs::read(fixture.paths.settings_path()).unwrap();
    fs::set_permissions(fixture.paths.settings_path(), original_permissions).unwrap();
    unchanged.unwrap();
    assert!(result.is_err());
    assert_eq!(observed, old_bytes);
    assert_eq!(load_settings(&fixture.paths).unwrap(), original);
    assert!(
        !fs::read_dir(fixture.paths.data_dir())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
    );
}
#[test]
fn workspace_settings_unsupported_old_format_is_preserved() {
    let f = Fixture::new();
    f.paths.ensure_directories().unwrap();
    let old = br#"{"schema_version":1,"volume_percent":17}"#;
    fs::write(f.paths.settings_path(), old).unwrap();
    assert!(load_settings(&f.paths).is_err());
    assert!(save_settings(&f.paths, &Settings::default()).is_err());
    assert_eq!(fs::read(f.paths.settings_path()).unwrap(), old);
}
#[test]
fn invalid_column_settings_preserve_original_and_do_not_hide_gain_errors() {
    let f = Fixture::new();
    f.paths.ensure_directories().unwrap();
    for bytes in [
        br#"{"schema_version":1,"volume_percent":17,"columns":[0,220,240,120]}"#.as_slice(),
        br#"{"schema_version":1,"volume_percent":101}"#.as_slice(),
    ] {
        fs::write(f.paths.settings_path(), bytes).unwrap();
        assert!(load_settings(&f.paths).is_err());
        assert!(save_settings(&f.paths, &Settings::default()).is_err());
        assert_eq!(fs::read(f.paths.settings_path()).unwrap(), bytes);
    }
}

#[test]
fn workspace_settings_current_presentation_roundtrip_preserves_every_category_and_cut() {
    use kouphonic::settings::{FontSettings, PresentationSettings, WorkspaceSettings};
    let fixture = Fixture::new();
    let mut value = Settings {
        presentation: PresentationSettings {
            color_theme: kouphonic::settings::ColorTheme::Dark,
            search_fields: vec![kouphonic::library_fields::FieldId::ARTIST, kouphonic::library_fields::FieldId::GENRE].try_into().unwrap(),
            artwork: Default::default(),
            thumbnails:Default::default(),
            close_behavior: kouphonic::settings::WindowCloseBehavior::Tray,
            sidebar_expanded: true,
            fonts: FontSettings {
                large: 21,
                regular: 15,
                sidebar: 16,
                current_lyric: 31,
                other_lyrics: 22,
            },
            workspace: WorkspaceSettings {
                landscape_aspect: 1.2,
                landscape_width: 1100,
                wide_aspect: 2.0,
                wide_width: 1500,
                ratios: [
                    0.62, 0.42, 0.52, 0.32, 0.68, 0.58, 0.37, 0.32, 0.67, 0.63, 0.32, 0.62, 0.78,
                ],
                expanded_right_ratio: None,
            },
        },
        ..Settings::default()
    };
    save_settings(&fixture.paths, &value).unwrap();
    assert_eq!(load_settings(&fixture.paths).unwrap(), value);
    let previous: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.paths.settings_path()).unwrap()).unwrap();
    assert!(previous["presentation"]["workspace"].get("expanded_right_ratio").is_none());
    assert!(value.presentation.workspace.set_ratio(9, 0.72));
    assert_eq!(value.presentation.workspace.expanded_right_ratio, Some(0.63));
    save_settings(&fixture.paths, &value).unwrap();
    assert_eq!(load_settings(&fixture.paths).unwrap(), value);
    let bytes = fs::read(fixture.paths.settings_path()).unwrap();
    save_settings(&fixture.paths, &value).unwrap();
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn color_theme_defaults_when_omitted_and_preserves_invalid_settings() {
    use kouphonic::settings::ColorTheme;
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    save_settings(&fixture.paths, &settings).unwrap();
    let default_bytes = fs::read(fixture.paths.settings_path()).unwrap();
    let canonical: serde_json::Value = serde_json::from_slice(&default_bytes).unwrap();
    assert!(canonical["presentation"].get("color_theme").is_none());
    assert_eq!(load_settings(&fixture.paths).unwrap().presentation.color_theme, ColorTheme::System);

    for theme in [ColorTheme::Light, ColorTheme::Dark, ColorTheme::System] {
        settings.presentation.color_theme = theme;
        save_settings(&fixture.paths, &settings).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap(), settings);
    }
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), default_bytes);

    let mut invalid = canonical;
    invalid["presentation"]["color_theme"] = "unknown_theme".into();
    let bytes = serde_json::to_vec(&invalid).unwrap();
    fs::write(fixture.paths.settings_path(), &bytes).unwrap();
    assert!(load_settings(&fixture.paths).is_err());
    assert!(save_settings(&fixture.paths, &settings).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn close_behavior_current_only_roundtrip_and_rejected_bytes_are_preserved() {
    use kouphonic::settings::WindowCloseBehavior;
    let fixture=Fixture::new();
    assert_eq!(load_settings(&fixture.paths).unwrap().presentation.close_behavior,WindowCloseBehavior::Tray);
    for behavior in [WindowCloseBehavior::Exit,WindowCloseBehavior::Tray] {
        let mut value=Settings::default();value.presentation.close_behavior=behavior;
        save_settings(&fixture.paths,&value).unwrap();
        assert_eq!(load_settings(&fixture.paths).unwrap().presentation.close_behavior,behavior);
    }
    let canonical=serde_json::to_value(Settings::default()).unwrap();
    let mut cases=Vec::new();
    let mut missing=canonical.clone();missing["presentation"].as_object_mut().unwrap().remove("close_behavior");cases.push(serde_json::to_vec(&missing).unwrap());
    for bad in [serde_json::Value::Null,serde_json::json!(false),serde_json::json!("hide"),serde_json::json!(0)] {
        let mut value=canonical.clone();value["presentation"]["close_behavior"]=bad;cases.push(serde_json::to_vec(&value).unwrap());
    }
    let mut previous=canonical.clone();previous["schema_version"]=serde_json::json!(9);cases.push(serde_json::to_vec(&previous).unwrap());
    let duplicate=serde_json::to_string(&canonical).unwrap().replace("\"close_behavior\":\"tray\"","\"close_behavior\":\"tray\",\"close_behavior\":\"exit\"");
    cases.push(duplicate.into_bytes());
    for bytes in cases {
        fs::write(fixture.paths.settings_path(),&bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());
        assert!(save_settings(&fixture.paths,&Settings::default()).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(),bytes);
    }
}

#[test]
fn split_settings_current_rejects_old_missing_null_and_title_on_preserving_bytes() {
    let fixture=Fixture::new();fixture.paths.ensure_directories().unwrap();
    let settings=Settings::default();let current=serde_json::to_value(&settings).unwrap();
    let mut old=current.clone();old["schema_version"]=10.into();
    let mut missing=current.clone();missing["metadata"].as_object_mut().unwrap().remove("delimiters");
    let mut field=current.clone();field["metadata"]["fields"][1].as_object_mut().unwrap().remove("split_values");
    let mut null=current.clone();null["metadata"]["delimiters"]=serde_json::Value::Null;
    let mut title=current.clone();title["metadata"]["fields"][0]["split_values"]=true.into();
    let mut duplicate=current.clone();duplicate["metadata"]["delimiters"]=serde_json::json!([";",";"]);
    for value in [old,missing,field,null,title,duplicate] {
        let bytes=serde_json::to_vec(&value).unwrap();fs::write(fixture.paths.settings_path(),&bytes).unwrap();
        assert!(load_settings(&fixture.paths).is_err());assert!(save_settings(&fixture.paths,&settings).is_err());
        assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(),bytes);
    }
}


#[test]
fn fresh_defaults_preserve_explicit_current_values_and_refuse_older_settings() {
    use kouphonic::eq_contract::{EqDocument, OperationToken, PreampDb, ProfileAction, ProfileOperation};
    use kouphonic::settings::MetadataSettings;
    let fixture = Fixture::new();
    let defaults = load_settings(&fixture.paths).unwrap();
    assert_eq!(defaults.volume_percent, 60);
    assert_eq!(defaults.presentation.fonts, kouphonic::settings::FontSettings {
        large: 20,
        regular: 14,
        sidebar: 14,
        current_lyric: 22,
        other_lyrics: 18,
    });
    assert_eq!(defaults.lyrics, kouphonic::settings::LyricPreferences {
        active_opacity: 100,
        inactive_opacity: 70,
        follow_inactivity_seconds: 5,
    });
    assert_eq!(defaults.metadata.registry.delimiters.as_deref().unwrap(), [";", ",", "ft."]);
    defaults.eq.validate().unwrap();
    let flat = defaults.eq.active_profile().unwrap();
    assert_eq!(flat.name.as_str(), "Flat");
    assert!(!flat.enabled && flat.points.as_slice().is_empty());
    assert_eq!(flat.preamp_without_db.get(), -10.0);
    assert_eq!(flat.preamp_applied_db.get(), 0.0);
    let profiles = defaults.eq.profiles.as_slice();
    assert_eq!(
        profiles.iter().map(|profile| profile.name.as_str()).collect::<Vec<_>>(),
        ["Flat", "Bass Boost", "Bass Cut", "Vocal Presence", "Warm", "Treble Boost"]
    );
    for preset in &profiles[1..] {
        assert!(preset.enabled);
        assert!(preset.points.as_slice().iter().any(|point| point.gain_db.get() != 0.0));
    }
    let created = defaults.eq.apply_action(&ProfileAction::New).unwrap();
    let profile = created.active_profile().unwrap().id;
    created.apply_action(&ProfileAction::AddPoint { profile }).unwrap();

    let mut saved = defaults.clone();
    saved.eq = EqDocument::default();
    saved.volume_percent = 20;
    saved.presentation.fonts.current_lyric = 29;
    saved.presentation.fonts.other_lyrics = 20;
    saved.lyrics.inactive_opacity = 62;
    let mut registry = saved.metadata.registry.clone();
    registry.delimiters = Some(vec![" / ".into()]);
    saved.metadata = MetadataSettings::from_registry(registry).unwrap();
    let mut profiles = saved.eq.profiles.as_slice().to_vec();
    profiles[0].preamp_without_db = PreampDb::new(-3.0).unwrap();
    saved.eq.profiles = kouphonic::eq_contract::BoundedVec::new(profiles).unwrap();
    save_settings(&fixture.paths, &saved).unwrap();
    let bytes = fs::read(fixture.paths.settings_path()).unwrap();
    let loaded = load_settings(&fixture.paths).unwrap();
    assert_eq!(loaded, saved);
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
    let created = loaded.eq.apply_operation(&ProfileOperation {
        token: OperationToken::new(1).unwrap(),
        base_document_revision: loaded.eq.revision,
        action: ProfileAction::New,
    }).unwrap();
    assert_eq!(created.profiles.as_slice()[0], saved.eq.profiles.as_slice()[0]);
    assert_eq!(created.active_profile().unwrap().preamp_without_db.get(), -10.0);
    assert_eq!(created.active_profile().unwrap().preamp_applied_db.get(), 0.0);
    let mut older = serde_json::to_value(&saved).unwrap();
    older["schema_version"] = 12.into();
    let bytes = serde_json::to_vec(&older).unwrap();
    fs::write(fixture.paths.settings_path(), &bytes).unwrap();
    assert!(load_settings(&fixture.paths).is_err());
    assert!(save_settings(&fixture.paths, &defaults).is_err());
    assert_eq!(fs::read(fixture.paths.settings_path()).unwrap(), bytes);
}

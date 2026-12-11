//! GPL-3.0-only. Ordered popup editing, real durable writer and restart fixtures.
use super::super::*;
use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
fn settings_ux_priority_syntax_roundtrips_global_order_and_exact_native_values() {
    let mut settings = MetadataSettings::default();
    settings.artist = vec![
        ArtistSelector {
            family: NativeFamily::RiffInfo,
            key: "IART".into(),
            description: None,
        },
        ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TXXX".into(),
            description: Some("  Artist: 演奏者\r\n\"quoted\" \\n \\path  ".into()),
        },
        ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TPE1".into(),
            description: None,
        },
        ArtistSelector {
            family: NativeFamily::Vorbis,
            key: " ARTIST:NAME ".into(),
            description: None,
        },
    ];
    let text = priority::format(&settings);
    assert_eq!(text.lines().count(), 4);
    assert_eq!(priority::parse(&text, settings.revision).unwrap(), settings);
    assert_eq!(
        priority::parse(
            &(text.replace('\n', "\r\n") + "\r\n\r\n"),
            settings.revision
        )
        .unwrap(),
        settings
    );
    let plain = priority::parse(
        "ID3v2:TXXX:  Artist: 演奏者  \nRIFF INFO:IART\nVorbis:ALBUM ARTIST",
        1,
    )
    .unwrap();
    assert_eq!(
        plain.artist[0].description.as_deref(),
        Some("  Artist: 演奏者  ")
    );
    assert_eq!(plain.artist[1].family, NativeFamily::RiffInfo);
    assert_eq!(plain.artist[2].key, "ALBUM ARTIST");
}
#[test]
fn settings_ux_priority_validates_blank_aliases_native_limits_and_full_32_escaped_rows() {
    assert!(priority::parse("\r\n \n", 1).unwrap().artist.is_empty());
    for invalid in [
        "ID3v2:artist",
        "ID3v2:TXXX",
        "ID3v2:TXXX:",
        "ID3v2:TPE1:extra",
        "ID3v2:TIPL",
        "RIFF INFO:Artist",
        "Vorbis:LYRICS",
        "Vorbis:artist\nVorbis:ARTIST",
        "ID3v2:TP1\nID3v2:TPE1",
        "MP4:artist",
        "ID3v2:TPE1\nVorbis:ARTIST\nID3v2:TXXX:another",
    ] {
        assert!(priority::parse(invalid, 1).is_err(), "{invalid}");
    }
    let mut settings = MetadataSettings {
        revision: 1,
        artist: Vec::new(),
        ..MetadataSettings::default()
    };
    for i in 0..16 {
        settings.artist.push(ArtistSelector {
            family: NativeFamily::Id3v2,
            key: "TXXX".into(),
            description: Some(format!("{i:02}{}", "\u{0001}".repeat(126))),
        });
    }
    let full_id3 = priority::format(&settings);
    assert!(priority::parse(&(full_id3 + "\nID3v2:TPE1"), 1).is_err());
    for i in 0..16 {
        settings.artist.push(ArtistSelector {
            family: NativeFamily::Vorbis,
            key: format!(" ARTIST {i:02} "),
            description: None,
        });
    }
    let text = priority::format(&settings);
    assert!(text.len() <= priority::MAX_TEXT_BYTES);
    assert_eq!(priority::parse(&text, 1).unwrap(), settings);
    assert!(priority::parse(&(text + "\nVorbis:ARTIST"), 1).is_err());
    assert!(priority::parse(&format!("ID3v2:TXXX:{}", "x".repeat(129)), 1).is_err());
    assert!(priority::parse(&"x".repeat(priority::MAX_TEXT_BYTES + 1), 1).is_err());
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn snapshot(app: &Application) -> ApplicationSnapshot {
    let mut value = None;
    wait(|| {
        value = app.snapshot();
        value.is_some()
    });
    value.unwrap()
}
fn fixture(name: &str) -> (std::path::PathBuf, kouphonic::storage::AppPaths) {
    let root = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            "settings-ux-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Kouphonic.exe"), b"disposable headless fixture").unwrap();
    let paths = kouphonic::storage::AppPaths::from_executable(&root.join("Kouphonic.exe")).unwrap();
    (root, paths)
}
fn cleanup(root: std::path::PathBuf) {
    let root = fs::canonicalize(root).unwrap();
    assert!(root.starts_with(
        fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap()
    ));
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("settings-ux-")
    );
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn settings_ux_priority_popup_cancel_invalid_pending_ack_empty_and_restart() {
    let view = super::super::tests::isolated_component();
    view.set_ready(true);
    view.set_section(2);
    let (root, paths) = fixture("popup");
    let app = Rc::new(Application::start_at(paths.clone()).unwrap());
    wait(|| {
        app.snapshot()
            .is_some_and(|s| s.state == kouphonic::application::ApplicationState::Ready)
    });
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let editor = register(&view, &app, &state);
    present(&view, &snapshot(&app), &editor, &app);
    let original = editor.borrow().draft.clone();
    view.set_audio_rate("unrelated draft".into());
    for _ in 0..3 {
        view.invoke_metadata_open();
        assert!(view.get_metadata_dialog_open());
        view.invoke_metadata_text_edited("ID3v2:artist".into());
        assert!(!view.get_metadata_dialog_error().is_empty());
        view.invoke_metadata_commit();
        assert!(editor.borrow().submitted.is_none());
        assert_eq!(editor.borrow().draft, original);
        view.invoke_metadata_dialog_cancel();
        assert!(!view.get_metadata_dialog_open());
        assert_eq!(editor.borrow().draft, original);
    }
    view.invoke_metadata_open();
    let text = "RIFF INFO:IART\nID3v2:TXXX:\"  Artist: 演奏者  \"\nVorbis:ALBUM ARTIST";
    view.invoke_metadata_text_edited(text.into());
    assert!(view.get_metadata_dialog_error().is_empty());
    view.invoke_metadata_commit();
    let submitted = editor.borrow().submitted.unwrap();
    assert!(view.get_metadata_saving());
    view.invoke_metadata_commit();
    view.invoke_metadata_dialog_cancel();
    assert_eq!(editor.borrow().submitted, Some(submitted));
    assert!(view.get_metadata_dialog_open());
    // Observe the real terminal owner state without projecting it. Deliver an
    // explicitly wrong request first, including its changed saved Arc, then the
    // matching ACK. This is deterministic even when the writer is very fast.
    wait(|| {
        app.snapshot()
            .is_some_and(|s| s.metadata.save_request == submitted && !s.metadata.save_pending)
    });
    let mut stale = snapshot(&app);
    stale.metadata.save_request = submitted + 99;
    stale.metadata.save_pending = false;
    present(&view, &stale, &editor, &app);
    assert!(view.get_metadata_dialog_open());
    assert_eq!(editor.borrow().submitted, Some(submitted));
    wait(|| {
        present(&view, &snapshot(&app), &editor, &app);
        editor.borrow().submitted.is_none()
    });
    assert!(!view.get_metadata_dialog_open());
    assert!(!view.get_metadata_dirty());
    assert_eq!(view.get_audio_rate(), "unrelated draft");
    let saved = snapshot(&app);
    assert_eq!(saved.metadata.saved.revision, 2);
    assert_eq!(saved.metadata.refresh.request_id, 0);
    assert!(saved.playback.is_none());
    let expected = saved.metadata.saved.as_ref().clone();
    view.invoke_metadata_open();
    view.invoke_metadata_commit();
    wait(|| {
        present(&view, &snapshot(&app), &editor, &app);
        editor.borrow().submitted.is_none()
    });
    assert_eq!(snapshot(&app).metadata.saved.revision, 2);
    assert!(!view.get_metadata_dialog_open());
    app.request_close();
    wait(|| app.is_finished());
    drop(editor);
    drop(state);
    drop(view);
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
    let reopened = Rc::new(Application::start_at(paths).unwrap());
    wait(|| {
        reopened
            .snapshot()
            .is_some_and(|s| s.state == kouphonic::application::ApplicationState::Ready)
    });
    assert_eq!(*snapshot(&reopened).metadata.saved, expected);
    let view = MainWindow::new().unwrap();
    view.set_ready(true);
    view.set_section(2);
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let editor = register(&view, &reopened, &state);
    present(&view, &snapshot(&reopened), &editor, &reopened);
    view.invoke_metadata_open();
    let reopened_draft = priority::parse(&view.get_metadata_dialog_text(), 2).unwrap();
    assert_eq!(reopened_draft.revision, expected.revision);
    assert_eq!(reopened_draft.artist, expected.artist);
    view.invoke_metadata_text_edited("".into());
    view.invoke_metadata_commit();
    wait(|| {
        present(&view, &snapshot(&reopened), &editor, &reopened);
        editor.borrow().submitted.is_none()
    });
    assert!(snapshot(&reopened).metadata.saved.artist.is_empty());
    assert_eq!(snapshot(&reopened).metadata.saved.revision, 3);
    reopened.request_close();
    wait(|| reopened.is_finished());
    drop(view);
    drop(editor);
    drop(state);
    Rc::try_unwrap(reopened).ok().unwrap().join().unwrap();
    cleanup(root);
}
#[test]
fn settings_ux_priority_failed_noop_save_retains_raw_dialog_and_original_bytes() {
    let view = super::super::tests::isolated_component();
    view.set_ready(true);
    let (root, paths) = fixture("failure");
    let app = Rc::new(Application::start_at(paths.clone()).unwrap());
    wait(|| {
        app.snapshot()
            .is_some_and(|s| s.state == kouphonic::application::ApplicationState::Ready)
    });
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let editor = register(&view, &app, &state);
    present(&view, &snapshot(&app), &editor, &app);
    // Corrupt only this generated installation after the owner loaded defaults.
    fs::create_dir_all(paths.settings_path().parent().unwrap()).unwrap();
    let bytes = b"preserve corrupt disposable settings";
    fs::write(paths.settings_path(), bytes).unwrap();
    view.invoke_metadata_open();
    let text = view.get_metadata_dialog_text();
    view.invoke_metadata_commit();
    wait(|| {
        present(&view, &snapshot(&app), &editor, &app);
        editor.borrow().submitted.is_none()
    });
    assert!(view.get_metadata_dialog_open());
    assert_eq!(view.get_metadata_dialog_text(), text);
    assert!(view.get_metadata_save_message().contains("not saved"));
    assert_eq!(fs::read(paths.settings_path()).unwrap(), bytes);
    view.invoke_metadata_dialog_cancel();
    assert!(!view.get_metadata_dialog_open());
    app.request_close();
    wait(|| app.is_finished());
    drop(view);
    drop(editor);
    drop(state);
    assert!(Rc::try_unwrap(app).ok().unwrap().join().is_err());
    assert_eq!(fs::read(paths.settings_path()).unwrap(), bytes);
    cleanup(root);
}

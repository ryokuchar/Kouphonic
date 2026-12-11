//! Synthetic display-owner controls. No physical endpoint or personal media.
use super::*;
use crate::test_support::Sandbox;
use std::time::Instant;

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(Instant::now() < deadline, "Metadata owner did not settle");
        thread::yield_now();
    }
}

#[test]
fn terminal_information_replies_retire_pending_reads_without_repeating_work() {
    let sandbox = Sandbox::new("information-terminal-owner");
    let source = super::super::tests::wav(&sandbox.paths.root().join("fallback.wav"));
    let track = source.anchor.id();
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 64,
    };
    let output = Arc::new(super::super::correction_tests::Simulation::default());
    let mut owner = super::super::tests::owner(&sandbox);
    let mut playback = super::super::correction_tests::create_playback(
        output,
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Exclusive,
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(ExclusiveFormat::Pcm16.native(format)),
        },
    )
    .unwrap();
    super::super::correction_tests::play_test_source(
        &mut owner,
        &mut playback,
        &source.path,
        format,
    );
    wait(|| playback.snapshot().source_session != 0);
    let pin = std::fs::File::open(&source.path).unwrap();
    owner.view.playing = Some(track);
    owner.selected_source = Some((source, format, pin));
    owner.playback = Some(playback);
    let content = owner.playing_content_key().unwrap();
    let key = owner.playing_metadata_key(content).unwrap();
    let current = DetailsKey {
        track: None,
        query: 0,
        database: content.database,
        registry: owner.view.fields.stamp,
        selection: 0,
    };
    for (index, result) in [
        Ok(DetailsResponse::Canonical(None)),
        Ok(DetailsResponse::Unavailable),
        Ok(DetailsResponse::Retired),
        Err(crate::worker::LibraryError::InvalidSchema),
    ]
    .into_iter()
    .enumerate()
    {
        let request = index as u64 + 1;
        owner.view.playing_title = "Current title 曲".into();
        owner.view.playing_artist = "Current artist".into();
        owner.view.metadata.information_message = "".into();
        owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
        owner.metadata.pending = Some(PendingMetadata::Playing { request, key });
        owner.metadata_reply(
            MetadataDetailsResult {
                request_id: request,
                track: Some(track),
                db_generation: content.database,
                result,
            },
            current,
        );
        assert!(!owner.view.metadata.information_message.is_empty());
        assert!(owner.metadata.pending.is_none());
        assert!(owner.metadata.playing_wanted.is_none());
        assert_eq!(&*owner.view.playing_title, "Current title 曲");
        assert_eq!(&*owner.view.playing_artist, "Current artist");
    }
    // A reply for a retired display source must leave the current request alone.
    let stale = PlayingKey {
        content: PlayingContentKey {
            source_incarnation: content.source_incarnation + 1,
            ..content
        },
        ..key
    };
    owner.view.metadata.information_message = "Current request".into();
    owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
    owner.metadata.pending = Some(PendingMetadata::Playing {
        request: 99,
        key: stale,
    });
    owner.metadata_reply(
        MetadataDetailsResult {
            request_id: 99,
            track: Some(track),
            db_generation: content.database,
            result: Ok(DetailsResponse::Unavailable),
        },
        current,
    );
    assert_eq!(&*owner.view.metadata.information_message, "Current request");
    assert!(owner.metadata.playing_wanted.is_some());

    // A transport change keeps the same committed source and its SQL read.
    use crate::library_fields::information::{Budget, Information};
    let source = &owner.selected_source.as_ref().unwrap().0;
    let information = Arc::new(Information {
        admission: Budget::default().reserve().unwrap(),
        track,
        revision: 1,
        database: content.database,
        source: crate::metadata::artwork::SourceObservation {
            object_key: source.path_key.clone(),
            size: source.file_bytes,
            mtime_ns: source.modified_ns,
        },
        roles: Default::default(),
        values: Vec::new(),
    });
    owner.view.metadata.information = Some(information.clone());
    owner.view.metadata.information_message = "".into();
    owner.metadata.playing_content = Some(content);
    owner.metadata.playing_key = Some(key);
    owner.metadata.playing_wanted = None;
    owner.metadata.summary_requested = true;
    let playback = owner.playback.as_mut().unwrap();
    let generation = playback.snapshot().generation;
    assert!(playback.pause().unwrap() > generation);
    owner.epoch += 1;
    owner.shared.latest_action.fetch_add(1, Ordering::AcqRel);
    assert_eq!(owner.playing_content_key(), Some(content));
    assert_eq!(owner.playing_metadata_key(content), Some(key));
    owner.metadata_tick();
    assert!(Arc::ptr_eq(owner.view.metadata.information.as_ref().unwrap(), &information));
    assert!(owner.view.metadata.information_message.is_empty());
    assert!(owner.metadata.playing_wanted.is_none());

    owner.retire_metadata_requests("Synthetic library failure");
    assert!(
        owner
            .view
            .metadata
            .information_message
            .contains("Synthetic library failure")
    );
    assert!(owner.metadata.playing_wanted.is_none());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[test]
fn hidden_details_retire_frontend_authority_but_drain_original_worker() {
    let sandbox = Sandbox::new("hidden-details-owner");
    let root = crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&root.join("first.wav"), "First");
    crate::import::tests::tagged_wav(&root.join("second.wav"), "Second");
    let mut owner = super::super::tests::owner(&sandbox);
    owner.command(Command::Import(root));
    wait(|| owner.library.import_progress().retired);
    owner.metadata.summary_requested = true;
    owner.view.selected = Some(TrackId::new(1).unwrap());
    owner.metadata_visible(true);
    owner.metadata_tick();
    assert!(matches!(
        owner.metadata.pending,
        Some(PendingMetadata::Details { .. })
    ));
    assert!(owner.view.metadata.details_pending);
    owner.metadata_visible(false);
    assert!(!owner.view.metadata.details_pending);
    assert_eq!(owner.view.metadata.details_request, 0);
    assert!(
        owner.metadata.pending.is_some(),
        "The original result must still be drained"
    );
    owner.metadata_page(false, 0);
    assert!(
        owner.metadata.wanted.is_none(),
        "Hidden callbacks cannot retain demand"
    );
    wait(|| {
        owner.metadata_tick();
        owner.metadata.pending.is_none()
    });
    assert_eq!(owner.library.metadata_details_reserved_bytes(), 0);
    assert!(owner.metadata.key.is_none());
    assert!(owner.view.metadata.details.is_none());
    owner.view.selected = Some(TrackId::new(2).unwrap());
    owner.metadata_selection_changed();
    owner.metadata_tick();
    assert!(
        owner.metadata.key.is_none(),
        "Hidden selection must not retain display work"
    );
    owner.metadata_visible(true);
    wait(|| {
        owner.metadata_tick();
        owner
            .view
            .metadata
            .details
            .as_ref()
            .is_some_and(|p| p.track == TrackId::new(2).unwrap())
    });
    let retained = owner.view.metadata.details.clone().unwrap();
    assert!(owner.library.metadata_details_reserved_bytes() > 0);
    owner.metadata_visible(false);
    assert!(owner.view.metadata.details.is_none());
    assert!(
        owner.library.metadata_details_reserved_bytes() > 0,
        "A retained snapshot still owns its lease"
    );
    drop(retained);
    assert_eq!(owner.library.metadata_details_reserved_bytes(), 0);
    owner.metadata_page(false, 0);
    assert!(owner.metadata.wanted.is_none());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[test]
fn canonical_demand_has_no_legacy_label_buffers_until_text_arrives() {
    let mut title = LabelPrefix::new(96);
    let mut artist = LabelPrefix::new(48);
    assert_eq!(title.text.capacity() + artist.text.capacity(), 0);
    title.value("曲".repeat(100).as_str());
    artist.value("演奏者");
    artist.value("Example");
    assert_eq!(title.text.chars().count(), 96);
    assert_eq!(artist.text, "演奏者; Example");
    assert!(title.text.capacity() <= 384);
    assert!(artist.text.capacity() <= 192);
}

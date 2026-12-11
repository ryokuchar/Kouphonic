//! Native live EQ coverage on the original Application and WASAPI owners.
use super::*;

fn scalar(f: &Fixture, db: f64) -> c::ProfileAction {
    c::ProfileAction::SetPreamp {
        profile: f.view(|_| true).eq.saved.active_profile_id,
        branch: c::PreampBranch::WithoutGain,
        value: c::PreampDb::new(db).unwrap(),
    }
}

fn topology(f: &Fixture, db: f64) -> c::ProfileAction {
    let view = f.view(|_| true);
    let profile = view.eq.saved.active_profile().unwrap();
    c::ProfileAction::SetPoint {
        profile: profile.id,
        point: profile.points.as_slice()[0].id,
        field: c::PointField::Gain,
        value: db,
    }
}

#[track_caller]
fn applied(f: &Fixture, accept: impl Fn(&c::DspKey) -> bool) -> Arc<c::AppliedProfileSnapshot> {
    let view = f.view(|view| {
        assert!(
            view.playback.as_ref().is_none_or(|playback| {
                playback.failure.is_none() && playback.teardown_failure.is_none()
            }),
            "Native playback failed: {:?}",
            view.playback
        );
        view.eq
            .applied
            .as_ref()
            .is_some_and(|state| accept(&state.key))
    });
    let applied = view.eq.applied.unwrap();
    assert!(applied.accepted_span.matches(&applied.key));
    assert!(applied.accepted_span.span.frames > 0);
    assert!(view.eq.deferred.is_none(), "{:?}", view.eq.deferred);
    applied
}

#[track_caller]
fn edit_on_source(
    f: &Fixture,
    previous: &c::AppliedProfileSnapshot,
    action: c::ProfileAction,
) -> Arc<c::AppliedProfileSnapshot> {
    let revision = f.save(action);
    assert!(revision > previous.key.document_revision);
    let after = applied(f, |key| key.document_revision == revision);
    assert_eq!(after.key.identity, previous.key.identity);
    assert_eq!(after.key.source, previous.key.source);
    assert!(after.key.dsp_revision > previous.key.dsp_revision);
    assert!(after.accepted_span.span.start > previous.accepted_span.span.start);
    after
}

#[test]
#[ignore = "Requires a real WASAPI endpoint for generated-silence live EQ and restart"]
fn normal_qualification_fixed_four_cases() {
    use crate::application::queues::QueueCommand;
    use crate::collections::{CollectionId, CollectionMember, CollectionName};

    let receipt = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_NORMAL_RECEIPT").unwrap());
    let exe = std::env::current_exe().unwrap();
    assert!(receipt.starts_with(exe.parent().unwrap().join("data")) && !receipt.exists());
    let before = volume_two_and_idle();
    let scenario = Scenario::new(false);
    scenario.trace_native.store(true, Ordering::Release);
    *scenario.expected_endpoint.lock().unwrap() = Some(before.0.clone());
    let f = Fixture::configured(scenario.clone(), true, Some((480000, 960000)), Some(false));
    let view = f.view(|view| view.page.is_some());
    let page = view.page.as_ref().unwrap();
    let track = |prefix| {
        page.rows()
            .iter()
            .find(|row| row.title().starts_with(prefix))
            .unwrap()
            .id()
    };
    let first_track = track("a-generated-silence");
    let second_track = track("b-generated-silence");
    let queue = "Native live EQ";
    f.command(|| Command::Queue(QueueCommand::Create(CollectionName::new(queue).unwrap())));
    let queue_view = |count| {
        f.view(|view| {
            !view.queues.busy
                && view
                    .queues
                    .rows
                    .iter()
                    .any(|row| row.name.as_ref() == queue && row.count == Some(count))
        })
        .queues
        .rows
        .iter()
        .find(|row| row.name.as_ref() == queue)
        .unwrap()
        .stamp
    };
    for (count, track) in [(0, first_track), (1, second_track)] {
        let stamp = queue_view(count);
        f.command(|| Command::Queue(QueueCommand::Append { stamp, track }));
    }
    let stamp = queue_view(2);
    let CollectionId::Queue(queue_id) = stamp.id else {
        panic!("Expected the generated queue");
    };
    f.command(|| Command::Queue(QueueCommand::Select(queue_id)));
    f.view(|view| view.queues.selected == Some(queue_id) && !view.queues.busy);
    let play_first = || {
        Command::Queue(QueueCommand::PlayMember {
            stamp: queue_view(2),
            member: CollectionMember {
                track: first_track,
                ordinal: 0,
            },
        })
    };
    f.command(play_first);
    let initial = f
        .view(|view| {
            view.playing == Some(first_track)
                && view.eq.applied.as_ref().is_some_and(|state| {
                    view.playback.as_ref().is_some_and(|playback| {
                        playback.generation == state.key.identity.output_epoch
                    })
                })
        })
        .eq
        .applied
        .unwrap();
    let initial_open = scenario
        .opens
        .lock()
        .unwrap()
        .iter()
        .position(|open| open.epoch == initial.key.identity.output_epoch)
        .unwrap();
    order(&scenario, initial_open);

    let hot_topology = edit_on_source(&f, &initial, topology(&f, -0.5));
    let hot_scalar = edit_on_source(&f, &hot_topology, scalar(&f, -9.0));
    let successor = applied(&f, |key| {
        key.source != hot_scalar.key.source
            && key.identity.source_generation != hot_scalar.key.identity.source_generation
    });
    assert_eq!(
        successor.key.document_revision,
        hot_scalar.key.document_revision
    );
    let saved = f.save(scalar(&f, -12.0));
    let outcome = f.view(|view| {
        view.eq
            .applied
            .as_ref()
            .is_some_and(|state| state.key.document_revision == saved)
            || view
                .eq
                .deferred
                .is_some_and(|status| status.document == saved)
    });
    let successor_edit = outcome.eq.applied.unwrap();
    assert_eq!(successor_edit.key.identity, successor.key.identity);
    assert_eq!(successor_edit.key.source, successor.key.source);
    assert!(successor_edit.accepted_span.matches(&successor_edit.key));
    if let Some(deferred) = outcome.eq.deferred {
        assert_eq!(deferred.document, saved);
        assert_eq!(
            deferred.last_admitted.unwrap().document,
            successor.key.document_revision
        );
        assert_eq!(successor_edit.key, successor.key);
    } else {
        assert_eq!(successor_edit.key.document_revision, saved);
        assert!(successor_edit.accepted_span.span.start > successor.accepted_span.span.start);
    }

    f.command(|| Command::Stop);
    f.view(|view| {
        view.playback
            .as_ref()
            .is_none_or(|playback| playback.output_stop_acknowledged && playback.worker_completed)
    });
    f.command(play_first);
    let restarted = applied(&f, |key| {
        key.source == initial.key.source
            && key.identity.output_epoch != successor_edit.key.identity.output_epoch
    });
    assert_eq!(restarted.key.document_revision, saved);
    f.finish(false);
    assert_eq!(volume_two_and_idle(), before);
    assert!(!scenario.trace_overflow.load(Ordering::Acquire));

    let cases = [hot_topology, hot_scalar, successor_edit, restarted];
    let observations: Vec<_> = cases
        .iter()
        .map(|applied| {
            serde_json::json!({
                "key": format!("{:?}", applied.key),
                "accepted_span": format!("{:?}", applied.accepted_span),
            })
        })
        .collect();
    let report = serde_json::json!({
        "endpoint": before.0,
        "endpoint_volume": before.1,
        "original_application_joined": true,
        "successor_edit": if outcome.eq.deferred.is_some() { "deferred" } else { "applied" },
        "cases": observations,
        "native_trace": scenario.native_trace_json(),
    });
    fs::write(receipt, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}

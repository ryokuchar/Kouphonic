//! Application navigation controls using the real Queue and simulated output.
use super::{
    correction_tests::{
        Simulation, admitted, application, command, finish, import, mode_format,
        neutral_transport_settings, select_fixture_queue, wait_view, wave,
    },
    *,
};
use crate::{
    playback::device::DeviceTestGate,
    query::{Direction, SortColumn},
    test_support::Sandbox,
};
use std::time::Instant;

fn started(
    sandbox: &Sandbox,
) -> (Application, Arc<Simulation>, [TrackId; 3], PageStamp, u64) {
    neutral_transport_settings(sandbox);
    let path = sandbox.paths.root().join("generated");
    std::fs::create_dir(&path).unwrap();
    wave(&path.join("a.wav"), "A", 44100, 2, 48000);
    wave(&path.join("b.wav"), "B", 48000, 1, 48000);
    wave(&path.join("c.wav"), "C", 48000, 2, 48000);
    let simulation = Arc::new(Simulation::default());
    let app = application(sandbox, &simulation);
    let page = import(&app, &path, 3).page.unwrap();
    let [a, b, c] = [page.rows()[0].id(), page.rows()[1].id(), page.rows()[2].id()];
    let stamp = page.stamp();
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    select_fixture_queue(&app, [a, b]);
    command(&app, || Command::Play);
    let generation = admitted(&app, a).playback.unwrap().generation;
    simulation.credit.store(64, Ordering::Release);
    wait_view(&app, |s| {
        s.playback.as_ref().is_some_and(|p| p.played_position_frames >= 64)
    });
    (app, simulation, [a, b, c], stamp, generation)
}
fn wait_halt(gate: &DeviceTestGate) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "Original output did not enter halt");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn navigation_scope_application_stop_cancels_sql_without_error_or_retry() {
    let sandbox = Sandbox::new("application-navigation-stop");
    let (app, simulation, _, _, _) = started(&sandbox);
    let held = simulation.halt_gate.arm();
    command(&app, || Command::Next);
    wait_halt(&simulation.halt_gate);
    command(&app, || Command::Stop);
    let stop = app.transport_intent_epoch();
    wait_view(&app, |s| s.transport_processed == stop);
    assert_eq!(simulation.output_audit().2, 1);
    drop(held);
    let stopped = wait_view(&app, |s| {
        !s.queues.busy && s.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Stopped && p.output_stop_acknowledged && p.worker_completed
        })
    });
    assert!(stopped.error.is_none());
    assert_eq!(stopped.playback.unwrap().position_frames, 0);
    assert_eq!(simulation.output_audit().2, 1);
    finish(app);
}

#[test]
fn navigation_scope_application_query_viewport_and_audio_save_keep_frozen_request() {
    let sandbox = Sandbox::new("application-navigation-query");
    let (app, simulation, [_, b, _], _, _) = started(&sandbox);
    let held = simulation.halt_gate.arm();
    command(&app, || Command::Next);
    wait_halt(&simulation.halt_gate);
    command(&app, || Command::QueryRequest {
        query: Query::ordered("absent navigation fixture", SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 4,
    });
    let filtered = wait_view(&app, |s| s.query_request_id == 4 && s.count == 0);
    command(&app, || Command::Viewport {
        offsets: [128, 256],
        query_generation: filtered.query_generation,
    });
    let saved = filtered.audio.session.saved();
    let save_request = filtered.audio.save_request.checked_add(1).unwrap();
    wait_view(&app, |_| match app.try_save_audio(saved, saved.revision, save_request) {
        Ok(()) => true,
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        other => panic!("Unexpected audio-save admission: {other:?}"),
    });
    let acknowledged = wait_view(&app, |s| {
        s.audio.save_request == save_request && !s.audio.save_pending
    });
    assert_eq!(acknowledged.audio.save_state, AudioSaveState::Committed);
    assert_eq!(acknowledged.audio.session.saved(), saved);
    assert_eq!(simulation.output_audit().2, 1);
    drop(held);
    let next = admitted(&app, b);
    assert_eq!(next.query_request_id, 4);
    assert_eq!(next.count, 0);
    assert!(next.error.is_none());
    assert_eq!(simulation.output_audit().2, 2);
    finish(app);
}

pub(super) fn replacement_after_held_next(sandbox: &Sandbox, same_track: bool) {
    let (app, simulation, [a, _, c], stamp, first_generation) = started(sandbox);
    let held = simulation.halt_gate.arm();
    command(&app, || Command::Next);
    wait_halt(&simulation.halt_gate);
    let track = if same_track { a } else { c };
    command(&app, || Command::Activate { track, stamp });
    let replace = app.transport_intent_epoch();
    wait_view(&app, |s| s.transport_processed == replace && s.selected == Some(track));
    assert_eq!(simulation.output_audit().2, 1);
    drop(held);
    let selected = admitted(&app, track);
    assert!(selected.playback.unwrap().generation > first_generation);
    assert!(selected.error.is_none());
    assert_eq!(simulation.output_audit().2, 2);
    finish(app);
}

#[test]
fn navigation_scope_application_replacement_keeps_only_new_source_identity() {
    let sandbox = Sandbox::new("application-navigation-replacement");
    replacement_after_held_next(&sandbox, false);
}

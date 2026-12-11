//! Count retirement while real source/output owners use the existing fake driver.
use super::*;
use crate::application::settled_count_tests as counts;

#[test]
fn settled_count_close_with_active_fake_playback_and_queued_offer_joins_every_owner() {
    let sandbox = Sandbox::new("settled-count-output-close");
    counts::seed(&sandbox);
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "aaa generated", 48_000, 2, 20_000);
    let simulation = Arc::new(Simulation::default());
    let mut owner = counts::owner(&sandbox);
    let simulated = simulation.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(simulated.clone(), engine, request)
    }));
    owner.view.gain = 0.0;
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    let (app, control) = counts::launch(owner);
    drop(counts::settled(&app, 0, 512));
    let imported = import(&app, &path, 513);
    let id = select(&app, &imported, 0);
    assert_eq!(id.get(), 513);
    drop(imported);
    command(&app, || Command::Play);
    drop(admitted(&app, id));
    let before = control.executions();
    control.hold_sql(true);
    command(&app, || Command::QueryRequest {
        query: Query::ordered("", crate::query::SortColumn::Artist, Direction::Descending).unwrap(),
        request_id: 1,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !control.sql_held() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    let view = finish(app);
    assert!(view.shutdown_error.is_none());
    assert_eq!(control.executions(), before);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|record| record.released)
    );
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
}

//! Original-main admission plus actual headless Application orchestration.
//! Generated input only; zero application gain; no UI or endpoint setters.
use kouphonic::{
    application::{Application, ApplicationState, Command},
    import::ImportStatus,
    playback::{
        device::{DeviceState, OutputMode},
        runtime,
    },
    storage::AppPaths,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn until<T>(mut read: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "Actual application did not reach the expected owner fence"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn main() {
    // Required before argument parsing, COM, third-party workers or Application.
    unsafe {
        runtime::initialize();
    }
    let runtime = runtime::get();
    let present = std::env::args().nth(3).as_deref().unwrap_or("present") == "present";
    let pair = std::env::args().nth(4).as_deref() == Some("pair");
    assert_eq!(
        runtime.available(),
        present,
        "{}",
        runtime.unavailable_reason()
    );
    assert_eq!(runtime.production_mask(), if present { 31 } else { 0 });
    let input = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("Synthetic source file or pair directory"),
    );
    let expected: u64 = std::env::args()
        .nth(2)
        .expect("Exact generated frames")
        .parse()
        .unwrap();
    let executable = std::env::current_exe().unwrap();
    let installation = executable.parent().unwrap().to_path_buf();
    assert!(
        !installation.join("data").exists(),
        "Fresh isolated executable installation required"
    );
    let paths = AppPaths::from_executable(&executable).unwrap();
    let app = Application::start_at(paths).unwrap();
    until(|| {
        let s = app.snapshot()?;
        assert_ne!(s.state, ApplicationState::Error, "{:?}", s.error);
        assert!(s.playback.is_none(), "Startup never opens playback");
        (s.state == ApplicationState::Ready).then_some(())
    });
    app.try_command(Command::Gain(0.0)).unwrap();
    until(|| (app.snapshot()?.gain == 0.0).then_some(()));
    app.try_command(Command::Import(input.clone())).unwrap();
    let (track, stamp) = until(|| {
        let s = app.snapshot()?;
        if s.import.request_id == 0 || !s.import.finished() {
            return None;
        }
        assert_eq!(s.import.status, ImportStatus::Completed, "{:?}", s.import);
        let page = s.page.as_ref()?;
        let row = page.rows().first()?;
        Some((row.id(), page.stamp()))
    });
    app.try_command(Command::Activate { track, stamp }).unwrap();
    let playing = until(|| {
        let s = app.snapshot()?;
        let p = s.playback.as_ref()?;
        assert!(p.failure.is_none(), "{:?} {:?}", p, s.error);
        (p.state == DeviceState::Playing && p.played_position_frames > 0).then_some(s)
    });
    assert_eq!(playing.gain, 0.0);
    assert!(playing.audio.active_source.contains(if present {
        "OptionalFfmpeg"
    } else {
        "Symphonia"
    }));
    let first_epoch = playing.playback.as_ref().unwrap().generation;
    let first_session = playing.playback.as_ref().unwrap().source_session;
    let mut observed_successor = false;
    let output = playing
        .playback
        .as_ref()
        .unwrap()
        .output
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(output.actual_mode, OutputMode::Shared);
    assert!(output.buffer_frames > 0 && output.period_frames > 0);
    let end = until(|| {
        let s = app.snapshot()?;
        let p = s.playback.as_ref()?;
        assert!(p.failure.is_none(), "{:?} {:?}", p, s.error);
        if pair {
            assert_eq!(
                p.generation, first_epoch,
                "Pair must retain the actual output epoch"
            );
            if p.state == DeviceState::Playing && p.source_session != first_session {
                assert!(s.audio.active_source.contains("Symphonia"));
                assert!(s.audio.active_source.contains("F64 processing"));
                observed_successor = true;
            }
        }
        (p.state == DeviceState::Ended && p.worker_completed && p.output_stop_acknowledged)
            .then_some(s)
    });
    let p = end.playback.as_ref().unwrap();
    assert_eq!(p.played_position_frames, expected);
    assert_eq!(p.duration_frames, Some(expected));
    assert_eq!(observed_successor, pair);
    app.request_close();
    until(|| app.is_finished().then_some(()));
    app.join().unwrap();
    println!(
        "{}",
        serde_json::json!({"application":"actual root headless owner", "optional_available":runtime.available(),
        "set_id":runtime.set_id(), "production_mask":runtime.production_mask(), "gain":0.0,
        "backend":playing.audio.active_source.as_ref(), "consumed_frames":p.played_position_frames,
        "continuous_backend_precision_change":observed_successor,"retained_output_epoch":first_epoch,
        "actual_mode":format!("{:?}", output.actual_mode), "rate":output.format.sample_rate,
        "channels":output.format.channels, "mask":output.format.channel_mask,
        "container_bits":output.format.container_bits,"valid_bits":output.format.valid_bits,
        "encoding":format!("{:?}",output.format.encoding),
        "buffer_frames":output.buffer_frames,"period_frames":output.period_frames,
        "output_released":p.output_stop_acknowledged,"task_completed":p.worker_completed,
        "application_original_join":true,"native_ui":false,"installation":installation})
    );
}

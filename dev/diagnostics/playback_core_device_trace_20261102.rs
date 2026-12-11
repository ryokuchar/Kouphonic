//! Actual core WAV startup through public Application owner; volume2 fixture only.
//! Debug trace supplements (never replaces) the failed exact Release UI result.
use kouphonic::{application::{Application, Command}, storage::AppPaths};
use std::{fs, thread, time::{Duration,Instant}};

fn main() {
    let root=std::env::current_dir().unwrap();
    let stage=root.join("dev/target/playback-generalization-20261102-r1/release-r3-stage-r2/smoke-unlaunched");
    let packet=root.join("dev/artifacts/playback-generalization-20261102-r1/native-acceptance-r1/core-device-trace-r86");
    assert!(!packet.exists(),"Fresh trace required");
    let settings:serde_json::Value=serde_json::from_slice(&fs::read(stage.join("data/settings.json")).unwrap()).unwrap();
    assert_eq!(settings["volume_percent"],2);
    fs::create_dir(&packet).unwrap();
    let app=Application::start_at(AppPaths::from_executable(&stage.join("Kouphonic.exe")).unwrap()).unwrap();
    let start=Instant::now();
    let (track,generation)=loop {
        if let Some(snapshot)=app.snapshot() {
            if let Some(page)=snapshot.page.as_ref() {
                if let Some(row)=page.rows().iter().find(|row|row.title()=="stereo-48000-i16-live") {
                    break (row.id(),snapshot.query_generation);
                }
            }
        }
        assert!(start.elapsed()<Duration::from_secs(15),"Generated page unavailable");
        thread::sleep(Duration::from_millis(20));
    };
    app.try_command(Command::Select{track,query_generation:generation}).unwrap();
    while app.snapshot().is_none_or(|s|s.selected!=Some(track)) {
        assert!(start.elapsed()<Duration::from_secs(15));
        thread::sleep(Duration::from_millis(20));
    }
    app.try_command(Command::Play).unwrap();
    let playback_start=Instant::now();
    let mut rows=Vec::new();
    let mut previous=String::new();
    let mut advanced=false;
    while playback_start.elapsed()<Duration::from_secs(15) {
        if let Some(snapshot)=app.snapshot() {
            let text=format!("{:?}",snapshot.playback);
            if text!=previous {
                rows.push(serde_json::json!({"elapsed_ms":playback_start.elapsed().as_millis() as u64,
                    "playback":text,"error":snapshot.error.as_deref(),"audio":format!("{:?}",snapshot.audio),
                    "playing":snapshot.playing.map(|v|format!("{v:?}")),"eq":format!("{:?}",snapshot.eq)}));
                previous=text;
                fs::write(packet.join("ROWS.json"),serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
            }
            if snapshot.playback.as_ref().is_some_and(|p|p.played_position_frames>=48000) { advanced=true;break; }
        }
        thread::sleep(Duration::from_millis(50));
    }
    let before_close=app.snapshot().unwrap();
    fs::write(packet.join("FINAL_BEFORE_CLOSE.txt"),format!("{before_close:#?}")).unwrap();
    app.request_close();
    let close=app.join();
    fs::write(packet.join("RESULT.json"),serde_json::to_vec_pretty(&serde_json::json!({
        "advanced_at_least_48000_source_frames":advanced,"close":format!("{close:?}"),
        "rows":rows.len(),"original_application_joined":close.is_ok(),"application_volume_percent":2,
        "actual_device_attempt":true,"optional_native_initialized":false,
        "scope":"Current-source public owner diagnostic and actual WASAPI; exact Release UI failed separately. Fifteen seconds is observation, never an owner detach or driver deadline."
    })).unwrap()).unwrap();
    println!("Actual device trace: advanced={advanced}, close={close:?}");
}

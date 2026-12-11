//! Opt-in silent physical-device diagnostic for the integrated output engine.
//! Generates only silence below this executable's resolved installation root.
#[cfg(windows)]
mod silent_output_policy;
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use kouphonic::playback::{decoder::DecoderFormat, legacy_device::*};
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        thread,
        time::{Duration, Instant},
    };
    fn resources() -> serde_json::Value {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::{
                ProcessStatus::{
                    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
                },
                Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
            },
        };
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let mut handles = 0;
        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit = creation;
        let mut kernel = creation;
        let mut user = creation;
        let process = unsafe { GetCurrentProcess() };
        let memory = unsafe {
            GetProcessMemoryInfo(
                process,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX)
                    .cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
        };
        let handle_ok = unsafe { GetProcessHandleCount(process, &mut handles) };
        let cpu_ok =
            unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) };
        let ticks = |v: FILETIME| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime);
        json!({"memory_available":memory!=0,"handles_available":handle_ok!=0,"cpu_available":cpu_ok!=0,"private_bytes":counters.PrivateUsage,"working_set":counters.WorkingSetSize,"peak_commit":counters.PeakPagefileUsage,"peak_working_set":counters.PeakWorkingSetSize,"handles":handles,"cpu_100ns":ticks(kernel)+ticks(user)})
    }
    use silent_output_policy::{WaitError, finish, initial_skip, inspect};
    let args: Vec<_> = std::env::args().collect();
    if let Some(index) = args.iter().position(|arg| arg == "--policy-probe") {
        return silent_output_policy::probe(
            args.get(index + 1).ok_or("Missing policy probe case")?,
        )
        .map_err(Into::into);
    }
    let exclusive = std::env::args().any(|v| v == "--exclusive");
    let mode = if exclusive {
        OutputMode::Exclusive
    } else {
        OutputMode::Shared
    };
    let policy = EndpointPolicy::Default;
    if exclusive {
        match active_session_count(&policy) {
            Ok(0) => {}
            Ok(count) => {
                println!(
                    "M2B_PHYSICAL {}",
                    json!({"status":"skipped","mode":"Exclusive","reason":"active competing sessions","active_sessions":count})
                );
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
    }
    let root = std::env::current_exe()?
        .parent()
        .ok_or("No executable root")?
        .to_path_buf();
    let data = root.join("data/tmp/m2b");
    fs::create_dir_all(&data)?;
    let path = data.join(format!("generated-silence-{}.wav", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let frames = 44_100u32;
    let payload = frames * 4;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + payload).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&2u16.to_le_bytes())?;
    file.write_all(&44_100u32.to_le_bytes())?;
    file.write_all(&(44_100u32 * 4).to_le_bytes())?;
    file.write_all(&4u16.to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&payload.to_le_bytes())?;
    for _ in 0..frames {
        file.write_all(&[0u8; 4])?;
    }
    file.sync_all()?;
    drop(file);
    let format = DecoderFormat {
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 16,
        total_frames: u64::from(frames),
    };
    let request = OpenRequest {
        mode,
        endpoint: policy,
        exclusive_format: exclusive.then_some(NativeFormat {
            rate: 44_100,
            channels: 2,
            container_bits: 16,
            valid_bits: 16,
            channel_mask: 3,
            float: false,
        }),
    };
    let baseline_resources = resources();
    let mut playback = DevicePlayback::new(request)?;
    let outcome = (|| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        playback.set_gain(0.0)?;
        fn wait(
            playback: &DevicePlayback,
            phase: &str,
            predicate: impl Fn(&DeviceSnapshot) -> bool,
        ) -> Result<DeviceSnapshot, WaitError> {
            let start = Instant::now();
            let mut observed = None;
            loop {
                let snapshot = playback.snapshot();
                let key = (
                    snapshot.generation,
                    snapshot.state,
                    snapshot.clock_available,
                    snapshot.position_frames / 1000,
                );
                let inspection = inspect(&snapshot);
                let accepted = predicate(&snapshot);
                let expired = start.elapsed() > Duration::from_secs(10);
                if observed != Some(key) || inspection.is_err() || accepted || expired {
                    eprintln!(
                        "M2B_WAIT {}",
                        json!({"phase":phase,"elapsed_ms":start.elapsed().as_secs_f64()*1000.0,"accepted":accepted,"deadline":expired,"snapshot":format!("{snapshot:?}")})
                    );
                    observed = Some(key);
                }
                inspection?;
                if accepted {
                    return Ok(snapshot);
                }
                if expired {
                    return Err(WaitError::Deadline);
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
        playback.play(&path, format)?;
        let playing = match wait(&playback, "initial-progress", |s| {
            s.state == DeviceState::Playing && s.position_frames > 1000
        }) {
            Ok(value) => value,
            Err(error) if initial_skip(exclusive, &error) => {
                return Ok(
                    json!({"status":"unsupported_or_busy","mode":"Exclusive","error":error.to_string()}),
                );
            }
            Err(error) => return Err(error.into()),
        };
        let info = playing.output.clone().ok_or("Missing negotiated output")?;
        let active_resources = resources();
        playback.pause()?;
        let paused = wait(&playback, "pause-completion", |s| {
            s.state == DeviceState::Paused && s.output_stop_acknowledged && s.worker_completed
        })?;
        thread::sleep(Duration::from_millis(100));
        let idle = playback.snapshot();
        inspect(&idle)?;
        if idle.position_frames != paused.position_frames {
            return Err("Paused position changed".into());
        }
        playback.resume()?;
        let resumed = wait(&playback, "resume-progress", |s| {
            s.state == DeviceState::Playing && s.position_frames > paused.position_frames
        })?;
        playback.seek(22_050)?;
        let seeked = wait(&playback, "seek-progress", |s| {
            s.state == DeviceState::Playing && s.position_frames > 22_050
        })?;
        let ended = wait(&playback, "end-completion", |s| {
            s.state == DeviceState::Ended && s.output_stop_acknowledged && s.worker_completed
        })?;
        if ended.position_frames != 44_100 {
            return Err("Unexpected EOF position".into());
        }
        let mut cycles = Vec::new();
        for index in 0..8 {
            playback.play(&path, format)?;
            let active = wait(&playback, "cycle-progress", |s| {
                s.state == DeviceState::Playing && s.position_frames > 256
            })?;
            let before = Instant::now();
            playback.stop()?;
            let stopped = wait(&playback, "cycle-stop-completion", |s| {
                s.state == DeviceState::Stopped && s.output_stop_acknowledged && s.worker_completed
            })?;
            if stopped.position_frames != 0 {
                return Err("Stop did not reset position".into());
            }
            cycles.push(json!({"index":index,"active_position":active.position_frames,"stop_ack_plus_worker_ms":before.elapsed().as_secs_f64()*1000.0,"generation":stopped.generation,"resources":resources()}));
        }
        let idle_before = resources();
        let before = Instant::now();
        thread::sleep(Duration::from_secs(2));
        let stopped = playback.snapshot();
        inspect(&stopped)?;
        if !stopped.output_stop_acknowledged {
            return Err("Stopped output is not acknowledged".into());
        }
        let idle_after = resources();
        Ok(
            json!({"status":"passed","mode":format!("{:?}",mode),"requested_mode":format!("{:?}",info.requested_mode),"actual_mode":format!("{:?}",info.actual_mode),"format":{"rate":info.format.sample_rate,"channels":info.format.channels,"container_bits":info.format.container_bits,"valid_bits":info.format.valid_bits,"mask":info.format.channel_mask,"encoding":format!("{:?}",info.format.encoding)},"buffer_frames":info.buffer_frames,"default_period_hns":info.default_period_hns,"stream_period_hns":info.stream_period_hns,"alignment_retry":info.alignment_retry,"application_gain":0,"input":"generated PCM16 stereo silence at44100Hz,44100frames","first_position":playing.position_frames,"paused_position":paused.position_frames,"resumed_position":resumed.position_frames,"seeked_position":seeked.position_frames,"actual_eof_position":ended.position_frames,"submitted_content_frames":ended.submitted_content_frames,"silence_frames":ended.silent_frames,"starvation_frames":ended.starvation_frames,"padding_frames":ended.padding_frames,"cycles":cycles,"stopped_idle_seconds":before.elapsed().as_secs_f64(),"device_generations":stopped.device_generation,"baseline_resources":baseline_resources,"active_resources":active_resources,"idle_before":idle_before,"idle_after":idle_after}),
        )
    })();
    finish(
        outcome,
        || {
            let result = playback.join();
            eprintln!("M2B_OWNER_JOIN {}", json!({"result":format!("{result:?}")}));
            result
        },
        |report| {
            println!("M2B_PHYSICAL {}", report);
            println!("M2B_POST_JOIN {}", resources());
        },
    )?;
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("The silent physical output diagnostic requires Windows.");
}

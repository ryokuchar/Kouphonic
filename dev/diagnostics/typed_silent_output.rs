//! Opt-in bounded silent Shared stream only. No user media or OS setters.
#[cfg(windows)]
fn main() {
    if let Err(e) = run() {
        eprintln!("{e:?}");
        std::process::exit(1);
    }
}
#[cfg(windows)]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use kouphonic::{
        pcm,
        playback::{
            output_policy as p,
            typed_transport::{Device, native},
        },
    };
    if std::env::args().nth(1).as_deref() != Some("--silent-shared") {
        return Err("requires --silent-shared".into());
    }
    let mut query = p::QueryEndpoint::open(None, 1).map_err(|e| format!("query {e:?}"))?;
    let wire = query.mix_format().map_err(|e| format!("mix {e:?}"))?;
    let d = p::shared_decision(
        query.key().clone(),
        p::Source {
            rate: 48000,
            layout: pcm::Layout::from_mask(3).unwrap(),
            native: pcm::NativeSample::F64,
        },
        p::Preferences::default(),
        wire,
    )
    .map_err(|e| format!("decision {e:?}"))?;
    println!("mode=Shared tuple={:?}", wire.tuple());
    println!("endpoint={}", d.endpoint.id);
    let rejected = native::Opening::acquire(d.clone())
        .map_err(|e| format!("rejection acquire {e:?}"))?
        .initialize_checked(None, || {
            Err(kouphonic::playback::typed_transport::Error::Stale)
        });
    match rejected {
        Ok(output) => {
            output
                .close()
                .map_err(|e| format!("unexpected ready cleanup {e:?}"))?;
            return Err("stale admission unexpectedly became ready".into());
        }
        Err(failure) => {
            println!("post_initialize_rejection={failure:?}");
            if !failure.initialized || failure.cleanup.is_some() {
                return Err("stale admission/cleanup failed".into());
            }
        }
    }
    let opening = native::Opening::acquire(d.clone()).map_err(|e| format!("acquire {e:?}"))?;
    let mut output = opening
        .initialize(None)
        .map_err(|e| format!("initialize {e:?}"))?;
    println!("initialized {:?}", output.info());
    let frames = output.info().buffer_frames;
    let zeros = vec![0; frames * wire.tuple().block_align() as usize];
    output
        .write(frames, &zeros)
        .map_err(|e| format!("prime {e:?}"))?;
    output.start().map_err(|e| format!("start {e:?}"))?;
    let start = std::time::Instant::now();
    let mut writes = 1;
    let mut last = 0;
    while start.elapsed() < std::time::Duration::from_millis(150) {
        if !output.wait(None, 30).map_err(|e| format!("wait {e:?}"))? {
            continue;
        }
        let (ticks, _) = output.clock().map_err(|e| format!("clock {e:?}"))?;
        if ticks < last {
            return Err("clock regressed".into());
        }
        last = ticks;
        let available = output.available().map_err(|e| format!("available {e:?}"))?;
        if available > 0 {
            output
                .write(
                    available,
                    &zeros[..available * wire.tuple().block_align() as usize],
                )
                .map_err(|e| format!("write {e:?}"))?;
            writes += 1;
        }
    }
    output.close().map_err(|e| format!("close {e:?}"))?;
    println!(
        "closed silent_writes={writes} last_clock_ticks={last} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    // Shared has closed before any Exclusive preflight. Never stop other apps.
    let active =
        native::Opening::active_sessions(&d).map_err(|e| format!("exclusive eligibility {e:?}"))?;
    if active != 0 {
        println!("exclusive_back51=SKIPPED competing_active_sessions={active}");
        return Ok(());
    }
    let layout = pcm::Layout::from_mask(63).unwrap();
    let preferences = p::Preferences {
        rate: p::RatePolicy::Fixed(48000),
        encoding: None,
        ..Default::default()
    };
    let mut search = p::Search::new(
        query.key().clone(),
        p::Source {
            rate: 48000,
            layout,
            native: pcm::NativeSample::F64,
        },
        preferences,
        p::Budget::default(),
    )
    .map_err(|e| format!("exclusive search {e:?}"))?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let control = p::Control::new(&cancel);
    let selected = match search.next_supported(&mut query, &control) {
        Ok(decision) => decision,
        Err(error) => {
            println!("exclusive_back51=NOT_INITIALIZED policy={error:?}");
            return Ok(());
        }
    };
    if selected.wire.tuple().layout() != layout {
        println!(
            "exclusive_back51=NOT_INITIALIZED best_permitted_layout={:?}",
            selected.wire.tuple().layout()
        );
        return Ok(());
    }
    search
        .initialization_candidate(query.key(), &control)
        .map_err(|e| format!("exclusive preinit {e:?}"))?;
    let mut exclusive = match native::Opening::acquire(selected.clone())
        .map_err(|e| format!("exclusive acquire {e:?}"))?
        .initialize(None)
    {
        Ok(output) => output,
        Err(error) => {
            println!("exclusive_back51=INITIALIZE_FAILED {error:?}");
            return Err("exclusive initialization failed; no retry or fallback".into());
        }
    };
    println!(
        "exclusive_back51=INITIALIZED tuple={:?} info={:?}",
        selected.wire.tuple(),
        exclusive.info()
    );
    if let Err(primary) = search.initialization_result(
        p::InitResult::Initialized {
            period_hns: exclusive.info().period_hns,
        },
        &control,
    ) {
        let cleanup = exclusive.close();
        return Err(format!("exclusive post-init primary={primary:?} cleanup={cleanup:?}").into());
    }
    let frames = exclusive.info().buffer_frames;
    let zeros = vec![0; frames * selected.wire.tuple().block_align() as usize];
    exclusive
        .write(frames, &zeros)
        .map_err(|e| format!("exclusive prime {e:?}"))?;
    exclusive
        .start()
        .map_err(|e| format!("exclusive start {e:?}"))?;
    let start = std::time::Instant::now();
    let mut writes = 1;
    while start.elapsed() < std::time::Duration::from_millis(100) {
        if exclusive
            .wait(None, 30)
            .map_err(|e| format!("exclusive wait {e:?}"))?
        {
            exclusive
                .write(frames, &zeros)
                .map_err(|e| format!("exclusive write {e:?}"))?;
            writes += 1;
        }
    }
    exclusive
        .close()
        .map_err(|e| format!("exclusive close {e:?}"))?;
    println!(
        "exclusive_back51=CLOSED silent_writes={writes} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Windows only");
    std::process::exit(1);
}

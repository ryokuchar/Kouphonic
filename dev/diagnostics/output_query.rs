//! Opt-in READ-ONLY format queries. Never initializes or opens a render stream.
#[cfg(windows)]
fn main() {
    use kouphonic::{pcm::*, playback::output_policy::*};
    use std::{sync::atomic::AtomicBool, time::Instant};
    if std::env::args().skip(1).collect::<Vec<_>>() != ["--query-only"] {
        eprintln!(
            "Requires --query-only. No rendering, initialization, volume or settings changes."
        );
        std::process::exit(2);
    }
    let ids = match QueryEndpoint::active_render_endpoints() {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("enumeration failed: {e:?}");
            std::process::exit(1);
        }
    };
    println!(
        "query_only=true active_render_endpoints={} initialized_streams=0",
        ids.len()
    );
    if ids.len() > 32 {
        eprintln!("inventory limit; incomplete");
        std::process::exit(1);
    }
    let default = QueryEndpoint::open(None, 1);
    println!(
        "default_endpoint={:?}",
        default.as_ref().map(|d| d.key()).map_err(|e| *e)
    );
    drop(default);
    let mut failures = 0;
    for id in ids {
        let mut endpoint = match QueryEndpoint::open(Some(&id), 1) {
            Ok(e) => e,
            Err(e) => {
                println!("endpoint={id:?} open_error={e:?}");
                failures += 1;
                continue;
            }
        };
        println!("endpoint={:?}", endpoint.key());
        let mix_cancel = AtomicBool::new(false);
        let mix_control = Control::new(&mix_cancel);
        let source = Source {
            rate: 44100,
            layout: Conventional::FiveOneSide.layout(),
            native: NativeSample::F64,
        };
        match query_shared(
            &mut endpoint,
            source,
            Preferences::default(),
            Budget::default(),
            &mix_control,
        ) {
            Ok(decision) => {
                let mix = decision.wire;
                println!("mix_tuple={:?} wire={:02x?}", mix.tuple(), mix.as_bytes());
                println!("shared_decision={decision:?}");
            }
            Err(e) => {
                println!("mix_error={e:?}");
                failures += 1;
            }
        }
        // Query synthetic exact stereo and native side/back 5.1 complete tuples.
        // No claim about other rates, actual initialization or physical channels.
        let start = Instant::now();
        let mut incomplete = false;
        let mut supported_51 = 0;
        let mut probes = 0;
        'tuples: for mask in [3, 63, 1551] {
            for rate in [44100, 48000] {
                for encoding in [
                    Encoding::Float32,
                    Encoding::Float64,
                    Encoding::Pcm16,
                    Encoding::Pcm24,
                    Encoding::Pcm24In32,
                    Encoding::Pcm32,
                ] {
                    for form in [HeaderForm::Extensible, HeaderForm::Basic] {
                        let Ok(tuple) = Tuple::new(rate, mask, encoding, form) else {
                            continue;
                        };
                        if probes >= MAX_PROBES || start.elapsed() >= MAX_ELAPSED {
                            incomplete = true;
                            break 'tuples;
                        }
                        let result = endpoint.exclusive_support(&tuple.wire());
                        probes += 1;
                        println!("query={tuple:?} result={result:?}");
                        if matches!(result, Ok(Support::Supported)) && mask != 3 {
                            supported_51 += 1;
                        }
                        if result.is_err() {
                            failures += 1;
                            incomplete = true;
                            break 'tuples;
                        }
                        if start.elapsed() >= MAX_ELAPSED {
                            incomplete = true;
                            break 'tuples;
                        }
                    }
                }
            }
        }
        println!(
            "matrix_probes={probes} supported_51_tuples={supported_51} incomplete={incomplete} elapsed_us={}",
            start.elapsed().as_micros()
        );
        if incomplete {
            failures += 1;
        }
        if !incomplete {
            let cancel = AtomicBool::new(false);
            let control = Control::new(&cancel);
            let source = Source {
                rate: 44100,
                layout: Conventional::FiveOneSide.layout(),
                native: NativeSample::F32,
            };
            let mut search = Search::new(
                endpoint.key().clone(),
                source,
                Preferences::default(),
                Budget::default(),
            )
            .expect("known source");
            println!(
                "source_follow_provisional={:?}",
                search.next_supported(&mut endpoint, &control)
            );
            println!("source_follow_probes={} initialized=false", search.probes());
        }
    }
    if failures != 0 {
        std::process::exit(1);
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("WASAPI query requires Windows");
    std::process::exit(2);
}

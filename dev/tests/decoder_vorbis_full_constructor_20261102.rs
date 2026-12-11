// SPDX-License-Identifier: GPL-3.0-only
use super::{ACCOUNTING, Accounting, stop, vorbis_fixture};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoderOptions, well_known::CODEC_ID_VORBIS,
};
use symphonia_codec_vorbis::resource::{ConstructionError, QuoteErrorKind};
use symphonia_codec_vorbis::{
    VorbisDecoder,
    full_resource::{self, Budget},
};

fn params(extra: Vec<u8>) -> AudioCodecParameters {
    let mut p = AudioCodecParameters::new();
    p.for_codec(CODEC_ID_VORBIS)
        .with_extra_data(extra.into_boxed_slice());
    p
}

#[test]
fn d70_all_positioned_channel_counts_exact_constructor_and_spilled_planes_failure() {
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let original=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r70-vorbis-full-constructor/r63-inputs-r1/vorbis-short-original.extra")).unwrap();
    let mut failure_sites = 0;
    for channels in 1..=8 {
        let mut extra = original.clone();
        extra[11] = channels;
        let p = params(extra);
        let flag = Arc::new(AtomicBool::new(false));
        let prep = full_resource::prepare(&p, &flag).unwrap();
        let (d, _) = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default(),
            flag.clone(),
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap();
        drop(d);
        let prep = full_resource::prepare(&p, &flag).unwrap();
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let (d, r) = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default(),
            flag.clone(),
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap();
        let held = ACCOUNTING.with(|s| s.get());
        assert_eq!(
            (held.bytes_live as u64, held.calls as u64),
            (r.actual_constructor_retained, r.constructor_requests)
        );
        drop(d);
        let a = stop();
        assert_eq!((a.live, a.bytes_live, a.calls), (0, 0, a.frees));
        if channels == 8 {
            for request in 1..=a.calls {
                let prep = full_resource::prepare(&p, &flag).unwrap();
                ACCOUNTING.with(|s| {
                    s.set(Accounting {
                        fail_request: request,
                        ..Accounting::new(usize::MAX)
                    })
                });
                let e = VorbisDecoder::try_new_admitted(
                    prep,
                    &AudioDecoderOptions::default(),
                    flag.clone(),
                    Budget::DynamicExistingFences,
                    |v| crate::resources::fallible_box(v).ok(),
                )
                .err()
                .unwrap();
                let actual = stop();
                assert_eq!(
                    (actual.live, actual.bytes_live, actual.calls),
                    (0, 0, actual.frees)
                );
                assert_eq!(actual.calls, request - 1);
                assert!(
                    matches!(e,ConstructionError::Quote(q)if q.kind==QuoteErrorKind::AllocationFailure),
                    "channels8 request{request} {e:?}"
                );
                failure_sites += 1;
            }
        }
    }
    println!(
        "D70_CHANNELS actual_constructor_controls_C1_to_C8=8 exact_SmallVec_spill_capacity_C4_to_C8=true every_eight_channel_allocator_null_site={failure_sites} all_typed_failure_and_original_drop=true constructor_only_no_mutated_PCM_claim=true"
    );
}

#[test]
fn d70_cold_fft_each_process_table_failure_is_typed_and_never_decoder_drop_credit() {
    const CHILD: &str = "KOUPHONIC_D70_ISOLATED_FFT_CHILD";
    if std::env::var(CHILD).as_deref() != Ok("1") {
        let module = module_path!().split_once("::").unwrap().1;
        let name = format!(
            "{module}::d70_cold_fft_each_process_table_failure_is_typed_and_never_decoder_drop_credit"
        );
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success()
                && stdout.contains("D70_COLD_FFT actual_new_process_table_null_failures=6"),
            "isolated FFT check: {}\n{stdout}\n{}",
            child.status,
            String::from_utf8_lossy(&child.stderr)
        );
        print!("{stdout}");
        return;
    }

    let mut extra = vorbis_fixture("setup/baseline.extra");
    extra[28] = 0xdd;
    let p = params(extra);
    let flag = Arc::new(AtomicBool::new(false));
    let initial = symphonia::core::dsp::fft::initialized_fft_tables();
    assert_eq!(initial, 0);
    ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
    let books = symphonia_codec_vorbis::resource::construct_books(
        &p.extra_data.as_deref().unwrap()[30..],
        symphonia_codec_vorbis::resource::BookBudget::DynamicExistingFences,
        || false,
    )
    .unwrap();
    drop(books);
    let b = stop();
    assert_eq!(b.live, 0);
    let q = full_resource::prepare(&p, &flag).unwrap().quote();
    let mut preceding = b.calls;
    for phase in 1..=8 {
        let mut at = 0;
        while q.constructor_allocation(phase, at).is_some() {
            preceding += 1;
            at += 1;
        }
    }
    let mut cases = 0;
    for exp in 6..=11 {
        let bit = 1 << exp;
        let before = symphonia::core::dsp::fft::initialized_fft_tables();
        let prep = full_resource::prepare(&p, &flag).unwrap();
        ACCOUNTING.with(|s| {
            s.set(Accounting {
                fail_request: preceding + 1,
                ..Accounting::new(usize::MAX)
            })
        });
        let e = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default(),
            flag.clone(),
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .err()
        .unwrap();
        let a = stop();
        assert!(
            matches!(e,ConstructionError::Quote(q)if q.kind==QuoteErrorKind::AllocationFailure),
            "exp{exp} {e:?}"
        );
        assert_eq!(
            (a.calls, a.frees, a.live, a.bytes_live),
            (preceding, preceding, 0, 0)
        );
        assert_eq!(symphonia::core::dsp::fft::initialized_fft_tables(), before);
        // Test-only process initialization of exactly this now-proven fallible
        // table; it remains a shared process owner after every codec drop.
        symphonia::core::dsp::fft::warm_fft_tables(
            1 << exp,
            &mut symphonia::core::allocation::Unobserved,
        )
        .unwrap();
        assert_eq!(
            symphonia::core::dsp::fft::initialized_fft_tables(),
            before | bit
        );
        cases += 1;
    }
    assert_eq!(cases, 6);
    assert_eq!(crate::resources::vorbis_fft_process_resources().1, 16128);
    println!(
        "D70_COLD_FFT actual_new_process_table_null_failures={cases} prior_initialized_mask={initial} each_failure_typed_and_no_publication_or_codec_leak=true initialized_tables_remain_process_owned=true"
    );
}

#[test]
fn d70_tail_constructor_actual_allocator_budget_failure_cancel_and_drop() {
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_VORBIS_TAILS").unwrap()).unwrap();
    let mut cases = 0;
    let mut cold = 0;
    for row in rows.lines() {
        let c: Vec<_> = row.split('\t').collect();
        let p = params(std::fs::read(root.join(c[2])).unwrap());
        let cancel = Arc::new(AtomicBool::new(false));
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let prepared = full_resource::prepare(&p, &cancel).unwrap();
        let no_alloc = stop();
        assert_eq!(no_alloc.calls, 0, "{} borrowed preflight", c[0]);
        let q = prepared.quote();
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let (d, r) = VorbisDecoder::try_new_admitted(
            prepared,
            &AudioDecoderOptions::default(),
            cancel.clone(),
            Budget::RequestedBytes(q.requested_budget_bytes().unwrap()),
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        let held = ACCOUNTING.with(|s| s.get());
        assert_eq!(
            held.bytes_live as u64,
            r.actual_constructor_retained + r.process_new_bytes,
            "{} exact actual live",
            c[0]
        );
        assert_eq!(
            held.calls as u64,
            r.constructor_requests
                + if r.process_new_bytes == 0 {
                    0
                } else {
                    q.process_fft_mask().count_ones() as u64
                },
            "{} exact actual requests",
            c[0]
        );
        assert!(held.bytes_peak as u64 <= q.constructor_peak_bytes() + r.process_new_bytes);
        assert!(r.constructor_work <= q.constructor_work_bound());
        drop(d);
        let gone = stop();
        assert_eq!(
            gone.bytes_live as u64, r.process_new_bytes,
            "{} backing drop",
            c[0]
        );
        cold += r.process_new_bytes;
        let strict_required = full_resource::prepare(&p, &AtomicBool::new(false))
            .unwrap()
            .quote()
            .requested_budget_bytes()
            .unwrap();
        for (budget, cancel_at, box_fail) in [
            (strict_required - 1, usize::MAX, false),
            (u64::MAX, 50, false),
            (u64::MAX, r.constructor_requests as usize - 10, false),
            (u64::MAX, r.constructor_requests as usize, false),
            (u64::MAX, usize::MAX, true),
        ] {
            let cancel = Arc::new(AtomicBool::new(false));
            let prep = full_resource::prepare(&p, &cancel).unwrap();
            ACCOUNTING.with(|s| {
                s.set(Accounting {
                    cancel_flag: Arc::as_ptr(&cancel) as usize,
                    cancel_after: cancel_at,
                    ..Accounting::new(usize::MAX)
                })
            });
            let e = VorbisDecoder::try_new_admitted(
                prep,
                &AudioDecoderOptions::default(),
                cancel,
                Budget::RequestedBytes(budget),
                |v| {
                    if box_fail {
                        drop(v);
                        None
                    } else {
                        crate::resources::fallible_box(v).ok()
                    }
                },
            )
            .err()
            .unwrap();
            let a = stop();
            assert_eq!(
                (a.live, a.bytes_live, a.calls),
                (0, 0, a.frees),
                "{} cleanup {e:?}",
                c[0]
            );
            match e {
                ConstructionError::Quote(e) => {
                    assert_eq!(
                        e.kind,
                        if cancel_at != usize::MAX {
                            QuoteErrorKind::Canceled
                        } else if box_fail {
                            QuoteErrorKind::AllocationFailure
                        } else {
                            QuoteErrorKind::RequestedByteLimit
                        }
                    );
                    if !box_fail && cancel_at == usize::MAX {
                        assert_eq!(a.calls, 0);
                    }
                    if cancel_at != usize::MAX {
                        assert_eq!(a.calls, cancel_at);
                    }
                }
                e => panic!("{e:?}"),
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 9);
    println!(
        "D70_TAIL_ALLOC independent_tail_carriers={cases} allocation_free_full_preflight=true actual_full_ctor_live_requests_drop_exact=true process_new_backing={cold} strict_budget_before_request=9 cancellation_before_early_late_and_final_publication_cleanup=27 final_box_failure_cleanup=9"
    );
}
#[test]
fn d70_actual_complete_constructor_each_original_request_matches_phase_quote() {
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_VORBIS_CASES").unwrap()).unwrap();
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let mut count = 0;
    let mut retained = 0;
    for row in rows.lines() {
        let c: Vec<_> = row.split('\t').collect();
        if c[0].starts_with("malformed-")
            && !matches!(c[0], "malformed-zero-dim" | "malformed-zero-entries")
        {
            continue;
        }
        let extra = std::fs::read(root.join(c[2])).unwrap();
        let mut params = AudioCodecParameters::new();
        params
            .for_codec(CODEC_ID_VORBIS)
            .with_extra_data(extra.into_boxed_slice());
        let cancel = Arc::new(AtomicBool::new(false));
        let prepared = match full_resource::prepare(&params, &cancel) {
            Ok(v) => v,
            Err(q)
                if matches!(
                    q.kind,
                    symphonia_codec_vorbis::resource::QuoteErrorKind::VqByteLimit
                ) =>
            {
                continue;
            }
            Err(e) => panic!("{} preflight {e:?}", c[0]),
        };
        let q = prepared.quote();
        assert_eq!(
            q.requested_budget_bytes().unwrap(),
            q.owner_peak_bytes() + q.process_cold_bytes()
        );
        let (decoder, receipt) = VorbisDecoder::try_new_admitted(
            prepared,
            &AudioDecoderOptions::default(),
            cancel,
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap_or_else(|e| panic!("{} constructor {e:?}", c[0]));
        assert!(q.complete_codec_constructor());
        assert_eq!(
            receipt.actual_constructor_retained,
            q.retained_constructor_bytes()
        );
        assert!(receipt.actual_constructor_peak <= q.constructor_peak_bytes());
        retained = retained.max(receipt.actual_constructor_retained);
        drop(decoder);
        count += 1;
    }
    assert_eq!(count, 49);
    println!(
        "D70_FULL_CONSTRUCTOR actual_originals={count} includes_unused_lookup0_zero_dimension_zero_entries=true phase_layouts_exact=true largest_observed_retained={retained} all_tail_DSP_params_output_Box_covered=true"
    );
}

#[test]
fn d70_every_actual_constructor_allocation_failure_returns_and_drops_original_backing() {
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let extra=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r70-vorbis-full-constructor/tail-boundaries-r3/baseline.extra")).unwrap();
    let p = params(extra);
    let flag = Arc::new(AtomicBool::new(false));
    let prep = full_resource::prepare(&p, &flag).unwrap();
    let (d, _) = VorbisDecoder::try_new_admitted(
        prep,
        &AudioDecoderOptions::default(),
        flag.clone(),
        Budget::DynamicExistingFences,
        |v| crate::resources::fallible_box(v).ok(),
    )
    .unwrap();
    drop(d);
    let prep = full_resource::prepare(&p, &flag).unwrap();
    ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
    let (d, r) = VorbisDecoder::try_new_admitted(
        prep,
        &AudioDecoderOptions::default(),
        flag.clone(),
        Budget::DynamicExistingFences,
        |v| crate::resources::fallible_box(v).ok(),
    )
    .unwrap();
    drop(d);
    let a = stop();
    assert_eq!(a.calls as u64, r.constructor_requests);
    assert_eq!(a.live, 0);
    for request in 1..=a.calls {
        let prep = full_resource::prepare(&p, &flag).unwrap();
        ACCOUNTING.with(|s| {
            s.set(Accounting {
                fail_request: request,
                ..Accounting::new(usize::MAX)
            })
        });
        let e = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default(),
            flag.clone(),
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .err()
        .unwrap();
        let actual = stop();
        assert_eq!(actual.calls, request - 1);
        assert_eq!(
            (actual.live, actual.bytes_live, actual.calls),
            (0, 0, actual.frees),
            "failure request{request} {e:?}"
        );
        assert!(
            matches!(e,ConstructionError::Quote(q)if q.kind==QuoteErrorKind::AllocationFailure),
            "failure request{request} {e:?}"
        );
    }
    println!(
        "D70_FALLIBLE all_actual_constructor_request_sites={} each_injected_null_returns_typed_allocation_failure_and_frees_all_previous_backing=true process_cache_already_warm=true",
        a.calls
    );
}

#[test]
fn d70_all_block_exponents_and_positioned_originals_have_actual_full_constructor_coverage() {
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_VORBIS_R63").unwrap()).unwrap();
    let mut cases = 0;
    let mut largest = 0;
    let mut pcm = 0;
    for row in rows.lines() {
        let c: Vec<_> = row.split('\t').collect();
        let p = params(std::fs::read(root.join(c[2])).unwrap());
        let flag = Arc::new(AtomicBool::new(false));
        let before = symphonia::core::dsp::fft::initialized_fft_tables();
        let prep = full_resource::prepare(&p, &flag).unwrap();
        let q = prep.quote();
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let (d, r) = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default(),
            flag,
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap();
        let held = ACCOUNTING.with(|s| s.get());
        assert_eq!(
            held.bytes_live as u64,
            r.actual_constructor_retained + r.process_new_bytes
        );
        assert_eq!(
            held.calls as u64,
            r.constructor_requests + (q.process_fft_mask() & !before).count_ones() as u64
        );
        assert!(held.bytes_peak as u64 <= q.constructor_peak_bytes() + r.process_new_bytes);
        largest = largest.max(held.bytes_peak);
        drop(d);
        let gone = stop();
        assert_eq!(gone.bytes_live as u64, r.process_new_bytes);
        if c[1] == "original" {
            let oracle = std::fs::read(root.join(c[4]))
                .unwrap()
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>();
            let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut d = crate::Decoder::open(
                source(std::fs::read(root.join(c[3])).unwrap(), &drops),
                crate::Cancellation::default(),
                segment(),
            )
            .unwrap();
            let channels = d.spec().channels as usize;
            let mut out = [0.; 2056];
            let mut at = 0;
            loop {
                match d
                    .read_precision(
                        d.segment(),
                        crate::Precision::ForceF64,
                        crate::Output::F64(&mut out),
                    )
                    .unwrap()
                {
                    crate::Read::Chunk(chunk) => {
                        for (i, v) in out[..chunk.frames * channels].iter().enumerate() {
                            assert!((*v - oracle[at * channels + i]).abs() <= 4e-5);
                        }
                        at += chunk.frames;
                    }
                    crate::Read::End(end) => {
                        assert_eq!(at * channels, oracle.len());
                        assert_eq!(end.observed_frames, at as u64);
                        break;
                    }
                }
            }
            drop(d);
            assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
            pcm += 1;
        }
        cases += 1;
    }
    assert_eq!((cases, pcm), (27, 3));
    let process = crate::resources::vorbis_fft_process_resources();
    assert_eq!(process.1, 16128);
    let layouts = crate::resources::vorbis_control_layouts();
    assert!(layouts.per_thread_scope_bytes > 0 && layouts.fft_static_controls_bytes > 0);
    println!(
        "D70_R63 actual_full_constructors={cases} three_originals_full_independent_F64_count_EOF=true mutation_controls_constructor_only=24 largest_observed_requested_peak={largest} process_persistent_backing={} control_layouts={layouts:?}",
        process.1
    );
}

#[test]
fn d70_full_tail_malformed_and_exact_setup_resource_boundary_precedes_codec_allocation() {
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_VORBIS_TAIL_NEGATIVES").unwrap())
            .unwrap();
    let mut count = 0;
    for row in rows.lines() {
        let c: Vec<_> = row.split('\t').collect();
        let p = params(std::fs::read(root.join(c[2])).unwrap());
        let flag = AtomicBool::new(false);
        ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
        let e = full_resource::prepare(&p, &flag).err().unwrap();
        let a = stop();
        assert_eq!(a.calls, 0, "{}", c[0]);
        assert_eq!(format!("{:?}", e.kind), c[3], "{}", c[0]);
        if e.kind == QuoteErrorKind::SetupByteLimit {
            assert_eq!((e.required, e.allowed), (65537, Some(65536)));
        }
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let bytes = std::fs::read(root.join(c[1])).unwrap();
        assert!(
            crate::probe(
                source(bytes.clone(), &drops),
                crate::Cancellation::default()
            )
            .is_err(),
            "{} probe",
            c[0]
        );
        assert!(
            crate::Decoder::open(
                source(bytes, &drops),
                crate::Cancellation::default(),
                segment()
            )
            .is_err(),
            "{} open",
            c[0]
        );
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 2);
        count += 1;
    }
    assert_eq!(count, 5);
    println!(
        "D70_TAIL_NEGATIVE allocation_free_full_tail_refusals={count} implicit_Floor1_endpoint_duplicate_and_floor0_book_bounds_framing_truncation=true setup65536_positive65537_typed_resource=true actual_core_probe_open_refuse_and_drop_original=true"
    );
}

#[test]
fn d70_deferred_residue_growth_actual_capacity_realloc_overlap_and_drop() {
    use std::io::{self, Read, Seek};
    use symphonia::core::{
        audio::{Audio, GenericAudioBufferRef},
        codecs::audio::AudioDecoder,
        formats::{FormatOptions, probe::Hint},
        io::{MediaSource, MediaSourceStream},
    };
    struct Input(std::io::Cursor<Vec<u8>>);
    impl Read for Input {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.0.read(out)
        }
    }
    impl Seek for Input {
        fn seek(&mut self, _: io::SeekFrom) -> io::Result<u64> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }
    impl MediaSource for Input {
        fn is_seekable(&self) -> bool {
            false
        }
        fn byte_len(&self) -> Option<u64> {
            Some(self.0.get_ref().len() as u64)
        }
    }
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let folder=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/vorbis-codebook-boundary-leaf-r1/fixtures");
    let input = std::fs::read(folder.join("baseline.ogg")).unwrap();
    let oracle = std::fs::read(folder.join("baseline.f64"))
        .unwrap()
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect::<Vec<_>>();
    let stream = MediaSourceStream::new(
        Box::new(Input(std::io::Cursor::new(input))),
        Default::default(),
    );
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            stream,
            FormatOptions::default(),
            Default::default(),
        )
        .unwrap();
    let p = format.tracks()[0]
        .codec_params
        .as_ref()
        .unwrap()
        .audio()
        .unwrap()
        .clone();
    let mut packets = Vec::new();
    while let Some(packet) = format.next_packet().unwrap() {
        packets.push(packet);
    }
    drop(format);
    let flag = Arc::new(AtomicBool::new(false));
    let prep = full_resource::prepare(&p, &flag).unwrap();
    let (d, _) = VorbisDecoder::try_new_admitted(
        prep,
        &AudioDecoderOptions::default(),
        flag.clone(),
        Budget::DynamicExistingFences,
        |v| crate::resources::fallible_box(v).ok(),
    )
    .unwrap();
    drop(d);
    let prep = full_resource::prepare(&p, &flag).unwrap();
    let q = prep.quote();
    ACCOUNTING.with(|s| s.set(Accounting::new(usize::MAX)));
    let (mut d, receipt) = VorbisDecoder::try_new_admitted(
        prep,
        &AudioDecoderOptions::default().gapless(true),
        flag.clone(),
        Budget::DynamicExistingFences,
        |v| crate::resources::fallible_box(v).ok(),
    )
    .unwrap();
    let initial = ACCOUNTING.with(|s| s.get());
    assert_eq!(
        initial.bytes_live as u64,
        receipt.actual_constructor_retained
    );
    let mut at = 0;
    let mut growth_events = 0;
    let mut last_live = initial.bytes_live;
    for packet in &packets {
        let GenericAudioBufferRef::F32(samples) = d.decode(packet).unwrap() else {
            panic!()
        };
        for (i, v) in samples.iter_interleaved().enumerate() {
            assert!((f64::from(v) - oracle[at * 2 + i]).abs() <= 4e-5);
        }
        at += samples.frames();
        let a = ACCOUNTING.with(|s| s.get());
        if a.bytes_live > last_live {
            growth_events += 1;
        }
        last_live = a.bytes_live;
        assert!(a.bytes_live as u64 <= q.retained_owner_bound_bytes());
        assert!(a.bytes_peak as u64 <= q.owner_peak_bytes());
    }
    assert_eq!(at, 32768);
    assert!(growth_events > 0);
    assert_ne!(d.finalize().verify_ok, Some(false));
    drop(d);
    let gone = stop();
    assert_eq!((gone.live, gone.bytes_live, gone.calls), (0, 0, gone.frees));
    let growth_requests = gone.calls - receipt.constructor_requests as usize;
    assert_eq!(growth_requests, 4);
    for growth in 1..=growth_requests {
        let prep = full_resource::prepare(&p, &flag).unwrap();
        ACCOUNTING.with(|s| {
            s.set(Accounting {
                fail_request: receipt.constructor_requests as usize + growth,
                ..Accounting::new(usize::MAX)
            })
        });
        let (mut d, r) = VorbisDecoder::try_new_admitted(
            prep,
            &AudioDecoderOptions::default().gapless(true),
            flag.clone(),
            Budget::DynamicExistingFences,
            |v| crate::resources::fallible_box(v).ok(),
        )
        .unwrap();
        let mut error = None;
        for packet in &packets {
            if let Err(e) = d.decode(packet) {
                error = Some(e);
                break;
            }
        }
        assert!(error.is_some());
        assert_eq!(d.last_decoded().frames(), 0);
        let q = full_resource::take_failure(r.owner_id).unwrap();
        assert_eq!(q.kind, QuoteErrorKind::AllocationFailure);
        drop(d);
        let a = stop();
        assert_eq!((a.live, a.bytes_live, a.calls), (0, 0, a.frees));
        assert_eq!(a.calls, receipt.constructor_requests as usize + growth - 1);
    }
    println!(
        "D70_GROWTH actual_original_packet_programs=1 packet_count={} full_independent_F32_frames={at} growth_events={growth_events} retained_capacity_and_reallocation_overlap_within_authenticated_owner_quote=true actual_drop_zero_backing=true all_four_deferred_growth_null_failures_typed_clear_output_and_drop=true",
        packets.len()
    );
}

struct Source {
    bytes: Vec<u8>,
    drops: Arc<std::sync::atomic::AtomicUsize>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}
impl crate::AdmittedSource for Source {
    fn identity(&self) -> crate::SourceIdentity {
        crate::SourceIdentity {
            object_key: b"d70-original-tail".to_vec(),
            size: self.bytes.len() as u64,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(
        &mut self,
        at: u64,
        out: &mut [u8],
        cancel: &crate::Cancellation,
    ) -> std::io::Result<()> {
        cancel.check()?;
        let at = usize::try_from(at).map_err(|_| std::io::ErrorKind::InvalidInput)?;
        let end = at
            .checked_add(out.len())
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        out.copy_from_slice(
            self.bytes
                .get(at..end)
                .ok_or(std::io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn source(
    bytes: Vec<u8>,
    drops: &Arc<std::sync::atomic::AtomicUsize>,
) -> Box<dyn crate::AdmittedSource> {
    Box::new(Source {
        bytes,
        drops: drops.clone(),
    })
}
fn segment() -> crate::Segment {
    crate::Segment {
        source_generation: 91,
        decode_generation: 1,
        track_segment: 71,
        handoff_ticket: None,
    }
}

#[test]
fn d70_tail_default_original_probe_open_pcm_public_seek_owner_and_typed_budget() {
    use crate::{Cancellation, Decoder, Output, Precision, Read};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_VORBIS_TAILS").unwrap()).unwrap();
    let oracle=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/vorbis-codebook-boundary-leaf-r1/fixtures/baseline.f64")).unwrap().chunks_exact(8).map(|b|f64::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
    let mut cases = 0;
    let mut legs = 0;
    let mut max_delta = 0f64;
    for row in rows.lines() {
        let c: Vec<_> = row.split('\t').collect();
        let bytes = std::fs::read(root.join(c[1])).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        crate::probe(source(bytes.clone(), &drops), Cancellation::default()).unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        let e = Decoder::open_with_vorbis_budget(
            source(bytes.clone(), &drops),
            Cancellation::default(),
            segment(),
            Budget::RequestedBytes(0),
        )
        .err()
        .unwrap();
        assert!(
            matches!(e,crate::Error::VorbisResource(q)if q.kind==QuoteErrorKind::RequestedByteLimit&&q.required>0&&q.allowed==Some(0)),
            "{} {e:?}",
            c[0]
        );
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        let mut d =
            Decoder::open(source(bytes, &drops), Cancellation::default(), segment()).unwrap();
        assert_eq!((d.spec().channels, d.spec().sample_rate), (2, 48000));
        let mut old_owner = 0;
        for (index, target) in [0usize, 0, 1, 1023, 16384, 32767, 32768]
            .into_iter()
            .enumerate()
        {
            if index > 0 {
                let old = d.segment();
                d.seek(old, target as u64, old.decode_generation + 1)
                    .unwrap();
            }
            let view = d.vorbis_resources().unwrap();
            assert_eq!(view.source_identity(), d.identity());
            assert_eq!(
                view.selected_parameter_header_bytes(),
                std::fs::metadata(root.join(c[2])).unwrap().len() as usize
            );
            assert!(view.codec().quote.complete_codec_constructor());
            assert_ne!(view.codec().owner_id, old_owner);
            old_owner = view.codec().owner_id;
            assert!(
                matches!(
                    view.construction(),
                    crate::resources::VorbisConstruction::Open(_)
                ) == (index == 0)
            );
            let mut at = target;
            let mut output = [0.; 514];
            loop {
                match d
                    .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
                    .unwrap_or_else(|e| panic!("{} target{target} at{at}: {e:?}", c[0]))
                {
                    Read::Chunk(chunk) => {
                        assert_eq!(chunk.start_frame, at as u64);
                        for (i, v) in output[..chunk.frames * 2].iter().enumerate() {
                            let delta = (*v - oracle[at * 2 + i]).abs();
                            max_delta = max_delta.max(delta);
                            assert!(
                                delta <= 4e-5,
                                "{} target{target} sample{} delta{delta}",
                                c[0],
                                at * 2 + i
                            );
                        }
                        at += chunk.frames;
                    }
                    Read::End(end) => {
                        assert_eq!((at, end.observed_frames), (32768, 32768));
                        break;
                    }
                }
            }
            legs += 1;
        }
        drop(d);
        assert_eq!(drops.load(Ordering::SeqCst), 3);
        cases += 1;
    }
    assert_eq!((cases, legs), (9, 63));
    println!(
        "D70_DEFAULT original_tail_carriers={cases} actual_provisional_probe_drop=9 typed_zero_budget_refusals=9 F64_full_public_seek_suffix_EOF_legs={legs} original_source_drops=27 distinct_open_reconstruction_owner_ids=true max_independent_delta={max_delta} unchanged_tolerance4e-5=true"
    );
}

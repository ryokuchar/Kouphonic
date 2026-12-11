//! CRC-zero-prefix candidate framing: independent exact PCM and bounded work.
use super::*;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    thread,
};

#[derive(Clone, Deserialize)]
struct Case {
    name: String,
    file: String,
    oracle: String,
    bits: u16,
    channels: u16,
    rate: u32,
    frames: u64,
    targets: Vec<u64>,
    valid: bool,
    variable: bool,
    blocks: Vec<u64>,
    #[serde(default)]
    injections: Vec<Injection>,
}
#[derive(Clone, Deserialize)]
struct Injection {
    real_frame: usize,
    real_start: u64,
    offset: u64,
    prefix_bytes: u64,
}
#[derive(Deserialize)]
struct Manifest {
    cases: Vec<Case>,
}
fn root() -> PathBuf {
    crate::test_support::fixture_path("dev/target/flac-boundary-fixtures")
}
fn cases() -> Vec<Case> {
    serde_json::from_slice::<Manifest>(
        &fs::read(root().join("manifest.json"))
            .expect("Run python dev/scripts/generate-flac-boundary-fixtures.py first"),
    )
    .unwrap()
    .cases
}
fn case(name: &str) -> Case {
    cases().into_iter().find(|case| case.name == name).unwrap()
}
fn token() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn open(case: &Case) -> Decoder {
    open_at(case, root().join(&case.file))
}
fn open_at(case: &Case, path: PathBuf) -> Decoder {
    let decoder = Decoder::open(&path, token()).unwrap();
    assert_eq!(
        decoder.format(),
        DecoderFormat {
            sample_rate: case.rate,
            channels: case.channels,
            bits_per_sample: case.bits,
            total_frames: case.frames,
        }
    );
    decoder
}

#[derive(Deserialize)]
struct DirectCase {
    #[serde(flatten)]
    case: Case,
    // Required here; the ordinary malformed corpus may legitimately omit it.
    injections: Vec<Injection>,
}
#[derive(Deserialize)]
struct NativeLimitations {
    root: PathBuf,
    cases: Vec<DirectCase>,
}
// Identities from the preserved thirteen-case / thirty-six-pair corpus.
type DirectPair = (usize, u64, u64, u64);
const DIRECT_CASES: &[(&str, &[DirectPair])] = &[
    (
        "small-8-2-fixed-matching",
        &[
            (0, 0, 563, 521),
            (4, 16384, 33379, 521),
            (6, 24576, 49787, 521),
        ],
    ),
    (
        "small-16-1-fixed-matching",
        &[
            (0, 0, 563, 521),
            (4, 16384, 33375, 521),
            (6, 24576, 49781, 521),
        ],
    ),
    (
        "small-16-1-variable-matching",
        &[(3, 4369, 9337, 523), (4, 37137, 74886, 523)],
    ),
    (
        "small-24-3-fixed-matching",
        &[
            (0, 0, 563, 521),
            (4, 16384, 148071, 521),
            (6, 24576, 221825, 521),
        ],
    ),
    (
        "small-24-3-variable-matching",
        &[(3, 4369, 39926, 523), (4, 37137, 334853, 523)],
    ),
    (
        "small-32-4-variable-matching",
        &[(3, 4369, 70512, 523), (4, 37137, 594816, 523)],
    ),
    (
        "large-8-8-fixed",
        &[
            (0, 0, 563, 521),
            (160, 655360, 5246356, 522),
            (318, 1302528, 10426702, 522),
        ],
    ),
    (
        "large-8-8-variable",
        &[
            (0, 0, 563, 521),
            (144, 663552, 5311990, 524),
            (286, 1320960, 10574236, 524),
        ],
    ),
    (
        "large-16-6-variable",
        &[
            (0, 0, 563, 521),
            (96, 442368, 5310790, 524),
            (190, 878592, 10547264, 524),
        ],
    ),
    (
        "large-24-6-fixed",
        &[
            (0, 0, 563, 521),
            (72, 294912, 5310131, 521),
            (141, 577536, 10398481, 522),
        ],
    ),
    (
        "large-24-6-variable",
        &[
            (0, 0, 563, 521),
            (64, 294912, 5310182, 524),
            (126, 583680, 10509184, 524),
        ],
    ),
    (
        "large-32-8-fixed",
        &[
            (0, 0, 563, 521),
            (40, 163840, 5244163, 521),
            (78, 319488, 10225583, 521),
        ],
    ),
    (
        "large-32-8-variable",
        &[
            (0, 0, 563, 521),
            (36, 165888, 5309722, 524),
            (70, 325632, 10422244, 524),
        ],
    ),
];

fn direct_manifest(bytes: &[u8]) -> Result<NativeLimitations, String> {
    let manifest: NativeLimitations = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if manifest.cases.len() != DIRECT_CASES.len() {
        return Err("direct corpus case count".into());
    }
    let mut names = std::collections::BTreeSet::new();
    let mut pairs = 0;
    for direct in &manifest.cases {
        let case = &direct.case;
        let expected = DIRECT_CASES
            .iter()
            .find(|(name, _)| *name == case.name)
            .ok_or("direct corpus case identity")?
            .1;
        if !names.insert(&case.name)
            || direct.injections.is_empty()
            || direct.injections.len() != expected.len()
        {
            return Err("direct corpus missing/duplicate work".into());
        }
        let mut identities = std::collections::BTreeSet::new();
        for injection in &direct.injections {
            let identity = (
                injection.real_frame,
                injection.real_start,
                injection.offset,
                injection.prefix_bytes,
            );
            if !identities.insert(identity) || !expected.contains(&identity) {
                return Err("direct corpus pair identity".into());
            }
        }
        pairs += identities.len();
    }
    if pairs != 36 {
        return Err("direct corpus pair count".into());
    }
    Ok(manifest)
}
fn direct_manifest_bytes() -> Vec<u8> {
    fs::read(crate::test_support::fixture_path(
        "dev/artifacts/m2s-r7-boundary-author-20261010/native-framing-limitations-manifest.json",
    ))
    .unwrap()
}
#[test]
fn direct_corpus_admission_rejects_absent_empty_duplicate_and_changed_identities() {
    let bytes = direct_manifest_bytes();
    let original: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(direct_manifest(&bytes).unwrap().cases.len(), 13);
    let reject = |value: &serde_json::Value| {
        assert!(direct_manifest(&serde_json::to_vec(value).unwrap()).is_err());
    };
    let mut absent = original.clone();
    for case in absent["cases"].as_array_mut().unwrap() {
        case.as_object_mut().unwrap().remove("injections");
    }
    reject(&absent);
    let mut empty = original.clone();
    empty["cases"][0]["injections"] = serde_json::json!([]);
    reject(&empty);
    let mut duplicate = original.clone();
    duplicate["cases"][0]["injections"][1] = duplicate["cases"][0]["injections"][0].clone();
    reject(&duplicate);
    let mut changed = original.clone();
    changed["cases"][0]["injections"][0]["offset"] = serde_json::json!(564);
    reject(&changed);
    let mut duplicate_case = original.clone();
    duplicate_case["cases"][1] = duplicate_case["cases"][0].clone();
    reject(&duplicate_case);
    let mut missing_case = original.clone();
    missing_case["cases"].as_array_mut().unwrap().pop();
    reject(&missing_case);
}
#[test]
fn nominal_matching_false_prefix_rejects_direct_native_candidate_but_real_frame_passes() {
    // Preflight every identity before any media open or native submission.
    let limitations = direct_manifest(&direct_manifest_bytes()).unwrap();
    let mut records = Vec::new();
    for direct in limitations.cases {
        let mut case = direct.case;
        case.injections = direct.injections;
        // The native parser may reject the retained source during open. Open
        // the corresponding healthy construction, then retarget only the
        // cfg(test) owner file for direct frame validation, without parser use.
        let healthy = if case.name.starts_with("small-") {
            case.file.replace("-matching", "-inconsistent")
        } else {
            case.file.clone()
        };
        let mut owner = open_at(&case, root().join(healthy));
        let source =
            File::open(crate::test_support::fixture_path(&limitations.root).join(&case.file))
                .unwrap();
        owner.native.source.projection.audio_len =
            source.metadata().unwrap().len() - owner.native.source.projection.audio_offset;
        owner.native.source.file = source;
        for injection in &case.injections {
            let begin = injection.offset - injection.prefix_bytes;
            let number = if case.variable {
                injection.real_start
            } else {
                injection.real_frame as u64
            };
            let number_bytes = [128, 2048, 65536, 2097152, 67108864, 2147483648, u64::MAX]
                .iter()
                .position(|limit| number < *limit)
                .unwrap() as u64
                + 1;
            let count = case.blocks[injection.real_frame];
            let end = begin
                + 7
                + number_bytes
                + u64::from(case.channels) * (1 + count * u64::from(case.bits) / 8)
                + 2;
            let before = owner.work();
            assert!(
                !owner
                    .validate_flac_candidate_for_test(begin, injection.offset)
                    .unwrap(),
                "{} frame{} false PCM prefix passed",
                case.name,
                injection.real_frame
            );
            assert!(
                owner.validate_flac_candidate_for_test(begin, end).unwrap(),
                "{} frame{} genuine encoded frame rejected",
                case.name,
                injection.real_frame
            );
            let work = delta(owner.work(), before);
            bounded(&case, injection.real_start, work);
            records.push(serde_json::json!({"name":case.name,"frame":injection.real_frame,"work":work_json(work)}));
        }
    }
    assert_eq!(records.len(), 36, "performed direct false/real pairs");
    println!(
        "M2S_FLAC_BOUNDARY_DIRECT {}",
        serde_json::json!({"construction_valid_native_parser_gaps":13,
        "candidate_pairs":records.len(),"records":records,
        "scope":"Direct complete-frame native validation; does not claim ordinary native parser playback/seek supports these sources"})
    );
}
fn probe(case: &Case, owner: &mut Decoder, from: u64, count: u64) {
    let channels = usize::from(case.channels);
    let mut output = vec![f32::NAN; 137 * channels];
    let mut bytes = vec![0; output.len() * 4];
    let mut oracle = File::open(root().join(&case.oracle)).unwrap();
    oracle
        .seek(SeekFrom::Start(from * channels as u64 * 4))
        .unwrap();
    let end = from + count.min(case.frames - from);
    let mut cursor = from;
    while cursor < end {
        let count = (end - cursor).min(137) as usize;
        let got = owner
            .read(&mut output[..count * channels])
            .unwrap_or_else(|error| panic!("{} read frame{cursor}: {error}", case.name));
        assert_eq!(got, count, "{} early EOF frame{cursor}", case.name);
        oracle.read_exact(&mut bytes[..got * channels * 4]).unwrap();
        for (index, sample) in output[..got * channels].iter().enumerate() {
            assert_eq!(
                sample.to_bits(),
                u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap()),
                "{} frame{} channel{}",
                case.name,
                cursor + (index / channels) as u64,
                index % channels
            );
        }
        cursor += got as u64;
        assert_eq!(owner.position(), cursor);
    }
    if end == case.frames {
        assert_eq!(owner.read(&mut output).unwrap(), 0);
        assert!(owner.decoder_eof, "{} actual native EOF", case.name);
        assert_eq!(owner.read(&mut output).unwrap(), 0);
    }
}
fn delta(after: DecoderWork, before: DecoderWork) -> DecoderWork {
    after.since(before)
}
fn bounded(case: &Case, target: u64, work: DecoderWork) {
    assert!(
        work.file_bytes_read <= 16 * 1024 * 1024,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.read_calls <= 1024,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.frames_decoded <= 196_608,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.validation_attempts <= 64,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.validation_frames_decoded <= 64 * 65_536,
        "{} target{target}: {work:?}",
        case.name
    );
}
fn seek(case: &Case, owner: &mut Decoder, target: u64) -> DecoderWork {
    let before = owner.work();
    owner.seek_frame(target).unwrap_or_else(|error| {
        panic!(
            "{} seek{target}: {error}; {:?}",
            case.name,
            delta(owner.work(), before)
        )
    });
    assert_eq!(owner.position(), target);
    let work = delta(owner.work(), before);
    bounded(case, target, work);
    probe(case, owner, target, 137);
    work
}
fn work_json(work: DecoderWork) -> serde_json::Value {
    serde_json::json!({"bytes":work.file_bytes_read,"reads":work.read_calls,
        "packets":work.packets_read,"ordinary_received_frames":work.frames_decoded,
        "validation_received_frames":work.validation_frames_decoded,"validation_native_attempts":work.validation_attempts,
        "total_received_frames":work.frames_decoded+work.validation_frames_decoded})
}

#[test]
fn original_r7_complete_stream_fresh_origins_and_reused_forward_backward_eof() {
    let case = case("crc-zero-prefix-false-header");
    let mut owner = open(&case);
    probe(&case, &mut owner, 0, case.frames);
    let targets = [0, 1, case.frames / 2, case.frames - 1, case.frames];
    let mut observations = Vec::new();
    for &target in &targets {
        let mut fresh = open(&case);
        let work = seek(&case, &mut fresh, target);
        observations.push(serde_json::json!({"fresh":true,"target":target,"work":work_json(work)}));
    }
    for target in targets.into_iter().chain(targets.into_iter().rev()) {
        let work = seek(&case, &mut owner, target);
        observations
            .push(serde_json::json!({"fresh":false,"target":target,"work":work_json(work)}));
    }
    println!(
        "M2S_FLAC_R7 {}",
        serde_json::json!({"exact_seeks":observations.len(),"observations":observations})
    );
}

#[test]
fn boundary_depth_channel_strategy_matrix_full_oracle_fresh_reused_and_actual_eof() {
    let mut records = Vec::new();
    for case in cases().into_iter().filter(|case| case.valid) {
        let mut owner = open(&case);
        probe(&case, &mut owner, 0, case.frames);
        let mut observations = Vec::new();
        for &target in &case.targets {
            let work = seek(&case, &mut owner, target);
            observations
                .push(serde_json::json!({"fresh":false,"target":target,"work":work_json(work)}));
        }
        for &target in case.targets.iter().rev() {
            let work = seek(&case, &mut owner, target);
            observations
                .push(serde_json::json!({"fresh":false,"target":target,"work":work_json(work)}));
        }
        for target in [
            0,
            1,
            case.frames / 2,
            case.frames - 17,
            case.frames - 1,
            case.frames,
        ] {
            let mut fresh = open(&case);
            let work = seek(&case, &mut fresh, target);
            observations
                .push(serde_json::json!({"fresh":true,"target":target,"work":work_json(work)}));
        }
        println!(
            "M2S_FLAC_BOUNDARY_CASE {}",
            serde_json::json!({"name":case.name,"seeks":observations.len()})
        );
        records.push(serde_json::json!({"name":case.name,"observations":observations}));
    }
    assert_eq!(records.len(), 19);
    println!(
        "M2S_FLAC_BOUNDARY {}",
        serde_json::json!({"valid_cases":records.len(),"records":records,
        "oracle":"Independent exact interleaved f32, bounded137-frame buffers; actual native EOF"})
    );
}

#[test]
fn original_r6_local_duplicate_still_rejects_before_successful_first_output() {
    let case = case("malformed-gap");
    for target in [12_288, 16_384, 16_385] {
        for reused in [false, true] {
            let mut owner = open(&case);
            if reused {
                probe(&case, &mut owner, 0, 137);
            }
            let before = owner.work();
            if owner.seek_frame(target).is_ok() {
                let mut output = [f32::NAN; 1];
                assert!(
                    owner.read(&mut output).is_err(),
                    "R6 target{target} returned successful PCM or clean EOF"
                );
            }
            bounded(&case, target, delta(owner.work(), before));
        }
    }
    let mut owner = open(&case);
    let mut output = [f32::NAN; 137];
    loop {
        match owner.read(&mut output) {
            Err(_) => break,
            Ok(0) => panic!("R6 malformed source reached clean EOF"),
            Ok(_) => {}
        }
    }
}

#[test]
fn crc_zero_prefix_search_active_read_cancellation_joins_owner() {
    use crate::playback::test_hooks::Gate;
    for (name, validation) in [
        ("crc-zero-prefix-false-header", false),
        ("large-32-8-variable", false),
        ("crc-zero-prefix-false-header", true),
    ] {
        let case = case(name);
        let cancel = token();
        let mut owner = Decoder::open(&root().join(&case.file), cancel.clone()).unwrap();
        let before = owner.work();
        let gate = Arc::new(Gate::default());
        let hold = gate.arm();
        if validation {
            owner.native.source.seek_validation_gate = Some(gate.clone());
        } else {
            owner.native.source.seek_read_gate = Some(gate.clone());
        }
        let target = case.frames / 2;
        let worker = thread::spawn(move || {
            let result = owner.seek_frame(target);
            let work = delta(owner.work(), before);
            drop(owner);
            (result, work)
        });
        let start = Instant::now();
        while !gate.reached.load(Ordering::Acquire)
            && !worker.is_finished()
            && start.elapsed() < Duration::from_secs(10)
        {
            thread::yield_now();
        }
        let reached = gate.reached.load(Ordering::Acquire);
        cancel.store(true, Ordering::Release);
        drop(hold);
        let (result, work) = worker.join().unwrap();
        assert!(reached, "{} did not reach active read", case.name);
        assert!(matches!(result, Err(DecoderError::Canceled)), "{result:?}");
        bounded(&case, target, work);
        if validation {
            assert!(work.validation_attempts > 0);
        }
    }
}

#[cfg(windows)]
fn resources() -> (usize, usize, u32, u64, usize, usize) {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let (mut handles, mut creation, mut exit) = (0, Default::default(), Default::default());
    let (mut kernel, mut user) = (
        windows_sys::Win32::Foundation::FILETIME::default(),
        windows_sys::Win32::Foundation::FILETIME::default(),
    );
    unsafe {
        assert_ne!(
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                counters.cb
            ),
            0
        );
        assert_ne!(GetProcessHandleCount(GetCurrentProcess(), &mut handles), 0);
        assert_ne!(
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user
            ),
            0
        );
    }
    let ticks = |value: windows_sys::Win32::Foundation::FILETIME| {
        (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
    };
    (
        counters.PrivateUsage,
        counters.WorkingSetSize,
        handles,
        ticks(kernel) + ticks(user),
        counters.PeakPagefileUsage,
        counters.PeakWorkingSetSize,
    )
}

#[test]
#[cfg(windows)]
#[ignore = "fresh-process boundary work/memory observation; no native allocation peak or sustained acceptance"]
fn boundary_native_validation_resource_diagnostic() {
    let mut records = Vec::new();
    for name in [
        "crc-zero-prefix-false-header",
        "small-24-3-variable-inconsistent",
        "large-16-6-fixed",
        "large-32-8-variable",
    ] {
        let case = case(name);
        let mut reused = open(&case);
        seek(&case, &mut reused, case.frames / 2);
        let before = resources();
        let mut observations = Vec::new();
        for cycle in 0..12 {
            let target = [
                0,
                1,
                case.frames / 2,
                case.frames - 17,
                case.frames - 1,
                case.frames,
            ][cycle % 6];
            let fresh = cycle < 6;
            let mut new_owner = fresh.then(|| open(&case));
            let owner = new_owner.as_mut().unwrap_or(&mut reused);
            let started = Instant::now();
            let work = seek(&case, owner, target);
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            drop(new_owner);
            observations.push(serde_json::json!({"cycle":cycle+1,"fresh":fresh,"target":target,
                "seek_plus_probe_ms":elapsed_ms,"seek_work":work_json(work),"resources":resources()}));
        }
        let after = resources();
        assert_eq!(before.2, after.2, "{} fresh handles retire", case.name);
        drop(reused);
        records.push(serde_json::json!({"name":case.name,"before":before,"after":after,"after_owner_drop":resources(),"observations":observations}));
    }
    println!(
        "M2S_FLAC_BOUNDARY_MEMORY {}",
        serde_json::json!({"records":records,
        "build_context":{"debug_assertions":cfg!(debug_assertions),"basis":"rustc cfg(debug_assertions); Cargo profile name and optimization level are not inferred"},
        "resource_columns":["private_bytes","working_set_bytes","handles","process_cpu_100ns","lifetime_peak_commit","lifetime_peak_working_set"],
        "scope":"Fresh process, bounded137-frame oracle; ordinary seek and native validation are separately counted; whole-process samples are not native allocation peaks or sustained acceptance"})
    );
}

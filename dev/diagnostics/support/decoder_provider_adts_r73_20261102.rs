// GPL-3.0-only. Held fixed-profile R73 ordinary-provider candidate, no endpoint.
use super::*;
const MATRIX: &str = include_str!("decoder_provider_adts_r73_matrix_20261102.json");

fn exact(workspace: &Path, row: &serde_json::Value) -> Vec<u8> {
    let bytes = fs::read(workspace.join(row["path"].as_str().unwrap())).unwrap();
    assert_eq!(bytes.len() as u64, row["bytes"].as_u64().unwrap());
    assert!(
        kouphonic_ffmpeg_host::hash(&bytes)
            .unwrap()
            .eq_ignore_ascii_case(row["sha256"].as_str().unwrap())
    );
    bytes
}
fn footer_carrier(root: &Path, name: &str, audio: &[u8]) -> PathBuf {
    let mut header = *b"ID3\x04\0\x10\0\0\0\0";
    let body = 513usize;
    for i in 0..4 {
        header[9 - i] = ((body >> (7 * i)) & 127) as u8;
    }
    let mut bytes = header.to_vec();
    bytes.resize(10 + body, 0x55);
    let mut footer = header;
    footer[..3].copy_from_slice(b"3DI");
    bytes.extend(footer);
    bytes.extend_from_slice(audio);
    fixture(root, name, &bytes, None)
}
pub(super) fn run() -> Result<(), String> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-adts-r73" {
        return Err("Expected --verify-adts-r73 <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let inputs = data.join("input");
    fs::create_dir(&inputs).map_err(|e| e.to_string())?;
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let mut report = serde_json::json!({"passed":false,"suite":"R73_fixed_ADTS_ordinary_provider","policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),"set_id":runtime.set_id(),"rows":[],"input_configs":[],"independent_program_checks":[],"matrix_sha256":kouphonic_ffmpeg_host::hash(MATRIX.as_bytes())?,"endpoint_opened":false,"configuration0_gate_open":false,"protected_gate_open":false,"native_allocation_total_complete":false});
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r11"
        );
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            16
        );
        assert_eq!(runtime.production_mask(), 31);
        report["loaded_modules"] = loaded(root);
        let matrix: serde_json::Value = serde_json::from_str(MATRIX).unwrap();
        exact(&workspace, &matrix["source_table"]);
        let mut generation = 50;
        let cases = matrix["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 16);
        for case in cases {
            let audio = exact(&workspace, &case["audio"]);
            let sdk = exact(&workspace, &case["sdk_f32"]);
            let independent = exact(&workspace, &case["independent_s16"]);
            let channels = case["channels"].as_u64().unwrap() as usize;
            let frames = case["frames"].as_u64().unwrap();
            let rate = case["rate"].as_u64().unwrap() as u32;
            assert_eq!(sdk.len(), frames as usize * channels * 4);
            assert_eq!(independent.len(), frames as usize * channels * 2);
            let oracle = Arc::new(
                sdk.chunks_exact(4)
                    .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let mut maximum = 0.0f64;
            for (sample, reference) in oracle.iter().zip(independent.chunks_exact(2)) {
                let other = f64::from(i16::from_le_bytes(reference.try_into().unwrap())) / 32768.0;
                let error = (f64::from(*sample) - other).abs();
                assert!(sample.is_finite());
                maximum = maximum.max(error);
                assert!(
                    error <= 4e-5,
                    "Independent grouped-program reference {error}"
                );
            }
            report["independent_program_checks"].as_array_mut().unwrap().push(serde_json::json!({"name":case["name"],"complete_frames":frames,"max_abs_s16_error":maximum,"sdk_native_f32_sha256":case["sdk_f32"]["sha256"],"independent_s16_sha256":case["independent_s16"]["sha256"]}));
            for variant in 0..3 {
                let name = format!("{}-v{variant}.aac", case["name"].as_str().unwrap());
                let path = match variant {
                    0 => fixture(&inputs, &name, &audio, None),
                    1 => fixture(&inputs, &name, &audio, Some((3, 513))),
                    _ => footer_carrier(&inputs, &name, &audio),
                };
                report["input_configs"].as_array_mut().unwrap().push(serde_json::json!({"name":name,"variant":variant,"rate":rate,"channels":channels,"blocks":case["blocks"],"mpeg2":case["mpeg2"],"configuration":case["configuration"]}));
                for force in [false, true] {
                    let targets = [0, 1, 1023, 1024, frames / 2, frames, frames + 1];
                    for target in targets {
                        generation += 1;
                        let row = leg_with_reference(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            force,
                            target,
                            generation,
                            0,
                            true,
                        );
                        assert_eq!(row["max_abs_FAAD_error"], 0.0);
                        report["rows"].as_array_mut().unwrap().push(row);
                    }
                    for mode in [1, 2, 3] {
                        generation += 1;
                        let row = leg_with_reference(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            force,
                            0,
                            generation,
                            mode,
                            true,
                        );
                        assert_eq!(row["max_abs_FAAD_error"], 0.0);
                        report["rows"].as_array_mut().unwrap().push(row);
                    }
                }
            }
        }
        assert_eq!(report["rows"].as_array().unwrap().len(), 960);
        assert_eq!(report["input_configs"].as_array().unwrap().len(), 48);
        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    }));
    if outcome.is_ok() {
        report["passed"] = true.into();
    } else {
        report["failure"]="Actual R73 ordinary-provider assertion failed; preserved run log identifies first failure".into();
    }
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if report["passed"] != true {
        return Err(report["failure"].to_string());
    }
    println!(
        "R73 fixed ADTS ordinary provider passed960rows/48configs/16complete independent reference checks; no endpoint"
    );
    Ok(())
}

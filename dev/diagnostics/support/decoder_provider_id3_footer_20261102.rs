// SPDX-License-Identifier: GPL-3.0-only
//! Additive ordinary-provider footer cohort, reusing the unchanged FAAD oracle.
use super::*;

fn carrier(audio: &[u8], revision: u8) -> Vec<u8> {
    // Complete ID3v2.4 TIT2 frame: UTF-8 encoding byte plus original text.
    let text = b"\x03Generated footer control";
    let mut body = b"TIT2".to_vec();
    body.extend([0, 0, 0, text.len() as u8, 0, 0]);
    body.extend(text);
    let mut header = [b'I', b'D', b'3', 4, revision, 0x10, 0, 0, 0, 0];
    for i in 0..4 {
        header[9 - i] = ((body.len() >> (i * 7)) & 127) as u8;
    }
    let mut footer = header;
    footer[..3].copy_from_slice(b"3DI");
    let mut bytes = header.to_vec();
    bytes.extend(body);
    bytes.extend(footer);
    bytes.extend(audio);
    bytes
}
fn write_new(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
    drop(file);
    path
}
pub(super) fn run() -> Result<(), String> {
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-id3-footer" {
        return Err("Expected --verify-id3-footer <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let inputs = data.join("input");
    fs::create_dir(&inputs).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({"passed":false,"suite":"R39_verified_footer_ordinary_provider",
        "policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),"set_id":runtime.set_id(),
        "source_manifest_sha256":kouphonic_ffmpeg_host::hash(MANIFEST.as_bytes())?,
        "rows":[],"input_configs":[],"malformed_footer_refusals":[],"lifecycle_rows":[],
        "audio_endpoint_opened":false,"native_allocation_total_complete":false});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r7"
        );
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            14
        );
        assert_eq!(runtime.production_mask(), 31);
        report["loaded_modules"] = loaded(root);
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        let fixtures = workspace
            .join("dev/fixtures/decoder-d0405-fixtures-r3");
        let mut generation = 14000;
        let mut originals = 0;
        for case in manifest["cases"].as_array().unwrap().iter().filter(|case| {
            case["lane"] == "adts" && matches!(case["rate"].as_u64(), Some(44100 | 48000))
        }) {
            let channels = case["channels"].as_u64().unwrap() as usize;
            let rate = case["rate"].as_u64().unwrap() as u32;
            let audio = admitted(&fixtures, case["file"].as_str().unwrap(), &manifest);
            let raw = admitted(&fixtures, case["oracle"].as_str().unwrap(), &manifest);
            let oracle = Arc::new(
                raw.chunks_exact(4)
                    .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let total = (oracle.len() / channels) as u64;
            assert_eq!(total, case["frames"].as_u64().unwrap());
            for revision in [0, 73, 254] {
                let bytes = carrier(&audio, revision);
                let path = write_new(
                    &inputs,
                    &format!("footer-c{channels}-r{rate}-rev{revision}.aac"),
                    &bytes,
                );
                report["input_configs"].as_array_mut().unwrap().push(serde_json::json!({"file":path.file_name().unwrap().to_string_lossy(),"rate":rate,"channels":channels,"revision":revision,"bytes":bytes.len(),"sha256":kouphonic_ffmpeg_host::hash(&bytes).unwrap()}));
                for force in [false, true] {
                    for target in [0, 1, 1023, 1024, total - 1, total, total + 1] {
                        generation += 1;
                        report["rows"].as_array_mut().unwrap().push(leg(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            force,
                            target,
                            generation,
                            0,
                        ));
                    }
                }
                if channels == 2 && rate == 48000 && revision == 73 {
                    for mode in [1, 2, 3] {
                        generation += 1;
                        report["lifecycle_rows"].as_array_mut().unwrap().push(leg(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            true,
                            0,
                            generation,
                            mode,
                        ));
                    }
                    let footer = bytes.len() - audio.len() - 10;
                    for byte in 0..10 {
                        let mut bad = bytes.clone();
                        bad[footer + byte] ^= 1;
                        let bad_path = write_new(&inputs, &format!("bad-footer-{byte}.aac"), &bad);
                        let mut provider = bridge::DecoderProvider::with_runtime(
                            Authority(Arc::new(AtomicBool::new(true))),
                            runtime.clone(),
                        );
                        let error = provider
                            .inspect(
                                import_source::identify(&bad_path).unwrap(),
                                Default::default(),
                            )
                            .err()
                            .expect("Conflicting footer admitted");
                        assert_eq!(error.fault, t::SourceFault::Malformed);
                        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
                        report["malformed_footer_refusals"].as_array_mut().unwrap().push(serde_json::json!({"byte":byte,"error":format!("{error:?}"),"owner_returned":true}));
                        assert_eq!(fs::read(bad_path).unwrap(), bad);
                    }
                }
                assert_eq!(fs::read(path).unwrap(), bytes);
            }
            assert_eq!(
                admitted(&fixtures, case["file"].as_str().unwrap(), &manifest),
                audio
            );
            originals += 1;
        }
        assert_eq!(originals, 4);
        assert_eq!(report["input_configs"].as_array().unwrap().len(), 12);
        assert_eq!(report["rows"].as_array().unwrap().len(), 168);
        assert_eq!(report["lifecycle_rows"].as_array().unwrap().len(), 3);
        assert_eq!(
            report["malformed_footer_refusals"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
    }));
    report["passed"] = serde_json::json!(result.is_ok());
    if let Err(error) = result {
        report["failure"] = serde_json::json!(
            error
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or("non-string panic".into())
        );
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
        "R39 ordinary footer provider passed12configurations/168PCM seek EOF legs,3lifecycle and10malformed controls; no endpoint"
    );
    Ok(())
}

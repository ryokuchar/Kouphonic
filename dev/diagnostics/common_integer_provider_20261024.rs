//! GPL-3.0-only. Exact long-fixture provider oracle; no Application/GUI/audio.
use kouphonic::{
    decoder_provider as bridge, import_source, pcm,
    playback::{output_policy as policy, typed_transport as t},
    processing,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use t::worker::{ChunkConsumer, Provider, ReadStatus, SourceFence};
struct Authority;
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        Ok(())
    }
}
struct Sink {
    expected: Vec<i32>,
    identity: pcm::Identity,
    spec: pcm::StreamSpec,
    next: u64,
    calls: u64,
}
impl ChunkConsumer for Sink {
    fn push(&mut self, i: processing::Input<'_>) -> t::Result<()> {
        assert_eq!(
            (i.identity, i.spec, i.source_start),
            (self.identity, self.spec, self.next)
        );
        let processing::SuppliedSamples::I32(pcm::Samples::Interleaved(v)) = i.samples else {
            panic!("Noncanonical provider storage");
        };
        assert!(i.frames > 0 && i.frames <= 512);
        assert_eq!(v.len(), i.frames * 2);
        assert_eq!(
            v,
            &self.expected[self.next as usize * 2..(self.next as usize + i.frames) * 2]
        );
        self.next += i.frames as u64;
        self.calls += 1;
        Ok(())
    }
}
fn loaded(root: &Path) -> Result<serde_json::Value, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let approved = kouphonic_ffmpeg_host::approved()?;
    let mut rows = Vec::new();
    for node in &approved.nodes {
        let wide: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if handle.is_null() {
            return Err("Approved module not loaded".into());
        }
        let mut buf = vec![0u16; 32768];
        let n = unsafe { GetModuleFileNameW(handle, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err("Module origin unavailable".into());
        }
        let path = fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
            .map_err(|e| e.to_string())?;
        let expected = fs::canonicalize(root.join("native/ffmpeg").join(&node.name))
            .map_err(|e| e.to_string())?;
        if path != expected {
            return Err("Module origin mismatch".into());
        }
        let data = fs::read(&path).map_err(|e| e.to_string())?;
        let sha = kouphonic_ffmpeg_host::hash(&data)?;
        if data.len() as u64 != node.bytes || !sha.eq_ignore_ascii_case(&node.sha256) {
            return Err("Module identity mismatch".into());
        }
        rows.push(
            serde_json::json!({"name":node.name,"path":path,"bytes":data.len(),"sha256":sha}),
        );
    }
    Ok(
        serde_json::json!({"compiled_approval":approved,"loaded":rows,"before_first_media_open":true}),
    )
}
fn run() -> Result<(), String> {
    let a: Vec<_> = std::env::args().collect();
    if a.len() == 2 && a[1] == "--help" {
        println!(
            "--run-common-integer-provider --fixtures <exe-root/fixtures> --output <exe-root/data/report.json>"
        );
        return Ok(());
    }
    if a.len() != 6
        || a[1] != "--run-common-integer-provider"
        || a[2] != "--fixtures"
        || a[4] != "--output"
    {
        return Err("Exact provider proof operands required; no initialization".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().unwrap();
    let fixtures = fs::canonicalize(&a[3]).map_err(|e| e.to_string())?;
    if fixtures != fs::canonicalize(root.join("fixtures")).map_err(|e| e.to_string())?
        || PathBuf::from(&a[5]) != root.join("data/report.json")
        || root.join("data").exists()
    {
        return Err("Fresh executable-relative provider root required".into());
    }
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    if !runtime.available() {
        return Err(runtime.unavailable_reason().into());
    }
    let identity = loaded(root)?;
    let m: serde_json::Value = serde_json::from_slice(
        &fs::read(fixtures.join("manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if m["schema"] != "common-integer-native-20261024-r1"
        || m["cases"].as_array().is_none_or(|r| r.len() != 4)
    {
        return Err("Finite four-source manifest required".into());
    }
    let mut rows = Vec::new();
    for row in m["cases"].as_array().unwrap() {
        let media = fixtures.join(format!(
            "{}.{}",
            row["name"].as_str().unwrap(),
            row["extension"].as_str().unwrap()
        ));
        let media_data = fs::read(&media).map_err(|e| e.to_string())?;
        if !kouphonic_ffmpeg_host::hash(&media_data)?
            .eq_ignore_ascii_case(row["media_sha256"].as_str().unwrap())
        {
            return Err("Media hash mismatch".into());
        }
        let raw =
            fs::read(fixtures.join(row["oracle"].as_str().unwrap())).map_err(|e| e.to_string())?;
        if !kouphonic_ffmpeg_host::hash(&raw)?
            .eq_ignore_ascii_case(row["oracle_sha256"].as_str().unwrap())
        {
            return Err("Independent oracle hash mismatch".into());
        }
        let expected: Vec<_> = raw
            .chunks_exact(4)
            .map(|v| i32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        let mut provider = bridge::DecoderProvider::with_runtime(Authority, runtime.clone());
        let inspection = provider
            .inspect(
                import_source::identify(&media).map_err(|e| e.to_string())?,
                Default::default(),
            )
            .map_err(|e| format!("{e:?}"))?;
        let spec = inspection.spec().ok_or("No admitted source spec")?;
        let pcm::NativeSample::Integer(native) = spec.native else {
            return Err("Integer source required".into());
        };
        assert_eq!(native.valid_bits(), 24);
        assert!(native.signed());
        assert_eq!(spec.layout.mask(), 3);
        assert_eq!(
            native.container_bits() as u64,
            row["native_container_bits"].as_u64().unwrap()
        );
        assert_eq!(spec.rate as u64, row["source_rate"].as_u64().unwrap());
        assert_eq!(
            expected.len() as u64,
            row["source_frames"].as_u64().unwrap() * 2
        );
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "provider-only-no-device".into(),
                generation: 9,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            policy::Preferences::default(),
            policy::Tuple::new(
                48000,
                3,
                pcm::Encoding::Float32,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap();
        let segment = provider
            .register(
                inspection,
                bridge::Stamp {
                    source_generation: 11,
                    session: 7,
                    output_epoch: 5,
                    device_generation: 9,
                    settings_revision: 13,
                    track_segment: 17,
                    handoff_ticket: 0,
                    decode_generation: 47,
                    membership_revision: 19,
                    query_revision: 23,
                },
                decision,
            )
            .map_err(|e| format!("{e:?}"))?;
        let (_, _, control) = t::transport(
            &segment.decision,
            t::Fence {
                epoch: 5,
                device: 9,
                session: 7,
                settings: 13,
            },
            128,
            2400,
        )
        .unwrap();
        let mut source = provider
            .open(&segment, control.cancellation(5))
            .map_err(|e| format!("{e:?}"))?;
        let fence = SourceFence {
            identity: segment.identity,
            decode_generation: 47,
        };
        let mut sink = Sink {
            expected,
            identity: segment.identity,
            spec,
            next: 0,
            calls: 0,
        };
        let mut done = false;
        for _ in 0..row["source_frames"].as_u64().unwrap() + 8 {
            match source
                .consume(fence, &mut sink)
                .map_err(|e| format!("{e:?}"))?
            {
                ReadStatus::Chunk => (),
                ReadStatus::VerifiedEnd { source_end } => {
                    assert_eq!(source_end, row["source_frames"].as_u64().unwrap());
                    done = true;
                    break;
                }
            }
        }
        assert!(done);
        assert_eq!(sink.next, row["source_frames"].as_u64().unwrap());
        assert!(matches!(
            source.consume(fence, &mut sink).unwrap(),
            ReadStatus::VerifiedEnd { .. }
        ));
        source.retire().map_err(|e| format!("{e:?}"))?;
        drop(source);
        provider.unregister(segment.identity).unwrap();
        rows.push(serde_json::json!({"name":row["name"],"native":format!("{native:?}"),"rate":spec.rate,"frames":sink.next,"calls":sink.calls,"exact_original_i32":true,"stable_eof":true,"original_source_retired":true,"registry_released":true}));
    }
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    fs::write(&a[5],serde_json::to_vec_pretty(&serde_json::json!({"runtime":identity,"cases":rows,"native_audio":false,"application_output":false})).unwrap()).map_err(|e|e.to_string())?;
    println!("Four original integer provider/count/EOF proofs completed; no audio output");
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Integer provider proof HOLD: {e}");
        std::process::exit(1);
    }
}

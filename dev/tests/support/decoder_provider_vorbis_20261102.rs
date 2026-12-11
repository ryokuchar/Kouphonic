//! GPL-3.0-only. Real original provider/core/processing with generated carriers.
//! No optional native runtime, endpoint, test profile permit or private PCM ABI.
use super::*;
const TAIL_CASES: &str = "dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r70-vorbis-full-constructor/TAIL_CASES.tsv";
const ORACLE: &str = "dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/vorbis-codebook-boundary-leaf-r1/fixtures/baseline.f64";

struct Converted {
    pipeline: processing::Pipeline,
    pool: pcm::BlockPool,
    representation: pcm::Representation,
    samples: Vec<f64>,
    at: u64,
    pushes: usize,
}
impl Converted {
    fn new(s: &transport::worker::Segment, force: bool, at: u64) -> Self {
        let mut initial_identity = s.identity;
        if at != 0 {
            initial_identity.output_epoch = initial_identity.output_epoch.checked_sub(1).unwrap();
        }
        let plan = processing::Plan::new(processing::ConversionConfig {
            source: s.spec,
            identity: initial_identity,
            output_rate: s.spec.rate,
            output_layout: s.spec.layout,
            encoding: pcm::Encoding::Float64,
            precision: if force {
                pcm::PrecisionPolicy::ForceF64
            } else {
                pcm::PrecisionPolicy::Adaptive
            },
            explicit_f64_stage: false,
            include_lfe: pcm::IncludeLfe::On,
            lossless_integer_decoder: s.lossless_integer,
            ordinary_eq: false,
            phase: Default::default(),
            slot_frames: 128,
            native_period_frames: 128,
        })
        .unwrap();
        let representation = plan.representation();
        if force {
            assert_eq!(representation, pcm::Representation::F64);
        }
        let pool_plan = plan.pool_plan();
        let mut pipeline = processing::Pipeline::new(plan).unwrap();
        if at != 0 {
            // Production reset_seek installs an absolute source/output anchor;
            // fractional FramePhase alone is not a seek position. Seed the
            // prior output incarnation, then install this actual new epoch.
            let anchored = pipeline.reset_seek(s.identity, at).unwrap();
            assert_eq!(anchored.source_anchor, at);
        }
        Self {
            pool: pcm::BlockPool::new(pool_plan).unwrap(),
            pipeline,
            representation,
            samples: Vec::new(),
            at,
            pushes: 0,
        }
    }
    fn drain(&mut self) {
        loop {
            let token = self.pool.checkout(self.representation).unwrap();
            let Some(meta) = self.pipeline.publish(&mut self.pool, &token).unwrap() else {
                self.pool.recycle(&token).unwrap();
                break;
            };
            let count = meta.frames * meta.layout.channels();
            match self
                .pool
                .prepared(&token, meta.identity)
                .unwrap()
                .samples()
                .unwrap()
            {
                pcm::PreparedView::F64(view) => {
                    let mut values = vec![0.; count];
                    view.copy_interleaved(&mut values).unwrap();
                    self.samples.extend(values);
                }
                pcm::PreparedView::F32(view) => {
                    let mut values = vec![0.; count];
                    view.copy_interleaved(&mut values).unwrap();
                    self.samples.extend(values.into_iter().map(f64::from));
                }
                _ => panic!("Floating Vorbis processing unexpectedly changed provenance"),
            }
            self.pool.recycle(&token).unwrap();
        }
    }
}
impl ChunkConsumer for Converted {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.source_start, self.at);
        assert_eq!(input.spec.native, pcm::NativeSample::F32);
        assert!(matches!(input.samples, processing::SuppliedSamples::F32(_)));
        self.at += input.frames as u64;
        self.pushes += 1;
        self.pipeline
            .push(input)
            .map_err(transport::Error::Processing)?;
        self.drain();
        Ok(())
    }
}
fn root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_D_WORKSPACE").expect("Explicit generated fixture root"),
    )
}
fn tail_cases(root: &std::path::Path) -> String {
    let table = std::fs::read_to_string(root.join(TAIL_CASES)).unwrap();
    assert!(
        kouphonic_ffmpeg_host::hash(table.as_bytes())
            .unwrap()
            .eq_ignore_ascii_case(
                "11C534EA1BD6B1C9CF72A301D0C41E67A46C8E3C7FC1E2CBCE39DAD1F0ADE6D0"
            )
    );
    table
}
fn desired(spec: pcm::StreamSpec, force: bool) -> policy::Decision {
    policy::shared_decision(
        policy::EndpointKey {
            id: "generated-no-device".into(),
            generation: 9,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences {
            precision: if force {
                pcm::PrecisionPolicy::ForceF64
            } else {
                pcm::PrecisionPolicy::Adaptive
            },
            ..Default::default()
        },
        policy::Tuple::new(
            spec.rate,
            spec.layout.mask(),
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap()
}

#[test]
#[ignore = "Requires the reviewed Vorbis media and PCM under KOUPHONIC_D_WORKSPACE"]
fn provider_vorbis_full_constructor_precision_seek_eof_and_original_retirement() {
    let root = root();
    let raw = std::fs::read(root.join(ORACLE)).unwrap();
    let oracle = raw
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(oracle.len(), 32768 * 2);
    let mut legs = 0;
    let mut maximum_delta = 0f64;
    for row in tail_cases(&root).lines() {
        let cells = row.split('\t').collect::<Vec<_>>();
        let original = std::fs::read(root.join(cells[1])).unwrap();
        let fixture = Fixture::new();
        let path = fixture.put("vorbis.ogg", &original).path;
        for target in [0, 1, 1023, 16384, 32767, 32768] {
            let mut adaptive = None;
            for force in [false, true] {
                let mut provider =
                    bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
                let inspected = provider
                    .inspect(import_source::identify(&path).unwrap(), Default::default())
                    .unwrap();
                assert_eq!(inspected.availability(), bridge::Availability::Symphonia);
                let spec = inspected.spec().unwrap();
                assert_eq!(
                    (spec.rate, spec.layout.mask(), spec.native),
                    (48000, 3, pcm::NativeSample::F32)
                );
                let s = provider
                    .register(inspected, stamp(), desired(spec, force))
                    .unwrap();
                let (cancel, _) = cancellation(&s);
                let mut source = provider.open(&s, cancel).unwrap();
                assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
                // Initial seek exercises a real unpublished reconstruction,
                // including target0 and exact source/decode identity retention.
                source.seek(fence(&s), target).unwrap();
                let mut sink = Converted::new(&s, force, target);
                let mut ended = false;
                for _ in 0..1000 {
                    match source.consume(fence(&s), &mut sink).unwrap() {
                        ReadStatus::Chunk => (),
                        ReadStatus::VerifiedEnd { source_end } => {
                            assert_eq!(source_end, 32768);
                            ended = true;
                            break;
                        }
                    }
                }
                assert!(ended);
                while !sink
                    .pipeline
                    .finish_after_verified_eof(s.identity, 32768)
                    .unwrap()
                {
                    sink.drain();
                }
                sink.drain();
                assert_eq!(sink.at, 32768);
                assert_eq!(sink.samples.len(), (32768 - target as usize) * 2);
                for (n, value) in sink.samples.iter().enumerate() {
                    let delta = (*value - oracle[target as usize * 2 + n]).abs();
                    maximum_delta = maximum_delta.max(delta);
                    assert!(
                        delta <= 4e-5,
                        "{} target{target} force{force} sample{n} delta{delta}",
                        cells[0]
                    );
                }
                let bits = sink.samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                if force {
                    assert_eq!(
                        adaptive.as_ref().unwrap(),
                        &bits,
                        "Unity cross-precision conversion changed native-F32 samples"
                    );
                } else {
                    adaptive = Some(bits);
                }
                let pushes = sink.pushes;
                assert_eq!(
                    source.consume(fence(&s), &mut sink).unwrap(),
                    ReadStatus::VerifiedEnd { source_end: 32768 }
                );
                assert_eq!(sink.pushes, pushes);
                assert!(provider.completion(s.identity).is_some());
                source.retire().unwrap();
                drop(source);
                provider.unregister(s.identity).unwrap();
                drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
                assert_eq!(std::fs::read(&path).unwrap(), original);
                legs += 1;
            }
        }
    }
    assert_eq!(legs, 108);
    println!(
        "VORBIS_PROVIDER actual_original_carriers=9 nativeF32_adaptive_and_ForceF64_processing_seek_count_EOF_legs={legs} exact_cross_precision_unity=true maximum_independent_delta={maximum_delta} unchanged_tolerance=4e-5 original_pin_retirement=true no_endpoint=true"
    );
}

#[test]
fn provider_vorbis_current_source_controls_and_persistent_cache_have_disjoint_units() {
    let q = bridge::core_source_resource_accounting();
    println!("VORBIS_PROVIDER_RESOURCE {q}");
    // The isolated core unit graph additionally contains Mp3Tail's cfg(test)
    // peak counter8. The ordinary dependency has the measured normal layout.
    assert_eq!(q["decoder_contained_inline_bytes"], 2472);
    assert_eq!(q["vorbis_codec_box_in_complete_codec_quote_bytes"], 2328);
    assert!(q["source_box_requested_bytes"].as_u64().unwrap() >= 2472);
    assert!(
        q["source_guard_contained_bytes"].as_u64().unwrap()
            < q["source_box_requested_bytes"].as_u64().unwrap()
    );
    assert_eq!(q["maximum_integer_native_bridge_backing_bytes"], 131072);
    assert_eq!(q["vorbis_fft_all_six_table_backing_upper_bytes"], 16128);
}

#[test]
#[ignore = "Requires the reviewed Vorbis media under KOUPHONIC_D_WORKSPACE"]
fn provider_vorbis_after_nonempty_output_cancel_and_authority_are_sticky() {
    let root = root();
    let cases = tail_cases(&root);
    let first = cases.lines().next().unwrap().split('\t').nth(1).unwrap();
    let original_media = std::fs::read(root.join(first)).unwrap();
    let fixture = Fixture::new();
    let path = fixture.put("vorbis.ogg", &original_media).path;
    for cancel_after in [false, true] {
        let allowed = Arc::new(AtomicBool::new(true));
        let mut provider = bridge::DecoderProvider::new(Authority(allowed.clone()));
        let inspected = provider
            .inspect(import_source::identify(&path).unwrap(), Default::default())
            .unwrap();
        let spec = inspected.spec().unwrap();
        let s = provider
            .register(inspected, stamp(), desired(spec, true))
            .unwrap();
        let (cancel, control) = cancellation(&s);
        let mut source = provider.open(&s, cancel).unwrap();
        let mut sink = Converted::new(&s, true, 0);
        assert_eq!(
            source.consume(fence(&s), &mut sink).unwrap(),
            ReadStatus::Chunk
        );
        assert!(!sink.samples.is_empty());
        let before = (
            sink.at,
            sink.pushes,
            sink.samples.len(),
            source.decode_generation(),
        );
        if cancel_after {
            control.request(s.identity.output_epoch + 1).unwrap();
        } else {
            allowed.store(false, Ordering::Release);
        }
        assert!(matches!(
            source.consume(fence(&s), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        let original = provider.diagnostic(s.identity).unwrap();
        assert_eq!(
            original.cause,
            if cancel_after {
                bridge::Cause::Canceled
            } else {
                bridge::Cause::Stale
            }
        );
        assert!(matches!(
            source.consume(fence(&s), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!(
            (
                sink.at,
                sink.pushes,
                sink.samples.len(),
                source.decode_generation()
            ),
            before
        );
        assert_eq!(provider.diagnostic(s.identity), Some(original));
        assert!(provider.completion(s.identity).is_none());
        source.retire().unwrap();
        drop(source);
        provider.unregister(s.identity).unwrap();
        drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), original_media);
    }
}

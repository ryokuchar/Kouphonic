//! GPL-3.0-only. Provider integration on generated read-only synthetic WAV inputs.
#![cfg(windows)]
#[path = "support/decoder_provider_orchestration.rs"]
mod orchestration;
#[path = "support/decoder_provider_aifc_aliases_20261102.rs"]
mod aifc_aliases_generalization;
#[path = "support/decoder_provider_rate_floor_20261102.rs"]
mod rate_floor_generalization;
#[path = "support/decoder_provider_repair.rs"]
mod repair;
#[path = "support/decoder_provider_seek_repair.rs"]
mod seek_repair;
#[path = "support/decoder_provider_ssnd_20261102.rs"]
mod ssnd_generalization;
#[path = "support/decoder_provider_vorbis_20261102.rs"]
mod vorbis_full_constructor_generalization;
#[path = "support/decoder_provider_wave_compat_20261102.rs"]
mod wave_compat_generalization;
#[path = "support/decoder_provider_wave_roles_20261102.rs"]
mod wave_roles_generalization;
use kouphonic::{
    decoder_provider as bridge, import_source, pcm,
    playback::{output_policy as policy, typed_transport as transport},
    processing,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use transport::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, SourceFence};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("provider-fixtures");
        std::fs::create_dir_all(&parent).unwrap();
        let path = parent.join(format!(
            "{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn put(&self, name: &str, bytes: &[u8]) -> import_source::IdentifiedSource {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        import_source::identify(&p).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn wav(kind: u16, bits: u16, frames: usize) -> (Vec<u8>, Vec<f64>) {
    let mut body = Vec::new();
    let mut expected = Vec::new();
    for i in 0..frames * 2 {
        match (kind, bits) {
            (1, 32) => {
                let v = 0x40000001i32.wrapping_sub(i as i32 * 991);
                body.extend(v.to_le_bytes());
                expected.push(f64::from(v) / 2147483648.0);
            }
            (3, 32) => {
                let v = if i % 9 == 0 {
                    -0.0f32
                } else {
                    (i as f32 - 17.0) / 2048.0
                };
                body.extend(v.to_le_bytes());
                expected.push(f64::from(v));
            }
            (3, 64) => {
                let v = if i % 9 == 0 {
                    -0.0f64
                } else {
                    0.25 + (i as f64 + 1.0) / 1099511627776.0
                };
                body.extend(v.to_le_bytes());
                expected.push(v);
            }
            _ => panic!("Unsupported fixture shape"),
        }
    }
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + body.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(kind.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend((48000 * 2 * u32::from(bits) / 8).to_le_bytes());
    b.extend((2 * bits / 8).to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(b"data");
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(body);
    (b, expected)
}
struct Authority(Arc<AtomicBool>);
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
        if self.0.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(bridge::Error {
                fault: transport::SourceFault::SourceChanged,
                diagnostic: bridge::Diagnostic {
                    cause: bridge::Cause::Stale,
                    os_code: None,
                    detail: "Revoked test membership".into(),
                },
            })
        }
    }
}
fn decision(spec: pcm::StreamSpec) -> policy::Decision {
    policy::shared_decision(
        policy::EndpointKey {
            id: "synthetic-no-device".into(),
            generation: 9,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences {
            precision: pcm::PrecisionPolicy::ForceF64,
            ..Default::default()
        },
        policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap()
}
fn stamp() -> bridge::Stamp {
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
    }
}
fn register(
    p: &mut bridge::DecoderProvider<Authority>,
    source: import_source::IdentifiedSource,
) -> transport::worker::Segment {
    let i = bridge::inspect(source, Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    p.register(i, stamp(), d).unwrap()
}
fn cancellation(
    s: &transport::worker::Segment,
) -> (transport::Cancellation, Arc<transport::Control>) {
    let (_, _, c) = transport::transport(
        &s.decision,
        transport::Fence {
            epoch: s.identity.output_epoch,
            device: 9,
            session: 7,
            settings: 13,
        },
        128,
        128,
    )
    .unwrap();
    (c.cancellation(s.identity.output_epoch), c)
}
fn fence(s: &transport::worker::Segment) -> SourceFence {
    SourceFence {
        identity: s.identity,
        decode_generation: s.decode_generation,
    }
}
struct Sink {
    pipeline: processing::Pipeline,
    pool: pcm::BlockPool,
    data: Vec<f64>,
    starts: Vec<u64>,
    native: pcm::NativeSample,
}
impl Sink {
    fn new(s: &transport::worker::Segment) -> Self {
        let plan = processing::Plan::new(processing::ConversionConfig {
            source: s.spec,
            identity: s.identity,
            output_rate: 48000,
            output_layout: s.spec.layout,
            encoding: pcm::Encoding::Float64,
            precision: pcm::PrecisionPolicy::ForceF64,
            explicit_f64_stage: false,
            include_lfe: pcm::IncludeLfe::Off,
            lossless_integer_decoder: s.lossless_integer,
            ordinary_eq: false,
            phase: Default::default(),
            slot_frames: 128,
            native_period_frames: 128,
        })
        .unwrap();
        assert_eq!(plan.representation(), pcm::Representation::F64);
        Self {
            pool: pcm::BlockPool::new(plan.pool_plan()).unwrap(),
            pipeline: processing::Pipeline::new(plan).unwrap(),
            data: Vec::new(),
            starts: Vec::new(),
            native: s.spec.native,
        }
    }
    fn drain(&mut self) {
        loop {
            let token = self.pool.checkout(pcm::Representation::F64).unwrap();
            let Some(meta) = self.pipeline.publish(&mut self.pool, &token).unwrap() else {
                self.pool.recycle(&token).unwrap();
                break;
            };
            let mut data = vec![0.0; meta.frames * meta.layout.channels()];
            if let pcm::PreparedView::F64(view) = self
                .pool
                .prepared(&token, meta.identity)
                .unwrap()
                .samples()
                .unwrap()
            {
                view.copy_interleaved(&mut data).unwrap();
            } else {
                panic!("Unexpected prepared precision");
            }
            self.data.extend(data);
            self.pool.recycle(&token).unwrap();
        }
    }
}
impl ChunkConsumer for Sink {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.spec.native, self.native);
        assert!(input.frames > 0 && input.frames <= 512);
        match (&input.samples, self.native) {
            (processing::SuppliedSamples::I32(_), pcm::NativeSample::Integer(_))
            | (processing::SuppliedSamples::F32(_), pcm::NativeSample::F32)
            | (processing::SuppliedSamples::F64(_), pcm::NativeSample::F64) => (),
            _ => panic!("Native provenance changed"),
        }
        self.starts.push(input.source_start);
        self.pipeline
            .push(input)
            .map_err(transport::Error::Processing)?;
        self.drain();
        Ok(())
    }
}
#[test]
fn recognized_content_ignores_extension_and_optional_routes_remain_gated() {
    let f = Fixture::new();
    let (b, _) = wav(3, 32, 3);
    assert_eq!(
        bridge::inspect(f.put("renamed.mp4", &b), Default::default())
            .unwrap()
            .availability(),
        bridge::Availability::Symphonia
    );
    for (name, bytes, format) in [
        (
            "flac.wav",
            b"fLaC00000000".as_slice(),
            bridge::OptionalFormat::NativeFlac,
        ),
        (
            "mp4.wav",
            // Structurally complete recognition prefix, not codec admission.
            b"\0\0\0\x10ftypisom\0\0\0\0".as_slice(),
            bridge::OptionalFormat::Mp4Audio,
        ),
        (
            "aac.wav",
            // One stereo AAC-LC transport header and a one-byte extent.
            // This checks framing recognition only. No AAC decode is attempted.
            b"\xff\xf1\x50\x80\x01\x1f\xfc\0".as_slice(),
            bridge::OptionalFormat::AdtsAac,
        ),
        (
            "wv.wav",
            b"wvpk00000000".as_slice(),
            bridge::OptionalFormat::WavPack,
        ),
    ] {
        let i = bridge::inspect(f.put(name, bytes), Default::default()).unwrap();
        assert_eq!(
            i.availability(),
            bridge::Availability::PendingOptionalFfmpeg(format)
        );
        assert!(i.spec().is_none());
        let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
        let reference = bridge::inspect(
            import_source::identify(&f.0.join("renamed.mp4")).unwrap(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(
            p.register(i, stamp(), decision(reference.spec().unwrap()))
                .unwrap_err()
                .diagnostic
                .cause,
            bridge::Cause::CapabilityPending
        );
    }
    assert!(
        bridge::inspect(
            f.put("not-a-format.mp4", b"not audio at all"),
            Default::default()
        )
        .is_err()
    );
}
#[test]
fn malformed_adts_extent_is_not_a_pending_optional_route() {
    let f = Fixture::new();
    // Preserve the former positive carrier as a malformed negative: its frame
    // length bits declare zero, below the required payload-bearing extent.
    let error = match bridge::inspect(
        f.put(
            "malformed-adts.wav",
            b"\xff\xf1\x50\x80\0\0\0\0\0\0\0\0",
        ),
        Default::default(),
    ) {
        Err(error) => error,
        Ok(_) => panic!("Malformed ADTS became a pending optional route"),
    };
    assert_eq!(error.fault, transport::SourceFault::Malformed);
    assert_eq!(error.diagnostic.cause, bridge::Cause::Malformed);
    assert_eq!(error.diagnostic.os_code, None);
    assert!(
        error
            .diagnostic
            .detail
            .contains("ADTS payload-bearing frame extent")
    );
}
#[test]
fn native_callbacks_feed_force_f64_without_precision_loss_or_extra_frames() {
    let f = Fixture::new();
    for (kind, bits) in [(1, 32), (3, 32), (3, 64)] {
        let (b, expected) = wav(kind, bits, 1027);
        let observed = f.put(&format!("{kind}-{bits}.data"), &b);
        let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
        let s = register(&mut p, observed);
        let (cancel, _) = cancellation(&s);
        let mut source = p.open(&s, cancel).unwrap();
        let mut sink = Sink::new(&s);
        loop {
            match source.consume(fence(&s), &mut sink).unwrap() {
                ReadStatus::Chunk => (),
                ReadStatus::VerifiedEnd { source_end } => {
                    assert_eq!(source_end, 1027);
                    break;
                }
            }
        }
        while !sink
            .pipeline
            .finish_after_verified_eof(s.identity, 1027)
            .unwrap()
        {
            sink.drain();
        }
        sink.drain();
        assert_eq!(
            sink.data.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert!(sink.starts.len() >= 3);
        let end = p.completion(s.identity).unwrap();
        assert_eq!(end.observed_frames, 1027);
        assert_eq!(end.segment.decode_generation, 47);
        assert_eq!(source.decode_generation(), 47);
        source.retire().unwrap();
        drop(source);
        p.unregister(s.identity).unwrap();
    }
}
#[test]
fn initial_exact_anchor_commits_separate_decode_generation_and_rejects_stale_fences() {
    let f = Fixture::new();
    let (b, expected) = wav(1, 32, 1027);
    let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let s = register(&mut p, f.put("seek", &b));
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    let mut wrong = fence(&s);
    wrong.decode_generation = 46;
    let mut sink = Sink::new(&s);
    assert!(source.consume(wrong, &mut sink).is_err());
    source.seek(fence(&s), 511).unwrap();
    struct Capture(Vec<f64>);
    impl ChunkConsumer for Capture {
        fn push(&mut self, i: processing::Input<'_>) -> transport::Result<()> {
            assert_eq!(i.source_start, 511);
            if let processing::SuppliedSamples::I32(pcm::Samples::Interleaved(v)) = i.samples {
                self.0
                    .extend(v.iter().map(|x| f64::from(*x) / 2147483648.0));
            } else {
                panic!()
            };
            Ok(())
        }
    }
    let mut c = Capture(Vec::new());
    source.consume(fence(&s), &mut c).unwrap();
    assert_eq!(c.0, expected[1022..1022 + c.0.len()]);
    assert_eq!(source.decode_generation(), 47);
    assert!(source.seek(fence(&s), 0).is_err());
    source.retire().unwrap();
}
#[test]
fn membership_and_identity_fences_reject_forged_segment_without_decoder_acquisition() {
    let f = Fixture::new();
    let (b, _) = wav(3, 32, 7);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("binding", &b));
    let mut forged = s.clone();
    forged.identity.source ^= 1;
    assert!(p.validate(&forged).is_err());
    forged = s.clone();
    forged.decode_generation += 1;
    assert!(p.validate(&forged).is_err());
    allowed.store(false, Ordering::Release);
    let (cancel, _) = cancellation(&s);
    assert!(p.open(&s, cancel).is_err());
}
#[test]
fn source_permit_and_readonly_lease_retire_before_registry_reuse() {
    let f = Fixture::new();
    let (b, _) = wav(1, 32, 7);
    let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let s = register(&mut p, f.put("one", &b));
    let (cancel, _) = cancellation(&s);
    let pin = p.pin(&s).unwrap();
    let mut source = p.open(&s, cancel.clone()).unwrap();
    assert!(p.open(&s, cancel.clone()).is_err());
    assert!(p.unregister(s.identity).is_err());
    source.retire().unwrap();
    assert!(p.open(&s, cancel.clone()).is_err());
    drop(source);
    assert!(p.unregister(s.identity).is_err());
    drop(pin);
    p.unregister(s.identity).unwrap();
}
#[test]
fn cancellation_before_native_callback_is_sticky_and_never_reports_eof() {
    let f = Fixture::new();
    let (b, _) = wav(3, 32, 7);
    let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let s = register(&mut p, f.put("cancel", &b));
    let (cancel, control) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    control.request(6).unwrap();
    let mut sink = Sink::new(&s);
    assert_eq!(
        source.consume(fence(&s), &mut sink),
        Err(ReadFailure::Source(transport::SourceFault::Canceled))
    );
    assert!(sink.starts.is_empty());
    assert_eq!(
        p.diagnostic(s.identity).unwrap().cause,
        bridge::Cause::Canceled
    );
    assert!(source.consume(fence(&s), &mut sink).is_err());
    source.retire().unwrap();
}
#[test]
fn rejected_consumer_is_not_replayed_as_a_valid_chunk_or_eof() {
    let f = Fixture::new();
    let (b, _) = wav(3, 32, 7);
    let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let s = register(&mut p, f.put("consumer", &b));
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    struct Reject(usize);
    impl ChunkConsumer for Reject {
        fn push(&mut self, _: processing::Input<'_>) -> transport::Result<()> {
            self.0 += 1;
            Err(transport::Error::Capacity)
        }
    }
    let mut sink = Reject(0);
    assert_eq!(
        source.consume(fence(&s), &mut sink),
        Err(ReadFailure::Consumer(transport::Error::Capacity))
    );
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert_eq!(sink.0, 1);
    source.retire().unwrap();
}
#[test]
fn malformed_wav_does_not_trigger_an_optional_decoder_retry() {
    let f = Fixture::new();
    let (mut b, _) = wav(1, 32, 7);
    b.truncate(b.len() - 1);
    let e = match bridge::inspect(f.put("corrupt.aac", &b), Default::default()) {
        Err(e) => e,
        Ok(_) => panic!("Truncated PCM admitted"),
    };
    assert_ne!(e.diagnostic.cause, bridge::Cause::CapabilityPending);
}

#[test]
fn registry_is_bounded_and_source_tokens_cannot_alias_across_providers() {
    let f = Fixture::new();
    let (b, _) = wav(1, 32, 3);
    let mut a = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let mut other = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let first = register(&mut a, f.put("a", &b));
    let second = register(&mut other, f.put("b", &b));
    assert_ne!(first.identity.source, second.identity.source);
    assert!(a.validate(&second).is_err());
    register(&mut a, f.put("c", &b));
    register(&mut a, f.put("d", &b));
    let i = bridge::inspect(f.put("e", &b), Default::default()).unwrap();
    let d = decision(i.spec().unwrap());
    assert_eq!(
        a.register(i, stamp(), d).unwrap_err().diagnostic.cause,
        bridge::Cause::Limit
    );
}

#[test]
fn consumer_failure_wins_over_simultaneous_cancel_and_advanced_input_is_not_replayed() {
    let f = Fixture::new();
    let (b, _) = wav(3, 64, 3);
    let mut p = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let s = register(&mut p, f.put("race", &b));
    let (cancel, control) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    struct Race(Arc<transport::Control>, usize);
    impl ChunkConsumer for Race {
        fn push(&mut self, _: processing::Input<'_>) -> transport::Result<()> {
            self.1 += 1;
            self.0.request(6).unwrap();
            Err(transport::Error::Capacity)
        }
    }
    let mut sink = Race(control, 0);
    assert_eq!(
        source.consume(fence(&s), &mut sink),
        Err(ReadFailure::Consumer(transport::Error::Capacity))
    );
    assert_eq!(
        p.diagnostic(s.identity).unwrap().cause,
        bridge::Cause::Consumer
    );
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert_eq!(sink.1, 1);
    assert!(p.completion(s.identity).is_none());
    source.retire().unwrap();
}

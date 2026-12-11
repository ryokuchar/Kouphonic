// GPL-3.0-only. Included by the immutable R15 original-provider diagnostic.
#[derive(serde::Deserialize)]
struct CorruptionCase {
    id: String,
    media: String,
    reference: String,
    channels: usize,
    mask: u32,
    rate: u32,
    frames: u64,
    integer_bits: u8,
}
fn corruption_leg(
    runtime: &Arc<bridge::OptionalRuntime>,
    root: &Path,
    damaged: &CorruptionCase,
    force: bool,
    serial: u64,
) -> serde_json::Value {
    let case = Case {
        expected_integrity: 4,
        expected_stream: None,
        expected_streams: None,
        expected_defaults: None,
        known_total: true,
        trim_known: true,
        id: damaged.id.clone(),
        media: damaged.media.clone(),
        reference: damaged.reference.clone(),
        channels: damaged.channels,
        mask: damaged.mask,
        rate: damaged.rate,
        frames: damaged.frames,
        integer_bits: Some(damaged.integer_bits),
        tolerance: 0.0,
        anchors: vec![0],
    };
    let path = root.join(&case.media);
    let mut provider = bridge::DecoderProvider::with_runtime(
        Authority(Arc::new(AtomicBool::new(true))),
        runtime.clone(),
    );
    let inspected = provider
        .inspect(import_source::identify(&path).unwrap(), Default::default())
        .unwrap();
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(serial), decision(spec, force))
        .unwrap();
    let ctrl = control(&segment);
    let mut source = provider
        .open(&segment, ctrl.cancellation(segment.identity.output_epoch))
        .unwrap();
    let expected: Vec<f64> = fs::read(root.join(&case.reference))
        .unwrap()
        .chunks_exact(4)
        .map(|v| f64::from(i32::from_le_bytes(v.try_into().unwrap())) / 2147483648.0)
        .collect();
    let mut sink = Sink {
        case: &case,
        expected: &expected,
        at: 0,
        identity: segment.identity,
        force,
        calls: 0,
    };
    let original_generation = source.decode_generation();
    let mut failure = None;
    for _ in 0..10000 {
        let before = (sink.at, sink.calls);
        match source.consume(fence(&segment), &mut sink) {
            Ok(ReadStatus::Chunk) => assert!(sink.at > before.0),
            Ok(ReadStatus::VerifiedEnd { .. }) => panic!("Corrupt source must not publish clean EOF"),
            Err(error) => {
                assert_eq!((sink.at, sink.calls), before, "Failure must not publish PCM");
                failure = Some(error);
                break;
            }
        }
    }
    let failure = failure.expect("Bounded corrupt source must fail");
    assert!(sink.at > 0 && sink.calls > 0, "Preserve original valid prefix");
    assert!(matches!(failure, ReadFailure::Source(transport::SourceFault::Malformed)));
    let diagnostic = provider.diagnostic(segment.identity).expect("Typed original cause");
    assert_eq!(diagnostic.cause, bridge::Cause::Malformed);
    assert_eq!(source.decode_generation(), original_generation);
    assert!(provider.completion(segment.identity).is_none());
    assert!(provider.optional_completion(segment.identity).is_none());
    for _ in 0..3 {
        let before = (sink.at, sink.calls);
        // Existing SourceGuard contract: operations after terminal ownership
        // return Internal before any backend call; the original typed diagnostic
        // remains Malformed and must never be overwritten by that refusal.
        assert_eq!(source.consume(fence(&segment), &mut sink), Err(ReadFailure::Source(transport::SourceFault::Internal)));
        assert_eq!((sink.at, sink.calls), before);
        assert_eq!(provider.diagnostic(segment.identity), Some(diagnostic.clone()));
    }
    assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
    let accepted_prefix = sink.at;
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(&path).unwrap());
    serde_json::json!({"id":case.id,"force_f64":force,"accepted_prefix":accepted_prefix,"cause":"Malformed","sticky_original_diagnostic_repeats":3,"no_failure_PCM_or_EOF":true,"original_pin_released":true,"passed":true})
}

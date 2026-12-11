//! GPL-3.0-only. Narrow F1/F2 controls; no native endpoint or application launch.
use super::*;

#[test]
fn repair_retired_predecessor_keeps_live_authority_while_successor_is_active() {
    struct Selective(Arc<AtomicU64>);
    impl bridge::Authority for Selective {
        fn validate(&mut self, s: &transport::worker::Segment) -> bridge::Result<()> {
            if self.0.load(Ordering::Acquire) == s.identity.segment {
                return Err(bridge::Error {
                    fault: transport::SourceFault::SourceChanged,
                    diagnostic: bridge::Diagnostic {
                        cause: bridge::Cause::Stale,
                        os_code: None,
                        detail: "Retained segment revoked".into(),
                    },
                });
            }
            Ok(())
        }
    }
    let f = Fixture::new();
    let (data, _) = wav(1, 32, 1);
    let revoked = Arc::new(AtomicU64::new(0));
    let mut provider = bridge::DecoderProvider::new(Selective(revoked.clone()));
    let mut admit = |name: &str, id: u64| {
        let i = bridge::inspect(f.put(name, &data), Default::default()).unwrap();
        let d = decision(i.spec().unwrap());
        let mut st = stamp();
        st.track_segment = id;
        provider.register(i, st, d).unwrap()
    };
    let a = admit("retained-a", 17);
    let b = admit("active-b", 18);
    let path_a = f.0.join("retained-a");
    let mut pin_a = provider.pin(&a).unwrap();
    let mut pin_b = provider.pin(&b).unwrap();
    let (cancel, _) = cancellation(&a);
    let mut source_a = provider.open(&a, cancel).unwrap();
    let mut sink = Sink::new(&a);
    source_a.consume(fence(&a), &mut sink).unwrap();
    assert_eq!(
        source_a.consume(fence(&a), &mut sink).unwrap(),
        ReadStatus::VerifiedEnd { source_end: 1 }
    );
    source_a.retire().unwrap();
    drop(source_a);
    let (cancel, _) = cancellation(&b);
    let mut source_b = provider.open(&b, cancel).unwrap();
    revoked.store(17, Ordering::Release);
    assert_eq!(pin_a.validate(), Err(transport::SourceFault::SourceChanged));
    assert_eq!(pin_b.validate(), Ok(()));
    let mut sink_b = Sink::new(&b);
    assert_eq!(
        source_b.consume(fence(&b), &mut sink_b),
        Ok(ReadStatus::Chunk)
    );
    assert!(std::fs::remove_file(&path_a).is_err());
    source_b.retire().unwrap();
    drop(source_b);
    drop(provider);
    // Authority and the read-only pin survive the registry/provider itself.
    assert_eq!(pin_a.validate(), Err(transport::SourceFault::SourceChanged));
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path_a)
            .is_err()
    );
    drop(pin_a);
    drop(pin_b);
    assert_eq!(std::fs::read(&path_a).unwrap(), data);
}

#[test]
fn repair_direct_consumer_checks_authority_and_never_replays_revoked_source() {
    let f = Fixture::new();
    let (data, _) = wav(3, 32, 7);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("direct", &data));
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    allowed.store(false, Ordering::Release);
    let mut sink = Sink::new(&s);
    assert_eq!(
        source.consume(fence(&s), &mut sink),
        Err(ReadFailure::Source(transport::SourceFault::SourceChanged))
    );
    assert!(sink.starts.is_empty());
    assert!(p.completion(s.identity).is_none());
    assert_eq!(
        p.diagnostic(s.identity).unwrap().cause,
        bridge::Cause::Stale
    );
    allowed.store(true, Ordering::Release);
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert!(sink.starts.is_empty());
    source.retire().unwrap();
}

#[test]
fn repair_revocation_during_callback_is_fenced_before_success_or_eof() {
    let f = Fixture::new();
    let (data, _) = wav(3, 64, 7);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("callback-revoke", &data));
    let (cancel, _) = cancellation(&s);
    let mut source = p.open(&s, cancel).unwrap();
    struct Revoke(Arc<AtomicBool>, usize);
    impl ChunkConsumer for Revoke {
        fn push(&mut self, _: processing::Input<'_>) -> transport::Result<()> {
            self.1 += 1;
            self.0.store(false, Ordering::Release);
            Ok(())
        }
    }
    let mut sink = Revoke(allowed, 0);
    assert_eq!(
        source.consume(fence(&s), &mut sink),
        Err(ReadFailure::Source(transport::SourceFault::SourceChanged))
    );
    assert_eq!(sink.1, 1);
    assert!(p.completion(s.identity).is_none());
    assert!(source.consume(fence(&s), &mut sink).is_err());
    assert_eq!(sink.1, 1);
    source.retire().unwrap();
}

#[test]
fn repair_ogg_header_table_and_packet_prefix_truncation_are_malformed() {
    let f = Fixture::new();
    for (index, bytes) in [
        b"OggS".to_vec(),
        {
            let mut h = vec![0; 27];
            h[..4].copy_from_slice(b"OggS");
            h[26] = 255;
            h
        },
        {
            let mut h = vec![0; 32];
            h[..4].copy_from_slice(b"OggS");
            h[26] = 1;
            h[27] = 8;
            h
        },
    ]
    .into_iter()
    .enumerate()
    {
        let e = match bridge::inspect(
            f.put(&format!("truncated-{index}"), &bytes),
            Default::default(),
        ) {
            Err(e) => e,
            Ok(_) => panic!("Truncation admitted"),
        };
        assert_eq!(e.fault, transport::SourceFault::Malformed);
        assert_eq!(e.diagnostic.cause, bridge::Cause::Malformed);
        assert_eq!(e.diagnostic.os_code, None);
    }
    let mut valid_prefix = vec![0; 36];
    valid_prefix[..4].copy_from_slice(b"OggS");
    valid_prefix[26] = 1;
    valid_prefix[27] = 8;
    valid_prefix[28..].copy_from_slice(b"OpusHead");
    assert_eq!(
        bridge::inspect(f.put("opus-prefix", &valid_prefix), Default::default())
            .unwrap()
            .availability(),
        bridge::Availability::PendingOptionalFfmpeg(bridge::OptionalFormat::OggOpus)
    );
}

#[test]
fn repair_inspection_preserves_cancellation_and_real_os_error() {
    let f = Fixture::new();
    let cancel = kouphonic_decoder_core::Cancellation::default();
    cancel.request();
    let e = match bridge::inspect(f.put("canceled-ogg", b"OggS"), cancel) {
        Err(e) => e,
        Ok(_) => panic!(),
    };
    assert_eq!(e.fault, transport::SourceFault::Canceled);
    assert_eq!(e.diagnostic.cause, bridge::Cause::Canceled);
    assert_eq!(e.diagnostic.os_code, None);
    let observed = f.put("removed-before-open", b"OggS");
    std::fs::remove_file(&observed.path).unwrap();
    let e = match bridge::inspect(observed, Default::default()) {
        Err(e) => e,
        Ok(_) => panic!(),
    };
    let code = e.diagnostic.os_code.expect("Real Windows error retained");
    assert_ne!(code, 0);
    assert_eq!(e.fault, transport::SourceFault::ReadIo(code));
    assert_eq!(e.diagnostic.cause, bridge::Cause::Io);
}

// The three original failing independent controls, retained without assertion changes.
#[test]
fn review_revoked_membership_reaches_retained_lease() {
    let f = Fixture::new();
    let (b, _) = wav(1, 32, 7);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("revoked-lease", &b));
    let mut lease = p.pin(&s).unwrap();
    allowed.store(false, Ordering::Release);
    assert_eq!(p.validate(&s), Err(transport::SourceFault::SourceChanged));
    let actual = lease.validate();
    println!("REVOKED_LEASE actual={actual:?}");
    assert_eq!(actual, Err(transport::SourceFault::SourceChanged));
}

#[test]
fn review_worker_rechecks_revoked_membership_before_pcm() {
    let f = Fixture::new();
    let (b, _) = wav(1, 32, 1027);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut p = bridge::DecoderProvider::new(Authority(allowed.clone()));
    let s = register(&mut p, f.put("revoked-worker", &b));
    let (writer, reader, control) = transport::transport(
        &s.decision,
        transport::Fence {
            epoch: 5,
            device: 9,
            session: 7,
            settings: 13,
        },
        128,
        128,
    )
    .unwrap();
    let mut worker = transport::worker::Worker::new(p, writer);
    worker.start(s, None).unwrap();
    allowed.store(false, Ordering::Release);
    let actual = worker.pump(&transport::worker::Monotonic::default());
    println!("REVOKED_WORKER actual={actual:?}");
    // Drop the fake transport and worker normally, without invoking native output.
    drop(worker);
    drop(reader);
    drop(control);
    assert_eq!(
        actual,
        Err(transport::Error::Source(
            transport::SourceFault::SourceChanged
        ))
    );
}

#[test]
fn review_truncated_recognized_ogg_is_malformed_not_read_io() {
    let f = Fixture::new();
    let error = match bridge::inspect(f.put("short-ogg.wav", b"OggS"), Default::default()) {
        Err(e) => e,
        Ok(_) => panic!("Truncated Ogg admitted"),
    };
    println!(
        "TRUNCATED_OGG fault={:?} diagnostic={:?}",
        error.fault, error.diagnostic
    );
    assert_eq!(error.fault, transport::SourceFault::Malformed);
    assert_eq!(error.diagnostic.cause, bridge::Cause::Malformed);
}

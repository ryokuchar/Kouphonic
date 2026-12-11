// GPL-3.0-only. Explicit lifecycle fixtures; not native/owner join evidence.
use super::*;
fn id(epoch: u64, segment: u64) -> pcm::Identity {
    pcm::Identity {
        output_epoch: epoch,
        segment,
        source: segment.into(),
        ..Default::default()
    }
}
fn mailbox() -> EqMailbox {
    EqMailbox {
        enabled: true,
        ..Default::default()
    }
}
fn report() -> s::serial::Retirement {
    s::serial::Retirement {
        decoder: None,
        source_cleanup: None,
        output: None,
        cursor: Default::default(),
        submissions: Default::default(),
        output_ack: true,
        source_retired: true,
        output_released: true,
    }
}
#[test]
fn promotion_requires_actual_source_ack_not_only_cursor_label() {
    let mut q = mailbox();
    let a = id(1, 1);
    let b = id(1, 2);
    q.promoted(Some(a), b).unwrap();
    let promotion = q.take().unwrap();
    assert_eq!(q.ack(promotion.key()), Err(EqLifecycleError::Busy));
    assert!(q.blocks_successor());
    q.source_retired(a).unwrap();
    let retired = q.take().unwrap();
    assert!(matches!(retired.kind(),EqPlaybackEventKind::SourceRetired {identity} if *identity==a));
    assert!(Arc::ptr_eq(&retired, &q.take().unwrap())); // PendingCompiler retains same event.
    q.ack(retired.key()).unwrap();
    assert!(q.blocks_successor());
    q.ack(promotion.key()).unwrap();
    assert!(!q.blocks_successor());
    assert!(!q.pending());
    assert_eq!(q.ack(retired.key()), Err(EqLifecycleError::Stale));
}
#[test]
fn unsafe_or_unknown_output_proof_cannot_ack_or_open_output() {
    for case in 0..5 {
        let mut q = mailbox();
        let mut r = report();
        if case == 0 {
            r.output_released = false;
        }
        if case == 1 {
            r.source_retired = false;
        }
        if case == 2 {
            r.source_cleanup = Some(crate::playback::typed_transport::Error::Clock);
        }
        let proof = if case == 3 {
            EqOutputRetired::unconfirmed(NonZeroU64::new(1).unwrap())
        } else {
            EqOutputRetired::from_retirement(NonZeroU64::new(1).unwrap(), &r, case != 4)
        };
        q.output_retired(proof).unwrap();
        let event = q.take().unwrap();
        assert!(q.blocks_output());
        assert_eq!(q.ack(event.key()), Err(EqLifecycleError::UnsafeRetirement));
        assert!(Arc::ptr_eq(&event, &q.take().unwrap()));
        assert!(q.pending());
    }
}
#[test]
fn output_priority_and_exact_epoch_ack_preserve_newer_events() {
    let mut q = mailbox();
    q.source_retired(id(2, 2)).unwrap();
    let next = q.take().unwrap();
    q.output_retired(EqOutputRetired::from_retirement(
        NonZeroU64::new(1).unwrap(),
        &report(),
        true,
    ))
    .unwrap();
    let old = q.take().unwrap();
    assert_eq!(old.key().output_epoch().get(), 1);
    q.ack(old.key()).unwrap();
    assert!(q.blocks_successor());
    assert!(Arc::ptr_eq(&next, &q.take().unwrap()));
    assert_eq!(q.ack(old.key()), Err(EqLifecycleError::Stale));
}
#[test]
fn fixed_capacity_reserves_output_completion_and_checks_counter() {
    let mut q = mailbox();
    for segment in 1..=5 {
        q.source_retired(id(1, segment)).unwrap();
    }
    assert_eq!(q.source_retired(id(1, 6)), Err(EqLifecycleError::Capacity));
    q.output_retired(EqOutputRetired::from_retirement(
        NonZeroU64::new(1).unwrap(),
        &report(),
        true,
    ))
    .unwrap();
    let output = q.take().unwrap();
    assert!(matches!(
        output.kind(),
        EqPlaybackEventKind::OutputRetired { .. }
    ));
    q.ack(output.key()).unwrap();
    assert!(!q.pending());
    let mut q = mailbox();
    q.next = u64::MAX;
    assert_eq!(
        q.source_retired(id(1, 1)),
        Err(EqLifecycleError::CounterExhausted)
    );
    assert!(!q.pending());
}

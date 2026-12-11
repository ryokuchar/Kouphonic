//! Fence, cancellation and first-error controls on the actual shared guard.
use super::*;
#[path = "support/audio_quality.rs"]
mod fixture;

struct TestAuthority {
    calls: usize,
    cancel: Option<Arc<transport::Control>>,
    fail: bool,
}
impl Authority for TestAuthority {
    fn validate(&mut self, _: &worker::Segment) -> Result<()> {
        self.calls += 1;
        if let Some(control) = &self.cancel {
            control.request(2).unwrap();
        }
        if self.fail {
            Err(failure(
                transport::SourceFault::SourceChanged,
                Cause::ConfigurationChanged,
                "Authority rejected source",
            ))
        } else {
            Ok(())
        }
    }
}
fn guard() -> (SourceGuard<TestAuthority>, Arc<transport::Control>) {
    let segment = fixture::segment();
    let (_, _, control) = fixture::transport(&segment);
    let guard = SourceGuard::new(
        segment,
        control.cancellation(1),
        Rc::new(RefCell::new(TestAuthority {
            calls: 0,
            cancel: None,
            fail: false,
        })),
        Arc::new(Mutex::new(None)),
    );
    (guard, control)
}
fn fence(guard: &SourceGuard<TestAuthority>) -> SourceFence {
    SourceFence {
        identity: guard.segment().identity,
        decode_generation: guard.segment().decode_generation,
    }
}

#[test]
fn stale_fence_checks_every_identity_field_without_poisoning_owner() {
    let (mut guard, _) = guard();
    let current = fence(&guard);
    for field in 0..11 {
        let mut stale = current;
        match field {
            0 => stale.identity.source += 1,
            1 => stale.identity.source_generation += 1,
            2 => stale.identity.stream += 1,
            3 => stale.identity.session += 1,
            4 => stale.identity.spec_revision += 1,
            5 => stale.identity.output_epoch += 1,
            6 => stale.identity.device_generation += 1,
            7 => stale.identity.settings_revision += 1,
            8 => stale.identity.segment += 1,
            9 => stale.identity.handoff_ticket += 1,
            10 => stale.decode_generation += 1,
            _ => unreachable!(),
        }
        assert_eq!(
            guard.check_fence(stale),
            Err(transport::SourceFault::SourceChanged)
        );
        assert_eq!(guard.check_fence(current), Ok(()));
        assert!(guard.diagnostic.lock().unwrap().is_none());
    }
    assert_eq!(guard.authority.borrow().calls, 0);
    assert!(!guard.local_cancel().is_requested());
    guard.mark_terminal();
    assert_eq!(
        guard.check_fence(current),
        Err(transport::SourceFault::Internal)
    );
    let mut stale = current;
    stale.decode_generation += 1;
    assert_eq!(
        guard.check_fence(stale),
        Err(transport::SourceFault::SourceChanged)
    );
}

#[test]
fn stale_fence_rejection_has_no_diagnostic_allocation() {
    let (guard, _) = guard();
    let mut wrong = fence(&guard);
    wrong.decode_generation += 1;
    let (_, calls, bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1024 {
            assert_eq!(guard.check_fence(std::hint::black_box(wrong)),
                Err(transport::SourceFault::SourceChanged));
        }
    });
    println!("STALE_FENCE calls={calls} requested_bytes={bytes}");
    assert_eq!((calls, bytes), (0, 0));
    assert!(guard.diagnostic.lock().unwrap().is_none());
    assert_eq!(guard.authority.borrow().calls, 0);
}

#[test]
fn success_publication_checks_cancel_on_each_side_of_authority() {
    let (guard, control) = guard();
    control.request(2).unwrap();
    let error = guard.publication_check("before", "after").unwrap_err();
    assert_eq!(error.diagnostic.detail, "before");
    assert_eq!(guard.authority.borrow().calls, 0);
    assert!(guard.local_cancel().is_requested());

    let (guard, control) = self::guard();
    guard.authority.borrow_mut().cancel = Some(control);
    let error = guard.publication_check("before", "after").unwrap_err();
    assert_eq!(error.diagnostic.detail, "after");
    assert_eq!(guard.authority.borrow().calls, 1);
    assert!(guard.local_cancel().is_requested());
}

#[test]
fn authority_error_precedes_concurrent_cancel_and_first_error_survives() {
    let (mut guard, control) = guard();
    {
        let mut authority = guard.authority.borrow_mut();
        authority.cancel = Some(control);
        authority.fail = true;
    }
    let error = guard.publication_check("before", "after").unwrap_err();
    assert_eq!(error.diagnostic.cause, Cause::ConfigurationChanged);
    assert!(guard.cancel_requested());
    assert!(
        !guard.local_cancel().is_requested(),
        "Failed authority does not reach the later relay"
    );
    assert_eq!(guard.fail(error), transport::SourceFault::SourceChanged);
    let cancel = guard.check_cancel("later cancellation").unwrap_err();
    assert_eq!(guard.fail(cancel), transport::SourceFault::Canceled);
    let diagnostic = guard.diagnostic.lock().unwrap();
    assert_eq!(
        diagnostic.as_ref().unwrap().detail,
        "Authority rejected source"
    );
    assert_eq!(
        guard.check_fence(fence(&guard)),
        Err(transport::SourceFault::Internal)
    );
}

#[test]
fn reentrant_authority_fails_closed_without_panicking_or_replacing_cause() {
    let (mut guard, _) = guard();
    let authority = guard.authority.clone();
    let borrowed = authority.borrow_mut();
    let error = guard.publication_check("before", "after").unwrap_err();
    assert_eq!(
        error.diagnostic.detail,
        "Authority validation is already borrowed"
    );
    assert_eq!(error.diagnostic.cause, Cause::Stale);
    assert_eq!(guard.fail(error), transport::SourceFault::Internal);
    assert_eq!(borrowed.calls, 0);
    assert!(!guard.local_cancel().is_requested());
}


#[test]
fn provider_resource_registered_diagnostics_retain_three_original_strings_after_source_drop() {
    let mut guards: [_; MAX_REGISTERED] = std::array::from_fn(|_| guard());
    // These aliases stand for the original registered Entry diagnostic handles.
    // Only SourceGuard's real first-failure operation writes their payloads.
    let stored = guards.each_ref().map(|(guard, _)| guard.diagnostic.clone());
    let input = "🙂".repeat(512);
    let (_, calls, bytes) = crate::performance_support::allocations(|| {
        for (guard, _) in &mut guards {
            assert_eq!(
                guard.fail(failure(
                    transport::SourceFault::ReadIo(1117),
                    Cause::Io,
                    input.as_str(),
                )),
                transport::SourceFault::ReadIo(1117)
            );
        }
    });
    assert_eq!(calls, MAX_REGISTERED as u64);
    assert_eq!(bytes, REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES as u64);
    let pointers = stored.each_ref().map(|owner| {
        let row = owner.lock().unwrap();
        let detail = &row.as_ref().unwrap().detail;
        assert_eq!(detail, &input);
        assert_eq!(detail.len(), diagnostic_text::BYTES);
        assert_eq!(detail.capacity(), diagnostic_text::BYTES);
        detail.as_ptr()
    });
    for ((guard, _), pointer) in guards.iter_mut().zip(pointers) {
        guard.fail(failure(transport::SourceFault::Canceled, Cause::Canceled, "later"));
        assert_eq!(
            guard.diagnostic.lock().unwrap().as_ref().unwrap().detail.as_ptr(),
            pointer,
            "Later errors must not replace the retained first allocation"
        );
    }
    // Decoder/guard destruction gives no credit for still-registered Strings.
    drop(guards);
    for (owner, pointer) in stored.iter().zip(pointers) {
        assert_eq!(Arc::strong_count(owner), 1);
        let row = owner.lock().unwrap();
        let first = row.as_ref().unwrap();
        assert_eq!(first.detail.as_ptr(), pointer);
        assert_eq!(first.detail, input);
        assert_eq!(first.cause, Cause::Io);
    }
    // No deallocation receipt is inferred; final String destruction follows
    // the last actual strong owner, whereas this quote stays fully reserved.
}

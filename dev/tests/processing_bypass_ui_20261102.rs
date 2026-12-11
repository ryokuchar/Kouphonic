//! Pure projection controls; no device, storage, or native application launch.
use super::*;

#[test]
fn saved_bypass_never_invents_actual_or_applied() {
    let mut saved = EqDocument::default();
    saved.processing_bypassed = true;
    let status = processing_status(&saved, None, None, None);
    assert!(status.contains("Saved bypass: on"));
    assert!(status.contains("no successful content-write receipt"));
    assert!(!status.contains("Actual processing: optional processing bypassed"));
    let operation = ProcessingOperationObservation {
        token: OperationToken::new(1).unwrap(),
        document: saved.revision,
        phase: ProcessingOperationPhase::Applied,
    };
    let status = processing_status(&saved, None, Some(operation), None);
    assert!(status.contains("no successful content-write receipt"));
    assert!(status.contains("actual mode is shown separately"));
}

#[test]
fn pending_and_refused_are_distinct_and_do_not_claim_applied() {
    let saved = EqDocument::default();
    let mut operation = ProcessingOperationObservation {
        token: OperationToken::new(1).unwrap(),
        document: saved.revision,
        phase: ProcessingOperationPhase::PendingUnsent {
            reason: ProcessingPendingReason::PendingForSuccessor,
            watch: ProcessingProgressWatch {
                kind: ProcessingProgressKind::SourceReady,
                sequence: 7,
            },
        },
    };
    let pending = processing_status(&saved, None, Some(operation), None);
    assert!(pending.contains("Pending successor source facts"));
    assert!(!pending.contains("refused"));
    operation.phase = ProcessingOperationPhase::RefusedDeferred;
    let refused = processing_status(&saved, None, Some(operation), None);
    assert!(refused.contains("Live request refused"));
    assert!(!refused.contains("Pending successor"));
}

#[test]
fn bypass_preview_is_dry_without_deleting_requested_profile() {
    let mut saved = EqDocument::default();
    let id = saved.active_profile_id;
    saved = saved
        .apply_action(&ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true,
        })
        .unwrap();
    saved = saved
        .apply_action(&ProfileAction::AddPoint { profile: id })
        .unwrap();
    saved = saved
        .apply_document_action(&ProcessingDocumentAction::SetBypassed(true))
        .unwrap();
    let original = saved.active_profile().unwrap().clone();
    let mut editor = Editor::new(OperationToken::new(1).unwrap());
    editor.publish(
        EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
        &mut |_| Admission::Unavailable,
    );
    let preview =
        make_graph_intent(&editor, Some((48000, kouphonic::pcm::Precision::F64))).unwrap();
    assert!(!preview.shape.enabled);
    assert_eq!(preview.shape.points, original.points);
    assert_eq!(editor.profile(), Some(&original));
}

library_fixture_tests! {
    fn typed_graph_observation(
        owner: &EditorViewModel,
        representation: u64,
        binding: u64,
        phase: ProcessingSpanPhase,
    ) -> (ProcessingWriteObservation, Arc<DspKey>) {
        use std::num::NonZeroU64;
        let applied = owner.applied.as_ref().unwrap();
        let key = &applied.key;
        let intent = ProcessingIntent::capture(&owner.saved, key.dsp_revision).unwrap();
        let representation = RepresentationIncarnation::new(NonZeroU64::new(representation).unwrap());
        let binding = SourceBindingSerial::new(binding).unwrap();
        let transaction = NativeTransactionId::new(NonZeroU64::new(key.identity.output_epoch).unwrap(), NonZeroU64::new(key.identity.device_generation).unwrap(), NonZeroU64::new(1).unwrap());
        let span = applied.accepted_span.span;
        let extent = NativeTransactionExtent::new(transaction, span).unwrap();
        let content = ContentWriteSpan::new(extent, key.identity, span, span).unwrap();
        let observation = ProcessingWriteObservation::new(content, intent, representation, binding, phase).unwrap();
        let key = Arc::new(key.clone());
        (observation, key)
    }

    #[test]
    fn graph_receipt_disappearance_same_document_successor_and_transition_withhold_actual() {
        use kouphonic::pcm::Precision;
        let view = crate::ui::tests::isolated_component();
        let binding = Binding::attach(&view, OperationToken::new(1).unwrap(), |_| Admission::Unavailable);
        let geometry = crate::ui::eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
        let (owner_a, publication_a) = crate::ui::eq_graph_binding_tests::graph_receipt_fixture(geometry, 1);
        let (receipt_a, key_a) = typed_graph_observation(&owner_a, 1, 1, ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered));
        binding.publish(owner_a.clone(), None);
        binding.set_preview_tuple(48000, Precision::F32);
        view.invoke_eq_open();
        assert_eq!(binding.inject_graph(publication_a.clone()), Err(eq_graph::GraphError::Identity), "Legacy Applied cannot supply typed receipt/incarnations");
        binding.publish_processing_graph_status(false, Some((receipt_a, key_a.clone())), None, None);
        binding.inject_processing_graph(publication_a.clone(), &(receipt_a, key_a.clone())).unwrap();
        binding.finish_graph_test();
        assert!(!view.get_eq_actual_path().is_empty());

        binding.publish_processing_graph_status(false, None, None, None);
        assert!(view.get_eq_actual_path().is_empty());
        assert_eq!(binding.inject_processing_graph(publication_a.clone(), &(receipt_a, key_a.clone())), Err(eq_graph::GraphError::Identity));
        assert!(view.get_eq_actual_path().is_empty());

        let mut owner_b = owner_a.clone();
        let applied_key_b = {
        let applied_b = owner_b.applied.as_mut().unwrap();
        applied_b.key.identity.source += 1;
        applied_b.key.identity.source_generation += 1;
        applied_b.key.identity.segment += 1;
        applied_b.key.identity.handoff_ticket += 1;
        applied_b.key.source.object_key = BoundedVec::new(vec![2; 40]).unwrap();
        applied_b.key.clone()
        };
        assert_eq!(owner_b.saved.revision, owner_a.saved.revision);
        let (receipt_b, key_b) = typed_graph_observation(&owner_b, 2, 2, ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered));
        let mut publication_b = publication_a.clone();
        publication_b.applied.as_mut().unwrap().0 = applied_key_b;
        binding.publish(owner_b.clone(), None);
        binding.publish_processing_graph_status(false, Some((receipt_b, key_b.clone())), None, None);
        assert!(view.get_eq_actual_path().is_empty());
        assert_eq!(binding.inject_processing_graph(publication_a.clone(), &(receipt_a, key_a.clone())), Err(eq_graph::GraphError::Identity));
        assert_eq!(binding.inject_processing_graph(publication_a, &(receipt_b, key_b.clone())), Err(eq_graph::GraphError::Identity));
        assert_eq!(binding.inject_processing_graph(publication_b.clone(), &(receipt_a, key_a.clone())), Err(eq_graph::GraphError::Identity));
        binding.inject_processing_graph(publication_b.clone(), &(receipt_b, key_b.clone())).unwrap();
        binding.finish_graph_test();
        assert!(!view.get_eq_actual_path().is_empty());

        let (transition, key) = typed_graph_observation(&owner_b, 2, 2, ProcessingSpanPhase::Transitioning { from: ProcessingMode::Filtered, to: ProcessingMode::Filtered });
        binding.publish_processing_graph_status(false, Some((transition, key)), None, None);
        assert!(view.get_eq_actual_path().is_empty());
        assert!(view.get_eq_processing_status().contains("transitioning"));
        assert_eq!(binding.inject_processing_graph(publication_b.clone(), &(receipt_b, key_b.clone())), Err(eq_graph::GraphError::Identity));
        binding.publish_processing_graph_status(false, Some((receipt_b, key_b.clone())), None, None);
        assert!(view.get_eq_actual_path().is_empty(), "Settled receipt alone cannot revive a withheld old curve");
        binding.inject_processing_graph(publication_b, &(receipt_b, key_b.clone())).unwrap();
        binding.finish_graph_test();
        assert!(!view.get_eq_actual_path().is_empty());
        binding.publish_processing_status(false, None, None, None);
        assert!(view.get_eq_actual_path().is_empty(), "Status without a complete graph descriptor withholds the curve");
    }

    #[test]
    fn settled_filtered_graph_join_requires_exact_incarnations_tuple_identity_and_span() {
        use kouphonic::pcm::{Precision, Conventional};
        let geometry = crate::ui::eq_graph::tests::publication(&[(1000., 6., 1.)], Precision::F32, 48000, true);
        let (owner, _) = crate::ui::eq_graph_binding_tests::graph_receipt_fixture(geometry, 1);
        let applied = owner.applied.as_ref().unwrap();
        let (actual, key) = typed_graph_observation(&owner, 1, 1, ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered));
        assert!(settled_filtered_graph_matches(actual, &key, applied));
        for field in 0..8 {
            let mut stale = applied.clone();
            match field {
                0 => stale.key.rate = 44100,
                1 => stale.key.precision = Precision::F64,
                2 => stale.key.layout = Conventional::Mono.layout(),
                3 => stale.key.identity.output_epoch += 1,
                4 => stale.key.identity.device_generation += 1,
                5 => stale.key.identity.source_generation += 1,
                6 => stale.key.source.object_key = BoundedVec::new(vec![3; 40]).unwrap(),
                7 => stale.accepted_span.span.start += 1,
                _ => unreachable!(),
            }
            assert!(!settled_filtered_graph_matches(actual, &key, &stale), "field={field}");
        }
        for (representation, binding) in [(2, 1), (1, 2)] {
            let (changed, _) = typed_graph_observation(&owner, representation, binding, ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered));
            assert!(!processing_graph_envelope_matches(Some(actual), Some(key.as_ref()), &(changed, key.clone())));
        }
        for field in 0..3 {
            use std::num::NonZeroU64;
            let original = actual.content();
            let mut physical = original.physical();
            let mut output = original.content_output();
            if field == 1 { physical.start += 1; }
            if field == 2 { output.start += 1; }
            let sequence = if field == 0 { 2 } else { 1 };
            let transaction = NativeTransactionId::new(original.transaction().output_epoch(), original.transaction().device_generation(), NonZeroU64::new(sequence).unwrap());
            let extent = NativeTransactionExtent::new(transaction, physical).unwrap();
            let content = ContentWriteSpan::new(extent, original.identity(), physical, output).unwrap();
            let changed = ProcessingWriteObservation::new(content, actual.intent(), actual.representation(), actual.source_binding(), actual.phase()).unwrap();
            assert!(!processing_graph_envelope_matches(Some(actual), Some(key.as_ref()), &(changed, key.clone())), "transaction/span field={field}");
        }
    }
}

//! Production graph startup and original-owner controls; no native window/audio.
use super::*;
use crate::performance_support::allocations;

#[test]
fn startup_retention_graph_stays_unallocated_until_first_visible_intent() {
    let view = crate::ui::tests::isolated_component();
    let (mut graph, calls, bytes) = allocations(|| GraphUi::new(&view));
    println!("STARTUP_RETENTION graph_new calls={calls} requested_bytes={bytes}");
    assert_eq!((calls, bytes), (0, 0));
    let ((), calls, bytes) = allocations(|| {
        for _ in 0..32 {
            graph.hide();
            graph.start();
            graph.collect();
        }
    });
    assert_eq!((calls, bytes), (0, 0));
    drop(graph);
    drop(view);
}

#[test]
fn startup_retention_graph_first_open_reuses_cache_and_joins_original_owner() {
    let view = crate::ui::tests::isolated_component();
    let mut graph = GraphUi::new(&view);
    let publication = super::super::eq_graph::tests::publication(
        &[(1000., 6., 1.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    assert!(graph.sync(publication.intent.clone(), None));
    let probe = graph.resource_probe();
    graph.inject(publication.clone(), None).unwrap();
    graph.start();
    assert!(probe.wait_idle());
    graph.collect();
    let vertices = graph.result.as_ref().unwrap().composite.clone();
    let cold = graph.counters();
    assert!(cold.evaluations > 0);
    for _ in 0..3 {
        graph.hide();
        graph.sync(publication.intent.clone(), None);
        graph.inject(publication.clone(), None).unwrap();
        graph.start();
        assert!(probe.wait_idle());
        graph.collect();
        assert_eq!(graph.counters().evaluations, cold.evaluations);
        assert!(Arc::ptr_eq(
            &vertices,
            &graph.result.as_ref().unwrap().composite
        ));
    }
    drop(graph);
    assert_eq!(probe.join_outcome(), (1, Some(true)));
    assert!(probe.shared_released());
    drop(view);
}

#[test]
fn startup_retention_graph_failed_first_start_is_sticky_and_never_replaces_owner() {
    let view = crate::ui::tests::isolated_component();
    let mut graph = GraphUi::new(&view);
    // The same terminal state that the real fallible Worker::new installs.
    assert!(graph.worker.set(None).is_ok());
    let publication = super::super::eq_graph::tests::publication(
        &[(1000., 6., 1.)],
        kouphonic::pcm::Precision::F32,
        48000,
        true,
    );
    for _ in 0..3 {
        graph.sync(publication.intent.clone(), None);
        graph.inject(publication.clone(), None).unwrap();
        graph.start();
        graph.collect();
        assert_eq!(graph.error, Some(GraphError::WorkerUnavailable));
        assert!(graph.worker().is_none());
        assert!(graph.result.is_none());
        graph.hide();
    }
}

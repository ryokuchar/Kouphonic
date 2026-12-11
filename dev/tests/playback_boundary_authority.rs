//! GPL-3.0-only. Original SQL registration/publication cutoff proof.
use super::*;
use crate::metadata::technical::Probe as _;
use crate::{collections::*, test_support::Sandbox, worker::collections as c};
use std::{
    thread,
    time::{Duration, Instant},
};

fn wait(mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}
fn call(w: &LibraryWorker, r: c::Request) -> c::Reply {
    w.try_collection(881, r, c::Cancellation::default())
        .unwrap();
    let mut result = None;
    wait(|| {
        result = w.poll_collection();
        result.is_some()
    });
    result.unwrap()
}
fn track(n: i64) -> TrackId {
    TrackId::new(n).unwrap()
}
fn stamp(w: &LibraryWorker, r: c::Request) -> CollectionStamp {
    let reply = call(w, r);
    let c::Response::Stamp(s) = reply.result().unwrap() else {
        panic!("stamp")
    };
    *s
}
fn state(w: &LibraryWorker) -> CollectionState {
    let reply = call(w, c::Request::State);
    let c::Response::State(s) = reply.result().unwrap() else {
        panic!("state")
    };
    *s
}
struct Probe;
impl crate::metadata::technical::Probe for Probe {
    fn probe(
        &self,
        source: &crate::import_source::IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<Facts, crate::metadata::technical::ProbeError> {
        if cancel.load(Ordering::Acquire) {
            return Err(crate::metadata::technical::ProbeError::Canceled);
        }
        let inspected = crate::decoder_provider::inspect(
            source.clone(),
            crate::decoder_core::Cancellation::default(),
        )
        .map_err(|_| crate::metadata::technical::ProbeError::Backend)?;
        Facts::from_symphonia(source, inspected.technical().unwrap())
    }
}
fn fixture() -> (Sandbox, LibraryWorker, [Facts; 3], CollectionStamp) {
    let sandbox = Sandbox::new("boundary-authority");
    let w = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    w.install_technical_probe(Arc::new(Probe)).unwrap();
    let mut facts = Vec::new();
    for i in 1..=3 {
        let path = sandbox.paths.root().join(format!("generated-{i}.wav"));
        crate::import::tests::tagged_wav(&path, "Boundary fixture");
        let source = crate::import_source::identify(&path).unwrap();
        facts.push(Probe.probe(&source, &AtomicBool::new(false)).unwrap());
        let id = w
            .try_import_source_with_mapping(
                SourceKind::File,
                &path,
                crate::metadata::text::Mapping::defaults(1).unwrap(),
            )
            .unwrap();
        wait(|| {
            let p = w.import_progress();
            p.request_id == id && p.retired
        });
        assert_eq!(w.import_progress().errors, 0);
    }
    let mut q = stamp(
        &w,
        c::Request::CreateQueue(CollectionName::new("Boundary queue").unwrap()),
    );
    for i in [1, 2] {
        q = stamp(
            &w,
            c::Request::AppendOne {
                stamp: q,
                track: track(i),
            },
        );
    }
    let selected = state(&w);
    call(
        &w,
        c::Request::Select {
            expected: selected,
            target: q,
            old: None,
        },
    )
    .result()
    .unwrap();
    (sandbox, w, facts.try_into().unwrap(), q)
}
fn register(
    w: &LibraryWorker,
    s: &Arc<boundary::Session>,
    q: CollectionStamp,
    f: &[Facts; 3],
) -> Result<u64, LibraryError> {
    w.playback_authority().register_boundary(
        track(1),
        &f[0],
        BoundaryProof {
            session: Arc::downgrade(s),
            authorization: s.gate.snapshot().authorization(),
            selected: state(w),
            stamp: q,
            predecessor: CollectionMember {
                track: track(1),
                ordinal: 0,
            },
            candidate: Some((
                CollectionMember {
                    track: track(2),
                    ordinal: 1,
                },
                f[1].clone(),
            )),
        },
    )
}
#[test]
fn boundary_sql_mutation_invalidates_before_publication_and_reproof_is_original() {
    let (_root, w, f, q) = fixture();
    let s = Arc::new(boundary::Session::new().unwrap());
    register(&w, &s, q, &f).unwrap();
    s.gate.authorize(1).unwrap();
    let held = w.control.boundaries.before_publication.arm();
    w.try_collection(
        882,
        c::Request::AppendOne {
            stamp: q,
            track: track(3),
        },
        c::Cancellation::default(),
    )
    .unwrap();
    wait(|| {
        w.control
            .boundaries
            .before_publication
            .reached
            .load(Ordering::Acquire)
    });
    assert!(
        s.gate.try_commit(1).is_err(),
        "original owner invalidates before SQL mutation dispatch"
    );
    assert!(
        w.poll_collection().is_none(),
        "no publication reply while actual worker is held"
    );
    drop(held);
    let mut reply = None;
    wait(|| {
        reply = w.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    let c::Response::Stamp(new) = reply.result().unwrap() else {
        panic!()
    };
    let next = *new;
    drop(reply);
    assert_ne!(q.revision, next.revision);
    assert!(register(&w, &s, q, &f).is_err());
    register(&w, &s, next, &f).unwrap();
    let serial = s.gate.snapshot().authorization();
    s.gate.authorize(serial).unwrap();
    let committed = s.gate.try_commit(serial).unwrap();
    let new = stamp(
        &w,
        c::Request::RemoveOne {
            stamp: next,
            track: track(3),
        },
    );
    assert_ne!(new.revision, next.revision);
    assert_eq!(
        s.gate.snapshot(),
        committed,
        "commit-first remains physically irrevocable"
    );
    w.playback_authority().retire_boundary(&s);
    w.shutdown().unwrap();
}
#[test]
fn boundary_sql_unrelated_queue_duplicate_and_read_operations_keep_candidate_eligible() {
    let (_root, w, f, q) = fixture();
    let other = stamp(
        &w,
        c::Request::CreateQueue(CollectionName::new("Other queue").unwrap()),
    );
    let s = Arc::new(boundary::Session::new().unwrap());
    register(&w, &s, q, &f).unwrap();
    s.gate.authorize(1).unwrap();
    let expected = s.gate.snapshot();
    stamp(
        &w,
        c::Request::AppendOne {
            stamp: other,
            track: track(3),
        },
    );
    assert_eq!(
        stamp(
            &w,
            c::Request::AppendOne {
                stamp: q,
                track: track(2)
            }
        ),
        q
    );
    call(&w, c::Request::Summary(q.id)).result().unwrap();
    call(
        &w,
        c::Request::Checkpoint {
            stamp: q,
            cursor: None,
        },
    )
    .result()
    .unwrap();
    call(
        &w,
        c::Request::Rename {
            stamp: q,
            name: CollectionName::new("Renamed queue").unwrap(),
        },
    )
    .result()
    .unwrap();
    assert_eq!(s.gate.snapshot(), expected);
    s.gate.try_commit(1).unwrap();
    w.shutdown().unwrap();
}
#[test]
fn boundary_sql_rejects_wrong_member_source_canceled_and_old_registration_retirement() {
    let (_root, w, f, q) = fixture();
    let old = Arc::new(boundary::Session::new().unwrap());
    register(&w, &old, q, &f).unwrap();
    let current = Arc::new(boundary::Session::new().unwrap());
    register(&w, &current, q, &f).unwrap();
    assert!(
        w.playback_authority()
            .register_boundary(
                track(1),
                &f[0],
                BoundaryProof {
                    session: Arc::downgrade(&current),
                    authorization: 1,
                    selected: state(&w),
                    stamp: q,
                    predecessor: CollectionMember {
                        track: track(1),
                        ordinal: 0
                    },
                    candidate: Some((
                        CollectionMember {
                            track: track(2),
                            ordinal: 0
                        },
                        f[1].clone()
                    )),
                }
            )
            .is_err(),
        "wrong captured occurrence cannot replace original registration"
    );
    w.playback_authority().retire_boundary(&old);
    current.gate.authorize(1).unwrap();
    stamp(
        &w,
        c::Request::AppendOne {
            stamp: q,
            track: track(3),
        },
    );
    assert!(current.gate.try_commit(1).is_err());
    assert_eq!(old.gate.snapshot().authorization(), 1);
    let canceled = Arc::new(boundary::Session::new().unwrap());
    canceled.gate.cancel();
    assert!(register(&w, &canceled, q, &f).is_err());
    let mut changed = f.clone();
    changed[0].modified_ns += 1;
    assert!(register(&w, &old, q, &changed).is_err());
    w.shutdown().unwrap();
}
#[test]
fn boundary_sql_terminal_publication_cancels_registered_gate_and_rejects_registration() {
    let (_root, w, f, q) = fixture();
    let s = Arc::new(boundary::Session::new().unwrap());
    register(&w, &s, q, &f).unwrap();
    s.gate.authorize(1).unwrap();
    w.request_shutdown();
    assert!(s.gate.try_commit(1).is_err());
    assert_eq!(s.gate.snapshot().state(), boundary::State::Canceled);
    assert!(
        w.playback_authority()
            .register_boundary(
                track(1),
                &f[0],
                BoundaryProof {
                    session: Arc::downgrade(&s),
                    authorization: 1,
                    selected: CollectionState {
                        catalog_revision: 1,
                        session_revision: 1,
                        selected_queue: None
                    },
                    stamp: q,
                    predecessor: CollectionMember {
                        track: track(1),
                        ordinal: 0
                    },
                    candidate: None,
                }
            )
            .is_err()
    );
    w.shutdown().unwrap();
}
#[test]
fn boundary_sql_shutdown_racing_original_registration_cannot_publish_late_authority() {
    let (_root, w, f, q) = fixture();
    let s = Arc::new(boundary::Session::new().unwrap());
    let proof = BoundaryProof {
        session: Arc::downgrade(&s),
        authorization: 1,
        selected: state(&w),
        stamp: q,
        predecessor: CollectionMember {
            track: track(1),
            ordinal: 0,
        },
        candidate: Some((
            CollectionMember {
                track: track(2),
                ordinal: 1,
            },
            f[1].clone(),
        )),
    };
    let held = w.control.boundaries.before_registration.arm();
    let client = w.playback_authority();
    let facts = f[0].clone();
    let call = thread::spawn(move || client.register_boundary(track(1), &facts, proof));
    wait(|| {
        w.control
            .boundaries
            .before_registration
            .reached
            .load(Ordering::Acquire)
    });
    w.request_shutdown();
    drop(held);
    assert!(matches!(call.join().unwrap(), Err(LibraryError::Closed)));
    assert_eq!(s.gate.snapshot().state(), boundary::State::Ineligible);
    assert!(w.control.boundaries.slot.lock().unwrap().is_none());
    w.shutdown().unwrap();
}
#[test]
fn boundary_sql_source_removal_covers_other_selected_member_and_unrelated_control() {
    for selected in [false, true] {
        let (_root, w, f, mut q) = fixture();
        if selected {
            q = stamp(
                &w,
                c::Request::AppendOne {
                    stamp: q,
                    track: track(3),
                },
            );
        }
        let s = Arc::new(boundary::Session::new().unwrap());
        register(&w, &s, q, &f).unwrap();
        s.gate.authorize(1).unwrap();
        let expected = s.gate.snapshot();
        let held = selected.then(|| w.control.boundaries.before_publication.arm());
        w.try_remove_source(SourceId::new(3).unwrap(), Some(track(1)), 885)
            .unwrap();
        if selected {
            wait(|| {
                w.control
                    .boundaries
                    .before_publication
                    .reached
                    .load(Ordering::Acquire)
            });
            assert!(s.gate.try_commit(1).is_err());
            assert!(w.poll_source_result().is_none());
        }
        drop(held);
        let mut result = None;
        wait(|| {
            result = w.poll_source_result();
            result.is_some()
        });
        let SourceResponse::Removed(removed) = result.unwrap().result.unwrap() else {
            panic!()
        };
        assert!(removed.existed);
        if !selected {
            assert_eq!(s.gate.snapshot(), expected);
            s.gate.try_commit(1).unwrap();
        }
        w.shutdown().unwrap();
    }
}
#[test]
fn boundary_sql_unchanged_source_scan_preserves_prepared_candidate() {
    let (root, w, f, q) = fixture();
    let s = Arc::new(boundary::Session::new().unwrap());
    register(&w, &s, q, &f).unwrap();
    s.gate.authorize(1).unwrap();
    let expected = s.gate.snapshot();
    let id = w
        .try_import_source_with_mapping(
            SourceKind::File,
            &root.paths.root().join("generated-1.wav"),
            crate::metadata::text::Mapping::defaults(1).unwrap(),
        )
        .unwrap();
    wait(|| {
        let p = w.import_progress();
        p.request_id == id && p.retired
    });
    assert_eq!(w.import_progress().errors, 0);
    assert_eq!(
        s.gate.snapshot(),
        expected,
        "Seen/finalization with no visibility change cannot revoke merely for new library currency"
    );
    w.shutdown().unwrap();
}

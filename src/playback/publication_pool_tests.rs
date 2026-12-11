use super::*;

#[test]
fn publication_pcm_prepared_abort_and_failed_commit_keep_one_physical_block() {
    let mut cfg = config();
    cfg.frame_cap = 4;
    cfg.byte_cap = 32;
    let (mut tx, mut rx) = transport(cfg).unwrap();
    assert_eq!(tx.limits().blocks, 1);
    for cycle in 0..64 {
        assert_eq!(
            tx.prepare::<()>(cycle * 4, |out| {
                out[..8].fill(0.25);
                Ok(4)
            }),
            Ok(4)
        );
        let pointer = tx.held.as_ref().unwrap().samples.as_ptr();
        assert!(rx.is_empty());
        let mut out = [1.0; 2];
        assert_eq!(
            no_heap_events(|| rx.render_into(&mut out, 9, 1.0)).content_frames,
            0
        );
        assert_eq!(
            tx.prepare::<()>(0, |_| panic!("already prepared")),
            Err(WriteError::TransportInvariant)
        );
        tx.fail_commit = true;
        assert_eq!(tx.commit_prepared(9), Err(CommitError::TransportInvariant));
        assert!(rx.is_empty());
        assert_eq!(tx.prepared, Some(4));
        tx.abort_prepared();
        assert_eq!(tx.commit_prepared(9), Err(CommitError::NoPreparedBlock));
        assert_eq!(
            tx.prepare::<()>(cycle * 4, |out| {
                out[..8].fill(0.5);
                Ok(4)
            }),
            Ok(4)
        );
        assert_eq!(tx.held.as_ref().unwrap().samples.as_ptr(), pointer);
        assert_eq!(tx.commit_prepared(9), Ok(4));
        assert_eq!(
            tx.prepare::<()>(0, |_| panic!("one block full")),
            Err(WriteError::Full)
        );
        assert_eq!(
            no_heap_events(|| rx.render_into(&mut out, 9, 1.0)).content_frames,
            1
        );
        assert_eq!(no_heap_events(|| rx.discard_all()), 3);
        assert!(rx.is_empty());
    }
    assert_eq!(
        tx.prepare::<&str>(0, |_| Err("fill")),
        Err(WriteError::Fill("fill"))
    );
    assert_eq!(tx.commit_prepared(9), Err(CommitError::NoPreparedBlock));
    assert_eq!(tx.prepare::<()>(0, |_| Ok(0)), Ok(0));
    assert_eq!(tx.commit_prepared(9), Err(CommitError::NoPreparedBlock));
}

#[test]
fn publication_device_counts_unpublished_frames_and_rolls_back_exactly_once() {
    use crate::playback::device_transport as device;
    let (mut tx, mut rx) = device::transport_with_config(device::DeviceTransportConfig {
        sample_rate: 8000,
        block_align: 4,
        blocks: 1,
        block_frames: 4,
    })
    .unwrap();
    for _ in 0..64 {
        assert_eq!(
            tx.prepare::<()>(|bytes| {
                bytes.fill(7);
                Ok((4, 16))
            }),
            Ok(4)
        );
        assert_eq!(tx.outstanding_frames(), 4);
        assert_eq!(rx.outstanding_frames(), 0);
        assert!(rx.is_empty());
        assert_eq!(tx.configure(16000, 8), Err(device::ConfigError::Busy));
        tx.fail_commit = true;
        assert_eq!(
            tx.commit_prepared(2, 3),
            Err(device::CommitError::TransportInvariant)
        );
        assert_eq!(tx.outstanding_frames(), 4);
        assert_eq!(rx.outstanding_frames(), 0);
        tx.abort_prepared();
        assert_eq!(tx.outstanding_frames(), 0);
        assert_eq!(tx.configure(8000, 4), Ok(()));
        assert_eq!(
            tx.prepare::<()>(|bytes| {
                bytes.fill(8);
                Ok((4, 16))
            }),
            Ok(4)
        );
        assert_eq!(tx.commit_prepared(2, 3), Ok(4));
        assert_eq!(tx.outstanding_frames(), 4);
        assert_eq!(rx.outstanding_frames(), 4);
        let mut partial = [0; 8];
        let report = no_heap_events(|| rx.copy_into(&mut partial, 2, 4, 2, 3));
        assert_eq!(report.content_frames, 2);
        assert_eq!(tx.outstanding_frames(), 2);
        assert_eq!(
            tx.prepare::<()>(|_| panic!("partial consumer owns only block")),
            Err(device::WriteError::Full)
        );
        assert_eq!(no_heap_events(|| rx.discard_all()), 2);
        assert_eq!(tx.outstanding_frames(), 0);
    }
    assert_eq!(
        tx.prepare::<()>(|_| Ok((4, 15))),
        Err(device::WriteError::InvalidBytes)
    );
    assert_eq!(tx.outstanding_frames(), 0);
    assert_eq!(
        tx.commit_prepared(2, 3),
        Err(device::CommitError::NoPreparedBlock)
    );
    assert_eq!(tx.prepare::<()>(|_| Ok((0, 0))), Ok(0));
    assert_eq!(tx.outstanding_frames(), 0);
}

#[test]
fn publication_device_frame_cap_covers_partial_current_plus_prepared_payload() {
    use crate::playback::device_transport as device;
    let (mut tx, mut rx) = device::transport_with_config(device::DeviceTransportConfig {
        sample_rate: 8000,
        block_align: 4,
        blocks: 2,
        block_frames: 4000,
    })
    .unwrap();
    assert_eq!(
        tx.prepare::<()>(|bytes| {
            assert_eq!(bytes.len(), 16000);
            bytes.fill(1);
            Ok((3000, 12000))
        }),
        Ok(3000)
    );
    tx.commit_prepared(1, 1).unwrap();
    let mut out = vec![0; 4000];
    assert_eq!(rx.copy_into(&mut out, 1000, 4, 1, 1).content_frames, 1000);
    assert_eq!(tx.outstanding_frames(), 2000);
    assert_eq!(
        tx.prepare::<()>(|bytes| {
            assert_eq!(bytes.len(), 8000);
            bytes.fill(2);
            Ok((2000, 8000))
        }),
        Ok(2000)
    );
    assert_eq!(tx.outstanding_frames(), 4000);
    assert_eq!(rx.outstanding_frames(), 2000);
    tx.fail_commit = true;
    assert_eq!(
        tx.commit_prepared(1, 1),
        Err(device::CommitError::TransportInvariant)
    );
    assert_eq!(tx.outstanding_frames(), 4000);
    assert_eq!(rx.outstanding_frames(), 2000);
    tx.abort_prepared();
    assert_eq!(tx.outstanding_frames(), 2000);
    assert_eq!(
        tx.prepare::<()>(|bytes| {
            bytes.fill(3);
            Ok((2000, 8000))
        }),
        Ok(2000)
    );
    tx.commit_prepared(1, 1).unwrap();
    assert_eq!(
        tx.prepare::<()>(|_| panic!("global frame cap")),
        Err(device::WriteError::Full)
    );
    assert_eq!(no_heap_events(|| rx.discard_all()), 4000);
    assert_eq!(tx.outstanding_frames(), 0);
    assert_eq!(tx.configure(16000, 8), Ok(()));
}

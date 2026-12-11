// GPL-3.0-only. Exact bound native malloc/move/reallocp/free transitions.
use super::*;
use avio_root::AvioRoot;
fn control(root: &AvioRoot, action: u32, size: i32) -> i32 {
    unsafe { avio_buffers::kp_avio_buffer_control(root.as_ptr(), action, size) }
}
struct RestoreAllocationLimit;
impl Drop for RestoreAllocationLimit {
    fn drop(&mut self) {
        unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024);
        }
    }
}
#[test]
fn realloc_review_actual_native_reallocp_failure_retires_original_probe() {
    let o = backing::Owner::fresh_test();
    let mut root = AvioRoot::new(o, ptr::null_mut()).unwrap();
    let original = unsafe { (*root.as_ptr()).buffer };
    avio_buffers::HOOK_SIZE.with(|v| v.set(65536));
    avio_buffers::BEFORE_RAW.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = o.ledger.counts().buffers.counts;
            assert_eq!((c.bytes, c.count, c.pending), (98320, 3, 1));
            // FAIL_SIZE remains zero: the wrapper must execute actual av_reallocp.
            assert_eq!(avio_buffers::FAIL_SIZE.with(|v| v.get()), 0);
            unsafe {
                ffmpeg_sys_next::av_max_alloc(1);
            }
        }))
    });
    let restore = RestoreAllocationLimit;
    assert!(control(&root, 6, 65536) < 0);
    drop(restore);
    let b = o.ledger.counts().buffers;
    assert_eq!(unsafe { (*root.as_ptr()).buffer }, original);
    assert_eq!(
        (
            b.counts.bytes,
            b.counts.count,
            b.counts.pending,
            b.counts.retirements
        ),
        (32768, 1, 0, 1)
    );
    assert_eq!(b.fault.unwrap().status, LIMIT);
    assert!(!b.rows.iter().any(|r| r.state != 0 && r.bytes == 16));
    assert_eq!(root.retire().err().unwrap().status, LIMIT);
    assert!(o.ledger.counts().buffers.retired());
    println!(
        "REAL_REALLOCP NULL from actual av_reallocp/av_realloc native limit; wrapper explicit-free seam not selected; original probe retired; main unchanged; pending rollback; limit restored"
    );
}
#[test]
fn realloc_review_success_then_commit_refusal_frees_destination_and_retires_original() {
    let o = backing::Owner::fresh_test();
    let mut root = AvioRoot::new(o, ptr::null_mut()).unwrap();
    avio_buffers::HOOK_SIZE.with(|v| v.set(65536));
    avio_buffers::BEFORE_RAW.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(
                (
                    o.ledger.counts().buffers.counts.count,
                    o.ledger.counts().buffers.counts.pending
                ),
                (3, 1)
            );
            avio_buffers::REFUSE_COMMIT.with(|v| v.set(true));
        }))
    });
    assert!(control(&root, 6, 65536) < 0);
    let b = o.ledger.counts().buffers;
    assert_eq!(
        (
            b.counts.bytes,
            b.counts.count,
            b.counts.pending,
            b.counts.retirements,
            b.counts.refused_commit_frees
        ),
        (98304, 2, 1, 1, 1)
    );
    assert!(!b.rows.iter().any(|r| r.state != 0 && r.bytes == 16));
    assert_eq!(
        b.rows
            .iter()
            .filter(|r| r.state == 4 && r.bytes == 65536)
            .count(),
        1
    );
    assert_eq!(root.retire().err().unwrap().status, POISONED);
    let b = o.ledger.counts().buffers;
    assert_eq!(
        (
            b.counts.bytes,
            b.counts.count,
            b.counts.pending,
            b.counts.refused_commit_frees
        ),
        (65536, 1, 1, 1)
    );
    root.retire().unwrap();
    drop(root);
    assert_eq!(o.ledger.counts().buffers.counts.refused_commit_frees, 1);
    println!(
        "REAL_REALLOCP success nonnull -> commit refused -> actual destination free once; original probe retired; only destination65536/count1/pending1 remains after main/context retirement"
    );
}
#[test]
fn avio_buffer_actual_growth_shrink_and_probe_transfer_charge_original_overlap() {
    let o = backing::Owner::fresh_test();
    let mut root = AvioRoot::new(o, ptr::null_mut()).unwrap();
    unsafe {
        (*root.as_ptr()).seekable = 0;
    }
    assert_eq!(
        (
            o.ledger.counts().buffers.counts.bytes,
            o.ledger.counts().buffers.counts.count
        ),
        (32768, 1)
    );
    avio_buffers::HOOK_SIZE.with(|v| v.set(98074));
    avio_buffers::BEFORE_RAW.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = o.ledger.counts().buffers.counts;
            assert_eq!((c.bytes, c.count, c.pending), (130842, 2, 1));
        }))
    });
    assert_eq!(control(&root, 1, 65307), 0);
    assert_eq!(unsafe { (*root.as_ptr()).buffer_size }, 98074);
    assert_eq!(control(&root, 3, 32768), 0);
    avio_buffers::HOOK_SIZE.with(|v| v.set(32768));
    avio_buffers::BEFORE_RAW.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = o.ledger.counts().buffers.counts;
            assert_eq!((c.bytes, c.count, c.pending), (65552, 3, 1));
        }))
    });
    assert_eq!(control(&root, 5, 0), 0);
    let c = o.ledger.counts().buffers.counts;
    assert_eq!(
        (c.bytes, c.count, c.pending, c.peak_bytes, c.peak_count),
        (32768, 1, 0, 130842, 3)
    );
    root.retire().unwrap();
    assert!(o.ledger.counts().buffers.retired());
    println!(
        "AVIO_BUFFER real_seekback98074_old32768_peak130842 real_shrink=true probe_main_plus_old_probe_plus_realloc_destination_count3=true actual_transfer_and_free=true"
    );
}
#[test]
fn avio_buffer_null_growth_preserves_original_and_reallocp_failure_frees_probe() {
    for probe in [false, true] {
        let o = backing::Owner::fresh_test();
        let mut root = AvioRoot::new(o, ptr::null_mut()).unwrap();
        unsafe {
            (*root.as_ptr()).seekable = 0;
        }
        let original = unsafe { (*root.as_ptr()).buffer };
        let size = if probe { 65536 } else { 98074 };
        avio_buffers::FAIL_SIZE.with(|v| v.set(size));
        assert!(
            control(
                &root,
                if probe { 6 } else { 1 },
                if probe { 65536 } else { 65307 }
            ) < 0
        );
        assert_eq!(unsafe { (*root.as_ptr()).buffer }, original);
        let c = o.ledger.counts().buffers;
        assert_eq!(
            (c.counts.bytes, c.counts.count, c.counts.pending),
            (32768, 1, 0)
        );
        assert_eq!(c.fault.unwrap().status, LIMIT);
        assert_eq!(c.counts.peak_count, if probe { 3 } else { 2 });
        assert_eq!(root.retire().err().unwrap().status, LIMIT);
        assert!(o.ledger.counts().buffers.retired());
    }
}
#[test]
fn avio_buffer_real_constructor_commit_refusal_and_seek_retirement_pin_original_charge() {
    for commit in [true, false] {
        let mut m = md5_root_tests::Memory::original();
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        let publication = s.test_publication(id).unwrap();
        if commit {
            avio_buffers::REFUSE_COMMIT.with(|v| v.set(true));
            assert_eq!(md5_root_tests::construct(s, id), POISONED);
            assert_eq!(
                (
                    s.counts().count,
                    s.counts().frames.count,
                    s.counts().avio.count
                ),
                (0, 0, 0)
            );
        } else {
            assert_eq!(md5_root_tests::construct(s, id), OK);
            let p = s.test_publication(id).unwrap();
            avio_buffers::REFUSE_CREDIT.with(|v| v.set(true));
            assert_eq!(
                s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
                POISONED
            );
            assert_eq!(s.test_publication(id).unwrap(), p);
        }
        if commit {
            assert_eq!(s.test_publication(id).unwrap(), publication);
        }
        assert_eq!(s.close(id), POISONED);
        let counts = s.counts().buffers.counts;
        assert_eq!(
            (counts.bytes, counts.count, counts.pending),
            (32768, 1, usize::from(commit))
        );
        assert_eq!(
            (
                s.counts().count,
                s.counts().frames.count,
                s.counts().md5.count,
                s.counts().avio.count
            ),
            (0, 0, 0, 0)
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.counts().buffers.counts.retirements, counts.retirements);
        assert_eq!(
            s.counts().buffers.counts.refused_commit_frees,
            u64::from(commit)
        );
        assert!(s.begin_with_payload(m.source(), FLAC).is_err());
    }
}
#[test]
fn avio_buffer_actual_size_refusal_is_sticky_without_publication_or_later_io() {
    let mut m = md5_root_tests::Memory::original();
    let s = md5_root_tests::slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(md5_root_tests::construct(s, id), OK);
    let before = s.test_publication(id).unwrap();
    assert_eq!(
        s.serial(id, |_, state| {
            state
                .decoder
                .as_mut()
                .unwrap()
                .test_avio_buffer_control(2, 8 * 1024 * 1024 + 1)?;
            Ok(OK)
        }),
        LIMIT
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    let calls = m.calls;
    assert_eq!(
        s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(0)),
        LIMIT
    );
    assert_eq!(m.calls, calls);
    assert_eq!(s.close(id), OK);
    assert!(s.counts().buffers.retired());
}
#[test]
fn avio_buffer_null_primary_survives_failed_probe_credit_and_pins_only_old_probe() {
    let mut m = md5_root_tests::Memory::original();
    let s = md5_root_tests::slot();
    let id = s.begin_with_payload(m.source(), FLAC).unwrap();
    assert_eq!(md5_root_tests::construct(s, id), OK);
    let before = s.test_publication(id).unwrap();
    avio_buffers::FAIL_SIZE.with(|v| v.set(65536));
    avio_buffers::REFUSE_CREDIT.with(|v| v.set(true));
    assert_eq!(
        s.serial(id, |_, state| {
            state
                .decoder
                .as_mut()
                .unwrap()
                .test_avio_buffer_control(6, 65536)?;
            Ok(OK)
        }),
        LIMIT
    );
    assert_eq!(s.test_publication(id).unwrap(), before);
    assert_eq!(
        (
            s.counts().buffers.counts.bytes,
            s.counts().buffers.counts.count
        ),
        (32784, 2)
    );
    assert_eq!(s.close(id), POISONED);
    assert_eq!(s.close(id), POISONED);
    assert_eq!(
        (
            s.counts().buffers.counts.bytes,
            s.counts().buffers.counts.count,
            s.counts().buffers.counts.pending
        ),
        (16, 1, 0)
    );
    assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status, LIMIT);
    assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status, POISONED);
}

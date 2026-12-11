// GPL-3.0-only. Actual containing-root acquisition/consumption/destruction controls.
use super::*;
use format_root::FormatRoot;
struct RestoreLimit;
impl Drop for RestoreLimit {
    fn drop(&mut self) {
        unsafe {
            ffmpeg_sys_next::av_max_alloc(8 * 1024 * 1024);
        }
    }
}
#[test]
fn format_root_actual_null_count_stale_original_free_and_commit_refusal() {
    let o = backing::Owner::fresh_test();
    assert_eq!(format_root::root_bytes(), 632);
    format_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = o.ledger.counts().format;
            assert_eq!((c.bytes, c.count, c.pending), (632, 1, 1));
            unsafe {
                ffmpeg_sys_next::av_max_alloc(1);
            }
        }))
    });
    let reset = RestoreLimit;
    assert_eq!(FormatRoot::new(o).err().unwrap().status, LIMIT);
    drop(reset);
    assert!(o.ledger.counts().format.retired());
    let mut a = FormatRoot::new(o).unwrap();
    assert_eq!(FormatRoot::new(o).err().unwrap().status, LIMIT);
    let stale = backing::Owner {
        generation: o.generation + 1,
        ..o
    };
    assert_eq!(FormatRoot::new(stale).err().unwrap().status, LIMIT);
    format_root::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(o.ledger.counts().format.bytes, 632)
        }))
    });
    a.retire().unwrap();
    drop(a);
    assert!(o.ledger.counts().format.retired());
    let frees = format_root::NATIVE_FREE_CALLS.with(|v| v.get());
    format_root::REFUSE_COMMIT.with(|v| v.set(true));
    assert_eq!(FormatRoot::new(o).err().unwrap().status, POISONED);
    assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), frees + 1);
    assert_eq!(
        (
            o.ledger.counts().format.bytes,
            o.ledger.counts().format.count,
            o.ledger.counts().format.pending
        ),
        (632, 1, 1)
    );
}
#[test]
fn format_root_actual_io_work_failure_preserves_primary_and_original_retirement() {
    for fail_credit in [false, true] {
        let mut m = md5_root_tests::Memory::original();
        let address = (&mut m as *mut md5_root_tests::Memory) as usize;
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        let before = s.test_publication(id).unwrap();
        let consumed = format_root::CONSUMED_OPEN_NULL.with(|v| v.get());
        let calls = format_root::NATIVE_FREE_CALLS.with(|v| v.get());
        format_root::AFTER_ALLOC.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                // Synthetic callback loses its backing only after ordinary bounded preflight.
                // This demuxer can return open success with a sticky I/O error.
                unsafe {
                    (*(address as *mut md5_root_tests::Memory)).bytes.clear();
                }
                format_root::REFUSE_CREDIT.with(|v| v.set(fail_credit));
            }))
        });
        assert_eq!(md5_root_tests::construct(s, id), IO);
        assert_eq!(format_root::CONSUMED_OPEN_NULL.with(|v| v.get()), consumed);
        assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), calls + 1); // original explicit close/free once
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            (
                snapshot(s).count,
                snapshot(s).frames.count,
                snapshot(s).avio.count
            ),
            (0, 0, 0)
        );
        assert!(snapshot(s).buffers.retired());
        assert_eq!(snapshot(s).format.count, usize::from(fail_credit));
        assert_eq!(s.close(id), if fail_credit { POISONED } else { OK });
        assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status, IO);
        if fail_credit {
            assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status, POISONED);
            assert_eq!(s.close(id), POISONED);
        }
    }
}
#[test]
fn format_root_real_reconstruction_singleton_and_refused_credit_preserve_publication() {
    std::thread::spawn(|| {
        let raw = md5_root_tests::oracle();
        let mut m = md5_root_tests::Memory::original();
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        assert_eq!(md5_root_tests::construct(s, id), OK);
        format_root::BEFORE_ALLOC.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let c = snapshot(s);
                assert_eq!(
                    (c.format.bytes, c.format.count, c.format.pending),
                    (632, 1, 1)
                );
                assert_eq!((c.count, c.frames.count), (2, 2));
            }))
        });
        assert_eq!(
            s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
            OK
        );
        assert_eq!(md5_root_tests::decode_suffix(s, id, 4097, &raw), Ok(8197));
        assert_eq!(snapshot(s).format.peak_count, 1);
        assert_eq!(s.close(id), OK);
        assert!(snapshot(s).format.retired());
        let mut m = md5_root_tests::Memory::original();
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        assert_eq!(md5_root_tests::construct(s, id), OK);
        let p = s.test_publication(id).unwrap();
        let free = format_root::NATIVE_FREE_CALLS.with(|v| v.get());
        format_root::REFUSE_CREDIT.with(|v| v.set(true));
        assert_eq!(
            s.serial(id, |_, state| state.decoder.as_mut().unwrap().seek(4097)),
            POISONED
        );
        assert_eq!(s.test_publication(id).unwrap(), p);
        assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), free + 1);
        assert_eq!(
            (
                snapshot(s).count,
                snapshot(s).frames.count,
                snapshot(s).avio.count
            ),
            (1, 1, 1)
        );
        assert_eq!(s.close(id), POISONED);
        assert_eq!(s.close(id), POISONED);
        assert_eq!(
            (
                snapshot(s).count,
                snapshot(s).frames.count,
                snapshot(s).md5.count,
                snapshot(s).avio.count
            ),
            (0, 0, 0, 0)
        );
        assert!(snapshot(s).buffers.retired());
        assert_eq!(
            (
                snapshot(s).format.bytes,
                snapshot(s).format.count,
                snapshot(s).format.pending
            ),
            (632, 1, 0)
        );
        assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), free + 1);
    })
    .join()
    .unwrap();
}

#[test]
fn format_root_actual_native_open_consumes_root_without_second_free() {
    for refuse in [false, true] {
        let o = backing::Owner::fresh_test();
        let mut root = FormatRoot::new(o).unwrap();
        let consumed = format_root::CONSUMED_OPEN_NULL.with(|v| v.get());
        let calls = format_root::NATIVE_FREE_CALLS.with(|v| v.get());
        let mut options = ptr::null_mut();
        assert_eq!(
            unsafe {
                ffmpeg_sys_next::av_dict_set(
                    &mut options,
                    c"probesize".as_ptr(),
                    c"not-an-integer".as_ptr(),
                    0,
                )
            },
            0
        );
        let code = unsafe {
            root.open(
                ffmpeg_sys_next::av_find_input_format(c"flac".as_ptr()),
                &mut options,
            )
        };
        unsafe {
            ffmpeg_sys_next::av_dict_free(&mut options);
        }
        assert!(code.unwrap() < 0);
        assert!(root.as_ptr().is_null());
        assert_eq!(
            format_root::CONSUMED_OPEN_NULL.with(|v| v.get()),
            consumed + 1
        );
        format_root::REFUSE_CREDIT.with(|v| v.set(refuse));
        assert_eq!(
            root.retire().err().map(|e| e.status),
            if refuse { Some(POISONED) } else { None }
        );
        assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), calls);
        assert_eq!(o.ledger.counts().format.count, usize::from(refuse));
        root.retire().unwrap();
        drop(root);
        assert_eq!(format_root::NATIVE_FREE_CALLS.with(|v| v.get()), calls);
    }
}

// Keep the current large diagnostic copy out of the old reconstruction caller frame.
#[inline(never)]
fn snapshot(s: &'static slot::Slot) -> Box<backing::Counts> { Box::new(s.counts()) }

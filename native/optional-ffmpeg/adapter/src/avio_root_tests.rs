// GPL-3.0-only. Actual custom AVIO constructor, native destruction and seek controls.
use super::*;
use avio_root::AvioRoot;
#[test]
fn avio_direct_singleton_null_pending_free_and_commit_refusal() {
    let owner = backing::Owner::fresh_test();
    assert_eq!(avio_root::root_bytes(), 296);
    avio_root::BEFORE_ALLOC.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            let c = owner.ledger.counts().avio;
            assert_eq!((c.bytes, c.count, c.pending), (296, 1, 1));
        }))
    });
    let a = AvioRoot::new(owner, ptr::null_mut()).unwrap();
    assert_eq!(
        AvioRoot::new(owner, ptr::null_mut()).err().unwrap().status,
        LIMIT
    );
    avio_root::AFTER_FREE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move || {
            assert_eq!(owner.ledger.counts().avio.bytes, 296)
        }))
    });
    a.release().unwrap();
    assert!(owner.ledger.counts().avio.retired());
    for buffer in [true, false] {
        if buffer {
            avio_root::FAIL_BUFFER.with(|v| v.set(true))
        } else {
            avio_root::FAIL_ALLOC.with(|v| v.set(true))
        }
        let frees = avio_root::BUFFER_FREES.with(|v| v.get());
        assert_eq!(
            AvioRoot::new(owner, ptr::null_mut()).err().unwrap().status,
            LIMIT
        );
        assert!(owner.ledger.counts().avio.retired());
        assert_eq!(
            avio_root::BUFFER_FREES.with(|v| v.get()),
            frees + u32::from(!buffer)
        );
    }
    let stale = backing::Owner {
        generation: owner.generation + 1,
        ..owner
    };
    assert_eq!(
        AvioRoot::new(stale, ptr::null_mut()).err().unwrap().status,
        LIMIT
    );
    let freed = avio_root::FREES.with(|v| v.get());
    avio_root::REFUSE_COMMIT.with(|v| v.set(true));
    assert_eq!(
        AvioRoot::new(owner, ptr::null_mut()).err().unwrap().status,
        POISONED
    );
    assert_eq!(avio_root::FREES.with(|v| v.get()), freed + 1);
    let c = owner.ledger.counts();
    assert!(c.faulted);
    assert_eq!((c.avio.bytes, c.avio.count, c.avio.pending), (296, 1, 1));
}
#[test]
fn avio_real_constructor_null_and_commit_failure_preserve_publication() {
    for commit in [false, true] {
        let mut m = md5_root_tests::Memory::original();
        let s = md5_root_tests::slot();
        let id = s.begin_with_payload(m.source(), FLAC).unwrap();
        let before = s.test_publication(id).unwrap();
        if commit {
            avio_root::REFUSE_COMMIT.with(|v| v.set(true))
        } else {
            avio_root::FAIL_ALLOC.with(|v| v.set(true))
        }
        assert_eq!(
            md5_root_tests::construct(s, id),
            if commit { POISONED } else { LIMIT }
        );
        assert_eq!(s.test_publication(id).unwrap(), before);
        assert_eq!(
            (
                s.counts().count,
                s.counts().frames.count,
                s.counts().md5.count
            ),
            (0, 0, 0)
        );
        assert_eq!(s.close(id), if commit { POISONED } else { OK });
        assert_eq!(s.counts().avio.count, usize::from(commit));
    }
}
#[test]
fn avio_reconstruction_retires_before_replacement_and_credit_refusal_is_atomic() {
    std::thread::spawn(||{
        let raw=md5_root_tests::oracle();let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();
        let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
        avio_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{
            let c=s.counts();assert_eq!((c.avio.bytes,c.avio.count,c.avio.pending),(296,1,1));
            assert_eq!((c.count,c.frames.count),(2,2));
        })));
        assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);
        assert_eq!(md5_root_tests::decode_suffix(s,id,4097,&raw),Ok(8197));
        assert_eq!((s.counts().avio.peak_bytes,s.counts().avio.peak_count),(296,1));
        assert_eq!(s.close(id),OK);assert!(s.counts().avio.retired());
        let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();
        let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
        let publication=s.test_publication(id).unwrap();let freed=avio_root::FREES.with(|v|v.get());
        avio_root::REFUSE_CREDIT.with(|v|v.set(true));
        assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),POISONED);
        assert_eq!(s.test_publication(id).unwrap(),publication);
        assert_eq!((s.counts().count,s.counts().frames.count,s.counts().md5.count),(1,1,1));
        assert_eq!(avio_root::FREES.with(|v|v.get()),freed+1);
        let calls=m.calls;
        assert_eq!(s.serial(id,|_,_|Ok(OK)),POISONED);assert_eq!(m.calls,calls);
        assert_eq!(s.close(id),POISONED);assert_eq!(s.close(id),POISONED);
        let c=s.counts();assert_eq!((c.count,c.frames.count,c.md5.count),(0,0,0));
        assert_eq!((c.avio.bytes,c.avio.count,c.avio.pending),(296,1,0));
        assert_eq!(avio_root::FREES.with(|v|v.get()),freed+1);
        assert!(s.begin_with_payload(m.source(),FLAC).is_err());
        println!("AVIO_RECONSTRUCTION real_old_context_destroyed_before_new count1_peak296 exact_suffix4100=true refused_credit_preserves_position_revision_before_candidate=true sole_failed_charge296_after_close=true");
    }).join().unwrap();
}

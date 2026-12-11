// GPL-3.0-only. Native duration-helper paths use fake parent authority and real small allocations.
// Only the actual-header refusal control claims production MOV header execution.
use super::*;
use crate::{mov_index as ix, md5_root_tests as md};
use std::{cell::Cell, ffi::c_void, rc::Rc};
type Event = unsafe extern "C" fn(*mut c_void, u64, u64, usize, u32, u32, usize, usize) -> u32;
#[repr(C)]
#[derive(Clone, Copy)]
struct Cap { event: Option<Event>, ledger: *mut c_void, g: u64, n: u64, parent: usize }
unsafe extern "C" {
    fn kp_idx_duration_v1(c: Cap, owner: u64, scope: u64, p: *mut c_void, bytes: usize, error: *mut i32) -> *mut c_void;
    fn kp_idx_freep_v1(c: Cap, kind: u32, owner: u64, role: u32, scope: u64, arg: *mut *mut c_void) -> i32;
}
std::thread_local! { static REJECT_CHECK: Cell<u32> = const { Cell::new(0) }; }
unsafe extern "C" fn proxy(raw: *mut c_void, g: u64, n: u64, parent: usize, site: u32, action: u32, p: usize, bytes: usize) -> u32 {
    if site == 224 && bytes == size_of::<ix::Message>() && p != 0 {
        let m = unsafe { &*(p as *const ix::Message) };
        if m.op == ix::CHECK && REJECT_CHECK.with(|v| v.get() == 1) {
            REJECT_CHECK.with(|v| v.set(2));
            return unsafe { stream_objects::event(raw, g + 1, n, parent, site, action, p, bytes) };
        }
    }
    unsafe { stream_objects::event(raw, g, n, parent, site, action, p, bytes) }
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        unsafe { ffmpeg_sys_next::av_max_alloc(ix::MAX) };
        for h in [&ix::BEFORE_ALLOC, &ix::AFTER_COMMIT, &ix::AFTER_FREE, &ix::AFTER_CONSUME] { h.with(|v| *v.borrow_mut() = None); }
        for v in [&ix::REFUSE_RESERVE, &ix::REFUSE_COMMIT, &ix::REFUSE_CONSUME] { v.with(|v| v.set((0, 0))); }
        REJECT_CHECK.with(|v| v.set(0));
    }
}
fn hook(h: &'static std::thread::LocalKey<ix::Hook>, f: impl FnOnce() + 'static) {
    h.with(|v| *v.borrow_mut() = Some(((ix::DURATION, ix::LOCAL), Box::new(f))));
}
fn call(o: backing::Owner, m: &mut ix::Message) -> u32 {
    unsafe { ix::event((o.ledger as *const backing::Ledger).cast_mut().cast(), o.generation, 1, 0x1000, 224, 0, m as *mut _ as usize, 120) }
}
fn setup() -> (backing::Owner, Cap, u64, u64, *mut c_void, ix::Row) {
    let o = backing::Owner::fresh_test();
    {
        let mut c = o.ledger.0.lock().unwrap();
        c.stream_objects.phase = 1; c.stream_objects.nonce = 1; c.stream_objects.parent = 0x1000; c.mov_index.mp4 = true;
        let mut ticket = opus_pool::Ticket::reserve(912);
        ticket.pointer = 0x3000; ticket.status = 2; ticket.counts.pending = 0;
        c.stream_objects.rows[0] = stream_objects::Row { ticket, nonce: 1, parent: 0x1000, serial: 256, ancestor: 0, site: 87 };
    }
    let mut group = ix::Message { pointer: 0x4000, prior: 256, aux: 0x3000, ..ix::Message::new(ix::BIND) };
    assert_eq!(call(o, &mut group), OK);
    let mut edit = ix::Message { owner: group.owner, prior: 256, ..ix::Message::new(ix::EDIT_BEGIN) };
    assert_eq!(call(o, &mut edit), OK);
    let cap = Cap { event: Some(proxy), ledger: (o.ledger as *const backing::Ledger).cast_mut().cast(), g: o.generation, n: 1, parent: 0x1000 };
    let mut error = 99;
    let p = unsafe { kp_idx_duration_v1(cap, group.owner, edit.scope, ptr::null_mut(), 8, &mut error) };
    assert_eq!(error, 0); assert!(!p.is_null());
    let row = o.ledger.counts().mov_index.rows.into_iter().find(|r| r.kind == ix::DURATION).unwrap();
    assert_eq!((row.ticket.pointer, row.request), (p as usize, 8));
    (o, cap, group.owner, edit.scope, p, row)
}
fn free(cap: Cap, owner: u64, scope: u64, p: &mut *mut c_void) -> i32 {
    unsafe { kp_idx_freep_v1(cap, ix::DURATION, owner, ix::LOCAL, scope, p) }
}

#[test]
fn mov_duration_helper_prepare_rejections_preserve_pointer_and_ledger() {
    let _reset = Reset;
    let (o, cap, owner, scope, mut p, _) = setup();
    for change in 0..5 {
        let mut stale = cap; let mut wrong_owner = owner; let mut wrong_scope = scope;
        match change { 0 => stale.g += 1, 1 => stale.n += 1, 2 => stale.parent += 8, 3 => wrong_owner += 99, _ => wrong_scope += 1 }
        let before = o.ledger.counts(); let mut error = 99;
        let returned = unsafe { kp_idx_duration_v1(stale, wrong_owner, wrong_scope, p, 16, &mut error) };
        assert_eq!(error, -22); assert_eq!(returned, p); assert_eq!(o.ledger.counts(), before);
    }
    assert_eq!(free(cap, owner, scope, &mut p), 0); assert!(p.is_null());
    assert_eq!(o.ledger.counts().mov_index.counts(), (0, 0, 0));
    println!("DURATION_HELPER prepare_EINVAL_generation_nonce_parent_owner_scope_read_only=true original8_pointer_preserved=true native_small_allocation=true fake_parent_authority=true");
}

#[test]
fn mov_duration_helper_changed_stamp_after_reserve_is_non_consuming() {
    let _reset = Reset;
    let (o, cap, owner, scope, mut p, old) = setup();
    hook(&ix::BEFORE_ALLOC, move || {
        o.ledger.0.lock().unwrap().stream_objects.rows[0].ancestor = 256;
        panic!("Duration reserve hold authority changed");
    });
    let mut error = 99;
    let returned = unsafe { kp_idx_duration_v1(cap, owner, scope, p, 16, &mut error) };
    assert_eq!((returned, error), (p, -22));
    let t = o.ledger.counts().mov_index;
    assert_eq!(t.kind_counts(ix::DURATION), (24, 2, 1)); assert_eq!(t.primary, None); assert_eq!(t.frees[3], 0); assert_eq!(t.consumes, 0);
    assert_eq!(t.rows.iter().find(|r| r.id == old.id).copied(), Some(old));
    let pending = t.rows.iter().find(|r| r.kind == ix::DURATION && r.ticket.status == 1).copied().unwrap();
    assert_eq!((pending.request, pending.ticket.pointer), (16, 0));
    // Test-only restoration permits cleanup of this deliberately invalidated fake parent.
    o.ledger.0.lock().unwrap().stream_objects.rows[0].ancestor = 0;
    assert_eq!(free(cap, owner, scope, &mut p), 0);
    let mut rollback = ix::Message { kind: ix::DURATION, role: ix::LOCAL, owner, scope, id: pending.id, txn: t.txn.id, bytes: 16, ..ix::Message::new(ix::ROLLBACK) };
    assert_eq!(call(o, &mut rollback), OK); rollback.op = ix::TXN_END; assert_eq!(call(o, &mut rollback), OK);
    assert_eq!(o.ledger.counts().mov_index.counts(), (0, 0, 0));
    println!("DURATION_HELPER changed_stamp_panic_no_fabricated_fault_or_old_free=true non_consuming_reserve_EINVAL=true pending16_preserved=true fake_parent_restored_only_for_test_cleanup=true");
}

#[test]
fn mov_duration_helper_authorized_refusal_failed_cleanup_check_preserves_old() {
    let _reset = Reset;
    let (o, cap, owner, scope, mut p, old) = setup();
    ix::REFUSE_RESERVE.with(|v| v.set((ix::DURATION, ix::LOCAL))); REJECT_CHECK.with(|v| v.set(1));
    let mut error = 99;
    let returned = unsafe { kp_idx_duration_v1(cap, owner, scope, p, 16, &mut error) };
    assert_eq!((returned, error), (p, -22)); assert_eq!(REJECT_CHECK.with(Cell::get), 2);
    let t = o.ledger.counts().mov_index;
    assert_eq!(t.kind_counts(ix::DURATION), (8, 1, 0)); assert_eq!((t.frees[3], t.consumes), (0, 0));
    assert_eq!(t.rows.iter().find(|r| r.id == old.id).copied(), Some(old));
    assert_eq!(t.primary, Some(decode::Fault::new(LIMIT, "MOV index allocation grant")));
    REJECT_CHECK.with(|v| v.set(0)); assert_eq!(free(cap, owner, scope, &mut p), 0);
    println!("DURATION_HELPER authorized_refusal_then_stale_cleanup_check=true old8_not_freed=true EINVAL_preserves_local=true original_LIMIT_primary_preserved=true fake_parent_authority=true");
}

#[test]
fn mov_duration_helper_growth_commit_refusal_keeps_actual_successor_for_cleanup() {
    let _reset = Reset;
    let (o, cap, owner, scope, mut p, old) = setup();
    ix::REFUSE_COMMIT.with(|v| v.set((ix::DURATION, ix::LOCAL)));
    let mut error = 99;
    p = unsafe { kp_idx_duration_v1(cap, owner, scope, p, 16, &mut error) };
    assert!(!p.is_null()); assert!(error < 0 && error != -22);
    let t = o.ledger.counts().mov_index; assert_eq!(t.kind_counts(ix::DURATION), (16, 1, 1));
    assert!(!t.rows.iter().any(|r| r.id == old.id));
    let new = t.rows.iter().find(|r| r.kind == ix::DURATION).copied().unwrap();
    assert_eq!((new.ticket.pointer, new.request, new.ticket.status), (p as usize, 16, 1)); assert!(new.commit_failed);
    assert!(free(cap, owner, scope, &mut p) < 0); assert!(p.is_null());
    let dead = o.ledger.counts().mov_index.rows.into_iter().find(|r| r.id == new.id).unwrap();
    assert!(dead.dead); assert_eq!(dead.ticket.status, 3); assert_eq!(dead.ticket.counts, new.ticket.counts);
    println!("DURATION_HELPER actual_successor16_returned_on_commit_refusal=true old8_consumed=true successor_physically_freed_then_charge_pinned=true fake_parent_authority=true");
}

#[test]
fn mov_duration_actual_second_growth_authorized_reserve_refusal_consumes_old() {
    let _reset = Reset;
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let mut memory = md::Memory { bytes: std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-mov-index-r3/fixtures/aac-duration-two-discarded.m4a")).unwrap(), calls: 0 };
    let s = md::slot(); let id = s.begin_with_payload(memory.source(), MP4).unwrap();
    struct Close(&'static slot::Slot, u64); impl Drop for Close { fn drop(&mut self) { let _ = self.0.close(self.1); } }
    let _close = Close(s, id); let publication = s.test_publication(id).unwrap();
    let old = Rc::new(Cell::new(None)); let freed = Rc::new(Cell::new(None)); let save = old.clone();
    hook(&ix::AFTER_COMMIT, move || {
        let row = s.test_counts(|c| c.mov_index.rows.iter().copied().find(|r| r.kind == ix::DURATION).unwrap());
        assert_eq!((row.request, row.ticket.status), (8, 2)); save.set(Some(row));
        ix::REFUSE_RESERVE.with(|v| v.set((ix::DURATION, ix::LOCAL)));
    });
    let save = freed.clone();
    hook(&ix::AFTER_CONSUME, move || {
        let row = s.test_counts(|c| {
            assert_eq!(c.mov_index.kind_counts(ix::DURATION), (8, 1, 0));
            c.mov_index.rows.iter().copied().find(|r| r.kind == ix::DURATION).unwrap()
        }); save.set(Some(row));
    });
    assert_eq!(md::construct(s, id), LIMIT);
    let expected = decode::Fault::new(LIMIT, "MOV index allocation grant");
    assert_eq!(s.diagnostic(id).unwrap().fault, Some(expected)); assert_eq!(s.test_publication(id).unwrap(), publication);
    assert_eq!(freed.get(), old.get()); assert!(old.get().is_some());
    assert_eq!(s.test_counts(|c| c.mov_index.kind_counts(ix::DURATION)), (0, 0, 0));
    assert_eq!(s.close(id), OK); let terminal = s.counts(); assert_eq!(s.close(id), OK); assert_eq!(s.counts(), terminal);
    println!("DURATION_ACTUAL authorized_second_reserve_refusal_consumes_old8=true no_pending16_created=true exact_LIMIT=true unchanged_publication=true repeated_close_no_replay=true");
}

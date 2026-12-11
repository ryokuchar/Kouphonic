// GPL-3.0-only. Actual second MOV duration growth, not a first-allocation surrogate.
use super::*;
use crate::{mov_index as ix, md5_root_tests as md};
use std::{cell::Cell, rc::Rc};
const FIXTURE: &str = "dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-mov-index-r3/fixtures/aac-duration-two-discarded.m4a";
struct Close(&'static slot::Slot, u64);
impl Drop for Close { fn drop(&mut self) { let _ = self.0.close(self.1); } }
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        unsafe { ffmpeg_sys_next::av_max_alloc(ix::MAX) };
        for h in [&ix::BEFORE_ALLOC, &ix::AFTER_COMMIT, &ix::AFTER_FREE, &ix::AFTER_CONSUME] {
            h.with(|v| *v.borrow_mut() = None);
        }
        ix::REFUSE_CONSUME.with(|v| v.set((0, 0)));
        ix::REFUSE_RESERVE.with(|v| v.set((0, 0)));
        ix::REFUSE_COMMIT.with(|v| v.set((0, 0)));
    }
}
fn hook(h: &'static std::thread::LocalKey<ix::Hook>, f: impl FnOnce() + 'static) {
    h.with(|v| *v.borrow_mut() = Some(((ix::DURATION, ix::LOCAL), Box::new(f))));
}
fn native_origins() {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetModuleFileNameW(module: *mut std::ffi::c_void, name: *mut u16, size: u32) -> u32;
    }
    let sdk = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_DURATION_EXPECT_SDK").expect("Explicit SDK required"));
    for name in ["avutil-60.dll", "avcodec-62.dll", "avformat-62.dll"] {
        let wide: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!module.is_null(), "Expected native module {name}");
        let mut buffer = [0u16; 32768];
        let count = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        assert!(count > 0 && count < buffer.len());
        let actual = std::path::PathBuf::from(String::from_utf16(&buffer[..count]).unwrap()).canonicalize().unwrap();
        assert_eq!(actual, sdk.join("bin").join(name).canonicalize().unwrap(), "Native module origin");
        println!("MOV_DURATION_NATIVE_ORIGIN {name} {}", actual.display());
    }
}
fn run(mode: u8) {
    native_origins();
    let _reset = Reset;
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let mut memory = md::Memory { bytes: std::fs::read(root.join(FIXTURE)).unwrap(), calls: 0 };
    let s = md::slot();
    let id = s.begin_with_payload(memory.source(), MP4).unwrap();
    let _close = Close(s, id);
    let publication = s.test_publication(id).unwrap();
    let old = Rc::new(Cell::new(None));
    let freed = Rc::new(Cell::new(None));
    let reached = Rc::new(Cell::new(false));
    let normal_counts = Rc::new(Cell::new(None));
    let saved = old.clone();
    let saw_second = reached.clone();
    hook(&ix::AFTER_COMMIT, move || {
        let row = s.test_counts(|c| c.mov_index.rows.iter().copied().find(|r| r.kind == ix::DURATION && r.ticket.status == 2).unwrap());
        assert_eq!((row.request, row.ticket.counts.bytes, row.ticket.counts.pending), (8, 8, 0));
        assert_ne!(row.ticket.pointer, 0);
        saved.set(Some(row));
        hook(&ix::BEFORE_ALLOC, move || {
            s.test_counts(|c| {
                let t = &c.mov_index;
                assert_eq!(t.kind_counts(ix::DURATION), (24, 2, 1));
                let live = t.rows.iter().copied().find(|r| r.kind == ix::DURATION && r.ticket.status == 2).unwrap();
                let pending = t.rows.iter().copied().find(|r| r.kind == ix::DURATION && r.ticket.status == 1).unwrap();
                assert_eq!(live, row);
                assert_eq!((pending.request, pending.ticket.pointer), (16, 0));
                assert_eq!(pending.prior, row.id);
                assert_ne!(pending.id, row.id);
            });
            saw_second.set(true);
            if mode == 1 { panic!("Second MOV duration growth reservation callback panic"); }
            if mode >= 2 { unsafe { ffmpeg_sys_next::av_max_alloc(15) }; }
        });
    });
    if mode <= 1 {
        let saved = freed.clone();
        let normal = normal_counts.clone();
        hook(&ix::AFTER_FREE, move || {
            let row = s.test_counts(|c| {
                let t = &c.mov_index;
                let row = t.rows.iter().copied().find(|r| r.kind == ix::DURATION && r.ticket.status == 2).unwrap();
                assert_eq!((row.request, row.ticket.counts.bytes), if mode == 0 { (16, 16) } else { (8, 8) });
                assert_eq!(t.kind_counts(ix::DURATION), if mode == 0 { (16, 1, 0) } else { (24, 2, 1) });
                assert_eq!(t.frees[3], 0);
                assert_eq!(c.format.count, 1);
                if mode == 0 {
                    assert_eq!(t.creates[3], 2);
                    assert!(t.consumes >= 1);
                    normal.set(Some((t.creates[3], t.frees[3], t.consumes)));
                }
                row
            });
            saved.set(Some(row));
        });
    }
    if mode >= 2 {
        let saved = freed.clone();
        hook(&ix::AFTER_CONSUME, move || {
            let row = s.test_counts(|c| {
                let t = &c.mov_index;
                let row = t.rows.iter().copied().find(|r| r.kind == ix::DURATION && r.ticket.status == 2).unwrap();
                assert_eq!((row.request, row.ticket.counts.bytes), (8, 8));
                assert_eq!(t.kind_counts(ix::DURATION), (24, 2, 1));
                row
            });
            saved.set(Some(row));
            if mode == 3 { ix::REFUSE_CONSUME.with(|v| v.set((ix::DURATION, ix::LOCAL))); }
        });
    }
    let result = md::construct(s, id);
    assert!(reached.get(), "Original second duration growth must execute");
    let original = old.get().unwrap();
    if mode == 0 {
        assert_eq!(result, OK);
        assert!(normal_counts.get().is_some(), "Original duration free before AAC reopen must execute");
        assert_eq!(freed.get().unwrap().request, 16);
        assert_ne!(freed.get().unwrap().id, original.id);
        // media_start=2048 triggers the existing serialized ignore_editlist reopen.
        // bind() resets counters; sample the original edited lifetime above.
        assert_eq!(s.test_counts(|c| c.mov_index.kind_counts(ix::DURATION)), (0, 0, 0));
        assert_eq!(s.close(id), OK);
        assert!(s.test_counts(|c| c.mov_index.retired()));
        println!("MOV_DURATION_SECOND_GROWTH mode=0 old_request8=true pending16=true normal_original_counters_before_free={:?} original_duration_free_seen=true serialized_AAC_reopen=true", normal_counts.get().unwrap());
        return;
    }
    let expected = if mode == 1 { decode::Fault::new(POISONED, "MOV index callback panic") } else { decode::native(-12) };
    assert_eq!(result, expected.status);
    assert_eq!(s.diagnostic(id).unwrap().fault, Some(expected));
    assert_eq!(s.test_publication(id).unwrap(), publication);
    assert_eq!(freed.get(), Some(original), "Actual post-free callback must observe the immutable old8 ticket before credit");
    s.test_counts(|c| {
        let t = &c.mov_index;
        assert_eq!(t.creates[3], 1);
        assert_eq!(t.kind_counts(ix::DURATION), match mode { 1 => (16, 1, 1), 2 => (0, 0, 0), _ => (8, 1, 0) });
        if mode == 1 {
            assert_eq!(t.frees[3], 1);
            assert!(!t.rows.iter().any(|r| r.id == original.id));
            let pending = t.rows.iter().find(|r| r.kind == ix::DURATION).unwrap();
            assert_eq!((pending.request, pending.ticket.pointer), (16, 0));
        }
        if mode == 3 {
            let dead = t.rows.iter().find(|r| r.id == original.id).unwrap();
            assert!(dead.dead);
            assert_eq!(dead.ticket.status, 3);
            assert_eq!(dead.ticket.counts, original.ticket.counts);
        }
    });
    assert_eq!(s.close(id), if mode == 2 { OK } else { POISONED });
    assert_eq!(s.diagnostic(id).unwrap().fault, Some(expected));
    let terminal = s.counts();
    assert_eq!(s.close(id), if mode == 2 { OK } else { POISONED });
    assert_eq!(s.counts(), terminal);
    println!("MOV_DURATION_SECOND_GROWTH mode={mode} old_request8=true pending16=true original_post_free_seen=true exact_fault={expected:?} unchanged_publication=true genuine_NULL_consumes_old={} no_replayed_close=true", mode >= 2);
}
#[test] fn mov_duration_actual_second_growth_normal() { run(0); }
#[test] fn mov_duration_actual_second_growth_panic_cleans_old_and_preserves_publication() { run(1); }
#[test] fn mov_duration_actual_second_growth_genuine_null() { run(2); }
#[test] fn mov_duration_actual_second_growth_null_refused_consume() { run(3); }

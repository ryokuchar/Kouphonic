// GPL-3.0-only. Artificial S0 owners; bookkeeping is outside charged storage.
#[path = "support/native_allocation_foundation_20261103/slot.rs"]
mod slot;
use slot::*;
use std::sync::atomic::{AtomicUsize, Ordering::*};
use std::sync::{Arc, mpsc};
use std::time::Duration;

fn clean() -> Cleanup {
    Cleanup {
        destroyed: true,
        ..Cleanup::default()
    }
}
fn recv<T>(rx: &mpsc::Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(10))
        .expect("deterministic schedule stalled")
}
fn close(slot: &Slot, id: u64) -> Receipt {
    let mut r = Receipt::default();
    slot.close_owner(id, Some(&mut r), clean).unwrap();
    r
}

#[test]
fn view_before_close_drains_and_closed_rejects_new_views() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let view = slot.acquire_view(id).unwrap();
    let (armed, at_wait) = mpsc::channel();
    let (done, result) = mpsc::channel();
    std::thread::scope(|scope| {
        let s = slot.clone();
        scope.spawn(move || {
            let mut r = Receipt::default();
            s.close_after(
                id,
                Some(&mut r),
                || {},
                || armed.send(()).unwrap(),
                || {},
                clean,
            )
            .unwrap();
            done.send(r).unwrap();
        });
        recv(&at_wait);
        assert!(matches!(slot.acquire_view(id), Err(Status::Busy)));
        assert!(matches!(slot.acquire_work(id), Err(Status::Busy)));
        assert!(result.try_recv().is_err());
        drop(view);
        assert_eq!(recv(&result).generation, id);
    });
}

#[test]
fn last_view_release_before_wait_arm_is_not_lost() {
    let slot = Slot::new();
    let id = slot.begin_owner().unwrap();
    let view = slot.acquire_view(id).unwrap();
    let mut r = Receipt::default();
    slot.close_after(id, Some(&mut r), || {}, || drop(view), || {}, clean)
        .unwrap();
    assert!(r.completed && r.destroyed);
}

#[test]
fn work_wins_without_close_mutation_then_close_wins() {
    let slot = Slot::new();
    let id = slot.begin_owner().unwrap();
    let work = slot.acquire_work(id).unwrap();
    let before = slot.gate.load(Acquire);
    let mut r = Receipt::default();
    assert_eq!(
        slot.close_owner(id, Some(&mut r), || panic!("must not destroy")),
        Err(Status::Busy)
    );
    assert_eq!(slot.gate.load(Acquire), before);
    assert!(matches!(slot.acquire_work(id), Err(Status::Busy)));
    drop(work);
    close(&slot, id);
    assert!(matches!(slot.acquire_work(id), Err(Status::Busy)));
}

#[test]
fn close_wins_after_work_view_before_work_cas() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let (start, start_rx) = mpsc::channel();
    let (armed, armed_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let s = slot.clone();
        let closer = scope.spawn(move || {
            recv(&start_rx);
            let mut r = Receipt::default();
            s.close_after(
                id,
                Some(&mut r),
                || {},
                || armed.send(()).unwrap(),
                || {},
                clean,
            )
            .unwrap();
            r
        });
        assert!(matches!(
            slot.acquire_work_after(id, || {
                start.send(()).unwrap();
                recv(&armed_rx);
            }),
            Err(Status::Busy)
        ));
        assert!(closer.join().unwrap().completed);
    });
}

#[test]
fn stale_view_paused_across_reuse_releases_only_its_new_view() {
    let slot = Slot::new();
    let old = slot.begin_owner().unwrap();
    let mut next = 0;
    assert!(matches!(
        slot.acquire_view_after(old, || {
            close(&slot, old);
            next = slot.begin_owner().unwrap();
        }),
        Err(Status::Invalid)
    ));
    assert_eq!(slot.gate.load(Acquire), 0);
    assert!(!slot.cancel.load(Acquire));
    let work = slot.acquire_work(next).unwrap();
    drop(work);
    close(&slot, next);
}

#[test]
fn stale_close_cannot_disturb_live_successor_or_its_valid_work() {
    let slot = Slot::new();
    let old = slot.begin_owner().unwrap();
    let mut next = 0;
    let mut work = None;
    let mut r = Receipt::default();
    let mut before = 0;
    assert_eq!(
        slot.close_after(
            old,
            Some(&mut r),
            || {
                close(&slot, old);
                next = slot.begin_owner().unwrap();
                slot.cancel(next).unwrap();
                work = Some(slot.acquire_work(next).unwrap());
                before = slot.gate.load(Acquire);
            },
            || panic!("stale cannot wait"),
            || panic!("stale cannot copy"),
            || panic!("stale cannot destroy")
        ),
        Err(Status::Invalid)
    );
    assert_eq!(slot.gate.load(Acquire), before);
    assert!(slot.cancel.load(Acquire));
    drop(work);
    assert_eq!(slot.gate.load(Acquire), 0);
    // Successor remains usable after the stale close, including error/cancel views.
    assert_eq!(slot.error(next).unwrap(), Failure::default());
    drop(slot.acquire_work(next).unwrap());
    close(&slot, next);
}

#[test]
fn stale_close_cannot_close_successor_without_work() {
    let slot = Slot::new();
    let old = slot.begin_owner().unwrap();
    let mut next = 0;
    let mut r = Receipt::default();
    assert_eq!(
        slot.close_after(
            old,
            Some(&mut r),
            || {
                close(&slot, old);
                next = slot.begin_owner().unwrap();
            },
            || {},
            || {},
            || panic!("stale")
        ),
        Err(Status::Invalid)
    );
    assert_eq!(slot.gate.load(Acquire), 0);
    slot.cancel(next).unwrap();
    drop(slot.acquire_work(next).unwrap());
    close(&slot, next);
}

#[test]
fn duplicate_close_receipt_copy_is_protected_against_reuse() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let original = close(&slot, id);
    let (copying, copy_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (attempt, attempt_rx) = mpsc::channel();
    let (began, began_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let s = slot.clone();
        let duplicate = scope.spawn(move || {
            let mut r = Receipt::default();
            s.close_after(
                id,
                Some(&mut r),
                || {},
                || {},
                || {
                    assert!(!s.lifecycle_available());
                    copying.send(()).unwrap();
                    recv(&release_rx);
                },
                || panic!("duplicate destruction"),
            )
            .unwrap();
            r
        });
        recv(&copy_rx);
        let s = slot.clone();
        scope.spawn(move || {
            attempt.send(()).unwrap();
            began.send(s.begin_owner().unwrap()).unwrap();
        });
        recv(&attempt_rx);
        assert!(!slot.lifecycle_available());
        assert!(began_rx.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(duplicate.join().unwrap(), original);
        let next = recv(&began_rx);
        assert_eq!(next, id + 1);
        assert_eq!(slot.gate.load(Acquire), 0);
        let mut stale = Receipt::default();
        assert_eq!(
            slot.close_owner(id, Some(&mut stale), clean),
            Err(Status::Invalid)
        );
        close(&slot, next);
    });
}

#[test]
fn simultaneous_duplicate_close_is_busy_and_cleanup_runs_once() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let (entered, entered_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let calls = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let s = slot.clone();
        let calls = &calls;
        let original = scope.spawn(move || {
            let mut r = Receipt::default();
            s.close_owner(id, Some(&mut r), || {
                calls.fetch_add(1, SeqCst);
                entered.send(()).unwrap();
                recv(&release_rx);
                clean()
            })
            .unwrap();
            r
        });
        recv(&entered_rx);
        let mut r = Receipt::default();
        assert_eq!(
            slot.close_owner(id, Some(&mut r), || panic!("second destructor")),
            Err(Status::Busy)
        );
        release.send(()).unwrap();
        let first = original.join().unwrap();
        slot.close_owner(id, Some(&mut r), || panic!("duplicate destructor"))
            .unwrap();
        assert_eq!(r, first);
    });
    assert_eq!(calls.load(SeqCst), 1);
}

#[test]
fn work_fault_and_unwind_release_still_allow_one_original_cleanup() {
    let slot = Slot::new();
    let id = slot.begin_owner().unwrap();
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _work = slot.acquire_work(id).unwrap();
            panic!("injected serial fault");
        }))
        .is_err()
    );
    assert_eq!(slot.gate.load(Acquire), 0);
    assert!(matches!(slot.acquire_work(id), Err(Status::Poisoned)));
    close(&slot, id);
}

#[test]
fn failed_cleanup_and_leak_pin_generation_and_never_repeat_destructors() {
    for panic_cleanup in [false, true] {
        let slot = Slot::new();
        let id = slot.begin_owner().unwrap();
        let mut r = Receipt::default();
        assert_eq!(
            slot.close_owner(id, Some(&mut r), || {
                if panic_cleanup {
                    panic!("injected destructor fault");
                }
                Cleanup {
                    destroyed: true,
                    bytes: 992,
                    count: 1,
                    pending: 1,
                    ..Cleanup::default()
                }
            }),
            Err(Status::Poisoned)
        );
        let original = r;
        assert!(r.completed);
        assert_ne!(r.failure.code, 0);
        assert_eq!(
            slot.close_owner(id, Some(&mut r), || panic!("must not retry")),
            Err(Status::Poisoned)
        );
        assert_eq!(r, original);
        assert_eq!(slot.begin_owner(), Err(Status::Busy));
    }
}

#[test]
fn count_generation_exhaustion_and_invalid_output_are_refused() {
    let slot = Slot::new();
    let id = slot.begin_owner().unwrap();
    slot.gate.store(COUNT, Release);
    assert!(matches!(slot.acquire_view(id), Err(Status::Limit)));
    assert_eq!(slot.gate.load(Acquire), COUNT);
    slot.gate.store(0, Release);
    assert_eq!(
        slot.close_owner(id, None, || panic!("invalid output")),
        Err(Status::Invalid)
    );
    assert_eq!(slot.gate.load(Acquire), 0);
    close(&slot, id);
    slot.generation.store(u64::MAX, Release);
    assert_eq!(slot.begin_owner(), Err(Status::Limit));
    assert_eq!(slot.gate.load(Acquire), CLOSED);
    assert_eq!(slot.begin_owner(), Err(Status::Busy));
}

#[test]
fn first_error_writing_is_busy_then_ready_is_immutable() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let expected = Failure {
        code: 8,
        site: 3,
        reason: 7,
    };
    let (writing, writing_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let s = slot.clone();
        scope.spawn(move || {
            let work = s.acquire_work(id).unwrap();
            work.publish_error_after(expected, || {
                writing.send(()).unwrap();
                recv(&release_rx);
            });
        });
        recv(&writing_rx);
        assert_eq!(slot.error(id), Err(Status::Busy));
        slot.cancel(id).unwrap();
        release.send(()).unwrap();
    });
    assert_eq!(slot.error(id).unwrap(), expected);
    let work = slot.acquire_work(id).unwrap();
    work.publish_error_after(Failure::default(), || panic!("overwrite"));
    drop(work);
    assert_eq!(slot.error(id).unwrap(), expected);
    close(&slot, id);
}

// Real C allocator and Rust closer in one owned process. No substitute counter.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
    fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
}
// The C bridge has one static fixture. Serialize all joined tests, including
// ordinary Cargo execution with multiple test threads.
static BRIDGE_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[derive(Default)]
struct FixtureStats {
    released: AtomicUsize,
    joined: AtomicUsize,
    events_closed: AtomicUsize,
    module_closed: AtomicUsize,
    free_returned: AtomicUsize,
    free_calls: AtomicUsize,
}
struct TestModule {
    handle: *mut std::ffi::c_void,
    stats: Arc<FixtureStats>,
}
impl Drop for TestModule {
    fn drop(&mut self) {
        self.stats
            .module_closed
            .store((unsafe { FreeLibrary(self.handle) } != 0) as usize, SeqCst);
    }
}
#[derive(Clone, Copy)]
struct BridgeCalls {
    begin: unsafe extern "C" fn(i32),
    wait: unsafe extern "C" fn() -> i32,
    release: unsafe extern "C" fn() -> i32,
    bytes: unsafe extern "C" fn() -> u64,
    count: unsafe extern "C" fn() -> u64,
    pending: unsafe extern "C" fn() -> u64,
    returned: unsafe extern "C" fn() -> i32,
    free: unsafe extern "C" fn() -> i32,
    finish: unsafe extern "C" fn() -> i32,
    end: unsafe extern "C" fn() -> i32,
    fixed: unsafe extern "C" fn() -> usize,
    inject_credit_failure: unsafe extern "C" fn(),
    calls: unsafe extern "C" fn() -> i32,
    try_reuse: unsafe extern "C" fn() -> i32,
}
struct Bridge {
    // Holds the library until after every fixture/worker is released and joined.
    _module: TestModule,
    calls: BridgeCalls,
}
impl Bridge {
    fn load(stats: Arc<FixtureStats>) -> Self {
        use std::os::windows::ffi::OsStrExt;
        let path = std::env::var_os("KOUPHONIC_S0_TEST_DLL")
            .expect("use the S0 runner for joined controls");
        let wide: Vec<u16> = path.encode_wide().chain(Some(0)).collect();
        let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
        assert!(!handle.is_null());
        let module = TestModule { handle, stats }; // also guards symbol-resolution panic
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {{
                let p = unsafe { GetProcAddress(handle, concat!($name, "\0").as_ptr()) };
                assert!(!p.is_null());
                unsafe { std::mem::transmute::<*mut std::ffi::c_void, $ty>(p) }
            }};
        }
        let calls = BridgeCalls {
            begin: symbol!("s0_bridge_begin", unsafe extern "C" fn(i32)),
            wait: symbol!("s0_bridge_wait", unsafe extern "C" fn() -> i32),
            release: symbol!("s0_bridge_release", unsafe extern "C" fn() -> i32),
            bytes: symbol!("s0_bridge_bytes", unsafe extern "C" fn() -> u64),
            count: symbol!("s0_bridge_count", unsafe extern "C" fn() -> u64),
            pending: symbol!("s0_bridge_pending", unsafe extern "C" fn() -> u64),
            returned: symbol!("s0_bridge_returned", unsafe extern "C" fn() -> i32),
            free: symbol!("s0_bridge_free", unsafe extern "C" fn() -> i32),
            finish: symbol!("s0_bridge_finish", unsafe extern "C" fn() -> i32),
            end: symbol!("s0_bridge_end", unsafe extern "C" fn() -> i32),
            fixed: symbol!("s0_bridge_fixed", unsafe extern "C" fn() -> usize),
            inject_credit_failure: symbol!(
                "s0_bridge_inject_credit_failure",
                unsafe extern "C" fn()
            ),
            calls: symbol!("s0_bridge_calls", unsafe extern "C" fn() -> i32),
            try_reuse: symbol!("s0_bridge_try_reuse", unsafe extern "C" fn() -> i32),
        };
        Self {
            _module: module,
            calls,
        }
    }
}
struct JoinedFixture<'a> {
    bridge: &'a Bridge,
    worker: Option<std::thread::JoinHandle<(Result<(), Status>, Receipt)>>,
    completed: Arc<std::sync::atomic::AtomicBool>,
    stats: Arc<FixtureStats>,
}
impl<'a> JoinedFixture<'a> {
    fn start(
        bridge: &'a Bridge,
        stage: i32,
        fail_credit: bool,
        slot: Arc<Slot>,
        id: u64,
        stats: Arc<FixtureStats>,
    ) -> Self {
        let c = bridge.calls;
        unsafe { (c.begin)(stage) };
        // Construct guard before any later assertion or thread creation.
        let mut fixture = Self {
            bridge,
            worker: None,
            completed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            stats,
        };
        if fail_credit {
            unsafe { (c.inject_credit_failure)() };
        }
        let completed = fixture.completed.clone();
        fixture.worker = Some(std::thread::spawn(move || {
            let mut receipt = Receipt::default();
            let status = slot.close_owner(id, Some(&mut receipt), || {
                let free_status = unsafe { (c.free)() };
                let finish_status = unsafe { (c.finish)() };
                let failure = if free_status != 0 {
                    free_status
                } else {
                    finish_status
                };
                Cleanup {
                    destroyed: unsafe { (c.returned)() != 0 },
                    bytes: unsafe { (c.bytes)() },
                    count: unsafe { (c.count)() },
                    pending: unsafe { (c.pending)() },
                    failure: Failure {
                        code: failure as u32,
                        site: if failure == 0 { 0 } else { 1 },
                        reason: failure as u32,
                    },
                }
            });
            completed.store(true, Release);
            (status, receipt)
        }));
        fixture
    }
    fn release(&self) -> bool {
        let released = unsafe { (self.bridge.calls.release)() != 0 };
        if released {
            self.stats.released.store(1, SeqCst);
        }
        released
    }
    fn complete(&mut self) -> (Result<(), Status>, Receipt) {
        // Even this assertion unwinds through Drop, which releases and joins.
        assert!(self.release());
        let result = self.worker.take().unwrap().join();
        self.stats.joined.store(1, SeqCst);
        result.expect("joined C/Rust closer panicked")
    }
}
impl Drop for JoinedFixture<'_> {
    fn drop(&mut self) {
        // No Rust panic in teardown: release BEFORE joining, even on an observer
        // assertion failure, then close events while the library is still held.
        self.release();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
            self.stats.joined.store(1, SeqCst);
        }
        let c = self.bridge.calls;
        // Thread creation can itself unwind before publishing a JoinHandle.
        // Release is already signaled, so synchronous fixture cleanup cannot wait.
        if unsafe { (c.calls)() } == 0 {
            unsafe {
                (c.free)();
                (c.finish)();
            }
        }
        self.stats
            .free_returned
            .store(unsafe { (c.returned)() } as usize, SeqCst);
        self.stats
            .free_calls
            .store(unsafe { (c.calls)() } as usize, SeqCst);
        self.stats
            .events_closed
            .store((unsafe { (c.end)() } != 0) as usize, SeqCst);
    }
}
fn assert_fixture_cleaned(stats: &FixtureStats) {
    assert_eq!(stats.released.load(SeqCst), 1);
    assert_eq!(stats.joined.load(SeqCst), 1);
    assert_eq!(stats.events_closed.load(SeqCst), 1);
    assert_eq!(stats.free_returned.load(SeqCst), 1);
    assert_eq!(stats.free_calls.load(SeqCst), 1);
}
#[test]
#[ignore = "Requires the C bridge built by native-allocation-foundation-20261103.ps1"]
fn joined_c_raw_free_and_rust_close_fence_before_and_after_raw_free() {
    let _serial = BRIDGE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let module_stats = Arc::new(FixtureStats::default());
    let bridge = Bridge::load(module_stats.clone());
    let c = bridge.calls;
    for stage in [0, 1] {
        let stats = Arc::new(FixtureStats::default());
        let slot = Arc::new(Slot::new());
        let id = slot.begin_owner().unwrap();
        {
            let mut fixture =
                JoinedFixture::start(&bridge, stage, false, slot.clone(), id, stats.clone());
            assert_eq!(unsafe { (c.wait)() }, 1);
            assert_eq!(unsafe { (c.returned)() }, stage);
            assert_eq!(unsafe { (c.bytes)() }, 992);
            assert_eq!(unsafe { (c.count)() }, 1);
            assert_eq!(unsafe { (c.pending)() }, 0);
            assert!(!fixture.completed.load(Acquire));
            assert!(matches!(slot.acquire_view(id), Err(Status::Busy)));
            let (status, r) = fixture.complete();
            assert_eq!(status, Ok(()));
            assert_eq!(r.generation, id);
            assert!(r.completed && r.destroyed);
            assert_eq!((r.bytes, r.count, r.pending), (0, 0, 0));
            assert_eq!(r.failure, Failure::default());
            assert_eq!(unsafe { (c.returned)() }, 1);
            assert_eq!(unsafe { (c.bytes)() }, 0);
        }
        assert_fixture_cleaned(&stats);
    }
    let (slot_bytes, failure_bytes, receipt_bytes) = fixed_layout();
    println!(
        "S0_FIXED c_domain_plus_rows={} slot={} embedded_failure={} embedded_receipt={} combined={}",
        unsafe { (c.fixed)() },
        slot_bytes,
        failure_bytes,
        receipt_bytes,
        unsafe { (c.fixed)() } + slot_bytes
    );
    drop(bridge);
    assert_eq!(module_stats.module_closed.load(SeqCst), 1);
}
#[test]
#[ignore = "Requires the C bridge built by native-allocation-foundation-20261103.ps1"]
fn joined_fixture_observer_assertion_unwinds_releases_joins_and_cleans() {
    let _serial = BRIDGE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let stats = Arc::new(FixtureStats::default());
    let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let bridge = Bridge::load(stats.clone());
        let slot = Arc::new(Slot::new());
        let id = slot.begin_owner().unwrap();
        let _fixture = JoinedFixture::start(&bridge, 1, false, slot, id, stats.clone());
        assert_eq!(unsafe { (bridge.calls.wait)() }, 1);
        assert_eq!(unsafe { (bridge.calls.returned)() }, 1);
        assert_eq!(0, 1, "injected observer assertion before explicit release");
    }));
    assert!(observed.is_err());
    assert_fixture_cleaned(&stats);
    assert_eq!(stats.module_closed.load(SeqCst), 1);
}
#[test]
#[ignore = "Requires the C bridge built by native-allocation-foundation-20261103.ps1"]
fn joined_actual_c_credit_failure_poisons_retirement_and_cannot_repeat_destruction() {
    let _serial = BRIDGE_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let stats = Arc::new(FixtureStats::default());
    let bridge = Bridge::load(stats.clone());
    let c = bridge.calls;
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    {
        let mut fixture = JoinedFixture::start(&bridge, 1, true, slot.clone(), id, stats.clone());
        assert_eq!(unsafe { (c.wait)() }, 1);
        assert!(!fixture.completed.load(Acquire));
        let (status, r) = fixture.complete();
        assert_eq!(status, Err(Status::Poisoned));
        assert_eq!(r.generation, id);
        assert!(r.completed && r.destroyed);
        assert_eq!((r.bytes, r.count, r.pending), (992, 1, 0));
        assert_eq!(
            r.failure,
            Failure {
                code: 6,
                site: 1,
                reason: 6
            }
        ); // actual S0_POISON from C
        assert_eq!(unsafe { (c.finish)() }, 6);
        assert_eq!(unsafe { (c.try_reuse)() }, 5); // S0_INVALID
        assert_eq!(slot.begin_owner(), Err(Status::Busy));
        let mut duplicate = Receipt::default();
        assert_eq!(
            slot.close_owner(id, Some(&mut duplicate), || {
                // If erroneously called, the test records an actual second C free.
                let code = unsafe { (c.free)() };
                Cleanup {
                    failure: Failure {
                        code: code as u32,
                        site: 1,
                        reason: 6,
                    },
                    ..Cleanup::default()
                }
            }),
            Err(Status::Poisoned)
        );
        assert_eq!(duplicate, r);
        assert_eq!(unsafe { (c.calls)() }, 1);
    }
    assert_fixture_cleaned(&stats);
    drop(bridge);
    assert_eq!(stats.module_closed.load(SeqCst), 1);
}
#[test]
fn concurrent_fault_after_precheck_is_refused_after_work_cas() {
    let slot = Arc::new(Slot::new());
    let id = slot.begin_owner().unwrap();
    let (checked, checked_rx) = mpsc::channel();
    let (resume, resume_rx) = mpsc::channel();
    let entries = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let s = slot.clone();
        let entries = &entries;
        let contender = scope.spawn(move || {
            let result = s.acquire_work_before_claim(
                id,
                || {},
                || {
                    checked.send(()).unwrap();
                    recv(&resume_rx);
                },
            );
            if result.is_ok() {
                entries.fetch_add(1, SeqCst);
            }
            assert!(matches!(result, Err(Status::Poisoned)));
        });
        recv(&checked_rx);
        let winner = slot.acquire_work(id).unwrap();
        winner.fault();
        drop(winner);
        resume.send(()).unwrap();
        contender.join().unwrap();
    });
    assert_eq!(entries.load(SeqCst), 0);
    assert_eq!(slot.gate.load(Acquire), 0);
    let calls = AtomicUsize::new(0);
    let mut receipt = Receipt::default();
    slot.close_owner(id, Some(&mut receipt), || {
        calls.fetch_add(1, SeqCst);
        clean()
    })
    .unwrap();
    let original = receipt;
    slot.close_owner(id, Some(&mut receipt), || {
        calls.fetch_add(1, SeqCst);
        clean()
    })
    .unwrap();
    assert_eq!(receipt, original);
    assert_eq!(calls.load(SeqCst), 1);
}

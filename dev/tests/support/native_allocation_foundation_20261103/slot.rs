// GPL-3.0-only. Isolated S0 persistent slot; no provider imports or ABI change.
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};

pub const CLOSED: u64 = 1 << 63;
pub const WORK: u64 = 1 << 62;
pub const COUNT: u64 = WORK - 1;
const EMPTY: u32 = 0;
const INITIALIZING: u32 = 1;
const LIVE: u32 = 2;
const CLOSING: u32 = 3;
const CLOSED_OK: u32 = 4;
const POISONED: u32 = 5;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AcquireSRWLockExclusive(lock: *mut usize);
    fn ReleaseSRWLockExclusive(lock: *mut usize);
    fn TryAcquireSRWLockExclusive(lock: *mut usize) -> u8;
    fn WaitOnAddress(
        address: *const c_void,
        compare: *const c_void,
        size: usize,
        timeout: u32,
    ) -> i32;
    fn WakeByAddressAll(address: *const c_void);
}

struct Lifecycle(UnsafeCell<usize>);
unsafe impl Sync for Lifecycle {}
impl Lifecycle {
    const fn new() -> Self {
        Self(UnsafeCell::new(0))
    }
    fn lock(&self) -> Guard<'_> {
        unsafe {
            AcquireSRWLockExclusive(self.0.get());
        }
        Guard(self)
    }
    pub fn available(&self) -> bool {
        if unsafe { TryAcquireSRWLockExclusive(self.0.get()) } == 0 {
            return false;
        }
        unsafe {
            ReleaseSRWLockExclusive(self.0.get());
        }
        true
    }
}
struct Guard<'a>(&'a Lifecycle);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        unsafe {
            ReleaseSRWLockExclusive(self.0.0.get());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Invalid,
    Busy,
    Limit,
    Poisoned,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Failure {
    pub code: u32,
    pub site: u32,
    pub reason: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    pub generation: u64,
    pub completed: bool,
    pub destroyed: bool,
    pub bytes: u64,
    pub count: u64,
    pub pending: u64,
    pub failure: Failure,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Cleanup {
    pub destroyed: bool,
    pub bytes: u64,
    pub count: u64,
    pub pending: u64,
    pub failure: Failure,
}

pub struct Slot {
    lifecycle: Lifecycle,
    pub generation: AtomicU64,
    pub gate: AtomicU64,
    mode: AtomicU32,
    pub cancel: AtomicBool,
    work_faulted: AtomicBool,
    error_state: AtomicU32,
    error: UnsafeCell<Failure>,
    terminal: UnsafeCell<Receipt>, // every read/write requires lifecycle
}
unsafe impl Sync for Slot {}
impl Slot {
    pub const fn new() -> Self {
        Self {
            lifecycle: Lifecycle::new(),
            generation: AtomicU64::new(0),
            gate: AtomicU64::new(CLOSED),
            mode: AtomicU32::new(EMPTY),
            cancel: AtomicBool::new(false),
            work_faulted: AtomicBool::new(false),
            error_state: AtomicU32::new(0),
            error: UnsafeCell::new(Failure {
                code: 0,
                site: 0,
                reason: 0,
            }),
            terminal: UnsafeCell::new(Receipt {
                generation: 0,
                completed: false,
                destroyed: false,
                bytes: 0,
                count: 0,
                pending: 0,
                failure: Failure {
                    code: 0,
                    site: 0,
                    reason: 0,
                },
            }),
        }
    }
    pub fn lifecycle_available(&self) -> bool {
        self.lifecycle.available()
    }
    pub fn begin_owner(&self) -> Result<u64, Status> {
        let _lock = self.lifecycle.lock();
        let mode = self.mode.load(Acquire);
        if mode != EMPTY && mode != CLOSED_OK {
            return Err(Status::Busy);
        }
        if self.gate.load(Acquire) != CLOSED {
            return Err(Status::Busy);
        }
        // Terminal zero is protected by the same lock as duplicate receipt reads.
        let terminal = unsafe { *self.terminal.get() };
        if mode == CLOSED_OK
            && (terminal.bytes != 0 || terminal.count != 0 || terminal.pending != 0)
        {
            self.mode.store(POISONED, Release);
            return Err(Status::Poisoned);
        }
        let Some(next) = self.generation.load(Acquire).checked_add(1) else {
            self.mode.store(POISONED, Release);
            return Err(Status::Limit);
        };
        self.mode.store(INITIALIZING, Release);
        self.cancel.store(false, Relaxed);
        self.work_faulted.store(false, Relaxed);
        self.error_state.store(0, Relaxed);
        self.generation.store(next, Release);
        self.mode.store(LIVE, Release);
        self.gate.store(0, Release);
        Ok(next)
    }
    pub fn acquire_view(&self, id: u64) -> Result<View<'_>, Status> {
        self.acquire_view_after(id, || {})
    }
    // Deterministic test seam after preliminary generation read, before gate CAS.
    pub fn acquire_view_after(
        &self,
        id: u64,
        after_read: impl FnOnce(),
    ) -> Result<View<'_>, Status> {
        if id == 0 || self.generation.load(Acquire) != id {
            return Err(Status::Invalid);
        }
        after_read();
        let mut gate = self.gate.load(Acquire);
        loop {
            if gate & CLOSED != 0 {
                return Err(Status::Busy);
            }
            if gate & COUNT == COUNT {
                return Err(Status::Limit);
            }
            match self
                .gate
                .compare_exchange_weak(gate, gate + 1, AcqRel, Acquire)
            {
                Ok(_) => break,
                Err(next) => gate = next,
            }
        }
        let view = View { slot: self };
        if self.generation.load(Acquire) != id {
            drop(view);
            return Err(Status::Invalid);
        }
        Ok(view)
    }
    pub fn acquire_work(&self, id: u64) -> Result<Work<'_>, Status> {
        self.acquire_work_after(id, || {})
    }
    pub fn acquire_work_after(
        &self,
        id: u64,
        after_view: impl FnOnce(),
    ) -> Result<Work<'_>, Status> {
        self.acquire_work_before_claim(id, after_view, || {})
    }
    pub fn acquire_work_before_claim(
        &self,
        id: u64,
        after_view: impl FnOnce(),
        before_claim: impl FnOnce(),
    ) -> Result<Work<'_>, Status> {
        let view = self.acquire_view(id)?;
        after_view();
        if self.work_faulted.load(Acquire) {
            return Err(Status::Poisoned);
        }
        before_claim();
        let mut gate = self.gate.load(Acquire);
        loop {
            if gate & (CLOSED | WORK) != 0 {
                return Err(Status::Busy);
            }
            match self
                .gate
                .compare_exchange_weak(gate, gate | WORK, AcqRel, Acquire)
            {
                Ok(_) => {
                    let work = Work { view };
                    // A prior worker can publish a fault and release WORK after
                    // our preliminary check. Owning WORK makes this check final.
                    if self.work_faulted.load(Acquire) {
                        drop(work);
                        return Err(Status::Poisoned);
                    }
                    return Ok(work);
                }
                Err(next) => gate = next,
            }
        }
    }
    pub fn cancel(&self, id: u64) -> Result<(), Status> {
        let _view = self.acquire_view(id)?;
        self.cancel.store(true, Release);
        Ok(())
    }
    pub fn error(&self, id: u64) -> Result<Failure, Status> {
        let _view = self.acquire_view(id)?;
        match self.error_state.load(Acquire) {
            0 => Ok(Failure::default()),
            1 => Err(Status::Busy),
            2 => Ok(unsafe { *self.error.get() }),
            _ => unreachable!(),
        }
    }
    pub fn close_owner(
        &self,
        id: u64,
        out: Option<&mut Receipt>,
        cleanup: impl FnOnce() -> Cleanup,
    ) -> Result<(), Status> {
        self.close_after(id, out, || {}, || {}, || {}, cleanup)
    }
    pub fn close_after(
        &self,
        id: u64,
        out: Option<&mut Receipt>,
        after_read: impl FnOnce(),
        before_wait: impl FnOnce(),
        before_copy: impl FnOnce(),
        cleanup: impl FnOnce() -> Cleanup,
    ) -> Result<(), Status> {
        let out = out.ok_or(Status::Invalid)?; // validate before any transition
        if id == 0 || self.generation.load(Acquire) != id {
            return Err(Status::Invalid);
        }
        after_read();
        {
            let _lock = self.lifecycle.lock();
            // Generation validation and CLOSED acquisition are indivisible relative
            // to begin/reuse. No stale closer ever temporarily closes a successor.
            if self.generation.load(Acquire) != id {
                return Err(Status::Invalid);
            }
            match self.mode.load(Acquire) {
                CLOSED_OK | POISONED => {
                    before_copy();
                    *out = unsafe { *self.terminal.get() };
                    return if self.mode.load(Acquire) == CLOSED_OK {
                        Ok(())
                    } else {
                        Err(Status::Poisoned)
                    };
                }
                LIVE => {}
                _ => return Err(Status::Busy),
            }
            let mut gate = self.gate.load(Acquire);
            loop {
                if gate & (CLOSED | WORK) != 0 {
                    return Err(Status::Busy);
                }
                match self
                    .gate
                    .compare_exchange_weak(gate, gate | CLOSED, AcqRel, Acquire)
                {
                    Ok(_) => break,
                    Err(next) => gate = next,
                }
            }
            self.mode.store(CLOSING, Release);
        }
        let mut before_wait = Some(before_wait);
        loop {
            let observed = self.gate.load(Acquire);
            if observed & COUNT == 0 {
                break;
            }
            if let Some(hook) = before_wait.take() {
                hook();
            }
            // WaitOnAddress compares again atomically with arming. A release
            // between the load and this call cannot be lost.
            let ok = unsafe {
                WaitOnAddress(
                    (&self.gate as *const AtomicU64).cast(),
                    (&observed as *const u64).cast(),
                    8,
                    u32::MAX,
                )
            };
            assert_ne!(
                ok, 0,
                "S0 WaitOnAddress failed; no retirement may be reported"
            );
        }
        // Catch only destructor panic; work fault remains independently closable.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(cleanup));
        let c = result.unwrap_or(Cleanup {
            failure: Failure {
                code: 1,
                site: 0,
                reason: 1,
            },
            ..Cleanup::default()
        });
        let success =
            c.destroyed && c.bytes == 0 && c.count == 0 && c.pending == 0 && c.failure.code == 0;
        let receipt = Receipt {
            generation: id,
            completed: true,
            destroyed: c.destroyed,
            bytes: c.bytes,
            count: c.count,
            pending: c.pending,
            failure: if success || c.failure.code != 0 {
                c.failure
            } else {
                Failure {
                    code: 1,
                    site: 0,
                    reason: 2,
                }
            },
        };
        let _lock = self.lifecycle.lock();
        before_copy();
        unsafe {
            *self.terminal.get() = receipt;
        }
        *out = receipt;
        // Last transition while still owning lifecycle. Duplicate readers use it
        // too, so a successor cannot overwrite their source receipt mid-copy.
        self.mode
            .store(if success { CLOSED_OK } else { POISONED }, Release);
        if success {
            Ok(())
        } else {
            Err(Status::Poisoned)
        }
    }
}
pub struct View<'a> {
    slot: &'a Slot,
}
impl Drop for View<'_> {
    fn drop(&mut self) {
        let old = self.slot.gate.fetch_sub(1, Release);
        assert!(old & COUNT != 0);
        if old & CLOSED != 0 && old & COUNT == 1 {
            unsafe {
                WakeByAddressAll((&self.slot.gate as *const AtomicU64).cast());
            }
        }
    }
}
pub struct Work<'a> {
    view: View<'a>,
}
impl Work<'_> {
    pub fn fault(&self) {
        self.view.slot.work_faulted.store(true, Release);
    }
    pub fn publish_error_after(&self, error: Failure, writing: impl FnOnce()) {
        let slot = self.view.slot;
        if slot
            .error_state
            .compare_exchange(0, 1, AcqRel, Acquire)
            .is_ok()
        {
            writing();
            unsafe {
                *slot.error.get() = error;
            }
            slot.error_state.store(2, Release);
        }
    }
}
impl Drop for Work<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.fault();
        }
        self.view.slot.gate.fetch_and(!WORK, Release);
    }
}

pub fn fixed_layout() -> (usize, usize, usize) {
    (
        std::mem::size_of::<Slot>(),
        std::mem::size_of::<Failure>(),
        std::mem::size_of::<Receipt>(),
    )
}

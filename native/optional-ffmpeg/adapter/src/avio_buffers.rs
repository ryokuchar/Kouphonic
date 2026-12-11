//! GPL-3.0-only. Original tickets for bound custom AVIO main/probe buffers.
//! Three requests: main plus probe plus replacement of either original request.
//! Existing av_max_alloc(8MiB) is retained; this is no process/native-total grant.
use crate::{
    backing::{Ledger, Owner},
    decode::Fault,
};
use kouphonic_ffmpeg_abi::{LIMIT, POISONED};
use std::ffi::c_void;
pub const REQUEST_MAX: usize = 8 * 1024 * 1024;
pub const COUNT_MAX: usize = 3;
pub const GRANT: usize = COUNT_MAX * REQUEST_MAX;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: u64,
    pub ptr: usize,
    pub bytes: usize,
    pub state: u32,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct BufferCounts {
    pub bytes: usize,
    pub count: usize,
    pub pending: usize,
    pub peak_bytes: usize,
    pub peak_count: usize,
    pub allocations: u64,
    pub retirements: u64,
    pub refused_commit_frees: u64,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Buffers {
    pub rows: [Row; COUNT_MAX],
    pub next: u64,
    pub counts: BufferCounts,
    pub fault: Option<Fault>,
}
impl Buffers {
    pub const ZERO: Self = Self {
        rows: [Row {
            id: 0,
            ptr: 0,
            bytes: 0,
            state: 0,
        }; COUNT_MAX],
        next: 0,
        counts: BufferCounts {
            bytes: 0,
            count: 0,
            pending: 0,
            peak_bytes: 0,
            peak_count: 0,
            allocations: 0,
            retirements: 0,
            refused_commit_frees: 0,
        },
        fault: None,
    };
    pub fn retired(self) -> bool {
        self.counts.bytes == 0 && self.counts.count == 0 && self.counts.pending == 0
    }
}
impl Ledger {
    pub fn buffer_fault(&self) -> Option<Fault> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .buffers
            .fault
    }
}
pub type Event = unsafe extern "C" fn(*mut c_void, u64, u32, u64, usize, usize, *mut u64) -> u32;
unsafe extern "C" {
    pub fn kp_avio_buffer_initial(
        size: usize,
        event: Event,
        owner: *mut c_void,
        generation: u64,
    ) -> *mut u8;
    pub fn kp_avio_buffer_initial_free(
        ptr: *mut u8,
        event: Event,
        owner: *mut c_void,
        generation: u64,
    );
    pub fn kp_avio_buffer_bind(
        s: *mut ffmpeg_sys_next::AVIOContext,
        event: Event,
        owner: *mut c_void,
        generation: u64,
    );
    pub fn kp_avio_buffer_release(s: *mut ffmpeg_sys_next::AVIOContext);
    #[cfg(test)]
    pub fn kp_avio_buffer_control(
        s: *mut ffmpeg_sys_next::AVIOContext,
        action: u32,
        size: i32,
    ) -> i32;
}
pub fn opaque(o: Owner) -> *mut c_void {
    (o.ledger as *const Ledger).cast_mut().cast()
}
pub unsafe extern "C" fn event(
    raw: *mut c_void,
    generation: u64,
    op: u32,
    id: u64,
    ptr: usize,
    size: usize,
    out: *mut u64,
) -> u32 {
    if raw.is_null() {
        return POISONED;
    }
    let ledger = unsafe { &*raw.cast::<Ledger>() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process(ledger, generation, op, id, ptr, size, out)
    })) {
        Ok(status) => status,
        Err(_) => {
            let mut c = ledger.0.lock().unwrap_or_else(|e| e.into_inner());
            c.faulted = true;
            c.buffers
                .fault
                .get_or_insert(Fault::new(POISONED, "AVIO buffer callback panic"));
            POISONED
        }
    }
}
fn process(l: &Ledger, g: u64, op: u32, id: u64, ptr: usize, size: usize, out: *mut u64) -> u32 {
    {
        let c = l.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.generation != g {
            return POISONED;
        }
    }
    if op == 7 {
        #[cfg(test)]
        {
            if HOOK_SIZE.with(|v| v.get() == 0 || v.get() == size) {
                BEFORE_RAW.with(|h| {
                    if let Some(h) = h.borrow_mut().take() {
                        h();
                    }
                });
            }
            if FAIL_SIZE.with(|v| {
                if v.get() == size {
                    v.set(0);
                    true
                } else {
                    false
                }
            }) {
                return LIMIT;
            }
        }
        return 0;
    }
    if op == 3 {
        // Original native free/realloc has returned; do not credit before hooks.
        #[cfg(test)]
        AFTER_FREE.with(|h| {
            if let Some(h) = h.borrow_mut().take() {
                h();
            }
        });
        #[cfg(feature = "backend-verification")]
        let refuse = crate::s1a_verification::after_buffer_free(g);
        #[cfg(not(feature = "backend-verification"))]
        let refuse = false;
        #[cfg(test)]
        let refuse = refuse | REFUSE_CREDIT.with(|v| v.replace(false));
        if refuse {
            let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = c
                .buffers
                .rows
                .iter_mut()
                .find(|r| r.id == id && r.state == 2)
            {
                r.state = 3;
            }
            c.buffers.counts.retirements += 1;
            c.faulted = true;
            c.buffers
                .fault
                .get_or_insert(Fault::new(POISONED, "AVIO buffer credit invariant"));
            return POISONED;
        }
    }
    let mut c = l.0.lock().unwrap_or_else(|e| e.into_inner());
    if op == 1 {
        if let Some(f) = c.buffers.fault {
            return f.status;
        }
        let bytes = size.max(1);
        if c.faulted
            || size > REQUEST_MAX
            || c.buffers.counts.count >= COUNT_MAX
            || c.buffers
                .counts
                .bytes
                .checked_add(bytes)
                .is_none_or(|n| n > GRANT)
            || out.is_null()
        {
            c.buffers
                .fault
                .get_or_insert(Fault::new(LIMIT, "AVIO buffer grant"));
            return LIMIT;
        }
        let Some(next) = c.buffers.next.checked_add(1) else {
            c.faulted = true;
            return POISONED;
        };
        let Some(at) = c.buffers.rows.iter().position(|r| r.state == 0) else {
            c.faulted = true;
            return POISONED;
        };
        c.buffers.next = next;
        c.buffers.rows[at] = Row {
            id: next,
            ptr: 0,
            bytes,
            state: 1,
        };
        let n = &mut c.buffers.counts;
        n.bytes += bytes;
        n.count += 1;
        n.pending += 1;
        n.peak_bytes = n.peak_bytes.max(n.bytes);
        n.peak_count = n.peak_count.max(n.count);
        unsafe {
            *out = next;
        }
        return 0;
    }
    if op == 5 {
        if let Some(r) = c
            .buffers
            .rows
            .iter()
            .filter(|r| r.ptr == ptr && r.state == 2)
            .max_by_key(|r| r.id)
        {
            if !out.is_null() {
                unsafe {
                    *out = r.id;
                }
                return 0;
            }
        }
        c.faulted = true;
        c.buffers
            .fault
            .get_or_insert(Fault::new(POISONED, "AVIO unknown original buffer"));
        return POISONED;
    }
    if op == 6 {
        if c.buffers.fault.is_none() {
            c.buffers
                .fault
                .get_or_insert(Fault::new(LIMIT, "AVIO native buffer allocation"));
        }
        return 0;
    }
    let Some(at) = c
        .buffers
        .rows
        .iter()
        .position(|r| r.id == id && r.state != 0)
    else {
        c.faulted = true;
        c.buffers
            .fault
            .get_or_insert(Fault::new(POISONED, "AVIO buffer original ticket"));
        return POISONED;
    };
    let row = c.buffers.rows[at];
    if op == 8 {
        c.buffers.rows[at].state = 4;
        c.buffers.counts.refused_commit_frees += 1;
        return 0;
    }
    if op == 2 {
        #[cfg(test)]
        let refuse = REFUSE_COMMIT.with(|v| v.replace(false));
        #[cfg(not(test))]
        let refuse = false;
        if refuse || c.faulted || row.state != 1 || ptr == 0 {
            c.faulted = true;
            c.buffers
                .fault
                .get_or_insert(Fault::new(POISONED, "AVIO buffer commit invariant"));
            return POISONED;
        }
        c.buffers.rows[at].ptr = ptr;
        c.buffers.rows[at].state = 2;
        c.buffers.counts.pending -= 1;
        c.buffers.counts.allocations += 1;
        return 0;
    }
    if (op == 3 && row.state == 2) || (op == 4 && row.state == 1) {
        c.buffers.counts.bytes -= row.bytes;
        c.buffers.counts.count -= 1;
        if op == 4 {
            c.buffers.counts.pending -= 1;
        } else {
            c.buffers.counts.retirements += 1;
        }
        c.buffers.rows[at] = Row::default();
        return 0;
    }
    c.faulted = true;
    c.buffers
        .fault
        .get_or_insert(Fault::new(POISONED, "AVIO buffer retirement invariant"));
    POISONED
}
#[cfg(test)]
std::thread_local! {
 pub static HOOK_SIZE:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
 pub static FAIL_SIZE:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_RAW:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}

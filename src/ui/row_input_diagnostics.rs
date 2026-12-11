//! GPL-3.0-only. Opt-in, one UI-owned fixed scalar ring; never action authority.
use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    rc::{Rc, Weak},
    time::Instant,
};
pub const CAPACITY: usize = 256;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Record {
    pub sequence: u64,
    pub milliseconds: u64,
    pub kind: u64,
    pub values: [u64; 5],
}
struct Ring {
    rows: [Record; CAPACITY],
    start: usize,
    len: usize,
    sequence: u64,
}
impl Default for Ring {
    fn default() -> Self {
        Self {
            rows: [Record::default(); CAPACITY],
            start: 0,
            len: 0,
            sequence: 0,
        }
    }
}
pub struct Trace {
    ring: RefCell<Ring>,
    origin: Instant,
    dropped: Cell<u64>,
    frozen: Cell<bool>,
    probe: RefCell<Option<Box<dyn Fn() -> [u64; 5]>>>,
    checkpoints: Cell<u64>,
    pub active_press: Cell<[u64; 2]>,
}
// Ring, Rc/probe/weak callback owners and feature-only scalar framing allowance.
const _: () = assert!(std::mem::size_of::<Trace>() + 4096 <= 65536);
impl Drop for Trace {
    fn drop(&mut self) {
        let _ = CURRENT.try_with(|slot| {
            let same = slot.borrow().as_ptr() == self as *const Self;
            if same {
                *slot.borrow_mut() = Weak::new();
            }
        });
    }
}
thread_local! { static CURRENT:RefCell<Weak<Trace>>=const {RefCell::new(Weak::new())}; }
impl Trace {
    pub fn new() -> Rc<Self> {
        let value = Rc::new(Self {
            ring: RefCell::new(Ring::default()),
            origin: Instant::now(),
            dropped: Cell::new(0),
            frozen: Cell::new(false),
            probe: RefCell::new(None),
            checkpoints: Cell::new(0),
            active_press: Cell::new([0; 2]),
        });
        CURRENT.with(|slot| *slot.borrow_mut() = Rc::downgrade(&value));
        value.record(1, [std::process::id() as u64, 1, 0, 0, 0]);
        value
    }
    pub fn from_environment() -> Option<Rc<Self>> {
        Self::from_switch(std::env::var_os("KOUPHONIC_ROW_INPUT_TRACE").as_deref())
    }
    fn from_switch(value: Option<&std::ffi::OsStr>) -> Option<Rc<Self>> {
        (value == Some(std::ffi::OsStr::new("1"))).then(Self::new)
    }
    pub fn set_probe(&self, probe: Box<dyn Fn() -> [u64; 5]>) {
        *self.probe.borrow_mut() = Some(probe);
    }
    pub fn context(&self) {
        if let Some(probe) = self.probe.borrow().as_ref() {
            self.record(12, probe());
        }
    }
    pub fn record(&self, kind: u64, values: [u64; 5]) {
        if self.frozen.get() {
            return;
        }
        let Ok(mut ring) = self.ring.try_borrow_mut() else {
            self.dropped.set(self.dropped.get().saturating_add(1));
            return;
        };
        let Some(next) = ring.sequence.checked_add(1) else {
            self.frozen.set(true);
            return;
        };
        ring.sequence = next;
        let record = Record {
            sequence: next,
            milliseconds: self.origin.elapsed().as_millis().min(u64::MAX as u128) as u64,
            kind,
            values,
        };
        let index = (ring.start + ring.len) % CAPACITY;
        ring.rows[index] = record;
        if ring.len == CAPACITY {
            ring.start = (ring.start + 1) % CAPACITY;
            self.dropped.set(self.dropped.get().saturating_add(1));
        } else {
            ring.len += 1;
        }
    }
    pub fn checkpoint(&self) {
        if self.frozen.get() {
            eprintln!("Kouphonic row-input checkpoint-unavailable v1");
            return;
        }
        let n = self.checkpoints.get().saturating_add(1);
        self.checkpoints.set(n);
        self.context();
        self.record(2, [n, 0, 0, 0, 0]);
        eprintln!(
            "Kouphonic row-input checkpoint v1 {} {}",
            std::process::id(),
            n
        );
    }
    pub fn write_once(&self, out: &mut impl Write) -> io::Result<()> {
        if self.frozen.replace(true) {
            return Ok(());
        }
        let ring = self.ring.borrow();
        writeln!(
            out,
            "Kouphonic row-input begin v1 {} {} {} {}",
            std::process::id(),
            ring.len,
            self.dropped.get(),
            self.checkpoints.get()
        )?;
        for n in 0..ring.len {
            let r = ring.rows[(ring.start + n) % CAPACITY];
            writeln!(
                out,
                "Kouphonic row-input v1 {} {} {} {} {} {} {} {}",
                r.sequence,
                r.milliseconds,
                r.kind,
                r.values[0],
                r.values[1],
                r.values[2],
                r.values[3],
                r.values[4]
            )?;
        }
        writeln!(out, "Kouphonic row-input end v1")
    }
    pub fn finish(&self) {
        self.context();
        self.record(99, [0; 5]);
        if self.write_once(&mut io::stderr().lock()).is_err() {
            eprintln!("Kouphonic row-input flush-failed v1");
        }
    }
    #[cfg(test)]
    pub fn records(&self) -> Vec<Record> {
        let r = self.ring.borrow();
        (0..r.len)
            .map(|n| r.rows[(r.start + n) % CAPACITY])
            .collect()
    }
}
#[track_caller]
pub fn retirement() {
    let caller = std::panic::Location::caller();
    // No caller path is retained or emitted. The map/line belongs to this exact image.
    CURRENT.with(|slot| {
        if let Some(trace) = slot.borrow().upgrade() {
            if trace.active_press.get() == [0; 2] {
                return;
            }
            let code = match caller.file().rsplit(['\\', '/']).next().unwrap_or("") {
                "table_binding.rs" => 1,
                "collections_fields.rs" => 2,
                "collections_binding.rs" => 3,
                _ => 4,
            };
            trace.record(30, [code, caller.line() as u64, 0, 0, 0]);
        }
    });
}
pub fn number(text: &str) -> u64 {
    text.parse().unwrap_or(0)
}
pub fn track(text: &str) -> u64 {
    text.strip_prefix("t:").map(number).unwrap_or(0)
}
pub fn ticket(text: &str) -> [u64; 2] {
    let Some((a, b)) = text.strip_prefix('p').and_then(|s| s.split_once(':')) else {
        return [0; 2];
    };
    [number(a), number(b)]
}
pub fn float(value: f32) -> u64 {
    value.to_bits() as u64
}
use super::{MainWindow, SongPress, table_binding::Binding};
use slint::{ComponentHandle, Model};
pub fn sample(b: &Binding, v: &MainWindow, p: Option<&SongPress>) {
    let Some(t) = &b.diagnostics else { return };
    t.context();
    let flags = u64::from(v.get_ready())
        | (u64::from(v.get_fields_available()) << 1)
        | (u64::from(v.get_sort_pending()) << 2)
        | (u64::from(v.get_collection_modal()) << 3)
        | (u64::from(v.get_collection_busy()) << 4)
        | (u64::from(v.get_closing()) << 5)
        | (u64::from(v.get_eq_visible()) << 6)
        | (u64::from(v.get_metadata_dialog_open()) << 7)
        | (u64::from(v.get_source_confirm_open()) << 8)
        | (u64::from(v.get_songs_visible()) << 9)
        | (u64::from(v.get_detail_available()) << 10);
    let size = v.window().size();
    t.record(
        13,
        [
            size.width as u64,
            size.height as u64,
            float(v.window().scale_factor()),
            flags,
            v.get_section() as u64,
        ],
    );
    if let Some(s) = b.live.get() {
        let parts = s.token.diagnostic_parts();
        t.record(
            14,
            [parts[0], parts[1], parts[2], parts[3], s.library_revision],
        );
        t.record(
            15,
            [
                s.content_revision(),
                number(v.get_table_display().strip_prefix("d:").unwrap_or("")),
                b.incarnation.get(),
                0,
                0,
            ],
        );
    }
    let clip = v.get_row_input_clip();
    t.record(
        16,
        [
            float(clip.x),
            float(clip.y),
            float(clip.width),
            float(clip.height),
            0,
        ],
    );
    let cell = v.get_song_cells().row_data(1).unwrap_or_default();
    t.record(
        17,
        [
            track(&cell.identity),
            u64::from(cell.ready),
            u64::from(cell.checked),
            v.get_song_cells().row_count() as u64,
            1,
        ],
    );
    if let Some(p) = p {
        t.record(
            10,
            [
                guard_mask(b, v, p),
                p.action as u64,
                track(&p.identity),
                p.index as u64,
                u64::from(p.valid),
            ],
        );
    }
}
/// Diagnostic explanation only. Original Binding::validate remains the authority.
pub fn guard_mask(b: &Binding, v: &MainWindow, p: &SongPress) -> u64 {
    let mut mask = u64::from(!p.valid);
    let mut bit = |n, fail| {
        if fail {
            mask |= 1u64 << n;
        }
    };
    bit(1, b.live.get().is_none());
    if let Some(s) = b.live.get() {
        bit(2, p.scope.as_str() != Binding::scope_key(s));
    }
    bit(3, p.scope != v.get_table_scope());
    bit(4, p.display != v.get_table_display());
    bit(5, !v.get_ready());
    bit(6, v.get_closing());
    bit(7, v.get_sort_pending());
    bit(8, v.get_collection_busy());
    bit(9, v.get_eq_visible());
    bit(10, v.get_metadata_dialog_open());
    bit(11, v.get_source_confirm_open());
    bit(12, !(v.get_songs_visible() || v.get_section() == 4));
    bit(13, v.get_section() == 4 && !v.get_detail_available());
    bit(
        14,
        matches!(p.action, 0 | 4 | 10) && b.actions.borrow().pending(),
    );
    bit(15, v.get_collection_modal());
    if (0..=3).contains(&p.action) {
        let row = b
            .visible
            .borrow()
            .iter()
            .find(|r| r.index as i32 == p.index && r.track.get() as u64 == track(&p.identity))
            .copied();
        bit(16, row.is_none());
        bit(
            17,
            p.action != 1 && row.is_some_and(|r| r.checked != Some(p.checked)),
        );
    }
    bit(18, !v.get_fields_available()); // outer table guard; not a new Binding guard
    mask
}
pub fn register(v: &MainWindow, b: &Rc<Binding>) {
    let Some(t) = b.diagnostics.as_ref() else {
        return;
    };
    v.set_row_input_diagnostics_enabled(true);
    let weak = Rc::downgrade(b);
    let view = v.as_weak();
    v.on_row_input_event(move |kind, p, x, y, l, top, w, h| {
        if let (Some(b), Some(v)) = (weak.upgrade(), view.upgrade()) {
            // Property cancellation can run during model publication. Keep it
            // local: do not resample owner/model RefCells from changed handlers.
            if matches!(kind, 1..=5 | 8) {
                sample(&b, &v, Some(&p));
            }
            if let Some(t) = &b.diagnostics {
                t.record(11, [kind as u64, float(x), float(y), float(l), float(top)]);
                t.record(
                    18,
                    [
                        float(w),
                        float(h),
                        p.action as u64,
                        track(&p.identity),
                        p.index as u64,
                    ],
                );
            }
        }
    });
    let weak = Rc::downgrade(b);
    let view = v.as_weak();
    v.on_row_input_checkpoint(move || {
        if let (Some(b), Some(v)) = (weak.upgrade(), view.upgrade()) {
            sample(&b, &v, None);
            v.invoke_row_input_target();
            if let Some(t) = &b.diagnostics {
                t.checkpoint();
            }
        }
    });
    let trace = Rc::downgrade(t);
    v.on_row_input_menu_event(move |kind, capture, flags, x, y, w, h| {
        if let Some(t) = trace.upgrade() {
            t.record(
                50,
                [
                    kind as u64,
                    number(capture.strip_prefix("m:").unwrap_or("")),
                    flags as u64,
                    0,
                    0,
                ],
            );
            t.record(51, [float(x), float(y), float(w), float(h), 0]);
        }
    });
}
pub fn refusal(r: &super::library_intent::table_actions::Refusal) -> u64 {
    use super::library_intent::table_actions::Refusal::*;
    match r {
        Busy => 1,
        NoScope => 2,
        NoMenu => 3,
        NotReady => 4,
        Stale => 5,
        NotDetail => 6,
        Exhausted => 7,
    }
}
pub fn capture(t: &Trace, kind: u64, c: kouphonic::worker::collections::selection::CaptureToken) {
    t.record(kind, c.diagnostic_parts());
}
pub fn request(t: &Trace, local: u64, r: &kouphonic::worker::collections::selection::Request) {
    use kouphonic::worker::collections::selection::{CaptureKind, Request::*};
    match r {
        OpenCapture { token, kind } => {
            let s = token.diagnostic_parts();
            t.record(
                40,
                [
                    local,
                    1,
                    match kind {
                        CaptureKind::SingleRow(id) => id.get() as u64,
                        _ => 0,
                    },
                    s[0],
                    s[1],
                ],
            );
        }
        BuildCapture(c) => {
            t.record(40, [local, 2, 0, 0, 0]);
            capture(t, 41, *c);
        }
        RetireCapture(c) => {
            t.record(40, [local, 3, 0, 0, 0]);
            capture(t, 41, *c);
        }
        _ => {}
    }
}
pub fn selection_reply(
    t: &Trace,
    local: u64,
    r: &kouphonic::worker::collections::selection::Response,
) {
    use kouphonic::worker::collections::selection::Response::*;
    match r {
        Capture(c) => {
            t.record(46, [local, 1, 0, 0, 0]);
            capture(t, 47, *c);
        }
        Progress(p) => {
            t.record(46, [local, 2, u64::from(p.complete), p.rows, 0]);
        }
        Done => t.record(46, [local, 3, 0, 0, 0]),
        _ => {}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_trace_fixed_bound_wrap_and_once_flush() {
        assert_eq!(std::mem::size_of::<Record>(), 64);
        assert!(std::mem::size_of::<Trace>() + 4096 <= 65536);
        let t = Trace::new();
        for n in 0..300 {
            t.record(3, [n; 5]);
        }
        let rows = t.records();
        assert_eq!(rows.len(), 256);
        assert!(rows.windows(2).all(|w| w[0].sequence + 1 == w[1].sequence));
        assert_eq!(t.dropped.get(), 45);
        let mut out = Vec::new();
        t.write_once(&mut out).unwrap();
        assert!(out.len() < 65536);
        let length = out.len();
        t.write_once(&mut out).unwrap();
        t.record(4, [9; 5]);
        assert_eq!(out.len(), length);
        assert_eq!(t.records(), rows);
    }
    #[test]
    fn row_trace_identifiers_reject_text_without_recording_it() {
        assert_eq!(track("private title"), 0);
        assert_eq!(ticket("C:/private/file"), [0; 2]);
        assert_eq!(ticket("p4:99"), [4, 99]);
    }
    #[test]
    fn row_trace_runtime_off_and_last_owner_release() {
        use std::ffi::OsStr;
        assert!(Trace::from_switch(None).is_none());
        assert!(Trace::from_switch(Some(OsStr::new("0"))).is_none());
        let trace = Trace::from_switch(Some(OsStr::new("1"))).unwrap();
        let weak = Rc::downgrade(&trace);
        drop(trace);
        assert!(weak.upgrade().is_none());
        CURRENT.with(|slot| assert!(Weak::ptr_eq(&*slot.borrow(), &Weak::new())));
    }
    #[test]
    fn row_trace_worst_scalar_dump_stays_below_64k() {
        let t = Trace::new();
        {
            let mut r = t.ring.borrow_mut();
            r.len = CAPACITY;
            r.sequence = u64::MAX;
            for n in 0..CAPACITY {
                r.rows[n] = Record {
                    sequence: u64::MAX - CAPACITY as u64 + n as u64,
                    milliseconds: u64::MAX,
                    kind: u64::MAX,
                    values: [u64::MAX; 5],
                };
            }
        }
        let mut out = Vec::new();
        t.write_once(&mut out).unwrap();
        println!(
            "row trace layout={} + 4096 envelope; worst output={}",
            std::mem::size_of::<Trace>(),
            out.len()
        );
        assert!(out.len() < 65536);
    }
}

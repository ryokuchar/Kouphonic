//! GPL-3.0-only. Single-original-owner trace; no native decision or streaming I/O.
use std::time::Instant;
const CAPACITY: usize = 32768;
struct Row {
    op: &'static str,
    begin_ns: u64,
    end_ns: u64,
    successful: bool,
    values: [u64; 20],
}
pub(super) struct NativeTrace {
    origin: Instant,
    rows: Vec<Row>,
    overflow: bool,
}
impl NativeTrace {
    pub(super) fn new(origin: Instant) -> Self {
        Self {
            origin,
            rows: Vec::with_capacity(CAPACITY),
            overflow: false,
        }
    }
    pub(super) fn push<const N: usize>(
        &mut self,
        op: &'static str,
        begin: Instant,
        end: Instant,
        successful: bool,
        values: [u64; N],
    ) {
        if self.rows.len() == CAPACITY || N > 20 {
            self.overflow = true;
            return;
        }
        let begin = u64::try_from(begin.saturating_duration_since(self.origin).as_nanos());
        let end = u64::try_from(end.saturating_duration_since(self.origin).as_nanos());
        let (Ok(begin_ns), Ok(end_ns)) = (begin, end) else {
            self.overflow = true;
            return;
        };
        let mut operands = [0; 20];
        operands[..N].copy_from_slice(&values);
        self.rows.push(Row {
            op,
            begin_ns,
            end_ns,
            successful,
            values: operands,
        });
    }
    pub(super) fn json(&self, output: usize) -> serde_json::Value {
        serde_json::json!({"schema":"eq-native-call-trace-v2","output_index":output,"capacity":CAPACITY,
            "origin":"per-Scenario monotonic Instant","overflow":self.overflow,
            "row_layout_bytes":std::mem::size_of::<Row>(),
            "requested_row_capacity_bytes":self.rows.capacity()*std::mem::size_of::<Row>(),
            "rows":self.rows.iter().map(|r|serde_json::json!({"op":r.op,"begin_ns":r.begin_ns,"end_ns":r.end_ns,
                "successful":r.successful,"values":r.values})).collect::<Vec<_>>()})
    }
}
#[test]
fn native_trace_overflow_retains_fixed_capacity_and_marks_incomplete() {
    let origin = Instant::now();
    let mut trace = NativeTrace::new(origin);
    let capacity = trace.rows.capacity();
    for _ in 0..CAPACITY + 1 {
        trace.push("bounded", origin, origin, true, [1]);
    }
    assert!(trace.overflow);
    assert_eq!(trace.rows.len(), CAPACITY);
    assert_eq!(trace.rows.capacity(), capacity);
}

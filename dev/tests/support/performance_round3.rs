//! Thread-local allocation counts and process observations for the matched probe.
use std::cell::Cell;
thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}
pub(crate) fn record(size: usize) {
    let _ = ENABLED.try_with(|enabled| {
        if enabled.get() {
            CALLS.with(|value| value.set(value.get() + 1));
            BYTES.with(|value| value.set(value.get() + size as u64));
        }
    });
}
/// Original render-owner diagnostic fences; no other thread's work is counted.
pub(crate) fn begin_interval() {
    CALLS.with(|v| v.set(0));
    BYTES.with(|v| v.set(0));
    ENABLED.with(|v| v.set(true));
}
pub(crate) fn end_interval() -> (u64, u64) {
    ENABLED.with(|v| v.set(false));
    (CALLS.with(Cell::get), BYTES.with(Cell::get))
}
pub(crate) fn allocations<T>(action: impl FnOnce() -> T) -> (T, u64, u64) {
    CALLS.with(|value| value.set(0));
    BYTES.with(|value| value.set(0));
    ENABLED.with(|value| value.set(true));
    let result = action();
    ENABLED.with(|value| value.set(false));
    (result, CALLS.with(Cell::get), BYTES.with(Cell::get))
}

pub(crate) fn observation() -> (serde_json::Value, u64) {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let mut times = [FILETIME::default(); 4];
    unsafe {
        assert_ne!(
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut memory as *mut _ as *mut _,
                memory.cb
            ),
            0
        );
        let [creation, exit, kernel, user] = &mut times;
        assert_ne!(
            GetProcessTimes(GetCurrentProcess(), creation, exit, kernel, user),
            0
        );
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (
        serde_json::json!({"private_bytes":memory.PrivateUsage,"working_set":memory.WorkingSetSize,"peak_working_set":memory.PeakWorkingSetSize,"peak_pagefile":memory.PeakPagefileUsage}),
        ticks(times[2]) + ticks(times[3]),
    )
}

pub(crate) fn cpu_calibration() -> serde_json::Value {
    let started = std::time::Instant::now();
    let (_, first) = observation();
    let mut last = first;
    let mut transitions = Vec::new();
    let mut work = 17u64;
    while started.elapsed().as_millis() < 500 {
        for _ in 0..1000 {
            work = std::hint::black_box(work.wrapping_mul(1664525).wrapping_add(1013904223));
        }
        let (_, current) = observation();
        if current > last {
            transitions.push(current - last);
            last = current;
        }
    }
    std::hint::black_box(work);
    serde_json::json!({"wall_ms":started.elapsed().as_secs_f64()*1000.0,"cpu_ticks":last-first,"transition_ticks":transitions,"unit":"100ns representation; effective precision inferred only from observed transitions","percentage_admission":"UNRESOLVED: polling/busy calibration does not establish numerator error bounds; no percentages admitted"})
}

// SPDX-License-Identifier: GPL-3.0-only
// Actual requested allocation of the single-stream BTreeMap in the pinned reader.
// Allocator bookkeeping/process RAM, codec buffers and other owners are separate.
use super::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Accounting {
    enabled: bool,
    wanted: usize,
    pointers: [usize; 1024],
    calls: usize,
    frees: usize,
    live: usize,
    peak: usize,
    bytes_live: usize,
    bytes_peak: usize,
    bytes_requested: usize,
    cancel_flag: usize,
    cancel_after: usize,
    fail_request: usize,
}
impl Accounting {
    const fn new(wanted: usize) -> Self {
        Self {
            enabled: true,
            wanted,
            pointers: [0; 1024],
            calls: 0,
            frees: 0,
            live: 0,
            peak: 0,
            bytes_live: 0,
            bytes_peak: 0,
            bytes_requested: 0,
            cancel_flag: 0,
            cancel_after: usize::MAX,
            fail_request: usize::MAX,
        }
    }
}
thread_local! {static ACCOUNTING:Cell<Accounting>=const{Cell::new(Accounting{enabled:false,..Accounting::new(0)})};}
struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ACCOUNTING
            .try_with(|s| {
                let s = s.get();
                s.enabled && s.wanted == usize::MAX && s.calls + 1 == s.fail_request
            })
            .unwrap_or(false)
        {
            return std::ptr::null_mut();
        }
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let _ = ACCOUNTING.try_with(|state| {
                let mut s = state.get();
                if s.enabled && (s.wanted == usize::MAX || layout.size() == s.wanted) {
                    if let Some(slot) = s.pointers.iter_mut().find(|p| **p == 0) {
                        *slot = p as usize;
                    }
                    s.calls += 1;
                    s.live += 1;
                    s.bytes_live += layout.size();
                    s.bytes_requested += layout.size();
                    s.bytes_peak = s.bytes_peak.max(s.bytes_live);
                    s.peak = s.peak.max(s.live);
                    if s.cancel_flag != 0 && s.calls >= s.cancel_after {
                        // Test owns the Arc until accounting is stopped.
                        unsafe { &*(s.cancel_flag as *const std::sync::atomic::AtomicBool) }
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    state.set(s);
                }
            });
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let _ = ACCOUNTING.try_with(|state| {
            let mut s = state.get();
            if s.enabled
                && (s.wanted == usize::MAX || layout.size() == s.wanted)
                && let Some(slot) = s.pointers.iter_mut().find(|at| **at == p as usize)
            {
                *slot = 0;
                s.frees += 1;
                s.live -= 1;
                s.bytes_live -= layout.size();
                state.set(s);
            }
        });
        unsafe { System.dealloc(p, layout) };
    }
}
fn stop() -> Accounting {
    ACCOUNTING.with(|s| {
        let r = s.get();
        s.set(Accounting {
            enabled: false,
            ..r
        });
        r
    })
}
#[test]
fn d40_actual_single_stream_map_backing_lifetime_is_not_one_inline_state_delta() {
    // Same K/V size/alignment as the actual old/new LogicalStream values.
    // The second cohort below measures the real pinned OggReader constructor.
    for (words, expected) in [(19, 1728), (21, 1904)] {
        ACCOUNTING.with(|s| s.set(Accounting::new(expected)));
        if words == 19 {
            let mut m = BTreeMap::new();
            m.insert(1u32, [0u64; 19]);
            assert_eq!(m.len(), 1);
            drop(m);
        } else {
            let mut m = BTreeMap::new();
            m.insert(1u32, [0u64; 21]);
            assert_eq!(m.len(), 1);
            drop(m);
        }
        let r = stop();
        assert_eq!((r.calls, r.frees, r.peak, r.live), (1, 1, 1, 0));
    }
    let probe = symphonia::default::get_probe();
    let mut cases = 0;
    for name in ["vorbis-short", "vorbis-stereo", "vorbis-8"] {
        let input = fixture(&format!("{name}-baseline"));
        let m =
            MediaSourceStream::new(Box::new(Unseekable(Cursor::new(input))), Default::default());
        ACCOUNTING.with(|s| s.set(Accounting::new(1904)));
        let f = probe
            .probe(
                &Hint::new(),
                m,
                FormatOptions::default(),
                Default::default(),
            )
            .unwrap();
        assert_eq!(f.tracks().len(), 1);
        let retained = ACCOUNTING.with(Cell::get);
        drop(f);
        let retired = stop();
        assert_eq!(
            (retained.calls, retained.frees, retained.live, retained.peak),
            (1, 0, 1, 1),
            "{name}"
        );
        assert_eq!(
            (retired.calls, retired.frees, retired.live),
            (1, 1, 0),
            "{name}"
        );
        cases += 1;
    }
    println!(
        "D40_MAP actual_OggReader_constructors={cases} one_retained_requested_node1904_each_original_drop_frees1=true equivalent_old_node1728_new1904_delta176_not16=true BTreeMap_control_bytes={} other_allocations_not_included=true",
        std::mem::size_of::<BTreeMap<u32, [u64; 21]>>()
    );
}

#[path = "decoder_vorbis_full_constructor_20261102.rs"]
mod full_constructor;
#[path = "decoder_vorbis_original_setup_20261102.rs"]
mod original_setup;
#[path = "decoder_vorbis_constructor_20261102.rs"]
mod vorbis_constructor;

fn vorbis_fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/tests/fixtures/decoder-regressions/vorbis")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn vorbis_fixture_pcm() -> Vec<f64> {
    let pcm = vorbis_fixture("baseline.f64");
    assert_eq!(pcm.len(), 32768 * 2 * 8);
    pcm.chunks_exact(8)
        .map(|sample| f64::from_le_bytes(sample.try_into().unwrap()))
        .collect()
}

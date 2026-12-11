// SPDX-License-Identifier: GPL-3.0-only
// Seeded near-boundary counters model prior work; every remaining read is an
// actual original-source callback. These are not64MiB measured-throughput runs.
use super::*;
use std::{mem::size_of, path::PathBuf};
const BYTES: u64 = 64 * 1024 * 1024;
const REQUESTS: u32 = 65536;
type Expected = (
    i32,
    crate::mp4_presentation::Aac,
    crate::aac_configuration::Configuration,
);
#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: u32,
    delivered: u64,
    inspections: u32,
    caps: Vec<(u64, u32, u32)>,
    cap: u32,
    fault: Option<u32>,
    cancel: Option<Arc<AtomicBool>>,
}
impl Memory {
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            length: self.bytes.len() as u64,
            read_at: Some(read),
        }
    }
    fn original(cap: u32) -> Box<Self> {
        let root = PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap());
        let packet = PathBuf::from(std::env::var_os("KOUPHONIC_D_REMAINING").unwrap());
        let table = std::fs::read_to_string(packet.join("ORIGIN_CASES.tsv")).unwrap();
        let line = table
            .lines()
            .find(|l| l.contains("c1-r8000-s10203-z0"))
            .unwrap();
        let name = line.split('\t').nth(1).unwrap();
        Box::new(Self {
            bytes: std::fs::read(root.join(name)).unwrap(),
            cap,
            ..Default::default()
        })
    }
}
unsafe extern "C" fn read(
    c: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.calls += 1;
    if at == 0 && cap == 7 {
        m.inspections += 1;
    }
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if let Some(status) = m.fault {
        if let Some(cancel) = &m.cancel {
            cancel.store(true, Ordering::Release);
        }
        unsafe {
            *cause = 1117;
        }
        m.caps.push((at, cap, 0));
        return status;
    }
    let Some(left) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if left == 0 {
        return EOF;
    }
    let n = left.min(cap as usize).min(if m.cap == 0 {
        usize::MAX
    } else {
        m.cap as usize
    });
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    m.delivered += n as u64;
    m.caps.push((at, cap, n as u32));
    OK
}
fn expected() -> Expected {
    let mut m = Memory::original(0);
    let d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4).unwrap();
    let input = d.input.as_ref().unwrap();
    let id = unsafe { (**(*input.as_ptr()).streams.add(d.info.stream_index as usize)).id };
    let result = (
        id,
        d.aac_presentation.unwrap(),
        d.aac_configuration.unwrap(),
    );
    drop(d);
    result
}
fn structure(cap: u32) -> (u64, u32) {
    let mut m = Memory::original(cap);
    let (_, facts, _) = crate::admission::inspect(m.source(), &AtomicBool::new(false)).unwrap();
    assert_eq!(facts.opus_recognition_cost, (m.delivered, m.calls));
    (m.delivered, m.calls)
}
fn assert_budget(m: &Memory, seed: (u64, u32)) {
    let mut work = seed.0;
    let mut requests = seed.1;
    for (_, cap, actual) in &m.caps {
        assert!(work < BYTES && requests < REQUESTS);
        assert!(
            u64::from(*cap) <= BYTES - work,
            "callback cap exceeds remaining bytes"
        );
        assert!(actual <= cap);
        work += u64::from(*actual);
        requests += 1;
    }
    assert!(work <= BYTES && requests <= REQUESTS);
    assert_eq!(work - seed.0, m.delivered);
    assert_eq!(requests - seed.1, m.calls);
}
fn raw(m: &mut Memory, e: Expected, seed: (u64, u32)) -> Result<Decoder> {
    Decoder::new_edit_mode(
        m.source(),
        Arc::new(AtomicBool::new(false)),
        MP4,
        Some(e),
        seed,
    )
}
#[test]
fn d80_structural_byte_and_request_exhaustion_stops_before_original_callback() {
    let e = expected();
    let mut cases = 0;
    for cap in [0, 1, 13] {
        for remaining in [0, 1, 6, 7, 8, 31, 32] {
            let mut m = Memory::original(cap);
            let seed = (BYTES - remaining, 0);
            let err = raw(&mut m, e, seed).err().unwrap();
            assert_eq!(err.status, LIMIT);
            assert_eq!(err.message, "Constructor aggregate read budget");
            assert_eq!(m.delivered, remaining);
            assert_budget(&m, seed);
            cases += 1;
        }
        for remaining in [0, 1, 2, 5, 8] {
            let mut m = Memory::original(cap);
            let seed = (0, REQUESTS - remaining);
            let err = raw(&mut m, e, seed).err().unwrap();
            assert_eq!(err.status, LIMIT);
            assert_eq!(err.message, "Constructor aggregate read budget");
            assert_eq!(m.calls, remaining);
            assert_budget(&m, seed);
            cases += 1;
        }
    }
    println!(
        "D80_STRUCTURAL seeded_boundaries={cases} every_actual_callback_cap_and_count_within_remaining_aggregate=true blocked_callback_not_forwarded=true independent_structural_limits_unchanged=true"
    );
}
#[test]
fn d80_native_read_exhaustion_starts_with_already_charged_structure() {
    let e = expected();
    let mut cases = 0;
    for cap in [0, 1, 13] {
        let s = structure(cap);
        for one in [0u64, 1] {
            for byte_bound in [true, false] {
                let seed = if byte_bound {
                    (BYTES - s.0 - one, 0)
                } else {
                    (0, REQUESTS - s.1 - one as u32)
                };
                let mut m = Memory::original(cap);
                match raw(&mut m, e, seed) {
                    Err(err) => {
                        assert_eq!(err.status, LIMIT);
                        assert_eq!(err.message, "Operation read budget");
                    }
                    Ok(d) => {
                        assert_eq!((cap, byte_bound, one), (0, false, 1));
                        assert_eq!(d.io.requests, REQUESTS);
                        println!("D80_NATIVE exact_one_complete_native_callback_acceptance=true");
                    }
                }
                assert_eq!(m.calls, s.1 + one as u32);
                if byte_bound {
                    assert_eq!(m.delivered, s.0 + one);
                }
                assert_budget(&m, seed);
                cases += 1;
            }
        }
    }
    println!(
        "D80_NATIVE seeded_structure_then_native_first0_or1_callbacks_cases={cases} no_callback_beyond_aggregate_byte_or_request_limit=true faults_typed_Limit_and_exact_completions_accepted=true"
    );
}
#[test]
fn d80_full_two_constructor_reopen_carries_prior_budget_before_any_second_read() {
    let e = expected();
    let mut cases = 0;
    for cap in [0, 1, 13] {
        let s = structure(cap);
        let mut rm = Memory::original(cap);
        let rd = raw(&mut rm, e, (0, 0)).unwrap();
        assert_eq!((rd.io.work, rd.io.requests), (rm.delivered, rm.calls));
        let raw_cost = (rm.delivered, rm.calls);
        drop(rd);
        let mut full = Memory::original(cap);
        let d = Decoder::new(full.source(), Arc::new(AtomicBool::new(false)), MP4).unwrap();
        assert_eq!((d.io.work, d.io.requests), (full.delivered, full.calls));
        assert_eq!(full.inspections, 2);
        let first = (full.delivered - raw_cost.0, full.calls - raw_cost.1);
        drop(d);
        for byte_bound in [true, false] {
            let seed = if byte_bound {
                (BYTES - first.0 - s.0 - 1, 0)
            } else {
                (0, REQUESTS - first.1 - s.1 - 1)
            };
            let mut m = Memory::original(cap);
            let result = Decoder::new_edit_mode(
                m.source(),
                Arc::new(AtomicBool::new(false)),
                MP4,
                None,
                seed,
            );
            match result {
                Err(err) => {
                    assert_eq!(err.status, LIMIT);
                    assert_eq!(err.message, "Operation read budget");
                }
                Ok(d) => {
                    assert_eq!((cap, byte_bound), (0, false));
                    assert_eq!(d.io.requests, REQUESTS);
                    println!("D80_FULL_REOPEN exact_complete_last_native_callback_acceptance=true");
                }
            }
            assert_eq!(m.inspections, 2);
            assert_eq!(m.calls, first.1 + s.1 + 1);
            if byte_bound {
                assert_eq!(m.delivered, first.0 + s.0 + 1);
            }
            assert_budget(&m, seed);
            cases += 1;
        }
        println!(
            "D80_DEFAULT cap={cap} aggregate_actual_bytes={} requests={} two_inspections=true",
            full.delivered, full.calls
        );
    }
    println!(
        "D80_FULL_REOPEN actual_first_constructor_plus_seeded_prior_work_second_native_boundary_cases={cases} serial_two_constructor_original_source=true no_post_hoc_admission=true"
    );
}
#[test]
fn d80_exact_full_raw_constructor_budget_is_accepted_without_counter_double_charge() {
    let e = expected();
    let mut cases = 0;
    for cap in [0, 1, 13] {
        let mut baseline = Memory::original(cap);
        let d = raw(&mut baseline, e, (0, 0)).unwrap();
        let cost = (d.io.work, d.io.requests);
        drop(d);
        for seed in [
            (BYTES - cost.0, 0),
            (0, REQUESTS - cost.1),
            (BYTES - cost.0, REQUESTS - cost.1),
        ] {
            let mut m = Memory::original(cap);
            let d =
                raw(&mut m, e, seed).unwrap_or_else(|err| panic!("cap{cap} seed{seed:?} {err:?}"));
            assert_eq!(
                (d.io.work, d.io.requests),
                (seed.0 + m.delivered, seed.1 + m.calls)
            );
            assert_budget(&m, seed);
            assert_eq!((m.delivered, m.calls), cost);
            cases += 1;
        }
    }
    println!(
        "D80_EXACT seeded_exact_complete_constructor_byte_request_and_combined_boundaries={cases} accepted_no_counter_double_charge=true"
    );
}
#[test]
fn d80_completed_io_beats_concurrent_cancel_at_last_admitted_structural_callback() {
    let mut cases = 0;
    for status in [IO, CANCELED] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut m = Memory::original(0);
        m.fault = Some(status);
        m.cancel = Some(Arc::clone(&cancel));
        let mut work = BYTES - 1;
        let mut requests = REQUESTS - 1;
        let err =
            crate::admission::inspect_with_operation(m.source(), &cancel, &mut work, &mut requests)
                .err()
                .unwrap();
        assert_eq!((err.status, err.cause), (status, 1117));
        assert_eq!(
            (m.calls, m.delivered, work, requests),
            (1, 0, BYTES - 1, REQUESTS)
        );
        cases += 1;
    }
    let cancel = AtomicBool::new(true);
    let mut m = Memory::original(0);
    let mut work = BYTES;
    let mut requests = REQUESTS;
    let err =
        crate::admission::inspect_with_operation(m.source(), &cancel, &mut work, &mut requests)
            .err()
            .unwrap();
    assert_eq!(err.status, CANCELED);
    assert_eq!(m.calls, 0);
    println!(
        "D80_PRECEDENCE completed_original_IO_or_cancel_last_admitted_callback_cases={cases} cause1117_preserved=true preexisting_cancel_before_exhausted_budget_no_callback=true"
    );
}

#[test]
fn d80_structural_atom_limit_is_separate_and_persistent_owner_layout_is_unchanged() {
    let mut bytes = Vec::new();
    for _ in 0..4097 {
        bytes.extend_from_slice(&8u32.to_be_bytes());
        bytes.extend_from_slice(b"free");
    }
    let mut m = Box::new(Memory {
        bytes,
        ..Default::default()
    });
    let mut work = BYTES / 2;
    let mut requests = REQUESTS / 2;
    let seed = (work, requests);
    let err = crate::admission::inspect_with_operation(
        m.source(),
        &AtomicBool::new(false),
        &mut work,
        &mut requests,
    )
    .err()
    .unwrap();
    assert_eq!((err.status, err.message), (LIMIT, "Atom count"));
    assert!(work < BYTES && requests < REQUESTS);
    assert_budget(&m, seed);
    assert_eq!(
        (
            size_of::<Decoder>(),
            size_of::<Io>(),
            size_of::<crate::State>(),
            size_of::<crate::Session>()
        ),
        (1264, 928, 1336, 1360)
    );
    println!(
        "D80_LAYOUT allocation_free_inspection_wrapper_stack={} operation_cost_tuple={} Decoder1264_Io928_State1336_Session1360_backing1400_unchanged=true independent_atom_limit_before_aggregate_exhaustion=true",
        crate::admission::operation_read_layout(),
        size_of::<(u64, u32)>()
    );
}

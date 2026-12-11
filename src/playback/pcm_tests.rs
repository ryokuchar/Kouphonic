use super::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

// Per-thread counters avoid allocations by unrelated parallel tests affecting
// the render observation. Exact cfg(test) Renderer refusal is separately armed;
// other requests forward unchanged and retain the existing counters.
thread_local! {
    static HEAP_EVENTS: Cell<(bool, u64, u64)> = const { Cell::new((false, 0, 0)) };
}
struct CountingAllocator;
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn heap_event(allocated: bool, freed: bool) {
    HEAP_EVENTS.with(|counter| {
        let (enabled, allocations, frees) = counter.get();
        if enabled {
            counter.set((
                enabled,
                allocations + u64::from(allocated),
                frees + u64::from(freed),
            ));
        }
    });
}

// SAFETY: GlobalAlloc permits NULL. The test-only exact owner request is
// refused before allocation; all other layouts/pointers forward to System.
// Counter/ledger callbacks allocate nothing, never dereference pointers and
// never unwind. Deallocation is recorded only after System returned.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        heap_event(true, false);
        #[cfg(windows)]
        crate::performance_support::record(layout.size());
        // SAFETY: Caller supplies the valid GlobalAlloc layout.
        #[cfg(windows)]
        if crate::owner_oom_support::refuse_alloc(layout) { return std::ptr::null_mut(); }
        let pointer = unsafe { System.alloc(layout) };
        #[cfg(windows)]
        crate::owner_oom_support::allocated(pointer, layout.size());
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        heap_event(false, true);
        // SAFETY: Caller supplies the allocated pointer and its layout.
        unsafe { System.dealloc(pointer, layout) }
        #[cfg(windows)]
        crate::owner_oom_support::freed(pointer);
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        heap_event(true, true);
        #[cfg(windows)]
        crate::performance_support::record(new_size);
        // SAFETY: Caller supplies the valid allocation and replacement size.
        let next = unsafe { System.realloc(pointer, layout, new_size) };
        #[cfg(windows)]
        if !next.is_null() {
            crate::owner_oom_support::freed(pointer);
            crate::owner_oom_support::allocated(next, new_size);
        }
        next
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        heap_event(true, false);
        #[cfg(windows)]
        crate::performance_support::record(layout.size());
        // SAFETY: Caller supplies the valid GlobalAlloc layout.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        #[cfg(windows)]
        crate::owner_oom_support::allocated(pointer, layout.size());
        pointer
    }
}

pub(super) fn no_heap_events<T>(operation: impl FnOnce() -> T) -> T {
    HEAP_EVENTS.with(|counter| counter.set((true, 0, 0)));
    let result = operation();
    let events = HEAP_EVENTS.with(|counter| {
        let events = counter.get();
        counter.set((false, 0, 0));
        events
    });
    assert_eq!((events.1, events.2), (0, 0), "heap allocations/frees");
    result
}

fn config() -> PcmConfig {
    PcmConfig {
        sample_rate: 48_000,
        channels: 2,
        block_frames: 4,
        lookahead_ms: 250,
        frame_cap: 12,
        byte_cap: 96,
    }
}

fn write(producer: &mut PcmProducer, generation: u64, frame: u64, frames: usize) {
    let result = producer.try_write::<()>(generation, frame, |output| {
        for (index, sample) in output[..frames * 2].iter_mut().enumerate() {
            *sample = (frame as usize * 2 + index) as f32 / 100.0;
        }
        Ok(frames)
    });
    assert_eq!(result, Ok(frames));
}

#[test]
fn bounds_cover_all_payload_and_ring_slots() {
    let (producer, consumer) = transport(config()).unwrap();
    let expected = PoolLimits {
        blocks: 3,
        block_frames: 4,
        channels: 2,
        capacity_frames: 12,
        pcm_bytes: 96,
        ring_slot_bytes: 6 * size_of::<Block>(),
    };
    assert_eq!(producer.limits(), expected);
    assert_eq!(consumer.limits(), expected);
    let mut limited = config();
    limited.frame_cap = usize::MAX;
    limited.byte_cap = MAX_PCM_BYTES;
    let (producer, _) = transport(limited).unwrap();
    assert_eq!(producer.limits().blocks, MAX_POOL_BLOCKS);
    assert!(producer.limits().capacity_frames <= 12_000);
    limited.block_frames = 256;
    limited.byte_cap = 2_000;
    assert!(matches!(
        transport(limited),
        Err(PcmConfigError::NoCompleteBlock)
    ));
    limited.byte_cap = 4_100;
    let (producer, _) = transport(limited).unwrap();
    assert_eq!(producer.limits().pcm_bytes, 4_096);
    assert_eq!(producer.limits().capacity_frames, 512);
    limited.block_frames = 512;
    limited.sample_rate = 1_000;
    assert!(matches!(
        transport(limited),
        Err(PcmConfigError::NoCompleteBlock)
    ));
}

#[test]
fn invalid_config_fails_before_allocating_pool() {
    for invalid in [
        PcmConfig {
            sample_rate: 0,
            ..config()
        },
        PcmConfig {
            channels: 0,
            ..config()
        },
        PcmConfig {
            channels: 9,
            ..config()
        },
        PcmConfig {
            block_frames: 0,
            ..config()
        },
        PcmConfig {
            lookahead_ms: 0,
            ..config()
        },
        PcmConfig {
            lookahead_ms: 501,
            ..config()
        },
        PcmConfig {
            frame_cap: 0,
            ..config()
        },
        PcmConfig {
            byte_cap: 0,
            ..config()
        },
        PcmConfig {
            byte_cap: MAX_PCM_BYTES + 1,
            ..config()
        },
    ] {
        assert!(no_heap_events(|| transport(invalid)).is_err());
    }
}

#[test]
fn empty_silences_without_advancing_position() {
    let (_, mut consumer) = transport(config()).unwrap();
    let mut output = [99.0; 8];
    let report = no_heap_events(|| consumer.render_into(&mut output, 1, 1.0));
    assert_eq!(output, [0.0; 8]);
    assert_eq!(report.content_frames, 0);
    assert_eq!(report.silent_frames, 4);
    assert_eq!(report.source_frame_end, None);
    assert!(consumer.is_empty());
    assert_eq!(consumer.consumed_frames(), 0);
}

#[test]
fn silent_stale_recycling_preserves_matching_partial_pcm_and_all_slots() {
    for blocks in [1, 2] {
        let cfg = PcmConfig {
            frame_cap: blocks * 4,
            byte_cap: blocks * 32,
            ..config()
        };
        let (mut producer, mut consumer) = transport(cfg).unwrap();
        write(&mut producer, 1, 0, 4);
        assert_eq!(no_heap_events(|| consumer.discard_stale(2)), 4);
        write(&mut producer, 2, 100, 4);
        assert_eq!(no_heap_events(|| consumer.discard_stale(2)), 0);
        assert!(!consumer.is_empty());
        let mut out = [0.0; 2];
        assert_eq!(
            no_heap_events(|| consumer.render_into(&mut out, 2, 1.0)).source_frame_end,
            Some(101)
        );
        for _ in 0..8 {
            assert_eq!(no_heap_events(|| consumer.discard_stale(2)), 0);
        }
        assert_eq!(consumer.consumed_frames(), 1);
        assert_eq!(no_heap_events(|| consumer.discard_stale(3)), 3);
        for index in 0..blocks {
            write(&mut producer, 3, index as u64 * 4, 4);
        }
        assert_eq!(
            producer.try_write::<()>(3, 100, |_| panic!("full fill")),
            Err(WriteError::Full)
        );
        assert_eq!(no_heap_events(|| consumer.discard_stale(4)), blocks * 4);
        assert!(consumer.is_empty());
    }
}

#[test]
fn full_never_calls_fill_and_partial_block_is_not_empty() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    for frame in [0, 4, 8] {
        write(&mut producer, 1, frame, 4);
    }
    assert_eq!(
        producer.try_write::<()>(1, 12, |_| panic!("full fill")),
        Err(WriteError::Full)
    );
    let mut output = [0.0; 2];
    let report = no_heap_events(|| consumer.render_into(&mut output, 1, 1.0));
    assert_eq!(report.content_frames, 1);
    assert_eq!(report.source_frame_end, Some(1));
    assert_eq!(
        producer.try_write::<()>(1, 12, |_| panic!("partial fill")),
        Err(WriteError::Full)
    );
    assert!(!consumer.is_empty());
    assert_eq!(consumer.discard_all(), 11);
    assert!(consumer.is_empty());
    for frame in [12, 16, 20] {
        write(&mut producer, 1, frame, 4);
    }
}

#[test]
fn partial_render_wrap_and_starvation_have_exact_accounting() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    for cycle in 0..200 {
        let start = cycle * 10;
        for offset in [0, 4] {
            write(&mut producer, 7, start + offset, 4);
        }
        write(&mut producer, 7, start + 8, 2);
        let mut short = [0.0; 6];
        let first = no_heap_events(|| consumer.render_into(&mut short, 7, 1.0));
        assert_eq!((first.content_frames, first.silent_frames), (3, 0));
        assert_eq!(first.source_frame_end, Some(start + 3));
        for (index, sample) in short.iter().enumerate() {
            assert_eq!(*sample, (start as usize * 2 + index) as f32 / 100.0);
        }
        let mut remainder = [0.0; 18];
        let last = no_heap_events(|| consumer.render_into(&mut remainder, 7, 1.0));
        assert_eq!((last.content_frames, last.silent_frames), (7, 2));
        assert_eq!(last.source_frame_end, Some(start + 10));
        assert_eq!(&remainder[14..], &[0.0; 4]);
        for (index, sample) in remainder[..14].iter().enumerate() {
            assert_eq!(*sample, ((start + 3) as usize * 2 + index) as f32 / 100.0);
        }
        assert_eq!(consumer.consumed_frames(), start + 10);
        assert!(consumer.is_empty());
    }
}

#[test]
fn generation_change_recycles_partial_and_queued_stale_without_free() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    write(&mut producer, 1, 0, 4);
    write(&mut producer, 1, 4, 4);
    let mut partial = [0.0; 2];
    consumer.render_into(&mut partial, 1, 1.0);
    write(&mut producer, 2, 100, 4);
    let mut output = [0.0; 12];
    let report = no_heap_events(|| consumer.render_into(&mut output, 2, 0.5));
    assert_eq!(
        (
            report.content_frames,
            report.silent_frames,
            report.discarded_frames
        ),
        (4, 2, 7)
    );
    assert_eq!(report.source_frame_end, Some(104));
    assert_eq!(consumer.consumed_frames(), 4);
    assert_eq!(consumer.source_frame_end(), Some(104));
    assert_eq!(&output[8..], &[0.0; 4]);
    for (index, sample) in output[..8].iter().enumerate() {
        assert_eq!(*sample, (200 + index) as f32 / 100.0 * 0.5);
    }
    assert!(consumer.is_empty());
    for frame in [104, 108, 112] {
        write(&mut producer, 2, frame, 4);
    }
    assert_eq!(no_heap_events(|| consumer.discard_all()), 12);
    assert!(consumer.is_empty());
}

#[test]
fn invalid_fill_retains_slot_and_recovery_does_not_lose_capacity() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    assert_eq!(
        producer.try_write(1, 0, |_| Err("decode")),
        Err(WriteError::Fill("decode"))
    );
    assert_eq!(
        producer.try_write::<()>(1, 0, |_| Ok(5)),
        Err(WriteError::InvalidFrames)
    );
    assert_eq!(
        producer.try_write::<()>(1, 0, |data| {
            data[0] = f32::NAN;
            Ok(1)
        }),
        Err(WriteError::NonFiniteSample)
    );
    assert_eq!(
        producer.try_write::<()>(1, u64::MAX, |_| Ok(1)),
        Err(WriteError::PositionOverflow)
    );
    assert_eq!(producer.try_write::<()>(1, 0, |_| Ok(0)), Ok(0));
    assert!(consumer.is_empty());
    for frame in [0, 4, 8] {
        write(&mut producer, 1, frame, 4);
    }
    assert_eq!(
        producer.try_write::<()>(1, 12, |_| panic!("full fill")),
        Err(WriteError::Full)
    );
    assert_eq!(no_heap_events(|| consumer.discard_all()), 12);
}

#[test]
fn gain_is_finite_clamped_and_local_to_samples() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    for (gain, expected) in [
        (f32::NAN, 0.0),
        (f32::INFINITY, 0.0),
        (-1.0, 0.0),
        (2.0, 0.5),
        (0.5, 0.25),
    ] {
        producer
            .try_write::<()>(1, 0, |data| {
                data.fill(0.5);
                Ok(4)
            })
            .unwrap();
        let mut output = [0.0; 8];
        let report = no_heap_events(|| consumer.render_into(&mut output, 1, gain));
        assert_eq!(output, [expected; 8]);
        assert_eq!(report.content_frames, 4);
        assert_eq!(report.silent_frames, 0);
    }
}

#[test]
fn nonaligned_output_is_silenced_without_consuming() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    write(&mut producer, 1, 0, 4);
    let mut output = [99.0; 3];
    let report = no_heap_events(|| consumer.render_into(&mut output, 1, 1.0));
    assert!(report.invalid_output);
    assert_eq!(output, [0.0; 3]);
    assert_eq!(report.content_frames, 0);
    assert_eq!(consumer.consumed_frames(), 0);
    assert!(!consumer.is_empty());
    assert_eq!(consumer.discard_all(), 4);
}

#[test]
fn two_threads_preserve_order_and_return_every_slot() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    let worker = std::thread::spawn(move || {
        for frame in 0..10_000_u64 {
            loop {
                match producer.try_write::<()>(4, frame, |data| {
                    data[0] = frame as f32;
                    data[1] = -(frame as f32);
                    Ok(1)
                }) {
                    Ok(1) => break,
                    Err(WriteError::Full) => std::thread::yield_now(),
                    outcome => panic!("unexpected producer outcome: {outcome:?}"),
                }
            }
        }
        producer
    });
    let mut frame = 0;
    let mut output = [0.0; 2];
    while frame < 10_000 {
        let report = no_heap_events(|| consumer.render_into(&mut output, 4, 1.0));
        if report.content_frames == 0 {
            assert_eq!(output, [0.0; 2]);
            std::thread::yield_now();
        } else {
            assert_eq!(output, [frame as f32, -(frame as f32)]);
            assert_eq!(report.source_frame_end, Some(frame + 1));
            frame += 1;
        }
    }
    let mut producer = worker.join().unwrap();
    assert!(consumer.is_empty());
    assert_eq!(consumer.consumed_frames(), 10_000);
    for position in [0, 4, 8] {
        write(&mut producer, 5, position, 4);
    }
    assert_eq!(no_heap_events(|| consumer.discard_all()), 12);
}

#[test]
fn producer_endpoint_dropped_still_does_not_free_on_consume() {
    let (mut producer, mut consumer) = transport(config()).unwrap();
    write(&mut producer, 1, 0, 4);
    drop(producer);
    let mut output = [0.0; 8];
    assert_eq!(
        no_heap_events(|| consumer.render_into(&mut output, 1, 1.0)).content_frames,
        4
    );
    assert!(consumer.is_empty());
}
#[path = "publication_pool_tests.rs"]
mod publication;

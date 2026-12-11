//! Original queue owner keeps its logical admission cap and reusable storage.
use super::*;
use crate::performance_support::allocations;
include!("startup_legacy_queue.rs");

#[test]
fn startup_retention_queue_allocates_only_when_intents_arrive_and_reuses_storage() {
    let (legacy, old_calls, old_bytes) = allocations(legacy_runtime);
    let (mut runtime, calls, bytes) = allocations(Runtime::default);
    println!("STARTUP_RETENTION queue_legacy calls={old_calls} requested_bytes={old_bytes}");
    assert!(old_bytes > bytes && old_calls > calls);
    assert_eq!(old_calls - calls, 1);
    assert_eq!(
        old_bytes - bytes,
        (ACTION_CAPACITY * std::mem::size_of::<(u64, QueueTicket, Intent)>()) as u64
    );
    drop(legacy);
    println!(
        "STARTUP_RETENTION queue_default calls={calls} requested_bytes={bytes} command_capacity={} command_slot_bytes={}",
        runtime.commands.capacity(),
        std::mem::size_of::<(u64, QueueTicket, Intent)>()
    );
    assert_eq!(runtime.commands.capacity(), 0);
    for _ in 0..ACTION_CAPACITY {
        runtime
            .commands
            .push_back((0, QueueTicket(0), Intent::Resume));
    }
    assert_eq!(runtime.commands.len(), ACTION_CAPACITY);
    let capacity = runtime.commands.capacity();
    runtime.commands.clear();
    let ((), calls, bytes) = allocations(|| {
        for _ in 0..ACTION_CAPACITY {
            runtime
                .commands
                .push_back((0, QueueTicket(0), Intent::Resume));
        }
    });
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(runtime.commands.capacity(), capacity);
}

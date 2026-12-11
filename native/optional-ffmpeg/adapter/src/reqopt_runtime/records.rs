// GPL-3.0-only. Prototype private ABI records only; no AV layouts or runtime API.
use std::{ffi::c_void, mem::{size_of,align_of}, sync::atomic::AtomicUsize};
pub type EventFn=Option<unsafe extern "C" fn(*mut c_void,*const Cap,*const Event,*mut Outcome)->u32>;
#[repr(C)]#[derive(Clone,Copy)]pub struct Cap{pub size:u32,pub version:u32,pub ledger:*mut c_void,pub event:EventFn,pub source_generation:u64,pub source_lease:u64,pub owner_nonce:u64,pub work_epoch:u64,pub constructor_serial:u64,pub domain:u32,pub work_kind:u32,pub key_tag:u32,pub value_tag:u32,pub flags:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Ref{pub dictionary_serial:u64,pub slot:u32,pub role:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Event{pub size:u32,pub version:u32,pub action:u32,pub row:u32,pub kind:u32,pub slot:u32,pub role:u32,pub flags:u32,pub allocation_serial:u64,pub dictionary_serial:u64,pub entry_serial:u64,pub pointer:usize,pub request:u64,pub operations:u64,pub byte_visits:u64,pub sequence:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Outcome{pub size:u32,pub version:u32,pub status:u32,pub message:u32,pub native_code:i32,pub primary_kind:u32,pub retirement_status:u32,pub reserved:u32,pub causal_serial:u64,pub sequence:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Root{pub allocation_serial:u64,pub dictionary_serial:u64,pub entry_serial:u64,pub pointer:usize,pub request:u64,pub constructor_serial:u64,pub state:u32,pub kind:u32,pub slot:u32,pub role:u32,pub temporary:u32,pub physical_dead:u32,pub event_sequence:u64,pub reserved:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Dict{pub serial:u64,pub entry_serial:u64,pub constructor_serial:u64,pub header:usize,pub slot:u32,pub role:u32,pub state:u32,pub root_mask:u32,pub transfer_sequence:u64,pub reserved:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Entry{pub serial:u64,pub dictionary_serial:u64,pub state:u32,pub slot:u32,pub sequence:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Fault{pub status:u32,pub message:u32,pub native_code:i32,pub kind:u32,pub cause:u64,pub sequence:u64,pub work_epoch:u64,pub constructor_serial:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct Work{pub epoch:u64,pub spent_ops:u64,pub spent_bytes:u64,pub actual_ops:u64,pub actual_bytes:u64,pub prepaid_ops:u64,pub prepaid_bytes:u64,pub cleanup_steps:u64,pub state:u32,pub constructors:u32,pub literal_calls:u32,pub native_depth:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct PageAnchor{pub root:Root,pub page_serial:u64,pub state:u32,pub registry_attached:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct HostAnchor{pub cap:Cap,pub work:Work,pub page:PageAnchor,pub roots:[Root;12],pub dictionaries:[Dict;3],pub entries:[Entry;3],pub faults:[Fault;3],pub next_allocation:u64,pub next_dictionary:u64,pub next_entry:u64,pub next_constructor:u64,pub event_sequence:u64,pub bytes:u64,pub temporary_bytes:u64,pub D:u32,pub E:u32,pub Tn:u32,pub R:u32,pub Rc:u32,pub state:u32,pub transaction:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Registry{pub cap:Cap,pub page:usize,pub dictionaries:[usize;3],pub dictionary_serials:[u64;3],pub states:[u32;3],pub state:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct PageCore{pub cap:Cap,pub roots:[Root;12],pub dictionaries:[Dict;3],pub entries:[Entry;3],pub faults:[Fault;3],pub page_serial:u64,pub event_sequence:u64,pub state:u32,pub active_slot:u32,pub phase:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct CleanupPlan{pub pointers:[usize;4],pub serials:[u64;4],pub verified:u32,pub dead:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct PageProjection{pub pointer:usize,pub request:u64,pub allocation_serial:u64,pub page_serial:u64,pub event_sequence:u64,pub state:u32,pub registry_attached:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct ControlProjection{pub event_sequence:u64,pub transaction:u32,pub owner_state:u32,pub constructors:u32,pub literal_calls:u32,pub actual_ops:u64,pub actual_bytes:u64,pub work_state:u32,pub native_depth:u32,pub cleanup_remaining:u64}
#[repr(C)]#[derive(Clone,Copy)]pub struct GroupStamp{pub roots:[Root;4],pub dictionary:Dict,pub entry:Entry,pub page:PageProjection,pub control:ControlProjection}
#[repr(C)]#[derive(Clone,Copy)]pub struct BoundaryStamp{pub page:PageAnchor,pub work:Work,pub faults:[Fault;3],pub next_allocation:u64,pub next_dictionary:u64,pub next_entry:u64,pub next_constructor:u64,pub event_sequence:u64,pub bytes:u64,pub temporary_bytes:u64,pub D:u32,pub E:u32,pub Tn:u32,pub R:u32,pub Rc:u32,pub state:u32,pub transaction:u32,pub reserved:u32,pub root_states:[u32;12],pub zero:[u8;88]}
#[repr(C)]#[derive(Clone,Copy)]pub union StampBody{pub group:GroupStamp,pub page:BoundaryStamp,pub work:BoundaryStamp,pub bytes:[u8;552]}
#[repr(C)]#[derive(Clone,Copy)]pub struct RelevantStamp{pub cap:Cap,pub body:StampBody}
#[repr(C)]#[derive(Clone,Copy)]pub struct PageJournal{pub cap:Cap,pub page:PageAnchor,pub detached_headers:[usize;3],pub dictionary_serials:[u64;3],pub registry_state:u32,pub phase:u32,pub physical_dead:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Scratch{pub saved_stamp:RelevantStamp,pub current_stamp:RelevantStamp,pub event:Event,pub outcome:Outcome,pub cleanup:CleanupPlan}
#[repr(C)]pub struct Exec{pub cap:Cap,pub local_ops:u64,pub local_bytes:u64,pub ops_cap:u64,pub bytes_cap:u64,pub block:u32,pub state:u32,pub scratch:Scratch,pub page_journal:PageJournal}
#[repr(C)]#[derive(Clone,Copy)]pub struct PageStorage{pub core:PageCore}
#[repr(C)]pub union Page{pub core:PageCore,pub storage:PageStorage,pub bytes:[u8;4096],pub align:u64}
#[repr(C)]pub struct OpenResult{pub size:u32,pub version:u32,pub entered:u32,pub format_consumed:u32,pub outcome:Outcome,pub returned:Ref}
#[repr(C)]pub struct RegistryLocked{pub lock:AtomicUsize,pub state:Registry}

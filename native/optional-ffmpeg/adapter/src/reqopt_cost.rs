// GPL-3.0-only. Source-level whole-record traffic attribution, not CPU/time.
#![allow(dead_code)]
use crate::{reqopt_payload::{Family,Reply,Request},reqopt_native::Snapshot,reqopt_authority,reqopt_work as w};
use std::mem::size_of;
// Each read or write of a byte counts once. No compiler elision is assumed.
// ko_rpc: two reply clears; expected/adopt meter+payload copies; complete
// meter+payload comparisons. Refused/unknown/proof branches are prefixes.
pub const NATIVE_RPC_FIXED:u64=2*size_of::<Reply>()as u64+6*(size_of::<Snapshot>()+size_of::<Family>())as u64;
// Source callback record occurrences, including by-value authority helpers,
// reply construction/return and derived row temporaries. 16 occurrences/type
// is a conservative cover of the enumerated explicit source statements only.
// This is NOT a bound for arbitrary compiler spills or transitive OS/parser work.
pub const SOURCE_RPC_RECORD_COVER:u64=16*(size_of::<Reply>()+size_of::<Family>()+size_of::<Snapshot>()+size_of::<reqopt_authority::Family>())as u64+2*size_of::<Request>()as u64+2*size_of::<reqopt_authority::Cap>()as u64;
// Bridge fixed-record subset: scope clear, Snapshot copy/compare, admission
// and resolver Cap comparisons, bridge copy. Scalar/range/root visits separate.
pub const CAP_SCOPE_FIXED:u64=384+4*size_of::<Snapshot>()as u64+4*size_of::<reqopt_authority::Cap>()as u64+32;
pub const RPC_RECORD_COVER:u64=NATIVE_RPC_FIXED+SOURCE_RPC_RECORD_COVER;
pub const RPC_CREDIT_CEILING:u64=w::CALLS[w::OWNED]+w::CALLS[w::CLEANUP];
// Each original admitted external/cleanup invocation can also end in one
// uncharged source-admission refusal; native quarantines before another RPC.
pub const RPC_TERMINAL_CEILING:u64=w::CALLS[w::EXTERNAL]+w::CALLS[w::CLEANUP];
pub const RPC_EPOCH_RECORD_COVER:u64=(RPC_CREDIT_CEILING+RPC_TERMINAL_CEILING)*RPC_RECORD_COVER;
// The surrounding control credit also pays non-RPC operations; unused credit
// capacity is not claimed as a proof for any unenumerated surrounding call.
const _:()=assert!(RPC_RECORD_COVER<w::BYTES);

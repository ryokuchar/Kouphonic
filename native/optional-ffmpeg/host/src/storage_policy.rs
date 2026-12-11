//! Known disjoint native statics and one shared requested-allocation ceiling.
//! Component grants are alternative views inside the shared ceiling, never
//! additional sums. Loader, other CRT/runtime storage and process RAM excluded.
use kouphonic_ffmpeg_abi as a;
pub const REQUESTED_LIMIT:usize=261_497_014;
pub const SHARED_STATIC:usize=1_310_920;
pub const TYPED_STATIC:usize=352;
pub const OWNER_STATIC:usize=111_184;
pub const LIFECYCLE_STATIC:usize=240;
pub const KNOWN_STATIC:usize=SHARED_STATIC+TYPED_STATIC+OWNER_STATIC+LIFECYCLE_STATIC;
pub fn validate(l:a::NativeRuntimeLimitsV1,t:a::NativeHeapV1,s:a::SharedHeapV1)->Result<(),String>{
 if l.adapter_static_bytes!=OWNER_STATIC as u64||l.lifecycle_static_bytes!=LIFECYCLE_STATIC as u64
  ||t.static_bytes!=TYPED_STATIC as u64||s.static_bytes!=SHARED_STATIC as u64||s.limit_bytes!=REQUESTED_LIMIT as u64
  ||s.c_bytes.checked_add(s.rust_bytes).and_then(|n|n.checked_add(s.opus_bytes))!=s.live_bytes.checked_add(s.pending_bytes){return Err("Known native storage policy/layout differs".into());}Ok(())
}
#[cfg(all(windows,feature="application-lifecycle"))]
pub fn accounting()->serde_json::Value{
 if !crate::lifecycle::available(){return serde_json::Value::Null;}
 let observed=crate::lifecycle::shared_heap().ok().map(|s|serde_json::json!({
  "live_requested_bytes":s.live_bytes,"pending_requested_bytes":s.pending_bytes,"peak_reserved_bytes":s.peak_reserved,
  "C_reserved_bytes":s.c_bytes,"typed_Rust_reserved_bytes":s.rust_bytes,"bound_Opus_reserved_bytes":s.opus_bytes,
  "commits":s.commits,"credits":s.credits,"refusals":s.refusals,"flags":s.flags,
  "meaning":"Momentary aggregate observation; pending included in group totals; not a source retirement or whole-memory receipt"
 }));
 serde_json::json!({"shared_requested_ceiling_bytes":REQUESTED_LIMIT,"known_native_static_bytes_once":KNOWN_STATIC,
  "disjoint_static_parts":{"adapter_original_OWNER":OWNER_STATIC,"original_lifecycle":LIFECYCLE_STATIC,"typed_registry":TYPED_STATIC,"C_registry_and_adapter_bridge":SHARED_STATIC},
  "component_grants_are_inside_shared_ceiling_not_additive":true,"observed":observed,
  "libopus_heap_route":"Configured libopus alloc/realloc/free wrappers use the guarded C allocation family, including its outer state. C_reserved_bytes includes these bytes once; bound_Opus_reserved_bytes is the retained legacy external group, not an additional state charge. Callback component/ownership tickets remain separate views.",
  "unjoined":"Other native/CRT globals and allocation, loader/image mappings, implicit host/runtime allocation, TLS/stacks, allocator overhead, OS/driver and process RAM",
  "complete_native_or_process_bound":false})
}

#[cfg(not(all(windows,feature="application-lifecycle")))]
pub fn accounting()->serde_json::Value{serde_json::Value::Null}

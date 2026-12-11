/* GPL-3.0-only. C17 carrier/prototype check; no DLL load or source work. */
#include "../../../native/optional-ffmpeg/abi/kouphonic_ffmpeg.h"
_Static_assert(offsetof(kp_native_runtime_limits_v1, adapter_static_bytes)==8,"static offset");
_Static_assert(offsetof(kp_native_runtime_limits_v1, metadata_items)==56,"count offset");
_Static_assert(offsetof(kp_native_runtime_limits_v1, flags)==68,"partial flag offset");
_Static_assert(sizeof(kp_native_heap_v1)==136,"heap snapshot size");
_Static_assert(offsetof(kp_native_heap_v1, live_count)==112,"heap counts offset");
uint32_t kp_limits_prototype_check(kp_get_runtime_limits_v1 query,kp_native_runtime_limits_v1 *out) {
    return query(1,sizeof(*out),out);
}
uint32_t kp_heap_prototype_check(kp_get_native_heap_v1 query,kp_set_metadata_budget_v1 budget,kp_native_heap_v1 *out) {
    uint32_t result=query(1,sizeof(*out),out);
    return result ? result : budget(1,895128,0);
}

_Static_assert(sizeof(KpSharedHeapV1)==144,"shared heap snapshot size");
_Static_assert(offsetof(KpSharedHeapV1, live_count)==120,"shared heap counts offset");

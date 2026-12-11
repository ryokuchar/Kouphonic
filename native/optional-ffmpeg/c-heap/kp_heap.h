/* SPDX-License-Identifier: LGPL-2.1-or-later */
#ifndef KP_HEAP_H
#define KP_HEAP_H
#include <stdint.h>
#include <stddef.h>
/* Existing selected-LC phase envelope + AVIO/packet/metadata envelopes.
 * This is an enforced requested-storage policy, not a whole-process RAM claim. */
#define KP_C_BUDGET (UINT64_C(209719254)+3*UINT64_C(8388608)+2*UINT64_C(4194304)+3*UINT64_C(4194304))
#define KP_SHARED_BUDGET (KP_C_BUDGET+UINT64_C(929784)+UINT64_C(4710632))
#define KP_HEAP_ROWS 32768u
typedef struct KPHeapStats {
 uint32_t size,version;
 uint64_t limit_bytes,live_bytes,pending_bytes,peak_reserved,c_bytes,rust_bytes,opus_bytes;
 uint64_t commits,credits,refusals,last_refused_bytes,last_refused_source,active_task,static_bytes;
 uint32_t live_count,pending_count,row_limit,flags,last_refused_group,reserved;
} KPHeapStats;
_Static_assert(sizeof(KPHeapStats)==144,"shared heap scalar ABI");
unsigned kp_heap_stats_v1(unsigned,unsigned,KPHeapStats*);
unsigned kp_heap_external_reserve_v1(unsigned,uint64_t,uint64_t,uint64_t*);
unsigned kp_heap_external_commit_v1(uint64_t,uint64_t,uintptr_t);
unsigned kp_heap_external_cancel_v1(uint64_t,uint64_t);
unsigned kp_heap_external_credit_v1(uint64_t,uint64_t,uintptr_t);
unsigned kp_heap_task_begin_v1(uint64_t,uint64_t);
unsigned kp_heap_task_end_v1(uint64_t);
#endif

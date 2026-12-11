/* GPL-3.0-only. Standalone disabled primitive; no ordinary dispatch. */
#ifndef KP_PAGE_PRIMITIVE_H
#define KP_PAGE_PRIMITIVE_H
#include "kp_reqopt_v1.h"
enum { PP_OK=0, PP_LIMIT=1, PP_POISONED=2, PP_CALLBACK=3, PP_BUSY=4 };
enum { PP_BORROW=1, PP_READBACK=2, PP_END=3, PP_ADVANCE=4, PP_CLEANUP=1 };
enum { PP_NONE=0, PP_EMPTY=1, PP_ALLOCATED=2, PP_LIVE=3,
 PP_DEAD=4, PP_QUARANTINE=5, PP_PENDING_DEBT=6, PP_RETIRED=7 };
typedef struct PPSnapshot {
 uint32_t size,version,phase,block;
 KPRoCapV1 cap;KPRoPageAnchorV1 page;KPRoWorkV1 work;
 uint64_t revision,borrow_serial,remaining_ops,remaining_bytes;
 uint32_t borrow_active,pinned,retirement_fault,reserved;
} PPSnapshot;
typedef struct PPRequest {
 uint32_t size,version,action,flags;
 uint64_t revision,borrow_serial,debit_ops,debit_bytes;
 KPRoPageAnchorV1 expected_page;uint32_t block,reserved;
} PPRequest;
typedef uint32_t (*PPSnapshotFn)(void *,const KPRoCapV1 *,const PPRequest *,PPSnapshot *);
typedef struct PPBridge {void *context;PPSnapshotFn snapshot;} PPBridge;
typedef struct PPRegistry {
 PPSnapshot current;KPRoPageJournalV1 original;PPBridge bridge;
 uint64_t free_count,cleanup_remaining,last_frame;
 uint32_t busy,attached,physical_dead,quarantined,used,reserved;
} PPRegistry;
typedef struct PPStats {
 uint64_t original_pointer,free_count,cleanup_remaining,last_frame;
 uint32_t busy,physical_dead,quarantined,used;
} PPStats;
/* Valid aligned caller-owned records are required. No arbitrary pointers. */
uint32_t pp_init(PPRegistry *,const PPSnapshot *,PPBridge);
uint32_t pp_bootstrap(PPRegistry *,const PPSnapshot *,KPRoOutcomeV1 *);
uint32_t pp_finish(PPRegistry *,const PPSnapshot *,KPRoOutcomeV1 *);
uint32_t pp_readback(const PPRegistry *,const KPRoCapV1 *,PPSnapshot *,PPStats *);
uint32_t pp_lookup(const PPRegistry *,const KPRoCapV1 *,uintptr_t);
/* Diagnostic-only stack scrub and compiled layout report. */
uint32_t pp_scrub_stack(uintptr_t,uint64_t *);
void pp_layout(uint64_t *,uint32_t);
#endif

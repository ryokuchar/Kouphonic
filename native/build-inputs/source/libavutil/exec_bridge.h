/* GPL-3.0-only. Disabled diagnostic cross-DLL ABI; no production dispatch. */
#ifndef KP_EXEC_BRIDGE_V1_H
#define KP_EXEC_BRIDGE_V1_H
#include "page.h"
#if defined(KPX_UTIL_BUILD)
#define KPX_UTIL __declspec(dllexport)
#else
#define KPX_UTIL __declspec(dllimport)
#endif
#if defined(KPX_FORMAT_BUILD)
#define KPX_FORMAT __declspec(dllexport)
#else
#define KPX_FORMAT __declspec(dllimport)
#endif
enum { KPX_UNBOUND=0,KPX_IDLE=1,KPX_CLAIMED=2,KPX_ATTACHING=3,KPX_ACTIVE=4,
 KPX_LEAF=5,KPX_ENDING=6,KPX_CALL=7,KPX_CLOSED=8,KPX_ADVANCING=9 };
typedef struct KPXClaimV1 {
 uint32_t size,version;uint64_t owner_serial,scope_serial;
 uint32_t thread_id,reserved;KPRoCapV1 cap;
} KPXClaimV1;
typedef struct KPXTicketV1 {
 KPXClaimV1 claim;uintptr_t frame;uint64_t borrow_serial;uint32_t state,reserved;
} KPXTicketV1;
typedef struct KPXReportV1 {
 uint32_t size,version,status,end_status;
 uint64_t owner_serial,scope_serial,caller_frame,utility_frame,borrow_serial,remaining_ops,remaining_bytes;
 uint32_t found,leaf_calls,ticket_valid,reserved;
} KPXReportV1;
typedef struct KPXDiagV1 {
 uint32_t size,version,state,thread_id;
 uint64_t owner_serial,scope_serial,frame,frames_created,borrow_serial;
 uint32_t leaf_used,local_fault;
} KPXDiagV1;
/* owner is zeroed, aligned caller-owned storage of the exact queried size.
 * All records/pointers are valid for the synchronous private call; no unsafe
 * pointer validation or concurrent source destruction is implied. */
KPX_UTIL uint32_t kpx_util_layout_v1(uint64_t *,uint32_t);
KPX_UTIL uint32_t kpx_util_init_v1(void *,uint64_t,const PPSnapshot *,PPBridge);
KPX_UTIL uint32_t kpx_util_bootstrap_v1(void *,const PPSnapshot *,KPRoOutcomeV1 *);
KPX_UTIL uint32_t kpx_util_finish_v1(void *,const PPSnapshot *,KPRoOutcomeV1 *);
KPX_UTIL uint32_t kpx_util_readback_v1(void *,const KPRoCapV1 *,PPSnapshot *,PPStats *);
KPX_UTIL uint32_t kpx_util_advance_v1(void *,const PPSnapshot *,uint32_t,PPSnapshot *);
KPX_UTIL uint32_t kpx_util_retire_v1(void *,const KPRoCapV1 *);
KPX_UTIL uint32_t kpx_util_claim_v1(void *,const PPSnapshot *,KPXClaimV1 *);
KPX_UTIL uint32_t kpx_util_cancel_claim_v1(void *,const KPXClaimV1 *);
KPX_UTIL uint32_t kpx_util_attach_v1(void *,const KPXClaimV1 *,KPRoExecV1 *,KPXTicketV1 *);
KPX_UTIL uint32_t kpx_util_lookup_v1(void *,const KPXTicketV1 *,KPRoExecV1 *,uintptr_t,KPXReportV1 *);
KPX_UTIL uint32_t kpx_util_end_v1(void *,const KPXTicketV1 *,KPRoExecV1 *);
/* Diag reads only protected lease metadata. callback_stats additionally reads
 * the paused serial core only from its original thread during a native call. */
KPX_UTIL uint32_t kpx_util_diag_v1(void *,const KPRoCapV1 *,KPXDiagV1 *);
KPX_UTIL uint32_t kpx_util_callback_stats_v1(void *,const KPRoCapV1 *,PPStats *);
KPX_FORMAT uint32_t kpx_format_probe_v1(void *,const PPSnapshot *,uintptr_t,KPXReportV1 *);
#if defined(KPX_TEST_CONTROLS)
/* Diagnostic scheduling only; hook cannot authorize or retire a native scope. */
typedef struct KPXTestHookV1 {uint32_t size,version;void *context;void (*phase)(void *,uint32_t);} KPXTestHookV1;
KPX_FORMAT uint32_t kpx_format_test_probe_v1(void *,const PPSnapshot *,uintptr_t,const KPXTestHookV1 *,KPXReportV1 *);
#endif
#endif

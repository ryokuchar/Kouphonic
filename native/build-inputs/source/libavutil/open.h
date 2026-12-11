/* GPL-3.0-only. Original synchronous open control frame; no borrowed Exec. */
#ifndef KP_OWNED_OPEN_H
#define KP_OWNED_OPEN_H
#include "exec_bridge.h"
#include "owned.h"
typedef struct KOOpenTicket {uint32_t size,version;uint64_t owner_serial,serial;uintptr_t parent,frame;uint32_t thread,reserved;KPRoCapV1 cap;} KOOpenTicket;
typedef struct KOStepReply {uint32_t size,version,status;int32_t native_code;uint32_t flags,reserved;} KOStepReply;
typedef uint32_t (*KOStep)(void *,const KPRoCapV1 *,uint32_t,uintptr_t,uintptr_t,uintptr_t,KOStepReply *);
_Static_assert(sizeof(KOOpenTicket)==136,"open own ticket");
_Static_assert(sizeof(KOStepReply)==24,"step own reply");
KPX_UTIL uint32_t kpx_util_open_authorize_v1(void *,const PPSnapshot *,uintptr_t,KOStep,KOOpenTicket *);
KPX_UTIL uint32_t kpx_util_open_enter_v1(void *,KOOpenTicket *,uintptr_t);
KPX_UTIL uint32_t kpx_util_open_stage_v1(void *,const KOOpenTicket *,uint32_t,uintptr_t,uintptr_t,KOStepReply *);
KPX_UTIL uint32_t kpx_util_open_end_v1(void *,const KOOpenTicket *);
KPX_UTIL uint32_t kpx_util_open_cancel_v1(void *,const KOOpenTicket *);
KPX_UTIL uint32_t kpx_util_open_stats_v1(void *,const KPRoCapV1 *,uint32_t,uintptr_t,uint64_t *,uint32_t);
#endif

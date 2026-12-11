/* GPL-3.0-only. Closed dormant literal dictionary lifecycle, own wire records. */
#ifndef KP_OWNED_PAYLOAD_H
#define KP_OWNED_PAYLOAD_H
#include "page.h"
typedef struct KOState {
 KPRoCapV1 cap;KPRoRootV1 roots[12];KPRoDictV1 dictionaries[3];
 uint64_t sequence,bytes,peak,allocations,frees;
 uint32_t groups,created,enabled,fault;
} KOState;
typedef struct KORequest {
 uint32_t size,version,action,slot,row,flags;KPRoRefV1 input;
 uintptr_t pointer;uint64_t sequence,request;uint32_t kind,role;
} KORequest;
typedef struct KOReply {PPSnapshot meter;KOState payload;KPRoOutcomeV1 outcome;} KOReply;
typedef uint32_t (*KOCallback)(void *,const KPRoCapV1 *,const KORequest *,uint32_t,KOReply *);
typedef struct KOBridge {void *context;KOCallback callback;} KOBridge;
_Static_assert(sizeof(KOState)==1392,"own full payload state");
_Static_assert(sizeof(KORequest)==72,"own request");
_Static_assert(sizeof(KOReply)==1776,"own full reply");
void kp_owned_dict_sizes_v1(uint64_t *);
int kp_owned_dict_pack_v1(uintptr_t,uintptr_t,uintptr_t,uintptr_t,uint32_t);
KPX_UTIL uint32_t kpx_util_owned_inspect_v1(void *,const PPSnapshot *,uint64_t *,uint32_t);
KPX_UTIL uint32_t kpx_util_owned_sizes_v1(uint64_t *,uint32_t);
KPX_UTIL uint32_t kpx_util_owned_v1(void *,const PPSnapshot *,KOBridge,uint32_t,uint32_t,uint32_t,KPRoRefV1,KPRoRefV1 *,KPRoOutcomeV1 *);
#endif

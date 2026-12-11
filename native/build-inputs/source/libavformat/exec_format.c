/* GPL-3.0-only. Caller DLL owns one Exec after an atomic utility claim. */
#define KPX_FORMAT_BUILD
#include "libavutil/exec_bridge.h"
#include <string.h>
#if defined(KPX_TEST_CONTROLS)
_Static_assert(sizeof(KPXTestHookV1)==24,"test hook x64 layout");
static void schedule(const KPXTestHookV1 *h,uint32_t phase){if(h&&h->phase)h->phase(h->context,phase);}
#else
typedef void KPXTestHookV1;
static void schedule(const KPXTestHookV1 *h,uint32_t phase){(void)h;(void)phase;}
#endif
__declspec(noinline) static uint32_t owned_probe(void *owner,const KPXClaimV1 *claim,uintptr_t query,const KPXTestHookV1 *hook,KPXReportV1 *out) {
 KPRoExecV1 frame;KPXTicketV1 ticket;uint32_t code,end;
 memset(&ticket,0,sizeof(ticket));
 out->caller_frame=(uintptr_t)&frame;
 schedule(hook,1);
 code=kpx_util_attach_v1(owner,claim,&frame,&ticket);
 if(code){out->end_status=kpx_util_cancel_claim_v1(owner,claim);out->status=code;return code;}
 code=kpx_util_lookup_v1(owner,&ticket,&frame,query,out);
 out->caller_frame=(uintptr_t)&frame;
 schedule(hook,2);
 end=kpx_util_end_v1(owner,&ticket,&frame);out->end_status=end;
 if(!code)code=end;out->status=code;return code;
}
uint32_t kpx_format_probe_v1(void *owner,const PPSnapshot *snapshot,uintptr_t query,KPXReportV1 *out) {
 KPXClaimV1 claim;uint32_t code;
 if(!owner||!snapshot||!out)return PP_POISONED;
 memset(&claim,0,sizeof(claim));memset(out,0,sizeof(*out));out->size=sizeof(*out);out->version=1;
 code=kpx_util_claim_v1(owner,snapshot,&claim);
 if(code){out->status=code;return code;}
 return owned_probe(owner,&claim,query,NULL,out);
}

#if defined(KPX_TEST_CONTROLS)
uint32_t kpx_format_test_probe_v1(void *owner,const PPSnapshot *snapshot,uintptr_t query,const KPXTestHookV1 *hook,KPXReportV1 *out) {
 KPXClaimV1 claim;uint32_t code;
 if(!owner||!snapshot||!out||!hook||hook->size!=sizeof(*hook)||hook->version!=1||!hook->phase)return PP_POISONED;
 memset(&claim,0,sizeof(claim));memset(out,0,sizeof(*out));out->size=sizeof(*out);out->version=1;
 code=kpx_util_claim_v1(owner,snapshot,&claim);
 if(code){out->status=code;return code;}
 return owned_probe(owner,&claim,query,hook,out);
}
#endif

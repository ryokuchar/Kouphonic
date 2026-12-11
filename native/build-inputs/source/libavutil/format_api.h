/* GPL-3.0-only. Module-validated own descriptor and synchronous private entries. */
#ifndef KP_FORMAT_API_H
#define KP_FORMAT_API_H
#include "open.h"
#include "opt.h"
#include "libavformat/kp_format_url.h"
typedef struct KPFormatDescriptor {uint32_t size,version,kind,count;uintptr_t format,private_data;const AVClass *klass;const AVOption *options;int *cell;uint64_t private_bytes;} KPFormatDescriptor;
typedef struct KPFormatApplyReply {KPRoOutcomeV1 outcome;uint64_t evidence[4];} KPFormatApplyReply;
typedef struct KPFormatOpenAuth {KOStep step;KPFormatUrlOwnerV1 url;uint64_t serial;uintptr_t avio;} KPFormatOpenAuth;
_Static_assert(sizeof(KPFormatDescriptor)==64,"own validated descriptor");
_Static_assert(sizeof(KPFormatApplyReply)==80,"own apply reply");
_Static_assert(sizeof(KPFormatOpenAuth)==80,"full original URL authorization");
KPX_UTIL uint32_t kpx_util_format_outputs_v1(void *,const PPSnapshot *,const void *,size_t,const void *,size_t,const void *,size_t);
KPX_UTIL uint32_t kpx_util_format_prepare_v1(void *,const PPSnapshot *,uint32_t,uintptr_t,uintptr_t,KPRoRefV1 *,KPFormatApplyReply *,PPSnapshot *);
KPX_UTIL uint32_t kpx_util_format_abort_v1(void *,const PPSnapshot *,uint32_t);
KPX_UTIL uint32_t kpx_util_format_apply_v1(void *,const PPSnapshot *,KOBridge,const KPFormatDescriptor *,KPRoRefV1 *,KPFormatApplyReply *);
KPX_UTIL uint32_t kpx_util_format_apply_v2(void *,const PPSnapshot *,KOBridge,const KPFormatDescriptor *,KPRoRefV1 *,KPFormatApplyReply *,uint32_t *);
KPX_UTIL uint32_t kpx_util_format_api_layout_v1(uint64_t *,uint32_t);
KPX_UTIL uint32_t kpx_util_open_authorize_url_v1(void *,const PPSnapshot *,uintptr_t,KOStep,const KPFormatUrlOwnerV1 *,uintptr_t,KOOpenTicket *);
KPX_FORMAT uint32_t kpx_format_api_apply_v1(void *,const PPSnapshot *,KOBridge,uint32_t,void *,void *,KPRoRefV1 *,KPFormatApplyReply *);
KPX_FORMAT uint32_t kpx_format_api_open_v1(void *,const PPSnapshot *,KOStep,const KPFormatUrlOwnerV1 *,void **,const void *,KPRoRefV1 *,KOOpenTicket *,KPRoOpenResultV1 *);
KPX_FORMAT uint32_t kpx_format_api_layout_v1(uint64_t *,uint32_t);
#endif

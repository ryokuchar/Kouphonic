/* GPL-3.0-only. Original selected ALAC channel/role scratch allocations. */
#ifndef KP_ALAC_SCRATCH_V1_H
#define KP_ALAC_SCRATCH_V1_H
#include <string.h>
#include "libavutil/mem.h"
#include "kp_owned_internal.h"
#define KP_ALAC_REQUEST_LIMIT_V1 (8U*1024U*1024U)
#define KP_ALAC_SCRATCH_GRANT_V1 (2U*(3U*KP_ALAC_REQUEST_LIMIT_V1-AV_INPUT_BUFFER_PADDING_SIZE))
static inline KPCodecPayloadV1 kp_alac_scratch_owner(AVCodecContext *ctx)
{return ctx && ctx->codec_id==AV_CODEC_ID_ALAC && ctx->internal ? ff_decode_owned_snapshot(ctx->internal) : (KPCodecPayloadV1){0};}
static inline void *kp_alac_scratch_alloc(AVCodecContext *ctx,unsigned site,size_t bytes)
{KPCodecPayloadV1 owner=kp_alac_scratch_owner(ctx);void *p;if(!owner.event)return av_malloc(bytes);
 if(kp_owned_site_event(owner,ctx,site,2,0,bytes))return NULL;
 p=av_malloc(bytes);if(!p){kp_owned_site_event(owner,ctx,site,4,0,bytes);return NULL;}
 if(kp_owned_site_event(owner,ctx,site,3,(uintptr_t)p,bytes)){uintptr_t original=(uintptr_t)p;av_free(p);kp_owned_site_event(owner,ctx,site,5,original,bytes);return NULL;}return p;}
static inline void kp_alac_scratch_free(AVCodecContext *ctx,unsigned site,void *slot,size_t bytes)
{KPCodecPayloadV1 owner=kp_alac_scratch_owner(ctx);void *p;uintptr_t original;memcpy(&p,slot,sizeof(p));original=(uintptr_t)p;av_freep(slot);if(original&&owner.event)kp_owned_site_event(owner,ctx,site,6,original,bytes);}
#endif

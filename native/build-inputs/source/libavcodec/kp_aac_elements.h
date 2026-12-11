/* GPL-3.0-only. Selected floating AAC containing elements; children stay separate. */
#ifndef KP_AAC_ELEMENTS_V1_H
#define KP_AAC_ELEMENTS_V1_H
#include <stddef.h>
#include <string.h>
#include "libavutil/mem.h"
#include "kp_owned_internal.h"
#define KP_AAC_ELEMENT_REQUEST_V1 554432
#define KP_AAC_ELEMENT_COUNT_V1 256
static inline KPCodecPayloadV1 kp_aac_element_owner(AVCodecContext *ctx,int fixed)
{return ctx && !fixed && ctx->codec_id==AV_CODEC_ID_AAC && ctx->internal ? ff_decode_owned_snapshot(ctx->internal) : (KPCodecPayloadV1){0};}
static inline void *kp_aac_element_alloc(AVCodecContext *ctx,int fixed,size_t bytes)
{KPCodecPayloadV1 owner=kp_aac_element_owner(ctx,fixed);void *p;if(!owner.event)return av_mallocz(bytes);
 if(bytes!=KP_AAC_ELEMENT_REQUEST_V1||kp_owned_site_event(owner,ctx,36,2,0,bytes))return NULL;
 p=av_mallocz(bytes);if(!p){kp_owned_site_event(owner,ctx,36,4,0,bytes);return NULL;}
 if(kp_owned_site_event(owner,ctx,36,3,(uintptr_t)p,bytes)){uintptr_t original=(uintptr_t)p;av_free(p);kp_owned_site_event(owner,ctx,36,5,original,bytes);return NULL;}return p;}
static inline void kp_aac_element_free(AVCodecContext *ctx,int fixed,void *ptr)
{KPCodecPayloadV1 owner=kp_aac_element_owner(ctx,fixed);void *p;uintptr_t original;memcpy(&p,ptr,sizeof(p));original=(uintptr_t)p;av_freep(ptr);if(original&&owner.event)kp_owned_site_event(owner,ctx,36,6,original,KP_AAC_ELEMENT_REQUEST_V1);}
#endif

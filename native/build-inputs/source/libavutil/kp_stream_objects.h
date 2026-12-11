/* GPL-3.0-only. Private original demux stream allocation authority. */
#ifndef KP_STREAM_OBJECTS_V1_H
#define KP_STREAM_OBJECTS_V1_H
#include "kp_pool.h"
struct AVCodecContext;
struct AVCodecParameters;
typedef struct KPStreamTicketV1 { KPBufferPoolCapabilityV1 capability; uint32_t serial,root; } KPStreamTicketV1;
void *kp_stream_alloc_v1(KPBufferPoolCapabilityV1,uint32_t,uint32_t,uintptr_t,size_t);
KPStreamTicketV1 kp_stream_snapshot_v1(const void*,size_t);
void kp_stream_credit_v1(KPStreamTicketV1,uint32_t,uintptr_t,size_t);
struct AVCodecContext *kp_stream_context_alloc_v1(KPBufferPoolCapabilityV1,uint32_t,uintptr_t);
void kp_stream_context_free_v1(struct AVCodecContext**);
struct AVCodecParameters *kp_stream_parameters_alloc_v1(KPBufferPoolCapabilityV1,uint32_t,uintptr_t);
void kp_stream_parameters_free_v1(struct AVCodecParameters**);
uint32_t kp_stream_context_request_v1(void);
uint32_t kp_stream_parameters_request_v1(void);
int kp_stream_format_bind_v1(void*,const KPBufferPoolOwnerV1*);
/* Unbind only compares the numeric original address after format physical free. */
int kp_stream_format_unbind_v1(void*,const KPBufferPoolOwnerV1*);
int kp_stream_objects_sizes_v1(uint32_t out[16]);
#endif

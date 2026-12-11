/* GPL-3.0-only. Project-private versioned selected pool ownership. */
#ifndef KP_BUFFER_POOL_OWNED_V1_H
#define KP_BUFFER_POOL_OWNED_V1_H
#include <stddef.h>
#include <stdint.h>
#include "buffer.h"
#include "refstruct.h"
typedef uint32_t (*KPBufferPoolEventV1)(void*,uint64_t,uint64_t,uintptr_t,uint32_t,uint32_t,uintptr_t,size_t);
typedef struct KPBufferPoolCapabilityV1 {
    KPBufferPoolEventV1 event;
    void *ledger;
    uint64_t generation, nonce;
    uintptr_t parent;
} KPBufferPoolCapabilityV1;
typedef struct KPBufferPoolOwnerV1 {
    uint32_t size, version;
    KPBufferPoolCapabilityV1 capability;
} KPBufferPoolOwnerV1;
AVBufferPool *kp_av_buffer_pool_init2_owned_v1(size_t,void*,AVBufferRef*(*)(void*,size_t),void(*)(void*),const KPBufferPoolOwnerV1*);
int kp_av_buffer_pool_sizes_v1(uint32_t out[8]);
void *kp_av_refstruct_alloc_owned_v1(size_t,unsigned,AVRefStructOpaque,void(*)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1*);
int kp_av_refstruct_sizes_v1(size_t,uint32_t out[8]);
AVBufferRef *kp_av_buffer_create_owned_v1(uint8_t*,size_t,void(*)(void*,uint8_t*),void*,int,const KPBufferPoolOwnerV1*);
int kp_av_buffer_reference_sizes_v1(uint32_t out[8]);
int kp_av_buffer_cow_sizes_v1(uint32_t out[8]);
struct AVPacket;
struct AVFormatContext;
AVBufferRef *kp_av_buffer_packet_alloc_v1(size_t,const KPBufferPoolOwnerV1*);
int kp_av_new_packet_owned_v1(struct AVPacket*,int,const KPBufferPoolOwnerV1*);
int kp_avformat_bind_packet_owner_v1(struct AVFormatContext*,const KPBufferPoolOwnerV1*);
int kp_avformat_packet_sizes_v1(uint32_t out[8]);
int kp_av_buffer_packet_owner_v1(const AVBufferRef*,KPBufferPoolOwnerV1*);
int kp_av_buffer_packet_successor_v1(AVBufferRef**,const AVBufferRef*,size_t,int);
int kp_av_buffer_packet_successor_sizes_v1(uint32_t out[8]);
AVBufferRef *kp_av_buffer_frame_property_alloc_v1(size_t,const KPBufferPoolOwnerV1*);
int kp_av_buffer_frame_property_sizes_v1(uint32_t out[10]);
#endif

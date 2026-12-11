/* GPL-3.0-only. Private selected MOV FramePool immutable authority. */
#ifndef AVUTIL_KP_MOV_FRAMEPOOL_H
#define AVUTIL_KP_MOV_FRAMEPOOL_H
#include "kp_pool.h"
#include "refstruct.h"
typedef struct KPMovFramePoolV1 {
    KPBufferPoolCapabilityV1 capability;
    uint32_t serial;
} KPMovFramePoolV1;
void *kp_mov_frame_pool_alloc_v1(size_t,unsigned,AVRefStructOpaque,void(*)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1*);
int kp_mov_frame_pool_sizes_v1(uint32_t out[12]);
#endif

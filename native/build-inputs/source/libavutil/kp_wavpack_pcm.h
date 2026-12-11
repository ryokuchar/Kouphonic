/* GPL-3.0-only. Project-private selected WavPack immutable control identity. */
#ifndef KP_WAVPACK_PCM_CONTROLS_V1_H
#define KP_WAVPACK_PCM_CONTROLS_V1_H
#include "kp_pool.h"
typedef struct KPWvControlV1 { KPBufferPoolCapabilityV1 capability; uint32_t serial; } KPWvControlV1;
AVBufferPool *kp_wv_control_pool_init_v1(size_t,void*,AVBufferRef*(*)(void*,size_t),void(*)(void*),const KPBufferPoolOwnerV1*,uint32_t);
AVBufferRef *kp_wv_control_buffer_create_v1(uint8_t*,size_t,void(*)(void*,uint8_t*),void*,int,const KPBufferPoolOwnerV1*,uint32_t);
int kp_wv_control_sizes_v1(uint32_t out[16]);
void *kp_wv_frame_pool_alloc_v1(size_t,unsigned,AVRefStructOpaque,void(*)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1*);
int kp_wv_frame_pool_sizes_v1(uint32_t out[12]);
void *kp_wv_array_alloc_v1(size_t,unsigned,const KPBufferPoolOwnerV1*);
int kp_wv_array_sizes_v1(uint32_t out[12]);
int kp_wv_array_view_v1(uint64_t out[8]);
#endif

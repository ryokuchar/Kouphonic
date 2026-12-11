/* GPL-3.0-only. Separate MOV authority uses the existing private serial carrier layout. */
#ifndef KP_MOV_PCM_V1_H
#define KP_MOV_PCM_V1_H
#include "kp_wavpack_pcm.h"
typedef KPWvControlV1 KPMovControlV1;
AVBufferPool *kp_mov_control_pool_init_v1(size_t,void*,AVBufferRef*(*)(void*,size_t),void(*)(void*),const KPBufferPoolOwnerV1*,uint32_t);
AVBufferRef *kp_mov_control_buffer_create_v1(uint8_t*,size_t,void(*)(void*,uint8_t*),void*,int,const KPBufferPoolOwnerV1*,uint32_t);
int kp_mov_control_sizes_v1(uint32_t out[16]);
#endif

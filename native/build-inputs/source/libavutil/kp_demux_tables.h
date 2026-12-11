/* GPL-3.0-only. Private original demux table allocation authority. */
#ifndef KP_DEMUX_TABLES_V1_H
#define KP_DEMUX_TABLES_V1_H
#include "kp_pool.h"
void *kp_demux_malloc_array_v1(KPBufferPoolCapabilityV1,uint32_t,size_t,size_t);
void *kp_demux_realloc_array_v1(KPBufferPoolCapabilityV1,uint32_t,void*,size_t,size_t);
void *kp_demux_fast_realloc_v1(KPBufferPoolCapabilityV1,uint32_t,void*,unsigned int*,size_t);
void kp_demux_free_v1(KPBufferPoolCapabilityV1,uint32_t,void*);
void kp_demux_freep_v1(KPBufferPoolCapabilityV1,uint32_t,void*);
#endif

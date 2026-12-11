/* GPL-3.0-only. Private bounded index ownership protocol; public ABI unchanged. */
#ifndef KP_INDEXES_V1_H
#define KP_INDEXES_V1_H
#include "kp_pool.h"
#define KI_INDEX 1
#define KI_TTS 2
#define KI_RANGES 3
#define KI_DURATION 4
#define KI_CURRENT 1
#define KI_LOCAL 2
#define KI_DETACHED 3
#define KI_REPLACED 4
#define KI_BIND_SC 1
#define KI_LOOKUP_SC 2
#define KI_CONTENTS 3
#define KI_SC_GONE 4
#define KI_PREPARE 5
#define KI_RESERVE 6
#define KI_COMMIT 7
#define KI_ROLLBACK 8
#define KI_CONSUME 9
#define KI_FREE 10
#define KI_WORK 11
#define KI_EDIT_BEGIN 12
#define KI_EDIT_END 13
#define KI_TXN_END 14
#define KI_CHECK 15
#define KI_MALLOC 1U
#define KI_REALLOC 2U
#define KI_DESTRUCTIVE 3U
#define KI_FRESH 4U
#define KI_DISCARD_NULL 5U
#define KI_EDIT_NEW 256U
#define KI_CLEANUP 512U
#define KI_NOALLOC 2048U
#define KI_OVERFLOW 4096U
#define KI_TOO_BIG 8192U
#define KI_NOOP_NULL 16384U
#define KI_SITE 224U
#define KI_AUTHORIZED_REJECTION 0x10000000U
typedef struct KPIndexMessageV1 {
 uint32_t size,version,op,kind,role,flags;
 uint64_t owner,id,prior,scope,txn;
 uintptr_t pointer,aux,other;
 uint64_t bytes,old_bytes;
 uint32_t status,outcome;int32_t native_error;uint32_t reserved;
} KPIndexMessageV1;
typedef struct KPIndexEditV1 {
 KPBufferPoolCapabilityV1 capability;
 uint64_t owner,index_owner,scope,index_id,tts_id;
 uintptr_t index_pointer,tts_pointer;
} KPIndexEditV1;
int kp_idx_call_v1(KPBufferPoolCapabilityV1,KPIndexMessageV1*);
void *kp_idx_fast_v1(KPBufferPoolCapabilityV1,uint32_t,uint64_t,uint32_t,uint64_t,void*,unsigned*,size_t,int*);
int kp_idx_reallocp_v1(KPBufferPoolCapabilityV1,uint32_t,uint64_t,void*,size_t,size_t);
int kp_idx_fresh_v1(KPBufferPoolCapabilityV1,uint32_t,uint64_t,void*,void*,unsigned*,size_t,size_t,int);
void *kp_idx_duration_v1(KPBufferPoolCapabilityV1,uint64_t,uint64_t,void*,size_t,int*);
int kp_idx_free_v1(KPBufferPoolCapabilityV1,uint32_t,uint64_t,uint32_t,uint64_t,uint64_t,void*);
int kp_idx_freep_v1(KPBufferPoolCapabilityV1,uint32_t,uint64_t,uint32_t,uint64_t,void*);
#endif

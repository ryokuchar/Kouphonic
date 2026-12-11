/* SPDX-License-Identifier: LGPL-2.1-or-later
 * Included by the matched mem.c after its raw allocator functions. No foreign
 * allocation prefix, allocator replacement, source ownership or user I/O. */
#include "kp_heap.h"
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
typedef struct KPRow {void *pointer;size_t bytes;uint64_t token,source;uint32_t tag,next;} KPRow;
static struct {
 SRWLOCK lock;KPRow rows[KP_HEAP_ROWS];
 uint64_t reserved,peak,group[3],commits,credits,refusals,next_token;
 uint64_t last_bytes,last_source,task,baseline,task_limit;
 uint32_t used,free_head,live,pending,flags,last_group;
} kph={.lock=SRWLOCK_INIT,.free_head=UINT32_MAX,.task_limit=KP_C_BUDGET};
#define KP_STATE(r) ((r)->tag&15u)
#define KP_GROUP(r) ((r)->tag>>4)
static void kp_reject(size_t bytes,unsigned group){kph.refusals++;kph.last_bytes=bytes;kph.last_group=group;kph.last_source=kph.task;}
static unsigned kp_reserve(size_t bytes,unsigned group,uint64_t source,unsigned *slot){
 uint64_t next;
 if(kph.flags||group>2||!bytes||kph.next_token==UINT64_MAX)return 2;
 next=kph.reserved+bytes;
 if(next<kph.reserved||next>KP_SHARED_BUDGET||(group==0&&kph.task&&kph.group[0]+bytes>kph.baseline&&kph.group[0]+bytes-kph.baseline>kph.task_limit)
   ||(kph.free_head==UINT32_MAX&&kph.used==KP_HEAP_ROWS)){kp_reject(bytes,group);return 1;}
 *slot=kph.free_head!=UINT32_MAX?kph.free_head:kph.used++;
 if(kph.free_head!=UINT32_MAX)kph.free_head=kph.rows[*slot].next;
 kph.rows[*slot]=(KPRow){.bytes=bytes,.token=++kph.next_token,.source=source,.tag=(group<<4)|1};
 kph.reserved=next;kph.group[group]+=bytes;kph.pending++;if(next>kph.peak)kph.peak=next;return 0;
}
static void kp_retire(unsigned slot,unsigned committed){KPRow *r=&kph.rows[slot];kph.reserved-=r->bytes;kph.group[KP_GROUP(r)]-=r->bytes;
 if(committed){kph.live--;kph.credits++;}else{kph.pending--;}
 *r=(KPRow){.next=kph.free_head};kph.free_head=slot;
}
static unsigned kp_pointer(void *pointer){for(unsigned i=0;i<kph.used;i++)if(KP_STATE(&kph.rows[i])==2&&KP_GROUP(&kph.rows[i])==0&&kph.rows[i].pointer==pointer)return i;return UINT32_MAX;}
static unsigned kp_token(uint64_t token,uint64_t source){for(unsigned i=0;i<kph.used;i++)if(KP_STATE(&kph.rows[i])&&KP_GROUP(&kph.rows[i])!=0&&kph.rows[i].token==token&&kph.rows[i].source==source)return i;return UINT32_MAX;}
void *av_malloc(size_t bytes){unsigned slot;void *pointer;bytes+=!bytes;
 if(bytes>atomic_load_explicit(&max_alloc_size,memory_order_relaxed))return NULL;
 AcquireSRWLockExclusive(&kph.lock);if(kp_reserve(bytes,0,kph.task,&slot)){ReleaseSRWLockExclusive(&kph.lock);return NULL;}ReleaseSRWLockExclusive(&kph.lock);
 pointer=kp_raw_malloc(bytes);
 AcquireSRWLockExclusive(&kph.lock);if(pointer){kph.rows[slot].pointer=pointer;kph.rows[slot].tag=2;kph.pending--;kph.live++;kph.commits++;}else{kp_retire(slot,0);kp_reject(bytes,0);}ReleaseSRWLockExclusive(&kph.lock);return pointer;
}
void av_free(void *pointer){unsigned slot;if(!pointer)return;
 AcquireSRWLockExclusive(&kph.lock);slot=kp_pointer(pointer);if(slot==UINT32_MAX){kph.flags=1;ReleaseSRWLockExclusive(&kph.lock);return;}kph.rows[slot].tag=3;ReleaseSRWLockExclusive(&kph.lock);
 kp_raw_free(pointer);
 AcquireSRWLockExclusive(&kph.lock);kp_retire(slot,1);ReleaseSRWLockExclusive(&kph.lock);
}
void *av_realloc(void *pointer,size_t bytes){unsigned old,slot;void *result;if(!pointer)return av_malloc(bytes);bytes+=!bytes;
 if(bytes>atomic_load_explicit(&max_alloc_size,memory_order_relaxed))return NULL;
 AcquireSRWLockExclusive(&kph.lock);old=kp_pointer(pointer);if(old==UINT32_MAX){kph.flags=1;ReleaseSRWLockExclusive(&kph.lock);return NULL;}
 if(kp_reserve(bytes,0,kph.task,&slot)){ReleaseSRWLockExclusive(&kph.lock);return NULL;}kph.rows[old].tag=3;ReleaseSRWLockExclusive(&kph.lock);
 result=kp_raw_realloc(pointer,bytes);
 AcquireSRWLockExclusive(&kph.lock);if(!result){kph.rows[old].tag=2;kp_retire(slot,0);kp_reject(bytes,0);}else{kp_retire(old,1);kph.rows[slot].pointer=result;kph.rows[slot].tag=2;kph.pending--;kph.live++;kph.commits++;}ReleaseSRWLockExclusive(&kph.lock);return result;
}
unsigned kp_heap_external_reserve_v1(unsigned group,uint64_t source,uint64_t bytes,uint64_t *token){unsigned slot,status;if(!token||!source||group<1||group>2||!bytes||bytes>SIZE_MAX)return 3;
 AcquireSRWLockExclusive(&kph.lock);status=kp_reserve((size_t)bytes,group,source,&slot);if(!status)*token=kph.rows[slot].token;ReleaseSRWLockExclusive(&kph.lock);return status;
}
unsigned kp_heap_external_commit_v1(uint64_t token,uint64_t source,uintptr_t pointer){unsigned slot,status=0;
 AcquireSRWLockExclusive(&kph.lock);slot=kp_token(token,source);if(slot==UINT32_MAX||KP_STATE(&kph.rows[slot])!=1||!pointer){kph.flags=1;status=2;}else{kph.rows[slot].pointer=(void*)pointer;kph.rows[slot].tag=(KP_GROUP(&kph.rows[slot])<<4)|2;kph.pending--;kph.live++;kph.commits++;}ReleaseSRWLockExclusive(&kph.lock);return status;
}
unsigned kp_heap_external_cancel_v1(uint64_t token,uint64_t source){unsigned slot,status=0;AcquireSRWLockExclusive(&kph.lock);slot=kp_token(token,source);
 if(slot==UINT32_MAX||KP_STATE(&kph.rows[slot])!=1){kph.flags=1;status=2;}else{kp_retire(slot,0);}ReleaseSRWLockExclusive(&kph.lock);return status;
}
unsigned kp_heap_external_credit_v1(uint64_t token,uint64_t source,uintptr_t pointer){unsigned slot,status=0;AcquireSRWLockExclusive(&kph.lock);slot=kp_token(token,source);
 if(slot==UINT32_MAX||KP_STATE(&kph.rows[slot])!=2||kph.rows[slot].pointer!=(void*)pointer){kph.flags=1;status=2;}else{kp_retire(slot,1);}ReleaseSRWLockExclusive(&kph.lock);return status;
}
unsigned kp_heap_task_begin_v1(uint64_t source,uint64_t bytes){if(!source||bytes>KP_C_BUDGET)return 3;AcquireSRWLockExclusive(&kph.lock);if(kph.flags||kph.task){ReleaseSRWLockExclusive(&kph.lock);return 2;}
 kph.task=source;kph.baseline=kph.group[0];kph.task_limit=bytes;ReleaseSRWLockExclusive(&kph.lock);return 0;
}
unsigned kp_heap_task_end_v1(uint64_t source){AcquireSRWLockExclusive(&kph.lock);if(kph.task!=source||kph.pending||kph.flags){ReleaseSRWLockExclusive(&kph.lock);return 2;}
 kph.task=0;kph.baseline=0;kph.task_limit=KP_C_BUDGET;ReleaseSRWLockExclusive(&kph.lock);return 0;
}
unsigned kp_heap_stats_v1(unsigned version,unsigned bytes,KPHeapStats *out){KPHeapStats s;if(version!=1||bytes!=sizeof(s)||!out)return 3;
 AcquireSRWLockExclusive(&kph.lock);s=(KPHeapStats){.size=sizeof(s),.version=1,.limit_bytes=KP_SHARED_BUDGET,.live_bytes=kph.reserved,.pending_bytes=0,.peak_reserved=kph.peak,
 .c_bytes=kph.group[0],.rust_bytes=kph.group[1],.opus_bytes=kph.group[2],.commits=kph.commits,.credits=kph.credits,.refusals=kph.refusals,.last_refused_bytes=kph.last_bytes,.last_refused_source=kph.last_source,.active_task=kph.task,.static_bytes=sizeof(kph),.live_count=kph.live,.pending_count=kph.pending,.row_limit=KP_HEAP_ROWS,.flags=kph.flags,.last_refused_group=kph.last_group};
 for(unsigned i=0;i<kph.used;i++)if(KP_STATE(&kph.rows[i])==1)s.pending_bytes+=kph.rows[i].bytes;s.live_bytes-=s.pending_bytes;ReleaseSRWLockExclusive(&kph.lock);*out=s;return 0;
}

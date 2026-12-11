/* GPL-3.0-only. Focused production C allocation kernel check. */
#include <assert.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <malloc.h>
#include <string.h>
#include <stdio.h>
static atomic_size_t max_alloc_size=INT32_MAX;
static int fail_raw;
static void *kp_raw_malloc(size_t n){return fail_raw?NULL:_aligned_malloc(n,64);}
static void *kp_raw_realloc(void *p,size_t n){return fail_raw?NULL:_aligned_realloc(p,n,64);}
static void kp_raw_free(void *p){_aligned_free(p);}
#include "kp_heap.c"
static KPHeapStats facts(void){KPHeapStats s;assert(kp_heap_stats_v1(1,sizeof(s),&s)==0);return s;}
int main(void){
 uint64_t token;void *a,*b;KPHeapStats s;
 assert(kp_heap_task_begin_v1(71,32)==0);
 a=av_malloc(16);assert(a);memset(a,0x53,16);
 assert(av_realloc(a,24)==NULL);assert(((unsigned char*)a)[0]==0x53);
 s=facts();assert(s.live_bytes==16&&s.pending_bytes==0&&s.refusals==1);
 av_free(a);assert(kp_heap_task_end_v1(71)==0);
 assert(kp_heap_task_begin_v1(72,KP_C_BUDGET)==0);
 a=av_malloc(16);assert(a);memset(a,0x29,16);fail_raw=1;
 assert(av_realloc(a,32)==NULL);assert(((unsigned char*)a)[15]==0x29);
 assert(av_malloc(4)==NULL);s=facts();assert(s.live_bytes==16&&s.pending_bytes==0);
 fail_raw=0;b=av_realloc(a,48);assert(b&&((unsigned char*)b)[15]==0x29);av_free(b);
 a=av_malloc(0);assert(a);av_free(a);av_free(NULL);
 assert(kp_heap_external_reserve_v1(1,72,KP_SHARED_BUDGET,&token)==0);
 assert(av_malloc(1)==NULL);assert(kp_heap_external_cancel_v1(token,72)==0);
 a=malloc(8);assert(a);assert(kp_heap_external_reserve_v1(2,72,8,&token)==0);
 assert(kp_heap_external_commit_v1(token,72,(uintptr_t)a)==0);s=facts();assert(s.opus_bytes==8);
 free(a);assert(kp_heap_external_credit_v1(token,72,(uintptr_t)a)==0);
 assert(kp_heap_task_end_v1(72)==0);s=facts();assert(s.live_bytes==0&&s.pending_bytes==0&&s.commits==s.credits&&s.flags==0);
 printf("shared_limit=%llu peak=%llu commits=%llu credits=%llu refusals=%llu static=%llu realloc_NULL_preserves_original=1\n",(unsigned long long)s.limit_bytes,(unsigned long long)s.peak_reserved,(unsigned long long)s.commits,(unsigned long long)s.credits,(unsigned long long)s.refusals,(unsigned long long)s.static_bytes);
 a=malloc(1);assert(a);av_free(a);assert(facts().flags==1);assert(av_malloc(1)==NULL);free(a);
 return 0;
}

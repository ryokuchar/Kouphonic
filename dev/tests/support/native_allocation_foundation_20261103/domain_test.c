/* GPL-3.0-only. Trusted test bookkeeping is outside the charged domain. */
#include "domain.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define CHECK(x) do { if(!(x)) { fprintf(stderr,"FAIL line %d: %s\n",__LINE__,#x); exit(1); } } while(0)
static void *allocate(S0Domain *d,unsigned site,unsigned phase,uint64_t n,uint64_t a) {
    S0Request r; void *p; CHECK(reserve_request(d,1,site,(uint16_t)phase,n,a,&r)==S0_OK);
    CHECK(commit_pointer(&r,&p)==S0_OK); return p;
}
#ifndef S0_DLL
static unsigned peak_seen;
static void peak_hook(void *context,int after) {
    S0Snapshot s=s0_snapshot((S0Domain *)context);
    CHECK(s.bytes==126936 && s.count==4 && !s.pending);
    peak_seen|=1u<<after;
}
static void caps(enum S0Fixture fixture,int count) {
    S0Domain d; S0Request r,s; S0Snapshot before,after;
    s0_init(&d,fixture); CHECK(begin_owner(&d,1)==S0_OK);
    CHECK(reserve_request(&d,1,1,1,count?0:64,64,&r)==S0_OK);
    before=s0_snapshot(&d);
    if(count) CHECK(reserve_request(&d,1,1,1,0,64,&s)==S0_LIMIT);
    else { CHECK(rollback_unconstructed(&r)==S0_OK); before=s0_snapshot(&d); CHECK(reserve_request(&d,1,1,1,65,64,&s)==S0_LIMIT); }
    after=s0_snapshot(&d); CHECK(after.bytes==before.bytes && after.count==before.count && after.pending==before.pending);
    if(count) CHECK(rollback_unconstructed(&r)==S0_OK);
    CHECK(s0_finish(&d,1)==S0_OK);
}
int main(void) {
    S0Domain d,other; S0Request t; S0Snapshot s; void *io,*old,*next=NULL; uint64_t c,p;
    unsigned char *b; unsigned i;
    s0_init(&d,S0_SCHEDULE); CHECK(begin_owner(&d,1)==S0_OK);
    io=allocate(&d,1,1,928,8); old=allocate(&d,2,1,32768,64); memset(old,0x5a,32768);
    CHECK(reserve_request(&d,1,4,1,27512,1,&t)==S0_OK); CHECK(s0_create_direct(&t)==S0_OK);
    s=s0_snapshot(&d); CHECK(s.bytes==61336 && s.count==3 && !s.pending);
    /* Old and destination both remain charged at raw-free entry and return. */
    d.free_hook=peak_hook; d.hook_context=&d;
    CHECK(reallocate_original(&d,1,old,3,2,65536,64,&next)==S0_OK);
    CHECK(peak_seen==3); d.free_hook=NULL;
    b=next; for(i=0;i<32768;i++) CHECK(b[i]==0x5a);
    s=s0_snapshot(&d); CHECK(s.bytes==94104 && s.count==3 && s.copied==32768);
    CHECK(free_original(&d,1,next)==S0_OK); CHECK(free_original(&d,1,io)==S0_OK);
    CHECK(s0_free_direct(&t)==S0_OK); CHECK(s0_free_direct(&t)==S0_INVALID); CHECK(s0_finish(&d,1)==S0_OK);
    puts("PASS closed_schedule_destination_attribution_direct_ticket");
    caps(S0_BYTES,0); caps(S0_CATEGORY_BYTES,0); caps(S0_ROW_BYTES,0);
    caps(S0_COUNT,1); caps(S0_CATEGORY_COUNT,1); caps(S0_ROW_COUNT,1);
    puts("PASS six_independent_exact_and_cap_plus_one_atomic_constraints");
    CHECK(s0_charge(0,8,&c,&p)==S0_OK && c==65 && p==64);
    CHECK(s0_charge(7,256,&c,&p)==S0_OK && c==263 && p==256);
    CHECK(s0_charge(1,3,&c,&p)==S0_SHAPE); CHECK(s0_charge(UINT64_MAX,64,&c,&p)==S0_OVERFLOW);
    CHECK(s0_array_size(UINT64_MAX,2,&c)==S0_OVERFLOW); CHECK(s0_array_size(4,8,&c)==S0_OK && c==32);
    puts("PASS checked_alignment_zero_header_and_array_overflow");
    s0_init(&d,S0_ARITHMETIC); CHECK(begin_owner(&d,1)==S0_OK);
    CHECK(reserve_request(&d,1,1,1,32,64,&t)==S0_OK); d.force_null=1;
    CHECK(commit_pointer(&t,&next)==S0_NULL && !next); s=s0_snapshot(&d); CHECK(!s.bytes && !s.count && !s.pending);
    old=allocate(&d,1,1,32,256); CHECK(((uintptr_t)old%256)==0); memset(old,0x6b,32);
    d.force_null=1; CHECK(reallocate_original(&d,1,old,2,1,64,64,&next)==S0_NULL && !next);
    d.force_null=1; CHECK(reallocate_original(&d,1,old,2,1,8,64,&next)==S0_NULL && !next);
    for(i=0;i<32;i++) CHECK(((unsigned char *)old)[i]==0x6b);
    CHECK(reallocate_original(&d,1,old,2,1,8,64,&next)==S0_OK); old=next;
    for(i=0;i<8;i++) CHECK(((unsigned char *)old)[i]==0x6b);
    CHECK(reallocate_original(&d,1,old,3,2,0,64,&next)==S0_OK); s=s0_snapshot(&d); CHECK(s.bytes==65 && s.count==1 && s.copied==8);
    CHECK(free_original(&d,1,next)==S0_OK); CHECK(s0_finish(&d,1)==S0_OK);
    puts("PASS_raw_null_grow_shrink_retention_and_zero_realloc");
    s0_init(&d,S0_BYTES); CHECK(begin_owner(&d,1)==S0_OK); old=allocate(&d,1,1,32,64); memset(old,7,32);
    CHECK(reallocate_original(&d,1,old,2,1,1,64,&next)==S0_LIMIT && !next); CHECK(((char *)old)[0]==7);
    CHECK(free_original(&d,1,old)==S0_OK);
    puts("PASS_overlap_refusal_keeps_original");
    s0_init(&d,S0_SCHEDULE); CHECK(begin_owner(&d,1)==S0_OK);
    CHECK(reserve_request(&d,1,2,1,32769,64,&t)==S0_SHAPE); CHECK(reserve_request(&d,1,3,1,65536,64,&t)==S0_SHAPE);
    CHECK(reserve_request(&d,1,4,1,27512,1,&t)==S0_OK); d.force_null=1;
    CHECK(s0_create_direct(&t)==S0_NULL); CHECK(s0_finish(&d,1)==S0_OK);
    puts("PASS_row_authentication_and_direct_null_cleanup");
    s0_init(&d,S0_ARITHMETIC); CHECK(begin_owner(&d,1)==S0_OK);
    /* Trusted synthetic counters reach arithmetic boundaries without impossible allocations. */
    d.bytes=UINT64_MAX-64; CHECK(reserve_request(&d,1,1,1,0,64,&t)==S0_LIMIT); CHECK(d.bytes==UINT64_MAX-64 && !d.count);
    d.bytes=0; d.count=UINT64_MAX; CHECK(reserve_request(&d,1,1,1,0,64,&t)==S0_LIMIT); CHECK(!d.bytes && d.count==UINT64_MAX);
    d.count=0;
    puts("PASS_aggregate_arithmetic_exhaustion");
    old=allocate(&d,1,1,4,64); CHECK(s0_finish(&d,1)==S0_POISON); CHECK(begin_owner(&d,2)==S0_INVALID);
    CHECK(free_original(&d,1,old)==S0_OK); CHECK(s0_finish(&d,1)==S0_POISON);
    s0_init(&d,S0_ARITHMETIC); s0_init(&other,S0_ARITHMETIC); CHECK(begin_owner(&d,1)==S0_OK); CHECK(begin_owner(&other,1)==S0_OK);
    old=allocate(&d,1,1,4,64); CHECK(free_original(&other,1,old)==S0_POISON); CHECK(s0_snapshot(&d).bytes==68); CHECK(free_original(&d,1,old)==S0_OK);
    s0_init(&d,S0_ARITHMETIC); CHECK(begin_owner(&d,1)==S0_OK);
    old=allocate(&d,1,1,4,64); d.generation=2;
    CHECK(free_original(&d,1,old)==S0_POISON); CHECK(s0_snapshot(&d).bytes==68);
    d.generation=1; CHECK(free_original(&d,1,old)==S0_OK); CHECK(s0_finish(&d,1)==S0_POISON);
    s0_init(&d,S0_ARITHMETIC); CHECK(begin_owner(&d,1)==S0_OK);
    old=allocate(&d,1,1,4,64); d.row_count[0]=0; /* trusted invariant injection */
    CHECK(free_original(&d,1,old)==S0_POISON); CHECK(s0_snapshot(&d).bytes==68);
    puts("PASS_leak_unknown_owner_pin_original_credit");
    printf("C_FIXED domain=%zu all_fixture_rows=%zu header=%zu total=%zu\n",sizeof(S0Domain),16*sizeof(S0Row),sizeof(S0Header),s0_fixed_bytes());
    puts("RESULT 8 control_groups passed; 0 failed"); return 0;
}
#else
static S0Domain bridge_domain;
static void *bridge_pointer;
static HANDLE bridge_reached,bridge_continue;
static int bridge_stage;
static volatile LONG bridge_free_returned;
static volatile LONG bridge_free_calls;
static void bridge_hook(void *context,int after) {
    (void)context;
    if(after) InterlockedExchange(&bridge_free_returned,1);
    if(after==bridge_stage) { SetEvent(bridge_reached); CHECK(WaitForSingleObject(bridge_continue,INFINITE)==WAIT_OBJECT_0); }
}
__declspec(dllexport) void s0_bridge_begin(int stage) {
    s0_init(&bridge_domain,S0_SCHEDULE); CHECK(begin_owner(&bridge_domain,1)==S0_OK);
    bridge_pointer=allocate(&bridge_domain,1,1,928,8); bridge_stage=stage; bridge_free_returned=0; bridge_free_calls=0;
    bridge_reached=CreateEventW(NULL,TRUE,FALSE,NULL); bridge_continue=CreateEventW(NULL,TRUE,FALSE,NULL);
    CHECK(bridge_reached && bridge_continue); bridge_domain.free_hook=bridge_hook;
}
__declspec(dllexport) int s0_bridge_wait(void) { return WaitForSingleObject(bridge_reached,10000)==WAIT_OBJECT_0; }
__declspec(dllexport) int s0_bridge_release(void) { return SetEvent(bridge_continue)!=0; }
__declspec(dllexport) uint64_t s0_bridge_bytes(void) { return s0_snapshot(&bridge_domain).bytes; }
__declspec(dllexport) uint64_t s0_bridge_count(void) { return s0_snapshot(&bridge_domain).count; }
__declspec(dllexport) uint64_t s0_bridge_pending(void) { return s0_snapshot(&bridge_domain).pending; }
__declspec(dllexport) int s0_bridge_returned(void) { return (int)InterlockedCompareExchange(&bridge_free_returned,0,0); }
__declspec(dllexport) int s0_bridge_free(void) {
    if(InterlockedIncrement(&bridge_free_calls)!=1) return S0_INVALID;
    return free_original(&bridge_domain,1,bridge_pointer);
}
/* Actual post-raw-free credit invariant failure, not a Rust mock receipt.
 * Trusted fixture injection only, set before starting the closer. */
__declspec(dllexport) void s0_bridge_inject_credit_failure(void) { bridge_domain.row_count[0]=0; }
__declspec(dllexport) int s0_bridge_calls(void) { return (int)InterlockedCompareExchange(&bridge_free_calls,0,0); }
__declspec(dllexport) int s0_bridge_try_reuse(void) { return begin_owner(&bridge_domain,2); }
__declspec(dllexport) int s0_bridge_finish(void) { return s0_finish(&bridge_domain,1); }
__declspec(dllexport) int s0_bridge_end(void) {
    int a=CloseHandle(bridge_reached)!=0, b=CloseHandle(bridge_continue)!=0;
    bridge_reached=NULL; bridge_continue=NULL; return a && b;
}
__declspec(dllexport) size_t s0_bridge_fixed(void) { return s0_fixed_bytes(); }
#endif

/* GPL-3.0-only. All callers are trusted internal S0 primitives. */
#include "domain.h"
#include <malloc.h>
#include <string.h>
#include <limits.h>

_Static_assert(sizeof(S0Header) == 64, "private header size");
_Static_assert(_Alignof(S0Header) == 8, "private header alignment");
#define MAGIC UINT64_C(0x53304f574e455221)
static const S0Row schedule[4] = {
    {928,8,992,1,1,0,1,0}, {32768,64,32832,1,2,1,1,0},
    {65536,64,65600,1,3,1,2,0}, {27512,1,27512,1,4,2,1,1}
};
/* Separate trusted primitive fixtures: variable payload is deliberately allowed
 * only here. Independent caps isolate the intended guard from shape refusal. */
static const S0Row primitive[4] = {
    {UINT64_MAX,0,UINT64_MAX,UINT64_MAX,1,0,1,0},
    {UINT64_MAX,0,UINT64_MAX,UINT64_MAX,2,1,1,0},
    {UINT64_MAX,0,UINT64_MAX,UINT64_MAX,3,1,2,0},
    {27512,1,27512,1,4,2,1,1}
};
static const S0Row row_bytes_fixture[4] = {
    {UINT64_MAX,0,128,UINT64_MAX,1,0,1,0}, {0}, {0}, {0}
};
static const S0Row row_count_fixture[4] = {
    {UINT64_MAX,0,UINT64_MAX,1,1,0,1,0}, {0}, {0}, {0}
};
void s0_init(S0Domain *d, enum S0Fixture fixture) {
    unsigned i;
    memset(d,0,sizeof(*d)); InitializeSRWLock(&d->lock);
    d->rows = fixture == S0_SCHEDULE ? schedule : primitive;
    d->byte_cap = fixture == S0_SCHEDULE ? 126936 : UINT64_MAX;
    d->count_cap = fixture == S0_SCHEDULE ? 4 : UINT64_MAX;
    for(i=0;i<3;i++) { d->category_byte_cap[i]=UINT64_MAX; d->category_count_cap[i]=UINT64_MAX; }
    if(fixture == S0_SCHEDULE) {
        d->category_byte_cap[0]=992; d->category_count_cap[0]=1;
        d->category_byte_cap[1]=98432; d->category_count_cap[1]=2;
        d->category_byte_cap[2]=27512; d->category_count_cap[2]=1;
    }
    if(fixture == S0_BYTES) d->byte_cap=128;
    if(fixture == S0_COUNT) d->count_cap=1;
    if(fixture == S0_CATEGORY_BYTES) d->category_byte_cap[0]=128;
    if(fixture == S0_CATEGORY_COUNT) d->category_count_cap[0]=1;
    if(fixture == S0_ROW_BYTES) d->rows=row_bytes_fixture;
    if(fixture == S0_ROW_COUNT) d->rows=row_count_fixture;
}
int begin_owner(S0Domain *d, uint64_t generation) {
    int result=S0_OK;
    AcquireSRWLockExclusive(&d->lock);
    if(!generation || generation <= d->generation || d->bytes || d->count || d->pending || d->poisoned) result=S0_INVALID;
    else d->generation=generation;
    ReleaseSRWLockExclusive(&d->lock); return result;
}
int s0_array_size(uint64_t count, uint64_t width, uint64_t *out) {
    if(width && count > UINT64_MAX/width) return S0_OVERFLOW;
    *out=count*width; return S0_OK;
}
int s0_charge(uint64_t n,uint64_t a,uint64_t *charge,uint64_t *prefix) {
    uint64_t p;
    if(!a || (a&(a-1))) return S0_SHAPE;
    p=a>64?a:64;
    if(n>UINT64_MAX-p || (!n && p==UINT64_MAX)) return S0_OVERFLOW;
    *prefix=p; *charge=p+(n?n:1); return S0_OK;
}
static int fits(uint64_t live,uint64_t add,uint64_t cap) { return live<=cap && add<=cap-live; }
int reserve_request(S0Domain *d,uint64_t g,uint32_t site,uint16_t phase,uint64_t n,uint64_t a,S0Request *r) {
    const S0Row *row; uint64_t c,p; unsigned i,k; int result;
    memset(r,0,sizeof(*r));
    if(site<1 || site>4) return S0_SHAPE;
    i=site-1; row=&d->rows[i]; k=row->category;
    if(row->site!=site || row->phase!=phase || (row->payload!=UINT64_MAX && row->payload!=n) || (row->alignment && row->alignment!=a)) return S0_SHAPE;
    result=s0_charge(n,a,&c,&p); if(result) return result;
    if(row->direct) c=n;
    AcquireSRWLockExclusive(&d->lock);
    result=S0_OK;
    if(d->poisoned || !g || d->generation!=g) result=S0_INVALID;
    else if(!fits(d->bytes,c,d->byte_cap) || !fits(d->count,1,d->count_cap) ||
        !fits(d->row_bytes[i],c,row->bytes) || !fits(d->row_count[i],1,row->count) ||
        !fits(d->category_bytes[k],c,d->category_byte_cap[k]) || !fits(d->category_count[k],1,d->category_count_cap[k]) || d->pending==UINT64_MAX) result=S0_LIMIT;
    else {
        d->bytes+=c; d->count++; d->pending++;
        d->row_bytes[i]+=c; d->row_count[i]++; d->category_bytes[k]+=c; d->category_count[k]++;
        r->domain=d; r->generation=g; r->requested=n; r->charged=c; r->alignment=a; r->row=i; r->state=1;
    }
    ReleaseSRWLockExclusive(&d->lock); return result;
}
static int credit(S0Domain *d,uint64_t g,unsigned i,uint64_t c,int pending) {
    unsigned k=d->rows[i].category; int result=S0_OK;
    AcquireSRWLockExclusive(&d->lock);
    if(d->generation!=g || d->bytes<c || !d->count || d->row_bytes[i]<c || !d->row_count[i] || d->category_bytes[k]<c || !d->category_count[k] || (pending && !d->pending)) {
        d->poisoned=1; result=S0_POISON;
    } else {
        d->bytes-=c; d->count--; d->row_bytes[i]-=c; d->row_count[i]--;
        d->category_bytes[k]-=c; d->category_count[k]--; if(pending) d->pending--;
    }
    ReleaseSRWLockExclusive(&d->lock); return result;
}
int rollback_unconstructed(S0Request *r) {
    int status; if(r->state!=1) return S0_INVALID;
    status=credit(r->domain,r->generation,r->row,r->charged,1); r->state=3; return status;
}
static int mark_backed(S0Request *r) {
    S0Domain *d=r->domain; int result=S0_OK;
    AcquireSRWLockExclusive(&d->lock);
    if(d->generation!=r->generation || !d->pending) { d->poisoned=1; result=S0_POISON; }
    else d->pending--;
    ReleaseSRWLockExclusive(&d->lock); return result;
}
int commit_pointer(S0Request *r,void **out) {
    void *base; S0Header *h; uint64_t c,p,a; int result;
    *out=NULL;
    if(r->state!=1 || r->domain->rows[r->row].direct) return S0_INVALID;
    a=r->alignment>64?r->alignment:64;
    result=s0_charge(r->requested,r->alignment,&c,&p); if(result) return result;
    base=InterlockedExchange(&r->domain->force_null,0)?NULL:_aligned_malloc((size_t)c,(size_t)a);
    if(!base) { rollback_unconstructed(r); return S0_NULL; }
    h=(S0Header *)((char *)base+p-64);
    h->magic=MAGIC; h->generation=r->generation; h->base=(uint64_t)(uintptr_t)base;
    h->requested=r->requested; h->charged=c; h->alignment=r->alignment;
    h->site=r->row+1; h->phase=r->domain->rows[r->row].phase; h->flags=0;
    h->owner_domain=(uint64_t)(uintptr_t)r->domain;
    result=mark_backed(r); if(result) { _aligned_free(base); return result; }
    *out=(char *)base+p; r->state=3; return S0_OK;
}
int free_original(S0Domain *d,uint64_t g,void *pointer) {
    S0Header h; int valid;
    if(!pointer) return S0_INVALID;
    h=*((S0Header *)pointer-1); /* valid, exclusively owned internal pointer only */
    AcquireSRWLockExclusive(&d->lock);
    valid=h.magic==MAGIC && h.owner_domain==(uint64_t)(uintptr_t)d && h.generation==g && d->generation==g && h.site>=1 && h.site<=4;
    if(!valid) d->poisoned=1;
    ReleaseSRWLockExclusive(&d->lock);
    if(!valid) return S0_POISON;
    if(d->free_hook) d->free_hook(d->hook_context,0);
    _aligned_free((void *)(uintptr_t)h.base);
    if(d->free_hook) d->free_hook(d->hook_context,1);
    return credit(d,g,h.site-1,h.charged,0);
}
int reallocate_original(S0Domain *d,uint64_t g,void *old,uint32_t site,uint16_t phase,uint64_t n,uint64_t a,void **out) {
    S0Header h; S0Request r; void *next; uint64_t copied; int result;
    *out=NULL; if(!old) return S0_INVALID;
    h=*((S0Header *)old-1);
    if(h.magic!=MAGIC || h.owner_domain!=(uint64_t)(uintptr_t)d || h.generation!=g) return S0_INVALID;
    result=reserve_request(d,g,site,phase,n,a,&r); if(result) return result;
    result=commit_pointer(&r,&next); if(result) return result;
    copied=h.requested<n?h.requested:n; memcpy(next,old,(size_t)copied);
    result=free_original(d,g,old); if(result) { /* pin both on invariant failure */ return result; }
    AcquireSRWLockExclusive(&d->lock);
    if(UINT64_MAX-d->copied<copied) { d->poisoned=1; result=S0_POISON; } else d->copied+=copied;
    ReleaseSRWLockExclusive(&d->lock); *out=next; return result;
}
int s0_create_direct(S0Request *r) {
    int result;
    if(r->state!=1 || !r->domain->rows[r->row].direct) return S0_INVALID;
    r->direct_pointer=InterlockedExchange(&r->domain->force_null,0)?NULL:malloc((size_t)r->requested);
    if(!r->direct_pointer) { /* simulated dependency has completed null cleanup */ rollback_unconstructed(r); return S0_NULL; }
    result=mark_backed(r); if(!result) r->state=2; return result;
}
int s0_free_direct(S0Request *r) {
    int result; S0Domain *d;
    if(r->state!=2 || !r->direct_pointer) return S0_INVALID;
    d=r->domain;
    AcquireSRWLockExclusive(&d->lock);
    if(d->generation!=r->generation || r->row>=4 || !d->rows[r->row].direct) {
        d->poisoned=1; ReleaseSRWLockExclusive(&d->lock); return S0_POISON;
    }
    ReleaseSRWLockExclusive(&d->lock);
    if(r->domain->free_hook) r->domain->free_hook(r->domain->hook_context,0);
    free(r->direct_pointer);
    if(r->domain->free_hook) r->domain->free_hook(r->domain->hook_context,1);
    result=credit(r->domain,r->generation,r->row,r->charged,0); r->direct_pointer=NULL; r->state=3; return result;
}
S0Snapshot s0_snapshot(S0Domain *d) {
    S0Snapshot s; AcquireSRWLockShared(&d->lock);
    s.bytes=d->bytes; s.count=d->count; s.pending=d->pending; s.copied=d->copied; s.poisoned=d->poisoned;
    ReleaseSRWLockShared(&d->lock); return s;
}
int s0_finish(S0Domain *d,uint64_t g) {
    int result; AcquireSRWLockExclusive(&d->lock);
    if(d->generation!=g || d->bytes || d->count || d->pending) d->poisoned=1;
    result=d->poisoned?S0_POISON:S0_OK;
    ReleaseSRWLockExclusive(&d->lock); return result;
}
size_t s0_fixed_bytes(void) {
    /* Include all compiled frozen fixture tables, not just the selected table. */
    return sizeof(S0Domain)+sizeof(schedule)+sizeof(primitive)+sizeof(row_bytes_fixture)+sizeof(row_count_fixture);
}

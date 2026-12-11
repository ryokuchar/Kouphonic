#include "kp_indexes.h"
#include "kp_demux_tables.h"
#include "kp_stream_objects.h"
/*
 * default memory allocator for libavutil
 * Copyright (c) 2002 Fabrice Bellard
 *
 * This file is part of FFmpeg.
 *
 * FFmpeg is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Lesser General Public
 * License as published by the Free Software Foundation; either
 * version 2.1 of the License, or (at your option) any later version.
 *
 * FFmpeg is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * Lesser General Public License for more details.
 *
 * You should have received a copy of the GNU Lesser General Public
 * License along with FFmpeg; if not, write to the Free Software
 * Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA
 */

/**
 * @file
 * default memory allocator for libavutil
 */

#define _XOPEN_SOURCE 600

#include "config.h"

#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdatomic.h>
#include <string.h>
#if HAVE_MALLOC_H
#include <malloc.h>
#endif

#include "attributes.h"
#include "avassert.h"
#include "dynarray.h"
#include "error.h"
#include "internal.h"
#include "intreadwrite.h"
#include "macros.h"
#include "mem.h"

#ifdef MALLOC_PREFIX

#define malloc         AV_JOIN(MALLOC_PREFIX, malloc)
#define memalign       AV_JOIN(MALLOC_PREFIX, memalign)
#define posix_memalign AV_JOIN(MALLOC_PREFIX, posix_memalign)
#define realloc        AV_JOIN(MALLOC_PREFIX, realloc)
#define free           AV_JOIN(MALLOC_PREFIX, free)

void *malloc(size_t size);
void *memalign(size_t align, size_t size);
int   posix_memalign(void **ptr, size_t align, size_t size);
void *realloc(void *ptr, size_t size);
void  free(void *ptr);

#endif /* MALLOC_PREFIX */

#define ALIGN (HAVE_SIMD_ALIGN_64 ? 64 : (HAVE_SIMD_ALIGN_32 ? 32 : 16))

#define FF_MEMORY_POISON 0x2a

/* NOTE: if you want to override these functions with your own
 * implementations (not recommended) you have to link libav* as
 * dynamic libraries and remove -Wl,-Bsymbolic from the linker flags.
 * Note that this will cost performance. */

static atomic_size_t max_alloc_size = INT_MAX;

void av_max_alloc(size_t max){
    atomic_store_explicit(&max_alloc_size, max, memory_order_relaxed);
}

static int size_mult(size_t a, size_t b, size_t *r)
{
    size_t t;

#if (!defined(__INTEL_COMPILER) && AV_GCC_VERSION_AT_LEAST(5,1)) || AV_HAS_BUILTIN(__builtin_mul_overflow)
    if (__builtin_mul_overflow(a, b, &t))
        return AVERROR(EINVAL);
#else
    t = a * b;
    /* Hack inspired from glibc: don't try the division if nelem and elsize
     * are both less than sqrt(SIZE_MAX). */
    if ((a | b) >= ((size_t)1 << (sizeof(size_t) * 4)) && a && t / a != b)
        return AVERROR(EINVAL);
#endif
    *r = t;
    return 0;
}

static void *kp_raw_malloc(size_t size)
{
    void *ptr = NULL;

    if (size > atomic_load_explicit(&max_alloc_size, memory_order_relaxed))
        return NULL;

#if HAVE_POSIX_MEMALIGN
    if (size) //OS X on SDK 10.6 has a broken posix_memalign implementation
    if (posix_memalign(&ptr, ALIGN, size))
        ptr = NULL;
#elif HAVE_ALIGNED_MALLOC
    ptr = _aligned_malloc(size, ALIGN);
#elif HAVE_MEMALIGN
#ifndef __DJGPP__
    ptr = memalign(ALIGN, size);
#else
    ptr = memalign(size, ALIGN);
#endif
    /* Why 64?
     * Indeed, we should align it:
     *   on  4 for 386
     *   on 16 for 486
     *   on 32 for 586, PPro - K6-III
     *   on 64 for K7 (maybe for P3 too).
     * Because L1 and L2 caches are aligned on those values.
     * But I don't want to code such logic here!
     */
    /* Why 32?
     * For AVX ASM. SSE / NEON needs only 16.
     * Why not larger? Because I did not see a difference in benchmarks ...
     */
    /* benchmarks with P3
     * memalign(64) + 1          3071, 3051, 3032
     * memalign(64) + 2          3051, 3032, 3041
     * memalign(64) + 4          2911, 2896, 2915
     * memalign(64) + 8          2545, 2554, 2550
     * memalign(64) + 16         2543, 2572, 2563
     * memalign(64) + 32         2546, 2545, 2571
     * memalign(64) + 64         2570, 2533, 2558
     *
     * BTW, malloc seems to do 8-byte alignment by default here.
     */
#else
    ptr = malloc(size);
#endif
    if(!ptr && !size) {
        size = 1;
        ptr= av_malloc(1);
    }
#if CONFIG_MEMORY_POISONING
    if (ptr)
        memset(ptr, FF_MEMORY_POISON, size);
#endif
    return ptr;
}

static void *kp_raw_realloc(void *ptr, size_t size)
{
    void *ret;
    if (size > atomic_load_explicit(&max_alloc_size, memory_order_relaxed))
        return NULL;

#if HAVE_ALIGNED_MALLOC
    ret = _aligned_realloc(ptr, size + !size, ALIGN);
#else
    ret = realloc(ptr, size + !size);
#endif
#if CONFIG_MEMORY_POISONING
    if (ret && !ptr)
        memset(ret, FF_MEMORY_POISON, size);
#endif
    return ret;
}

void *av_realloc_f(void *ptr, size_t nelem, size_t elsize)
{
    size_t size;
    void *r;

    if (size_mult(elsize, nelem, &size)) {
        av_free(ptr);
        return NULL;
    }
    r = av_realloc(ptr, size);
    if (!r)
        av_free(ptr);
    return r;
}

int av_reallocp(void *ptr, size_t size)
{
    void *val;

    if (!size) {
        av_freep(ptr);
        return 0;
    }

    memcpy(&val, ptr, sizeof(val));
    val = av_realloc(val, size);

    if (!val) {
        av_freep(ptr);
        return AVERROR(ENOMEM);
    }

    memcpy(ptr, &val, sizeof(val));
    return 0;
}

void *av_malloc_array(size_t nmemb, size_t size)
{
    size_t result;
    if (size_mult(nmemb, size, &result) < 0)
        return NULL;
    return av_malloc(result);
}

void *av_realloc_array(void *ptr, size_t nmemb, size_t size)
{
    size_t result;
    if (size_mult(nmemb, size, &result) < 0)
        return NULL;
    return av_realloc(ptr, result);
}

int av_reallocp_array(void *ptr, size_t nmemb, size_t size)
{
    void *val;

    memcpy(&val, ptr, sizeof(val));
    val = av_realloc_f(val, nmemb, size);
    memcpy(ptr, &val, sizeof(val));
    if (!val && nmemb && size)
        return AVERROR(ENOMEM);

    return 0;
}

static void kp_raw_free(void *ptr)
{
#if HAVE_ALIGNED_MALLOC
    _aligned_free(ptr);
#else
    free(ptr);
#endif
}

#include "kp_heap.c"

void av_freep(void *arg)
{
    void *val;

    memcpy(&val, arg, sizeof(val));
    memcpy(arg, &(void *){ NULL }, sizeof(val));
    av_free(val);
}

void *av_mallocz(size_t size)
{
    void *ptr = av_malloc(size);
    if (ptr)
        memset(ptr, 0, size);
    return ptr;
}

void *av_calloc(size_t nmemb, size_t size)
{
    size_t result;
    if (size_mult(nmemb, size, &result) < 0)
        return NULL;
    return av_mallocz(result);
}

char *av_strdup(const char *s)
{
    char *ptr = NULL;
    if (s) {
        size_t len = strlen(s) + 1;
        ptr = av_realloc(NULL, len);
        if (ptr)
            memcpy(ptr, s, len);
    }
    return ptr;
}

char *av_strndup(const char *s, size_t len)
{
    char *ret = NULL, *end;

    if (!s)
        return NULL;

    end = memchr(s, 0, len);
    if (end)
        len = end - s;

    ret = av_realloc(NULL, len + 1);
    if (!ret)
        return NULL;

    memcpy(ret, s, len);
    ret[len] = 0;
    return ret;
}

void *av_memdup(const void *p, size_t size)
{
    void *ptr = NULL;
    if (p) {
        ptr = av_malloc(size);
        if (ptr)
            memcpy(ptr, p, size);
    }
    return ptr;
}

int av_dynarray_add_nofree(void *tab_ptr, int *nb_ptr, void *elem)
{
    void **tab;
    memcpy(&tab, tab_ptr, sizeof(tab));

    FF_DYNARRAY_ADD(INT_MAX, sizeof(*tab), tab, *nb_ptr, {
        tab[*nb_ptr] = elem;
        memcpy(tab_ptr, &tab, sizeof(tab));
    }, {
        return AVERROR(ENOMEM);
    });
    return 0;
}

void av_dynarray_add(void *tab_ptr, int *nb_ptr, void *elem)
{
    void **tab;
    memcpy(&tab, tab_ptr, sizeof(tab));

    FF_DYNARRAY_ADD(INT_MAX, sizeof(*tab), tab, *nb_ptr, {
        tab[*nb_ptr] = elem;
        memcpy(tab_ptr, &tab, sizeof(tab));
    }, {
        *nb_ptr = 0;
        av_freep(tab_ptr);
    });
}

void *av_dynarray2_add(void **tab_ptr, int *nb_ptr, size_t elem_size,
                       const uint8_t *elem_data)
{
    uint8_t *tab_elem_data = NULL;

    FF_DYNARRAY_ADD(INT_MAX, elem_size, *tab_ptr, *nb_ptr, {
        tab_elem_data = (uint8_t *)*tab_ptr + (*nb_ptr) * elem_size;
        if (elem_data)
            memcpy(tab_elem_data, elem_data, elem_size);
        else if (CONFIG_MEMORY_POISONING)
            memset(tab_elem_data, FF_MEMORY_POISON, elem_size);
    }, {
        av_freep(tab_ptr);
        *nb_ptr = 0;
    });
    return tab_elem_data;
}

static void fill16(uint8_t *dst, int len)
{
    uint32_t v = AV_RN16(dst - 2);

    v |= v << 16;

    while (len >= 4) {
        AV_WN32(dst, v);
        dst += 4;
        len -= 4;
    }

    while (len--) {
        *dst = dst[-2];
        dst++;
    }
}

static void fill24(uint8_t *dst, int len)
{
#if HAVE_BIGENDIAN
    uint32_t v = AV_RB24(dst - 3);
    uint32_t a = v << 8  | v >> 16;
    uint32_t b = v << 16 | v >> 8;
    uint32_t c = v << 24 | v;
#else
    uint32_t v = AV_RL24(dst - 3);
    uint32_t a = v       | v << 24;
    uint32_t b = v >> 8  | v << 16;
    uint32_t c = v >> 16 | v << 8;
#endif

    while (len >= 12) {
        AV_WN32(dst,     a);
        AV_WN32(dst + 4, b);
        AV_WN32(dst + 8, c);
        dst += 12;
        len -= 12;
    }

    if (len >= 4) {
        AV_WN32(dst, a);
        dst += 4;
        len -= 4;
    }

    if (len >= 4) {
        AV_WN32(dst, b);
        dst += 4;
        len -= 4;
    }

    while (len--) {
        *dst = dst[-3];
        dst++;
    }
}

static void fill32(uint8_t *dst, int len)
{
    uint32_t v = AV_RN32(dst - 4);

#if HAVE_FAST_64BIT
    uint64_t v2= v + ((uint64_t)v<<32);
    while (len >= 32) {
        AV_WN64(dst   , v2);
        AV_WN64(dst+ 8, v2);
        AV_WN64(dst+16, v2);
        AV_WN64(dst+24, v2);
        dst += 32;
        len -= 32;
    }
#endif

    while (len >= 4) {
        AV_WN32(dst, v);
        dst += 4;
        len -= 4;
    }

    while (len--) {
        *dst = dst[-4];
        dst++;
    }
}

void av_memcpy_backptr(uint8_t *dst, int back, int cnt)
{
    const uint8_t *src = &dst[-back];
    if (!back)
        return;

    if (back == 1) {
        memset(dst, *src, cnt);
    } else if (back == 2) {
        fill16(dst, cnt);
    } else if (back == 3) {
        fill24(dst, cnt);
    } else if (back == 4) {
        fill32(dst, cnt);
    } else {
        if (cnt >= 16) {
            int blocklen = back;
            while (cnt > blocklen) {
                memcpy(dst, src, blocklen);
                dst       += blocklen;
                cnt       -= blocklen;
                blocklen <<= 1;
            }
            memcpy(dst, src, cnt);
            return;
        }
        if (cnt >= 8) {
            AV_COPY32U(dst,     src);
            AV_COPY32U(dst + 4, src + 4);
            src += 8;
            dst += 8;
            cnt -= 8;
        }
        if (cnt >= 4) {
            AV_COPY32U(dst, src);
            src += 4;
            dst += 4;
            cnt -= 4;
        }
        if (cnt >= 2) {
            AV_COPY16U(dst, src);
            src += 2;
            dst += 2;
            cnt -= 2;
        }
        if (cnt)
            *dst = *src;
    }
}

void *av_fast_realloc(void *ptr, unsigned int *size, size_t min_size)
{
    size_t max_size;

    if (min_size <= *size)
        return ptr;

    max_size = atomic_load_explicit(&max_alloc_size, memory_order_relaxed);
    /* *size is an unsigned, so the real maximum is <= UINT_MAX. */
    max_size = FFMIN(max_size, UINT_MAX);

    if (min_size > max_size) {
        *size = 0;
        return NULL;
    }

    min_size = FFMIN(max_size, FFMAX(min_size + min_size / 16 + 32, min_size));

    ptr = av_realloc(ptr, min_size);
    /* we could set this to the unmodified min_size but this is safer
     * if the user lost the ptr and uses NULL now
     */
    if (!ptr)
        min_size = 0;

    *size = min_size;

    return ptr;
}

#include "kp_fast_scratch.h"
static inline int fast_malloc(void *ptr, unsigned int *size, size_t min_size, int zero_realloc,
                              KPFastScratchEventV1 event, void *opaque, uint32_t *serial)
{
    size_t max_size;
    void *val;
    unsigned next = 0, previous = event ? *serial : 0;
    unsigned previous_size = *size;

    memcpy(&val, ptr, sizeof(val));
    if (event && event(opaque, previous | 1, (uintptr_t)val, *size))
        return AVERROR(ENOMEM);
    if (min_size <= *size) {
        av_assert0(val || !min_size);
        return 0;
    }

    max_size = atomic_load_explicit(&max_alloc_size, memory_order_relaxed);
    /* *size is an unsigned, so the real maximum is <= UINT_MAX. */
    max_size = FFMIN(max_size, UINT_MAX);

    if (min_size > max_size) {
        uintptr_t original = (uintptr_t)val;
        av_freep(ptr);
        *size = 0;
        if (event) { *serial = 0; if (original) event(opaque,previous|6,original,previous_size); }
        return AVERROR(ENOMEM);
    }
    min_size = FFMIN(max_size, FFMAX(min_size + min_size / 16 + 32, min_size));
    if (event) {
        next = event(opaque, 2, 0, min_size);
        if (next < 256) return AVERROR(ENOMEM);
    }
    {
    uintptr_t original = (uintptr_t)val;
    av_freep(ptr);
    if (event) {
        *size = 0; *serial = 0;
        if (original && event(opaque,previous|6,original,previous_size)) {
            event(opaque,next|4,0,min_size); return AVERROR(ENOMEM);
        }
    }
    }
    val = zero_realloc ? av_mallocz(min_size) : av_malloc(min_size);
    if (event && !val) { event(opaque,next|4,0,min_size); return AVERROR(ENOMEM); }
    if (event && event(opaque,next|3,(uintptr_t)val,min_size)) {
        uintptr_t original = (uintptr_t)val; av_free(val);
        event(opaque,next|5,original,min_size); return AVERROR(ENOMEM);
    }
    memcpy(ptr, &val, sizeof(val));
    if (!val)
        min_size = 0;
    *size = min_size;
    if (event) *serial = next;
    return 0;
}

int kp_fast_malloc_owned_v1(void *ptr, unsigned *size, size_t minimum,
                          KPFastScratchEventV1 event, void *opaque, uint32_t *serial)
{
    if (!ptr || !size || !event || !serial) return AVERROR(EINVAL);
    return fast_malloc(ptr,size,minimum,0,event,opaque,serial);
}

void av_fast_malloc(void *ptr, unsigned int *size, size_t min_size)
{
    fast_malloc(ptr, size, min_size, 0, NULL, NULL, NULL);
}

void av_fast_mallocz(void *ptr, unsigned int *size, size_t min_size)
{
    fast_malloc(ptr, size, min_size, 1, NULL, NULL, NULL);
}

int av_size_mult(size_t a, size_t b, size_t *r)
{
    return size_mult(a, b, r);
}

void *kp_stream_alloc_v1(KPBufferPoolCapabilityV1 c,uint32_t site,uint32_t root,uintptr_t parent,size_t base)
{
 uint32_t key;uint8_t *p;KPStreamTicketV1 saved;
 const size_t request=base+sizeof(saved);
 if(!c.event||!c.ledger||!base||request<base)return NULL;
 key=c.event(c.ledger,c.generation,c.nonce,c.parent,site,root|2,parent,request);
 if(!key||(key&255U))return NULL;
 p=av_mallocz(request);if(!p){c.event(c.ledger,c.generation,c.nonce,c.parent,site,key|4,0,request);return NULL;}
 saved=(KPStreamTicketV1){c,key,root};*(KPStreamTicketV1*)(p+base)=saved;
 if(c.event(c.ledger,c.generation,c.nonce,c.parent,site,key|3,(uintptr_t)p,request)){
  uintptr_t original=(uintptr_t)p;av_free(p);c.event(c.ledger,c.generation,c.nonce,c.parent,site,key|5,original,request);return NULL;
 }
 return p;
}
KPStreamTicketV1 kp_stream_snapshot_v1(const void *p,size_t base)
{return *(const KPStreamTicketV1*)((const uint8_t*)p+base);}
void kp_stream_credit_v1(KPStreamTicketV1 s,uint32_t site,uintptr_t original,size_t base)
{s.capability.event(s.capability.ledger,s.capability.generation,s.capability.nonce,s.capability.parent,site,s.serial|6,original,base+sizeof(s));}

/* No variable-data footer: record the exact original request in the host row.
 * A successful realloc consumes its predecessor even at the same address. */
static uint32_t kp_demux_event(KPBufferPoolCapabilityV1 c,uint32_t s,uint32_t a,uintptr_t p,size_t b)
{return c.event(c.ledger,c.generation,c.nonce,c.parent,s,a,p,b);}
static void *kp_demux_alloc(KPBufferPoolCapabilityV1 c,uint32_t site,void *prior,size_t bytes,int reallocating)
{
 uint32_t old=0,key;void *p;uintptr_t original=(uintptr_t)prior;
 if(!c.event)return reallocating?av_realloc(prior,bytes):av_malloc(bytes);
 if(prior){old=kp_demux_event(c,site,8,original,0);if(!old||(old&255U))return NULL;}
 key=kp_demux_event(c,site,old|2,original,bytes?bytes:1);if(!key||(key&255U))return NULL;
 p=reallocating?av_realloc(prior,bytes):av_malloc(bytes);
 if(!p){kp_demux_event(c,site,key|4,0,bytes?bytes:1);return NULL;}
 uint32_t failed=kp_demux_event(c,site,key|3,(uintptr_t)p,bytes?bytes:1);
 if(old)kp_demux_event(c,site,old|7,original,0);
 /* Realloc's predecessor is already consumed. Preserve its returned successor
  * for original native cleanup even when accounting refuses commit/credit. */
 if(failed&&!old){uintptr_t allocated=(uintptr_t)p;av_free(p);kp_demux_event(c,site,key|5,allocated,0);return NULL;}
 return p;
}
void *kp_demux_malloc_array_v1(KPBufferPoolCapabilityV1 c,uint32_t site,size_t n,size_t size)
{size_t bytes;if(size_mult(n,size,&bytes)<0)return NULL;return kp_demux_alloc(c,site,NULL,bytes,0);}
void *kp_demux_realloc_array_v1(KPBufferPoolCapabilityV1 c,uint32_t site,void *p,size_t n,size_t size)
{size_t bytes;if(size_mult(n,size,&bytes)<0)return NULL;return kp_demux_alloc(c,site,p,bytes,1);}
void *kp_demux_fast_realloc_v1(KPBufferPoolCapabilityV1 c,uint32_t site,void *ptr,unsigned int *size,size_t min_size)
{
 size_t max_size;if(!c.event)return av_fast_realloc(ptr,size,min_size);
 if(min_size<=*size)return ptr;
 max_size=FFMIN(atomic_load_explicit(&max_alloc_size,memory_order_relaxed),UINT_MAX);
 if(min_size>max_size){*size=0;return NULL;}
 min_size=FFMIN(max_size,FFMAX(min_size+min_size/16+32,min_size));
 ptr=kp_demux_alloc(c,site,ptr,min_size,1);*size=ptr?min_size:0;return ptr;
}
void kp_demux_free_v1(KPBufferPoolCapabilityV1 c,uint32_t site,void *p)
{
 uintptr_t original=(uintptr_t)p;uint32_t key=0;if(!p)return;
 if(c.event)key=kp_demux_event(c,site,8,original,0);
 av_free(p);
 if(c.event)kp_demux_event(c,site,(key&~255U)|((key&255U)==1?5:6),original,0);
}
void kp_demux_freep_v1(KPBufferPoolCapabilityV1 c,uint32_t site,void *arg)
{void *p;memcpy(&p,arg,sizeof(p));memset(arg,0,sizeof(p));kp_demux_free_v1(c,site,p);}

/* Every callback uses native stack POD, never FFmpeg public structure copies. */
int kp_idx_call_v1(KPBufferPoolCapabilityV1 c,KPIndexMessageV1 *m)
{if(!c.event)return 0;return c.event(c.ledger,c.generation,c.nonce,c.parent,KI_SITE,0,(uintptr_t)m,sizeof(*m));}
static KPIndexMessageV1 idx_msg(unsigned op,unsigned kind,uint64_t owner,unsigned role,uint64_t scope)
{return (KPIndexMessageV1){.size=sizeof(KPIndexMessageV1),.version=1,.op=op,.kind=kind,.owner=owner,.role=role,.scope=scope};}
static int idx_prepare(KPBufferPoolCapabilityV1 c,unsigned kind,uint64_t owner,unsigned role,uint64_t scope,uint64_t id,void *p,KPIndexMessageV1 *saved,int cleanup)
{*saved=idx_msg(KI_PREPARE,kind,owner,role,scope);saved->id=id;saved->pointer=(uintptr_t)p;saved->flags=cleanup?KI_CLEANUP:0;return p?kp_idx_call_v1(c,saved):0;}
static void idx_work(KPBufferPoolCapabilityV1 c,KPIndexMessageV1 m,uint64_t id,uint64_t txn,unsigned flags,uintptr_t a,uintptr_t b)
{m.op=KI_WORK;m.id=id;m.txn=txn;m.flags=flags;m.aux=a;m.other=b;m.native_error=AVERROR(ENOMEM);kp_idx_call_v1(c,&m);}
static int idx_credit(KPBufferPoolCapabilityV1 c,KPIndexMessageV1 old,unsigned op,unsigned outcome,uint64_t txn)
{old.op=op;old.outcome=outcome;old.txn=txn;return kp_idx_call_v1(c,&old);}
static void idx_end(KPBufferPoolCapabilityV1 c,KPIndexMessageV1 m)
{m.op=KI_TXN_END;kp_idx_call_v1(c,&m);}
/* mode distinguishes true realloc destruction from this one local-discard site. */
static void *idx_allocate(KPBufferPoolCapabilityV1 c,unsigned kind,uint64_t owner,unsigned role,uint64_t scope,void *prior,size_t request,unsigned mode,int *error,KPIndexMessageV1 *old_saved)
{
 KPIndexMessageV1 old,m;void *p;int rc;*error=0;
 if(idx_prepare(c,kind,owner,role,scope,0,prior,&old,0)){*error=AVERROR(EINVAL);return NULL;}
 m=idx_msg(KI_RESERVE,kind,owner,role,scope);m.flags=mode|(scope?KI_EDIT_NEW:0);m.prior=old.id;m.pointer=(uintptr_t)prior;m.bytes=request;m.old_bytes=old.bytes;
 if(request>atomic_load_explicit(&max_alloc_size,memory_order_relaxed)){
  idx_work(c,m,0,0,mode|KI_NOALLOC|KI_TOO_BIG,request,atomic_load_explicit(&max_alloc_size,memory_order_relaxed));
  if(prior&&(mode==KI_DESTRUCTIVE||mode==KI_DISCARD_NULL)){av_free(prior);idx_credit(c,old,KI_CONSUME,2,0);}
  *error=AVERROR(ENOMEM);return NULL;
 }
 rc=kp_idx_call_v1(c,&m);
 if(rc){
  if(!(rc&KI_AUTHORIZED_REJECTION)){*error=AVERROR(EINVAL);return NULL;}
  /* A refused/stale request never authorizes a foreign free. Recheck the
   * saved old identity before destructive owned failure cleanup. */
  if(prior&&(mode==KI_DESTRUCTIVE||mode==KI_DISCARD_NULL)){
   KPIndexMessageV1 check=old;check.op=KI_CHECK;check.flags=KI_CLEANUP;
   if(!kp_idx_call_v1(c,&check)){av_free(prior);idx_credit(c,old,KI_CONSUME,3,0);}else{*error=AVERROR(EINVAL);return NULL;}
  }
  *error=AVERROR_EXTERNAL;return NULL;
 }
 if(old_saved)*old_saved=old;
 p=(mode==KI_MALLOC||mode==KI_FRESH)?av_malloc(request):av_realloc(prior,request);
 if(!p){
  if(request)idx_work(c,m,m.id,m.txn,mode,0,0);
  if(prior&&(mode==KI_DESTRUCTIVE||mode==KI_DISCARD_NULL)){av_free(prior);idx_credit(c,old,KI_CONSUME,2,m.txn);}
  KPIndexMessageV1 rollback=m;rollback.op=KI_ROLLBACK;rollback.pointer=0;kp_idx_call_v1(c,&rollback);idx_end(c,m);
  *error=request?AVERROR(ENOMEM):0;return NULL;
 }
 KPIndexMessageV1 commit=m;commit.op=KI_COMMIT;commit.pointer=(uintptr_t)p;
 if(kp_idx_call_v1(c,&commit))*error=AVERROR_EXTERNAL;
 if(prior&&mode!=KI_FRESH){if(idx_credit(c,old,KI_CONSUME,1,m.txn))*error=AVERROR_EXTERNAL;idx_end(c,m);}
 else if(!prior)idx_end(c,m);
 if(old_saved){old_saved->txn=m.txn;old_saved->flags=mode;}
 return p;
}
void *kp_idx_fast_v1(KPBufferPoolCapabilityV1 c,uint32_t kind,uint64_t owner,uint32_t role,uint64_t scope,void *p,unsigned *size,size_t min_size,int *error)
{
 size_t max_size;*error=0;if(!c.event)return av_fast_realloc(p,size,min_size);
 if(min_size<=*size){
  KPIndexMessageV1 saved;if(p){if(idx_prepare(c,kind,owner,role,scope,0,p,&saved,0))*error=AVERROR_EXTERNAL;else{saved.op=KI_CHECK;if(kp_idx_call_v1(c,&saved))*error=AVERROR_EXTERNAL;}}
  return p;
 }
 max_size=FFMIN(atomic_load_explicit(&max_alloc_size,memory_order_relaxed),UINT_MAX);
 if(min_size>max_size){KPIndexMessageV1 m=idx_msg(KI_WORK,kind,owner,role,scope);m.bytes=min_size;idx_work(c,m,0,0,KI_REALLOC|KI_NOALLOC|KI_TOO_BIG,min_size,max_size);*size=0;*error=AVERROR(ENOMEM);return NULL;}
 min_size=FFMIN(max_size,FFMAX(min_size+min_size/16+32,min_size));
 p=idx_allocate(c,kind,owner,role,scope,p,min_size,KI_REALLOC,error,NULL);if(*error!=AVERROR(EINVAL))*size=p?min_size:0;return p;
}
int kp_idx_reallocp_v1(KPBufferPoolCapabilityV1 c,uint32_t kind,uint64_t owner,void *arg,size_t n,size_t size)
{
 void *old,*p;size_t request;int error=0;memcpy(&old,arg,sizeof(old));
 if(!c.event)return av_reallocp_array(arg,n,size);
 if(size_mult(n,size,&request)<0){
  KPIndexMessageV1 saved,m=idx_msg(KI_WORK,kind,owner,KI_CURRENT,0);
  if(idx_prepare(c,kind,owner,KI_CURRENT,0,0,old,&saved,0))return AVERROR_EXTERNAL;
  m.prior=saved.id;m.pointer=(uintptr_t)old;idx_work(c,m,0,0,KI_DESTRUCTIVE|KI_NOALLOC|KI_OVERFLOW,n,size);
  p=NULL;memcpy(arg,&p,sizeof(p));if(old){av_free(old);idx_credit(c,saved,KI_CONSUME,2,0);}return AVERROR(ENOMEM);
 }
 p=idx_allocate(c,kind,owner,KI_CURRENT,0,old,request,KI_DESTRUCTIVE,&error,NULL);if(error==AVERROR(EINVAL))return AVERROR_EXTERNAL;memcpy(arg,&p,sizeof(p));
 return error?error:(!p&&n&&size?AVERROR(ENOMEM):0);
}
int kp_idx_fresh_v1(KPBufferPoolCapabilityV1 c,uint32_t kind,uint64_t owner,void *field,void *alias,unsigned *capacity,size_t n,size_t element,int fast)
{
 void *old,*p;size_t bytes;int error=0;KPIndexMessageV1 saved;memcpy(&old,field,sizeof(old));
 if(size_mult(n,element,&bytes)<0){if(c.event){KPIndexMessageV1 m=idx_msg(KI_WORK,kind,owner,KI_CURRENT,0);idx_work(c,m,0,0,KI_FRESH|KI_NOALLOC|KI_OVERFLOW,n,element);}return AVERROR(ENOMEM);}
 if(!c.event){p=fast?av_fast_realloc(NULL,capacity,bytes):av_malloc(bytes);memcpy(field,&p,sizeof(p));if(p&&alias)memcpy(alias,&p,sizeof(p));return p?0:AVERROR(ENOMEM);}
 if(fast){
  size_t max_size=FFMIN(atomic_load_explicit(&max_alloc_size,memory_order_relaxed),UINT_MAX);
  if(bytes<=*capacity||bytes>max_size){KPIndexMessageV1 m=idx_msg(KI_WORK,kind,owner,KI_CURRENT,0);m.bytes=bytes;idx_work(c,m,0,0,KI_FRESH|KI_NOALLOC|(bytes>*capacity?KI_TOO_BIG:KI_NOOP_NULL),bytes,bytes>*capacity?max_size:*capacity);if(bytes>*capacity)*capacity=0;return AVERROR(ENOMEM);}
  bytes=FFMIN(max_size,FFMAX(bytes+bytes/16+32,bytes));
 }
 p=idx_allocate(c,kind,owner,KI_CURRENT,0,old,bytes,KI_FRESH,&error,&saved);
 if(fast)*capacity=p?bytes:0;
 if(!p)return error?error:AVERROR(ENOMEM); /* old principal/cursor retained */
 memcpy(field,&p,sizeof(p));if(alias)memcpy(alias,&p,sizeof(p));
 if(old){saved.role=KI_REPLACED;av_free(old);if(idx_credit(c,saved,KI_FREE,1,saved.txn))error=AVERROR_EXTERNAL;KPIndexMessageV1 end=idx_msg(KI_TXN_END,kind,owner,KI_CURRENT,0);end.txn=saved.txn;idx_end(c,end);}
 return error;
}
void *kp_idx_duration_v1(KPBufferPoolCapabilityV1 c,uint64_t owner,uint64_t scope,void *p,size_t bytes,int *error)
{
 void *next;
 if(!c.event){*error=0;return av_realloc(p,bytes);}
 next=idx_allocate(c,KI_DURATION,owner,KI_LOCAL,scope,p,bytes,KI_DISCARD_NULL,error,NULL);
 /* Private EINVAL means preparation/reservation rejected without consuming
  * the old allocation. Keep it in the caller's cleanup-visible local. Actual
  * destructive NULL and validated destructive refusal still return NULL. */
 return *error==AVERROR(EINVAL)?p:next;
}
int kp_idx_free_v1(KPBufferPoolCapabilityV1 c,uint32_t kind,uint64_t owner,uint32_t role,uint64_t scope,uint64_t id,void *p)
{KPIndexMessageV1 old;if(!p)return 0;if(!c.event){av_free(p);return 0;}if(idx_prepare(c,kind,owner,role,scope,id,p,&old,1))return AVERROR_EXTERNAL;av_free(p);return idx_credit(c,old,KI_FREE,1,old.txn)?AVERROR_EXTERNAL:0;}
int kp_idx_freep_v1(KPBufferPoolCapabilityV1 c,uint32_t kind,uint64_t owner,uint32_t role,uint64_t scope,void *arg)
{void *p;memcpy(&p,arg,sizeof(p));if(!p)return 0;if(c.event){KPIndexMessageV1 old;if(idx_prepare(c,kind,owner,role,scope,0,p,&old,1))return AVERROR_EXTERNAL;memset(arg,0,sizeof(p));av_free(p);return idx_credit(c,old,KI_FREE,1,old.txn)?AVERROR_EXTERNAL:0;}av_freep(arg);return 0;}

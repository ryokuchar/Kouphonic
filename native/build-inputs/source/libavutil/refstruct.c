/*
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

#include <stdatomic.h>
#include <stdint.h>
#include <string.h>

#include "refstruct.h"
#include "kp_pool.h"
#include "kp_wavpack_pcm.h"
#include "kp_flac_framepool.h"
#include "kp_mov_framepool.h"

#include "avassert.h"
#include "error.h"
#include "macros.h"
#include "mem.h"
#include "mem_internal.h"
#include "thread.h"

#ifndef REFSTRUCT_CHECKED
#ifndef ASSERT_LEVEL
#define ASSERT_LEVEL 0
#endif
#define REFSTRUCT_CHECKED (ASSERT_LEVEL >= 1)
#endif

#if REFSTRUCT_CHECKED
#define ff_assert(cond) av_assert0(cond)
#else
#define ff_assert(cond) ((void)0)
#endif

#define REFSTRUCT_COOKIE AV_NE((uint64_t)MKBETAG('R', 'e', 'f', 'S') << 32 | MKBETAG('t', 'r', 'u', 'c'), \
                               MKTAG('R', 'e', 'f', 'S') | (uint64_t)MKTAG('t', 'r', 'u', 'c') << 32)

#ifndef _MSC_VER
#define REFCOUNT_OFFSET FFALIGN(sizeof(RefCount), FFMAX(ALIGN_64, _Alignof(max_align_t)))
#else
#define REFCOUNT_OFFSET FFALIGN(sizeof(RefCount), ALIGN_64)
#endif

typedef struct RefCount {
    /**
     * An uintptr_t is big enough to hold the address of every reference,
     * so no overflow can happen when incrementing the refcount as long as
     * the user does not throw away references.
     */
    atomic_uintptr_t  refcount;
    AVRefStructOpaque opaque;
    void (*free_cb)(AVRefStructOpaque opaque, void *obj);
    void (*free)(void *ref);
    size_t kp_owner_offset; /* zero for original objects; selected footer offset */

#if REFSTRUCT_CHECKED
    uint64_t cookie;
#endif
} RefCount;

static RefCount *get_refcount(void *obj)
{
    RefCount *ref = (RefCount*)((char*)obj - REFCOUNT_OFFSET);
    ff_assert(ref->cookie == REFSTRUCT_COOKIE);
    return ref;
}

static const RefCount *cget_refcount(const void *obj)
{
    const RefCount *ref = (const RefCount*)((const char*)obj - REFCOUNT_OFFSET);
    ff_assert(ref->cookie == REFSTRUCT_COOKIE);
    return ref;
}

static void *get_userdata(void *buf)
{
    return (char*)buf + REFCOUNT_OFFSET;
}

static void refcount_init(RefCount *ref, AVRefStructOpaque opaque,
                          void (*free_cb)(AVRefStructOpaque opaque, void *obj))
{
    atomic_init(&ref->refcount, 1);
    ref->opaque  = opaque;
    ref->free_cb = free_cb;
    ref->free    = av_free;
    ref->kp_owner_offset = 0;

#if REFSTRUCT_CHECKED
    ref->cookie  = REFSTRUCT_COOKIE;
#endif
}

void *av_refstruct_alloc_ext_c(size_t size, unsigned flags, AVRefStructOpaque opaque,
                               void (*free_cb)(AVRefStructOpaque opaque, void *obj))
{
    void *buf, *obj;

    if (size > SIZE_MAX - REFCOUNT_OFFSET)
        return NULL;
    buf = av_malloc(size + REFCOUNT_OFFSET);
    if (!buf)
        return NULL;
    refcount_init(buf, opaque, free_cb);
    obj = get_userdata(buf);
    if (!(flags & AV_REFSTRUCT_FLAG_NO_ZEROING))
        memset(obj, 0, size);

    return obj;
}


/* Project-private selected refstruct: original prefix/userdata plus immutable
 * footer. Generic prefix alignment/request sizes remain unchanged. */
typedef char kp_refcount_v1[(sizeof(RefCount)==40)?1:-1];
typedef char kp_refcount_offset_v1[(REFCOUNT_OFFSET==64)?1:-1];
typedef char kp_ref_cap_v1[(sizeof(KPBufferPoolCapabilityV1)==40)?1:-1];
static uint32_t kp_ref_event(KPBufferPoolCapabilityV1 p,uint32_t action,uintptr_t pointer,size_t bytes)
{
    return p.event(p.ledger,p.generation,p.nonce,p.parent,10,action,pointer,bytes);
}
int kp_av_refstruct_sizes_v1(size_t size,uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1 || size>UINT32_MAX-REFCOUNT_OFFSET-47) return AVERROR(EINVAL);
    out[2]=sizeof(RefCount);out[3]=REFCOUNT_OFFSET;out[4]=sizeof(KPBufferPoolCapabilityV1);
    out[5]=8;out[6]=REFCOUNT_OFFSET+FFALIGN(size,8)+sizeof(KPBufferPoolCapabilityV1);out[7]=size;
    return 0;
}
static void kp_ref_owned_free(void *ref_)
{
    RefCount *ref=ref_;
    size_t offset=ref->kp_owner_offset;
    KPBufferPoolCapabilityV1 owner=*(KPBufferPoolCapabilityV1*)((char*)ref+offset);
    uintptr_t original=(uintptr_t)ref;
    size_t request=offset+sizeof(owner);
    av_free(ref);
    kp_ref_event(owner,6,original,request);
}
void *kp_av_refstruct_alloc_owned_v1(size_t size,unsigned flags,AVRefStructOpaque opaque,
    void(*free_cb)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1 *input)
{
    KPBufferPoolCapabilityV1 owner;
    RefCount *ref;
    void *obj;
    size_t offset,request;
    /* This bounded interface intentionally retains zeroed-userdata semantics. */
    if (!input || input->size!=sizeof(*input) || input->version!=1 || flags ||
        !input->capability.event || !input->capability.ledger || size>SIZE_MAX-REFCOUNT_OFFSET-47)
        return NULL;
    owner=input->capability;offset=REFCOUNT_OFFSET+FFALIGN(size,8);request=offset+sizeof(owner);
    if (kp_ref_event(owner,2,0,request)) return NULL;
    ref=av_malloc(request);
    if (!ref) {kp_ref_event(owner,4,0,request);return NULL;}
    refcount_init(ref,opaque,free_cb);obj=get_userdata(ref);memset(obj,0,size);
    ref->kp_owner_offset=offset;*(KPBufferPoolCapabilityV1*)((char*)ref+offset)=owner;
    ref->free=kp_ref_owned_free;
    if (kp_ref_event(owner,3,(uintptr_t)ref,request)) {
        uintptr_t original=(uintptr_t)ref;
        /* The original final-unref path performs original content cleanup and
         * free; only the owned final-credit notification is suppressed. */
        ref->free=av_free;av_refstruct_unref(&obj);
        kp_ref_event(owner,5,original,request);return NULL;
    }
    return obj;
}

/* Selected WavPack FramePool: original prefix/payload plus immutable serial.
 * This footer is distinct from the independently owned Opus40-byte footer. */
static uint32_t kp_wv_frame_pool_event(KPWvControlV1 owner,unsigned action,uintptr_t pointer,size_t bytes)
{
    KPBufferPoolCapabilityV1 p=owner.capability;
    return p.event(p.ledger,p.generation,p.nonce,p.parent,70,owner.serial|action,pointer,bytes);
}
int kp_wv_frame_pool_sizes_v1(uint32_t out[12])
{
    if(!out||out[0]!=48||out[1]!=1)return AVERROR(EINVAL);
    _Static_assert(sizeof(KPWvControlV1)==48,"WavPack FramePool footer");
    out[2]=sizeof(RefCount);out[3]=REFCOUNT_OFFSET;out[4]=104;out[5]=sizeof(KPWvControlV1);
    out[6]=REFCOUNT_OFFSET+FFALIGN(out[4],8)+out[5];out[7]=2;out[8]=2*out[6];out[9]=24;out[10]=8;out[11]=0;return 0;
}
static void kp_wv_frame_pool_free(void *ref_)
{
    RefCount *ref=ref_;size_t offset=ref->kp_owner_offset;
    KPWvControlV1 saved=*(KPWvControlV1*)((char*)ref+offset);
    uintptr_t original=(uintptr_t)ref;size_t request=offset+sizeof(saved);
    av_free(ref);kp_wv_frame_pool_event(saved,6,original,request);
}
void *kp_wv_frame_pool_alloc_v1(size_t size,unsigned flags,AVRefStructOpaque opaque,
    void(*free_cb)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1 *input)
{
    KPWvControlV1 owner;RefCount *ref;void *obj;uint32_t key;
    const size_t offset=REFCOUNT_OFFSET+FFALIGN(104,8),request=offset+sizeof(owner);
    if(!input||input->size!=sizeof(*input)||input->version!=1||flags||size!=104||!input->capability.event||!input->capability.ledger)return NULL;
    owner=(KPWvControlV1){input->capability,0};key=kp_wv_frame_pool_event(owner,2,0,request);
    if(!key||(key&255U))return NULL;owner.serial=key;
    ref=av_malloc(request);if(!ref){kp_wv_frame_pool_event(owner,4,0,request);return NULL;}
    refcount_init(ref,opaque,free_cb);obj=get_userdata(ref);memset(obj,0,size);
    ref->kp_owner_offset=offset;*(KPWvControlV1*)((char*)ref+offset)=owner;ref->free=kp_wv_frame_pool_free;
    if(kp_wv_frame_pool_event(owner,3,(uintptr_t)ref,request)){
        uintptr_t original=(uintptr_t)ref;
        /* Original final-unref performs content cleanup and the actual free;
         * suppress only the successful-credit callback on this failed commit. */
        ref->free=av_free;av_refstruct_unref(&obj);kp_wv_frame_pool_event(owner,5,original,request);return NULL;
    }
    return obj;
}

/* Selected FLAC FramePool: original prefix/payload plus immutable serial.
 * This footer is distinct from the independently owned Opus40-byte footer. */
static uint32_t kp_flac_frame_pool_event(KPFlacFramePoolV1 owner,unsigned action,uintptr_t pointer,size_t bytes)
{
    KPBufferPoolCapabilityV1 p=owner.capability;
    return p.event(p.ledger,p.generation,p.nonce,p.parent,73,owner.serial|action,pointer,bytes);
}
int kp_flac_frame_pool_sizes_v1(uint32_t out[12])
{
    if(!out||out[0]!=48||out[1]!=1)return AVERROR(EINVAL);
    _Static_assert(sizeof(KPFlacFramePoolV1)==48,"FLAC FramePool footer");
    out[2]=sizeof(RefCount);out[3]=REFCOUNT_OFFSET;out[4]=104;out[5]=sizeof(KPFlacFramePoolV1);
    out[6]=REFCOUNT_OFFSET+FFALIGN(out[4],8)+out[5];out[7]=2;out[8]=2*out[6];out[9]=24;out[10]=8;out[11]=0;return 0;
}
static void kp_flac_frame_pool_free(void *ref_)
{
    RefCount *ref=ref_;size_t offset=ref->kp_owner_offset;
    KPFlacFramePoolV1 saved=*(KPFlacFramePoolV1*)((char*)ref+offset);
    uintptr_t original=(uintptr_t)ref;size_t request=offset+sizeof(saved);
    av_free(ref);kp_flac_frame_pool_event(saved,6,original,request);
}
void *kp_flac_frame_pool_alloc_v1(size_t size,unsigned flags,AVRefStructOpaque opaque,
    void(*free_cb)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1 *input)
{
    KPFlacFramePoolV1 owner;RefCount *ref;void *obj;uint32_t key;
    const size_t offset=REFCOUNT_OFFSET+FFALIGN(104,8),request=offset+sizeof(owner);
    if(!input||input->size!=sizeof(*input)||input->version!=1||flags||size!=104||!input->capability.event||!input->capability.ledger)return NULL;
    owner=(KPFlacFramePoolV1){input->capability,0};key=kp_flac_frame_pool_event(owner,2,0,request);
    if(!key||(key&255U))return NULL;owner.serial=key;
    ref=av_malloc(request);if(!ref){kp_flac_frame_pool_event(owner,4,0,request);return NULL;}
    refcount_init(ref,opaque,free_cb);obj=get_userdata(ref);memset(obj,0,size);
    ref->kp_owner_offset=offset;*(KPFlacFramePoolV1*)((char*)ref+offset)=owner;ref->free=kp_flac_frame_pool_free;
    if(kp_flac_frame_pool_event(owner,3,(uintptr_t)ref,request)){
        uintptr_t original=(uintptr_t)ref;
        /* Original final-unref performs content cleanup and the actual free;
         * suppress only the successful-credit callback on this failed commit. */
        ref->free=av_free;av_refstruct_unref(&obj);kp_flac_frame_pool_event(owner,5,original,request);return NULL;
    }
    return obj;
}

static uint32_t kp_mov_frame_pool_event(KPMovFramePoolV1 owner,unsigned action,uintptr_t pointer,size_t bytes)
{
    KPBufferPoolCapabilityV1 p=owner.capability;
    return p.event(p.ledger,p.generation,p.nonce,p.parent,80,owner.serial|action,pointer,bytes);
}
int kp_mov_frame_pool_sizes_v1(uint32_t out[12])
{
    if(!out||out[0]!=48||out[1]!=1)return AVERROR(EINVAL);
    _Static_assert(sizeof(KPMovFramePoolV1)==48,"MOV FramePool footer");
    out[2]=sizeof(RefCount);out[3]=REFCOUNT_OFFSET;out[4]=104;out[5]=sizeof(KPMovFramePoolV1);
    out[6]=REFCOUNT_OFFSET+FFALIGN(out[4],8)+out[5];out[7]=2;out[8]=2*out[6];out[9]=24;out[10]=8;out[11]=0;return 0;
}
static void kp_mov_frame_pool_free(void *ref_)
{
    RefCount *ref=ref_;size_t offset=ref->kp_owner_offset;
    KPMovFramePoolV1 saved=*(KPMovFramePoolV1*)((char*)ref+offset);
    uintptr_t original=(uintptr_t)ref;size_t request=offset+sizeof(saved);
    av_free(ref);kp_mov_frame_pool_event(saved,6,original,request);
}
void *kp_mov_frame_pool_alloc_v1(size_t size,unsigned flags,AVRefStructOpaque opaque,
    void(*free_cb)(AVRefStructOpaque,void*),const KPBufferPoolOwnerV1 *input)
{
    KPMovFramePoolV1 owner;RefCount *ref;void *obj;uint32_t key;
    const size_t offset=REFCOUNT_OFFSET+FFALIGN(104,8),request=offset+sizeof(owner);
    if(!input||input->size!=sizeof(*input)||input->version!=1||flags||size!=104||!input->capability.event||!input->capability.ledger)return NULL;
    owner=(KPMovFramePoolV1){input->capability,0};key=kp_mov_frame_pool_event(owner,2,0,request);
    if(!key||(key&255U))return NULL;owner.serial=key;
    ref=av_malloc(request);if(!ref){kp_mov_frame_pool_event(owner,4,0,request);return NULL;}
    refcount_init(ref,opaque,free_cb);obj=get_userdata(ref);memset(obj,0,size);
    ref->kp_owner_offset=offset;*(KPMovFramePoolV1*)((char*)ref+offset)=owner;ref->free=kp_mov_frame_pool_free;
    if(kp_mov_frame_pool_event(owner,3,(uintptr_t)ref,request)){
        uintptr_t original=(uintptr_t)ref;
        /* Original final-unref performs content cleanup and the actual free;
         * suppress only the successful-credit callback on this failed commit. */
        ref->free=av_free;av_refstruct_unref(&obj);kp_mov_frame_pool_event(owner,5,original,request);return NULL;
    }
    return obj;
}

void av_refstruct_unref(void *objp)
{
    void *obj;
    RefCount *ref;

    memcpy(&obj, objp, sizeof(obj));
    if (!obj)
        return;
    memcpy(objp, &(void *){ NULL }, sizeof(obj));

    ref = get_refcount(obj);
    if (atomic_fetch_sub_explicit(&ref->refcount, 1, memory_order_acq_rel) == 1) {
        if (ref->free_cb)
            ref->free_cb(ref->opaque, obj);
        ref->free(ref);
    }

    return;
}

void *av_refstruct_ref(void *obj)
{
    RefCount *ref = get_refcount(obj);

    atomic_fetch_add_explicit(&ref->refcount, 1, memory_order_relaxed);

    return obj;
}

const void *av_refstruct_ref_c(const void *obj)
{
    /* Casting const away here is fine, as it is only supposed
     * to apply to the user's data and not our bookkeeping data. */
    RefCount *ref = get_refcount((void*)obj);

    atomic_fetch_add_explicit(&ref->refcount, 1, memory_order_relaxed);

    return obj;
}

void av_refstruct_replace(void *dstp, const void *src)
{
    const void *dst;
    memcpy(&dst, dstp, sizeof(dst));

    if (src == dst)
        return;
    av_refstruct_unref(dstp);
    if (src) {
        dst = av_refstruct_ref_c(src);
        memcpy(dstp, &dst, sizeof(dst));
    }
}

int av_refstruct_exclusive(const void *obj)
{
    const RefCount *ref = cget_refcount(obj);
    /* Casting const away here is safe, because it is a load.
     * It is necessary because atomic_load_explicit() does not
     * accept const atomics in C11 (see also N1807). */
    return atomic_load_explicit((atomic_uintptr_t*)&ref->refcount, memory_order_acquire) == 1;
}

struct AVRefStructPool {
    size_t size;
    AVRefStructOpaque opaque;
    int  (*init_cb)(AVRefStructOpaque opaque, void *obj);
    void (*reset_cb)(AVRefStructOpaque opaque, void *obj);
    void (*free_entry_cb)(AVRefStructOpaque opaque, void *obj);
    void (*free_cb)(AVRefStructOpaque opaque);

    int uninited;
    unsigned entry_flags;
    unsigned pool_flags;

    /** The number of outstanding entries not in available_entries. */
    atomic_uintptr_t refcount;
    /**
     * This is a linked list of available entries;
     * the RefCount's opaque pointer is used as next pointer
     * for available entries.
     * While the entries are in use, the opaque is a pointer
     * to the corresponding AVRefStructPool.
     */
    RefCount *available_entries;
    AVMutex mutex;
};

static void pool_free(AVRefStructPool *pool)
{
    ff_mutex_destroy(&pool->mutex);
    if (pool->free_cb)
        pool->free_cb(pool->opaque);
    av_free(get_refcount(pool));
}

static void pool_free_entry(AVRefStructPool *pool, RefCount *ref)
{
    if (pool->free_entry_cb)
        pool->free_entry_cb(pool->opaque, get_userdata(ref));
    av_free(ref);
}

static void pool_return_entry(void *ref_)
{
    RefCount *ref = ref_;
    AVRefStructPool *pool = ref->opaque.nc;

    ff_mutex_lock(&pool->mutex);
    if (!pool->uninited) {
        ref->opaque.nc = pool->available_entries;
        pool->available_entries = ref;
        ref = NULL;
    }
    ff_mutex_unlock(&pool->mutex);

    if (ref)
        pool_free_entry(pool, ref);

    if (atomic_fetch_sub_explicit(&pool->refcount, 1, memory_order_acq_rel) == 1)
        pool_free(pool);
}

static void pool_reset_entry(AVRefStructOpaque opaque, void *entry)
{
    AVRefStructPool *pool = opaque.nc;

    pool->reset_cb(pool->opaque, entry);
}

static int refstruct_pool_get_ext(void *datap, AVRefStructPool *pool)
{
    void *ret = NULL;

    memcpy(datap, &(void *){ NULL }, sizeof(void*));

    ff_mutex_lock(&pool->mutex);
    ff_assert(!pool->uninited);
    if (pool->available_entries) {
        RefCount *ref = pool->available_entries;
        ret = get_userdata(ref);
        pool->available_entries = ref->opaque.nc;
        ref->opaque.nc = pool;
        atomic_init(&ref->refcount, 1);
    }
    ff_mutex_unlock(&pool->mutex);

    if (!ret) {
        RefCount *ref;
        ret = av_refstruct_alloc_ext(pool->size, pool->entry_flags, pool,
                                     pool->reset_cb ? pool_reset_entry : NULL);
        if (!ret)
            return AVERROR(ENOMEM);
        ref = get_refcount(ret);
        ref->free = pool_return_entry;
        if (pool->init_cb) {
            int err = pool->init_cb(pool->opaque, ret);
            if (err < 0) {
                if (pool->pool_flags & AV_REFSTRUCT_POOL_FLAG_RESET_ON_INIT_ERROR)
                    pool->reset_cb(pool->opaque, ret);
                if (pool->pool_flags & AV_REFSTRUCT_POOL_FLAG_FREE_ON_INIT_ERROR)
                    pool->free_entry_cb(pool->opaque, ret);
                av_free(ref);
                return err;
            }
        }
    }
    atomic_fetch_add_explicit(&pool->refcount, 1, memory_order_relaxed);

    if (pool->pool_flags & AV_REFSTRUCT_POOL_FLAG_ZERO_EVERY_TIME)
        memset(ret, 0, pool->size);

    memcpy(datap, &ret, sizeof(ret));

    return 0;
}

void *av_refstruct_pool_get(AVRefStructPool *pool)
{
    void *ret;
    refstruct_pool_get_ext(&ret, pool);
    return ret;
}

/**
 * Hint: The content of pool_unref() and refstruct_pool_uninit()
 * could currently be merged; they are only separate functions
 * in case we would ever introduce weak references.
 */
static void pool_unref(void *ref)
{
    AVRefStructPool *pool = get_userdata(ref);
    if (atomic_fetch_sub_explicit(&pool->refcount, 1, memory_order_acq_rel) == 1)
        pool_free(pool);
}

static void refstruct_pool_uninit(AVRefStructOpaque unused, void *obj)
{
    AVRefStructPool *pool = obj;
    RefCount *entry;

    ff_mutex_lock(&pool->mutex);
    ff_assert(!pool->uninited);
    pool->uninited = 1;
    entry = pool->available_entries;
    pool->available_entries = NULL;
    ff_mutex_unlock(&pool->mutex);

    while (entry) {
        void *next = entry->opaque.nc;
        pool_free_entry(pool, entry);
        entry = next;
    }
}

AVRefStructPool *av_refstruct_pool_alloc(size_t size, unsigned flags)
{
    return av_refstruct_pool_alloc_ext(size, flags, NULL, NULL, NULL, NULL, NULL);
}

AVRefStructPool *av_refstruct_pool_alloc_ext_c(size_t size, unsigned flags,
                                               AVRefStructOpaque opaque,
                                               int  (*init_cb)(AVRefStructOpaque opaque, void *obj),
                                               void (*reset_cb)(AVRefStructOpaque opaque, void *obj),
                                               void (*free_entry_cb)(AVRefStructOpaque opaque, void *obj),
                                               void (*free_cb)(AVRefStructOpaque opaque))
{
    AVRefStructPool *pool = av_refstruct_alloc_ext(sizeof(*pool), 0, NULL,
                                                   refstruct_pool_uninit);
    int err;

    if (!pool)
        return NULL;
    get_refcount(pool)->free = pool_unref;

    pool->size          = size;
    pool->opaque        = opaque;
    pool->init_cb       = init_cb;
    pool->reset_cb      = reset_cb;
    pool->free_entry_cb = free_entry_cb;
    pool->free_cb       = free_cb;
#define COMMON_FLAGS AV_REFSTRUCT_POOL_FLAG_NO_ZEROING
    pool->entry_flags   = flags & COMMON_FLAGS;
    // Filter out nonsense combinations to avoid checks later.
    if (!pool->reset_cb)
        flags &= ~AV_REFSTRUCT_POOL_FLAG_RESET_ON_INIT_ERROR;
    if (!pool->free_entry_cb)
        flags &= ~AV_REFSTRUCT_POOL_FLAG_FREE_ON_INIT_ERROR;
    pool->pool_flags    = flags;

    if (flags & AV_REFSTRUCT_POOL_FLAG_ZERO_EVERY_TIME) {
        // We will zero the buffer before every use, so zeroing
        // upon allocating the buffer is unnecessary.
        pool->entry_flags |= AV_REFSTRUCT_FLAG_NO_ZEROING;
    }

    atomic_init(&pool->refcount, 1);

    err = ff_mutex_init(&pool->mutex, NULL);
    if (err) {
        // Don't call av_refstruct_uninit() on pool, as it hasn't been properly
        // set up and is just a POD right now.
        av_free(get_refcount(pool));
        return NULL;
    }
    return pool;
}

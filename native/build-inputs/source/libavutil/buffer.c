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

#include "avassert.h"
#include "buffer_internal.h"
#include "kp_wavpack_pcm.h"
#include "kp_flac_pcm.h"
#include "kp_mov_pcm.h"
#include "common.h"
#include "mem.h"
#include "thread.h"

/* Selected lineage: containing footers; public and generic layouts unchanged. */
#define KP_BUFFER_OWNED (1 << 2)
#define KP_BUFFER_EMBEDDED_OWNED (1 << 3)
#define KP_BUFFER_COW (1 << 4)
#define KP_BUFFER_PACKET (1 << 5)
#define KP_BUFFER_PACKET_COPY (1 << 6)
#define KP_BUFFER_FRAME_PROPERTY (1 << 7)
#define KP_BUFFER_WAVPACK (1 << 8)
#define KP_BUFFER_FLAC (1 << 9)
#define KP_BUFFER_MOV (1 << 10)
static void pool_release_buffer(void*,uint8_t*);
static uint32_t kp_pool_event(KPBufferPoolCapabilityV1,uint32_t,uint32_t,uintptr_t,size_t);
typedef struct KPBufferV1 { AVBuffer buffer; KPBufferPoolCapabilityV1 owner; } KPBufferV1;
typedef struct KPBufferRefV1 { AVBufferRef ref; KPBufferPoolCapabilityV1 owner; } KPBufferRefV1;
typedef char kp_buffer_base_v1[(sizeof(AVBuffer)==48)?1:-1];
typedef char kp_buffer_ref_base_v1[(sizeof(AVBufferRef)==24)?1:-1];
typedef char kp_buffer_owned_v1[(sizeof(KPBufferV1)==88)?1:-1];
typedef char kp_buffer_ref_owned_v1[(sizeof(KPBufferRefV1)==64)?1:-1];
typedef char kp_buffer_entry_offset_v1[(offsetof(BufferPoolEntry,buffer)==40)?1:-1];
int kp_av_buffer_reference_sizes_v1(uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(AVBuffer);out[3]=sizeof(AVBufferRef);
    out[4]=sizeof(KPBufferV1);out[5]=sizeof(KPBufferRefV1);
    out[6]=sizeof(KPBufferPoolCapabilityV1);out[7]=offsetof(BufferPoolEntry,buffer);
    return 0;
}
/* WavPack controls carry independent checked serials. Embedded AVBuffer is
 * contained in its entry; it is never charged or physically freed separately. */
typedef struct KPWvBufferV1 { AVBuffer buffer; KPWvControlV1 owner; } KPWvBufferV1;
typedef struct KPWvRefV1 { AVBufferRef ref; KPWvControlV1 owner; } KPWvRefV1;
typedef struct KPWvPoolV1 { AVBufferPool pool; KPWvControlV1 owner; } KPWvPoolV1;
typedef struct KPWvEntryV1 { BufferPoolEntry entry; KPWvControlV1 owner; } KPWvEntryV1;
/* alloc2 is mandatory for this constructor. The unused original fallback slot
 * identifies the containing root without adding fields to any generic layout. */
static AVBufferRef *kp_wv_pool_fallback(size_t bytes) { return av_buffer_alloc(bytes); }
static int kp_wv_pool(const AVBufferPool *pool) { return pool->alloc==kp_wv_pool_fallback; }
static KPWvControlV1 kp_wv_pool_snapshot(const AVBufferPool *pool)
{ return kp_wv_pool(pool) ? ((const KPWvPoolV1*)pool)->owner : (KPWvControlV1){0}; }
static uint32_t kp_wv_event(KPWvControlV1 c,unsigned site,unsigned action,uintptr_t pointer,size_t bytes)
{return c.capability.event(c.capability.ledger,c.capability.generation,c.capability.nonce,c.capability.parent,site,c.serial|action,pointer,bytes);}
static int kp_wv_key(uint32_t key) { return key && !(key&255U); }
static KPWvControlV1 kp_wv_buffer_snapshot(const AVBuffer *buf)
{
    if (!(buf->flags_internal&KP_BUFFER_WAVPACK)) return (KPWvControlV1){0};
    if (buf->flags_internal&KP_BUFFER_OWNED) return ((const KPWvBufferV1*)buf)->owner;
    av_assert0(buf->free==pool_release_buffer && buf->opaque);
    return ((const KPWvEntryV1*)buf->opaque)->owner;
}
static AVBufferRef *kp_wv_ref_alloc(KPWvControlV1 ancestor,AVBuffer *original)
{
    KPWvRefV1 *ref;uint32_t key=kp_wv_event(ancestor,69,2,(uintptr_t)original,sizeof(*ref));
    if (!kp_wv_key(key)) return NULL;
    ancestor.serial=key;ref=av_mallocz(sizeof(*ref));
    if (!ref) {kp_wv_event(ancestor,69,4,0,sizeof(*ref));return NULL;}
    ref->owner=ancestor;
    if (kp_wv_event(ancestor,69,3,(uintptr_t)ref,sizeof(*ref))) {
        uintptr_t p=(uintptr_t)ref;av_free(ref);kp_wv_event(ancestor,69,5,p,sizeof(*ref));return NULL;
    }
    return &ref->ref;
}
int kp_wv_control_sizes_v1(uint32_t out[16])
{
    if (!out || out[0]!=64 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPWvControlV1)==48,"WavPack immutable control");
    _Static_assert(sizeof(KPWvPoolV1)==120,"WavPack pool root");
    _Static_assert(sizeof(KPWvEntryV1)==136,"WavPack entry containing Buffer");
    _Static_assert(sizeof(KPWvBufferV1)==96,"WavPack cold Buffer");
    _Static_assert(sizeof(KPWvRefV1)==72,"WavPack reference");
    out[2]=sizeof(KPWvPoolV1);out[3]=sizeof(KPWvEntryV1);out[4]=sizeof(KPWvBufferV1);out[5]=sizeof(KPWvRefV1);
    out[6]=3;out[7]=36;out[8]=36;out[9]=72;
    out[10]=3*out[2]+36*out[3]+36*out[4]+72*out[5];out[11]=sizeof(KPWvControlV1);
    out[12]=offsetof(BufferPoolEntry,buffer);out[13]=24;out[14]=out[15]=0;return 0;
}
/* Separate FLAC flags/sites/ledgers; identical private containing layouts. */
typedef KPWvBufferV1 KPFlacBufferV1;
typedef KPWvRefV1 KPFlacRefV1;
typedef KPWvPoolV1 KPFlacPoolV1;
typedef KPWvEntryV1 KPFlacEntryV1;
/* alloc2 is mandatory; this unused marker must differ even under code folding. */
static AVBufferRef *kp_flac_pool_fallback(size_t bytes) { (void)bytes; return NULL; }
static int kp_flac_pool(const AVBufferPool *pool) { return pool->alloc==kp_flac_pool_fallback; }
static KPFlacControlV1 kp_flac_pool_snapshot(const AVBufferPool *pool)
{ return kp_flac_pool(pool) ? ((const KPFlacPoolV1*)pool)->owner : (KPFlacControlV1){0}; }
static uint32_t kp_flac_event(KPFlacControlV1 c,unsigned site,unsigned action,uintptr_t pointer,size_t bytes)
{return c.capability.event(c.capability.ledger,c.capability.generation,c.capability.nonce,c.capability.parent,site+10,c.serial|action,pointer,bytes);}
static int kp_flac_key(uint32_t key) { return key && !(key&255U); }
static KPFlacControlV1 kp_flac_buffer_snapshot(const AVBuffer *buf)
{
    if (!(buf->flags_internal&KP_BUFFER_FLAC)) return (KPFlacControlV1){0};
    if (buf->flags_internal&KP_BUFFER_OWNED) return ((const KPFlacBufferV1*)buf)->owner;
    av_assert0(buf->free==pool_release_buffer && buf->opaque);
    return ((const KPFlacEntryV1*)buf->opaque)->owner;
}
static AVBufferRef *kp_flac_ref_alloc(KPFlacControlV1 ancestor,AVBuffer *original)
{
    KPFlacRefV1 *ref;uint32_t key=kp_flac_event(ancestor,69,2,(uintptr_t)original,sizeof(*ref));
    if (!kp_flac_key(key)) return NULL;
    ancestor.serial=key;ref=av_mallocz(sizeof(*ref));
    if (!ref) {kp_flac_event(ancestor,69,4,0,sizeof(*ref));return NULL;}
    ref->owner=ancestor;
    if (kp_flac_event(ancestor,69,3,(uintptr_t)ref,sizeof(*ref))) {
        uintptr_t p=(uintptr_t)ref;av_free(ref);kp_flac_event(ancestor,69,5,p,sizeof(*ref));return NULL;
    }
    return &ref->ref;
}
int kp_flac_control_sizes_v1(uint32_t out[16])
{
    if (!out || out[0]!=64 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPFlacControlV1)==48,"FLAC immutable control");
    _Static_assert(sizeof(KPFlacPoolV1)==120,"FLAC pool root");
    _Static_assert(sizeof(KPFlacEntryV1)==136,"FLAC entry containing Buffer");
    _Static_assert(sizeof(KPFlacBufferV1)==96,"FLAC cold Buffer");
    _Static_assert(sizeof(KPFlacRefV1)==72,"FLAC reference");
    out[2]=sizeof(KPFlacPoolV1);out[3]=sizeof(KPFlacEntryV1);out[4]=sizeof(KPFlacBufferV1);out[5]=sizeof(KPFlacRefV1);
    out[6]=3;out[7]=16;out[8]=16;out[9]=32;
    out[10]=3*out[2]+16*out[3]+16*out[4]+32*out[5];out[11]=sizeof(KPFlacControlV1);
    out[12]=offsetof(BufferPoolEntry,buffer);out[13]=24;
    {AVBufferRef*(*volatile flac)(size_t)=kp_flac_pool_fallback;AVBufferRef*(*volatile wv)(size_t)=kp_wv_pool_fallback;out[14]=flac!=wv;}out[15]=0;return 0;
}
typedef KPWvBufferV1 KPMovBufferV1;
typedef KPWvRefV1 KPMovRefV1;
typedef KPWvPoolV1 KPMovPoolV1;
typedef KPWvEntryV1 KPMovEntryV1;
static AVBufferRef *kp_mov_pool_fallback(size_t bytes) { return av_buffer_allocz(bytes); }
static int kp_mov_pool(const AVBufferPool *pool) { return pool->alloc==kp_mov_pool_fallback; }
static KPMovControlV1 kp_mov_pool_snapshot(const AVBufferPool *pool)
{ return kp_mov_pool(pool) ? ((const KPMovPoolV1*)pool)->owner : (KPMovControlV1){0}; }
static uint32_t kp_mov_event(KPMovControlV1 c,unsigned site,unsigned action,uintptr_t pointer,size_t bytes)
{return c.capability.event(c.capability.ledger,c.capability.generation,c.capability.nonce,c.capability.parent,site+17,c.serial|action,pointer,bytes);}
static int kp_mov_key(uint32_t key) { return key && !(key&255U); }
static KPMovControlV1 kp_mov_buffer_snapshot(const AVBuffer *buf)
{
    if (!(buf->flags_internal&KP_BUFFER_MOV)) return (KPMovControlV1){0};
    if (buf->flags_internal&KP_BUFFER_OWNED) return ((const KPMovBufferV1*)buf)->owner;
    av_assert0(buf->free==pool_release_buffer && buf->opaque);
    return ((const KPMovEntryV1*)buf->opaque)->owner;
}
static AVBufferRef *kp_mov_ref_alloc(KPMovControlV1 ancestor,AVBuffer *original)
{
    KPMovRefV1 *ref;uint32_t key=kp_mov_event(ancestor,69,2,(uintptr_t)original,sizeof(*ref));
    if (!kp_mov_key(key)) return NULL;
    ancestor.serial=key;ref=av_mallocz(sizeof(*ref));
    if (!ref) {kp_mov_event(ancestor,69,4,0,sizeof(*ref));return NULL;}
    ref->owner=ancestor;
    if (kp_mov_event(ancestor,69,3,(uintptr_t)ref,sizeof(*ref))) {
        uintptr_t p=(uintptr_t)ref;av_free(ref);kp_mov_event(ancestor,69,5,p,sizeof(*ref));return NULL;
    }
    return &ref->ref;
}
int kp_mov_control_sizes_v1(uint32_t out[16])
{
    if (!out || out[0]!=64 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPMovControlV1)==48,"MOV immutable control");
    _Static_assert(sizeof(KPMovPoolV1)==120,"MOV pool root");
    _Static_assert(sizeof(KPMovEntryV1)==136,"MOV entry containing Buffer");
    _Static_assert(sizeof(KPMovBufferV1)==96,"MOV cold Buffer");
    _Static_assert(sizeof(KPMovRefV1)==72,"MOV reference");
    out[2]=sizeof(KPMovPoolV1);out[3]=sizeof(KPMovEntryV1);out[4]=sizeof(KPMovBufferV1);out[5]=sizeof(KPMovRefV1);
    out[6]=3;out[7]=16;out[8]=16;out[9]=32;
    out[10]=3*out[2]+16*out[3]+16*out[4]+32*out[5];out[11]=sizeof(KPMovControlV1);
    out[12]=offsetof(BufferPoolEntry,buffer);out[13]=24;
    {AVBufferRef*(*volatile a)(size_t)=kp_mov_pool_fallback;AVBufferRef*(*volatile b)(size_t)=kp_flac_pool_fallback;AVBufferRef*(*volatile c)(size_t)=kp_wv_pool_fallback;out[14]=(a!=b && a!=c && b!=c);}out[15]=0;return 0;
}
static KPWvControlV1 kp_serial_pool_snapshot(const AVBufferPool *p)
{return kp_mov_pool(p)?kp_mov_pool_snapshot(p):kp_flac_pool(p)?kp_flac_pool_snapshot(p):kp_wv_pool_snapshot(p);}
static KPWvControlV1 kp_serial_buffer_snapshot(const AVBuffer *p)
{return (p->flags_internal&KP_BUFFER_MOV)?kp_mov_buffer_snapshot(p):(p->flags_internal&KP_BUFFER_FLAC)?kp_flac_buffer_snapshot(p):kp_wv_buffer_snapshot(p);}
static uint32_t kp_serial_event(int flac,KPWvControlV1 c,unsigned site,unsigned action,uintptr_t pointer,size_t bytes)
{return flac==2?kp_mov_event(c,site,action,pointer,bytes):flac?kp_flac_event(c,site,action,pointer,bytes):kp_wv_event(c,site,action,pointer,bytes);}
static KPBufferPoolCapabilityV1 kp_buffer_snapshot(const AVBuffer *b)
{
    KPBufferPoolCapabilityV1 empty={0};
    if (b->flags_internal&(KP_BUFFER_WAVPACK|KP_BUFFER_FLAC|KP_BUFFER_MOV)) return empty;
    if (b->flags_internal & KP_BUFFER_OWNED) return ((const KPBufferV1*)b)->owner;
    if ((b->flags_internal & KP_BUFFER_EMBEDDED_OWNED) && b->free==pool_release_buffer) {
        BufferPoolEntry *entry=b->opaque;
        if (entry && entry->pool->kp_owner) return *entry->pool->kp_owner;
    }
    return empty;
}
static KPBufferPoolCapabilityV1 kp_ref_snapshot(const AVBufferRef *ref)
{
    KPBufferPoolCapabilityV1 owner=kp_buffer_snapshot(ref->buffer);
    return owner.event ? ((const KPBufferRefV1*)ref)->owner : owner;
}
/* Read immutable ancestry only from the existing project-owned Packet buffer. */
int kp_av_buffer_packet_owner_v1(const AVBufferRef *ref,KPBufferPoolOwnerV1 *out)
{
    if(!out||out->size!=sizeof(*out)||out->version!=1)return AVERROR(EINVAL);
    out->capability=(KPBufferPoolCapabilityV1){0};
    if(ref&&ref->buffer&&(ref->buffer->flags_internal&KP_BUFFER_PACKET))out->capability=kp_ref_snapshot(ref);
    return 0;
}
static AVBufferRef *kp_ref_alloc(KPBufferPoolCapabilityV1 owner,AVBuffer *original,uint32_t site)
{
    KPBufferRefV1 *ret;
    if (!owner.event) return av_mallocz(sizeof(AVBufferRef));
    if (kp_pool_event(owner,site,2,(uintptr_t)original,sizeof(*ret))) return NULL;
    ret=av_mallocz(sizeof(*ret));
    if (!ret) {kp_pool_event(owner,site,4,0,sizeof(*ret));return NULL;}
    ret->owner=owner;
    if (kp_pool_event(owner,site,3,(uintptr_t)ret,sizeof(*ret))) {
        uintptr_t backing=(uintptr_t)ret;
        av_free(ret);kp_pool_event(owner,site,5,backing,sizeof(*ret));return NULL;
    }
    return &ret->ref;
}
static void kp_ref_free(AVBufferRef **ref,KPBufferPoolCapabilityV1 owner)
{
    uintptr_t original=(uintptr_t)*ref;
    if ((*ref)->buffer->flags_internal&(KP_BUFFER_WAVPACK|KP_BUFFER_FLAC|KP_BUFFER_MOV)) {
        int flac=((*ref)->buffer->flags_internal&KP_BUFFER_MOV)?2:!!((*ref)->buffer->flags_internal&KP_BUFFER_FLAC);
        KPWvControlV1 saved=((KPWvRefV1*)*ref)->owner;
        av_freep(ref);kp_serial_event(flac,saved,69,6,original,sizeof(KPWvRefV1));return;
    }
    uint32_t site=((*ref)->buffer->flags_internal & KP_BUFFER_FRAME_PROPERTY) ? 35 : ((*ref)->buffer->flags_internal & KP_BUFFER_PACKET) ? 18 : 12;
    av_freep(ref);
    kp_pool_event(owner,site,6,original,sizeof(KPBufferRefV1));
}

static AVBufferRef *buffer_create(AVBuffer *buf, uint8_t *data, size_t size,
                                  void (*free)(void *opaque, uint8_t *data),
                                  void *opaque, int flags, KPBufferPoolCapabilityV1 owner)
{
    AVBufferRef *ref = NULL;

    buf->data     = data;
    buf->size     = size;
    buf->free     = free ? free : av_buffer_default_free;
    buf->opaque   = opaque;

    atomic_init(&buf->refcount, 1);

    buf->flags = flags;

    ref = (buf->flags_internal&KP_BUFFER_MOV) ? kp_mov_ref_alloc(kp_mov_buffer_snapshot(buf),buf) : (buf->flags_internal&KP_BUFFER_FLAC) ? kp_flac_ref_alloc(kp_flac_buffer_snapshot(buf),buf) : (buf->flags_internal&KP_BUFFER_WAVPACK) ? kp_wv_ref_alloc(kp_wv_buffer_snapshot(buf),buf) : kp_ref_alloc(owner,buf,(buf->flags_internal & KP_BUFFER_FRAME_PROPERTY) ? 35 : (buf->flags_internal & KP_BUFFER_PACKET_COPY) ? 21 : (buf->flags_internal & KP_BUFFER_PACKET) ? 18 : (buf->flags_internal & KP_BUFFER_COW) ? 15 : 12);
    if (!ref)
        return NULL;

    ref->buffer = buf;
    ref->data   = data;
    ref->size   = size;

    return ref;
}

AVBufferRef *kp_wv_control_buffer_create_v1(uint8_t *data,size_t size,
    void(*free_cb)(void*,uint8_t*),void *opaque,int flags,const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPWvBufferV1 *buffer;AVBufferRef *ref;KPWvControlV1 saved;uint32_t key;
    if (!input || input->size!=sizeof(*input) || input->version!=1 || !input->capability.event || !input->capability.ledger || !kp_wv_key(ancestor)) return NULL;
    saved=(KPWvControlV1){input->capability,ancestor};
    key=kp_wv_event(saved,68,2,(uintptr_t)data,sizeof(*buffer));if(!kp_wv_key(key))return NULL;saved.serial=key;
    buffer=av_mallocz(sizeof(*buffer));if(!buffer){kp_wv_event(saved,68,4,0,sizeof(*buffer));return NULL;}
    buffer->owner=saved;buffer->buffer.flags_internal=KP_BUFFER_OWNED|KP_BUFFER_WAVPACK;
    if(kp_wv_event(saved,68,3,(uintptr_t)buffer,sizeof(*buffer))){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_wv_event(saved,68,5,p,sizeof(*buffer));return NULL;}
    ref=buffer_create(&buffer->buffer,data,size,free_cb,opaque,flags,(KPBufferPoolCapabilityV1){0});
    if(!ref){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_wv_event(saved,68,6,p,sizeof(*buffer));}
    return ref;
}

AVBufferRef *kp_flac_control_buffer_create_v1(uint8_t *data,size_t size,
    void(*free_cb)(void*,uint8_t*),void *opaque,int flags,const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPFlacBufferV1 *buffer;AVBufferRef *ref;KPFlacControlV1 saved;uint32_t key;
    if (!input || input->size!=sizeof(*input) || input->version!=1 || !input->capability.event || !input->capability.ledger || !kp_flac_key(ancestor)) return NULL;
    saved=(KPFlacControlV1){input->capability,ancestor};
    key=kp_flac_event(saved,68,2,(uintptr_t)data,sizeof(*buffer));if(!kp_flac_key(key))return NULL;saved.serial=key;
    buffer=av_mallocz(sizeof(*buffer));if(!buffer){kp_flac_event(saved,68,4,0,sizeof(*buffer));return NULL;}
    buffer->owner=saved;buffer->buffer.flags_internal=KP_BUFFER_OWNED|KP_BUFFER_FLAC;
    if(kp_flac_event(saved,68,3,(uintptr_t)buffer,sizeof(*buffer))){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_flac_event(saved,68,5,p,sizeof(*buffer));return NULL;}
    ref=buffer_create(&buffer->buffer,data,size,free_cb,opaque,flags,(KPBufferPoolCapabilityV1){0});
    if(!ref){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_flac_event(saved,68,6,p,sizeof(*buffer));}
    return ref;
}

AVBufferRef *kp_mov_control_buffer_create_v1(uint8_t *data,size_t size,
    void(*free_cb)(void*,uint8_t*),void *opaque,int flags,const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPMovBufferV1 *buffer;AVBufferRef *ref;KPMovControlV1 saved;uint32_t key;
    if (!input || input->size!=sizeof(*input) || input->version!=1 || !input->capability.event || !input->capability.ledger || !kp_mov_key(ancestor)) return NULL;
    saved=(KPMovControlV1){input->capability,ancestor};
    key=kp_mov_event(saved,68,2,(uintptr_t)data,sizeof(*buffer));if(!kp_mov_key(key))return NULL;saved.serial=key;
    buffer=av_mallocz(sizeof(*buffer));if(!buffer){kp_mov_event(saved,68,4,0,sizeof(*buffer));return NULL;}
    buffer->owner=saved;buffer->buffer.flags_internal=KP_BUFFER_OWNED|KP_BUFFER_MOV;
    if(kp_mov_event(saved,68,3,(uintptr_t)buffer,sizeof(*buffer))){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_mov_event(saved,68,5,p,sizeof(*buffer));return NULL;}
    ref=buffer_create(&buffer->buffer,data,size,free_cb,opaque,flags,(KPBufferPoolCapabilityV1){0});
    if(!ref){uintptr_t p=(uintptr_t)buffer;av_free(buffer);kp_mov_event(saved,68,6,p,sizeof(*buffer));}
    return ref;
}

AVBufferRef *av_buffer_create(uint8_t *data, size_t size,
                              void (*free)(void *opaque, uint8_t *data),
                              void *opaque, int flags)
{
    AVBufferRef *ret;
    AVBuffer *buf = av_mallocz(sizeof(*buf));
    if (!buf)
        return NULL;

    ret = buffer_create(buf, data, size, free, opaque, flags,(KPBufferPoolCapabilityV1){0});
    if (!ret) {
        av_free(buf);
        return NULL;
    }
    return ret;
}

static AVBufferRef *kp_buffer_create_owned(uint8_t *data,size_t size,
    void(*free_cb)(void*,uint8_t*),void *opaque,int flags,const KPBufferPoolOwnerV1 *input,int cow)
{
    KPBufferPoolCapabilityV1 owner;
    KPBufferV1 *root;
    AVBufferRef *ret;
    uint32_t site=cow==4 ? 34 : cow>=2 ? 17 : cow==1 ? 14 : 11;
    if (!input || input->size!=sizeof(*input) || input->version!=1 ||
        !input->capability.event || !input->capability.ledger) return NULL;
    owner=input->capability;
    if (kp_pool_event(owner,site,2,(uintptr_t)data,sizeof(*root))) return NULL;
    root=av_mallocz(sizeof(*root));
    if (!root) {kp_pool_event(owner,site,4,0,sizeof(*root));return NULL;}
    root->owner=owner;root->buffer.flags_internal=KP_BUFFER_OWNED | (cow==1 ? KP_BUFFER_COW : 0) | (cow==4 ? KP_BUFFER_FRAME_PROPERTY : 0) | ((cow==2||cow==3) ? KP_BUFFER_PACKET|BUFFER_FLAG_REALLOCATABLE : 0) | (cow==3 ? KP_BUFFER_PACKET_COPY : 0);
    if (kp_pool_event(owner,site,3,(uintptr_t)root,sizeof(*root))) {
        uintptr_t original=(uintptr_t)root;
        av_free(root);kp_pool_event(owner,site,5,original,sizeof(*root));return NULL;
    }
    ret=buffer_create(&root->buffer,data,size,free_cb,opaque,flags,owner);
    if (!ret) {
        uintptr_t original=(uintptr_t)root;
        av_free(root);kp_pool_event(owner,site,6,original,sizeof(*root));
    }
    return ret;
}

AVBufferRef *kp_av_buffer_create_owned_v1(uint8_t *data,size_t size,
    void(*free_cb)(void*,uint8_t*),void *opaque,int flags,const KPBufferPoolOwnerV1 *input)
{return kp_buffer_create_owned(data,size,free_cb,opaque,flags,input,0);}
int kp_av_buffer_cow_sizes_v1(uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(KPBufferV1);out[3]=sizeof(KPBufferRefV1);
    out[4]=5760*8*4;out[5]=5;out[6]=5;out[7]=4;return 0;
}
/* Selected Packet successors retain original ancestry; generic calls return ENOSYS. */
int kp_av_buffer_packet_successor_sizes_v1(uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(KPBufferV1);out[3]=sizeof(KPBufferRefV1);
    out[4]=4*1024*1024+64;out[5]=out[4]+out[4]/16;out[6]=9;out[7]=8;
    return 0;
}
int kp_av_buffer_packet_successor_v1(AVBufferRef **out,const AVBufferRef *source,size_t size,int malloc_request)
{
    KPBufferPoolCapabilityV1 owner;
    KPBufferPoolOwnerV1 input;
    uint8_t *data;
    AVBufferRef *ret;
    if (!source || !(source->buffer->flags_internal & KP_BUFFER_PACKET)) return AVERROR(ENOSYS);
    owner=kp_ref_snapshot(source);input=(KPBufferPoolOwnerV1){sizeof(input),1,owner};
    if (!out || *out || !owner.event) return AVERROR(EINVAL);
    if (kp_pool_event(owner,19,2,(uintptr_t)source->buffer,size)) return AVERROR(ENOMEM);
    data=malloc_request ? av_malloc(size) : av_realloc(NULL,size);
    if (!data) {kp_pool_event(owner,19,4,0,size);return AVERROR(ENOMEM);}
    if (kp_pool_event(owner,19,3,(uintptr_t)data,size)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,19,5,original,size);return AVERROR(ENOMEM);
    }
    ret=kp_buffer_create_owned(data,size,av_buffer_default_free,NULL,0,&input,3);
    if (!ret) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,19,6,original,size);return AVERROR(ENOMEM);
    }
    *out=ret;return 0;
}
static AVBufferRef *kp_cow_alloc(const AVBufferRef *original)
{
    KPBufferPoolCapabilityV1 owner=kp_ref_snapshot(original);
    KPBufferPoolOwnerV1 input={sizeof(input),1,owner};
    size_t size=original->size;
    uint8_t *data;
    AVBufferRef *ret;
    if (original->buffer->flags_internal & KP_BUFFER_PACKET) {
        ret=NULL;kp_av_buffer_packet_successor_v1(&ret,original,size,1);return ret;
    }
    if (!owner.event || (original->buffer->flags_internal & KP_BUFFER_FRAME_PROPERTY)) return av_buffer_alloc(size);
    if (kp_pool_event(owner,13,2,(uintptr_t)original->buffer,size)) return NULL;
    data=av_malloc(size);
    if (!data) {kp_pool_event(owner,13,4,0,size);return NULL;}
    if (kp_pool_event(owner,13,3,(uintptr_t)data,size)) {
        uintptr_t backing=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,13,5,backing,size);return NULL;
    }
    ret=kp_buffer_create_owned(data,size,av_buffer_default_free,NULL,0,&input,1);
    if (!ret) {
        uintptr_t backing=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,13,6,backing,size);
    }
    return ret;
}

AVBufferRef *kp_av_buffer_packet_alloc_v1(size_t size,const KPBufferPoolOwnerV1 *input)
{
    KPBufferPoolCapabilityV1 owner;
    uint8_t *data;
    AVBufferRef *ret;
    if (!input || input->size!=sizeof(*input) || input->version!=1 ||
        !input->capability.event || !input->capability.ledger) return NULL;
    owner=input->capability;
    if (kp_pool_event(owner,16,2,0,size)) return NULL;
    data=av_realloc(NULL,size);
    if (!data) {kp_pool_event(owner,16,4,0,size);return NULL;}
    if (kp_pool_event(owner,16,3,(uintptr_t)data,size)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,16,5,original,size);return NULL;
    }
    ret=kp_buffer_create_owned(data,size,av_buffer_default_free,NULL,0,input,2);
    if (!ret) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_pool_event(owner,16,6,original,size);
    }
    return ret;
}

/* Selected Frame skip payload only. Original allocation order and free/opaque
 * stay intact; this family adds containing ownership footers, not public fields. */
int kp_av_buffer_frame_property_sizes_v1(uint32_t out[10])
{if(!out||out[0]!=40||out[1]!=1)return AVERROR(EINVAL);out[2]=10;out[3]=sizeof(KPBufferV1);out[4]=sizeof(KPBufferRefV1);out[5]=2;out[6]=3;out[7]=2;out[8]=6;out[9]=6*(10+sizeof(KPBufferV1)+2*sizeof(KPBufferRefV1));return 0;}
AVBufferRef *kp_av_buffer_frame_property_alloc_v1(size_t size,const KPBufferPoolOwnerV1 *input)
{KPBufferPoolCapabilityV1 owner;uint8_t *data;AVBufferRef *ret;if(size!=10||!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event||!input->capability.ledger)return NULL;owner=input->capability;
 if(kp_pool_event(owner,33,2,0,size))return NULL;data=av_malloc(size);if(!data){kp_pool_event(owner,33,4,0,size);return NULL;}
 if(kp_pool_event(owner,33,3,(uintptr_t)data,size)){uintptr_t p=(uintptr_t)data;av_free(data);kp_pool_event(owner,33,5,p,size);return NULL;}
 ret=kp_buffer_create_owned(data,size,av_buffer_default_free,NULL,0,input,4);if(!ret){uintptr_t p=(uintptr_t)data;av_free(data);kp_pool_event(owner,33,6,p,size);}return ret;}

void av_buffer_default_free(void *opaque, uint8_t *data)
{
    av_free(data);
}

AVBufferRef *av_buffer_alloc(size_t size)
{
    AVBufferRef *ret = NULL;
    uint8_t    *data = NULL;

    data = av_malloc(size);
    if (!data)
        return NULL;

    ret = av_buffer_create(data, size, av_buffer_default_free, NULL, 0);
    if (!ret)
        av_freep(&data);

    return ret;
}

AVBufferRef *av_buffer_allocz(size_t size)
{
    AVBufferRef *ret = av_buffer_alloc(size);
    if (!ret)
        return NULL;

    memset(ret->data, 0, size);
    return ret;
}

AVBufferRef *av_buffer_ref(const AVBufferRef *buf)
{
    AVBufferRef *ret = (buf->buffer->flags_internal&KP_BUFFER_MOV) ? kp_mov_ref_alloc(kp_mov_buffer_snapshot(buf->buffer),buf->buffer) : (buf->buffer->flags_internal&KP_BUFFER_FLAC) ? kp_flac_ref_alloc(kp_flac_buffer_snapshot(buf->buffer),buf->buffer) : (buf->buffer->flags_internal&KP_BUFFER_WAVPACK) ? kp_wv_ref_alloc(kp_wv_buffer_snapshot(buf->buffer),buf->buffer) : kp_ref_alloc(kp_ref_snapshot(buf),buf->buffer,(buf->buffer->flags_internal & KP_BUFFER_FRAME_PROPERTY) ? 35 : (buf->buffer->flags_internal & KP_BUFFER_PACKET) ? 18 : 12);

    if (!ret)
        return NULL;

    *ret = *buf;

    atomic_fetch_add_explicit(&buf->buffer->refcount, 1, memory_order_relaxed);

    return ret;
}

static void buffer_replace(AVBufferRef **dst, AVBufferRef **src)
{
    AVBuffer *b;

    b = (*dst)->buffer;

    /* The API permits reference replacement. Transfer the original handle;
     * never copy a public base across distinct containing allocation kinds. */
    if (src && (kp_ref_snapshot(*dst).event || kp_ref_snapshot(*src).event || ((*dst)->buffer->flags_internal&(KP_BUFFER_WAVPACK|KP_BUFFER_FLAC|KP_BUFFER_MOV)) || ((*src)->buffer->flags_internal&(KP_BUFFER_WAVPACK|KP_BUFFER_FLAC|KP_BUFFER_MOV)))) {
        AVBufferRef *old=*dst;
        *dst=*src;*src=NULL;
        buffer_replace(&old,NULL);
        return;
    }
    KPBufferPoolCapabilityV1 ref_owner=kp_ref_snapshot(*dst);
    KPBufferPoolCapabilityV1 buffer_owner=kp_buffer_snapshot(b);
    int owned_buffer=!!(b->flags_internal & KP_BUFFER_OWNED);
    KPWvControlV1 wavpack=kp_serial_buffer_snapshot(b);
    int flac=(b->flags_internal&KP_BUFFER_MOV)?2:!!(b->flags_internal&KP_BUFFER_FLAC);

    if (src) {
        **dst = **src;
        av_freep(src);
    } else
        kp_ref_free(dst,ref_owner);

    if (atomic_fetch_sub_explicit(&b->refcount, 1, memory_order_acq_rel) == 1) {
        /* b->free below might already free the structure containing *b,
         * so we have to read the flag now to avoid use-after-free. */
        int free_avbuffer = !(b->flags_internal & BUFFER_FLAG_NO_FREE);
        int frame_property=!!(b->flags_internal & KP_BUFFER_FRAME_PROPERTY);
        int cow=!!(b->flags_internal & KP_BUFFER_COW);
        int packet=!!(b->flags_internal & KP_BUFFER_PACKET);
        int packet_copy=!!(b->flags_internal & KP_BUFFER_PACKET_COPY);
        uintptr_t original_data=(uintptr_t)b->data;
        size_t original_size=b->size;
        b->free(b->opaque, b->data);
        if (frame_property) kp_pool_event(buffer_owner,33,6,original_data,original_size);
        if (cow) kp_pool_event(buffer_owner,13,6,original_data,original_size);
        if (packet) kp_pool_event(buffer_owner,packet_copy ? 19 : 16,6,original_data,original_size);
        if (free_avbuffer) {
            uintptr_t original=(uintptr_t)b;
            av_free(b);
            if (wavpack.capability.event) kp_serial_event(flac,wavpack,68,6,original,sizeof(KPWvBufferV1));
            else if (owned_buffer) kp_pool_event(buffer_owner,frame_property ? 34 : packet ? 17 : 11,6,original,sizeof(KPBufferV1));
        }
    }
}

void av_buffer_unref(AVBufferRef **buf)
{
    if (!buf || !*buf)
        return;

    buffer_replace(buf, NULL);
}

int av_buffer_is_writable(const AVBufferRef *buf)
{
    if (buf->buffer->flags & AV_BUFFER_FLAG_READONLY)
        return 0;

    return atomic_load(&buf->buffer->refcount) == 1;
}

void *av_buffer_get_opaque(const AVBufferRef *buf)
{
    return buf->buffer->opaque;
}

int av_buffer_get_ref_count(const AVBufferRef *buf)
{
    return atomic_load(&buf->buffer->refcount);
}

int av_buffer_make_writable(AVBufferRef **pbuf)
{
    AVBufferRef *newbuf, *buf = *pbuf;

    if (av_buffer_is_writable(buf))
        return 0;

    newbuf = kp_cow_alloc(buf);
    if (!newbuf)
        return AVERROR(ENOMEM);

    memcpy(newbuf->data, buf->data, buf->size);

    buffer_replace(pbuf, &newbuf);

    return 0;
}

int av_buffer_realloc(AVBufferRef **pbuf, size_t size)
{
    AVBufferRef *buf = *pbuf;
    uint8_t *tmp;
    int ret;

    if (!buf) {
        /* allocate a new buffer with av_realloc(), so it will be reallocatable
         * later */
        uint8_t *data = av_realloc(NULL, size);
        if (!data)
            return AVERROR(ENOMEM);

        buf = av_buffer_create(data, size, av_buffer_default_free, NULL, 0);
        if (!buf) {
            av_freep(&data);
            return AVERROR(ENOMEM);
        }

        buf->buffer->flags_internal |= BUFFER_FLAG_REALLOCATABLE;
        *pbuf = buf;

        return 0;
    } else if (buf->size == size)
        return 0;

    if (!(buf->buffer->flags_internal & BUFFER_FLAG_REALLOCATABLE) ||
        (buf->buffer->flags_internal & KP_BUFFER_PACKET) ||
        !av_buffer_is_writable(buf) || buf->data != buf->buffer->data) {
        /* cannot realloc, allocate a new reallocable buffer and copy data */
        AVBufferRef *new = NULL;

        ret = kp_av_buffer_packet_successor_v1(&new,buf,size,0);
        if (ret==AVERROR(ENOSYS)) ret = av_buffer_realloc(&new, size);
        if (ret < 0)
            return ret;

        memcpy(new->data, buf->data, FFMIN(size, buf->size));

        buffer_replace(pbuf, &new);
        return 0;
    }

    tmp = av_realloc(buf->buffer->data, size);
    if (!tmp)
        return AVERROR(ENOMEM);

    buf->buffer->data = buf->data = tmp;
    buf->buffer->size = buf->size = size;
    return 0;
}

int av_buffer_replace(AVBufferRef **pdst, const AVBufferRef *src)
{
    AVBufferRef *dst = *pdst;
    AVBufferRef *tmp;

    if (!src) {
        av_buffer_unref(pdst);
        return 0;
    }

    if (dst && dst->buffer == src->buffer) {
        /* make sure the data pointers match */
        dst->data = src->data;
        dst->size = src->size;
        return 0;
    }

    tmp = av_buffer_ref(src);
    if (!tmp)
        return AVERROR(ENOMEM);

    av_buffer_unref(pdst);
    *pdst = tmp;
    return 0;
}


/* Selected owned root: original base plus immutable by-value capability. */
typedef struct KPBufferPoolV1 {
    AVBufferPool pool;
    KPBufferPoolCapabilityV1 owner;
} KPBufferPoolV1;
typedef char kp_pool_base_v1[(sizeof(AVBufferPool)==72)?1:-1];
typedef char kp_pool_root_v1[(sizeof(KPBufferPoolV1)==112)?1:-1];
typedef char kp_pool_entry_v1[(sizeof(BufferPoolEntry)==88)?1:-1];
typedef char kp_pool_cap_v1[(sizeof(KPBufferPoolCapabilityV1)==40)?1:-1];
typedef char kp_pool_input_v1[(sizeof(KPBufferPoolOwnerV1)==48)?1:-1];
typedef char kp_pool_offset_v1[(offsetof(KPBufferPoolV1,pool)==0)?1:-1];
int kp_av_buffer_pool_sizes_v1(uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(AVBufferPool);out[3]=sizeof(KPBufferPoolV1);
    out[4]=sizeof(BufferPoolEntry);out[5]=sizeof(KPBufferPoolCapabilityV1);
    out[6]=sizeof(KPBufferPoolOwnerV1);out[7]=offsetof(KPBufferPoolV1,pool);
    return 0;
}
static KPBufferPoolCapabilityV1 kp_pool_snapshot(AVBufferPool *pool)
{
    KPBufferPoolCapabilityV1 empty={0};
    return !kp_wv_pool(pool) && !kp_flac_pool(pool) && !kp_mov_pool(pool) && pool->kp_owner ? *pool->kp_owner : empty;
}
static uint32_t kp_pool_event(KPBufferPoolCapabilityV1 p,uint32_t site,
                              uint32_t action,uintptr_t backing,size_t bytes)
{
    return p.event ? p.event(p.ledger,p.generation,p.nonce,p.parent,site,action,backing,bytes) : 0;
}
AVBufferPool *kp_av_buffer_pool_init2_owned_v1(size_t size,void *opaque,
    AVBufferRef*(*alloc)(void*,size_t),void(*pool_free)(void*),const KPBufferPoolOwnerV1 *input)
{
    KPBufferPoolCapabilityV1 owner;
    KPBufferPoolV1 *root;
    AVBufferPool *pool;
    if (!input || input->size!=sizeof(*input) || input->version!=1 ||
        !input->capability.event || !input->capability.ledger || !alloc)
        return NULL;
    owner=input->capability;
    if (kp_pool_event(owner,8,2,0,sizeof(*root))) return NULL;
    root=av_mallocz(sizeof(*root));
    if (!root) {kp_pool_event(owner,8,4,0,sizeof(*root));return NULL;}
    pool=&root->pool;
    if (ff_mutex_init(&pool->mutex,NULL)) {
        av_free(root);kp_pool_event(owner,8,4,0,sizeof(*root));return NULL;
    }
    root->owner=owner;pool->kp_owner=&root->owner;
    pool->size=size;pool->opaque=opaque;pool->alloc2=alloc;
    pool->alloc=av_buffer_alloc;pool->pool_free=pool_free;
    atomic_init(&pool->refcount,1);
    if (kp_pool_event(owner,8,3,(uintptr_t)root,sizeof(*root))) {
        uintptr_t original=(uintptr_t)root;
        ff_mutex_destroy(&pool->mutex);av_free(root);
        kp_pool_event(owner,8,5,original,sizeof(*root));return NULL;
    }
    return pool;
}

AVBufferPool *kp_wv_control_pool_init_v1(size_t size,void *opaque,
    AVBufferRef*(*alloc)(void*,size_t),void(*pool_free)(void*),const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPWvPoolV1 *root;AVBufferPool *pool;KPWvControlV1 saved;uint32_t key;
    if(!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event||!input->capability.ledger||!alloc||!kp_wv_key(ancestor))return NULL;
    saved=(KPWvControlV1){input->capability,ancestor};key=kp_wv_event(saved,66,2,(uintptr_t)opaque,sizeof(*root));if(!kp_wv_key(key))return NULL;saved.serial=key;
    root=av_mallocz(sizeof(*root));if(!root){kp_wv_event(saved,66,4,0,sizeof(*root));return NULL;}
    pool=&root->pool;if(ff_mutex_init(&pool->mutex,NULL)){av_free(root);kp_wv_event(saved,66,4,0,sizeof(*root));return NULL;}
    root->owner=saved;pool->kp_owner=&root->owner.capability;
    pool->size=size;pool->opaque=opaque;pool->alloc2=alloc;pool->alloc=kp_wv_pool_fallback;pool->pool_free=pool_free;atomic_init(&pool->refcount,1);
    if(kp_wv_event(saved,66,3,(uintptr_t)root,sizeof(*root))){uintptr_t p=(uintptr_t)root;ff_mutex_destroy(&pool->mutex);av_free(root);kp_wv_event(saved,66,5,p,sizeof(*root));return NULL;}
    return pool;
}

AVBufferPool *kp_flac_control_pool_init_v1(size_t size,void *opaque,
    AVBufferRef*(*alloc)(void*,size_t),void(*pool_free)(void*),const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPFlacPoolV1 *root;AVBufferPool *pool;KPFlacControlV1 saved;uint32_t key;
    if(!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event||!input->capability.ledger||!alloc||!kp_flac_key(ancestor))return NULL;
    saved=(KPFlacControlV1){input->capability,ancestor};key=kp_flac_event(saved,66,2,(uintptr_t)opaque,sizeof(*root));if(!kp_flac_key(key))return NULL;saved.serial=key;
    root=av_mallocz(sizeof(*root));if(!root){kp_flac_event(saved,66,4,0,sizeof(*root));return NULL;}
    pool=&root->pool;if(ff_mutex_init(&pool->mutex,NULL)){av_free(root);kp_flac_event(saved,66,4,0,sizeof(*root));return NULL;}
    root->owner=saved;pool->kp_owner=&root->owner.capability;
    pool->size=size;pool->opaque=opaque;pool->alloc2=alloc;pool->alloc=kp_flac_pool_fallback;pool->pool_free=pool_free;atomic_init(&pool->refcount,1);
    if(kp_flac_event(saved,66,3,(uintptr_t)root,sizeof(*root))){uintptr_t p=(uintptr_t)root;ff_mutex_destroy(&pool->mutex);av_free(root);kp_flac_event(saved,66,5,p,sizeof(*root));return NULL;}
    return pool;
}

AVBufferPool *kp_mov_control_pool_init_v1(size_t size,void *opaque,
    AVBufferRef*(*alloc)(void*,size_t),void(*pool_free)(void*),const KPBufferPoolOwnerV1 *input,uint32_t ancestor)
{
    KPMovPoolV1 *root;AVBufferPool *pool;KPMovControlV1 saved;uint32_t key;
    if(!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event||!input->capability.ledger||!alloc||!kp_mov_key(ancestor))return NULL;
    saved=(KPMovControlV1){input->capability,ancestor};key=kp_mov_event(saved,66,2,(uintptr_t)opaque,sizeof(*root));if(!kp_mov_key(key))return NULL;saved.serial=key;
    root=av_mallocz(sizeof(*root));if(!root){kp_mov_event(saved,66,4,0,sizeof(*root));return NULL;}
    pool=&root->pool;if(ff_mutex_init(&pool->mutex,NULL)){av_free(root);kp_mov_event(saved,66,4,0,sizeof(*root));return NULL;}
    root->owner=saved;pool->kp_owner=&root->owner.capability;
    pool->size=size;pool->opaque=opaque;pool->alloc2=alloc;pool->alloc=kp_mov_pool_fallback;pool->pool_free=pool_free;atomic_init(&pool->refcount,1);
    if(kp_mov_event(saved,66,3,(uintptr_t)root,sizeof(*root))){uintptr_t p=(uintptr_t)root;ff_mutex_destroy(&pool->mutex);av_free(root);kp_mov_event(saved,66,5,p,sizeof(*root));return NULL;}
    return pool;
}

AVBufferPool *av_buffer_pool_init2(size_t size, void *opaque,
                                   AVBufferRef* (*alloc)(void *opaque, size_t size),
                                   void (*pool_free)(void *opaque))
{
    AVBufferPool *pool = av_mallocz(sizeof(*pool));
    if (!pool)
        return NULL;

    if (ff_mutex_init(&pool->mutex, NULL)) {
        av_free(pool);
        return NULL;
    }

    pool->size      = size;
    pool->opaque    = opaque;
    pool->alloc2    = alloc;
    pool->alloc     = av_buffer_alloc; // fallback
    pool->pool_free = pool_free;

    atomic_init(&pool->refcount, 1);

    return pool;
}

AVBufferPool *av_buffer_pool_init(size_t size, AVBufferRef* (*alloc)(size_t size))
{
    AVBufferPool *pool = av_mallocz(sizeof(*pool));
    if (!pool)
        return NULL;

    if (ff_mutex_init(&pool->mutex, NULL)) {
        av_free(pool);
        return NULL;
    }

    pool->size     = size;
    pool->alloc    = alloc ? alloc : av_buffer_alloc;

    atomic_init(&pool->refcount, 1);

    return pool;
}

static void buffer_pool_flush(AVBufferPool *pool)
{
    while (pool->pool) {
        BufferPoolEntry *buf = pool->pool;
        pool->pool = buf->next;

        KPBufferPoolCapabilityV1 owner=kp_pool_snapshot(pool);
        KPWvControlV1 wavpack=(kp_wv_pool(pool)||kp_flac_pool(pool)||kp_mov_pool(pool)) ? ((KPWvEntryV1*)buf)->owner : (KPWvControlV1){0};
        int flac=kp_mov_pool(pool)?2:kp_flac_pool(pool);
        uintptr_t original=(uintptr_t)buf;
        buf->free(buf->opaque, buf->data);
        av_freep(&buf);
        if(wavpack.capability.event)kp_serial_event(flac,wavpack,67,6,original,sizeof(KPWvEntryV1));
        else kp_pool_event(owner,9,6,original,sizeof(BufferPoolEntry));
    }
}

/*
 * This function gets called when the pool has been uninited and
 * all the buffers returned to it.
 */
static void buffer_pool_free(AVBufferPool *pool)
{
    KPBufferPoolCapabilityV1 owner=kp_pool_snapshot(pool);
    uintptr_t original=(uintptr_t)pool;
    KPWvControlV1 wavpack=kp_serial_pool_snapshot(pool);
    int flac=kp_mov_pool(pool)?2:kp_flac_pool(pool);
    buffer_pool_flush(pool);
    ff_mutex_destroy(&pool->mutex);

    if (pool->pool_free)
        pool->pool_free(pool->opaque);

    av_freep(&pool);
    if(wavpack.capability.event)kp_serial_event(flac,wavpack,66,6,original,sizeof(KPWvPoolV1));
    else kp_pool_event(owner,8,6,original,sizeof(KPBufferPoolV1));
}

void av_buffer_pool_uninit(AVBufferPool **ppool)
{
    AVBufferPool *pool;

    if (!ppool || !*ppool)
        return;
    pool   = *ppool;
    *ppool = NULL;

    ff_mutex_lock(&pool->mutex);
    buffer_pool_flush(pool);
    ff_mutex_unlock(&pool->mutex);

    if (atomic_fetch_sub_explicit(&pool->refcount, 1, memory_order_acq_rel) == 1)
        buffer_pool_free(pool);
}

static void pool_release_buffer(void *opaque, uint8_t *data)
{
    BufferPoolEntry *buf = opaque;
    AVBufferPool *pool = buf->pool;

    ff_mutex_lock(&pool->mutex);
    buf->next = pool->pool;
    pool->pool = buf;
    ff_mutex_unlock(&pool->mutex);

    if (atomic_fetch_sub_explicit(&pool->refcount, 1, memory_order_acq_rel) == 1)
        buffer_pool_free(pool);
}

/* allocate a new buffer and override its free() callback so that
 * it is returned to the pool on free */
static AVBufferRef *pool_alloc_buffer(AVBufferPool *pool)
{
    BufferPoolEntry *buf;
    AVBufferRef     *ret;

    av_assert0(pool->alloc || pool->alloc2);

    ret = pool->alloc2 ? pool->alloc2(pool->opaque, pool->size) :
                         pool->alloc(pool->size);
    if (!ret)
        return NULL;

    if (kp_mov_pool(pool)) {
        KPMovEntryV1 *entry;KPMovControlV1 saved=kp_mov_pool_snapshot(pool);
        uint32_t key=kp_mov_event(saved,67,2,(uintptr_t)ret->buffer->data,sizeof(*entry));
        if(!kp_mov_key(key)){av_buffer_unref(&ret);return NULL;}saved.serial=key;
        entry=av_mallocz(sizeof(*entry));if(!entry){kp_mov_event(saved,67,4,0,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        entry->owner=saved;
        if(kp_mov_event(saved,67,3,(uintptr_t)entry,sizeof(*entry))){uintptr_t p=(uintptr_t)entry;av_free(entry);kp_mov_event(saved,67,5,p,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        buf=&entry->entry;
    } else if (kp_flac_pool(pool)) {
        KPFlacEntryV1 *entry;KPFlacControlV1 saved=kp_flac_pool_snapshot(pool);
        uint32_t key=kp_flac_event(saved,67,2,(uintptr_t)ret->buffer->data,sizeof(*entry));
        if(!kp_flac_key(key)){av_buffer_unref(&ret);return NULL;}saved.serial=key;
        entry=av_mallocz(sizeof(*entry));if(!entry){kp_flac_event(saved,67,4,0,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        entry->owner=saved;
        if(kp_flac_event(saved,67,3,(uintptr_t)entry,sizeof(*entry))){uintptr_t p=(uintptr_t)entry;av_free(entry);kp_flac_event(saved,67,5,p,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        buf=&entry->entry;
    } else if (kp_wv_pool(pool)) {
        KPWvEntryV1 *entry;KPWvControlV1 saved=kp_wv_pool_snapshot(pool);
        uint32_t key=kp_wv_event(saved,67,2,(uintptr_t)ret->buffer->data,sizeof(*entry));
        if(!kp_wv_key(key)){av_buffer_unref(&ret);return NULL;}saved.serial=key;
        entry=av_mallocz(sizeof(*entry));if(!entry){kp_wv_event(saved,67,4,0,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        entry->owner=saved;
        if(kp_wv_event(saved,67,3,(uintptr_t)entry,sizeof(*entry))){uintptr_t p=(uintptr_t)entry;av_free(entry);kp_wv_event(saved,67,5,p,sizeof(*entry));av_buffer_unref(&ret);return NULL;}
        buf=&entry->entry;
    } else {
        KPBufferPoolCapabilityV1 owner=kp_pool_snapshot(pool);
        if (kp_pool_event(owner,9,2,(uintptr_t)ret->buffer->data,sizeof(*buf))) {
            av_buffer_unref(&ret);return NULL;
        }
        buf = av_mallocz(sizeof(*buf));
        if (!buf) {
            kp_pool_event(owner,9,4,0,sizeof(*buf));
            av_buffer_unref(&ret);return NULL;
        }
        if (kp_pool_event(owner,9,3,(uintptr_t)buf,sizeof(*buf))) {
            uintptr_t original=(uintptr_t)buf;
            av_free(buf);kp_pool_event(owner,9,5,original,sizeof(*buf));
            av_buffer_unref(&ret);return NULL;
        }
    }

    buf->data   = ret->buffer->data;
    buf->opaque = ret->buffer->opaque;
    buf->free   = ret->buffer->free;
    buf->pool   = pool;

    ret->buffer->opaque = buf;
    ret->buffer->free   = pool_release_buffer;

    return ret;
}

AVBufferRef *av_buffer_pool_get(AVBufferPool *pool)
{
    AVBufferRef *ret;
    BufferPoolEntry *buf;

    ff_mutex_lock(&pool->mutex);
    buf = pool->pool;
    if (buf) {
        memset(&buf->buffer, 0, sizeof(buf->buffer));
        KPBufferPoolCapabilityV1 owner=kp_pool_snapshot(pool);
        buf->buffer.flags_internal=BUFFER_FLAG_NO_FREE | (kp_mov_pool(pool) ? KP_BUFFER_MOV : kp_flac_pool(pool) ? KP_BUFFER_FLAC : kp_wv_pool(pool) ? KP_BUFFER_WAVPACK : owner.event ? KP_BUFFER_EMBEDDED_OWNED : 0);
        ret = buffer_create(&buf->buffer, buf->data, pool->size,
                            pool_release_buffer, buf, 0, owner);
        if (ret) {
            pool->pool = buf->next;
            buf->next = NULL;
            buf->buffer.flags_internal |= BUFFER_FLAG_NO_FREE;
        }
    } else {
        ret = pool_alloc_buffer(pool);
    }
    ff_mutex_unlock(&pool->mutex);

    if (ret)
        atomic_fetch_add_explicit(&pool->refcount, 1, memory_order_relaxed);

    return ret;
}

void *av_buffer_pool_buffer_get_opaque(const AVBufferRef *ref)
{
    BufferPoolEntry *buf = ref->buffer->opaque;
    av_assert0(buf);
    return buf->opaque;
}

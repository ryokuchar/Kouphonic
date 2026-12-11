/*
 * AVPacket functions for libavcodec
 * Copyright (c) 2000, 2001, 2002 Fabrice Bellard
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

#include <string.h>

#include "libavutil/avassert.h"
#include "libavutil/avutil.h"
#include "libavutil/container_fifo.h"
#include "libavutil/intreadwrite.h"
#include "libavutil/mathematics.h"
#include "libavutil/mem.h"
#include "libavutil/kp_pool.h"
#include "libavutil/rational.h"
#include "libavutil/thread.h"

#include "defs.h"
#include "packet.h"
#include "packet_internal.h"

#if FF_API_INIT_PACKET
void av_init_packet(AVPacket *pkt)
{
    pkt->pts                  = AV_NOPTS_VALUE;
    pkt->dts                  = AV_NOPTS_VALUE;
    pkt->pos                  = -1;
    pkt->duration             = 0;
    pkt->flags                = 0;
    pkt->stream_index         = 0;
    pkt->buf                  = NULL;
    pkt->side_data            = NULL;
    pkt->side_data_elems      = 0;
    pkt->opaque               = NULL;
    pkt->opaque_ref           = NULL;
    pkt->time_base            = av_make_q(0, 1);
}
#endif

static void get_packet_defaults(AVPacket *pkt)
{
    memset(pkt, 0, sizeof(*pkt));

    pkt->pts             = AV_NOPTS_VALUE;
    pkt->dts             = AV_NOPTS_VALUE;
    pkt->pos             = -1;
    pkt->time_base       = av_make_q(0, 1);
}

AVPacket *av_packet_alloc(void)
{
    AVPacket *pkt = av_malloc(sizeof(AVPacket));
    if (!pkt)
        return pkt;

    get_packet_defaults(pkt);

    return pkt;
}

void av_packet_free(AVPacket **pkt)
{
    if (!pkt || !*pkt)
        return;

    av_packet_unref(*pkt);
    av_freep(pkt);
}

static int packet_alloc(AVBufferRef **buf, int size)
{
    int ret;
    if (size < 0 || size >= INT_MAX - AV_INPUT_BUFFER_PADDING_SIZE)
        return AVERROR(EINVAL);

    ret = av_buffer_realloc(buf, size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (ret < 0)
        return ret;

    memset((*buf)->data + size, 0, AV_INPUT_BUFFER_PADDING_SIZE);

    return 0;
}

int av_new_packet(AVPacket *pkt, int size)
{
    AVBufferRef *buf = NULL;
    int ret = packet_alloc(&buf, size);
    if (ret < 0)
        return ret;

    get_packet_defaults(pkt);
    pkt->buf      = buf;
    pkt->data     = buf->data;
    pkt->size     = size;

    return 0;
}

int kp_av_new_packet_owned_v1(AVPacket *pkt,int size,const KPBufferPoolOwnerV1 *input)
{
    AVBufferRef *buf;
    if (size<0 || size>=INT_MAX-AV_INPUT_BUFFER_PADDING_SIZE) return AVERROR(EINVAL);
    buf=kp_av_buffer_packet_alloc_v1((size_t)size+AV_INPUT_BUFFER_PADDING_SIZE,input);
    if (!buf) return AVERROR(ENOMEM);
    memset(buf->data+size,0,AV_INPUT_BUFFER_PADDING_SIZE);
    get_packet_defaults(pkt);pkt->buf=buf;pkt->data=buf->data;pkt->size=size;return 0;
}

void av_shrink_packet(AVPacket *pkt, int size)
{
    if (pkt->size <= size)
        return;
    pkt->size = size;
    memset(pkt->data + size, 0, AV_INPUT_BUFFER_PADDING_SIZE);
}

int av_grow_packet(AVPacket *pkt, int grow_by)
{
    int new_size;
    av_assert0((unsigned)pkt->size <= INT_MAX - AV_INPUT_BUFFER_PADDING_SIZE);
    if ((unsigned)grow_by >
        INT_MAX - (pkt->size + AV_INPUT_BUFFER_PADDING_SIZE))
        return AVERROR(ENOMEM);

    new_size = pkt->size + grow_by + AV_INPUT_BUFFER_PADDING_SIZE;
    if (pkt->buf) {
        size_t data_offset;
        uint8_t *old_data = pkt->data;
        if (pkt->data == NULL) {
            data_offset = 0;
            pkt->data = pkt->buf->data;
        } else {
            data_offset = pkt->data - pkt->buf->data;
            if (data_offset > INT_MAX - new_size)
                return AVERROR(ENOMEM);
        }

        if (new_size + data_offset > pkt->buf->size ||
            !av_buffer_is_writable(pkt->buf)) {
            int ret;

            // allocate slightly more than requested to avoid excessive
            // reallocations
            if (new_size + data_offset < INT_MAX - new_size/16)
                new_size += new_size/16;

            ret = av_buffer_realloc(&pkt->buf, new_size + data_offset);
            if (ret < 0) {
                pkt->data = old_data;
                return ret;
            }
            pkt->data = pkt->buf->data + data_offset;
        }
    } else {
        pkt->buf = av_buffer_alloc(new_size);
        if (!pkt->buf)
            return AVERROR(ENOMEM);
        if (pkt->size > 0)
            memcpy(pkt->buf->data, pkt->data, pkt->size);
        pkt->data = pkt->buf->data;
    }
    pkt->size += grow_by;
    memset(pkt->data + pkt->size, 0, AV_INPUT_BUFFER_PADDING_SIZE);

    return 0;
}

int av_packet_from_data(AVPacket *pkt, uint8_t *data, int size)
{
    if (size >= INT_MAX - AV_INPUT_BUFFER_PADDING_SIZE)
        return AVERROR(EINVAL);

    pkt->buf = av_buffer_create(data, size + AV_INPUT_BUFFER_PADDING_SIZE,
                                av_buffer_default_free, NULL, 0);
    if (!pkt->buf)
        return AVERROR(ENOMEM);

    pkt->data = data;
    pkt->size = size;

    return 0;
}


/* Project-owned arrays only: payloads and property-only deep copies are separate.
 * The public Packet and SideData layouts and unbound allocator path are unchanged. */
typedef char kp_packet_property_shape_v1[(sizeof(AVPacketSideData)==24&&AV_PKT_DATA_NB==40)?1:-1];
int kp_packet_properties_sizes_v2(uint32_t out[10])
{
    if(!out||out[0]!=40||out[1]!=2)return AVERROR(EINVAL);
    out[2]=sizeof(AVPacketSideData);out[3]=AV_PKT_DATA_NB;out[4]=sizeof(AVPacketSideData)*AV_PKT_DATA_NB;
    out[5]=10;out[6]=12;out[7]=2;out[8]=sizeof(KPBufferPoolCapabilityV1);out[9]=sizeof(KPBufferPoolOwnerV1);return 0;
}
static KPBufferPoolCapabilityV1 kp_packet_property_owner(const AVPacket *pkt)
{
    KPBufferPoolOwnerV1 out={sizeof(out),1,{0}};
    if(kp_av_buffer_packet_owner_v1(pkt->buf,&out)<0)return (KPBufferPoolCapabilityV1){0};
    return out.capability;
}
static uint32_t kp_packet_property_event(KPBufferPoolCapabilityV1 o,uint32_t action,uintptr_t p,size_t size)
{return o.event?o.event(o.ledger,o.generation,o.nonce,o.parent,29,action,p,size):0;}
/* Query returns original requested bytes, UINT32_MAX for a valid foreign array,
 * or a status (<24) for a stale binding. Never infer capacity from logical elems. */
static uint32_t kp_packet_property_request(KPBufferPoolCapabilityV1 o,const void *p)
{return p&&o.event?kp_packet_property_event(o,8,(uintptr_t)p,0):UINT32_MAX;}
static int kp_packet_property_size(uint32_t size)
{return size>=sizeof(AVPacketSideData)&&size<=AV_PKT_DATA_NB*sizeof(AVPacketSideData)&&size%sizeof(AVPacketSideData)==0;}

/* Exact selected Ogg skip/discard payload. Property-only copies, other types,
 * and APIs without an owning Packet retain their original allocation path.
 * No header/footer/public layout or default allocator semantics change. */
typedef char kp_packet_skip_shape_v1[(AV_INPUT_BUFFER_PADDING_SIZE==64)?1:-1];
int kp_packet_properties_skip_sizes_v1(uint32_t out[8])
{
    if(!out||out[0]!=32||out[1]!=1)return AVERROR(EINVAL);
    out[2]=10;out[3]=AV_INPUT_BUFFER_PADDING_SIZE;out[4]=10+AV_INPUT_BUFFER_PADDING_SIZE;
    out[5]=10;out[6]=11;out[7]=2;return 0;
}
static uint32_t kp_packet_skip_event(KPBufferPoolCapabilityV1 o,uint32_t action,uintptr_t p,size_t size)
{return o.event?o.event(o.ledger,o.generation,o.nonce,o.parent,30,action,p,size):0;}
static uint32_t kp_packet_skip_request(KPBufferPoolCapabilityV1 o,const void *p)
{return p&&o.event?kp_packet_skip_event(o,8,(uintptr_t)p,0):UINT32_MAX;}
static void kp_packet_skip_free(KPBufferPoolCapabilityV1 o,uint8_t **data)
{
    uintptr_t original=(uintptr_t)*data;
    uint32_t request=kp_packet_skip_request(o,*data);
    av_freep(data);
    if(request>=64&&request<=74)kp_packet_skip_event(o,6,original,request);
}

/* One pinned private tuple: at most24 selected physical array requests, including
 * old/new realloc overlap. Foreign addresses are compared, never dereferenced.
 * Serial identity prevents a completed free from clearing a reused row/address.
 * No callback, allocator or wait is entered while this mutex is held. */
#define KP_PROPERTY_ROWS 24
typedef struct KPPropertyRow {
    uintptr_t pointer;
    KPBufferPoolCapabilityV1 owner;
    size_t bytes;
    uint64_t serial;
    uint32_t phase; /*0 empty,1 reserved,2 live,4 consuming*/
    uint32_t cleanup_mode; /*explicit test/verification-only dispatch, normally0*/
} KPPropertyRow;
typedef struct KPPropertyRegistry {
    AVMutex mutex;
    uint64_t next_serial;
    KPPropertyRow rows[KP_PROPERTY_ROWS];
} KPPropertyRegistry;
static KPPropertyRegistry kp_property_registry={AV_MUTEX_INITIALIZER,0,{{0}}};
typedef char kp_property_registry_shape[(sizeof(AVMutex)==8&&sizeof(KPPropertyRow)==72&&sizeof(kp_property_registry)==1744)?1:-1];
static int kp_property_same(KPBufferPoolCapabilityV1 a,KPBufferPoolCapabilityV1 b)
{return a.ledger==b.ledger&&a.event==b.event&&a.generation==b.generation&&a.nonce==b.nonce&&a.parent==b.parent;}
static KPPropertyRow kp_property_lookup(const void *p,int consume)
{
    KPPropertyRow out={0};
    if(!p)return out;
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];
        if(r->phase==2&&r->pointer==(uintptr_t)p){out=*r;if(consume)r->phase=4;break;}
    }
    ff_mutex_unlock(&kp_property_registry.mutex);return out;
}
static uint64_t kp_property_reserve(KPBufferPoolCapabilityV1 owner,uintptr_t old,size_t bytes,uint64_t *old_id)
{
    uint64_t id=0;int empty=-1,prior=-1;*old_id=0;
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];
        if(!r->phase&&empty<0)empty=i;
        if(old&&r->phase==2&&r->pointer==old&&kp_property_same(r->owner,owner))prior=i;
    }
    if(empty>=0&&(!old||prior>=0)&&kp_property_registry.next_serial!=UINT64_MAX){
        id=++kp_property_registry.next_serial;
        if(prior>=0){*old_id=kp_property_registry.rows[prior].serial;kp_property_registry.rows[prior].phase=4;}
        kp_property_registry.rows[empty]=(KPPropertyRow){0,owner,bytes,id,1,0};
    }
    ff_mutex_unlock(&kp_property_registry.mutex);return id;
}
static void kp_property_rollback(uint64_t id,uint64_t old_id)
{
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];
        if(r->serial==id&&r->phase==1)*r=(KPPropertyRow){0};
        else if(old_id&&r->serial==old_id&&r->phase==4)r->phase=2;
    }
    ff_mutex_unlock(&kp_property_registry.mutex);
}
static void kp_property_publish(uint64_t id,uint64_t old_id,uintptr_t p)
{
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];
        if(r->serial==id&&r->phase==1){r->pointer=p;r->phase=2;}
        else if(old_id&&r->serial==old_id&&r->phase==4)*r=(KPPropertyRow){0};
    }
    ff_mutex_unlock(&kp_property_registry.mutex);
}
static void kp_property_finish(uint64_t id)
{
    if(!id)return;
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];
        if(r->serial==id){*r=(KPPropertyRow){0};break;}
    }
    ff_mutex_unlock(&kp_property_registry.mutex);
}
static void kp_property_mode_clear(uint64_t id)
{
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++)if(kp_property_registry.rows[i].serial==id)kp_property_registry.rows[i].cleanup_mode=0;
    ff_mutex_unlock(&kp_property_registry.mutex);
}
int kp_packet_properties_registry_sizes_v1(uint32_t out[10])
{
    if(!out||out[0]!=40||out[1]!=1)return AVERROR(EINVAL);
    out[2]=sizeof(KPPropertyRow);out[3]=KP_PROPERTY_ROWS;out[4]=sizeof(AVMutex);out[5]=offsetof(KPPropertyRegistry,rows);
    out[6]=sizeof(kp_property_registry);out[7]=sizeof(KPBufferPoolCapabilityV1);out[8]=960;out[9]=1;return 0;
}
int kp_packet_properties_registry_view_v1(uint64_t out[8])
{
    if(!out||out[0]!=64||out[1]!=1)return AVERROR(EINVAL);
    out[2]=out[3]=out[4]=out[5]=0;
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++){
        KPPropertyRow *r=&kp_property_registry.rows[i];if(!r->phase)continue;
        out[2]++;out[3]+=r->phase==1;out[4]+=r->phase==4;out[5]+=r->phase==2;
    }
    out[6]=kp_property_registry.next_serial;out[7]=sizeof(kp_property_registry);
    ff_mutex_unlock(&kp_property_registry.mutex);return 0;
}
int kp_packet_properties_registry_probe_v1(const void *p,uint64_t out[10])
{
    KPPropertyRow r;
    if(!out||out[0]!=80||out[1]!=1)return AVERROR(EINVAL);r=kp_property_lookup(p,0);
    out[2]=r.phase==2;out[3]=r.bytes;out[4]=r.serial;out[5]=r.owner.generation;out[6]=r.owner.nonce;
    out[7]=r.owner.parent;out[8]=(uintptr_t)r.owner.ledger;out[9]=r.phase;return 0;
}

static void kp_packet_property_payloads_free(KPBufferPoolCapabilityV1 o,AVPacketSideData *sd,int elems)
{for(int i=0;i<elems;i++)kp_packet_skip_free(o,&sd[i].data);}

static int kp_packet_property_resize(AVPacket *pkt,int elems,KPBufferPoolCapabilityV1 o,size_t old_size,int copy,int generic)
{
    uintptr_t old=(uintptr_t)pkt->side_data;int old_elems=pkt->side_data_elems;
    size_t size=elems*sizeof(AVPacketSideData);AVPacketSideData *next;
    uint64_t old_id=0,id;
    if(kp_packet_property_event(o,copy?12:2,old,size))return AVERROR(ENOMEM);
    id=kp_property_reserve(o,old,size,&old_id);
    if(!id){kp_packet_property_event(o,13,old,size);kp_packet_property_event(o,4,old,size);return AVERROR(ENOMEM);}
    next=generic?av_realloc_array(pkt->side_data,elems,sizeof(AVPacketSideData)):av_realloc(pkt->side_data,size);
    if(!next){kp_property_rollback(id,old_id);kp_packet_property_event(o,4,old,size);return AVERROR(ENOMEM);}
    kp_property_publish(id,old_id,(uintptr_t)next);
    pkt->side_data=next;
    if(kp_packet_property_event(o,3,(uintptr_t)next,size)){
        uintptr_t backing=(uintptr_t)next;pkt->side_data=NULL;pkt->side_data_elems=0;
        kp_property_lookup(next,1);kp_packet_property_payloads_free(o,next,old_elems);av_free(next);kp_property_finish(id);
        kp_packet_property_event(o,5,backing,size);
        if(old)kp_packet_property_event(o,7|256,old,old_size);
        return AVERROR(ENOMEM);
    }
    if(old&&kp_packet_property_event(o,7,old,old_size)){
        uintptr_t backing=(uintptr_t)next;pkt->side_data=NULL;pkt->side_data_elems=0;
        kp_property_lookup(next,1);kp_packet_property_payloads_free(o,next,old_elems);av_free(next);kp_property_finish(id);
        kp_packet_property_event(o,6,backing,size);return AVERROR(ENOMEM);
    }
    return 0;
}

static void kp_packet_free_side_data_owned(AVPacket *pkt,KPBufferPoolCapabilityV1 owner)
{
    KPPropertyRow known=kp_property_lookup(pkt->side_data,0);
    if(known.cleanup_mode){kp_property_mode_clear(known.serial);if(known.cleanup_mode==1){av_packet_side_data_free(&pkt->side_data,&pkt->side_data_elems);return;}av_packet_side_data_remove(pkt->side_data,&pkt->side_data_elems,AV_PKT_DATA_SKIP_SAMPLES);}
    KPPropertyRow row=kp_property_lookup(pkt->side_data,1);
    if(row.serial)owner=row.owner;
    uintptr_t original=(uintptr_t)pkt->side_data;
    uint32_t request=kp_packet_property_request(owner,pkt->side_data);
    kp_packet_property_payloads_free(owner,pkt->side_data,pkt->side_data_elems);
    av_freep(&pkt->side_data);pkt->side_data_elems=0;kp_property_finish(row.serial);
    if(kp_packet_property_size(request))kp_packet_property_event(owner,6,original,request);
}

void av_packet_free_side_data(AVPacket *pkt)
{kp_packet_free_side_data_owned(pkt,kp_packet_property_owner(pkt));}

static int kp_packet_add_side_data_owned(AVPacket *pkt, enum AVPacketSideDataType type,
                            uint8_t *data, size_t size,KPBufferPoolCapabilityV1 owner,int copy,int generic)
{
    AVPacketSideData *tmp;
    int i, elems = pkt->side_data_elems;
    uint32_t request;
    KPPropertyRow registered=kp_property_lookup(pkt->side_data,0);
    if(registered.serial)owner=registered.owner;
    if(owner.event&&(elems<0||elems>AV_PKT_DATA_NB||(elems&&!pkt->side_data)||(registered.serial&&(size_t)elems>registered.bytes/sizeof(*tmp)))){
        kp_packet_property_event(owner,9,(uintptr_t)pkt->side_data,(size_t)elems*sizeof(*tmp));return AVERROR(EINVAL);
    }
    request=kp_packet_property_request(owner,pkt->side_data);
    if(owner.event&&request!=UINT32_MAX&&!kp_packet_property_size(request))return AVERROR(EINVAL);

    for (i = 0; i < elems; i++) {
        AVPacketSideData *sd = &pkt->side_data[i];

        if (sd->type == type) {
            kp_packet_skip_free(owner,&sd->data);
            sd->data = data;
            sd->size = size;
            return 0;
        }
    }

    if ((unsigned)elems + 1 > AV_PKT_DATA_NB)
        return AVERROR(ERANGE);

    if(owner.event&&(!pkt->side_data||kp_packet_property_size(request))){
        int ret=kp_packet_property_resize(pkt,elems+1,owner,pkt->side_data?request:0,copy,generic);
        if(ret<0)return ret;
    }else{
        tmp=av_realloc(pkt->side_data,(elems+1)*sizeof(*tmp));
        if(!tmp)return AVERROR(ENOMEM);
        pkt->side_data=tmp;
    }
    pkt->side_data[elems].data = data;
    pkt->side_data[elems].size = size;
    pkt->side_data[elems].type = type;
    pkt->side_data_elems++;

    return 0;
}


int av_packet_add_side_data(AVPacket *pkt,enum AVPacketSideDataType type,uint8_t *data,size_t size)
{return kp_packet_add_side_data_owned(pkt,type,data,size,kp_packet_property_owner(pkt),0,0);}

static uint8_t *kp_packet_new_side_data_owned(AVPacket *pkt, enum AVPacketSideDataType type,
                                 size_t size,KPBufferPoolCapabilityV1 owner,int copy,int admit_skip)
{
    int ret;
    uint8_t *data;

    if (size > SIZE_MAX - AV_INPUT_BUFFER_PADDING_SIZE)
        return NULL;
    int selected=owner.event&&type==AV_PKT_DATA_SKIP_SAMPLES&&(copy?admit_skip:size==10);
    size_t request=size+AV_INPUT_BUFFER_PADDING_SIZE;
    uintptr_t old=0;
    if(selected){
        KPPropertyRow registered=kp_property_lookup(pkt->side_data,0);
        if(pkt->side_data_elems<0||pkt->side_data_elems>AV_PKT_DATA_NB||(pkt->side_data_elems&&!pkt->side_data)||(registered.serial&&(size_t)pkt->side_data_elems>registered.bytes/sizeof(AVPacketSideData))){
            kp_packet_property_event(owner,9,(uintptr_t)pkt->side_data,(size_t)pkt->side_data_elems*sizeof(AVPacketSideData));return NULL;
        }
        for(int i=0;i<pkt->side_data_elems;i++){
            AVPacketSideData *sd=&pkt->side_data[i];
            if(sd->type==type&&(kp_packet_skip_request(owner,sd->data)>=64&&kp_packet_skip_request(owner,sd->data)<=74)){old=(uintptr_t)sd->data;break;}
        }
        if(kp_packet_skip_event(owner,copy?12:2,old,request))return NULL;
    }
    data=av_mallocz(size+AV_INPUT_BUFFER_PADDING_SIZE);
    if(!data){if(selected)kp_packet_skip_event(owner,4,old,request);return NULL;}
    if(selected&&kp_packet_skip_event(owner,3,(uintptr_t)data,request)){
        uintptr_t original=(uintptr_t)data;av_freep(&data);
        kp_packet_skip_event(owner,5,original,request);return NULL;
    }
    ret=kp_packet_add_side_data_owned(pkt,type,data,size,owner,copy,0);
    if(ret<0){kp_packet_skip_free(owner,&data);return NULL;}
    /* add_side_data already transferred ownership. A refused old credit must
     * return failure without freeing the now Packet-owned replacement twice. */
    if(selected&&kp_packet_skip_event(owner,10,0,0))return NULL;
    return data;
}

uint8_t *av_packet_new_side_data(AVPacket *pkt,enum AVPacketSideDataType type,size_t size)
{return kp_packet_new_side_data_owned(pkt,type,size,kp_packet_property_owner(pkt),0,0);}

/* Copy geometry is versioned separately; no AVPacket or SideData layout change. */
int kp_packet_properties_copy_sizes_v1(uint32_t out[10])
{
    if(!out||out[0]!=40||out[1]!=1)return AVERROR(EINVAL);
    out[2]=sizeof(AVPacketSideData);out[3]=AV_PKT_DATA_NB;out[4]=sizeof(AVPacketSideData)*AV_PKT_DATA_NB;
    out[5]=10;out[6]=11;out[7]=12;out[8]=AV_INPUT_BUFFER_PADDING_SIZE;out[9]=10+AV_INPUT_BUFFER_PADDING_SIZE;return 0;
}

uint8_t *av_packet_get_side_data(const AVPacket *pkt, enum AVPacketSideDataType type,
                                 size_t *size)
{
    int i;

    for (i = 0; i < pkt->side_data_elems; i++) {
        if (pkt->side_data[i].type == type) {
            if (size)
                *size = pkt->side_data[i].size;
            return pkt->side_data[i].data;
        }
    }
    if (size)
        *size = 0;
    return NULL;
}

const char *av_packet_side_data_name(enum AVPacketSideDataType type)
{
    switch(type) {
    case AV_PKT_DATA_PALETTE:                    return "Palette";
    case AV_PKT_DATA_NEW_EXTRADATA:              return "New Extradata";
    case AV_PKT_DATA_PARAM_CHANGE:               return "Param Change";
    case AV_PKT_DATA_H263_MB_INFO:               return "H263 MB Info";
    case AV_PKT_DATA_REPLAYGAIN:                 return "Replay Gain";
    case AV_PKT_DATA_DISPLAYMATRIX:              return "Display Matrix";
    case AV_PKT_DATA_STEREO3D:                   return "Stereo 3D";
    case AV_PKT_DATA_AUDIO_SERVICE_TYPE:         return "Audio Service Type";
    case AV_PKT_DATA_QUALITY_STATS:              return "Quality stats";
    case AV_PKT_DATA_FALLBACK_TRACK:             return "Fallback track";
    case AV_PKT_DATA_CPB_PROPERTIES:             return "CPB properties";
    case AV_PKT_DATA_SKIP_SAMPLES:               return "Skip Samples";
    case AV_PKT_DATA_JP_DUALMONO:                return "JP Dual Mono";
    case AV_PKT_DATA_STRINGS_METADATA:           return "Strings Metadata";
    case AV_PKT_DATA_SUBTITLE_POSITION:          return "Subtitle Position";
    case AV_PKT_DATA_MATROSKA_BLOCKADDITIONAL:   return "Matroska BlockAdditional";
    case AV_PKT_DATA_WEBVTT_IDENTIFIER:          return "WebVTT ID";
    case AV_PKT_DATA_WEBVTT_SETTINGS:            return "WebVTT Settings";
    case AV_PKT_DATA_METADATA_UPDATE:            return "Metadata Update";
    case AV_PKT_DATA_MPEGTS_STREAM_ID:           return "MPEGTS Stream ID";
    case AV_PKT_DATA_MASTERING_DISPLAY_METADATA: return "Mastering display metadata";
    case AV_PKT_DATA_CONTENT_LIGHT_LEVEL:        return "Content light level metadata";
    case AV_PKT_DATA_SPHERICAL:                  return "Spherical Mapping";
    case AV_PKT_DATA_A53_CC:                     return "A53 Closed Captions";
    case AV_PKT_DATA_ENCRYPTION_INIT_INFO:       return "Encryption initialization data";
    case AV_PKT_DATA_ENCRYPTION_INFO:            return "Encryption info";
    case AV_PKT_DATA_AFD:                        return "Active Format Description data";
    case AV_PKT_DATA_PRFT:                       return "Producer Reference Time";
    case AV_PKT_DATA_ICC_PROFILE:                return "ICC Profile";
    case AV_PKT_DATA_DOVI_CONF:                  return "DOVI configuration record";
    case AV_PKT_DATA_S12M_TIMECODE:              return "SMPTE ST 12-1:2014 timecode";
    case AV_PKT_DATA_DYNAMIC_HDR10_PLUS:         return "HDR10+ Dynamic Metadata (SMPTE 2094-40)";
    case AV_PKT_DATA_AMBIENT_VIEWING_ENVIRONMENT:return "Ambient viewing environment";
    case AV_PKT_DATA_IAMF_MIX_GAIN_PARAM:        return "IAMF Mix Gain Parameter Data";
    case AV_PKT_DATA_IAMF_DEMIXING_INFO_PARAM:   return "IAMF Demixing Info Parameter Data";
    case AV_PKT_DATA_IAMF_RECON_GAIN_INFO_PARAM: return "IAMF Recon Gain Info Parameter Data";
    case AV_PKT_DATA_FRAME_CROPPING:             return "Frame Cropping";
    case AV_PKT_DATA_LCEVC:                      return "LCEVC NAL data";
    case AV_PKT_DATA_3D_REFERENCE_DISPLAYS:      return "3D Reference Displays Info";
    case AV_PKT_DATA_RTCP_SR:                    return "RTCP Sender Report";
    }
    return NULL;
}

uint8_t *av_packet_pack_dictionary(AVDictionary *dict, size_t *size)
{
    uint8_t *data = NULL;
    *size = 0;

    if (!dict)
        return NULL;

    for (int pass = 0; pass < 2; pass++) {
        const AVDictionaryEntry *t = NULL;
        size_t total_length = 0;

        while ((t = av_dict_iterate(dict, t))) {
            for (int i = 0; i < 2; i++) {
                const char  *str = i ? t->value : t->key;
                const size_t len = strlen(str) + 1;

                if (pass)
                    memcpy(data + total_length, str, len);
                else if (len > SIZE_MAX - total_length)
                    return NULL;
                total_length += len;
            }
        }
        if (pass)
            break;
        data = av_malloc(total_length);
        if (!data)
            return NULL;
        *size = total_length;
    }

    return data;
}

int av_packet_unpack_dictionary(const uint8_t *data, size_t size,
                                AVDictionary **dict)
{
    const uint8_t *end;
    int ret;

    if (!dict || !data || !size)
        return 0;
    end = data + size;
    if (size && end[-1])
        return AVERROR_INVALIDDATA;
    while (data < end) {
        const uint8_t *key = data;
        const uint8_t *val = data + strlen(key) + 1;

        if (val >= end || !*key)
            return AVERROR_INVALIDDATA;

        ret = av_dict_set(dict, key, val, 0);
        if (ret < 0)
            return ret;
        data = val + strlen(val) + 1;
    }

    return 0;
}

int av_packet_shrink_side_data(AVPacket *pkt, enum AVPacketSideDataType type,
                               size_t size)
{
    int i;

    for (i = 0; i < pkt->side_data_elems; i++) {
        if (pkt->side_data[i].type == type) {
            if (size > pkt->side_data[i].size)
                return AVERROR(ENOMEM);
            pkt->side_data[i].size = size;
            return 0;
        }
    }
    return AVERROR(ENOENT);
}

static int kp_packet_copy_props_owned(AVPacket *dst,const AVPacket *src,KPBufferPoolCapabilityV1 owner,int copy)
{
    int i, ret;

    dst->pts                  = src->pts;
    dst->dts                  = src->dts;
    dst->pos                  = src->pos;
    dst->duration             = src->duration;
    dst->flags                = src->flags;
    dst->stream_index         = src->stream_index;
    dst->opaque               = src->opaque;
    dst->time_base            = src->time_base;
    dst->opaque_ref           = NULL;
    dst->side_data            = NULL;
    dst->side_data_elems      = 0;

    ret = av_buffer_replace(&dst->opaque_ref, src->opaque_ref);
    if (ret < 0)
        return ret;

    for (i = 0; i < src->side_data_elems; i++) {
        enum AVPacketSideDataType type = src->side_data[i].type;
        size_t size = src->side_data[i].size;
        uint8_t *src_data = src->side_data[i].data;
        uint32_t original=copy?kp_packet_skip_request(owner,src_data):UINT32_MAX;
        int skip=copy&&type==AV_PKT_DATA_SKIP_SAMPLES&&size<=10&&original>=64&&original<=74&&size+AV_INPUT_BUFFER_PADDING_SIZE<=original;
        uint8_t *dst_data=kp_packet_new_side_data_owned(dst,type,size,owner,copy,skip);

        if (!dst_data) {
            av_buffer_unref(&dst->opaque_ref);
            kp_packet_free_side_data_owned(dst,owner);
            return AVERROR(ENOMEM);
        }
        memcpy(dst_data, src_data, size);
    }

    return 0;
}

int av_packet_copy_props(AVPacket *dst,const AVPacket *src)
{
    KPBufferPoolCapabilityV1 owner=kp_packet_property_owner(src);
    KPPropertyRow member=kp_property_lookup(src->side_data,0);
    uint32_t request=kp_packet_property_request(owner,src->side_data);
    int copy=owner.event&&member.serial&&kp_property_same(member.owner,owner)&&kp_packet_property_size(request)&&request==member.bytes;
    /* Production extract_packet_props copies into last_pkt_props without a
     * destination buffer. Only the exact owned source buffer/table authorizes
     * this origin; property-only and foreign sources keep the original path. */
    if(copy&&(src->side_data_elems<0||src->side_data_elems>AV_PKT_DATA_NB||(size_t)src->side_data_elems>request/sizeof(AVPacketSideData))){
        kp_packet_property_event(owner,9,(uintptr_t)src->side_data,(size_t)src->side_data_elems*sizeof(AVPacketSideData));return AVERROR(EINVAL);
    }
    return kp_packet_copy_props_owned(dst,src,copy?owner:kp_packet_property_owner(dst),copy);
}

void av_packet_unref(AVPacket *pkt)
{
    av_packet_free_side_data(pkt);
    av_buffer_unref(&pkt->opaque_ref);
    av_buffer_unref(&pkt->buf);
    get_packet_defaults(pkt);
}

int av_packet_ref(AVPacket *dst, const AVPacket *src)
{
    int ret;
    KPBufferPoolCapabilityV1 owner=kp_packet_property_owner(src);
    uint32_t request=kp_packet_property_request(owner,src->side_data);
    int copy=owner.event&&kp_packet_property_size(request);
    /* Validate exact source capacity before traversing its copied entries. A
     * foreign property-only table remains on the original unbound path. */
    if(copy&&(src->side_data_elems<0||src->side_data_elems>AV_PKT_DATA_NB||(size_t)src->side_data_elems>request/sizeof(AVPacketSideData))){
        kp_packet_property_event(owner,9,(uintptr_t)src->side_data,(size_t)src->side_data_elems*sizeof(AVPacketSideData));return AVERROR(EINVAL);
    }
    dst->buf = NULL;

    ret=copy?kp_packet_copy_props_owned(dst,src,owner,1):av_packet_copy_props(dst,src);
    if (ret < 0)
        goto fail;

    if (!src->buf) {
        ret = packet_alloc(&dst->buf, src->size);
        if (ret < 0)
            goto fail;
        av_assert1(!src->size || src->data);
        if (src->size)
            memcpy(dst->buf->data, src->data, src->size);

        dst->data = dst->buf->data;
    } else {
        dst->buf = av_buffer_ref(src->buf);
        if (!dst->buf) {
            ret = AVERROR(ENOMEM);
            goto fail;
        }
        dst->data = src->data;
    }

    dst->size = src->size;

    return 0;
fail:
    /* The actual buffer-reference allocator may fail after both copied owners
     * exist. Their explicit source capability is still live before dst->buf. */
    if(copy)kp_packet_free_side_data_owned(dst,owner);
    av_packet_unref(dst);
    return ret;
}

AVPacket *av_packet_clone(const AVPacket *src)
{
    AVPacket *ret = av_packet_alloc();

    if (!ret)
        return ret;

    if (av_packet_ref(ret, src))
        av_packet_free(&ret);

    return ret;
}

void av_packet_move_ref(AVPacket *dst, AVPacket *src)
{
    *dst = *src;
    get_packet_defaults(src);
}

int av_packet_make_refcounted(AVPacket *pkt)
{
    int ret;

    if (pkt->buf)
        return 0;

    ret = packet_alloc(&pkt->buf, pkt->size);
    if (ret < 0)
        return ret;
    av_assert1(!pkt->size || pkt->data);
    if (pkt->size)
        memcpy(pkt->buf->data, pkt->data, pkt->size);

    pkt->data = pkt->buf->data;

    return 0;
}

int av_packet_make_writable(AVPacket *pkt)
{
    AVBufferRef *buf = NULL;
    int ret;

    if (pkt->buf && av_buffer_is_writable(pkt->buf))
        return 0;

    ret = kp_av_buffer_packet_successor_v1(&buf,pkt->buf,(size_t)pkt->size+AV_INPUT_BUFFER_PADDING_SIZE,0);
    if (ret==AVERROR(ENOSYS)) ret = packet_alloc(&buf, pkt->size);
    else if (ret==0) memset(buf->data+pkt->size,0,AV_INPUT_BUFFER_PADDING_SIZE);
    if (ret < 0)
        return ret;
    av_assert1(!pkt->size || pkt->data);
    if (pkt->size)
        memcpy(buf->data, pkt->data, pkt->size);

    av_buffer_unref(&pkt->buf);
    pkt->buf  = buf;
    pkt->data = buf->data;

    return 0;
}

void av_packet_rescale_ts(AVPacket *pkt, AVRational src_tb, AVRational dst_tb)
{
    if (pkt->pts != AV_NOPTS_VALUE)
        pkt->pts = av_rescale_q(pkt->pts, src_tb, dst_tb);
    if (pkt->dts != AV_NOPTS_VALUE)
        pkt->dts = av_rescale_q(pkt->dts, src_tb, dst_tb);
    if (pkt->duration > 0)
        pkt->duration = av_rescale_q(pkt->duration, src_tb, dst_tb);
}

int avpriv_packet_list_put(PacketList *packet_buffer,
                           AVPacket      *pkt,
                           int (*copy)(AVPacket *dst, const AVPacket *src),
                           int flags)
{
    PacketListEntry *pktl = av_malloc(sizeof(*pktl));
    int ret;

    if (!pktl)
        return AVERROR(ENOMEM);

    if (copy) {
        get_packet_defaults(&pktl->pkt);
        ret = copy(&pktl->pkt, pkt);
        if (ret < 0) {
            av_free(pktl);
            return ret;
        }
    } else {
        ret = av_packet_make_refcounted(pkt);
        if (ret < 0) {
            av_free(pktl);
            return ret;
        }
        av_packet_move_ref(&pktl->pkt, pkt);
    }

    pktl->next = NULL;

    if (packet_buffer->head)
        packet_buffer->tail->next = pktl;
    else
        packet_buffer->head = pktl;

    /* Add the packet in the buffered packet list. */
    packet_buffer->tail = pktl;
    return 0;
}

int avpriv_packet_list_get(PacketList *pkt_buffer,
                           AVPacket      *pkt)
{
    PacketListEntry *pktl = pkt_buffer->head;
    if (!pktl)
        return AVERROR(EAGAIN);
    *pkt        = pktl->pkt;
    pkt_buffer->head = pktl->next;
    if (!pkt_buffer->head)
        pkt_buffer->tail = NULL;
    av_freep(&pktl);
    return 0;
}

void avpriv_packet_list_free(PacketList *pkt_buf)
{
    PacketListEntry *tmp = pkt_buf->head;

    while (tmp) {
        PacketListEntry *pktl = tmp;
        tmp = pktl->next;
        av_packet_unref(&pktl->pkt);
        av_freep(&pktl);
    }
    pkt_buf->head = pkt_buf->tail = NULL;
}

int ff_side_data_set_encoder_stats(AVPacket *pkt, int quality, int64_t *error, int error_count, int pict_type)
{
    uint8_t *side_data;
    size_t side_data_size;
    int i;

    side_data = av_packet_get_side_data(pkt, AV_PKT_DATA_QUALITY_STATS, &side_data_size);
    if (!side_data) {
        side_data_size = 4+4+8*error_count;
        side_data = av_packet_new_side_data(pkt, AV_PKT_DATA_QUALITY_STATS,
                                            side_data_size);
    }

    if (!side_data || side_data_size < 4+4+8*error_count)
        return AVERROR(ENOMEM);

    AV_WL32(side_data   , quality  );
    side_data[4] = pict_type;
    side_data[5] = error_count;
    for (i = 0; i<error_count; i++)
        AV_WL64(side_data+8 + 8*i , error[i]);

    return 0;
}

int ff_side_data_set_prft(AVPacket *pkt, int64_t timestamp)
{
    AVProducerReferenceTime *prft;
    uint8_t *side_data;
    size_t side_data_size;

    side_data = av_packet_get_side_data(pkt, AV_PKT_DATA_PRFT, &side_data_size);
    if (!side_data) {
        side_data_size = sizeof(AVProducerReferenceTime);
        side_data = av_packet_new_side_data(pkt, AV_PKT_DATA_PRFT, side_data_size);
    }

    if (!side_data || side_data_size < sizeof(AVProducerReferenceTime))
        return AVERROR(ENOMEM);

    prft = (AVProducerReferenceTime *)side_data;
    prft->wallclock = timestamp;
    prft->flags = 0;

    return 0;
}

const AVPacketSideData *av_packet_side_data_get(const AVPacketSideData *sd, int nb_sd,
                                                enum AVPacketSideDataType type)
{
    for (int i = 0; i < nb_sd; i++)
        if (sd[i].type == type)
            return &sd[i];

    return NULL;
}

static AVPacketSideData *packet_side_data_add(AVPacketSideData **psd, int *pnb_sd,
                                              enum AVPacketSideDataType type,
                                              void *data, size_t size)
{
    AVPacketSideData *sd = *psd, *tmp;
    int nb_sd = *pnb_sd;
    KPPropertyRow registered=kp_property_lookup(sd,0);
    if(registered.serial){
        AVPacket view={0};int result;
        view.side_data=sd;view.side_data_elems=nb_sd;
        result=kp_packet_add_side_data_owned(&view,type,data,size,registered.owner,0,1);
        *psd=view.side_data;*pnb_sd=view.side_data_elems;
        if(result<0)return NULL;
        return (AVPacketSideData*)av_packet_side_data_get(*psd,*pnb_sd,type);
    }

    for (int i = 0; i < nb_sd; i++) {
        if (sd[i].type != type)
            continue;

        av_free(sd[i].data);
        sd[i].data = data;
        sd[i].size = size;
        return &sd[i];
    }

    if (nb_sd == INT_MAX)
        return NULL;

    tmp = av_realloc_array(sd, nb_sd + 1, sizeof(*tmp));
    if (!tmp)
        return NULL;

    *psd = sd = tmp;
    sd[nb_sd].type = type;
    sd[nb_sd].data = data;
    sd[nb_sd].size = size;
    *pnb_sd = nb_sd + 1;

    return &sd[nb_sd];
}

AVPacketSideData *av_packet_side_data_add(AVPacketSideData **psd, int *pnb_sd,
                                          enum AVPacketSideDataType type,
                                          void *data, size_t size, int flags)
{
    return packet_side_data_add(psd, pnb_sd, type, data, size);
}

AVPacketSideData *av_packet_side_data_new(AVPacketSideData **psd, int *pnb_sd,
                                          enum AVPacketSideDataType type,
                                          size_t size, int flags)
{
    AVPacketSideData *sd = NULL;
    uint8_t *data;

    if (size > SIZE_MAX - AV_INPUT_BUFFER_PADDING_SIZE)
        return NULL;

    data = av_malloc(size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!data)
        return NULL;
    memset(data + size, 0, AV_INPUT_BUFFER_PADDING_SIZE);

    sd = packet_side_data_add(psd, pnb_sd, type, data, size);
    if (!sd)
        av_freep(&data);

    return sd;
}

void av_packet_side_data_remove(AVPacketSideData *sd, int *pnb_sd,
                                enum AVPacketSideDataType type)
{
    int nb_sd = *pnb_sd;
    KPPropertyRow original=kp_property_lookup(sd,0);
    if(original.serial&&(nb_sd<0||(size_t)nb_sd>original.bytes/sizeof(*sd))){kp_packet_property_event(original.owner,9,(uintptr_t)sd,(size_t)nb_sd*sizeof(*sd));return;}

    for (int i = nb_sd - 1; i >= 0; i--) {
        if (sd[i].type != type)
            continue;
        uint8_t *backing=sd[i].data;
        kp_packet_skip_free(original.owner,&backing);
        sd[i] = sd[--nb_sd];
        break;
    }

    *pnb_sd = nb_sd;
}

void av_packet_side_data_free(AVPacketSideData **psd, int *pnb_sd)
{
    AVPacketSideData *sd = *psd;
    int nb_sd = *pnb_sd;

    KPPropertyRow original=kp_property_lookup(sd,0);
    if(original.serial&&(nb_sd<0||(size_t)nb_sd>original.bytes/sizeof(*sd))){kp_packet_property_event(original.owner,9,(uintptr_t)sd,(size_t)nb_sd*sizeof(*sd));return;}
    KPPropertyRow claim=kp_property_lookup(sd,1);
    uint32_t request=kp_packet_property_request(claim.owner,sd);
    for(int i=0;i<nb_sd;i++){uint8_t *backing=sd[i].data;kp_packet_skip_free(claim.owner,&backing);}
    av_freep(psd);*pnb_sd=0;kp_property_finish(claim.serial);
    if(kp_packet_property_size(request))kp_packet_property_event(claim.owner,6,(uintptr_t)sd,request);
}

static void *container_packet_alloc(void *opaque)
{
    return av_packet_alloc();
}

static void container_packet_reset(void *opaque, void *obj)
{
    av_packet_unref(obj);
}

static void container_packet_free(void *opaque, void *obj)
{
    AVPacket *pkt = obj;
    av_packet_free(&pkt);
}

static int container_packet_transfer(void *opaque, void *dst, void *src, unsigned flags)
{
    if (flags & AV_CONTAINER_FIFO_FLAG_REF)
        return av_packet_ref(dst, src);

    av_packet_move_ref(dst, src);
    return 0;
}

AVContainerFifo *av_container_fifo_alloc_avpacket(unsigned flags)
{
    return av_container_fifo_alloc(NULL, container_packet_alloc,
                                   container_packet_reset, container_packet_free,
                                   container_packet_transfer, 0);
}

/* Only explicit test/backend-verification callers select a destructor route.
 * Ordinary playback never arms it. The identity is the original exact array. */
int kp_packet_properties_registry_cleanup_v1(AVPacket *pkt,uint32_t mode)
{
    KPPropertyRow r;
    if(!pkt||mode<1||mode>2)return AVERROR(EINVAL);r=kp_property_lookup(pkt->side_data,0);
    if(!r.serial||kp_packet_property_request(r.owner,pkt->side_data)!=r.bytes)return AVERROR(EINVAL);
    ff_mutex_lock(&kp_property_registry.mutex);
    for(int i=0;i<KP_PROPERTY_ROWS;i++)if(kp_property_registry.rows[i].serial==r.serial&&kp_property_registry.rows[i].phase==2)kp_property_registry.rows[i].cleanup_mode=mode;
    ff_mutex_unlock(&kp_property_registry.mutex);return 0;
}

/* Exact registered Packet properties may originate a Frame skip descriptor even
 * when last_pkt_props has no encoded buffer. No Frame payload authority follows. */
#include "libavutil/frame.h"
AVFrameSideData *kp_frame_property_new_v1(AVFrame*,enum AVFrameSideDataType,size_t,const KPBufferPoolOwnerV1*);
int kp_packet_properties_frame_owner_v1(const AVPacket *pkt,KPBufferPoolOwnerV1 *out)
{KPPropertyRow row;uint32_t request;if(!pkt||!out||out->size!=sizeof(*out)||out->version!=1)return AVERROR(EINVAL);out->capability=(KPBufferPoolCapabilityV1){0};row=kp_property_lookup(pkt->side_data,0);if(!row.serial)return 0;request=kp_packet_property_request(row.owner,pkt->side_data);if(!kp_packet_property_size(request)||request!=row.bytes||pkt->side_data_elems<0||pkt->side_data_elems>AV_PKT_DATA_NB||(size_t)pkt->side_data_elems>request/sizeof(AVPacketSideData)){kp_packet_property_event(row.owner,9,(uintptr_t)pkt->side_data,0);return AVERROR(EINVAL);}out->capability=row.owner;return 1;}
AVFrameSideData *kp_packet_properties_frame_new_v1(AVFrame *frame,const AVPacket *pkt,size_t size,const uint8_t *data)
{KPBufferPoolOwnerV1 input={sizeof(input),1,{0}};uint32_t request;int selected=kp_packet_properties_frame_owner_v1(pkt,&input);if(selected<0)return NULL;request=selected?kp_packet_skip_request(input.capability,data):UINT32_MAX;if(selected&&size<=10&&request>=64&&request<=74&&size+64<=request)return kp_frame_property_new_v1(frame,AV_FRAME_DATA_SKIP_SAMPLES,size,&input);return av_frame_new_side_data(frame,AV_FRAME_DATA_SKIP_SAMPLES,size);}

int kp_frame_array_control_v1(AVFrame*,const KPBufferPoolOwnerV1*);
int kp_packet_properties_frame_array_control_v1(AVFrame *frame,const AVPacket *packet)
{KPBufferPoolOwnerV1 owner={sizeof(owner),1,{0}};int result=kp_packet_properties_frame_owner_v1(packet,&owner);size_t bytes=0;const uint8_t *data;uint32_t request;if(result<=0)return AVERROR(EINVAL);data=av_packet_get_side_data(packet,AV_PKT_DATA_SKIP_SAMPLES,&bytes);request=kp_packet_skip_request(owner.capability,data);if(!data||bytes>10||request<64||request>74||bytes+64>request)return AVERROR(EINVAL);return kp_frame_array_control_v1(frame,&owner);}

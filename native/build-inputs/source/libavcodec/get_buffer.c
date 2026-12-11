/*
 * The default get_buffer2() implementation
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

#include <stdint.h>

#include "libavutil/avassert.h"
#include "libavutil/avutil.h"
#include "libavutil/buffer.h"
#include "libavutil/kp_wavpack_pcm.h"
#include "libavutil/kp_flac_framepool.h"
#include "libavutil/kp_flac_pcm.h"
#include "libavutil/kp_mov_pcm.h"
#include "libavutil/kp_mov_framepool.h"
#include "libavutil/kp_pool.h"
#include "libavutil/frame.h"
#include "libavutil/hwcontext.h"
#include "libavutil/imgutils.h"
#include "libavutil/mem.h"
#include "libavutil/samplefmt.h"
#include "libavutil/version.h"

#include "avcodec.h"
#include "internal.h"
#include "kp_owned_internal.h"
#include "libavutil/refstruct.h"


/* Selected libopus only. The copied capability outlives AVCodecContext and
 * FramePool. AVBufferPool releases all entries before freeing its opaque. */
typedef struct KPOpusPoolOwnerV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t bytes;
} KPOpusPoolOwnerV1;
typedef char kp_opus_pool_owner_size_v1[(sizeof(KPOpusPoolOwnerV1)==48)?1:-1];
int kp_libopus_pool_sizes_v1(uint32_t out[4])
{
    if (!out || out[0]!=16 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(KPOpusPoolOwnerV1); out[3]=5760*8*4;
    return 0;
}
static uint32_t kp_opus_pool_event(KPOpusPoolOwnerV1 p, uint32_t site,
                                  uint32_t action, uintptr_t ptr, size_t bytes)
{
    return p.capability.event(p.capability.ledger,p.capability.generation,
                             p.capability.nonce,p.parent,site,action,ptr,bytes);
}
static void kp_opus_pool_data_free(void *opaque, uint8_t *data)
{
    KPOpusPoolOwnerV1 saved=*(KPOpusPoolOwnerV1*)opaque;
    uintptr_t original=(uintptr_t)data;
    av_free(data);
    kp_opus_pool_event(saved,7,6,original,saved.bytes);
}
static AVBufferRef *kp_opus_pool_data_alloc(void *opaque, size_t bytes)
{
    KPOpusPoolOwnerV1 saved=*(KPOpusPoolOwnerV1*)opaque;
    uint8_t *data;
    AVBufferRef *ref;
    if (kp_opus_pool_event(saved,7,2,0,bytes)) return NULL;
    data=av_malloc(bytes);
    if (!data) { kp_opus_pool_event(saved,7,4,0,bytes); return NULL; }
    if (kp_opus_pool_event(saved,7,3,(uintptr_t)data,bytes)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);
        kp_opus_pool_event(saved,7,5,original,bytes);
        return NULL;
    }
    if (!CONFIG_MEMORY_POISONING) memset(data,0,bytes);
    {
        KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,
            saved.capability.generation,saved.capability.nonce,saved.parent}};
        ref=kp_av_buffer_create_owned_v1(data,bytes,kp_opus_pool_data_free,opaque,0,&input);
    }
    if (!ref) kp_opus_pool_data_free(opaque,data);
    return ref;
}
static void kp_opus_pool_owner_free(void *opaque)
{
    KPOpusPoolOwnerV1 saved=*(KPOpusPoolOwnerV1*)opaque;
    uintptr_t original=(uintptr_t)opaque;
    av_free(opaque);
    kp_opus_pool_event(saved,6,6,original,sizeof(KPOpusPoolOwnerV1));
}
static AVBufferPool *kp_opus_pool_init(AVCodecContext *ctx, AVFrame *frame,
                                      size_t bytes, KPCodecPayloadV1 capability)
{
    KPOpusPoolOwnerV1 saved={capability,(uintptr_t)ctx,bytes},*owner;
    AVBufferPool *pool;
    if (frame->format!=AV_SAMPLE_FMT_FLT || frame->nb_samples!=5760 ||
        frame->ch_layout.nb_channels<1 || frame->ch_layout.nb_channels>8) {
        kp_opus_pool_event(saved,6,8,0,sizeof(*owner)); return NULL;
    }
    /* For owner reserve only, ptr conveys the authenticated data request shape. */
    if (kp_opus_pool_event(saved,6,2,bytes,sizeof(*owner))) return NULL;
    owner=av_malloc(sizeof(*owner));
    if (!owner) { kp_opus_pool_event(saved,6,4,0,sizeof(*owner)); return NULL; }
    *owner=saved;
    if (kp_opus_pool_event(saved,6,3,(uintptr_t)owner,sizeof(*owner))) {
        uintptr_t original=(uintptr_t)owner;
        av_free(owner);kp_opus_pool_event(saved,6,5,original,sizeof(*owner));
        return NULL;
    }
    {
        KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,
            saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
        pool=kp_av_buffer_pool_init2_owned_v1(bytes,owner,kp_opus_pool_data_alloc,kp_opus_pool_owner_free,&input);
    }
    if (!pool) kp_opus_pool_owner_free(owner);
    return pool;
}

/* Selected WavPack PCM data and independently serial-owned pool/Buffer/Ref controls.
 * Each data allocation has an immutable footer outside its logical AVBuffer size. */
typedef struct KPWvPcmPoolV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t logical;
    uint32_t serial;
} KPWvPcmPoolV1;
typedef struct KPWvPcmDataV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t bytes;
    uint32_t serial, pool_serial;
} KPWvPcmDataV1;
int kp_wavpack_pcm_sizes_v1(uint32_t *out)
{
    if (!out || out[0]!=48 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPWvPcmPoolV1)==56,"WavPack PCM pool metadata");
    _Static_assert(sizeof(KPWvPcmDataV1)==56,"WavPack PCM immutable footer");
    out[2]=sizeof(KPWvPcmPoolV1);out[3]=sizeof(KPWvPcmDataV1);
    out[4]=FFALIGN(150000,32)*4;out[5]=out[4]+sizeof(KPWvPcmDataV1);
    out[6]=3;out[7]=36;out[8]=36*out[5]+3*sizeof(KPWvPcmPoolV1);
    out[9]=24;out[10]=150000;out[11]=18;
    return 0;
}
static uint32_t kp_wv_pcm_event(KPWvPcmPoolV1 p,unsigned site,uint32_t a,uintptr_t ptr,size_t bytes)
{return p.capability.event(p.capability.ledger,p.capability.generation,p.capability.nonce,p.parent,site,a,ptr,bytes);}
static void kp_wv_pcm_data_free(void *opaque,uint8_t *data)
{
    KPWvPcmDataV1 saved=*(KPWvPcmDataV1*)opaque;
    uintptr_t original=(uintptr_t)data;
    av_free(data);
    saved.capability.event(saved.capability.ledger,saved.capability.generation,saved.capability.nonce,
                           saved.parent,65,saved.serial|6,original,saved.bytes);
}
static AVBufferRef *kp_wv_pcm_data_alloc(void *opaque,size_t logical)
{
    KPWvPcmPoolV1 saved=*(KPWvPcmPoolV1*)opaque;
    size_t bytes=logical+sizeof(KPWvPcmDataV1);
    uint32_t key=kp_wv_pcm_event(saved,65,saved.serial|2,(uintptr_t)opaque,bytes);
    KPWvPcmDataV1 *footer;
    uint8_t *data;
    AVBufferRef *ref;
    if (!key || (key&255U)) return NULL;
    data=av_malloc(bytes);
    if (!data) {kp_wv_pcm_event(saved,65,key|4,0,bytes);return NULL;}
    footer=(KPWvPcmDataV1*)(data+logical);
    *footer=(KPWvPcmDataV1){saved.capability,saved.parent,bytes,key,saved.serial};
    if (kp_wv_pcm_event(saved,65,key|3,(uintptr_t)data,bytes)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_wv_pcm_event(saved,65,key|5,original,bytes);return NULL;
    }
    if (!CONFIG_MEMORY_POISONING) memset(data,0,logical);
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      ref=kp_wv_control_buffer_create_v1(data,logical,kp_wv_pcm_data_free,footer,0,&input,key); }
    if (!ref) kp_wv_pcm_data_free(footer,data);
    return ref;
}
static void kp_wv_pcm_owner_free(void *opaque)
{
    KPWvPcmPoolV1 saved=*(KPWvPcmPoolV1*)opaque;
    uintptr_t original=(uintptr_t)opaque;
    av_free(opaque);
    kp_wv_pcm_event(saved,64,saved.serial|6,original,sizeof(saved));
}
static AVBufferPool *kp_wv_pcm_init(AVCodecContext *ctx,AVFrame *frame,size_t logical,KPCodecPayloadV1 capability)
{
    KPWvPcmPoolV1 saved={capability,(uintptr_t)ctx,logical,0},*owner;
    AVBufferPool *pool;
    uint32_t key;
    if (frame->nb_samples<1 || frame->nb_samples>150000 || frame->ch_layout.nb_channels<1 ||
        frame->ch_layout.nb_channels>18 || (frame->format!=AV_SAMPLE_FMT_S16P &&
        frame->format!=AV_SAMPLE_FMT_S32P && frame->format!=AV_SAMPLE_FMT_FLTP)) return NULL;
    key=kp_wv_pcm_event(saved,64,2,logical,sizeof(saved));
    if (!key || (key&255U)) return NULL;
    saved.serial=key;
    owner=av_malloc(sizeof(*owner));
    if (!owner) {kp_wv_pcm_event(saved,64,key|4,0,sizeof(saved));return NULL;}
    *owner=saved;
    if (kp_wv_pcm_event(saved,64,key|3,(uintptr_t)owner,sizeof(saved))) {
        uintptr_t original=(uintptr_t)owner;
        av_free(owner);kp_wv_pcm_event(saved,64,key|5,original,sizeof(saved));return NULL;
    }
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      pool=kp_wv_control_pool_init_v1(logical,owner,kp_wv_pcm_data_alloc,kp_wv_pcm_owner_free,&input,key); }
    if (!pool) kp_wv_pcm_owner_free(owner);
    return pool;
}

/* Selected FLAC PCM data and independently serial-owned pool/Buffer/Ref controls.
 * Each data allocation has an immutable footer outside its logical AVBuffer size. */
typedef struct KPFlacPcmPoolV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t logical;
    uint32_t serial;
} KPFlacPcmPoolV1;
typedef struct KPFlacPcmDataV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t bytes;
    uint32_t serial, pool_serial;
} KPFlacPcmDataV1;
int kp_flac_pcm_sizes_v1(uint32_t *out)
{
    if (!out || out[0]!=48 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPFlacPcmPoolV1)==56,"FLAC PCM pool metadata");
    _Static_assert(sizeof(KPFlacPcmDataV1)==56,"FLAC PCM immutable footer");
    out[2]=sizeof(KPFlacPcmPoolV1);out[3]=sizeof(KPFlacPcmDataV1);
    out[4]=65536*8*4;out[5]=out[4]+sizeof(KPFlacPcmDataV1);
    out[6]=3;out[7]=16;out[8]=2*out[4]+16*sizeof(KPFlacPcmDataV1)+3*sizeof(KPFlacPcmPoolV1);
    out[9]=24;out[10]=65536;out[11]=8;
    return 0;
}
static uint32_t kp_flac_pcm_event(KPFlacPcmPoolV1 p,unsigned site,uint32_t a,uintptr_t ptr,size_t bytes)
{return p.capability.event(p.capability.ledger,p.capability.generation,p.capability.nonce,p.parent,site,a,ptr,bytes);}
static void kp_flac_pcm_data_free(void *opaque,uint8_t *data)
{
    KPFlacPcmDataV1 saved=*(KPFlacPcmDataV1*)opaque;
    uintptr_t original=(uintptr_t)data;
    av_free(data);
    saved.capability.event(saved.capability.ledger,saved.capability.generation,saved.capability.nonce,
                           saved.parent,75,saved.serial|6,original,saved.bytes);
}
static AVBufferRef *kp_flac_pcm_data_alloc(void *opaque,size_t logical)
{
    KPFlacPcmPoolV1 saved=*(KPFlacPcmPoolV1*)opaque;
    size_t bytes=logical+sizeof(KPFlacPcmDataV1);
    uint32_t key=kp_flac_pcm_event(saved,75,saved.serial|2,(uintptr_t)opaque,bytes);
    KPFlacPcmDataV1 *footer;
    uint8_t *data;
    AVBufferRef *ref;
    if (!key || (key&255U)) return NULL;
    data=av_malloc(bytes);
    if (!data) {kp_flac_pcm_event(saved,75,key|4,0,bytes);return NULL;}
    footer=(KPFlacPcmDataV1*)(data+logical);
    *footer=(KPFlacPcmDataV1){saved.capability,saved.parent,bytes,key,saved.serial};
    if (kp_flac_pcm_event(saved,75,key|3,(uintptr_t)data,bytes)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_flac_pcm_event(saved,75,key|5,original,bytes);return NULL;
    }
    if (!CONFIG_MEMORY_POISONING) memset(data,0,logical);
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      ref=kp_flac_control_buffer_create_v1(data,logical,kp_flac_pcm_data_free,footer,0,&input,key); }
    if (!ref) kp_flac_pcm_data_free(footer,data);
    return ref;
}
static void kp_flac_pcm_owner_free(void *opaque)
{
    KPFlacPcmPoolV1 saved=*(KPFlacPcmPoolV1*)opaque;
    uintptr_t original=(uintptr_t)opaque;
    av_free(opaque);
    kp_flac_pcm_event(saved,74,saved.serial|6,original,sizeof(saved));
}
static AVBufferPool *kp_flac_pcm_init(AVCodecContext *ctx,AVFrame *frame,size_t logical,KPCodecPayloadV1 capability)
{
    KPFlacPcmPoolV1 saved={capability,(uintptr_t)ctx,logical,0},*owner;
    AVBufferPool *pool;
    uint32_t key;
    if(!logical||logical>65536*8*4||logical%64)return NULL;
    key=kp_flac_pcm_event(saved,74,2,logical,sizeof(saved));
    if (!key || (key&255U)) return NULL;
    saved.serial=key;
    owner=av_malloc(sizeof(*owner));
    if (!owner) {kp_flac_pcm_event(saved,74,key|4,0,sizeof(saved));return NULL;}
    *owner=saved;
    if (kp_flac_pcm_event(saved,74,key|3,(uintptr_t)owner,sizeof(saved))) {
        uintptr_t original=(uintptr_t)owner;
        av_free(owner);kp_flac_pcm_event(saved,74,key|5,original,sizeof(saved));return NULL;
    }
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      pool=kp_flac_control_pool_init_v1(logical,owner,kp_flac_pcm_data_alloc,kp_flac_pcm_owner_free,&input,key); }
    if (!pool) kp_flac_pcm_owner_free(owner);
    return pool;
}

/* Selected MOV PCM data and independently serial-owned pool/Buffer/Ref controls.
 * Each data allocation has an immutable footer outside its logical AVBuffer size. */
typedef struct KPMovPcmPoolV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t logical;
    uint32_t serial;
} KPMovPcmPoolV1;
typedef struct KPMovPcmDataV1 {
    KPCodecPayloadV1 capability;
    uintptr_t parent;
    size_t bytes;
    uint32_t serial, pool_serial;
} KPMovPcmDataV1;
int kp_mov_pcm_sizes_v1(uint32_t *out)
{
    if (!out || out[0]!=48 || out[1]!=1) return AVERROR(EINVAL);
    _Static_assert(sizeof(KPMovPcmPoolV1)==56,"MOV PCM pool metadata");
    _Static_assert(sizeof(KPMovPcmDataV1)==56,"MOV PCM immutable footer");
    out[2]=sizeof(KPMovPcmPoolV1);out[3]=sizeof(KPMovPcmDataV1);
    out[4]=65536*8*4;out[5]=out[4]+sizeof(KPMovPcmDataV1);
    out[6]=3;out[7]=16;out[8]=2*out[4]+16*sizeof(KPMovPcmDataV1)+3*sizeof(KPMovPcmPoolV1);
    out[9]=24;out[10]=65536;out[11]=8;
    return 0;
}
static uint32_t kp_mov_pcm_event(KPMovPcmPoolV1 p,unsigned site,uint32_t a,uintptr_t ptr,size_t bytes)
{return p.capability.event(p.capability.ledger,p.capability.generation,p.capability.nonce,p.parent,site,a,ptr,bytes);}
static void kp_mov_pcm_data_free(void *opaque,uint8_t *data)
{
    KPMovPcmDataV1 saved=*(KPMovPcmDataV1*)opaque;
    uintptr_t original=(uintptr_t)data;
    av_free(data);
    saved.capability.event(saved.capability.ledger,saved.capability.generation,saved.capability.nonce,
                           saved.parent,82,saved.serial|6,original,saved.bytes);
}
static AVBufferRef *kp_mov_pcm_data_alloc(void *opaque,size_t logical)
{
    KPMovPcmPoolV1 saved=*(KPMovPcmPoolV1*)opaque;
    size_t bytes=logical+sizeof(KPMovPcmDataV1);
    uint32_t key=kp_mov_pcm_event(saved,82,saved.serial|2,(uintptr_t)opaque,bytes);
    KPMovPcmDataV1 *footer;
    uint8_t *data;
    AVBufferRef *ref;
    if (!key || (key&255U)) return NULL;
    data=av_malloc(bytes);
    if (!data) {kp_mov_pcm_event(saved,82,key|4,0,bytes);return NULL;}
    footer=(KPMovPcmDataV1*)(data+logical);
    *footer=(KPMovPcmDataV1){saved.capability,saved.parent,bytes,key,saved.serial};
    if (kp_mov_pcm_event(saved,82,key|3,(uintptr_t)data,bytes)) {
        uintptr_t original=(uintptr_t)data;
        av_free(data);kp_mov_pcm_event(saved,82,key|5,original,bytes);return NULL;
    }
    if (!CONFIG_MEMORY_POISONING) memset(data,0,logical);
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      ref=kp_mov_control_buffer_create_v1(data,logical,kp_mov_pcm_data_free,footer,0,&input,key); }
    if (!ref) kp_mov_pcm_data_free(footer,data);
    return ref;
}
static void kp_mov_pcm_owner_free(void *opaque)
{
    KPMovPcmPoolV1 saved=*(KPMovPcmPoolV1*)opaque;
    uintptr_t original=(uintptr_t)opaque;
    av_free(opaque);
    kp_mov_pcm_event(saved,81,saved.serial|6,original,sizeof(saved));
}
static AVBufferPool *kp_mov_pcm_init(AVCodecContext *ctx,AVFrame *frame,size_t logical,KPCodecPayloadV1 capability)
{
    KPMovPcmPoolV1 saved={capability,(uintptr_t)ctx,logical,0},*owner;
    AVBufferPool *pool;
    uint32_t key;
    if(!logical||logical>65536*8*4||logical%64)return NULL;
    key=kp_mov_pcm_event(saved,81,2,logical,sizeof(saved));
    if (!key || (key&255U)) return NULL;
    saved.serial=key;
    owner=av_malloc(sizeof(*owner));
    if (!owner) {kp_mov_pcm_event(saved,81,key|4,0,sizeof(saved));return NULL;}
    *owner=saved;
    if (kp_mov_pcm_event(saved,81,key|3,(uintptr_t)owner,sizeof(saved))) {
        uintptr_t original=(uintptr_t)owner;
        av_free(owner);kp_mov_pcm_event(saved,81,key|5,original,sizeof(saved));return NULL;
    }
    { KPBufferPoolOwnerV1 input={sizeof(input),1,{saved.capability.event,saved.capability.ledger,saved.capability.generation,saved.capability.nonce,saved.parent}};
      pool=kp_mov_control_pool_init_v1(logical,owner,kp_mov_pcm_data_alloc,kp_mov_pcm_owner_free,&input,key); }
    if (!pool) kp_mov_pcm_owner_free(owner);
    return pool;
}

typedef struct FramePool {
    /**
     * Pools for each data plane. For audio all the planes have the same size,
     * so only pools[0] is used.
     */
    AVBufferPool *pools[4];

    /*
     * Pool parameters
     */
    int format;
    int width, height;
    int stride_align[AV_NUM_DATA_POINTERS];
    int linesize[4];
    int planes;
    int channels;
    int samples;
} FramePool;
typedef char kp_frame_pool_v1[(sizeof(FramePool)==104)?1:-1];
uint32_t kp_libopus_frame_pool_size_v1(void){return sizeof(FramePool);}
void *kp_libopus_frame_pool_ref_v1(AVCodecContext *ctx){
    if (!ctx || ctx->codec_id!=AV_CODEC_ID_OPUS || !ctx->codec || strcmp(ctx->codec->name,"libopus") || !ctx->internal || !ctx->internal->pool || !ff_decode_owned_snapshot(ctx->internal).event) return NULL;
    return av_refstruct_ref(ctx->internal->pool);
}


/* Verification retains the original refstruct, without new product callers. */
void *kp_wavpack_frame_pool_ref_v1(AVCodecContext *ctx)
{
    if(!ctx||ctx->codec_id!=AV_CODEC_ID_WAVPACK||!ctx->internal||!ctx->internal->pool||!ff_decode_owned_snapshot(ctx->internal).event)return NULL;
    return av_refstruct_ref(ctx->internal->pool);
}

/* Verification retains the actual production refstruct; no extra product caller. */
void *kp_flac_frame_pool_ref_v1(AVCodecContext *ctx)
{
    if(!ctx||ctx->codec_id!=AV_CODEC_ID_FLAC||!ctx->internal||!ctx->internal->pool||!ff_decode_owned_snapshot(ctx->internal).event)return NULL;
    return av_refstruct_ref(ctx->internal->pool);
}

void *kp_mov_frame_pool_ref_v1(AVCodecContext *ctx)
{
    if(!ctx||(ctx->codec_id!=AV_CODEC_ID_AAC && ctx->codec_id!=AV_CODEC_ID_ALAC)||!ctx->internal||!ctx->internal->pool||!ff_decode_owned_snapshot(ctx->internal).event)return NULL;
    return av_refstruct_ref(ctx->internal->pool);
}

static void frame_pool_free(AVRefStructOpaque unused, void *obj)
{
    FramePool *pool = obj;
    int i;

    for (i = 0; i < FF_ARRAY_ELEMS(pool->pools); i++)
        av_buffer_pool_uninit(&pool->pools[i]);
}

static int update_frame_pool(AVCodecContext *avctx, AVFrame *frame)
{
    FramePool *pool = avctx->internal->pool;
    int i, ret;

    {
        KPCodecPayloadV1 capability=ff_decode_owned_snapshot(avctx->internal);
        if (capability.event && avctx->codec_id==AV_CODEC_ID_OPUS && avctx->codec && !strcmp(avctx->codec->name,"libopus") &&
            (frame->format!=AV_SAMPLE_FMT_FLT || frame->nb_samples!=5760 || frame->ch_layout.nb_channels<1 || frame->ch_layout.nb_channels>8)) {
            KPOpusPoolOwnerV1 saved={capability,(uintptr_t)avctx,0};
            kp_opus_pool_event(saved,6,8,0,sizeof(saved));return AVERROR(ENOMEM);
        }
    }
    if (pool && pool->format == frame->format) {
        if (avctx->codec_type == AVMEDIA_TYPE_VIDEO &&
            pool->width == frame->width && pool->height == frame->height)
            return 0;
        if (avctx->codec_type == AVMEDIA_TYPE_AUDIO &&
            pool->channels == frame->ch_layout.nb_channels &&
            frame->nb_samples == pool->samples)
            return 0;
    }

    {
        KPCodecPayloadV1 capability=ff_decode_owned_snapshot(avctx->internal);
        if (capability.event && avctx->codec_id==AV_CODEC_ID_OPUS && avctx->codec && !strcmp(avctx->codec->name,"libopus")) {
            KPBufferPoolOwnerV1 owner={sizeof(owner),1,{capability.event,capability.ledger,
                capability.generation,capability.nonce,(uintptr_t)avctx}};
            if (frame->format!=AV_SAMPLE_FMT_FLT || frame->nb_samples!=5760 ||
                frame->ch_layout.nb_channels<1 || frame->ch_layout.nb_channels>8) {
                KPOpusPoolOwnerV1 saved={capability,(uintptr_t)avctx,0};
                kp_opus_pool_event(saved,6,8,0,sizeof(saved));return AVERROR(ENOMEM);
            }
            pool=kp_av_refstruct_alloc_owned_v1(sizeof(*pool),0,(AVRefStructOpaque){.nc=NULL},frame_pool_free,&owner);
        } else if(capability.event && avctx->codec_id==AV_CODEC_ID_WAVPACK) {
            KPBufferPoolOwnerV1 owner={sizeof(owner),1,{capability.event,capability.ledger,capability.generation,capability.nonce,(uintptr_t)avctx}};
            if(frame->nb_samples<1||frame->nb_samples>150000||frame->ch_layout.nb_channels<1||frame->ch_layout.nb_channels>18||
               (frame->format!=AV_SAMPLE_FMT_S16P&&frame->format!=AV_SAMPLE_FMT_S32P&&frame->format!=AV_SAMPLE_FMT_FLTP))return AVERROR(ENOMEM);
            pool=kp_wv_frame_pool_alloc_v1(sizeof(*pool),0,(AVRefStructOpaque){.nc=NULL},frame_pool_free,&owner);
        } else if(capability.event && avctx->codec_id==AV_CODEC_ID_FLAC) {
            KPBufferPoolOwnerV1 owner={sizeof(owner),1,{capability.event,capability.ledger,capability.generation,capability.nonce,(uintptr_t)avctx}};
            /* Preserve original FLAC format/shape admission and generic PCM children. */
            pool=kp_flac_frame_pool_alloc_v1(sizeof(*pool),0,(AVRefStructOpaque){.nc=NULL},frame_pool_free,&owner);
        } else if(capability.event && (avctx->codec_id==AV_CODEC_ID_AAC || avctx->codec_id==AV_CODEC_ID_ALAC)) {
            KPBufferPoolOwnerV1 owner={sizeof(owner),1,{capability.event,capability.ledger,capability.generation,capability.nonce,(uintptr_t)avctx}};
            pool=kp_mov_frame_pool_alloc_v1(sizeof(*pool),0,(AVRefStructOpaque){.nc=NULL},frame_pool_free,&owner);
        } else
            pool=av_refstruct_alloc_ext(sizeof(*pool),0,NULL,frame_pool_free);
    }
    if (!pool)
        return AVERROR(ENOMEM);

    switch (avctx->codec_type) {
    case AVMEDIA_TYPE_VIDEO: {
        int linesize[4];
        int w = frame->width;
        int h = frame->height;
        int unaligned;
        ptrdiff_t linesize1[4];
        size_t size[4];

        avcodec_align_dimensions2(avctx, &w, &h, pool->stride_align);

        do {
            // NOTE: do not align linesizes individually, this breaks e.g. assumptions
            // that linesize[0] == 2*linesize[1] in the MPEG-encoder for 4:2:2
            ret = av_image_fill_linesizes(linesize, avctx->pix_fmt, w);
            if (ret < 0)
                goto fail;
            // increase alignment of w for next try (rhs gives the lowest bit set in w)
            w += w & ~(w - 1);

            unaligned = 0;
            for (i = 0; i < 4; i++)
                unaligned |= linesize[i] % pool->stride_align[i];
        } while (unaligned);

        for (i = 0; i < 4; i++)
            linesize1[i] = linesize[i];
        ret = av_image_fill_plane_sizes(size, avctx->pix_fmt, h, linesize1);
        if (ret < 0)
            goto fail;

        for (i = 0; i < 4; i++) {
            pool->linesize[i] = linesize[i];
            if (size[i]) {
                if (size[i] > INT_MAX - (16 + STRIDE_ALIGN - 1)) {
                    ret = AVERROR(EINVAL);
                    goto fail;
                }
                pool->pools[i] = av_buffer_pool_init(size[i] + 16 + STRIDE_ALIGN - 1,
                                                     CONFIG_MEMORY_POISONING ?
                                                        NULL :
                                                        av_buffer_allocz);
                if (!pool->pools[i]) {
                    ret = AVERROR(ENOMEM);
                    goto fail;
                }
            }
        }
        pool->format = frame->format;
        pool->width  = frame->width;
        pool->height = frame->height;

        break;
        }
    case AVMEDIA_TYPE_AUDIO: {
        ret = av_samples_get_buffer_size(&pool->linesize[0],
                                         frame->ch_layout.nb_channels,
                                         frame->nb_samples, frame->format, 0);
        if (ret < 0)
            goto fail;

        {
            KPCodecPayloadV1 capability=ff_decode_owned_snapshot(avctx->internal);
            if (capability.event && avctx->codec_id==AV_CODEC_ID_OPUS &&
                avctx->codec && !strcmp(avctx->codec->name,"libopus"))
                pool->pools[0]=kp_opus_pool_init(avctx,frame,pool->linesize[0],capability);
            else if (capability.event && avctx->codec_id==AV_CODEC_ID_WAVPACK)
                pool->pools[0]=kp_wv_pcm_init(avctx,frame,pool->linesize[0],capability);
            else if (capability.event && (avctx->codec_id==AV_CODEC_ID_AAC || avctx->codec_id==AV_CODEC_ID_ALAC))
                pool->pools[0]=kp_mov_pcm_init(avctx,frame,pool->linesize[0],capability);
            else if (capability.event && avctx->codec_id==AV_CODEC_ID_FLAC)
                pool->pools[0]=kp_flac_pcm_init(avctx,frame,pool->linesize[0],capability);
            else
                pool->pools[0]=av_buffer_pool_init(pool->linesize[0],
                    CONFIG_MEMORY_POISONING ? NULL : av_buffer_allocz);
        }
        if (!pool->pools[0]) {
            ret = AVERROR(ENOMEM);
            goto fail;
        }

        pool->format     = frame->format;
        pool->channels   = frame->ch_layout.nb_channels;
        pool->samples = frame->nb_samples;
        pool->planes     = av_sample_fmt_is_planar(pool->format) ? pool->channels : 1;
        break;
        }
    default: av_assert0(0);
    }

    av_refstruct_unref(&avctx->internal->pool);
    avctx->internal->pool = pool;

    return 0;
fail:
    av_refstruct_unref(&pool);
    return ret;
}

static int audio_get_buffer(AVCodecContext *avctx, AVFrame *frame)
{
    FramePool *pool = avctx->internal->pool;
    int planes = pool->planes;
    int i;

    frame->linesize[0] = pool->linesize[0];

    if (planes > AV_NUM_DATA_POINTERS) {
        KPCodecPayloadV1 capability=ff_decode_owned_snapshot(avctx->internal);
        frame->nb_extended_buf = planes - AV_NUM_DATA_POINTERS;
        if(capability.event && avctx->codec_id==AV_CODEC_ID_WAVPACK){
            KPBufferPoolOwnerV1 owner={sizeof(owner),1,{capability.event,capability.ledger,capability.generation,capability.nonce,(uintptr_t)avctx}};
            frame->extended_data=kp_wv_array_alloc_v1(planes*sizeof(*frame->extended_data),71,&owner);
            /* Keep genuine first-allocation failure primary over any later work. */
            frame->extended_buf=frame->extended_data?kp_wv_array_alloc_v1(frame->nb_extended_buf*sizeof(*frame->extended_buf),72,&owner):NULL;
        }else{
            frame->extended_data = av_calloc(planes, sizeof(*frame->extended_data));
            frame->extended_buf = av_calloc(frame->nb_extended_buf,sizeof(*frame->extended_buf));
        }
        if (!frame->extended_data || !frame->extended_buf) {
            frame->nb_extended_buf=0;
            av_frame_unref(frame);
            return AVERROR(ENOMEM);
        }
    } else {
        frame->extended_data = frame->data;
        av_assert0(frame->nb_extended_buf == 0);
    }

    for (i = 0; i < FFMIN(planes, AV_NUM_DATA_POINTERS); i++) {
        frame->buf[i] = av_buffer_pool_get(pool->pools[0]);
        if (!frame->buf[i])
            goto fail;
        frame->extended_data[i] = frame->data[i] = frame->buf[i]->data;
    }
    for (i = 0; i < frame->nb_extended_buf; i++) {
        frame->extended_buf[i] = av_buffer_pool_get(pool->pools[0]);
        if (!frame->extended_buf[i])
            goto fail;
        frame->extended_data[i + AV_NUM_DATA_POINTERS] = frame->extended_buf[i]->data;
    }

    if (avctx->debug & FF_DEBUG_BUFFERS)
        av_log(avctx, AV_LOG_DEBUG, "default_get_buffer called on frame %p", frame);

    return 0;
fail:
    av_frame_unref(frame);
    return AVERROR(ENOMEM);
}

static int video_get_buffer(AVCodecContext *s, AVFrame *pic)
{
    FramePool *pool = s->internal->pool;
    int i;

    if (pic->data[0] || pic->data[1] || pic->data[2] || pic->data[3]) {
        av_log(s, AV_LOG_ERROR, "pic->data[*]!=NULL in avcodec_default_get_buffer\n");
        return -1;
    }

    memset(pic->data, 0, sizeof(pic->data));
    pic->extended_data = pic->data;

    for (i = 0; i < 4 && pool->pools[i]; i++) {
        pic->linesize[i] = pool->linesize[i];

        pic->buf[i] = av_buffer_pool_get(pool->pools[i]);
        if (!pic->buf[i])
            goto fail;

        pic->data[i] = pic->buf[i]->data;
    }
    for (; i < AV_NUM_DATA_POINTERS; i++) {
        pic->data[i] = NULL;
        pic->linesize[i] = 0;
    }

    if (s->debug & FF_DEBUG_BUFFERS)
        av_log(s, AV_LOG_DEBUG, "default_get_buffer called on pic %p\n", pic);

    return 0;
fail:
    av_frame_unref(pic);
    return AVERROR(ENOMEM);
}

int avcodec_default_get_buffer2(AVCodecContext *avctx, AVFrame *frame, int flags)
{
    int ret;

    if (avctx->hw_frames_ctx) {
        ret = av_hwframe_get_buffer(avctx->hw_frames_ctx, frame, 0);
        if (ret == AVERROR(ENOMEM)) {
            AVHWFramesContext *frames_ctx =
                (AVHWFramesContext*)avctx->hw_frames_ctx->data;
            if (frames_ctx->initial_pool_size > 0 &&
                !avctx->internal->warned_on_failed_allocation_from_fixed_pool) {
                av_log(avctx, AV_LOG_WARNING, "Failed to allocate a %s/%s "
                       "frame from a fixed pool of hardware frames.\n",
                       av_get_pix_fmt_name(frames_ctx->format),
                       av_get_pix_fmt_name(frames_ctx->sw_format));
                av_log(avctx, AV_LOG_WARNING, "Consider setting "
                       "extra_hw_frames to a larger value "
                       "(currently set to %d, giving a pool size of %d).\n",
                       avctx->extra_hw_frames, frames_ctx->initial_pool_size);
                avctx->internal->warned_on_failed_allocation_from_fixed_pool = 1;
            }
        }
        frame->width  = avctx->coded_width;
        frame->height = avctx->coded_height;
        return ret;
    }

    if ((ret = update_frame_pool(avctx, frame)) < 0)
        return ret;

    switch (avctx->codec_type) {
    case AVMEDIA_TYPE_VIDEO:
        return video_get_buffer(avctx, frame);
    case AVMEDIA_TYPE_AUDIO:
        return audio_get_buffer(avctx, frame);
    default:
        return -1;
    }
}

/* Verification calls the original default allocator, without adding product callers. */
int kp_wavpack_pcm_frame_v1(AVCodecContext *ctx,AVFrame *frame,unsigned samples,unsigned channels,unsigned width)
{
    if (!ctx || ctx->codec_id!=AV_CODEC_ID_WAVPACK || !ctx->internal || !frame ||
        !samples || samples>150000 || !channels || channels>18 || (width!=2 && width!=4)) return AVERROR(EINVAL);
    av_frame_unref(frame);
    frame->nb_samples=samples;
    frame->format=width==2 ? AV_SAMPLE_FMT_S16P : AV_SAMPLE_FMT_S32P;
    av_channel_layout_default(&frame->ch_layout,channels);
    return avcodec_default_get_buffer2(ctx,frame,0);
}

/* Verification invokes the original default constructor; no new product caller. */
int kp_mov_pcm_frame_v1(AVCodecContext *ctx,AVFrame *frame,unsigned samples,unsigned channels,unsigned width)
{
 if(!ctx||(ctx->codec_id!=AV_CODEC_ID_AAC&&ctx->codec_id!=AV_CODEC_ID_ALAC)||!ctx->internal||!frame||!samples||samples>65536||!channels||channels>8||(width!=2&&width!=4))return AVERROR(EINVAL);
 av_frame_unref(frame);frame->nb_samples=samples;frame->format=ctx->codec_id==AV_CODEC_ID_AAC?AV_SAMPLE_FMT_FLTP:width==2?AV_SAMPLE_FMT_S16P:AV_SAMPLE_FMT_S32P;
 av_channel_layout_default(&frame->ch_layout,channels);return avcodec_default_get_buffer2(ctx,frame,0);
}

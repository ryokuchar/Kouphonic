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

#include "avassert.h"
#include "buffer.h"
#include "common.h"
#include "dict.h"
#include "frame.h"
#include "mem.h"
#include "side_data.h"

static const AVSideDataDescriptor sd_props[] = {
    [AV_FRAME_DATA_PANSCAN]                     = { "AVPanScan",                                    AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_A53_CC]                      = { "ATSC A53 Part 4 Closed Captions" },
    [AV_FRAME_DATA_MATRIXENCODING]              = { "AVMatrixEncoding",                             AV_SIDE_DATA_PROP_CHANNEL_DEPENDENT },
    [AV_FRAME_DATA_DOWNMIX_INFO]                = { "Metadata relevant to a downmix procedure",     AV_SIDE_DATA_PROP_CHANNEL_DEPENDENT },
    [AV_FRAME_DATA_AFD]                         = { "Active format description" },
    [AV_FRAME_DATA_MOTION_VECTORS]              = { "Motion vectors",                               AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_SKIP_SAMPLES]                = { "Skip samples" },
    [AV_FRAME_DATA_GOP_TIMECODE]                = { "GOP timecode" },
    [AV_FRAME_DATA_S12M_TIMECODE]               = { "SMPTE 12-1 timecode" },
    [AV_FRAME_DATA_DYNAMIC_HDR_PLUS]            = { "HDR Dynamic Metadata SMPTE2094-40 (HDR10+)",   AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_DYNAMIC_HDR_VIVID]           = { "HDR Dynamic Metadata CUVA 005.1 2021 (Vivid)", AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_REGIONS_OF_INTEREST]         = { "Regions Of Interest",                          AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_VIDEO_ENC_PARAMS]            = { "Video encoding parameters" },
    [AV_FRAME_DATA_FILM_GRAIN_PARAMS]           = { "Film grain parameters" },
    [AV_FRAME_DATA_DETECTION_BBOXES]            = { "Bounding boxes for object detection and classification", AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_DOVI_RPU_BUFFER]             = { "Dolby Vision RPU Data",                        AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_DOVI_METADATA]               = { "Dolby Vision Metadata",                        AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_LCEVC]                       = { "LCEVC NAL data",                               AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_VIEW_ID]                     = { "View ID" },
    [AV_FRAME_DATA_STEREO3D]                    = { "Stereo 3D",                                    AV_SIDE_DATA_PROP_GLOBAL },
    [AV_FRAME_DATA_REPLAYGAIN]                  = { "AVReplayGain",                                 AV_SIDE_DATA_PROP_GLOBAL },
    [AV_FRAME_DATA_DISPLAYMATRIX]               = { "3x3 displaymatrix",                            AV_SIDE_DATA_PROP_GLOBAL },
    [AV_FRAME_DATA_AUDIO_SERVICE_TYPE]          = { "Audio service type",                           AV_SIDE_DATA_PROP_GLOBAL },
    [AV_FRAME_DATA_MASTERING_DISPLAY_METADATA]  = { "Mastering display metadata",                   AV_SIDE_DATA_PROP_GLOBAL | AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_CONTENT_LIGHT_LEVEL]         = { "Content light level metadata",                 AV_SIDE_DATA_PROP_GLOBAL | AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_AMBIENT_VIEWING_ENVIRONMENT] = { "Ambient viewing environment",                  AV_SIDE_DATA_PROP_GLOBAL },
    [AV_FRAME_DATA_SPHERICAL]                   = { "Spherical Mapping",                            AV_SIDE_DATA_PROP_GLOBAL | AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_ICC_PROFILE]                 = { "ICC profile",                                  AV_SIDE_DATA_PROP_GLOBAL | AV_SIDE_DATA_PROP_COLOR_DEPENDENT },
    [AV_FRAME_DATA_SEI_UNREGISTERED]            = { "H.26[45] User Data Unregistered SEI message",  AV_SIDE_DATA_PROP_MULTI },
    [AV_FRAME_DATA_VIDEO_HINT]                  = { "Encoding video hint",                          AV_SIDE_DATA_PROP_SIZE_DEPENDENT },
    [AV_FRAME_DATA_3D_REFERENCE_DISPLAYS]       = { "3D Reference Displays Information",            AV_SIDE_DATA_PROP_GLOBAL },
};

const AVSideDataDescriptor *av_frame_side_data_desc(enum AVFrameSideDataType type)
{
    unsigned t = type;
    if (t < FF_ARRAY_ELEMS(sd_props) && sd_props[t].name)
        return &sd_props[t];
    return NULL;
}

const char *av_frame_side_data_name(enum AVFrameSideDataType type)
{
    const AVSideDataDescriptor *desc = av_frame_side_data_desc(type);
    return desc ? desc->name : NULL;
}

/* Selected FrameSideData descriptor ownership only. Foreign pointers are only
 * compared. Four physical roots cover two serial roots per source lineage. */
#include "kp_pool.h"
#include "thread.h"
#include "error.h"
typedef struct KPFramePropertyRow {uintptr_t pointer;KPBufferPoolCapabilityV1 owner;uint64_t serial;uint32_t phase;} KPFramePropertyRow;
typedef struct KPFramePropertyRegistry {AVMutex mutex;uint64_t serial;KPFramePropertyRow rows[4];} KPFramePropertyRegistry;
static KPFramePropertyRegistry kp_frame_properties={AV_MUTEX_INITIALIZER,0,{{0}}};
typedef char kp_frame_property_layout[(sizeof(AVFrameSideData)==40&&sizeof(KPFramePropertyRow)==64&&sizeof(kp_frame_properties)==272)?1:-1];
static uint32_t kp_frame_event(KPBufferPoolCapabilityV1 o,uint32_t action,uintptr_t pointer)
{return o.event?o.event(o.ledger,o.generation,o.nonce,o.parent,31,action,pointer,40):0;}
static KPFramePropertyRow kp_frame_claim(const void *p)
{KPFramePropertyRow out={0};ff_mutex_lock(&kp_frame_properties.mutex);for(int i=0;i<4;i++){KPFramePropertyRow *r=&kp_frame_properties.rows[i];if(r->phase==2&&r->pointer==(uintptr_t)p){out=*r;r->phase=4;break;}}ff_mutex_unlock(&kp_frame_properties.mutex);return out;}
static uint64_t kp_frame_reserve(KPBufferPoolCapabilityV1 o)
{uint64_t out=0;ff_mutex_lock(&kp_frame_properties.mutex);if(kp_frame_properties.serial!=UINT64_MAX)for(int i=0;i<4;i++){KPFramePropertyRow *r=&kp_frame_properties.rows[i];if(!r->phase){out=++kp_frame_properties.serial;*r=(KPFramePropertyRow){0,o,out,1};break;}}ff_mutex_unlock(&kp_frame_properties.mutex);return out;}
static void kp_frame_update(uint64_t serial,uintptr_t pointer,uint32_t phase)
{ff_mutex_lock(&kp_frame_properties.mutex);for(int i=0;i<4;i++){KPFramePropertyRow *r=&kp_frame_properties.rows[i];if(r->serial==serial&&r->phase){if(phase){r->pointer=pointer;r->phase=phase;}else *r=(KPFramePropertyRow){0};break;}}ff_mutex_unlock(&kp_frame_properties.mutex);}
int kp_frame_property_sizes_v1(uint32_t out[10])
{if(!out||out[0]!=40||out[1]!=1)return AVERROR(EINVAL);out[2]=sizeof(AVFrameSideData);out[3]=sizeof(KPFramePropertyRow);out[4]=4;out[5]=16;out[6]=sizeof(kp_frame_properties);out[7]=2;out[8]=2;out[9]=160;return 0;}
int kp_frame_property_view_v1(uint64_t out[8])
{if(!out||out[0]!=64||out[1]!=1)return AVERROR(EINVAL);out[2]=out[3]=out[4]=out[5]=0;ff_mutex_lock(&kp_frame_properties.mutex);for(int i=0;i<4;i++){uint32_t phase=kp_frame_properties.rows[i].phase;if(phase){out[2]++;out[3]+=phase==1;out[4]+=phase==4;out[5]+=phase==2;}}out[6]=kp_frame_properties.serial;out[7]=sizeof(kp_frame_properties);ff_mutex_unlock(&kp_frame_properties.mutex);return 0;}
static AVFrameSideData *kp_frame_descriptor_alloc(KPBufferPoolCapabilityV1 owner)
{AVFrameSideData *ret;uint64_t serial;if(!owner.event)return av_mallocz(sizeof(*ret));if(kp_frame_event(owner,2,0))return NULL;serial=kp_frame_reserve(owner);if(!serial){kp_frame_event(owner,13,0);kp_frame_event(owner,7,0);return NULL;}ret=av_mallocz(sizeof(*ret));if(!ret){kp_frame_update(serial,0,0);kp_frame_event(owner,4,0);return NULL;}kp_frame_update(serial,(uintptr_t)ret,1);if(kp_frame_event(owner,3,(uintptr_t)ret)){uintptr_t original=(uintptr_t)ret;av_free(ret);kp_frame_update(serial,0,0);kp_frame_event(owner,5,original);return NULL;}kp_frame_update(serial,(uintptr_t)ret,2);return ret;}

/* Selected original Frame pointer-table ancestry through request16 only.
 * Physical requests survive logical shrink. Larger successors transfer out.
 * Phase3 is an allocated commit refusal retained for valid entry cleanup. */
typedef struct KPFrameArrayRow {uintptr_t pointer;KPBufferPoolCapabilityV1 owner;uint64_t serial;size_t bytes;uint32_t phase;} KPFrameArrayRow;
typedef struct KPFrameArrayRegistry {AVMutex mutex;uint64_t serial;KPFrameArrayRow rows[6];} KPFrameArrayRegistry;
static KPFrameArrayRegistry kp_frame_arrays={AV_MUTEX_INITIALIZER,0,{{0}}};
typedef char kp_frame_array_layout[(sizeof(void*)==8&&sizeof(KPFrameArrayRow)==72&&sizeof(kp_frame_arrays)==448)?1:-1];
static uint32_t kp_array_event(KPBufferPoolCapabilityV1 o,uint32_t action,uintptr_t pointer,size_t bytes)
{return o.event?o.event(o.ledger,o.generation,o.nonce,o.parent,32,action,pointer,bytes):0;}
static KPFrameArrayRow kp_array_lookup(const void *p,int claim)
{KPFrameArrayRow out={0};if(!p)return out;ff_mutex_lock(&kp_frame_arrays.mutex);for(int i=0;i<6;i++){KPFrameArrayRow *r=&kp_frame_arrays.rows[i];if((r->phase==2||r->phase==3)&&r->pointer==(uintptr_t)p){out=*r;if(claim)r->phase=4;break;}}ff_mutex_unlock(&kp_frame_arrays.mutex);return out;}
static uint64_t kp_array_reserve(KPBufferPoolCapabilityV1 owner,size_t bytes)
{uint64_t out=0;ff_mutex_lock(&kp_frame_arrays.mutex);if(kp_frame_arrays.serial!=UINT64_MAX)for(int i=0;i<6;i++){KPFrameArrayRow *r=&kp_frame_arrays.rows[i];if(!r->phase){out=++kp_frame_arrays.serial;*r=(KPFrameArrayRow){0,owner,out,bytes,1};break;}}ff_mutex_unlock(&kp_frame_arrays.mutex);return out;}
static void kp_array_update(uint64_t serial,uintptr_t pointer,uint32_t phase)
{if(!serial)return;ff_mutex_lock(&kp_frame_arrays.mutex);for(int i=0;i<6;i++){KPFrameArrayRow *r=&kp_frame_arrays.rows[i];if(r->serial==serial&&r->phase){if(phase){r->pointer=pointer;r->phase=phase;}else *r=(KPFrameArrayRow){0};break;}}ff_mutex_unlock(&kp_frame_arrays.mutex);}
static int kp_array_shape(const void *p,int count)
{KPFrameArrayRow r=kp_array_lookup(p,0);if(r.serial&&(count<0||(size_t)count>r.bytes/sizeof(void*))){kp_array_event(r.owner,9,(uintptr_t)p,r.bytes);return 0;}return 1;}
int kp_frame_array_sizes_v1(uint32_t out[10])
{if(!out||out[0]!=40||out[1]!=1)return AVERROR(EINVAL);out[2]=16;out[3]=6;out[4]=sizeof(KPFrameArrayRow);out[5]=16;out[6]=sizeof(kp_frame_arrays);out[7]=2;out[8]=3;out[9]=96;return 0;}
int kp_frame_array_view_v1(uint64_t out[8])
{if(!out||out[0]!=64||out[1]!=1)return AVERROR(EINVAL);out[2]=out[3]=out[4]=out[5]=0;ff_mutex_lock(&kp_frame_arrays.mutex);for(int i=0;i<6;i++){uint32_t phase=kp_frame_arrays.rows[i].phase;if(phase){out[2]++;out[3]+=phase==1||phase==3;out[4]+=phase==4;out[5]+=phase==2;}}out[6]=kp_frame_arrays.serial;out[7]=sizeof(kp_frame_arrays);ff_mutex_unlock(&kp_frame_arrays.mutex);return 0;}
static int kp_array_resize(AVFrameSideData ***sd,int count,KPBufferPoolCapabilityV1 owner)
{KPFrameArrayRow old=kp_array_lookup(*sd,0);AVFrameSideData **next;uint64_t serial=0;uintptr_t original=(uintptr_t)*sd;size_t bytes=((size_t)count+1)*sizeof(**sd);
 if(old.serial){owner=old.owner;if(!kp_array_shape(*sd,count))return AVERROR(EINVAL);}else if(*sd||count||!owner.event){next=av_realloc_array(*sd,sizeof(**sd),(size_t)count+1);if(!next)return AVERROR(ENOMEM);*sd=next;return 0;}
 if(bytes>16){if(kp_array_event(owner,10,original,old.bytes))return AVERROR(ENOMEM);old=kp_array_lookup(*sd,1);next=av_realloc_array(*sd,sizeof(**sd),(size_t)count+1);if(!next){kp_array_update(old.serial,original,2);return AVERROR(ENOMEM);}*sd=next;kp_array_update(old.serial,0,0);return kp_array_event(owner,12,original,old.bytes)?AVERROR(ENOMEM):0;}
 if(kp_array_event(owner,2,original,bytes)){if(original)kp_array_event(owner,15,original,old.bytes);return AVERROR(ENOMEM);}old=kp_array_lookup(*sd,1);serial=kp_array_reserve(owner,bytes);if(!serial){kp_array_update(old.serial,original,2);kp_array_event(owner,13,0,bytes);kp_array_event(owner,14,original,bytes);return AVERROR(ENOMEM);}
 next=av_realloc_array(*sd,sizeof(**sd),(size_t)count+1);if(!next){kp_array_update(serial,0,0);kp_array_update(old.serial,original,2);kp_array_event(owner,4,original,bytes);return AVERROR(ENOMEM);}kp_array_update(serial,(uintptr_t)next,1);
 if(kp_array_event(owner,3,(uintptr_t)next,bytes)){
  if(count){uint32_t phase=kp_array_event(owner,8,(uintptr_t)next,bytes)==bytes?2:3;*sd=next;kp_array_update(serial,(uintptr_t)next,phase);kp_array_update(old.serial,0,0);if(original)kp_array_event(owner,7|256,original,old.bytes);return AVERROR(ENOMEM);}
  {uintptr_t backing=(uintptr_t)next;av_free(next);*sd=NULL;kp_array_update(serial,0,0);kp_array_update(old.serial,0,0);kp_array_event(owner,5,backing,bytes);if(original)kp_array_event(owner,7|256,original,old.bytes);return AVERROR(ENOMEM);}}
 kp_array_update(serial,(uintptr_t)next,2);kp_array_update(old.serial,0,0);*sd=next;if(original&&kp_array_event(owner,7,original,old.bytes)){
  if(!count){KPFrameArrayRow live=kp_array_lookup(next,1);av_freep(sd);kp_array_update(live.serial,0,0);kp_array_event(owner,6,(uintptr_t)next,bytes);}return AVERROR(ENOMEM);}return 0;}
static void kp_array_free(AVFrameSideData ***sd)
{KPFrameArrayRow row=kp_array_lookup(*sd,1);uintptr_t original=(uintptr_t)*sd;av_freep(sd);if(row.serial){kp_array_update(row.serial,0,0);kp_array_event(row.owner,row.phase==3?5:6,original,row.bytes);}}
int kp_frame_array_control_v1(AVFrame *frame,const KPBufferPoolOwnerV1 *input)
{if(!frame||frame->nb_side_data||!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event)return AVERROR(EINVAL);return kp_array_resize(&frame->side_data,0,input->capability);}

static void free_side_data_entry(AVFrameSideData **ptr_sd)
{
    AVFrameSideData *sd = *ptr_sd;
    KPFramePropertyRow member=kp_frame_claim(sd);

    av_buffer_unref(&sd->buf);
    av_dict_free(&sd->metadata);
    av_freep(ptr_sd);
    if(member.serial){kp_frame_update(member.serial,0,0);kp_frame_event(member.owner,6,member.pointer);}
}

static void remove_side_data_by_entry(AVFrameSideData ***sd, int *nb_sd,
                                      const AVFrameSideData *target)
{
    if(!kp_array_shape(*sd,*nb_sd))return;
    for (int i = *nb_sd - 1; i >= 0; i--) {
        AVFrameSideData *entry = ((*sd)[i]);
        if (entry != target)
            continue;

        free_side_data_entry(&entry);

        ((*sd)[i]) = ((*sd)[*nb_sd - 1]);
        (*nb_sd)--;

        return;
    }
}

void av_frame_side_data_remove(AVFrameSideData ***sd, int *nb_sd,
                               enum AVFrameSideDataType type)
{
    if(!kp_array_shape(*sd,*nb_sd))return;
    for (int i = *nb_sd - 1; i >= 0; i--) {
        AVFrameSideData *entry = ((*sd)[i]);
        if (entry->type != type)
            continue;

        free_side_data_entry(&entry);

        ((*sd)[i]) = ((*sd)[*nb_sd - 1]);
        (*nb_sd)--;
    }
}

void av_frame_side_data_remove_by_props(AVFrameSideData ***sd, int *nb_sd,
                                        int props)
{
    if(!kp_array_shape(*sd,*nb_sd))return;
    for (int i = *nb_sd - 1; i >= 0; i--) {
        AVFrameSideData *entry = ((*sd)[i]);
        const AVSideDataDescriptor *desc = av_frame_side_data_desc(entry->type);
        if (!desc || !(desc->props & props))
            continue;

        free_side_data_entry(&entry);

        ((*sd)[i]) = ((*sd)[*nb_sd - 1]);
        (*nb_sd)--;
    }
}

void av_frame_side_data_free(AVFrameSideData ***sd, int *nb_sd)
{
    if(!kp_array_shape(*sd,*nb_sd))return;
    for (int i = 0; i < *nb_sd; i++)
        free_side_data_entry(&((*sd)[i]));
    *nb_sd = 0;

    kp_array_free(sd);
}

static AVFrameSideData *add_side_data_from_buf_ext(AVFrameSideData ***sd,
                                                   int *nb_sd,
                                                   enum AVFrameSideDataType type,
                                                   AVBufferRef *buf, uint8_t *data,
                                                   size_t size, KPBufferPoolCapabilityV1 owner)
{
    AVFrameSideData *ret;

    // *nb_sd + 1 needs to fit into an int and a size_t.
    if ((unsigned)*nb_sd >= FFMIN(INT_MAX, SIZE_MAX))
        return NULL;

    if(kp_array_resize(sd,*nb_sd,owner)<0)return NULL;

    ret = kp_frame_descriptor_alloc(owner);
    if (!ret)
        return NULL;

    ret->buf = buf;
    ret->data = data;
    ret->size = size;
    ret->type = type;

    (*sd)[(*nb_sd)++] = ret;

    return ret;
}

AVFrameSideData *ff_frame_side_data_add_from_buf(AVFrameSideData ***sd,
                                                 int *nb_sd,
                                                 enum AVFrameSideDataType type,
                                                 AVBufferRef *buf)
{
    if (!buf)
        return NULL;

    return add_side_data_from_buf_ext(sd, nb_sd, type, buf, buf->data, buf->size,(KPBufferPoolCapabilityV1){0});
}

static AVFrameSideData *replace_side_data_from_buf(AVFrameSideData *dst,
                                                   AVBufferRef *buf, int flags)
{
    if (!(flags & AV_FRAME_SIDE_DATA_FLAG_REPLACE))
        return NULL;

    av_dict_free(&dst->metadata);
    av_buffer_unref(&dst->buf);
    dst->buf  = buf;
    dst->data = buf->data;
    dst->size = buf->size;
    return dst;
}

AVFrameSideData *av_frame_side_data_new(AVFrameSideData ***sd, int *nb_sd,
                                        enum AVFrameSideDataType type,
                                        size_t size, unsigned int flags)
{
    const AVSideDataDescriptor *desc = av_frame_side_data_desc(type);
    AVBufferRef     *buf = av_buffer_alloc(size);
    AVFrameSideData *ret = NULL;

    if (flags & AV_FRAME_SIDE_DATA_FLAG_UNIQUE)
        av_frame_side_data_remove(sd, nb_sd, type);
    if ((!desc || !(desc->props & AV_SIDE_DATA_PROP_MULTI)) &&
        (ret = (AVFrameSideData *)av_frame_side_data_get(*sd, *nb_sd, type))) {
        ret = replace_side_data_from_buf(ret, buf, flags);
        if (!ret)
            av_buffer_unref(&buf);
        return ret;
    }

    ret = ff_frame_side_data_add_from_buf(sd, nb_sd, type, buf);
    if (!ret)
        av_buffer_unref(&buf);

    return ret;
}

AVFrameSideData *av_frame_side_data_add(AVFrameSideData ***sd, int *nb_sd,
                                        enum AVFrameSideDataType type,
                                        AVBufferRef **pbuf, unsigned int flags)
{
    const AVSideDataDescriptor *desc = av_frame_side_data_desc(type);
    AVFrameSideData *sd_dst  = NULL;
    AVBufferRef *buf = *pbuf;

    if ((flags & AV_FRAME_SIDE_DATA_FLAG_NEW_REF) && !(buf = av_buffer_ref(*pbuf)))
        return NULL;
    if (flags & AV_FRAME_SIDE_DATA_FLAG_UNIQUE)
        av_frame_side_data_remove(sd, nb_sd, type);
    if ((!desc || !(desc->props & AV_SIDE_DATA_PROP_MULTI)) &&
        (sd_dst = (AVFrameSideData *)av_frame_side_data_get(*sd, *nb_sd, type))) {
        sd_dst = replace_side_data_from_buf(sd_dst, buf, flags);
    } else
        sd_dst = ff_frame_side_data_add_from_buf(sd, nb_sd, type, buf);

    if (sd_dst && !(flags & AV_FRAME_SIDE_DATA_FLAG_NEW_REF))
        *pbuf = NULL;
    else if (!sd_dst && (flags & AV_FRAME_SIDE_DATA_FLAG_NEW_REF))
        av_buffer_unref(&buf);
    return sd_dst;
}

int av_frame_side_data_clone(AVFrameSideData ***sd, int *nb_sd,
                             const AVFrameSideData *src, unsigned int flags)
{
    const AVSideDataDescriptor *desc;
    AVBufferRef     *buf    = NULL;
    AVFrameSideData *sd_dst = NULL;
    int              ret    = AVERROR_BUG;

    if (!sd || !src || !nb_sd || (*nb_sd && !*sd))
        return AVERROR(EINVAL);

    desc = av_frame_side_data_desc(src->type);
    if (flags & AV_FRAME_SIDE_DATA_FLAG_UNIQUE)
        av_frame_side_data_remove(sd, nb_sd, src->type);
    if ((!desc || !(desc->props & AV_SIDE_DATA_PROP_MULTI)) &&
        (sd_dst = (AVFrameSideData *)av_frame_side_data_get(*sd, *nb_sd, src->type))) {
        AVDictionary *dict = NULL;

        if (!(flags & AV_FRAME_SIDE_DATA_FLAG_REPLACE))
            return AVERROR(EEXIST);

        ret = av_dict_copy(&dict, src->metadata, 0);
        if (ret < 0)
            return ret;

        ret = av_buffer_replace(&sd_dst->buf, src->buf);
        if (ret < 0) {
            av_dict_free(&dict);
            return ret;
        }

        av_dict_free(&sd_dst->metadata);
        sd_dst->metadata = dict;
        sd_dst->data     = src->data;
        sd_dst->size     = src->size;
        return 0;
    }

    buf = av_buffer_ref(src->buf);
    if (!buf)
        return AVERROR(ENOMEM);

    sd_dst = add_side_data_from_buf_ext(sd, nb_sd, src->type, buf,
                                        src->data, src->size,(KPBufferPoolCapabilityV1){0});
    if (!sd_dst) {
        av_buffer_unref(&buf);
        return AVERROR(ENOMEM);
    }

    ret = av_dict_copy(&sd_dst->metadata, src->metadata, 0);
    if (ret < 0) {
        remove_side_data_by_entry(sd, nb_sd, sd_dst);
        return ret;
    }

    return 0;
}

const AVFrameSideData *av_frame_side_data_get_c(const AVFrameSideData * const *sd,
                                                const int nb_sd,
                                                enum AVFrameSideDataType type)
{
    if(!kp_array_shape(sd,nb_sd))return NULL;
    for (int i = 0; i < nb_sd; i++) {
        if (sd[i]->type == type)
            return sd[i];
    }
    return NULL;
}

/* Same original allocation order: buffer, pointer table, descriptor. Selected
 * original table/descriptor and exact skip backing have distinct tickets.
 * Public constructors create no new selected origins. */
AVFrameSideData *kp_frame_property_new_v1(AVFrame *frame,enum AVFrameSideDataType type,size_t size,const KPBufferPoolOwnerV1 *input)
{AVBufferRef *buf;AVFrameSideData *ret;if(!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event)return NULL;buf=(type==AV_FRAME_DATA_SKIP_SAMPLES&&size==10)?kp_av_buffer_frame_property_alloc_v1(size,input):av_buffer_alloc(size);if(!buf)return NULL;ret=add_side_data_from_buf_ext(&frame->side_data,&frame->nb_side_data,type,buf,buf->data,buf->size,input->capability);if(!ret)av_buffer_unref(&buf);return ret;}

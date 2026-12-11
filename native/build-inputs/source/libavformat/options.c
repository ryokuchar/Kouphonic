#define KPX_FORMAT_BUILD
#define KP_RO_FORMAT_QUERY_BUILD
#include "kp_format_packets.h"
#include "libavutil/kp_demux_tables.h"
#include <stdatomic.h>
#include "libavutil/kp_stream_objects.h"
/*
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
#include "avformat.h"
#include "avformat_internal.h"
#include "avio_internal.h"
#include "demux.h"
#include "internal.h"

#include "libavcodec/avcodec.h"
#include "libavcodec/codec_par.h"

#include "libavutil/avassert.h"
#include "libavutil/iamf.h"
#include "libavutil/internal.h"
#include "libavutil/intmath.h"
#include "libavutil/mem.h"
#include "libavutil/opt.h"

/**
 * @file
 * Options definition for AVFormatContext.
 */

FF_DISABLE_DEPRECATION_WARNINGS
#include "options_table.h"
FF_ENABLE_DEPRECATION_WARNINGS

static const char* format_to_name(void* ptr)
{
    AVFormatContext* fc = (AVFormatContext*) ptr;
    if(fc->iformat) return fc->iformat->name;
    else if(fc->oformat) return fc->oformat->name;
    else return fc->av_class->class_name;
}

static void *format_child_next(void *obj, void *prev)
{
    AVFormatContext *s = obj;
    if (!prev && s->priv_data &&
        ((s->iformat && s->iformat->priv_class) ||
          s->oformat && s->oformat->priv_class))
        return s->priv_data;
    if (s->pb && s->pb->av_class && prev != s->pb)
        return s->pb;
    return NULL;
}

enum {
    CHILD_CLASS_ITER_AVIO = 0,
    CHILD_CLASS_ITER_MUX,
    CHILD_CLASS_ITER_DEMUX,
    CHILD_CLASS_ITER_DONE,

};

#define ITER_STATE_SHIFT 16

static const AVClass *format_child_class_iterate(void **iter)
{
    // we use the low 16 bits of iter as the value to be passed to
    // av_(de)muxer_iterate()
    void *val = (void*)(((uintptr_t)*iter) & ((1 << ITER_STATE_SHIFT) - 1));
    unsigned int state = ((uintptr_t)*iter) >> ITER_STATE_SHIFT;
    const AVClass *ret = NULL;

    if (state == CHILD_CLASS_ITER_AVIO) {
        ret = &ff_avio_class;
        state++;
        goto finish;
    }

    if (state == CHILD_CLASS_ITER_MUX) {
        const AVOutputFormat *ofmt;

        while ((ofmt = av_muxer_iterate(&val))) {
            ret = ofmt->priv_class;
            if (ret)
                goto finish;
        }

        val = NULL;
        state++;
    }

    if (state == CHILD_CLASS_ITER_DEMUX) {
        const AVInputFormat *ifmt;

        while ((ifmt = av_demuxer_iterate(&val))) {
            ret = ifmt->priv_class;
            if (ret)
                goto finish;
        }
        val = NULL;
        state++;
    }

finish:
    // make sure none av_(de)muxer_iterate does not set the high bits of val
    av_assert0(!((uintptr_t)val >> ITER_STATE_SHIFT));
    *iter = (void*)((uintptr_t)val | (state << ITER_STATE_SHIFT));
    return ret;
}

static AVClassCategory get_category(void *ptr)
{
    AVFormatContext* s = ptr;
    if(s->iformat) return AV_CLASS_CATEGORY_DEMUXER;
    else           return AV_CLASS_CATEGORY_MUXER;
}

static const AVClass av_format_context_class = {
    .class_name     = "AVFormatContext",
    .item_name      = format_to_name,
    .option         = avformat_options,
    .version        = LIBAVUTIL_VERSION_INT,
    .child_next     = format_child_next,
    .child_class_iterate = format_child_class_iterate,
    .category       = AV_CLASS_CATEGORY_MUXER,
    .get_category   = get_category,
};

static int io_open_default(AVFormatContext *s, AVIOContext **pb,
                           const char *url, int flags, AVDictionary **options)
{
    int loglevel;

    if (!strcmp(url, s->url) ||
        s->iformat && !strcmp(s->iformat->name, "image2") ||
        s->oformat && !strcmp(s->oformat->name, "image2")
    ) {
        loglevel = AV_LOG_DEBUG;
    } else
        loglevel = AV_LOG_INFO;

    av_log(s, loglevel, "Opening \'%s\' for %s\n", url, flags & AVIO_FLAG_WRITE ? "writing" : "reading");

    return ffio_open_whitelist(pb, url, flags, &s->interrupt_callback, options, s->protocol_whitelist, s->protocol_blacklist);
}

static int io_close2_default(AVFormatContext *s, AVIOContext *pb)
{
    return avio_close(pb);
}

/* GPL-3.0-only. Included into options.c in this isolated source successor. */
typedef struct KPFormatPacketsV1 {
    uintptr_t parent;
    KPBufferPoolCapabilityV1 capability;
    AVPacket *packets[2];
    uint32_t keys[2];
} KPFormatPacketsV1;
static struct { atomic_flag lock; KPFormatPacketsV1 rows[2]; }
    kp_format_packets = { ATOMIC_FLAG_INIT, {{0}} };
static void kp_fp_lock(void) {
    while (atomic_flag_test_and_set_explicit(&kp_format_packets.lock, memory_order_acquire)) {}
}
static void kp_fp_unlock(void) { atomic_flag_clear_explicit(&kp_format_packets.lock, memory_order_release); }
static KPFormatPacketsV1 kp_fp_snapshot(uintptr_t parent) {
    KPFormatPacketsV1 result = {0};
    kp_fp_lock();
    for (int i = 0; i < 2; ++i)
        if (kp_format_packets.rows[i].parent == parent) { result = kp_format_packets.rows[i]; break; }
    kp_fp_unlock();
    return result;
}
static uint32_t kp_fp_event(KPBufferPoolCapabilityV1 c, uint32_t site, uint32_t action, uintptr_t p, size_t b) {
    return c.event(c.ledger, c.generation, c.nonce, c.parent, site, action, p, b);
}
static int kp_fp_bind(AVFormatContext *s, KPBufferPoolCapabilityV1 capability) {
    int at = -1;
    capability.parent = (uintptr_t)s;
    kp_fp_lock();
    for (int i = 0; i < 2; ++i) {
        if (kp_format_packets.rows[i].parent == (uintptr_t)s) { kp_fp_unlock(); return AVERROR(EINVAL); }
        if (!kp_format_packets.rows[i].parent) at = i;
    }
    if (at >= 0) kp_format_packets.rows[at] = (KPFormatPacketsV1){(uintptr_t)s, capability, {0}, {0}};
    kp_fp_unlock();
    if (at < 0) return AVERROR(ENOMEM);
    return kp_fp_event(capability, 0, 1, 0, sizeof(FormatContextInternal)) ? AVERROR(EINVAL) : 0;
}
static void kp_fp_child(uintptr_t parent, unsigned site, AVPacket *packet, uint32_t key) {
    kp_fp_lock();
    for (int i = 0; i < 2; ++i) if (kp_format_packets.rows[i].parent == parent) {
        kp_format_packets.rows[i].packets[site-1] = packet;
        kp_format_packets.rows[i].keys[site-1] = key;
        break;
    }
    kp_fp_unlock();
}
static AVPacket *kp_fp_alloc(AVFormatContext *s, unsigned site, int *error) {
    KPFormatPacketsV1 row = kp_fp_snapshot((uintptr_t)s);
    uint32_t key = kp_fp_event(row.capability, site, 2, 0, sizeof(AVPacket));
    AVPacket *packet;
    if (key < 256 || (key & 255)) { *error = AVERROR(EINVAL); return NULL; }
    packet = av_packet_alloc();
    if (!packet) {
        kp_fp_event(row.capability, site, key | 4, 0, sizeof(AVPacket));
        *error = AVERROR(ENOMEM);
        return NULL;
    }
    kp_fp_child((uintptr_t)s, site, packet, key);
    if (kp_fp_event(row.capability, site, key | 3, (uintptr_t)packet, sizeof(AVPacket))) {
        uintptr_t original = (uintptr_t)packet;
        av_packet_free(&packet);
        kp_fp_child((uintptr_t)s, site, NULL, 0);
        kp_fp_event(row.capability, site, key | 5, original, sizeof(AVPacket));
        *error = AVERROR(EINVAL);
    }
    return packet;
}
void ff_kp_format_packet_free_v1(void *parent, unsigned site, AVPacket **packet) {
    KPFormatPacketsV1 row = kp_fp_snapshot((uintptr_t)parent);
    uintptr_t original = packet ? (uintptr_t)*packet : 0;
    if (!row.parent) { av_packet_free(packet); return; }
    if (!original) return;
    /* The saved original key, never payload/buffer ancestry, survives object free. */
    if (site < 1 || site > 2 || row.packets[site-1] != *packet || !row.keys[site-1]) return;
    av_packet_free(packet);
    kp_fp_child((uintptr_t)parent, site, NULL, 0);
    kp_fp_event(row.capability, site, row.keys[site-1] | 6, original, sizeof(AVPacket));
}
KPBufferPoolCapabilityV1 ff_kp_format_packets_detach_v1(uintptr_t parent) {
    KPFormatPacketsV1 row = {0};
    kp_fp_lock();
    for (int i = 0; i < 2; ++i) if (kp_format_packets.rows[i].parent == parent) {
        row = kp_format_packets.rows[i];
        kp_format_packets.rows[i] = (KPFormatPacketsV1){0};
        break;
    }
    kp_fp_unlock();
    return row.capability;
}
void ff_kp_format_packets_parent_freed_v1(KPBufferPoolCapabilityV1 original) {
    /* No registry/address lookup or retired-parent read after physical free. */
    if (original.event) kp_fp_event(original, 0, 7, 0, 0);
}
int kp_avformat_packet_roots_sizes_v1(uint32_t out[16]) {
    if (!out || out[0] != 64 || out[1] != 1) return AVERROR(EINVAL);
    out[2] = sizeof(AVPacket); out[3] = sizeof(FormatContextInternal);
    out[4] = sizeof(KPBufferPoolCapabilityV1); out[5] = sizeof(KPBufferPoolOwnerV1);
    out[6] = sizeof(kp_format_packets); out[7] = 2; out[8] = 2;
    out[9] = 2 * sizeof(AVPacket);
    for (int i = 10; i < 16; ++i) out[i] = 0;
    return 0;
}

#include "kp_format_default_impl.h"
#include "kp_format_url_impl.h"

static AVFormatContext *kp_format_alloc_context(const KPBufferPoolOwnerV1 *input, const KPFormatDefaultOwnerV1 *defaults, int *error)
{
    FormatContextInternal *fci;
    FFFormatContext *si;
    AVFormatContext *s;

    if (defaults && (*error=kp_fd_begin(defaults))<0) return NULL;
    *error=AVERROR(ENOMEM);
    fci = av_mallocz(sizeof(*fci));
    if (!fci) {if(defaults) kp_fd_abort(*defaults);return NULL;}

    si = &fci->fc;
    s = &si->pub;
    s->av_class = &av_format_context_class;
    s->io_open  = io_open_default;
    s->io_close2= io_close2_default;

    if (defaults) {
        *error=kp_fd_attach(*defaults,s);
        if (*error<0) {avformat_free_context(s);kp_fd_abort(*defaults);return NULL;}
        *error=kp_av_opt_defaults_without_dump_separator_v1(s);
        if (*error>=0) *error=kp_fd_alloc(s);
        if (*error<0) {avformat_free_context(s);return NULL;}
    } else av_opt_set_defaults(s);

    if (input) {
        int first = kp_fp_bind(s, input->capability), second = 0;
        if (first < 0) { *error = first; avformat_free_context(s); return NULL; }
        si->pkt = kp_fp_alloc(s, 1, &first);
        /* Preserve the original second attempt after a genuine first NULL. */
        if (!first || first == AVERROR(ENOMEM)) si->parse_pkt = kp_fp_alloc(s, 2, &second);
        if (first || second) { *error = first ? first : second; avformat_free_context(s); return NULL; }
    } else {
        si->pkt = av_packet_alloc();
        si->parse_pkt = av_packet_alloc();
    }
    if (!si->pkt || !si->parse_pkt) {
        avformat_free_context(s);
        return NULL;
    }

    return s;
}

AVFormatContext *avformat_alloc_context(void)
{
    int error = AVERROR(ENOMEM);
    return kp_format_alloc_context(NULL, NULL, &error);
}
int kp_avformat_alloc_context_owned_v1(const KPBufferPoolOwnerV1 *input, AVFormatContext **out)
{
    KPBufferPoolOwnerV1 saved;
    int error = AVERROR(ENOMEM);
    if (!out) return AVERROR(EINVAL);
    *out = NULL;
    if (!input) return AVERROR(EINVAL);
    saved = *input;
    if (saved.size != sizeof(saved) || saved.version != 1 || !saved.capability.event ||
        !saved.capability.ledger || !saved.capability.generation || !saved.capability.nonce || saved.capability.parent)
        return AVERROR(EINVAL);
    *out = kp_format_alloc_context(&saved, NULL, &error);
    return *out ? 0 : error;
}

int kp_avformat_alloc_context_default_owned_v1(const KPBufferPoolOwnerV1 *packets, const KPFormatDefaultOwnerV1 *defaults, AVFormatContext **out)
{
    KPBufferPoolOwnerV1 p; KPFormatDefaultOwnerV1 d; int error=AVERROR(ENOMEM);
    if(!out) return AVERROR(EINVAL); *out=NULL;
    if(!packets || !defaults) return AVERROR(EINVAL); p=*packets; d=*defaults;
    if(p.size!=sizeof(p)||p.version!=1||!p.capability.event||!p.capability.ledger||!p.capability.generation||!p.capability.nonce||p.capability.parent||
       d.size!=sizeof(d)||d.version!=1||!d.event||!d.ledger||!d.generation||!d.constructor||!d.work||d.parent||d.ledger!=p.capability.ledger||d.generation!=p.capability.generation)
        return AVERROR(EINVAL);
    *out=kp_format_alloc_context(&p,&d,&error); return *out?0:error;
}

const AVClass *avformat_get_class(void)
{
    return &av_format_context_class;
}

#define DISPOSITION_OPT(ctx)                                                                                                        \
    { "disposition", NULL, offsetof(ctx, disposition), AV_OPT_TYPE_FLAGS, { .i64 = 0 },                                             \
        .flags = AV_OPT_FLAG_ENCODING_PARAM, .unit = "disposition" },                                                               \
        { "default",            .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_DEFAULT           },    .unit = "disposition" }, \
        { "dub",                .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_DUB               },    .unit = "disposition" }, \
        { "original",           .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_ORIGINAL          },    .unit = "disposition" }, \
        { "comment",            .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_COMMENT           },    .unit = "disposition" }, \
        { "lyrics",             .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_LYRICS            },    .unit = "disposition" }, \
        { "karaoke",            .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_KARAOKE           },    .unit = "disposition" }, \
        { "forced",             .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_FORCED            },    .unit = "disposition" }, \
        { "hearing_impaired",   .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_HEARING_IMPAIRED  },    .unit = "disposition" }, \
        { "visual_impaired",    .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_VISUAL_IMPAIRED   },    .unit = "disposition" }, \
        { "clean_effects",      .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_CLEAN_EFFECTS     },    .unit = "disposition" }, \
        { "attached_pic",       .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_ATTACHED_PIC      },    .unit = "disposition" }, \
        { "timed_thumbnails",   .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_TIMED_THUMBNAILS  },    .unit = "disposition" }, \
        { "non_diegetic",       .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_NON_DIEGETIC      },    .unit = "disposition" }, \
        { "captions",           .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_CAPTIONS          },    .unit = "disposition" }, \
        { "descriptions",       .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_DESCRIPTIONS      },    .unit = "disposition" }, \
        { "metadata",           .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_METADATA          },    .unit = "disposition" }, \
        { "dependent",          .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_DEPENDENT         },    .unit = "disposition" }, \
        { "still_image",        .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_STILL_IMAGE       },    .unit = "disposition" }, \
        { "multilayer",         .type = AV_OPT_TYPE_CONST, { .i64 = AV_DISPOSITION_MULTILAYER        },    .unit = "disposition" }

static const AVOption stream_options[] = {
    DISPOSITION_OPT(AVStream),
    { "discard", NULL, offsetof(AVStream, discard), AV_OPT_TYPE_INT, { .i64 = AVDISCARD_DEFAULT }, INT_MIN, INT_MAX,
        .flags = AV_OPT_FLAG_DECODING_PARAM, .unit = "avdiscard" },
        { "none",               .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_NONE     }, .unit = "avdiscard" },
        { "default",            .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_DEFAULT  }, .unit = "avdiscard" },
        { "noref",              .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_NONREF   }, .unit = "avdiscard" },
        { "bidir",              .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_BIDIR    }, .unit = "avdiscard" },
        { "nointra",            .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_NONINTRA }, .unit = "avdiscard" },
        { "nokey",              .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_NONKEY   }, .unit = "avdiscard" },
        { "all",                .type = AV_OPT_TYPE_CONST, {.i64 = AVDISCARD_ALL      }, .unit = "avdiscard" },
    { NULL }
};

static const AVClass stream_class = {
    .class_name     = "AVStream",
    .item_name      = av_default_item_name,
    .version        = LIBAVUTIL_VERSION_INT,
    .option         = stream_options,
};

const AVClass *av_stream_get_class(void)
{
    return &stream_class;
}


typedef struct KPStreamFormatV1 {void *format;KPBufferPoolCapabilityV1 capability;} KPStreamFormatV1;
static struct {atomic_flag lock;KPStreamFormatV1 rows[2];} kp_stream_registry={ATOMIC_FLAG_INIT,{{0}}};
static void kp_stream_lock(void){while(atomic_flag_test_and_set_explicit(&kp_stream_registry.lock,memory_order_acquire)){};}
static void kp_stream_unlock(void){atomic_flag_clear_explicit(&kp_stream_registry.lock,memory_order_release);}
KPBufferPoolCapabilityV1 ff_kp_stream_owner(const AVFormatContext *s)
{KPBufferPoolCapabilityV1 c={0};kp_stream_lock();for(int i=0;i<2;i++)if(kp_stream_registry.rows[i].format==s){c=kp_stream_registry.rows[i].capability;break;}kp_stream_unlock();return c;}
int kp_stream_format_bind_v1(void *p,const KPBufferPoolOwnerV1 *input)
{
 AVFormatContext *s=p;int at=-1;
 if(!s||!input||input->size!=sizeof(*input)||input->version!=1||!input->capability.event||!input->capability.ledger||input->capability.parent!=(uintptr_t)p||s->nb_streams||s->streams)return AVERROR(EINVAL);
 kp_stream_lock();for(int i=0;i<2;i++){if(kp_stream_registry.rows[i].format==p){kp_stream_unlock();return AVERROR(EINVAL);}if(!kp_stream_registry.rows[i].format)at=i;}
 if(at>=0)kp_stream_registry.rows[at]=(KPStreamFormatV1){p,input->capability};kp_stream_unlock();return at<0?AVERROR(ENOMEM):0;
}
int kp_stream_format_unbind_v1(void *p,const KPBufferPoolOwnerV1 *input)
{
 if(!p||!input||input->size!=sizeof(*input)||input->version!=1)return AVERROR(EINVAL);
 kp_stream_lock();for(int i=0;i<2;i++){KPStreamFormatV1 *r=&kp_stream_registry.rows[i];KPBufferPoolCapabilityV1 c=r->capability;if(r->format==p&&c.event==input->capability.event&&c.ledger==input->capability.ledger&&c.generation==input->capability.generation&&c.nonce==input->capability.nonce&&c.parent==input->capability.parent){*r=(KPStreamFormatV1){0};kp_stream_unlock();return 0;}}kp_stream_unlock();return AVERROR(EINVAL);
}
int kp_stream_objects_sizes_v1(uint32_t out[16])
{if(!out||out[0]!=64||out[1]!=1)return AVERROR(EINVAL);out[2]=sizeof(FFStream)+sizeof(KPStreamTicketV1);out[3]=kp_stream_parameters_request_v1();out[4]=kp_stream_context_request_v1();out[5]=sizeof(*((FFStream*)0)->info)+sizeof(KPStreamTicketV1);out[6]=sizeof(KPStreamTicketV1);out[7]=32;out[8]=32*(out[2]+out[3]+out[4]+out[5]);out[9]=sizeof(kp_stream_registry);out[10]=sizeof(FFStream);out[11]=sizeof(*((FFStream*)0)->info);out[12]=2;out[13]=24;out[14]=out[15]=0;return 0;}
AVStream *avformat_new_stream(AVFormatContext *s, const AVCodec *c)
{
    FFStream *sti;
    AVStream *st;
    AVStream **streams;
    KPBufferPoolCapabilityV1 owner=ff_kp_stream_owner(s);
    uint32_t root=0;

    if (s->nb_streams >= s->max_streams) {
        av_log(s, AV_LOG_ERROR, "Number of streams exceeds max_streams parameter"
               " (%d), see the documentation if you wish to increase it\n",
               s->max_streams);
        return NULL;
    }
    streams = kp_demux_realloc_array_v1(owner,91,s->streams,s->nb_streams+1,sizeof(*streams));
    if (!streams)
        return NULL;
    s->streams = streams;

    sti = owner.event?kp_stream_alloc_v1(owner,87,0,0,sizeof(*sti)):av_mallocz(sizeof(*sti));
    if (!sti)
        return NULL;
    st = &sti->pub;
    sti->fmtctx = s;
    if(owner.event)root=kp_stream_snapshot_v1(sti,sizeof(*sti)).serial;

    st->av_class = &stream_class;
    st->codecpar = owner.event?kp_stream_parameters_alloc_v1(owner,root,(uintptr_t)sti):avcodec_parameters_alloc();
    if (!st->codecpar)
        goto fail;

    sti->fmtctx = s;

    if (s->iformat) {
        sti->avctx = owner.event?kp_stream_context_alloc_v1(owner,root,(uintptr_t)sti):avcodec_alloc_context3(NULL);
        if (!sti->avctx)
            goto fail;

        sti->info = owner.event?kp_stream_alloc_v1(owner,90,root,(uintptr_t)sti,sizeof(*sti->info)):av_mallocz(sizeof(*sti->info));
        if (!sti->info)
            goto fail;

#if FF_API_R_FRAME_RATE
        sti->info->last_dts      = AV_NOPTS_VALUE;
#endif
        sti->info->fps_first_dts = AV_NOPTS_VALUE;
        sti->info->fps_last_dts  = AV_NOPTS_VALUE;

        /* default pts setting is MPEG-like */
        avpriv_set_pts_info(st, 33, 1, 90000);
        /* we set the current DTS to 0 so that formats without any timestamps
         * but durations get some timestamps, formats with some unknown
         * timestamps have their first few packets buffered and the
         * timestamps corrected before they are returned to the user */
        sti->cur_dts = RELATIVE_TS_BASE;
    } else {
        sti->cur_dts = AV_NOPTS_VALUE;
    }

    st->index      = s->nb_streams;
    st->start_time = AV_NOPTS_VALUE;
    st->duration   = AV_NOPTS_VALUE;
    sti->first_dts     = AV_NOPTS_VALUE;
    sti->probe_packets = s->max_probe_packets;
    sti->pts_wrap_reference = AV_NOPTS_VALUE;
    sti->pts_wrap_behavior  = AV_PTS_WRAP_IGNORE;

    sti->last_IP_pts = AV_NOPTS_VALUE;
    sti->last_dts_for_order_check = AV_NOPTS_VALUE;
    for (int i = 0; i < MAX_REORDER_DELAY + 1; i++)
        sti->pts_buffer[i] = AV_NOPTS_VALUE;

    st->sample_aspect_ratio = (AVRational) { 0, 1 };
#if FF_API_INTERNAL_TIMING
    sti->transferred_mux_tb = (AVRational) { 0, 1 };;
#endif

    sti->need_context_update = 1;

    s->streams[s->nb_streams++] = st;
    return st;
fail:
    ff_free_stream(&st);
    return NULL;
}

#define FLAGS AV_OPT_FLAG_ENCODING_PARAM | AV_OPT_FLAG_VIDEO_PARAM
#define OFFSET(x) offsetof(AVStreamGroupTileGrid, x)
static const AVOption tile_grid_options[] = {
    { "grid_size", "size of the output canvas", OFFSET(coded_width),
        AV_OPT_TYPE_IMAGE_SIZE, { .str = NULL }, 0, INT_MAX, FLAGS },
    { "output_size", "size of valid pixels in output image meant for presentation", OFFSET(width),
        AV_OPT_TYPE_IMAGE_SIZE, { .str = NULL }, 0, INT_MAX, FLAGS },
    { "background_color", "set a background color for unused pixels",
        OFFSET(background), AV_OPT_TYPE_COLOR, { .str = "black"}, 0, 0, FLAGS },
    { "horizontal_offset", NULL, OFFSET(horizontal_offset), AV_OPT_TYPE_INT, { .i64 = 0 }, 0, INT_MAX, FLAGS },
    { "vertical_offset",   NULL, OFFSET(vertical_offset),   AV_OPT_TYPE_INT, { .i64 = 0 }, 0, INT_MAX, FLAGS },
    { NULL },
};
#undef OFFSET

static const AVClass tile_grid_class = {
    .class_name = "AVStreamGroupTileGrid",
    .version    = LIBAVUTIL_VERSION_INT,
    .option     = tile_grid_options,
};

#define OFFSET(x) offsetof(AVStreamGroupLCEVC, x)
static const AVOption lcevc_options[] = {
    { "video_size", "size of video after LCEVC enhancement has been applied", OFFSET(width),
        AV_OPT_TYPE_IMAGE_SIZE, { .str = NULL }, 0, INT_MAX, FLAGS },
    { NULL },
};
#undef OFFSET

static const AVClass lcevc_class = {
    .class_name = "AVStreamGroupLCEVC",
    .version    = LIBAVUTIL_VERSION_INT,
    .option     = lcevc_options,
};

static void *stream_group_child_next(void *obj, void *prev)
{
    AVStreamGroup *stg = obj;
    if (!prev) {
        switch(stg->type) {
        case AV_STREAM_GROUP_PARAMS_IAMF_AUDIO_ELEMENT:
            return stg->params.iamf_audio_element;
        case AV_STREAM_GROUP_PARAMS_IAMF_MIX_PRESENTATION:
            return stg->params.iamf_mix_presentation;
        case AV_STREAM_GROUP_PARAMS_TILE_GRID:
            return stg->params.tile_grid;
        case AV_STREAM_GROUP_PARAMS_LCEVC:
            return stg->params.lcevc;
        default:
            break;
        }
    }
    return NULL;
}

#undef FLAGS

static const AVClass *stream_group_child_iterate(void **opaque)
{
    uintptr_t i = (uintptr_t)*opaque;
    const AVClass *ret = NULL;

    switch(i) {
    case AV_STREAM_GROUP_PARAMS_NONE:
        i++;
    // fall-through
    case AV_STREAM_GROUP_PARAMS_IAMF_AUDIO_ELEMENT:
        ret = av_iamf_audio_element_get_class();
        break;
    case AV_STREAM_GROUP_PARAMS_IAMF_MIX_PRESENTATION:
        ret = av_iamf_mix_presentation_get_class();
        break;
    case AV_STREAM_GROUP_PARAMS_TILE_GRID:
        ret = &tile_grid_class;
        break;
    case AV_STREAM_GROUP_PARAMS_LCEVC:
        ret = &lcevc_class;
        break;
    default:
        break;
    }

    if (ret)
        *opaque = (void*)(i + 1);
    return ret;
}

static const AVOption stream_group_options[] = {
    DISPOSITION_OPT(AVStreamGroup),
    {"id", "Set group id", offsetof(AVStreamGroup, id), AV_OPT_TYPE_INT64, {.i64 = 0}, 0, INT64_MAX, AV_OPT_FLAG_ENCODING_PARAM },
    { NULL }
};

static const AVClass stream_group_class = {
    .class_name     = "AVStreamGroup",
    .item_name      = av_default_item_name,
    .version        = LIBAVUTIL_VERSION_INT,
    .option         = stream_group_options,
    .child_next     = stream_group_child_next,
    .child_class_iterate = stream_group_child_iterate,
};

const AVClass *av_stream_group_get_class(void)
{
    return &stream_group_class;
}

AVStreamGroup *avformat_stream_group_create(AVFormatContext *s,
                                            enum AVStreamGroupParamsType type,
                                            AVDictionary **options)
{
    AVStreamGroup **stream_groups;
    AVStreamGroup *stg;
    FFStreamGroup *stgi;

    stream_groups = av_realloc_array(s->stream_groups, s->nb_stream_groups + 1,
                                     sizeof(*stream_groups));
    if (!stream_groups)
        return NULL;
    s->stream_groups = stream_groups;

    stgi = av_mallocz(sizeof(*stgi));
    if (!stgi)
        return NULL;
    stg = &stgi->pub;

    stg->av_class = &stream_group_class;
    av_opt_set_defaults(stg);
    stg->type = type;
    switch (type) {
    case AV_STREAM_GROUP_PARAMS_IAMF_AUDIO_ELEMENT:
        stg->params.iamf_audio_element = av_iamf_audio_element_alloc();
        if (!stg->params.iamf_audio_element)
            goto fail;
        break;
    case AV_STREAM_GROUP_PARAMS_IAMF_MIX_PRESENTATION:
        stg->params.iamf_mix_presentation = av_iamf_mix_presentation_alloc();
        if (!stg->params.iamf_mix_presentation)
            goto fail;
        break;
    case AV_STREAM_GROUP_PARAMS_TILE_GRID:
        stg->params.tile_grid = av_mallocz(sizeof(*stg->params.tile_grid));
        if (!stg->params.tile_grid)
            goto fail;
        stg->params.tile_grid->av_class = &tile_grid_class;
        av_opt_set_defaults(stg->params.tile_grid);
        break;
    case AV_STREAM_GROUP_PARAMS_LCEVC:
        stg->params.lcevc = av_mallocz(sizeof(*stg->params.lcevc));
        if (!stg->params.lcevc)
            goto fail;
        stg->params.lcevc->av_class = &lcevc_class;
        av_opt_set_defaults(stg->params.lcevc);
        break;
    default:
        goto fail;
    }

    if (options) {
        if (av_opt_set_dict2(stg, options, AV_OPT_SEARCH_CHILDREN))
            goto fail;
    }

    stgi->fmtctx = s;
    stg->index   = s->nb_stream_groups;

    s->stream_groups[s->nb_stream_groups++] = stg;

    return stg;
fail:
    ff_free_stream_group(&stg);
    return NULL;
}

static int stream_group_add_stream(AVStreamGroup *stg, AVStream *st)
{
    AVStream **streams = av_realloc_array(stg->streams, stg->nb_streams + 1,
                                          sizeof(*stg->streams));
    if (!streams)
        return AVERROR(ENOMEM);

    stg->streams = streams;
    stg->streams[stg->nb_streams++] = st;

    return 0;
}

int avformat_stream_group_add_stream(AVStreamGroup *stg, AVStream *st)
{
    const FFStreamGroup *stgi = cffstreamgroup(stg);
    const FFStream *sti = cffstream(st);

    if (stgi->fmtctx != sti->fmtctx)
        return AVERROR(EINVAL);

    for (int i = 0; i < stg->nb_streams; i++)
        if (stg->streams[i]->index == st->index)
            return AVERROR(EEXIST);

    return stream_group_add_stream(stg, st);
}

static int option_is_disposition(const AVOption *opt)
{
    return opt->type == AV_OPT_TYPE_CONST &&
           opt->unit && !strcmp(opt->unit, "disposition");
}

int av_disposition_from_string(const char *disp)
{
    for (const AVOption *opt = stream_options; opt->name; opt++)
        if (option_is_disposition(opt) && !strcmp(disp, opt->name))
            return opt->default_val.i64;
    return AVERROR(EINVAL);
}

const char *av_disposition_to_string(int disposition)
{
    int val;

    if (disposition <= 0)
        return NULL;

    val = 1 << ff_ctz(disposition);
    for (const AVOption *opt = stream_options; opt->name; opt++)
        if (option_is_disposition(opt) && opt->default_val.i64 == val)
            return opt->name;

    return NULL;
}

/* Project-private format-instance binding, before original open/read allocation. */
typedef char kp_packet_format_root_v1[(sizeof(FormatContextInternal)==632)?1:-1];
typedef char kp_packet_format_base_v1[(sizeof(FFFormatContext)==584)?1:-1];
typedef char kp_packet_format_offset_v1[(offsetof(FormatContextInternal,fc.kp_packet_owner)==544)?1:-1];
int kp_avformat_packet_sizes_v1(uint32_t out[8])
{
    if (!out || out[0]!=32 || out[1]!=1) return AVERROR(EINVAL);
    out[2]=sizeof(FormatContextInternal);out[3]=sizeof(FFFormatContext);
    out[4]=sizeof(KPBufferPoolCapabilityV1);out[5]=offsetof(FormatContextInternal,fc.kp_packet_owner);
    out[6]=sizeof(KPBufferPoolOwnerV1);out[7]=AV_INPUT_BUFFER_PADDING_SIZE;return 0;
}
int kp_avformat_bind_packet_owner_v1(AVFormatContext *s,const KPBufferPoolOwnerV1 *input)
{
    if (!s || !input || input->size!=sizeof(*input) || input->version!=1 ||
        !input->capability.event || !input->capability.ledger || input->capability.parent!=(uintptr_t)s ||
        ffformatcontext(s)->kp_packet_owner.event) return AVERROR(EINVAL);
    ffformatcontext(s)->kp_packet_owner=input->capability;return 0;
}

/* GPL-3.0-only project-private finite actual Format class/absence guard. */
__declspec(dllexport) uint32_t kpx_format_owned_absence_v1(const AVFormatContext *s,uint64_t out[3]){
 size_t i,n=sizeof(avformat_options)/sizeof(avformat_options[0])-1;
 if(!s||!out||s->av_class!=avformat_get_class()||n!=70)return 2;
 for(i=0;i<n;i++)if(!strncmp(avformat_options[i].name,"ignore_editlist",16))return 2;
 out[0]=n;out[1]=i;out[2]=1;return 0;
}

/* GPL-3.0-only. No owner, no allocation, bounded actual table/descriptor query. */
#include "libavutil/kp_reqopt_v1.h"
uint32_t ff_kp_mov_descriptor_v1(uint64_t out[6]);
__declspec(dllexport) uint32_t kp_reqopt_format_sizes_v1(uint64_t *out,uint32_t n){
 uint64_t m[6],v[16]={1,16,0,0,0,0,0,1,16,2,2,0,2,1,0,0};size_t i,count=sizeof(avformat_options)/sizeof(avformat_options[0])-1;
 if(!out||n!=16||count!=70)return 2;
 for(i=0;i<count;i++)if(!strncmp(avformat_options[i].name,"ignore_editlist",16))return 2;
 if(ff_kp_mov_descriptor_v1(m))return 2;
 v[2]=count;v[3]=m[0];v[4]=m[1];v[5]=m[2];v[6]=m[3];v[7]=m[4];memcpy(out,v,sizeof(v));return 0;
}
__declspec(dllexport) uint32_t kp_reqopt_sizes_v1(uint64_t *out,uint32_t n){
 uint64_t v[68]={1,68},d[36],f[16];const uint64_t limits[14]={4096,150,4246,3,3,2,18,13,13,4096,1048576,134,0,0};
 if(!out||n!=68)return 2;
 if(kp_reqopt_dict_sizes_v1(d,36)||kp_reqopt_format_sizes_v1(f,16))return 2;
 if(d[0]!=1||d[1]!=36||f[0]!=1||f[1]!=16||d[2]!=16||d[4]!=16||d[19]!=4096||d[30]!=1880||f[2]!=70||f[3]!=20||f[4]!=18||f[5]!=184)return 2;
 memcpy(v+2,d,sizeof(d));memcpy(v+38,f,sizeof(f));memcpy(v+54,limits,sizeof(limits));memcpy(out,v,sizeof(v));return 0;
}

/* GPL-3.0-only. Source proof precedes native-object/class access. */
#include "libavutil/format_api.h"
uint64_t ff_kp_mov_private_bytes_v1(void);
uint32_t ff_kp_mov_api_descriptor_v1(AVFormatContext *,void *,KPFormatDescriptor *);
static int kfa_overlap(uintptr_t a,size_t an,uintptr_t b,size_t bn){if(!a||!b||an>UINTPTR_MAX-a||bn>UINTPTR_MAX-b)return 1;return a<b+bn&&b<a+an;}
__declspec(dllexport) uint32_t kpx_format_api_apply_v1(void *owner,const PPSnapshot *s,KOBridge bridge,uint32_t mode,void *parent,void *private_data,KPRoRefV1 *inout,KPFormatApplyReply *out){
 KPFormatDescriptor d;PPSnapshot next;AVFormatContext *format=parent;uint32_t code,consumed=0;uint64_t private_bytes=mode==8?ff_kp_mov_private_bytes_v1():0;
 if(!owner||!s||!parent||!inout||!out||(mode!=7&&mode!=8))return PP_POISONED;
 if(kfa_overlap((uintptr_t)inout,16,(uintptr_t)parent,sizeof(*format))||kfa_overlap((uintptr_t)out,80,(uintptr_t)parent,sizeof(*format))||
 (mode==8&&(!private_data||kfa_overlap((uintptr_t)inout,16,(uintptr_t)private_data,private_bytes)||kfa_overlap((uintptr_t)out,80,(uintptr_t)private_data,private_bytes))))return PP_POISONED;
 memset(&next,0,sizeof(next));code=kpx_util_format_prepare_v1(owner,s,mode,(uintptr_t)parent,(uintptr_t)private_data,inout,out,&next);if(code)return code;
 memset(&d,0,sizeof(d));
 if(format->av_class!=avformat_get_class())code=5;
 else if(mode==7){if(sizeof(avformat_options)/sizeof(avformat_options[0])-1!=70)code=5;
 else{d.size=64;d.version=1;d.kind=7;d.count=70;d.format=(uintptr_t)parent;d.klass=format->av_class;d.options=avformat_options;}}
 else code=ff_kp_mov_api_descriptor_v1(format,private_data,&d);
 if(code){uint32_t end=kpx_util_format_abort_v1(owner,&next,mode);memset(out,0,sizeof(*out));out->outcome.size=48;out->outcome.version=1;out->outcome.status=code;out->outcome.primary_kind=4;out->outcome.retirement_status=end;return code;}
 memset(out,0,sizeof(*out));code=kpx_util_format_apply_v2(owner,&next,bridge,&d,inout,out,&consumed);
 if(!consumed){/* Keep the original preparation until abort actually completes. */
  uint32_t end=kpx_util_format_abort_v1(owner,&next,mode);if(!code)code=PP_POISONED;
  memset(out,0,sizeof(*out));out->outcome.size=48;out->outcome.version=1;out->outcome.status=code;out->outcome.primary_kind=4;out->outcome.retirement_status=end;
 }
 return code;
}

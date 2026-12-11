/* GPL-3.0-only. Immutable by-value ownership; no registry or TLS. */
#ifndef KP_CODEC_OWNED_INTERNAL_V1_H
#define KP_CODEC_OWNED_INTERNAL_V1_H
#include "kp_owned.h"
#include "internal.h"
#include "libavutil/tx.h"
typedef struct KPCodecPayloadV1 {
    KPCodecEventV1 event;
    void *ledger;
    uint64_t generation, nonce;
} KPCodecPayloadV1;
KPCodecPayloadV1 ff_decode_owned_snapshot(AVCodecInternal*);
KPTSourceV2 ff_decode_tx_snapshot(AVCodecContext*);
int kp_aac_tx_init_v2(AVCodecContext*,int,void*,uint32_t,AVTXContext**,av_tx_fn*,enum AVTXType,int,int,const void*,uint64_t);
static inline uint32_t kp_owned_site_event(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t site, uint32_t action, uintptr_t backing, size_t bytes) {
    return p.event ? p.event(p.ledger,p.generation,p.nonce,(uintptr_t)c,site,action,backing,bytes) : 0;
}
static inline uint32_t kp_owned_event(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t action, void *backing, size_t bytes) {
    return kp_owned_site_event(p,c,1,action,(uintptr_t)backing,bytes);
}
/* Each helper surrounds only the original containing constructor/destructor.
 * Native paired call sites retain their original order and combined NULL checks. */
static inline AVFrame *kp_owned_frame_alloc(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t site) {
    AVFrame *frame;
    if (kp_owned_site_event(p,c,site,2,0,sizeof(AVFrame))) return NULL;
    frame = av_frame_alloc();
    if (!frame) { kp_owned_site_event(p,c,site,4,0,sizeof(AVFrame)); return NULL; }
    if (kp_owned_site_event(p,c,site,3,(uintptr_t)frame,sizeof(AVFrame))) {
        uintptr_t original = (uintptr_t)frame;
        av_frame_free(&frame);
        kp_owned_site_event(p,c,site,5,original,sizeof(AVFrame));
        return NULL;
    }
    return frame;
}
static inline AVPacket *kp_owned_packet_alloc(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t site) {
    AVPacket *packet;
    if (kp_owned_site_event(p,c,site,2,0,sizeof(AVPacket))) return NULL;
    packet = av_packet_alloc();
    if (!packet) { kp_owned_site_event(p,c,site,4,0,sizeof(AVPacket)); return NULL; }
    if (kp_owned_site_event(p,c,site,3,(uintptr_t)packet,sizeof(AVPacket))) {
        uintptr_t original = (uintptr_t)packet;
        av_packet_free(&packet);
        kp_owned_site_event(p,c,site,5,original,sizeof(AVPacket));
        return NULL;
    }
    return packet;
}
static inline void kp_owned_frame_free(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t site, AVFrame **frame) {
    uintptr_t original = (uintptr_t)*frame;
    av_frame_free(frame);
    if (original) kp_owned_site_event(p,c,site,6,original,sizeof(AVFrame));
}
static inline void kp_owned_packet_free(KPCodecPayloadV1 p, AVCodecContext *c, uint32_t site, AVPacket **packet) {
    uintptr_t original = (uintptr_t)*packet;
    av_packet_free(packet);
    if (original) kp_owned_site_event(p,c,site,6,original,sizeof(AVPacket));
}

typedef char kp_owner_input_size_assert[(sizeof(KPCodecOwnerV1)==40)?1:-1];
typedef char kp_owner_payload_size_assert[(sizeof(KPCodecPayloadV1)==32)?1:-1];
typedef char kp_owner_sizes_size_assert[(sizeof(KPCodecSizesV1)==32)?1:-1];
#endif

/* GPL-3.0-only. Project-private, exact SDK versioned owned-open contract. */
#ifndef KP_CODEC_OWNED_V1_H
#define KP_CODEC_OWNED_V1_H
#include <stddef.h>
#include <stdint.h>
#include "avcodec.h"
#include "libavutil/kpt_protocol.h"
typedef uint32_t (*KPCodecEventV1)(void*,uint64_t,uint64_t,uintptr_t,uint32_t,uint32_t,uintptr_t,size_t);
typedef struct KPCodecOwnerV1 {
    uint32_t size, version;
    KPCodecEventV1 event;
    void *ledger;
    uint64_t generation, nonce;
} KPCodecOwnerV1;
typedef struct KPCodecSizesV1 {
    uint32_t size, version, decoder, internal, frame, packet, input, payload;
} KPCodecSizesV1;
int kp_avcodec_open2_owned_v1(AVCodecContext*,const AVCodec*,AVDictionary**,const KPCodecOwnerV1*);
int kp_codec_common_sizes_v1(KPCodecSizesV1*);
int kp_codec_common_sizes_v2(KPCodecSizesV1*);
int kp_avcodec_open2_owned_v2(AVCodecContext*,const AVCodec*,AVDictionary**,const KPTCommonInputV2*);
#endif

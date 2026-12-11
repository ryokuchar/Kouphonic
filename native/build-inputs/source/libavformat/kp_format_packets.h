/* GPL-3.0-only. Private constructor-owned format Packet object authority. */
#ifndef KP_FORMAT_PACKETS_V1_H
#define KP_FORMAT_PACKETS_V1_H
#include "libavutil/kp_pool.h"
struct AVPacket;
void ff_kp_format_packet_free_v1(void *, unsigned, struct AVPacket **);
KPBufferPoolCapabilityV1 ff_kp_format_packets_detach_v1(uintptr_t);
void ff_kp_format_packets_parent_freed_v1(KPBufferPoolCapabilityV1);
int kp_avformat_alloc_context_owned_v1(const KPBufferPoolOwnerV1 *, struct AVFormatContext **);
int kp_avformat_packet_roots_sizes_v1(uint32_t out[16]);
#endif

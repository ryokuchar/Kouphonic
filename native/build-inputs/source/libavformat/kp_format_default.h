/* GPL-3.0-only. Closed constructor dump_separator ownership, no AV layouts. */
#ifndef AVFORMAT_KP_FORMAT_DEFAULT_H
#define AVFORMAT_KP_FORMAT_DEFAULT_H
#include <stdint.h>
#include <stddef.h>
typedef uint32_t (*KPFormatDefaultEventV1)(void *, uint64_t, uint64_t, uint64_t,
                                         uintptr_t, uint32_t, uintptr_t, size_t);
typedef struct KPFormatDefaultOwnerV1 {
    uint32_t size, version;
    KPFormatDefaultEventV1 event;
    void *ledger;
    uint64_t generation, constructor, work;
    uintptr_t parent;
} KPFormatDefaultOwnerV1;
void ff_kp_format_default_free_v1(void *parent);
KPFormatDefaultOwnerV1 ff_kp_format_default_detach_v1(uintptr_t parent);
void ff_kp_format_default_parent_freed_v1(KPFormatDefaultOwnerV1 original);
#endif

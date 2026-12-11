/* GPL-3.0-only. Closed empty input URL ownership, no AV layouts. */
#ifndef AVFORMAT_KP_FORMAT_URL_H
#define AVFORMAT_KP_FORMAT_URL_H
#include <stdint.h>
#include <stddef.h>
typedef uint32_t (*KPFormatUrlEventV1)(void *, uint64_t, uint64_t, uint64_t,
                                         uintptr_t, uint32_t, uintptr_t, size_t);
typedef struct KPFormatUrlOwnerV1 {
    uint32_t size, version;
    KPFormatUrlEventV1 event;
    void *ledger;
    uint64_t generation, constructor, work;
    uintptr_t parent;
} KPFormatUrlOwnerV1;
int ff_kp_format_url_begin_v1(const KPFormatUrlOwnerV1 *owner);
int ff_kp_format_url_alloc_v1(void *parent,const char *filename);
void ff_kp_format_url_free_v1(void *parent);
KPFormatUrlOwnerV1 ff_kp_format_url_detach_v1(uintptr_t parent);
void ff_kp_format_url_parent_freed_v1(KPFormatUrlOwnerV1 original);
#endif

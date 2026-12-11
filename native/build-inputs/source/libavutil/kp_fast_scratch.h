/* GPL-3.0-only. Versioned function/scalar ownership of original fast malloc. */
#ifndef KP_FAST_SCRATCH_V1_H
#define KP_FAST_SCRATCH_V1_H
#include <stdint.h>
#include <stddef.h>
typedef unsigned (*KPFastScratchEventV1)(void *, unsigned, uintptr_t, size_t);
int kp_fast_malloc_owned_v1(void *ptr, unsigned *size, size_t minimum,
                           KPFastScratchEventV1 event, void *opaque, uint32_t *serial);
#endif

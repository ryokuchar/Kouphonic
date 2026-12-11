/* GPL-3.0-only. Pointer-only protection; no native owner pointer escapes. */
#ifndef KP_OWNED_GUARD_H
#define KP_OWNED_GUARD_H
#include <stdint.h>
#include <stddef.h>
int kp_owned_guard_v1(uintptr_t pointer,size_t bytes);
#endif

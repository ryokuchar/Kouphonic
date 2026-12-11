/* GPL-3.0-only. Isolated S0 diagnostic; no production admission. */
#pragma once
#include <windows.h>
#include <stdint.h>
#include <stddef.h>

enum S0Status { S0_OK, S0_SHAPE, S0_LIMIT, S0_OVERFLOW, S0_NULL, S0_INVALID, S0_POISON };
enum S0Fixture { S0_SCHEDULE, S0_BYTES, S0_COUNT, S0_CATEGORY_BYTES,
    S0_CATEGORY_COUNT, S0_ROW_BYTES, S0_ROW_COUNT, S0_ARITHMETIC };
typedef struct S0Row {
    uint64_t payload, alignment, bytes, count;
    uint32_t site, category;
    uint16_t phase, direct;
} S0Row;
typedef struct S0Snapshot { uint64_t bytes, count, pending, copied; int poisoned; } S0Snapshot;
typedef void (*S0FreeHook)(void *context, int after_raw_free);
typedef struct S0Domain {
    SRWLOCK lock;
    uint64_t generation, bytes, count, pending, copied;
    uint64_t row_bytes[4], row_count[4], category_bytes[3], category_count[3];
    const S0Row *rows;
    uint64_t byte_cap, count_cap, category_byte_cap[3], category_count_cap[3];
    int poisoned;
    volatile LONG force_null;
    S0FreeHook free_hook; void *hook_context;
} S0Domain;
typedef struct S0Request {
    S0Domain *domain;
    uint64_t generation, requested, charged, alignment;
    uint32_t row;
    int state; /* 1 reserved, 2 direct backing, 3 retired */
    void *direct_pointer;
} S0Request;
typedef struct S0Header {
    uint64_t magic, generation, base, requested, charged, alignment;
    uint32_t site; uint16_t phase, flags;
    uint64_t owner_domain;
} S0Header;

void s0_init(S0Domain *, enum S0Fixture);
int begin_owner(S0Domain *, uint64_t);
int s0_charge(uint64_t, uint64_t, uint64_t *, uint64_t *);
int s0_array_size(uint64_t, uint64_t, uint64_t *);
int reserve_request(S0Domain *, uint64_t, uint32_t, uint16_t, uint64_t, uint64_t, S0Request *);
int commit_pointer(S0Request *, void **);
int rollback_unconstructed(S0Request *);
int free_original(S0Domain *, uint64_t, void *);
/* Destination site/phase is mandatory; source header retains original attribution. */
int reallocate_original(S0Domain *, uint64_t, void *, uint32_t, uint16_t, uint64_t, uint64_t, void **);
int s0_create_direct(S0Request *);
int s0_free_direct(S0Request *);
S0Snapshot s0_snapshot(S0Domain *);
int s0_finish(S0Domain *, uint64_t);
size_t s0_fixed_bytes(void);

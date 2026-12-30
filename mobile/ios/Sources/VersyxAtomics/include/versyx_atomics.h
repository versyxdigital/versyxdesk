#ifndef VERSYX_ATOMICS_H
#define VERSYX_ATOMICS_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Cache-line-padded 64-byte atomic index slot for lock-free SPSC audio ring buffers.
typedef struct {
    uint64_t value;
    uint64_t _pad[7];
} VersyxAtomicU64;

void versyx_atomic_u64_init(VersyxAtomicU64 *slot, uint64_t initial);
uint64_t versyx_atomic_u64_load_acquire(const VersyxAtomicU64 *slot);
uint64_t versyx_atomic_u64_load_relaxed(const VersyxAtomicU64 *slot);
void versyx_atomic_u64_store_release(VersyxAtomicU64 *slot, uint64_t value);

#ifdef __cplusplus
}
#endif

#endif /* VERSYX_ATOMICS_H */

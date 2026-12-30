#include "versyx_atomics.h"

void versyx_atomic_u64_init(VersyxAtomicU64 *slot, uint64_t initial) {
    __atomic_store_n(&slot->value, initial, __ATOMIC_RELAXED);
}

uint64_t versyx_atomic_u64_load_acquire(const VersyxAtomicU64 *slot) {
    return __atomic_load_n(&slot->value, __ATOMIC_ACQUIRE);
}

uint64_t versyx_atomic_u64_load_relaxed(const VersyxAtomicU64 *slot) {
    return __atomic_load_n(&slot->value, __ATOMIC_RELAXED);
}

void versyx_atomic_u64_store_release(VersyxAtomicU64 *slot, uint64_t value) {
    __atomic_store_n(&slot->value, value, __ATOMIC_RELEASE);
}

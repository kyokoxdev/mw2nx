// Shader compiles and newlib's one malloc lock.
//
// Run mw2sp_067: the boot precompile's three threads spent ~90 % of their samples in svcArbitrateLock/Unlock under
// _malloc_r/_free_r (NIR and NAK allocate a lot), 516 ms a pipeline: three threads did the work of a third of one.
//
// Two remedies, both linked with --wrap (rexglue_switch.cmake):
// - A thread cache, on only for the threads that ask (RexSwitchMallocCache): blocks up to 512 bytes freed on such a
//   thread are kept in per-size lists and handed back by its next malloc, without the lock. Every block is a real
//   newlib chunk (allocated by newlib, sized by _malloc_usable_size_r), so any thread may free it, cached or not.
// - newlib's malloc lock spins a little before it sleeps in the kernel: the critical section is short, a kernel
//   round trip is not.

#include <switch.h>

#include <malloc.h>
#include <reent.h>

#include <atomic>
#include <cstdint>
#include <cstring>

extern "C" {
void* __real_malloc(size_t bytes);
void __real_free(void* p);
void* __real_calloc(size_t count, size_t bytes);
void* __real_realloc(void* p, size_t bytes);
size_t _malloc_usable_size_r(struct _reent* r, void* p);
}

namespace {

constexpr uint32_t kClasses = 32;    // 16-byte classes up to 512 bytes
constexpr uint32_t kCapPerClass = 64;  // at most ~540 KB kept by one thread

struct Cache {
  void* head[kClasses + 1];
  uint32_t count[kClasses + 1];
  bool on;
  uint64_t hits;
  uint64_t misses;
};

thread_local Cache t_cache;  // zero: off
std::atomic<uint64_t> g_hits{0};
std::atomic<uint64_t> g_misses{0};
std::atomic<uint64_t> g_spun{0};
std::atomic<uint64_t> g_slept{0};
RMutex g_malloc_lock;  // zero-initialized: unlocked

size_t Usable(void* p) {
  return _malloc_usable_size_r(_REENT, p);
}

}  // namespace

extern "C" {

void* __wrap_malloc(size_t bytes) {
  Cache& c = t_cache;
  if (c.on && bytes != 0 && bytes <= kClasses * 16) {
    const uint32_t k = uint32_t((bytes + 15) >> 4);
    if (void* p = c.head[k]) {
      c.head[k] = *static_cast<void**>(p);
      --c.count[k];
      ++c.hits;
      return p;
    }
    ++c.misses;
    return __real_malloc(size_t(k) << 4);  // usable >= 16 k: its free lands in class k
  }
  return __real_malloc(bytes);
}

void __wrap_free(void* p) {
  if (p == nullptr) {
    return;
  }
  Cache& c = t_cache;
  if (c.on) {
    const uint32_t k = uint32_t(Usable(p) >> 4);  // serves any request up to 16 k bytes
    if (k >= 1 && k <= kClasses && c.count[k] < kCapPerClass) {
      *static_cast<void**>(p) = c.head[k];
      c.head[k] = p;
      ++c.count[k];
      return;
    }
  }
  __real_free(p);
}

void* __wrap_calloc(size_t count, size_t bytes) {
  if (!t_cache.on) {
    return __real_calloc(count, bytes);
  }
  if (bytes != 0 && count > SIZE_MAX / bytes) {
    return nullptr;
  }
  void* p = __wrap_malloc(count * bytes);
  if (p != nullptr) {
    std::memset(p, 0, count * bytes);
  }
  return p;
}

void* __wrap_realloc(void* p, size_t bytes) {
  if (!t_cache.on || p == nullptr || bytes == 0) {
    return __real_realloc(p, bytes);
  }
  const size_t usable = Usable(p);
  if (bytes <= usable) {
    return p;
  }
  void* q = __wrap_malloc(bytes);
  if (q != nullptr) {
    std::memcpy(q, p, usable);
    __wrap_free(p);
  }
  return q;
}

void __wrap___malloc_lock(struct _reent*) {
  for (int i = 0; i < 256; ++i) {
    if (rmutexTryLock(&g_malloc_lock)) {
      if (i != 0) {
        g_spun.fetch_add(1, std::memory_order_relaxed);
      }
      return;
    }
    __asm__ __volatile__("yield");
  }
  g_slept.fetch_add(1, std::memory_order_relaxed);
  rmutexLock(&g_malloc_lock);
}

void __wrap___malloc_unlock(struct _reent*) {
  rmutexUnlock(&g_malloc_lock);
}

// On: this thread keeps small freed blocks for itself. Off: they go back to newlib (call it before the thread ends).
void RexSwitchMallocCache(bool on) {
  Cache& c = t_cache;
  if (on) {
    c.on = true;
    return;
  }
  c.on = false;
  for (uint32_t k = 0; k <= kClasses; ++k) {
    while (void* p = c.head[k]) {
      c.head[k] = *static_cast<void**>(p);
      __real_free(p);
    }
    c.count[k] = 0;
  }
  g_hits.fetch_add(c.hits, std::memory_order_relaxed);
  g_misses.fetch_add(c.misses, std::memory_order_relaxed);
  c.hits = 0;
  c.misses = 0;
}

// Totals of the threads that turned their cache off, and of the lock: acquired after spinning, after sleeping.
void RexSwitchMallocStats(uint64_t* hits, uint64_t* misses, uint64_t* spun, uint64_t* slept) {
  *hits = g_hits.load(std::memory_order_relaxed);
  *misses = g_misses.load(std::memory_order_relaxed);
  *spun = g_spun.load(std::memory_order_relaxed);
  *slept = g_slept.load(std::memory_order_relaxed);
}

}  // extern "C"

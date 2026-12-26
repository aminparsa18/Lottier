// Counts heap allocations for `cargo xtask bench-compare` (macOS). Loaded into a timing program with
// DYLD_INSERT_LIBRARIES for one extra pass after the timing rounds, so every engine (Rust or C++,
// `malloc` or `operator new`) is counted in the same way and the timed runs carry no counting.
//
// The program finds the two functions below with `dlsym`:
//   alloc_count_reset()     zero the counters
//   alloc_count_read(out)   out[0] calls: malloc, calloc, realloc and the aligned kinds
//                           out[1] bytes asked for (a realloc counts its new size)
//                           out[2] peak bytes in use since the reset
//                           out[3] bytes in use now that were not at the reset
// "In use" is what the allocator set aside (malloc_size), so its rounding is included. A realloc is
// counted as growing in place: a moment with both copies alive is not in the peak.
//
// Some of these functions call each other inside the system (`operator new` calls
// malloc_type_malloc, which calls malloc), so only the outermost call on a thread is counted.
#include <malloc/malloc.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>

static _Atomic long long calls, asked, in_use, peak;

// Per thread, whether a counted call is running. A pthread key, because `_Thread_local` storage is
// itself allocated with malloc on first use.
static pthread_key_t busy;
static _Atomic int ready;
__attribute__((constructor)) static void start(void) {
    if (pthread_key_create(&busy, NULL) == 0) atomic_store(&ready, 1);
}
static int enter(void) {
    if (!atomic_load(&ready) || pthread_getspecific(busy)) return 0;
    pthread_setspecific(busy, &busy);
    return 1;
}
static void leave(int outer) {
    if (outer) pthread_setspecific(busy, NULL);
}

static void grew(long long by) {
    long long now = atomic_fetch_add(&in_use, by) + by;
    long long top = atomic_load(&peak);
    while (now > top && !atomic_compare_exchange_weak(&peak, &top, now)) {}
}

static void took(void *p, size_t size) {
    if (!p) return;
    atomic_fetch_add(&calls, 1);
    atomic_fetch_add(&asked, (long long)size);
    grew((long long)malloc_size(p));
}

static void gave(void *p) {
    if (p) atomic_fetch_sub(&in_use, (long long)malloc_size(p));
}

void alloc_count_reset(void) {
    atomic_store(&calls, 0);
    atomic_store(&asked, 0);
    atomic_store(&in_use, 0);
    atomic_store(&peak, 0);
}

void alloc_count_read(long long out[4]) {
    out[0] = atomic_load(&calls);
    out[1] = atomic_load(&asked);
    out[2] = atomic_load(&peak);
    out[3] = atomic_load(&in_use);
}

// Calls made in this library go to the real functions; everyone else's come here.
#define INTERPOSE(with, real)                                                          \
    __attribute__((used, section("__DATA,__interpose"))) static struct {               \
        const void *a, *b;                                                             \
    } interpose_##real = {(const void *)(unsigned long)&with, (const void *)(unsigned long)&real}

// The bodies of the replacements: `CALL` is the real call.
#define TAKE(CALL, SIZE)            \
    int outer = enter();            \
    void *p = CALL;                 \
    if (outer) took(p, SIZE);       \
    leave(outer);                   \
    return p
#define TAKE_OUT(CALL, OUT, SIZE)   \
    int outer = enter();            \
    int e = CALL;                   \
    if (outer && !e) took(*OUT, SIZE); \
    leave(outer);                   \
    return e
#define GIVE(CALL)                  \
    int outer = enter();            \
    if (outer) gave(p);             \
    CALL;                           \
    leave(outer)
// If the real call fails, the old block is untouched and nothing is counted.
#define RESIZE(CALL, SIZE)                                         \
    int outer = enter();                                           \
    long long before = old ? (long long)malloc_size(old) : 0;      \
    void *p = CALL;                                                \
    if (outer && p) {                                              \
        atomic_fetch_add(&calls, 1);                               \
        atomic_fetch_add(&asked, (long long)(SIZE));               \
        grew((long long)malloc_size(p) - before);                  \
    }                                                              \
    leave(outer);                                                  \
    return p

static void *my_malloc(size_t n) { TAKE(malloc(n), n); }
static void *my_calloc(size_t c, size_t n) { TAKE(calloc(c, n), c * n); }
static void *my_realloc(void *old, size_t n) { RESIZE(realloc(old, n), n); }
static void my_free(void *p) { GIVE(free(p)); }
static void *my_aligned_alloc(size_t align, size_t n) { TAKE(aligned_alloc(align, n), n); }
static int my_posix_memalign(void **out, size_t align, size_t n) {
    TAKE_OUT(posix_memalign(out, align, n), out, n);
}
INTERPOSE(my_malloc, malloc);
INTERPOSE(my_calloc, calloc);
INTERPOSE(my_realloc, realloc);
INTERPOSE(my_free, free);
INTERPOSE(my_posix_memalign, posix_memalign);
INTERPOSE(my_aligned_alloc, aligned_alloc);

// The typed kinds that Apple's compiler and libc++ use instead (macOS 14 and later). The plain names
// are macros for these in typed code, which this file is not.
typedef unsigned long long type_id;
void *malloc_type_malloc(size_t, type_id);
void *malloc_type_calloc(size_t, size_t, type_id);
void *malloc_type_realloc(void *, size_t, type_id);
void malloc_type_free(void *, type_id);
void *malloc_type_aligned_alloc(size_t, size_t, type_id);
int malloc_type_posix_memalign(void **, size_t, size_t, type_id);

static void *my_t_malloc(size_t n, type_id t) { TAKE(malloc_type_malloc(n, t), n); }
static void *my_t_calloc(size_t c, size_t n, type_id t) {
    TAKE(malloc_type_calloc(c, n, t), c * n);
}
static void *my_t_realloc(void *old, size_t n, type_id t) {
    RESIZE(malloc_type_realloc(old, n, t), n);
}
static void my_t_free(void *p, type_id t) { GIVE(malloc_type_free(p, t)); }
static void *my_t_aligned_alloc(size_t align, size_t n, type_id t) {
    TAKE(malloc_type_aligned_alloc(align, n, t), n);
}
static int my_t_posix_memalign(void **out, size_t align, size_t n, type_id t) {
    TAKE_OUT(malloc_type_posix_memalign(out, align, n, t), out, n);
}
INTERPOSE(my_t_malloc, malloc_type_malloc);
INTERPOSE(my_t_calloc, malloc_type_calloc);
INTERPOSE(my_t_realloc, malloc_type_realloc);
INTERPOSE(my_t_free, malloc_type_free);
INTERPOSE(my_t_aligned_alloc, malloc_type_aligned_alloc);
INTERPOSE(my_t_posix_memalign, malloc_type_posix_memalign);

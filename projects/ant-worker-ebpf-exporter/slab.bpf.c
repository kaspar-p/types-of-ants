// What allocates from, and frees to, the slab cache /proc/slabinfo calls vmap_area, by kernel
// stack. SLUB merges caches of one object size and flags into one named after the first made, so
// that line can count other 64-byte caches' objects too, which only their stacks tell apart.
//
// Allocations are counted by the stack that allocates, frees by the stack that frees, each exactly,
// with no object remembered between them: a kind of object, like zswap's entries, allocated faster
// than it's freed is what the cache grows by. That's only so if every free is counted: the last
// objects allocated are remembered by the function that allocated them, and one freed some other
// way, or allocated again without a free between, is counted apart, by how. Linux 6.1's slab tracepoints hand over the cache
// itself, which is found by name on its first allocation and by its address after. They're raw
// tracepoints, whose arguments are untyped: a typed one, tp_btf, refuses to read the object's
// address, a void pointer.

#include <vmlinux.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>

#define MAX_STACK_DEPTH 20

// The frames above the allocation or free: this program's two, then the tracepoint's
// bpf_trace_run*, __bpf_trace_kmem_cache_* and __traceiter_kmem_cache_*, so the stack starts at
// kmem_cache_alloc* or kmem_cache_free. Counted on Linux 6.11, whose tracepoints run programs as
// 6.1's do.
#define SKIP_FRAMES (5 & BPF_F_SKIP_FIELD_MASK)

// Distinct stacks: few callers allocate from or free to one cache.
#define MAX_STACKS 1024

static const char cache_name[] = "vmap_area";

struct stack_key {
    u64 kstack[MAX_STACK_DEPTH];
};

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_STACKS);
    __type(key, struct stack_key);
    __type(value, u64);
} slab_vmap_area_allocations_total SEC(".maps");

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_STACKS);
    __type(key, struct stack_key);
    __type(value, u64);
} slab_vmap_area_frees_total SEC(".maps");

// The objects allocated last, by address, to the function that allocated them: enough to outlive the
// time between a free and SLUB handing the address out again, which is soon, it reuses the last freed
// first. One the LRU forgets is only not checked.
#define MAX_REMEMBERED 16384

struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, MAX_REMEMBERED);
    __type(key, u64);
    __type(value, u64);
} allocated SEC(".maps");

// How a remembered object left without the frees counter counting it, in slab.yaml's static_map.
enum uncounted {
    UNCOUNTED_KFREE = 1,
    UNCOUNTED_OTHER_CACHE = 2,
    UNCOUNTED_ALLOCATED_AGAIN = 3,
};

struct uncounted_key {
    u64 allocator;
    u64 how;
};

struct {
    __uint(type, BPF_MAP_TYPE_HASH);
    __uint(max_entries, MAX_STACKS);
    __type(key, struct uncounted_key);
    __type(value, u64);
} slab_vmap_area_frees_uncounted_total SEC(".maps");

// The cache's address, once an allocation named it.
static u64 cache;

static __always_inline void increment(void *map, void *key)
{
    u64 one = 1, *total;

    total = bpf_map_lookup_elem(map, key);
    if (total) {
        __sync_fetch_and_add(total, 1);
    } else {
        bpf_map_update_elem(map, key, &one, BPF_NOEXIST);
    }
}

static __always_inline void count(void *map, void *ctx)
{
    struct stack_key key = {};

    if (bpf_get_stack(ctx, &key.kstack, sizeof(key.kstack), SKIP_FRAMES) < 0) {
        return;
    }
    increment(map, &key);
}

// Counts a remembered object as freed without the frees counter, and forgets it.
static __always_inline void uncounted(u64 ptr, enum uncounted how)
{
    struct uncounted_key key = {.how = how};
    u64 *allocator;

    allocator = bpf_map_lookup_elem(&allocated, &ptr);
    if (!allocator) {
        return;
    }
    key.allocator = *allocator;
    bpf_map_delete_elem(&allocated, &ptr);
    increment(&slab_vmap_area_frees_uncounted_total, &key);
}

static __always_inline bool is_cache(struct kmem_cache *s)
{
    char name[sizeof(cache_name)];

    if (cache) {
        return (u64)s == cache;
    }
    if (bpf_probe_read_kernel_str(name, sizeof(name), BPF_CORE_READ(s, name)) != sizeof(name)) {
        return false;
    }
    for (int i = 0; i < sizeof(name); i++) {
        if (name[i] != cache_name[i]) {
            return false;
        }
    }
    cache = (u64)s;
    return true;
}

SEC("raw_tp/kmem_cache_alloc")
int BPF_PROG(kmem_cache_alloc, unsigned long call_site, const void *ptr, struct kmem_cache *s, gfp_t gfp_flags,
             int node)
{
    u64 address = (u64)ptr;

    if (ptr && is_cache(s)) {
        count(&slab_vmap_area_allocations_total, ctx);
        uncounted(address, UNCOUNTED_ALLOCATED_AGAIN);
        bpf_map_update_elem(&allocated, &address, &call_site, BPF_ANY);
    }
    return 0;
}

SEC("raw_tp/kmem_cache_free")
int BPF_PROG(kmem_cache_free, unsigned long call_site, const void *ptr, const struct kmem_cache *s)
{
    u64 address = (u64)ptr;

    if (!cache) {
        return 0;
    }
    if ((u64)s == cache) {
        count(&slab_vmap_area_frees_total, ctx);
        bpf_map_delete_elem(&allocated, &address);
    } else {
        uncounted(address, UNCOUNTED_OTHER_CACHE);
    }
    return 0;
}

// kfree() frees any slab object without naming its cache.
SEC("raw_tp/kfree")
int BPF_PROG(kfree, unsigned long call_site, const void *ptr)
{
    if (cache) {
        uncounted((u64)ptr, UNCOUNTED_KFREE);
    }
    return 0;
}

char LICENSE[] SEC("license") = "GPL";

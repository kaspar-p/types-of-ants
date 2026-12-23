// What allocates from, and frees to, the slab cache /proc/slabinfo calls vmap_area, by kernel
// stack. SLUB merges caches of one object size and flags into one named after the first made, so
// that line can count other 64-byte caches' objects too, which only their stacks tell apart.
//
// Allocations are counted by the stack that allocates, frees by the stack that frees, each exactly,
// with no object remembered between them: a kind of object, like zswap's entries, allocated faster
// than it's freed is what the cache grows by. Linux 6.1's slab tracepoints hand over the cache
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

// The cache's address, once an allocation named it.
static u64 cache;

static __always_inline void count(void *map, void *ctx)
{
    struct stack_key key = {};
    u64 one = 1, *total;

    if (bpf_get_stack(ctx, &key.kstack, sizeof(key.kstack), SKIP_FRAMES) < 0) {
        return;
    }
    total = bpf_map_lookup_elem(map, &key);
    if (total) {
        __sync_fetch_and_add(total, 1);
    } else {
        bpf_map_update_elem(map, &key, &one, BPF_NOEXIST);
    }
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
    if (ptr && is_cache(s)) {
        count(&slab_vmap_area_allocations_total, ctx);
    }
    return 0;
}

// Objects freed with kfree() instead, which doesn't name their cache, aren't counted: zswap, z3fold
// and vmalloc free theirs with kmem_cache_free().
SEC("raw_tp/kmem_cache_free")
int BPF_PROG(kmem_cache_free, unsigned long call_site, const void *ptr, const struct kmem_cache *s)
{
    if (cache && (u64)s == cache) {
        count(&slab_vmap_area_frees_total, ctx);
    }
    return 0;
}

char LICENSE[] SEC("license") = "GPL";
